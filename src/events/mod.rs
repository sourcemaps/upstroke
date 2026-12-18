// LEGACY-EFFECT: this module is in the frozen legacy section of
// `effects/allowlist.toml`, which carries its justification.
#![allow(clippy::disallowed_methods, clippy::disallowed_types)]

use std::fmt;
use std::path::Path;
use std::time::Duration;

use crate::error::UpstrokeError;
use crate::interaction::QuestionRecord;
use crate::ir::{Answer, QuestionId, ResolvedEffortPolicy};
use crate::ladder::{FailureKind, FailureOrigin};
use crate::util;

pub mod log;
mod records;
mod replay;
mod schema;

pub use log::{EventLog, LogTail, read_all};
pub(crate) use log::{ParsedLines, parse_bytes, read_bytes};
pub use records::{
    AttemptParking, AttemptRecord, AttemptStarted, AttemptTransition, BindingSummary,
    BudgetExceeded, BudgetKind, CapacitySnapshot, ChainSummary, DeferWaitElapsed, DesignDefect,
    EffectiveAttribution, Event, EventBody, FailureRecord, GateSummary, LadderEscalated,
    LadderRetry, PoolExhausted, PoolSnapshot, PreparedCommit, QuestionAnswered,
    QuestionAttribution, QuestionRaised, ReviewPassOutcome, ReviewRecord, RunFinished, RunOutcome,
    RunResumed, RunSchemaUpgraded, RunStarted, SelectionOrigin, TaskCommitted, TaskDeferred,
    TaskFailed, TaskParked, UncitedConviction,
};
pub use replay::{Feedback, InFlight, InterruptedAttempt, Progress, Replay, RunState, TaskState};
pub(crate) use schema::{LegacyUnsettledFailure, LegacyUnsettledFailureKind};

pub const SCHEMA_VERSION: u32 = 3;

impl Event {
    pub fn now(body: EventBody) -> Self {
        Self {
            ts: util::rfc3339_utc_now(),
            body,
        }
    }

    pub fn task(&self) -> Option<&str> {
        self.body.task()
    }
}

impl EventBody {
    pub fn task(&self) -> Option<&str> {
        match self {
            Self::AttemptStarted { task, .. }
            | Self::AttemptFinished { task, .. }
            | Self::AttemptInterrupted { task, .. }
            | Self::LadderRetry { task, .. }
            | Self::LadderEscalated { task, .. }
            | Self::TaskDeferred { task, .. }
            | Self::TaskParked { task, .. }
            | Self::TaskCommitted { task, .. }
            | Self::TaskFailed { task, .. }
            | Self::PoolExhausted { task, .. }
            | Self::QuestionRaised { task, .. } => Some(task),
            Self::RunStarted { .. }
            | Self::RunResumed { .. }
            | Self::RunSchemaUpgraded { .. }
            | Self::DeferWaitElapsed { .. }
            | Self::QuestionAnswered { .. }
            | Self::DesignDefect { .. }
            | Self::CapacitySnapshot { .. }
            | Self::BudgetExceeded { .. }
            | Self::RunFinished { .. } => None,
        }
    }

    pub fn kind(&self) -> &'static str {
        match self {
            Self::RunStarted { .. } => "run_started",
            Self::RunResumed { .. } => "run_resumed",
            Self::RunSchemaUpgraded { .. } => "run_schema_upgraded",
            Self::AttemptStarted { .. } => "attempt_started",
            Self::AttemptFinished { .. } => "attempt_finished",
            Self::AttemptInterrupted { .. } => "attempt_interrupted",
            Self::LadderRetry { .. } => "ladder_retry",
            Self::LadderEscalated { .. } => "ladder_escalated",
            Self::TaskDeferred { .. } => "task_deferred",
            Self::DeferWaitElapsed { .. } => "defer_wait_elapsed",
            Self::TaskParked { .. } => "task_parked",
            Self::TaskCommitted { .. } => "task_committed",
            Self::TaskFailed { .. } => "task_failed",
            Self::QuestionRaised { .. } => "question_raised",
            Self::QuestionAnswered { .. } => "question_answered",
            Self::DesignDefect { .. } => "design_defect",
            Self::CapacitySnapshot { .. } => "capacity_snapshot",
            Self::PoolExhausted { .. } => "pool_exhausted",
            Self::BudgetExceeded { .. } => "budget_exceeded",
            Self::RunFinished { .. } => "run_finished",
        }
    }
}

