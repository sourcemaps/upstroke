use std::collections::BTreeMap;

use crate::error::UpstrokeError;
use crate::events::{AttemptRecord, RunOutcome};
use crate::interaction::Sleeper;
use crate::ir::{Question, QuestionId, QuestionKind};
use crate::topology::events::{
    Answer4, AttemptNumber, CommitSha, Materialization, SequenceId, SessionId, TopologyEvent,
    TopologyEventBody,
};
use crate::topology::fold::QuestionOrigin;
use crate::topology::registry::TaskKey;
use crate::workspace_manager::WorkspaceManager;

use super::super::attempt::{AttemptJob, AttemptPlans, Judgement, ReviewInputPolicy, ReviewPasses};
use super::super::seams::{IdSource, TimeSource};
use super::super::select::Step;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum LoopBranch {
    IngestAnswers,
    Integration,
    ReadyRetry,
    ReadyDispatch,
    DeferBackoff,
    HardBlock,
    Closure,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Disposition {
    Performed,
    RefusedByCheckpoint,
    NotYetImplemented,
    #[allow(dead_code)]
    NotThisSlice {
        slice: &'static str,
        citation: &'static str,
    },
    /// No branch is `PartlyImplemented` today; the variant stays for future
    /// half-built branches.
    #[allow(dead_code)]
    PartlyImplemented {
        performs: &'static str,
        owes: &'static str,
    },
}

impl LoopBranch {
    pub const ALL: [Self; 7] = [
        Self::IngestAnswers,
        Self::Integration,
        Self::ReadyRetry,
        Self::ReadyDispatch,
        Self::DeferBackoff,
        Self::HardBlock,
        Self::Closure,
    ];

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::IngestAnswers => "ingest answers",
            Self::Integration => "integration",
            Self::ReadyRetry => "ready_retry",
            Self::ReadyDispatch => "ready dispatch",
            Self::DeferBackoff => "defer backoff",
            Self::HardBlock => "hard block",
            Self::Closure => "run-end closure",
        }
    }

    #[must_use]
    pub const fn disposition(self) -> Disposition {
        match self {
            // The concurrent half of closure is PR11 phase 4's, done in the
            // same `close_run`: a halt's vouched identities settles interrupted
            // with their residue; a budget stop drains its pipelines before the
            // closure runs; what is still refused is in-flight work nothing
            // vouches for.
            Self::Closure => Disposition::Performed,
            Self::Integration => Disposition::Performed,
            Self::DeferBackoff => Disposition::Performed,
            // All four clauses: ceiling check, provisional dispatch
            // reservation, dispatch, run one attempt through the Runner and
            // settle.
            Self::ReadyDispatch => Disposition::Performed,
            // "{pipeline} reservation, next attempt in the retained
            // generation", whole: the reservation, `Worktree.Verify`, the
            // retry's `attempt_started`, the attempt itself and its settlement,
            // reached through the same `attempt` and `settle`.
            Self::ReadyRetry => Disposition::Performed,
            Self::HardBlock => Disposition::Performed,
            Self::IngestAnswers => Disposition::Performed,
        }
    }

    #[must_use]
    pub const fn of(step: &Step) -> Option<Self> {
        match step {
            Step::Poisoned => None,
            Step::BudgetExceeded(_) => None,
            Step::Integrate { .. } => Some(Self::Integration),
            Step::Retry { .. } => Some(Self::ReadyRetry),
            Step::Dispatch { .. } | Step::RepairDispatch { .. } => Some(Self::ReadyDispatch),
            Step::Backoff => Some(Self::DeferBackoff),
            Step::HardBlock { .. } => Some(Self::HardBlock),
            Step::Closure(_) => Some(Self::Closure),
            Step::NotStarted | Step::Finished(_) => None,
        }
    }

    #[allow(dead_code)]
    pub fn owes(self, clause: &str) -> UpstrokeError {
        UpstrokeError::Refused {
            message: format!(
                "the schema-4 run loop's `{}` branch reached a case this build does not \
                 implement: {clause}. Nothing was appended for it",
                self.label()
            ),
        }
    }

    pub fn unimplemented(self) -> UpstrokeError {
        match self.disposition() {
            Disposition::PartlyImplemented { performs, owes } => UpstrokeError::Refused {
                message: format!(
                    "the schema-4 run loop's `{}` branch performed {performs}, and this build \
                     does not {owes}",
                    self.label()
                ),
            },
            Disposition::NotThisSlice { slice, citation } => UpstrokeError::Refused {
                message: format!(
                    "the schema-4 run loop's `{}` branch belongs to {slice}, not to this build: \
                     {citation}. No effect was performed and no event was appended",
                    self.label()
                ),
            },
            _ => UpstrokeError::Refused {
                message: format!(
                    "the schema-4 run loop selected its `{}` branch, which this build does not \
                     implement yet; no effect was performed and no event was appended",
                    self.label()
                ),
            },
        }
    }
}

pub struct RunSeams<'a> {
    pub manager: &'a WorkspaceManager,
    pub clock: &'a dyn TimeSource,
    pub sleeper: &'a dyn Sleeper,
    pub runner: &'a dyn crate::runner::Runner,
    pub adapters: &'a dyn crate::agent::AdapterSource,
    pub paths: &'a crate::rundir::RunPaths,
    pub plans: &'a dyn AttemptPlans,
    pub reviews: &'a dyn ReviewPasses,
    pub input_policy: &'a dyn ReviewInputPolicy,
    pub answers: &'a dyn crate::interaction::AnswerSource,
    pub ids: &'a dyn IdSource,
    pub halts_run: bool,
}

