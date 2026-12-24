mod attempts;
mod ids;
mod merge;
mod run;
mod runner;
pub(crate) mod strict;

use serde::{Deserialize, Serialize};

use crate::events::{CapacitySnapshot, DesignDefect, PoolExhausted};
use crate::topology::registry::TaskKey;

pub use self::attempts::{
    AttemptCharged, AttemptFinished4, AttemptInterrupted4, AttemptSettlement, AttemptStarted4,
    CandidateLeaseEffect, CandidatePrepared, DeferWaitElapsed4, FrozenSpawn, GenerationCloseReason,
    GenerationClosed, LeaseDisposition, LeaseGrant, Materialization, RungBinding,
    SettlementTransition, SpawnAdmission, TaskCandidateCreated, TaskDispatched, TaskSpawned,
};
pub use self::ids::{
    AmendmentId, AttemptNumber, CandidateRef, CommitSha, Epoch, GenerationId, GitRef,
    IncarnationId, SequenceId, SessionId,
};
pub use self::merge::{
    AmendOp, AmendmentAuthor, HaltCarrier, InfrastructureKind, MergeLeaseRelease, MergePrepared,
    MergeRejected, MergeVerificationCharged, MergeVerificationInterrupted,
    MergeVerificationStarted, MergeVerificationUnavailable, PlanAmended, PreparedDefect,
    PreparedDisposition, RejectionDisposition, RejectionLeaseEffect, TaskMerged, UnavailableCause,
    UnavailableDefect, UnavailableOutcome, VerificationBasis, VerificationRecord,
    VerificationSource, VerificationVerdict,
};
pub use self::run::{
    Answer4, AnswerDefect, BindingOverride, BudgetExceeded4, BudgetStop, DerivedOutcome,
    FrozenQuestion, QuestionAnswered4, QuestionRaised4, RunFinished4, RunResumed4, RunStarted4,
    TopologyLimits,
};
pub use self::runner::{
    ImageIdentity, MountSourceIdentity, MountSourceKind, RecordedMount, RunnerContract,
    RunnerField, RunnerKind, RunnerPolicy, RunnerRecordDefect,
};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case", deny_unknown_fields)]
pub enum TopologyEventBody {
    RunStarted { data: Box<RunStarted4> },
    RunResumed { data: Box<RunResumed4> },
    TaskSpawned { data: Box<TaskSpawned> },
    TaskDispatched { data: TaskDispatched },
    AttemptStarted { data: AttemptStarted4 },
    AttemptFinished { data: Box<AttemptFinished4> },
    AttemptInterrupted { data: AttemptInterrupted4 },
    GenerationClosed { data: GenerationClosed },
    DeferWaitElapsed { data: DeferWaitElapsed4 },
    CandidatePrepared { data: Box<CandidatePrepared> },
    TaskCandidateCreated { data: TaskCandidateCreated },
    MergeVerificationStarted { data: MergeVerificationStarted },
    MergeVerificationUnavailable { data: MergeVerificationUnavailable },
    MergeVerificationInterrupted { data: MergeVerificationInterrupted },
    MergePrepared { data: Box<MergePrepared> },
    MergeRejected { data: Box<MergeRejected> },
    TaskMerged { data: TaskMerged },
    QuestionRaised { data: QuestionRaised4 },
    QuestionAnswered { data: QuestionAnswered4 },
    BudgetExceeded { data: BudgetExceeded4 },
    RunFinished { data: RunFinished4 },
    CapacitySnapshot { data: CapacitySnapshot },
    PoolExhausted { data: PoolExhausted },
    DesignDefect { data: DesignDefect },
    MergeVerificationCharged { data: MergeVerificationCharged },
    PlanAmended { data: PlanAmended },
    AttemptCharged { data: AttemptCharged },
}

pub const TOPOLOGY_EVENT_KINDS: [&str; 27] = [
    "run_started",
    "run_resumed",
    "task_spawned",
    "task_dispatched",
    "attempt_started",
    "attempt_finished",
    "attempt_interrupted",
    "generation_closed",
    "defer_wait_elapsed",
    "candidate_prepared",
    "task_candidate_created",
    "merge_verification_started",
    "merge_verification_unavailable",
    "merge_verification_interrupted",
    "merge_prepared",
    "merge_rejected",
    "task_merged",
    "question_raised",
    "question_answered",
    "budget_exceeded",
    "run_finished",
    "capacity_snapshot",
    "pool_exhausted",
    "design_defect",
    "merge_verification_charged",
    "plan_amended",
    "attempt_charged",
];

pub const TOPOLOGY_TRANSACTION_KINDS: usize = 24;