impl AttemptRecord {
    #[must_use]
    pub fn is_successful(&self) -> bool {
        self.failure.is_none() && self.reviews.iter().all(|pass| pass.outcome.passed())
    }

    pub fn review_cost_usd(&self) -> Option<f64> {
        let reported: Vec<f64> = self.reviews.iter().filter_map(|r| r.cost_usd).collect();
        (!reported.is_empty()).then(|| reported.iter().sum())
    }

    pub fn review_cost_incomplete(&self) -> bool {
        self.reviews.iter().any(|r| r.cost_usd.is_none())
    }

    pub fn review_models(&self) -> Vec<String> {
        self.reviews.iter().map(|r| r.model.clone()).collect()
    }
}

impl ReviewPassOutcome {
    pub fn passed(self) -> bool {
        self == Self::Passed
    }
}

impl FailureRecord {
    #[must_use]
    pub const fn shape(&self) -> crate::ladder::FailureShape {
        crate::ladder::FailureShape {
            kind: self.kind,
            origin: self.origin,
        }
    }
}

impl fmt::Display for QuestionAttribution {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::DiscoveredHole => "discovered_hole",
            Self::DesignDefect => "design_defect",
        })
    }
}

impl<'a> EffectiveAttribution<'a> {
    #[must_use]
    pub fn derive(stored: Option<QuestionAttribution>, citation: Option<&'a str>) -> Self {
        match (stored, citation) {
            (None, _) => Self::Unclassified,
            (Some(QuestionAttribution::DesignDefect), Some(citation)) if cited(citation) => {
                Self::Convicted { citation }
            }
            (Some(_), _) => Self::Discovered,
        }
    }

    #[must_use]
    pub fn attribution(self) -> Option<QuestionAttribution> {
        match self {
            Self::Unclassified => None,
            Self::Discovered => Some(QuestionAttribution::DiscoveredHole),
            Self::Convicted { .. } => Some(QuestionAttribution::DesignDefect),
        }
    }
}

#[must_use]
pub fn cited(citation: &str) -> bool {
    !citation.trim().is_empty()
}

impl DesignDefect {
    #[must_use]
    pub fn discovered(question: QuestionId, context: String, answer: String) -> Self {
        Self {
            question,
            context,
            answer,
            attribution: Some(QuestionAttribution::DiscoveredHole),
            citation: None,
        }
    }

    pub fn convicted(
        question: QuestionId,
        context: String,
        answer: String,
        citation: String,
    ) -> Result<Self, UncitedConviction> {
        if !cited(&citation) {
            return Err(UncitedConviction);
        }
        Ok(Self {
            question,
            context,
            answer,
            attribution: Some(QuestionAttribution::DesignDefect),
            citation: Some(citation),
        })
    }

    #[must_use]
    pub fn effective_attribution(&self) -> EffectiveAttribution<'_> {
        EffectiveAttribution::derive(self.attribution, self.citation.as_deref())
    }
}

impl fmt::Display for BudgetKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Run => "run_usd",
            Self::Task => "task_usd",
        })
    }
}

impl InterruptedAttempt {
    pub fn event(&self) -> EventBody {
        EventBody::AttemptInterrupted {
            task: self.task.clone(),
            attempt: self.flight.attempt,
            rung: self.flight.rung,
            profile: self.flight.profile.clone(),
            data: Box::new(AttemptRecord {
                attempt: self.flight.attempt,
                tier: self.flight.tier.clone(),
                model: self.flight.model.clone(),
                pool: self.flight.pool.clone(),
                resumed: false,
                duration: Duration::ZERO,
                cost_usd: None,
                reviews: Vec::new(),
                session_id: None,
                usage: None,
                failure: Some(FailureRecord {
                    kind: FailureKind::Interrupted,
                    origin: FailureOrigin::Worker,
                    reason: "the engine stopped while this attempt was running; whatever it \
                             spent is unknown and nothing judged the result"
                        .to_owned(),
                    detail: None,
                }),
            }),
        }
    }
}