#[derive(Debug, Clone)]
pub(super) struct RunAs {
    pub(super) feedback: Vec<crate::events::Feedback>,
    pub(super) attempt: AttemptNumber,
    pub(super) rung: u32,
    pub(super) pool: Option<String>,
    pub(super) resume_session: Option<SessionId>,
    pub(super) announced: bool,
    pub(super) materialized: Option<Materialization>,
}

#[derive(Debug, Clone)]
pub(super) struct OpenAsked {
    pub(super) question: Question,
    pub(super) origin: QuestionOrigin,
    pub(super) key: TaskKey,
    pub(super) binding: Option<Vec<String>>,
}

pub(super) fn chosen_index(options: &[String], text: &str) -> Option<u32> {
    options
        .iter()
        .position(|option| option == text)
        .and_then(|index| u32::try_from(index).ok())
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Brief {
    per_task: BTreeMap<TaskKey, Vec<crate::events::Feedback>>,
}

impl Brief {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn lines(&self, key: TaskKey) -> Vec<crate::events::Feedback> {
        self.per_task.get(&key).cloned().unwrap_or_default()
    }

    pub fn record(&mut self, key: TaskKey, record: &AttemptRecord) {
        let Some(failure) = record.failure.as_ref() else {
            return;
        };
        self.per_task
            .entry(key)
            .or_default()
            .push(crate::events::Feedback {
                attempt: record.attempt,
                tier: record.tier.clone(),
                summary: failure.reason.clone(),
                detail: failure.detail.clone(),
                human: false,
            });
    }

    /// The person's words on an answered question, as the sequential fold reads them
    /// (`events::RunState`'s `question_answered`): words that name none of the question's
    /// options are an instruction from a person for the task's next attempt and its review. A
    /// chosen option, a spend approval, a decline, and a record written before answers kept
    /// their words add nothing.
    pub fn record_answer(
        &mut self,
        kind: QuestionKind,
        options: &[String],
        answered: &crate::topology::events::QuestionAnswered4,
    ) {
        let (Answer4::Answered { .. }, Some(text)) = (&answered.answer, &answered.text) else {
            return;
        };
        if kind == QuestionKind::ApproveSpend || options.iter().any(|option| option == text) {
            return;
        }
        let lines = self.per_task.entry(answered.key).or_default();
        let attempt = lines.last().map_or(0, |line| line.attempt);
        lines.push(crate::events::Feedback {
            attempt,
            tier: String::new(),
            summary: "the operator answered the open question".to_owned(),
            detail: Some(text.clone()),
            human: true,
        });
    }

    /// The person's instructions this task's brief holds, oldest first: the decisions its
    /// review is given (the sequential engine's `decisions`).
    #[must_use]
    pub fn decisions(&self, key: TaskKey) -> Vec<String> {
        self.per_task
            .get(&key)
            .into_iter()
            .flatten()
            .filter(|line| line.human)
            .filter_map(|line| line.detail.clone())
            .collect()
    }

    #[must_use]
    pub fn replay(events: &[TopologyEvent]) -> Self {
        let mut brief = Self::new();
        let mut asked = BTreeMap::new();
        for event in events {
            if let Some(question) = super::super::observe::question_opened_by(event) {
                asked.insert(&question.id, question);
            }
            match &event.body {
                TopologyEventBody::AttemptFinished { data } => {
                    brief.record(data.key, &data.record);
                }
                TopologyEventBody::QuestionAnswered { data } => {
                    if let Some(question) = asked.get(&data.question) {
                        brief.record_answer(question.kind, &question.options, data);
                    }
                }
                _ => {}
            }
        }
        brief
    }
}

#[derive(Debug, Clone)]
pub(super) struct Retained {
    pub(super) tree: String,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct Produced<'a> {
    pub(super) capture: &'a super::super::attempt::Capture,
    pub(super) assessed: &'a super::super::attempt::Assessment,
    pub(super) judgement: &'a Judgement,
}

#[derive(Debug)]
pub enum Retrying {
    Started(Box<AttemptJob>),
    Closed { key: TaskKey },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Progress {
    /// One attempt ran, was judged, and its settlement is durable. Which
    /// settlement is appended depends on `accepted`: a rejected attempt ends at
    /// `attempt_finished`, while an accepted attempt never appends
    /// `attempt_finished` and instead ends at `candidate_prepared` followed by
    /// `task_candidate_created`.
    Settled {
        key: TaskKey,
        accepted: bool,
        spent_attempt: bool,
    },
    GenerationClosed {
        key: TaskKey,
    },
    Integrated {
        key: TaskKey,
        sequence: SequenceId,
        merged_sha: CommitSha,
    },
    Rejected {
        key: TaskKey,
        sequence: SequenceId,
    },
    Unavailable {
        key: TaskKey,
        sequence: SequenceId,
        parked: bool,
    },
    Answered {
        key: TaskKey,
        question: QuestionId,
        declined: bool,
    },
    Asked {
        key: TaskKey,
        question: QuestionId,
    },
    Finished {
        outcome: RunOutcome,
        closed: usize,
        report_written: bool,
        execution_root_removed: bool,
    },
    Waited {
        waited_ms: u64,
        round: u32,
    },
    Waiting {
        slept_ms: u64,
        until_unix: u64,
    },
    BudgetExceeded,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct AwaitedReset {
    pub(super) pool: String,
    pub(super) reset_at: String,
    pub(super) until_unix: u64,
}
