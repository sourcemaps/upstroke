#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::capacity;
use crate::events::{self, AttemptRecord, Progress, RunState, TaskState};
use crate::interaction::QuestionRecord;
use crate::ir::{Plan, Question, Task, TaskId};
use crate::ladder::FailureKind;
use crate::util;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum TaskRunStatus {
    Committed {
        sha: String,
    },
    Failed {
        kind: FailureKind,
        reason: String,
    },
    Parked {
        question: String,
        reason: String,
    },
    Blocked {
        by: String,
    },
    Skipped,
    Running {
        attempt: u32,
        tier: String,
        model: String,
    },
    Queued,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaskReport {
    pub id: String,
    pub title: String,
    pub model: String,
    pub status: TaskRunStatus,
    pub duration: Duration,
    pub cost_usd: Option<f64>,
    pub review_models: Vec<String>,
    pub review_cost_usd: Option<f64>,
    pub review_cost_incomplete: bool,
    pub session_id: Option<String>,
    pub attempts: Vec<AttemptRecord>,
}

impl TaskReport {
    pub fn total_cost_usd(&self) -> Option<f64> {
        match (self.cost_usd, self.review_cost_usd) {
            (None, None) => None,
            (worker, review) => Some(worker.unwrap_or(0.0) + review.unwrap_or(0.0)),
        }
    }

    pub fn cost_incomplete(&self) -> bool {
        self.attempts.iter().any(|record| record.cost_usd.is_none())
    }

    pub fn trail(&self) -> String {
        let mut parts: Vec<(String, u32, bool)> = Vec::new();
        for record in &self.attempts {
            let failed = record.failure.is_some();
            match parts.last_mut() {
                Some((tier, count, last_failed)) if *tier == record.tier => {
                    *count += 1;
                    *last_failed = failed;
                }
                _ => parts.push((record.tier.clone(), 1, failed)),
            }
        }
        parts
            .into_iter()
            .map(|(tier, count, failed)| {
                let count = if count > 1 {
                    format!("×{count}")
                } else {
                    String::new()
                };
                let verdict = if failed { "failed" } else { "ok" };
                format!("{tier}{count} {verdict}")
            })
            .collect::<Vec<_>>()
            .join(" → ")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunOutcome {
    Complete,
    Halted,
    BudgetExceeded,
    Parked,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunReport {
    pub run_id: String,
    pub branch: String,
    pub gates: Vec<String>,
    pub gates_from_config: bool,
    pub warnings: Vec<String>,
    pub tasks: Vec<TaskReport>,
    pub halted_at: Option<String>,
    pub questions: Vec<QuestionRecord>,
    #[serde(default)]
    pub budget_stop: Option<events::BudgetExceeded>,
    pub total_cost_usd: f64,
    #[serde(default)]
    pub pool_drain: Vec<PoolDrainRow>,
    #[serde(default)]
    pub running: bool,
    #[serde(default)]
    pub interrupted: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub questions_in_log: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unattributed_cost_incomplete: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub amendments: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PoolDrainRow {
    pub pool: String,
    pub attempts: u32,
    pub cost_usd: Option<f64>,
    pub unpriced: u32,
}

impl RunReport {
    pub fn parked_tasks(&self) -> Vec<&str> {
        self.tasks
            .iter()
            .filter(|t| matches!(t.status, TaskRunStatus::Parked { .. }))
            .map(|t| t.id.as_str())
            .collect()
    }

    pub fn total_is_floor(&self) -> bool {
        self.unattributed_cost_incomplete
            || self
                .tasks
                .iter()
                .any(|task| task.cost_incomplete() || task.review_cost_incomplete)
    }

    fn committed_count(&self) -> usize {
        self.tasks
            .iter()
            .filter(|t| matches!(t.status, TaskRunStatus::Committed { .. }))
            .count()
    }

    pub fn outcome(&self) -> RunOutcome {
        if self.halted_at.is_some() {
            RunOutcome::Halted
        } else if self.budget_stop.is_some() {
            RunOutcome::BudgetExceeded
        } else if self.parked_tasks().is_empty() {
            RunOutcome::Complete
        } else {
            RunOutcome::Parked
        }
    }
}

impl RunReport {
    pub fn from_state(
        started: &events::RunStarted,
        plan: &Plan,
        state: &RunState,
        warnings: Vec<String>,
        running: bool,
        interrupted: bool,
    ) -> Self {
        build_report(
            ReportHeader {
                run_id: &started.run_id,
                branch: &started.branch,
                gates: started.gates.clone(),
                gates_from_config: started.gates_from_config,
                warnings,
                running,
                interrupted,
            },
            plan,
            state,
        )
    }
}

impl RunReport {
    #[must_use]
    pub(crate) fn from_topology(
        fold: &crate::topology::fold::TopologyFold,
        events: &[crate::topology::events::TopologyEvent],
        mut warnings: Vec<String>,
    ) -> Self {
        use crate::events::RunOutcome as Finished;
        use crate::topology::events::{
            AttemptNumber, AttemptStarted4, GenerationId, PlanAmended, TopologyEventBody,
        };
        use crate::topology::fold::TaskState as Topology;
        use crate::topology::registry::TaskKey;

        let mut merged: BTreeMap<TaskKey, String> = BTreeMap::new();
        let mut records: BTreeMap<TaskKey, Vec<AttemptRecord>> = BTreeMap::new();
        let mut starts: BTreeMap<(TaskKey, GenerationId, AttemptNumber), &AttemptStarted4> =
            BTreeMap::new();
        let mut exceeded = None;
        let mut amended: Vec<&PlanAmended> = Vec::new();
        for event in events {
            match &event.body {
                TopologyEventBody::TaskMerged { data } => {
                    for key in &data.satisfies {
                        merged.insert(*key, data.merged_sha.0.clone());
                    }
                }
                TopologyEventBody::AttemptStarted { data } => {
                    starts.insert((data.key, data.generation, data.attempt), data);
                }
                TopologyEventBody::AttemptFinished { data } => {
                    records
                        .entry(data.key)
                        .or_default()
                        .push(data.record.as_ref().clone());
                }
                TopologyEventBody::AttemptInterrupted { data } => {
                    let started = starts
                        .get(&(data.key, data.generation, data.attempt))
                        .copied();
                    if started.is_none() {
                        warnings.push(format!(
                            "the log settles attempt {} of task key {} (generation {}) \
                             interrupted without recording its start, so its row names no tier \
                             or model; its spend is unknown and this report's total is a floor",
                            data.attempt.0, data.key.0, data.generation.0
                        ));
                    }
                    records
                        .entry(data.key)
                        .or_default()
                        .push(interrupted_record(data, started));
                }
                TopologyEventBody::CandidatePrepared { data } => {
                    records
                        .entry(data.key)
                        .or_default()
                        .push(data.attempt.as_ref().clone());
                }
                TopologyEventBody::BudgetExceeded { data } => exceeded = Some(data),
                TopologyEventBody::PlanAmended { data } => amended.push(data),
                _ => {}
            }
        }

        let integration = crate::engine::topology::select::IntegrationReviews::replay(events);

        let outcome = fold.finished().cloned();
        let blocked = derived_blocked(fold);
        let display = |key: TaskKey| {
            fold.registry()
                .and_then(|registry| registry.get(key))
                .map_or_else(
                    || format!("k{}", key.0),
                    |entry| entry.display_id.as_str().to_owned(),
                )
        };
        let amendments = amended
            .iter()
            .map(|record| {
                amendment_row(record, |key| {
                    fold.registry()
                        .and_then(|registry| registry.get(key))
                        .map(|entry| entry.display_id.as_str())
                })
            })
            .collect();
        let open: Vec<&crate::topology::fold::OpenQuestion> = fold
            .open_questions()
            .map(|questions| questions.values().collect())
            .unwrap_or_default();

        let mut tasks = Vec::new();
        let entries = fold
            .registry()
            .map_or(&[][..], |registry| registry.entries());
        for entry in entries {
            let Some(task) = fold.task(entry.key) else {
                continue;
            };
            let attempts = records.remove(&entry.key).unwrap_or_default();
            let integrated = integration.of_task(entry.key);
            let asked = open.iter().find(|asked| asked.question.key == entry.key);
            let status = match (task.state, asked) {
                (Topology::Merged, _) => TaskRunStatus::Committed {
                    sha: merged.get(&entry.key).cloned().unwrap_or_default(),
                },
                (Topology::Failed, _) => {
                    let failure = attempts
                        .iter()
                        .rev()
                        .find(|record| {
                            record
                                .failure
                                .as_ref()
                                .is_none_or(|failure| failure.kind != FailureKind::Interrupted)
                        })
                        .and_then(|record| record.failure.as_ref());
                    TaskRunStatus::Failed {
                        kind: failure.map_or(FailureKind::AgentError, |failure| failure.kind),
                        reason: failure.map_or_else(
                            || "the run's log records no failed attempt for this task".to_owned(),
                            |failure| failure.reason.clone(),
                        ),
                    }
                }
                (_, Some(asked)) => TaskRunStatus::Parked {
                    question: asked.question.id.to_string(),
                    reason: asked.question.context.clone(),
                },
                (Topology::AwaitingInput, None) => TaskRunStatus::Parked {
                    question: String::new(),
                    reason: "awaiting input".to_owned(),
                },
                (
                    Topology::Pending
                    | Topology::AwaitingMerge
                    | Topology::AwaitingRepair
                    | Topology::Deferred,
                    None,
                ) => match outcome {
                    Some(Finished::Halted | Finished::BudgetExceeded) => TaskRunStatus::Skipped,
                    Some(Finished::Complete | Finished::Parked) | None => {
                        blocked.get(&entry.key).map_or(TaskRunStatus::Queued, |by| {
                            TaskRunStatus::Blocked { by: display(*by) }
                        })
                    }
                },
            };
            let model = attempts
                .last()
                .map(|record| record.model.clone())
                .unwrap_or_default();
            let session_id = attempts.last().and_then(|record| record.session_id.clone());
            let mut review_models: Vec<String> = Vec::new();
            for model in attempts
                .iter()
                .flat_map(AttemptRecord::review_models)
                .chain(integrated.iter().map(|review| review.model.clone()))
            {
                if !review_models.contains(&model) {
                    review_models.push(model);
                }
            }
            let duration = attempts.iter().map(|record| record.duration).sum();
            let cost_usd = sum_opt(attempts.iter().map(|record| record.cost_usd));
            let review_cost_usd = sum_opt(
                attempts
                    .iter()
                    .map(AttemptRecord::review_cost_usd)
                    .chain(integrated.iter().map(|review| review.cost_usd)),
            );
            let review_cost_incomplete = attempts.iter().any(AttemptRecord::review_cost_incomplete)
                || integration.spend_unknown(entry.key);
            tasks.push(TaskReport {
                id: entry.display_id.as_str().to_owned(),
                title: entry.spec.title.clone(),
                model,
                status,
                duration,
                cost_usd,
                review_models,
                review_cost_usd,
                review_cost_incomplete,
                session_id,
                attempts,
            });
        }

        let questions = open
            .iter()
            .map(|asked| {
                QuestionRecord::open(Question {
                    id: asked.question.id.clone(),
                    kind: asked.question.kind,
                    affected_tasks: vec![TaskId(display(asked.question.key))],
                    context: asked.question.context.clone(),
                    options: asked.question.options.clone(),
                })
            })
            .collect();

        let halted_at = match outcome {
            Some(Finished::Halted) => Some(
                fold.halted_at()
                    .map_or_else(|| "the run".to_owned(), display),
            ),
            None => fold.halted_at().map(display),
            Some(Finished::Complete | Finished::Parked | Finished::BudgetExceeded) => None,
        };
        let budget_stop = match outcome {
            Some(Finished::BudgetExceeded) | None => {
                fold.budget_stop().map(|stop| events::BudgetExceeded {
                    budget: stop.budget,
                    limit_usd: exceeded.map_or(0.0, |data| data.limit_usd),
                    spent_usd: exceeded.map_or(0.0, |data| data.spent_usd),
                    task: exceeded
                        .and_then(|data| data.key)
                        .map(display)
                        .unwrap_or_default(),
                })
            }
            Some(Finished::Complete | Finished::Parked | Finished::Halted) => None,
        };

        let unattributed = integration.unattributed();
        let total_cost_usd = total_of(&tasks)
            + unattributed
                .iter()
                .filter_map(|review| review.cost_usd)
                .sum::<f64>();
        if unattributed.iter().any(|review| review.cost_usd.is_none()) {
            warnings.push(
                "an integration review pass the log attributes to no task reported no cost, so \
                 this report's total is a floor"
                    .to_owned(),
            );
        }
        if integration.interrupted_unattributed() {
            warnings.push(
                "an integration verification the log attributes to no task was interrupted, so \
                 what its review passes cost is unknown and this report's total is a floor"
                    .to_owned(),
            );
        }
        let ledger = crate::engine::topology::select::Spend::replay(events).run_total();
        if (total_cost_usd - ledger).abs() > 1e-9 {
            warnings.push(format!(
                "this report's cost total ${total_cost_usd:.4} differs from the ${ledger:.4} the \
                 run's event log records; the log is the authority"
            ));
        }
        let mut drain = capacity::drain_of(tasks.iter().flat_map(|task| task.attempts.iter()));
        for review in integration.all() {
            if let Some(pool) = &review.pool {
                let spend = drain.entry(pool.clone()).or_default();
                spend.attempts = spend.attempts.saturating_add(1);
                match review.cost_usd {
                    Some(cost) => spend.usd = Some(spend.usd.unwrap_or(0.0) + cost),
                    None => spend.unpriced = spend.unpriced.saturating_add(1),
                }
            }
        }
        let pool_drain = drain
            .into_iter()
            .map(|(pool, spend)| PoolDrainRow {
                pool,
                attempts: spend.attempts,
                cost_usd: spend.usd,
                unpriced: spend.unpriced,
            })
            .collect();
        let started = fold.started();
        Self {
            run_id: started.map(|run| run.run_id.clone()).unwrap_or_default(),
            branch: started.map(|run| run.branch.clone()).unwrap_or_default(),
            gates: started.map(|run| run.gates.clone()).unwrap_or_default(),
            gates_from_config: started.is_some_and(|run| run.gates_from_config),
            warnings,
            tasks,
            halted_at,
            questions,
            budget_stop,
            total_cost_usd,
            pool_drain,
            running: false,
            interrupted: outcome.is_none(),
            questions_in_log: true,
            unattributed_cost_incomplete: integration.unattributed_spend_unknown(),
            amendments,
        }
    }
}

fn quoted(text: &str, max: usize) -> String {
    let end = (0..=max.min(text.len()))
        .rev()
        .find(|end| text.is_char_boundary(*end))
        .unwrap_or(0);
    let kept = text.get(..end).unwrap_or_default();
    let mut out = String::with_capacity(kept.len() + 2);
    out.push('"');
    for c in kept.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            c => out.push(c),
        }
    }
    out.push('"');
    if end < text.len() {
        out.push('…');
    }
    out
}

fn amendment_row<'a>(
    record: &crate::topology::events::PlanAmended,
    name: impl Fn(crate::topology::registry::TaskKey) -> Option<&'a str>,
) -> String {
    use crate::topology::events::{AmendOp, AmendmentAuthor};

    let via = match &record.author {
        AmendmentAuthor::Human { via } => via,
    };
    let mut tasks = record
        .ops
        .iter()
        .take(8)
        .map(|op| match op {
            AmendOp::EditSpec { key, .. } => {
                name(*key).map_or_else(|| format!("k{}", key.0), |id| quoted(id, 64))
            }
        })
        .collect::<Vec<_>>()
        .join(", ");
    if record.ops.len() > 8 {
        let _ = write!(tasks, ", and {} more", record.ops.len() - 8);
    }
    let mut row = format!(
        "{} [human via {}] {tasks}",
        quoted(&record.amendment.0, 64),
        quoted(via, 40)
    );
    if !record.basis.is_empty() {
        let _ = write!(row, " — {}", quoted(&record.basis, 120));
    }
    row
}

fn derived_blocked(
    fold: &crate::topology::fold::TopologyFold,
) -> BTreeMap<crate::topology::registry::TaskKey, crate::topology::registry::TaskKey> {
    use crate::topology::fold::TaskState as Topology;

    let Some(registry) = fold.registry() else {
        return BTreeMap::new();
    };
    let failed = |key| fold.task_state(key) == Some(Topology::Failed);
    let mut closure = std::collections::BTreeSet::new();
    loop {
        let before = closure.len();
        for entry in registry.entries() {
            if fold.task_state(entry.key) == Some(Topology::Pending)
                && entry
                    .deps
                    .iter()
                    .any(|dep| failed(*dep) || closure.contains(dep))
            {
                closure.insert(entry.key);
            }
        }
        if closure.len() == before {
            break;
        }
    }
    closure
        .iter()
        .filter_map(|key| {
            registry
                .get(*key)?
                .deps
                .iter()
                .find(|dep| failed(**dep) || closure.contains(*dep))
                .map(|dep| (*key, *dep))
        })
        .collect()
}

fn interrupted_record(
    interrupted: &crate::topology::events::AttemptInterrupted4,
    started: Option<&crate::topology::events::AttemptStarted4>,
) -> AttemptRecord {
    let unobserved = crate::ir::Outcome {
        status: crate::ir::OutcomeStatus::AgentError,
        diff: String::new(),
        detail: None,
        session_id: None,
        usage: None,
        cost_usd: None,
        transcript_path: std::path::PathBuf::new(),
        duration: Duration::ZERO,
    };
    let failure = super::classify::interrupted_failure(interrupted.detail.clone());
    let mut record = super::classify::attempt_record(
        interrupted.attempt.0,
        super::classify::AttemptFacts {
            tier: started.map_or(crate::ir::Tier::Small, |started| started.binding.tier),
            model: started.map_or("", |started| started.binding.model.as_str()),
            pool: started.and_then(|started| started.pool.clone()),
            resumed: started.is_some_and(|started| started.resume_session.is_some()),
            outcome: &unobserved,
            reviews: &[],
            failure: Some(&failure),
            feedback: super::classify::FeedbackCarrier::AttemptRecord,
        },
    );
    if started.is_none() {
        record.tier.clear();
    }
    record
}

pub(super) struct ReportHeader<'a> {
    pub(super) run_id: &'a str,
    pub(super) branch: &'a str,
    pub(super) gates: Vec<String>,
    pub(super) gates_from_config: bool,
    pub(super) warnings: Vec<String>,
    pub(super) running: bool,
    pub(super) interrupted: bool,
}

#[deny(clippy::indexing_slicing)]
pub(super) fn build_report(header: ReportHeader<'_>, plan: &Plan, state: &RunState) -> RunReport {
    let ReportHeader {
        run_id,
        branch,
        gates,
        gates_from_config,
        mut warnings,
        running,
        interrupted,
    } = header;
    let settled = settle(plan, &state.states, running);
    let mut tasks: Vec<TaskReport> = Vec::with_capacity(plan.tasks.len());
    for index in state
        .order
        .iter()
        .copied()
        .chain((0..plan.tasks.len()).filter(|i| !state.order.contains(i)))
    {
        match (
            plan.tasks.get(index),
            settled.get(index),
            state.progress.get(index),
        ) {
            (Some(task), Some(settled), Some(progress)) => {
                tasks.push(task_report(task, settled, progress, running));
            }
            _ => warnings.push(format!(
                "the run's state names task position {index}, which its plan ({} task(s)) or its \
                 state ({} row(s)) does not hold; this report has no row for it, and its spend, \
                 if any, is not in the total",
                plan.tasks.len(),
                state.progress.len()
            )),
        }
    }
    let total_cost_usd = total_of(&tasks);
    let pool_drain = capacity::drain_of(state.progress.iter().flat_map(|p| p.records.iter()))
        .into_iter()
        .map(|(pool, spend)| PoolDrainRow {
            pool,
            attempts: spend.attempts,
            cost_usd: spend.usd,
            unpriced: spend.unpriced,
        })
        .collect();
    RunReport {
        run_id: run_id.to_owned(),
        branch: branch.to_owned(),
        gates,
        gates_from_config,
        warnings,
        tasks,
        halted_at: state.halted_at.clone(),
        questions: state.questions.clone(),
        budget_stop: state.budget_stop.clone(),
        total_cost_usd,
        pool_drain,
        running,
        interrupted,
        questions_in_log: false,
        unattributed_cost_incomplete: false,
        amendments: Vec::new(),
    }
}

fn settle(plan: &Plan, states: &[TaskState], running: bool) -> Vec<TaskState> {
    let tasks = &plan.tasks;
    let mut settled = states.to_vec();
    loop {
        let mut changed = false;
        for index in 0..tasks.len() {
            if settled[index] != TaskState::Pending {
                continue;
            }
            let blocker = tasks[index].depends_on.iter().find(|dep| {
                tasks
                    .iter()
                    .position(|t| t.id == **dep)
                    .is_some_and(|j| blocks_dependents(&settled[j], running))
            });
            if let Some(blocker) = blocker {
                settled[index] = TaskState::Blocked(blocker.to_string());
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    if !running {
        for state in &mut settled {
            if *state == TaskState::Pending {
                *state = TaskState::Skipped;
            }
        }
    }
    settled
}

fn blocks_dependents(state: &TaskState, running: bool) -> bool {
    match state {
        TaskState::Done(_) => false,
        TaskState::Pending | TaskState::Deferred => !running,
        TaskState::AwaitingInput(_)
        | TaskState::Failed { .. }
        | TaskState::Blocked(_)
        | TaskState::Skipped => true,
    }
}

pub(super) fn last_reason(progress: &Progress) -> String {
    progress
        .records
        .last()
        .and_then(|r| r.failure.as_ref())
        .map(|f| f.reason.clone())
        .or_else(|| {
            progress
                .feedback
                .iter()
                .rev()
                .find(|f| !f.human)
                .map(|f| f.summary.clone())
        })
        .unwrap_or_else(|| "no attempt on record".to_owned())
}

pub(super) fn task_report(
    task: &Task,
    state: &TaskState,
    progress: &Progress,
    running: bool,
) -> TaskReport {
    let records = &progress.records;
    let last = records.last();
    TaskReport {
        id: task.id.to_string(),
        title: task.title.clone(),
        model: last.map(|r| r.model.clone()).unwrap_or_default(),
        status: match state {
            TaskState::Done(sha) => TaskRunStatus::Committed { sha: sha.clone() },
            TaskState::Failed { kind, reason } => TaskRunStatus::Failed {
                kind: *kind,
                reason: reason.clone(),
            },
            TaskState::AwaitingInput(question) => TaskRunStatus::Parked {
                question: question.to_string(),
                reason: last_reason(progress),
            },
            TaskState::Blocked(by) => TaskRunStatus::Blocked { by: by.clone() },
            TaskState::Deferred | TaskState::Pending => match &progress.in_flight {
                Some(flight) if running => TaskRunStatus::Running {
                    attempt: flight.attempt,
                    tier: flight.tier.clone(),
                    model: flight.model.clone(),
                },
                None if running => TaskRunStatus::Queued,
                _ => TaskRunStatus::Skipped,
            },
            TaskState::Skipped => TaskRunStatus::Skipped,
        },
        duration: records.iter().map(|r| r.duration).sum(),
        cost_usd: sum_opt(records.iter().map(|r| r.cost_usd)),
        review_models: {
            let mut seen: Vec<String> = Vec::new();
            for model in records.iter().flat_map(AttemptRecord::review_models) {
                if !seen.contains(&model) {
                    seen.push(model);
                }
            }
            seen
        },
        review_cost_usd: sum_opt(records.iter().map(AttemptRecord::review_cost_usd)),
        review_cost_incomplete: records.iter().any(AttemptRecord::review_cost_incomplete),
        session_id: last.and_then(|r| r.session_id.clone()),
        attempts: records.clone(),
    }
}

pub(super) fn total_of(tasks: &[TaskReport]) -> f64 {
    tasks
        .iter()
        .filter_map(TaskReport::total_cost_usd)
        .fold(0.0, |total, cost| total + cost)
}

pub(super) fn sum_opt(values: impl Iterator<Item = Option<f64>>) -> Option<f64> {
    let mut total: Option<f64> = None;
    for value in values.flatten() {
        total = Some(total.unwrap_or(0.0) + value);
    }
    total
}

pub fn topo_order(plan: &Plan) -> Vec<usize> {
    let mut done = vec![false; plan.tasks.len()];
    let mut order = Vec::with_capacity(plan.tasks.len());
    let index_of = |id: &str| plan.tasks.iter().position(|t| t.id.as_str() == id);
    while order.len() < plan.tasks.len() {
        let mut advanced = false;
        for i in 0..plan.tasks.len() {
            if done[i] {
                continue;
            }
            let ready = plan.tasks[i]
                .depends_on
                .iter()
                .all(|d| index_of(d.as_str()).is_none_or(|j| done[j]));
            if ready {
                done[i] = true;
                order.push(i);
                advanced = true;
                break;
            }
        }
        if !advanced {
            for (i, flag) in done.iter_mut().enumerate() {
                if !*flag {
                    *flag = true;
                    order.push(i);
                }
            }
        }
    }
    order
}

impl RunReport {
    fn switched_the_checkout(&self) -> bool {
        !self.questions_in_log
    }

    pub(crate) fn budget_resume_command(run_id: &str) -> Option<String> {
        util::terminal::resume_command(run_id, " --budget <usd>")
    }

    pub(crate) fn budget_stop_resume_command(
        run_id: &str,
        stopped_at: Option<events::BudgetKind>,
    ) -> Option<String> {
        match stopped_at {
            Some(events::BudgetKind::Run) => Self::budget_resume_command(run_id),
            Some(events::BudgetKind::Task) | None => util::terminal::resume_command(run_id, ""),
        }
    }

    pub(crate) fn budget_stop_resume_note(
        stopped_at: Option<events::BudgetKind>,
    ) -> Option<&'static str> {
        match stopped_at {
            Some(events::BudgetKind::Run) => None,
            Some(events::BudgetKind::Task) | None => Some(
                "note: a run ceiling given on an earlier command line \
                 and a config given to an earlier resume are not kept by this resume; \
                 to keep them, give them again on this command",
            ),
        }
    }

    pub fn render(&self) -> String {
        let mut out = util::terminal::TerminalLines::default();
        out.push(format_args!(
            "run: {}",
            util::terminal::display_run_id(&self.run_id)
        ));
        if self.switched_the_checkout() {
            out.push(format_args!(
                "branch: {} (return with: git switch -)",
                self.branch
            ));
        } else {
            out.push(format_args!("branch: {}", self.branch));
        }
        if self.gates.is_empty() {
            out.push(format_args!("gates: none"));
        } else {
            out.push(format_args!(
                "gates: {} [{}]",
                self.gates.join(", "),
                if self.gates_from_config {
                    "from config"
                } else {
                    "derived"
                }
            ));
        }
        for warning in &self.warnings {
            out.push(format_args!("warning: {warning}"));
        }
        for task in &self.tasks {
            match &task.status {
                TaskRunStatus::Committed { sha } => {
                    let partial = if task.review_cost_incomplete { "?" } else { "" };
                    let review = match (task.review_models.as_slice(), task.review_cost_usd) {
                        ([], _) if task.review_cost_incomplete => " + review $?".to_owned(),
                        ([], _) => String::new(),
                        (models, Some(cost)) => {
                            format!(" + review {} ${cost:.4}{partial}", models.join(", "))
                        }
                        (models, None) => format!(" + review {} $?", models.join(", ")),
                    };
                    let worker = match task.cost_usd {
                        Some(cost) => format!("${cost:.4}"),
                        None => "$?".to_owned(),
                    };
                    out.push(format_args!(
                        "  {}: committed {sha} — {} [{}] ({:.1}s, {} {worker}{review})",
                        task.id,
                        task.title,
                        task.trail(),
                        task.duration.as_secs_f64(),
                        task.model,
                    ));
                }
                TaskRunStatus::Failed { reason, .. } => {
                    out.push(format_args!(
                        "  {}: FAILED [{}] — {reason}",
                        task.id,
                        task.trail()
                    ));
                }
                TaskRunStatus::Parked { question, reason } => {
                    out.push(format_args!(
                        "  {}: PARKED on {question} [{}] — {reason}",
                        task.id,
                        task.trail()
                    ));
                }
                TaskRunStatus::Blocked { by } => {
                    out.push(format_args!("  {}: blocked by `{by}`", task.id));
                }
                TaskRunStatus::Skipped => {
                    let ending = if self.interrupted {
                        "run interrupted"
                    } else {
                        "run halted"
                    };
                    out.push(format_args!("  {}: skipped ({ending})", task.id));
                }
                TaskRunStatus::Running {
                    attempt,
                    tier,
                    model,
                } => {
                    out.push(format_args!(
                        "  {}: running now — attempt {attempt} on {tier} ({model})",
                        task.id
                    ));
                }
                TaskRunStatus::Queued => {
                    out.push(format_args!("  {}: queued", task.id));
                }
                TaskRunStatus::Unknown => {
                    out.push(format_args!(
                        "  {}: status not recognised by this version of upstroke",
                        task.id
                    ));
                }
            }
        }
        let open: Vec<&QuestionRecord> = self.questions.iter().filter(|q| q.is_open()).collect();
        if !open.is_empty() {
            out.push(format_args!("open questions ({}):", open.len()));
            for record in open {
                out.push(format_args!(
                    "  {} [{}] — {}",
                    record.question.id,
                    record.question.kind,
                    util::head(
                        record
                            .question
                            .context
                            .lines()
                            .next()
                            .unwrap_or("(no context)"),
                        120
                    )
                ));
            }
            if self.questions_in_log {
                out.push(format_args!(
                    "  each is in the run's log: `upstroke answer <question id>` shows and \
                     answers it"
                ));
            } else {
                let payloads = std::path::Path::new(".upstroke")
                    .join("runs")
                    .join(&self.run_id)
                    .join("questions")
                    .display()
                    .to_string();
                out.push(format_args!(
                    "  payloads: {}",
                    util::terminal::display_run_id(&payloads)
                ));
            }
        }
        self.push_amendments(&mut out);
        out.push(format_args!(
            "total: ${:.4}{} (api-equivalent)",
            self.total_cost_usd,
            if self.total_is_floor() { "?" } else { "" }
        ));
        if self.running {
            out.push(format_args!(
                "run in progress: {} task(s) committed so far on {}",
                self.committed_count(),
                self.branch
            ));
            return out.into_string();
        }
        if self.interrupted {
            out.push(format_args!(
                "run interrupted: {} task(s) committed so far on {}",
                self.committed_count(),
                self.branch
            ));
            return out.into_string();
        }
        match self.outcome() {
            RunOutcome::Halted => {
                out.push(format_args!(
                    "run halted at `{}`; completed tasks are committed on {}",
                    self.halted_at.as_deref().unwrap_or("?"),
                    self.branch
                ));
            }
            RunOutcome::BudgetExceeded => {
                let stopped = self.budget_stop.as_ref().map_or_else(
                    || "run stopped at a budget it did not record".to_owned(),
                    |stop| {
                        format!(
                            "run stopped at its budget: [budgets] {} = ${:.4}, reported spend \
                             ${:.4}",
                            stop.budget, stop.limit_usd, stop.spent_usd
                        )
                    },
                );
                let kind = self.budget_stop.as_ref().map(|stop| stop.budget);
                match Self::budget_stop_resume_command(&self.run_id, kind) {
                    Some(command) => {
                        out.push(format_args!(
                            "{stopped}. Committed tasks are on {}; raise the ceiling and continue \
                             with:",
                            self.branch
                        ));
                        out.push(format_args!("    {command}"));
                        let note =
                            Self::budget_stop_resume_note(kind).filter(|_| self.questions_in_log);
                        if let Some(note) = note {
                            out.push(format_args!("{note}"));
                        }
                    }
                    None => {
                        out.push(format_args!(
                            "{stopped}. Committed tasks are on {}; raise the ceiling before \
                             resuming.",
                            self.branch
                        ));
                        let refusal = if self.questions_in_log {
                            util::terminal::schema_4_non_shell_safe_resume_note(&self.run_id)
                        } else {
                            util::terminal::non_shell_safe_resume_note(&self.run_id)
                        };
                        out.push(format_args!("{refusal}"));
                    }
                }
            }
            RunOutcome::Parked => {
                out.push(format_args!(
                    "run ended with {} task(s) parked on unanswered questions: {}",
                    self.parked_tasks().len(),
                    self.parked_tasks().join(", ")
                ));
            }
            RunOutcome::Complete => {
                let committed = self.committed_count();
                out.push(format_args!(
                    "run complete: {committed} task(s) committed on {}",
                    self.branch
                ));
            }
        }
        out.into_string()
    }

    pub fn render_ledger(&self) -> String {
        let mut out = util::terminal::TerminalLines::default();
        let money = |value: Option<f64>| match value {
            Some(amount) => format!("${amount:.4}"),
            None => "—".to_owned(),
        };
        let partial = |rendered: String, incomplete: bool| {
            if incomplete && rendered != "—" {
                format!("{rendered}?")
            } else {
                rendered
            }
        };
        let rows: Vec<[String; 6]> = self
            .tasks
            .iter()
            .map(|task| {
                [
                    task.id.clone(),
                    task.attempts.len().to_string(),
                    if task.trail().is_empty() {
                        "—".to_owned()
                    } else {
                        task.trail()
                    },
                    partial(money(task.cost_usd), task.cost_incomplete()),
                    partial(money(task.review_cost_usd), task.review_cost_incomplete),
                    partial(
                        money(task.total_cost_usd()),
                        task.cost_incomplete() || task.review_cost_incomplete,
                    ),
                ]
                .map(util::terminal::one_line)
            })
            .collect();
        let headers = ["task", "attempts", "trail", "worker", "review", "total"];
        let mut widths = headers.map(|header| header.chars().count());
        for row in &rows {
            for (width, cell) in widths.iter_mut().zip(row) {
                *width = (*width).max(cell.chars().count());
            }
        }
        let line = |cells: &[String; 6]| {
            let mut rendered = String::from("  ");
            for (index, (cell, width)) in cells.iter().zip(widths).enumerate() {
                let pad = width.saturating_sub(cell.chars().count());
                let _ = write!(rendered, "{cell}{:pad$}", "", pad = pad);
                if index + 1 < cells.len() {
                    rendered.push_str("  ");
                }
            }
            rendered.trim_end().to_owned()
        };

        out.push(format_args!("ledger:"));
        out.push(format_args!("{}", line(&headers.map(str::to_owned))));
        for row in &rows {
            out.push(format_args!("{}", line(row)));
        }
        out.push(format_args!(
            "  total ${:.4}{} (api-equivalent; subscription spend is notional — §13)",
            self.total_cost_usd,
            if self.total_is_floor() { "?" } else { "" }
        ));
        if self.total_is_floor() {
            out.push(format_args!(
                "  `?` marks a figure missing an attempt or a review pass whose route reports no \
                 spend, or one the engine was killed inside — a floor, not a total (§13)"
            ));
        }
        if self.pool_drain.is_empty() {
            out.push(format_args!(
                "  per-pool drain: no pool is connected for the agents this run used — run \
                 `upstroke connect`"
            ));
        } else {
            out.push(format_args!("  per-pool drain:"));
            for row in &self.pool_drain {
                let spend = match row.cost_usd {
                    Some(cost) if row.unpriced > 0 => format!("${cost:.4}?"),
                    Some(cost) => format!("${cost:.4}"),
                    None => "— (this route reports no spend)".to_owned(),
                };
                out.push(format_args!(
                    "    {}: {} attempt(s), {spend}",
                    row.pool, row.attempts
                ));
            }
        }
        if let Some(stop) = &self.budget_stop {
            out.push(format_args!(
                "  stopped by [budgets] {} = ${:.4} before `{}` (§13)",
                stop.budget, stop.limit_usd, stop.task
            ));
        }
        out.into_string()
    }

    #[must_use]
    pub fn render_amendments(&self) -> String {
        let mut out = util::terminal::TerminalLines::default();
        self.push_amendments(&mut out);
        out.into_string()
    }

    fn push_amendments(&self, out: &mut util::terminal::TerminalLines) {
        if self.amendments.is_empty() {
            return;
        }
        out.push(format_args!("amendments ({}):", self.amendments.len()));
        for row in &self.amendments {
            out.push(format_args!("  {row}"));
        }
    }
}

#[cfg(test)]
mod tests;