impl RunState {
    pub fn new(task_ids: Vec<String>) -> Self {
        let count = task_ids.len();
        Self {
            task_ids,
            states: vec![TaskState::Pending; count],
            progress: (0..count).map(|_| Progress::default()).collect(),
            questions: Vec::new(),
            order: Vec::new(),
            halted_at: None,
            budget_stop: None,
            finished: None,
        }
    }

    pub fn index_of(&self, task: &str) -> Option<usize> {
        self.task_ids.iter().position(|id| id == task)
    }

    pub fn apply(&mut self, event: &Event) {
        match &event.body {
            EventBody::RunStarted { .. }
            | EventBody::RunSchemaUpgraded { .. }
            | EventBody::DesignDefect { .. }
            | EventBody::CapacitySnapshot { .. }
            | EventBody::PoolExhausted { .. } => {}

            EventBody::BudgetExceeded { data } => {
                self.budget_stop.get_or_insert_with(|| data.clone());
            }

            EventBody::RunResumed { .. } => {
                self.finished = None;
                for progress in &mut self.progress {
                    progress.session = None;
                    progress.resume_next = false;
                }
                for state in &mut self.states {
                    if *state == TaskState::Deferred {
                        *state = TaskState::Pending;
                    }
                }
                self.budget_stop = None;
            }

            EventBody::AttemptStarted {
                task,
                attempt,
                rung,
                profile,
                data,
            } => {
                let Some(index) = self.index_of(task) else {
                    return;
                };
                if !self.order.contains(&index) {
                    self.order.push(index);
                }
                let progress = &mut self.progress[index];
                progress.rung = *rung as usize;
                progress.attempts = *attempt;
                progress.attempts_on_rung = progress.attempts_on_rung.saturating_add(1);
                progress.in_flight = Some(InFlight {
                    attempt: *attempt,
                    rung: *rung,
                    tier: data.tier.clone(),
                    model: data.model.clone(),
                    profile: profile.clone(),
                    pool: data.pool.clone(),
                });
                progress.session = data.resume_session.clone();
            }

            EventBody::AttemptInterrupted { task, data, .. } => {
                let Some(index) = self.index_of(task) else {
                    return;
                };
                let progress = &mut self.progress[index];
                progress.in_flight = None;
                progress.attempts_on_rung = progress.attempts_on_rung.saturating_sub(1);
                progress.session = None;
                progress.resume_next = false;
                progress.records.push((**data).clone());
            }

            EventBody::AttemptFinished {
                task,
                attempt,
                data,
                parking,
                transition,
                ..
            } => {
                let Some(index) = self.index_of(task) else {
                    return;
                };
                {
                    let progress = &mut self.progress[index];
                    progress.in_flight = None;
                    if let Some(session) = &data.session_id {
                        progress.session = Some(session.clone());
                    }
                    progress.records.push((**data).clone());
                }
                if let Some(transition) = transition {
                    self.apply_attempt_transition(task, *attempt, transition);
                }
                if let Some(parking) = parking {
                    self.progress[index].session = None;
                    self.progress[index].resume_next = false;
                    if parking.refund_attempt {
                        self.progress[index].attempts_on_rung =
                            self.progress[index].attempts_on_rung.saturating_sub(1);
                    }
                    self.questions
                        .push(QuestionRecord::open(parking.question.clone()));
                    self.states[index] = TaskState::AwaitingInput(parking.question.id.clone());
                }
            }

            EventBody::LadderRetry {
                task,
                attempt,
                data,
                ..
            } => self.apply_ladder_retry(task, *attempt, data),

            EventBody::LadderEscalated {
                task,
                attempt,
                data,
                ..
            } => self.apply_ladder_escalated(task, *attempt, data),

            EventBody::TaskDeferred { task, data } => self.apply_task_deferred(task, data),

            EventBody::DeferWaitElapsed { .. } => {
                for state in &mut self.states {
                    if *state == TaskState::Deferred {
                        *state = TaskState::Pending;
                    }
                }
            }

            EventBody::TaskParked { task, data } => {
                let Some(index) = self.index_of(task) else {
                    return;
                };
                self.progress[index].session = None;
                self.progress[index].resume_next = false;
                if data.refund_attempt {
                    let progress = &mut self.progress[index];
                    progress.attempts_on_rung = progress.attempts_on_rung.saturating_sub(1);
                }
                self.states[index] = TaskState::AwaitingInput(QuestionId(data.question.clone()));
            }

            EventBody::TaskCommitted { task, data } => {
                let Some(index) = self.index_of(task) else {
                    return;
                };
                self.states[index] = TaskState::Done(data.sha.clone());
            }

            EventBody::TaskFailed { task, data } => self.apply_task_failed(task, data),

            EventBody::QuestionRaised { data, .. } => {
                self.questions
                    .push(QuestionRecord::open(data.question.clone()));
            }

            EventBody::QuestionAnswered { data } => self.answer_question(data),

            EventBody::RunFinished { data } => self.finished = Some(data.clone()),
        }
    }

