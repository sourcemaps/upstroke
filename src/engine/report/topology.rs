use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::time::Duration;

use crate::capacity;
use crate::events::{self, AttemptRecord, ReviewPassOutcome, ReviewRecord};
use crate::interaction::QuestionRecord;
use crate::ir::{Question, TaskId};
use crate::ladder::FailureKind;

use super::{PoolDrainRow, RunReport, TaskReport, TaskRunStatus, sum_opt, total_of};

impl RunReport {
    #[must_use]
    pub(crate) fn from_topology(
        fold: &crate::topology::fold::TopologyFold,
        events: &[crate::topology::events::TopologyEvent],
        mut warnings: Vec<String>,
    ) -> Self {
        use crate::events::RunOutcome as Finished;
        use crate::topology::events::{
            AttemptCharged, AttemptNumber, AttemptStarted4, GenerationId, PlanAmended, SequenceId,
            TopologyEventBody,
        };
        use crate::topology::fold::{GenerationClass, TaskState as Topology};
        use crate::topology::registry::TaskKey;

        let mut merged: BTreeMap<TaskKey, String> = BTreeMap::new();
        let mut records: BTreeMap<TaskKey, Vec<AttemptRecord>> = BTreeMap::new();
        // An attempt's start leaves this map when a row is made for the attempt.
        let mut starts: BTreeMap<(TaskKey, GenerationId, AttemptNumber), &AttemptStarted4> =
            BTreeMap::new();
        let mut charges: BTreeMap<(TaskKey, GenerationId, AttemptNumber), &AttemptCharged> =
            BTreeMap::new();
        // Every task with a charged attempt, whether or not the log has settled it.
        let mut charged: BTreeSet<TaskKey> = BTreeSet::new();
        let mut verifying: Option<(SequenceId, TaskKey)> = None;
        // Each cut-off pass of a charge, with the task the log charges it to.
        let mut cut_off: Vec<(Option<TaskKey>, &ReviewRecord)> = Vec::new();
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
                    starts.remove(&(data.key, data.generation, data.attempt));
                    records
                        .entry(data.key)
                        .or_default()
                        .push(data.record.as_ref().clone());
                }
                TopologyEventBody::AttemptInterrupted { data } => {
                    let identity = (data.key, data.generation, data.attempt);
                    let started = starts.remove(&identity);
                    if started.is_none() {
                        warnings.push(format!(
                            "the log settles attempt {} of task key {} (generation {}) \
                             interrupted without recording its start, so its row names no tier \
                             or model; what it spent beyond any price in that row is unknown and \
                             this report's total is a floor",
                            data.attempt.0, data.key.0, data.generation.0
                        ));
                    }
                    let record = interrupted_record(data, started);
                    records
                        .entry(data.key)
                        .or_default()
                        .push(with_charge(record, charges.remove(&identity)));
                }
                TopologyEventBody::AttemptCharged { data } => {
                    cut_off.extend(cut_off_pass(&data.reviews).map(|pass| (Some(data.key), pass)));
                    charged.insert(data.key);
                    charges.insert((data.key, data.generation, data.attempt), data);
                }
                TopologyEventBody::MergeVerificationStarted { data } => {
                    verifying = Some((data.sequence, data.candidate.key));
                }
                TopologyEventBody::MergeVerificationCharged { data } => {
                    let key = verifying
                        .filter(|(sequence, _)| *sequence == data.sequence)
                        .map(|(_, key)| key);
                    cut_off.extend(cut_off_pass(&data.reviews).map(|pass| (key, pass)));
                }
                TopologyEventBody::CandidatePrepared { data } => {
                    let attempt = AttemptNumber(data.attempt.attempt);
                    starts.remove(&(data.key, data.generation, attempt));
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
        // Nothing but its interruption can settle a charged attempt, so a charge the log has not
        // settled yet already makes the row its interruption will.
        for (identity, charge) in charges {
            let started = starts.remove(&identity);
            if started.is_none() {
                warnings.push(format!(
                    "the log charges attempt {} of task key {} (generation {}) without recording \
                     its start, so its row names no tier or model; what it spent beyond any price \
                     in that row is unknown and this report's total is a floor",
                    charge.attempt.0, charge.key.0, charge.generation.0
                ));
            }
            let record = unsettled_record(
                charge.attempt,
                "the attempt ended without a record, and the log does not hold its interruption \
                 yet"
                .to_owned(),
                started,
            );
            records
                .entry(charge.key)
                .or_default()
                .push(with_charge(record, Some(charge)));
        }
        // Only a failed lineage closes a generation over an attempt the log neither settles nor
        // charges. An attempt that is still running has an open generation and gets no row.
        for ((key, generation, attempt), started) in starts {
            let closed = fold.task(key).is_some_and(|task| {
                task.generations.iter().any(|folded| {
                    folded.id == generation && folded.class == GenerationClass::Closed
                })
            });
            if closed {
                records.entry(key).or_default().push(unsettled_record(
                    attempt,
                    "the attempt's lineage failed while it ran, and what it spent is unknown"
                        .to_owned(),
                    Some(started),
                ));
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
            // A charge does not say whether a review it does not hold had started, so where the task
            // has reviews, the reviews' price is a lower bound.
            let review_cost_incomplete = attempts.iter().any(AttemptRecord::review_cost_incomplete)
                || (entry.reviews.enabled && charged.contains(&entry.key))
                || integration.spend_unknown(entry.key)
                || cut_off.iter().any(|(key, _)| *key == Some(entry.key));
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
        // The drain already holds a cut-off pass at its known price; this adds only its mark.
        for pool in cut_off.iter().filter_map(|(_, pass)| pass.pool.as_ref()) {
            let spend = drain.entry(pool.clone()).or_default();
            spend.unpriced = spend.unpriced.saturating_add(1);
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
        if budget_stop.is_some() && started.is_some_and(|run| run.limits.max_parallel > 1) {
            warnings.push(
                "the budget stop did not cut off work already started: with `max_parallel` above \
                 one, that work, its later review passes and re-asks included, can take this \
                 run's total above what had been spent at the stop, by an amount not known then"
                    .to_owned(),
            );
        }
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

pub(super) fn quoted(text: &str, max: usize) -> String {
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

pub(super) fn amendment_row<'a>(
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

pub(super) fn interrupted_record(
    interrupted: &crate::topology::events::AttemptInterrupted4,
    started: Option<&crate::topology::events::AttemptStarted4>,
) -> AttemptRecord {
    unsettled_record(interrupted.attempt, interrupted.detail.clone(), started)
}

/// The last of a charge's passes, if it counts as cut off: recorded as unavailable, with a price.
/// A pass that was still running is recorded that way, at what its processes had reported so far,
/// and so is one that had ended without a verdict. The log does not say which it was, so either
/// one's price is taken for a lower bound. A pass without a price is already marked as unknown.
pub(crate) fn cut_off_pass(reviews: &[ReviewRecord]) -> Option<&ReviewRecord> {
    reviews
        .last()
        .filter(|pass| pass.outcome == ReviewPassOutcome::Unavailable && pass.cost_usd.is_some())
}

/// `record` with the price and the review passes its attempt's charge holds. Without a charge it
/// stays as it is.
fn with_charge(
    mut record: AttemptRecord,
    charge: Option<&crate::topology::events::AttemptCharged>,
) -> AttemptRecord {
    if let Some(charge) = charge {
        record.cost_usd = charge.cost_usd;
        record.reviews.clone_from(&charge.reviews);
    }
    record
}

fn unsettled_record(
    attempt: crate::topology::events::AttemptNumber,
    detail: String,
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
    let failure = super::super::classify::interrupted_failure(detail);
    let mut record = super::super::classify::attempt_record(
        attempt.0,
        super::super::classify::AttemptFacts {
            tier: started.map_or(crate::ir::Tier::Small, |started| started.binding.tier),
            model: started.map_or("", |started| started.binding.model.as_str()),
            pool: started.and_then(|started| started.pool.clone()),
            resumed: started.is_some_and(|started| started.resume_session.is_some()),
            outcome: &unobserved,
            reviews: &[],
            failure: Some(&failure),
            feedback: super::super::classify::FeedbackCarrier::AttemptRecord,
        },
    );
    if started.is_none() {
        record.tier.clear();
    }
    record
}