impl TopologyEventBody {
    pub fn kind(&self) -> &'static str {
        match self {
            Self::RunStarted { .. } => "run_started",
            Self::RunResumed { .. } => "run_resumed",
            Self::TaskSpawned { .. } => "task_spawned",
            Self::TaskDispatched { .. } => "task_dispatched",
            Self::AttemptStarted { .. } => "attempt_started",
            Self::AttemptFinished { .. } => "attempt_finished",
            Self::AttemptInterrupted { .. } => "attempt_interrupted",
            Self::GenerationClosed { .. } => "generation_closed",
            Self::DeferWaitElapsed { .. } => "defer_wait_elapsed",
            Self::CandidatePrepared { .. } => "candidate_prepared",
            Self::TaskCandidateCreated { .. } => "task_candidate_created",
            Self::MergeVerificationStarted { .. } => "merge_verification_started",
            Self::MergeVerificationUnavailable { .. } => "merge_verification_unavailable",
            Self::MergeVerificationInterrupted { .. } => "merge_verification_interrupted",
            Self::MergePrepared { .. } => "merge_prepared",
            Self::MergeRejected { .. } => "merge_rejected",
            Self::TaskMerged { .. } => "task_merged",
            Self::QuestionRaised { .. } => "question_raised",
            Self::QuestionAnswered { .. } => "question_answered",
            Self::BudgetExceeded { .. } => "budget_exceeded",
            Self::RunFinished { .. } => "run_finished",
            Self::CapacitySnapshot { .. } => "capacity_snapshot",
            Self::PoolExhausted { .. } => "pool_exhausted",
            Self::DesignDefect { .. } => "design_defect",
            Self::MergeVerificationCharged { .. } => "merge_verification_charged",
            Self::PlanAmended { .. } => "plan_amended",
            Self::AttemptCharged { .. } => "attempt_charged",
        }
    }

    pub fn is_transaction(&self) -> bool {
        !matches!(
            self,
            Self::CapacitySnapshot { .. } | Self::PoolExhausted { .. } | Self::DesignDefect { .. }
        )
    }

    pub fn key(&self) -> Option<TaskKey> {
        match self {
            Self::TaskSpawned { data } => Some(data.spawn.key),
            Self::TaskDispatched { data } => Some(data.key),
            Self::AttemptStarted { data } => Some(data.key),
            Self::AttemptFinished { data } => Some(data.key),
            Self::AttemptInterrupted { data } => Some(data.key),
            Self::GenerationClosed { data } => Some(data.key),
            Self::CandidatePrepared { data } => Some(data.key),
            Self::TaskCandidateCreated { data } => Some(data.candidate.key),
            Self::MergeVerificationStarted { data } => Some(data.candidate.key),
            Self::MergePrepared { data } => Some(data.key),
            Self::MergeRejected { data } => Some(data.candidate.key),
            Self::QuestionRaised { data } => Some(data.question.key),
            Self::QuestionAnswered { data } => Some(data.key),
            Self::BudgetExceeded { data } => data.key,
            Self::AttemptCharged { data } => Some(data.key),
            Self::MergeVerificationUnavailable { .. }
            | Self::MergeVerificationInterrupted { .. }
            | Self::MergeVerificationCharged { .. }
            | Self::TaskMerged { .. }
            | Self::RunStarted { .. }
            | Self::RunResumed { .. }
            | Self::DeferWaitElapsed { .. }
            | Self::RunFinished { .. }
            | Self::CapacitySnapshot { .. }
            | Self::PoolExhausted { .. }
            | Self::PlanAmended { .. }
            | Self::DesignDefect { .. } => None,
        }
    }

    pub fn sequence(&self) -> Option<SequenceId> {
        match self {
            Self::MergeVerificationStarted { data } => Some(data.sequence),
            Self::MergeVerificationUnavailable { data } => Some(data.sequence),
            Self::MergeVerificationInterrupted { data } => Some(data.sequence),
            Self::MergePrepared { data } => Some(data.sequence),
            Self::MergeRejected { data } => Some(data.sequence),
            Self::TaskMerged { data } => Some(data.sequence),
            Self::MergeVerificationCharged { data } => Some(data.sequence),
            Self::RunStarted { .. }
            | Self::RunResumed { .. }
            | Self::TaskSpawned { .. }
            | Self::TaskDispatched { .. }
            | Self::AttemptStarted { .. }
            | Self::AttemptFinished { .. }
            | Self::AttemptInterrupted { .. }
            | Self::AttemptCharged { .. }
            | Self::GenerationClosed { .. }
            | Self::DeferWaitElapsed { .. }
            | Self::CandidatePrepared { .. }
            | Self::TaskCandidateCreated { .. }
            | Self::QuestionRaised { .. }
            | Self::QuestionAnswered { .. }
            | Self::BudgetExceeded { .. }
            | Self::RunFinished { .. }
            | Self::CapacitySnapshot { .. }
            | Self::PoolExhausted { .. }
            | Self::PlanAmended { .. }
            | Self::DesignDefect { .. } => None,
        }
    }

    pub fn halt_carrier(&self) -> Option<HaltCarrier> {
        match self {
            Self::AttemptFinished { data } if data.halts_run() => Some(HaltCarrier::TaskFailure {
                key: data.key,
                generation: data.generation,
                attempt: data.attempt,
            }),
            Self::QuestionAnswered { data } if data.halts_run() => {
                Some(HaltCarrier::DeclinedQuestion {
                    key: data.key,
                    question: data.question.clone(),
                })
            }
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TopologyEvent {
    pub ts: String,
    #[serde(flatten)]
    pub body: TopologyEventBody,
}

impl TopologyEvent {
    pub fn now(body: TopologyEventBody) -> Self {
        Self {
            ts: crate::util::rfc3339_utc_now(),
            body,
        }
    }
}

#[cfg(test)]
mod tests;