    fn apply_attempt_transition(
        &mut self,
        task: &str,
        attempt: u32,
        transition: &AttemptTransition,
    ) {
        match transition {
            AttemptTransition::Retry(data) => self.apply_ladder_retry(task, attempt, data),
            AttemptTransition::Escalate(data) => {
                self.apply_ladder_escalated(task, attempt, data);
            }
            AttemptTransition::Defer(data) => self.apply_task_deferred(task, data),
            AttemptTransition::Fail(data) => self.apply_task_failed(task, data),
        }
    }

    fn apply_ladder_retry(&mut self, task: &str, attempt: u32, data: &LadderRetry) {
        let Some(index) = self.index_of(task) else {
            return;
        };
        let progress = &mut self.progress[index];
        progress.feedback.push(Feedback {
            attempt,
            tier: data.tier.clone(),
            summary: data.summary.clone(),
            detail: data.detail.clone(),
            human: false,
        });
        progress.resume_next = data.resume;
    }

    fn apply_ladder_escalated(&mut self, task: &str, attempt: u32, data: &LadderEscalated) {
        let Some(index) = self.index_of(task) else {
            return;
        };
        let progress = &mut self.progress[index];
        progress.feedback.push(Feedback {
            attempt,
            tier: data.tier.clone(),
            summary: data.summary.clone(),
            detail: data.detail.clone(),
            human: false,
        });
        progress.rung = data.to_rung as usize;
        progress.attempts_on_rung = 0;
        progress.session = None;
        progress.resume_next = false;
    }

    fn apply_task_deferred(&mut self, task: &str, data: &TaskDeferred) {
        let Some(index) = self.index_of(task) else {
            return;
        };
        let progress = &mut self.progress[index];
        progress.attempts_on_rung = progress.attempts_on_rung.saturating_sub(1);
        progress.defers = data.defers;
        progress.session = None;
        progress.resume_next = false;
        self.states[index] = TaskState::Deferred;
    }

    fn apply_task_failed(&mut self, task: &str, data: &TaskFailed) {
        let Some(index) = self.index_of(task) else {
            return;
        };
        self.states[index] = TaskState::Failed {
            kind: data.kind,
            reason: data.reason.clone(),
        };
        if data.halts_run {
            self.halted_at.get_or_insert_with(|| task.to_owned());
        }
    }

