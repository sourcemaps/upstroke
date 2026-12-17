#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::path::Path;

use sha2::{Digest, Sha256};

use super::records::{
    AttemptRecord, BudgetExceeded, ChainSummary, Event, EventBody, GateSummary, RunFinished,
    RunStarted,
};
use super::schema;
use crate::error::UpstrokeError;
use crate::interaction::QuestionRecord;
use crate::ir::{QuestionId, ResolvedEffortPolicy};
use crate::ladder::FailureKind;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TaskState {
    Pending,
    Deferred,
    AwaitingInput(QuestionId),
    Done(String),
    Failed { kind: FailureKind, reason: String },
    Blocked(String),
    Skipped,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InFlight {
    pub attempt: u32,
    pub rung: u32,
    pub tier: String,
    pub model: String,
    pub profile: String,
    pub pool: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InterruptedAttempt {
    pub task: String,
    pub flight: InFlight,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Feedback {
    pub attempt: u32,
    pub tier: String,
    pub summary: String,
    pub detail: Option<String>,
    pub human: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Progress {
    pub rung: usize,
    pub attempts_on_rung: u32,
    pub attempts: u32,
    pub session: Option<String>,
    pub resume_next: bool,
    pub feedback: Vec<Feedback>,
    pub defers: u32,
    pub records: Vec<AttemptRecord>,
    pub in_flight: Option<InFlight>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RunState {
    pub task_ids: Vec<String>,
    pub states: Vec<TaskState>,
    pub progress: Vec<Progress>,
    pub questions: Vec<QuestionRecord>,
    pub order: Vec<usize>,
    pub halted_at: Option<String>,
    pub budget_stop: Option<BudgetExceeded>,
    pub finished: Option<RunFinished>,
}

#[derive(Debug)]
pub struct Replay {
    pub state: RunState,
    pub started: RunStarted,
    pub resumes: u32,
    pub events: Vec<Event>,
}

pub(super) fn normalized_plan_digest(bytes: &[u8]) -> String {
    format!("sha256:{:x}", Sha256::digest(bytes))
}

pub(super) fn recorded_normalized_plan_digest(events: &[Event]) -> Option<&str> {
    let mut schema = 0;
    for event in events {
        match &event.body {
            EventBody::RunStarted { data } => {
                schema = data.schema;
                if schema >= 3 {
                    if let Some(digest) = data.normalized_plan_digest.as_deref() {
                        return Some(digest);
                    }
                }
            }
            EventBody::RunSchemaUpgraded { data } => schema = data.to,
            EventBody::RunResumed { data } if schema >= 3 => {
                if let Some(digest) = data.normalized_plan_digest.as_deref() {
                    return Some(digest);
                }
            }
            _ => {}
        }
    }
    None
}

pub(super) fn recorded_gates(events: &[Event]) -> Option<&Vec<GateSummary>> {
    events.iter().find_map(|event| match &event.body {
        EventBody::RunStarted { data } => data.gate_cmds.as_ref(),
        EventBody::RunResumed { data } => data.gates.as_ref(),
        _ => None,
    })
}

pub(super) fn recorded_effort_policy(events: &[Event]) -> Option<ResolvedEffortPolicy> {
    events.iter().find_map(|event| match &event.body {
        EventBody::RunStarted { data } => data.effort_policy,
        EventBody::RunResumed { data } => data.effort_policy,
        _ => None,
    })
}

pub(super) fn recorded_reviews(events: &[Event]) -> Option<&crate::review::ReviewPlan> {
    recorded_complete_reviews(events).or_else(|| {
        events.iter().find_map(|event| match &event.body {
            EventBody::RunStarted { data } => data.reviews.as_ref(),
            EventBody::RunResumed { data } => data.reviews.as_ref(),
            _ => None,
        })
    })
}

pub(super) fn recorded_complete_reviews(events: &[Event]) -> Option<&crate::review::ReviewPlan> {
    let started = events.iter().find_map(|event| match &event.body {
        EventBody::RunStarted { data } => Some(&**data),
        _ => None,
    })?;
    if started.schema >= 3 {
        return started
            .reviews
            .as_ref()
            .filter(|plan| plan.pass_timeout_secs.is_some());
    }

    let mut schema = started.schema;
    events.iter().find_map(|event| match &event.body {
        EventBody::RunSchemaUpgraded { data } if data.from == schema && data.to > schema => {
            schema = data.to;
            None
        }
        EventBody::RunResumed { data } if schema >= 3 => data
            .reviews
            .as_ref()
            .filter(|plan| plan.pass_timeout_secs.is_some()),
        _ => None,
    })
}

pub(super) fn recorded_chains(events: &[Event]) -> Option<&Vec<ChainSummary>> {
    events.iter().find_map(|event| match &event.body {
        EventBody::RunStarted { data }
            if data.chains.iter().all(|chain| chain.bindings.is_some()) =>
        {
            Some(&data.chains)
        }
        EventBody::RunResumed { data } => data.chains.as_ref(),
        _ => None,
    })
}

pub(super) fn started_of<'a>(
    events: &'a [Event],
    path: &Path,
) -> Result<&'a RunStarted, UpstrokeError> {
    events
        .iter()
        .find_map(|event| match &event.body {
            EventBody::RunStarted { data } => Some(&**data),
            _ => None,
        })
        .ok_or_else(|| UpstrokeError::EventLog {
            path: path.to_path_buf(),
            message: "no run_started event — this log never recorded how the run began, so \
                      there is nothing to verify a resume against"
                .to_owned(),
        })
}

pub(super) fn replay(
    events: Vec<Event>,
    task_ids: Vec<String>,
    path: &Path,
) -> Result<Replay, UpstrokeError> {
    let started = started_of(&events, path)?.clone();
    schema::ensure_supported_schema(&started, &events, path)?;

    let mut state = RunState::new(task_ids);
    let mut resumes = 0;
    for event in &events {
        if matches!(event.body, EventBody::RunResumed { .. }) {
            resumes += 1;
        }
        state.apply(event);
    }
    Ok(Replay {
        state,
        started,
        resumes,
        events,
    })
}
