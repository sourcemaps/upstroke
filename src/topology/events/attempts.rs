use serde::{Deserialize, Serialize};

use crate::events::{AttemptRecord, ReviewRecord, RunOutcome};
use crate::ir::{Effort, Tier};
use crate::topology::paths::PathSet;
use crate::topology::registry::{FrozenRung, TaskEntry, TaskKey};

use super::ids::{AttemptNumber, CandidateRef, CommitSha, Epoch, GenerationId, GitRef, SessionId};
use super::run::{BindingOverride, FrozenQuestion};
use super::strict;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "admission", rename_all = "snake_case", deny_unknown_fields)]
pub enum SpawnAdmission {
    Runnable,
    HumanRequired {
        limit: u32,
        question: FrozenQuestion,
    },
    HumanBinding {
        options: Vec<String>,
        question: FrozenQuestion,
    },
}

impl SpawnAdmission {
    pub fn question(&self) -> Option<&FrozenQuestion> {
        match self {
            Self::Runnable => None,
            Self::HumanRequired { question, .. } | Self::HumanBinding { question, .. } => {
                Some(question)
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FrozenSpawn {
    pub key: TaskKey,
    pub entry: TaskEntry,
    #[serde(deserialize_with = "strict::field")]
    pub admission: SpawnAdmission,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskSpawned {
    pub spawn: FrozenSpawn,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "lease", rename_all = "snake_case", deny_unknown_fields)]
pub enum LeaseGrant {
    Predicted {
        #[serde(deserialize_with = "strict::field")]
        paths: PathSet,
    },
    InheritedLineage {
        root: TaskKey,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskDispatched {
    pub key: TaskKey,
    pub generation: GenerationId,
    pub base_sha: CommitSha,
    pub worktree_path: String,
    pub lease: LeaseGrant,
    #[serde(deserialize_with = "strict::required")]
    pub source_candidate: Option<CandidateRef>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RungBinding {
    pub tier: Tier,
    pub agent: String,
    pub model: String,
    pub pinned: bool,
    pub effort: Effort,
}

impl RungBinding {
    pub fn from_frozen(rung: &FrozenRung, effort: Effort) -> Self {
        Self {
            tier: rung.tier,
            agent: rung.agent.clone(),
            model: rung.model.clone(),
            pinned: rung.pinned,
            effort,
        }
    }

    pub fn matches_frozen(&self, rung: &FrozenRung, effort: Effort) -> bool {
        *self == Self::from_frozen(rung, effort)
    }

    pub fn from_override(binding: &BindingOverride, tier: Tier) -> Self {
        Self {
            tier,
            agent: binding.agent.clone(),
            model: binding.model.clone(),
            pinned: true,
            effort: binding.effort,
        }
    }

    pub fn matches_override(&self, binding: &BindingOverride, tier: Tier) -> bool {
        *self == Self::from_override(binding, tier)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Materialization {
    Clean,
    Conflict,
    Empty,
    Retained,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AttemptStarted4 {
    pub key: TaskKey,
    pub generation: GenerationId,
    pub attempt: AttemptNumber,
    pub rung: u32,
    pub binding: RungBinding,
    #[serde(deserialize_with = "strict::required")]
    pub pool: Option<String>,
    #[serde(deserialize_with = "strict::required")]
    pub resume_session: Option<SessionId>,
    #[serde(deserialize_with = "strict::required")]
    pub materialization_observed: Option<Materialization>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "transition", rename_all = "snake_case", deny_unknown_fields)]
pub enum SettlementTransition {
    Succeeded,
    Retry,
    Escalated { rung: u32 },
    Deferred { defers: u32, reason: String },
    Parked { question: FrozenQuestion },
    Failed { halts_run: bool, reason: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LeaseDisposition {
    PredictedReleased,
    PredictedRetained,
    LineageHeld,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "settlement", rename_all = "snake_case", deny_unknown_fields)]
pub enum AttemptSettlement {
    Retained {
        retained_session: SessionId,
        retained_incarnation: Epoch,
    },
    Closed {
        #[serde(deserialize_with = "strict::field")]
        transition: SettlementTransition,
        lease: LeaseDisposition,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AttemptFinished4 {
    pub key: TaskKey,
    pub generation: GenerationId,
    pub attempt: AttemptNumber,
    #[serde(deserialize_with = "strict::boxed")]
    pub record: Box<AttemptRecord>,
    pub settlement: AttemptSettlement,
}

impl AttemptFinished4 {
    pub fn halts_run(&self) -> bool {
        matches!(
            &self.settlement,
            AttemptSettlement::Closed {
                transition: SettlementTransition::Failed {
                    halts_run: true,
                    ..
                },
                ..
            }
        )
    }

    pub fn retained(&self) -> Option<(&SessionId, Epoch)> {
        match &self.settlement {
            AttemptSettlement::Retained {
                retained_session,
                retained_incarnation,
            } => Some((retained_session, *retained_incarnation)),
            AttemptSettlement::Closed { .. } => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AttemptInterrupted4 {
    pub key: TaskKey,
    pub generation: GenerationId,
    pub attempt: AttemptNumber,
    pub lease: LeaseDisposition,
    pub detail: String,
}

/// What an attempt spent, recorded on its own: the price its worker reported and its review
/// passes, in order. A pass that was still running when the attempt ended is among them, last,
/// once one of its processes had returned. An `attempt_finished` or a `candidate_prepared`
/// carries the same spend; this is its record for an attempt whose judgement failed before either
/// was written.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AttemptCharged {
    pub key: TaskKey,
    pub generation: GenerationId,
    pub attempt: AttemptNumber,
    #[serde(deserialize_with = "strict::required")]
    pub cost_usd: Option<f64>,
    #[serde(deserialize_with = "strict::list")]
    pub reviews: Vec<ReviewRecord>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "reason", rename_all = "snake_case", deny_unknown_fields)]
pub enum GenerationCloseReason {
    ResumeDiscardsRetainedSession,
    WorktreeMissing,
    RunEnding { outcome: RunOutcome },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GenerationClosed {
    pub key: TaskKey,
    pub generation: GenerationId,
    #[serde(deserialize_with = "strict::field")]
    pub reason: GenerationCloseReason,
    pub lease: LeaseDisposition,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeferWaitElapsed4 {
    pub waited_ms: u64,
    pub round: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "lease_effect", rename_all = "snake_case", deny_unknown_fields)]
pub enum CandidateLeaseEffect {
    ReplacesPredicted {
        #[serde(deserialize_with = "strict::field")]
        paths: PathSet,
    },
    WidensLineage {
        root: TaskKey,
        #[serde(deserialize_with = "strict::field")]
        paths: PathSet,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CandidatePrepared {
    pub key: TaskKey,
    pub generation: GenerationId,
    #[serde(deserialize_with = "strict::boxed")]
    pub attempt: Box<AttemptRecord>,
    pub base_sha: CommitSha,
    pub parent_sha: CommitSha,
    pub tree_sha: CommitSha,
    pub commit_sha: CommitSha,
    pub message: String,
    pub prepared_ref: GitRef,
    pub candidate_ref: GitRef,
    #[serde(deserialize_with = "strict::field")]
    pub actual_paths: PathSet,
    pub lease_effect: CandidateLeaseEffect,
}

impl CandidatePrepared {
    pub fn parent_is_base(&self) -> bool {
        self.parent_sha == self.base_sha
    }

    pub fn candidate(&self) -> CandidateRef {
        CandidateRef {
            key: self.key,
            generation: self.generation,
            commit_sha: self.commit_sha.clone(),
            candidate_ref: self.candidate_ref.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskCandidateCreated {
    pub candidate: CandidateRef,
}