    fn answer_question(&mut self, data: &QuestionAnswered) {
        let Some(position) = self
            .questions
            .iter()
            .position(|record| record.question.id == data.question)
        else {
            return;
        };
        if !self.questions[position].is_open() {
            return;
        }
        self.questions[position].answer = Some(data.answer.clone());
        let Answer::Answered { text } = &data.answer else {
            return;
        };
        let kind = self.questions[position].question.kind;
        let affected = self.questions[position].question.affected_tasks.clone();
        for task_id in affected {
            let Some(index) = self.index_of(task_id.as_str()) else {
                continue;
            };
            if self.states[index] != TaskState::AwaitingInput(data.question.clone()) {
                continue;
            }
            let progress = &mut self.progress[index];
            let canned = self.questions[position]
                .question
                .options
                .iter()
                .any(|option| option == text);
            if kind != crate::ir::QuestionKind::ApproveSpend && !canned {
                progress.feedback.push(Feedback {
                    attempt: progress.attempts,
                    tier: String::new(),
                    summary: "the operator answered the open question".to_owned(),
                    detail: Some(text.clone()),
                    human: true,
                });
            }
            if kind == crate::ir::QuestionKind::Unblock {
                progress.attempts_on_rung = 0;
            }
            progress.defers = 0;
            progress.resume_next = false;
            self.states[index] = TaskState::Pending;
        }
    }

    pub fn interrupted_attempts(&self) -> Vec<InterruptedAttempt> {
        self.task_ids
            .iter()
            .zip(&self.progress)
            .filter_map(|(task, progress)| {
                progress.in_flight.clone().map(|flight| InterruptedAttempt {
                    task: task.clone(),
                    flight,
                })
            })
            .collect()
    }

    pub fn settle_interrupted(&mut self) -> u32 {
        let dangling = self.interrupted_attempts();
        for interrupted in &dangling {
            self.apply(&Event::now(interrupted.event()));
        }
        u32::try_from(dangling.len()).unwrap_or(u32::MAX)
    }

    pub fn open_questions(&self) -> Vec<&QuestionRecord> {
        self.questions
            .iter()
            .filter(|record| record.is_open())
            .collect()
    }
}

pub(crate) fn normalized_plan_digest(bytes: &[u8]) -> String {
    replay::normalized_plan_digest(bytes)
}

pub(crate) fn recorded_normalized_plan_digest(events: &[Event]) -> Option<&str> {
    replay::recorded_normalized_plan_digest(events)
}

pub fn recorded_gates(events: &[Event]) -> Option<&Vec<GateSummary>> {
    replay::recorded_gates(events)
}

pub fn recorded_effort_policy(events: &[Event]) -> Option<ResolvedEffortPolicy> {
    replay::recorded_effort_policy(events)
}

pub fn recorded_reviews(events: &[Event]) -> Option<&crate::review::ReviewPlan> {
    replay::recorded_reviews(events)
}

pub fn recorded_complete_reviews(events: &[Event]) -> Option<&crate::review::ReviewPlan> {
    replay::recorded_complete_reviews(events)
}

pub fn recorded_chains(events: &[Event]) -> Option<&Vec<ChainSummary>> {
    replay::recorded_chains(events)
}

pub fn started_of<'a>(events: &'a [Event], path: &Path) -> Result<&'a RunStarted, UpstrokeError> {
    replay::started_of(events, path)
}

pub fn replay(
    events: Vec<Event>,
    task_ids: Vec<String>,
    path: &Path,
) -> Result<Replay, UpstrokeError> {
    replay::replay(events, task_ids, path)
}

pub(crate) fn ensure_supported_schema(
    started: &RunStarted,
    events: &[Event],
    path: &Path,
) -> Result<u32, UpstrokeError> {
    schema::ensure_supported_schema(started, events, path)
}

pub(crate) fn legacy_unsettled_failure(
    started_schema: u32,
    events: &[Event],
) -> Option<LegacyUnsettledFailure> {
    schema::legacy_unsettled_failure(started_schema, events)
}

pub(crate) fn validate_review_identity(
    plan: &crate::review::ReviewPlan,
    task_count: usize,
    path: &Path,
) -> Result<(), UpstrokeError> {
    schema::validate_review_identity(plan, task_count, path)
}

#[cfg(test)]
mod tests;

// Inline tests and their scratch-tree helper that directly call
// `clippy::disallowed_methods` (`std::fs::write`, `std::io::Write::write_all`)
// or `clippy::disallowed_types` (`std::fs::OpenOptions`) remain in this
// frozen-legacy allowlisted file so `src/events/tests.rs` and its submodules
// stay `#![forbid(...)]` without pass-through wrappers.
#[cfg(test)]
mod effectful_tests {
    use super::tests::{attempt_started, started};
    use super::*;
    use crate::topology::effects::EventSite;
    use std::fs::OpenOptions;
    use std::io::Write;

    /// A scratch tree for one test, guarded by the token that authorises
    /// its deletion.
    ///
    /// The helper here built `temp_dir()/upstroke-events-<tag>-<pid>` and
    /// pre-cleaned it with a discarded `remove_dir_all` before it had any
    /// claim on the name, then returned a root nothing reclaimed
    /// (`PR64-CLEANUP-003-SCRATCH-PRECLEAN`, `PR7-SCRATCH-FIXTURE-LEAK`).
    /// `acquire` refuses an occupied root rather than emptying it, keys on
    /// a ULID no recycled pid can supply, and reclaims on drop.
    ///
    /// **Bind the guard to a live local**: `let _ = scratch("x")` drops it
    /// at the end of that statement and deletes the fixture.
    fn scratch(tag: &str) -> crate::rundir::scratch_tree::ScratchTree {
        let parent = std::env::temp_dir();
        match crate::rundir::scratch_tree::acquire(&parent, tag) {
            Ok(tree) => tree,
            Err(refusal) => panic!(
                "a scratch tree for `{tag}` under {}: {refusal:?}",
                parent.display()
            ),
        }
    }

    #[test]
    fn a_torn_final_line_is_dropped_but_committed_invalid_events_are_errors() {
        let tree = scratch("torn");
        let dir = tree.path();
        let path = dir.join("events.jsonl");
        let good = serde_json::to_string(&Event::now(started())).expect("serialize");
        let also_good = serde_json::to_string(&Event::now(attempt_started("t1", 1, 0, "small")))
            .expect("serialize");

        let torn = format!("{good}\n{also_good}\n{{\"ts\":\"2026-01-0");
        std::fs::write(&path, &torn).expect("write");
        let mut warnings = Vec::new();
        let events = read_all(&path, &mut warnings).expect("torn tail is recoverable");
        assert_eq!(events.len(), 2);
        assert!(
            warnings.iter().any(|w| w.contains("incomplete final line")),
            "warnings: {warnings:?}"
        );

        let mut invalid_utf8_tail = format!("{good}\n").into_bytes();
        invalid_utf8_tail.extend_from_slice(&[0xf0, 0x9f]);
        std::fs::write(&path, invalid_utf8_tail).expect("write split UTF-8 tail");
        let mut warnings = Vec::new();
        let events = read_all(&path, &mut warnings).expect("split UTF-8 tail is recoverable");
        assert_eq!(events.len(), 1);
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains("2 trailing byte(s)"));

        let corrupt = format!("{good}\nnot json at all\n{also_good}\n");
        std::fs::write(&path, corrupt).expect("write");
        let mut warnings = Vec::new();
        let err = read_all(&path, &mut warnings).expect_err("must not fold a rewritten log");
        assert!(err.to_string().contains("line 2"), "got: {err}");
        assert!(err.to_string().contains("confidently wrong"), "got: {err}");

        let mut invalid: serde_json::Value =
            serde_json::from_str(&also_good).expect("attempt-start JSON");
        invalid["data"]["selection_origin"] = serde_json::json!("unknown");
        let invalid = serde_json::to_string(&invalid).expect("invalid event JSON");
        std::fs::write(&path, format!("{good}\n{invalid}\n")).expect("write invalid tail");
        let mut warnings = Vec::new();
        let err = read_all(&path, &mut warnings).expect_err("semantic errors are not torn tails");
        assert!(err.to_string().contains("line 2"), "got: {err}");
        assert!(err.to_string().contains("unknown variant"), "got: {err}");
        assert!(warnings.is_empty(), "corruption is an error, not a warning");
    }
    #[test]
    fn a_valid_json_event_without_its_commit_newline_is_a_torn_tail() {
        let tree = scratch("uncommitted-valid-tail");
        let dir = tree.path();
        let path = dir.join("events.jsonl");
        let good = serde_json::to_string(&Event::now(started())).expect("serialize");
        let uncommitted = serde_json::to_string(&Event::now(attempt_started("t1", 1, 0, "small")))
            .expect("serialize");
        std::fs::write(&path, format!("{good}\n{uncommitted}")).expect("write uncommitted tail");

        let mut warnings = Vec::new();
        let events = read_all(&path, &mut warnings).expect("uncommitted tail is recoverable");
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].body.kind(), "run_started");
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains("incomplete final line"));
    }
    #[test]
    fn appending_after_a_torn_line_discards_it_rather_than_splicing() {
        let tree = scratch("repair");
        let dir = tree.path();
        let path = dir.join("events.jsonl");
        let good = serde_json::to_string(&Event::now(started())).expect("serialize");
        std::fs::write(&path, format!("{good}\n{{\"ts\":\"trunc")).expect("write");

        let mut warnings = Vec::new();
        let mut log = EventLog::open(EventSite::LegacyOpenLog, &path, &mut warnings).expect("open");
        assert!(
            warnings.iter().any(|w| w.contains("never finished")),
            "the discard is reported, not silent: {warnings:?}"
        );
        log.append(
            EventSite::LegacyAppend,
            attempt_started("t1", 1, 0, "small"),
        )
        .expect("append");

        let mut warnings = Vec::new();
        let events = read_all(&path, &mut warnings).expect("the log is clean again");
        assert_eq!(events.len(), 2, "the good first line and the new one");
        assert_eq!(events[1].body.kind(), "attempt_started");
        assert!(
            warnings.is_empty(),
            "nothing left to warn about: {warnings:?}"
        );
    }
    #[test]
    fn a_log_that_is_nothing_but_a_torn_line_opens_empty() {
        let tree = scratch("alltorn");
        let dir = tree.path();
        let path = dir.join("events.jsonl");
        std::fs::write(&path, "{\"ts\":\"2026").expect("write");

        let mut warnings = Vec::new();
        let mut log = EventLog::open(EventSite::LegacyOpenLog, &path, &mut warnings).expect("open");
        log.append(EventSite::LegacyAppend, started())
            .expect("append");

        let mut warnings = Vec::new();
        let events = read_all(&path, &mut warnings).expect("read");
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].body.kind(), "run_started");
    }
    #[test]
    fn a_tail_never_yields_half_an_event() {
        let tree = scratch("tail");
        let dir = tree.path();
        let path = dir.join("events.jsonl");
        let mut warnings = Vec::new();
        let mut log = EventLog::open(EventSite::LegacyOpenLog, &path, &mut warnings).expect("open");
        log.append(EventSite::LegacyAppend, started())
            .expect("append");

        let mut tail = LogTail::new(path.clone());
        assert_eq!(tail.poll(&mut warnings).expect("poll").len(), 1);
        assert!(tail.poll(&mut warnings).expect("poll").is_empty());

        log.append(
            EventSite::LegacyAppend,
            attempt_started("t1", 1, 0, "small"),
        )
        .expect("append");
        let seen = tail.poll(&mut warnings).expect("poll");
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0].body.kind(), "attempt_started");

        let mut file = OpenOptions::new().append(true).open(&path).expect("open");
        file.write_all(b"{\"ts\":\"2026").expect("partial write");
        assert!(tail.poll(&mut warnings).expect("poll").is_empty());
        assert!(warnings.is_empty(), "not an error, just not finished yet");
    }
}
