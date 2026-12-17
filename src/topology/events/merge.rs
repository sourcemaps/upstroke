use std::fmt;

use serde::{Deserialize, Serialize};

use crate::events::ReviewRecord;
use crate::ir::QuestionId;
use crate::topology::paths::PathSet;
use crate::topology::registry::TaskKey;

use super::attempts::FrozenSpawn;
use super::ids::{
    AmendmentId, AttemptNumber, CandidateRef, CommitSha, GenerationId, GitRef, SequenceId,
};
use super::run::FrozenQuestion;
use super::strict;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "basis", rename_all = "snake_case", deny_unknown_fields)]
pub enum VerificationBasis {
    StaleClean { prepared_ref: GitRef },
    AlreadyPresent,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MergeVerificationStarted {
    pub sequence: SequenceId,
    pub candidate: CandidateRef,
    #[serde(deserialize_with = "strict::field")]
    pub basis: VerificationBasis,
    pub expected_head: CommitSha,
    pub proposed_sha: CommitSha,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VerificationVerdict {
    Passed,
    GatesFailed,
    Rejected,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VerificationRecord {
    pub verdict: VerificationVerdict,
    pub gates_passed: bool,
    #[serde(deserialize_with = "strict::list")]
    pub reviews: Vec<ReviewRecord>,
    pub detail: String,
}

impl VerificationRecord {
    pub fn passed(&self) -> bool {
        self.verdict == VerificationVerdict::Passed
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "cause", rename_all = "snake_case", deny_unknown_fields)]
pub enum UnavailableCause {
    HumanRequired {
        verdict: String,
    },
    Infrastructure {
        #[serde(deserialize_with = "strict::field")]
        kind: InfrastructureKind,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum InfrastructureKind {
    RateLimited,
    ReviewUnavailable,
    ReviewerTimeout,
    RunnerSpawnFailure,
    Other { detail: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case", deny_unknown_fields)]
pub enum UnavailableOutcome {
    Deferred { defers: u32 },
    Parked { question: FrozenQuestion },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MergeVerificationUnavailable {
    pub sequence: SequenceId,
    pub cause: UnavailableCause,
    pub outcome: UnavailableOutcome,
    #[serde(deserialize_with = "strict::list")]
    pub reviews: Vec<ReviewRecord>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UnavailableDefect {
    HumanRequiredWithoutPark,
    ParkedWithoutCompleteQuestion,
}

impl fmt::Display for UnavailableDefect {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::HumanRequiredWithoutPark => {
                "a human-required verdict deferred rather than parked; waiting cannot resolve a \
                 finding only a person can decide"
            }
            Self::ParkedWithoutCompleteQuestion => {
                "a park whose question is incomplete: the task would stop with no way to \
                 continue it"
            }
        })
    }
}

impl MergeVerificationUnavailable {
    pub fn self_consistency(&self) -> Result<(), UnavailableDefect> {
        if matches!(self.cause, UnavailableCause::HumanRequired { .. })
            && !matches!(self.outcome, UnavailableOutcome::Parked { .. })
        {
            return Err(UnavailableDefect::HumanRequiredWithoutPark);
        }
        if let UnavailableOutcome::Parked { question } = &self.outcome {
            if !question.is_complete() {
                return Err(UnavailableDefect::ParkedWithoutCompleteQuestion);
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MergeVerificationInterrupted {
    pub sequence: SequenceId,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MergeVerificationCharged {
    pub sequence: SequenceId,
    #[serde(deserialize_with = "strict::list")]
    pub reviews: Vec<ReviewRecord>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "author", rename_all = "snake_case", deny_unknown_fields)]
pub enum AmendmentAuthor {
    Human { via: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum AmendOp {
    EditSpec {
        key: TaskKey,
        title: String,
        body: String,
        acceptance: Vec<String>,
        path_hints: Vec<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlanAmended {
    pub amendment: AmendmentId,
    pub author: AmendmentAuthor,
    pub basis: String,
    pub ops: Vec<AmendOp>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PreparedDisposition {
    Fast,
    StaleClean,
    AlreadyPresent,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "source", rename_all = "snake_case", deny_unknown_fields)]
pub enum VerificationSource {
    CandidatePrepared {
        key: TaskKey,
        generation: GenerationId,
    },
    Verification {
        sequence: SequenceId,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MergePrepared {
    pub sequence: SequenceId,
    pub disposition: PreparedDisposition,
    pub expected_head: CommitSha,
    pub proposed_sha: CommitSha,
    pub key: TaskKey,
    pub generation: GenerationId,
    pub candidate_sha: CommitSha,
    pub candidate_ref: GitRef,
    #[serde(deserialize_with = "strict::required")]
    pub prepared_ref: Option<GitRef>,
    pub verification_source: VerificationSource,
    #[serde(deserialize_with = "strict::required")]
    pub verification: Option<VerificationRecord>,
    pub satisfies: Vec<TaskKey>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PreparedDefect {
    FastWithPreparedRef,
    FastProposesAnotherCommit,
    FastWithoutCandidateSource,
    FastWithVerification,
    StaleWithoutPreparedRef,
    AlreadyPresentMovesTheHead,
    VerifiedWithoutVerificationSource,
    VerifiedWithoutRecord,
    VerificationDidNotPass,
}

impl fmt::Display for PreparedDefect {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::FastWithPreparedRef => {
                "a fast publication carrying a proposal pin: an exact-base publication creates no \
                 proposal object to pin"
            }
            Self::FastProposesAnotherCommit => {
                "a fast publication proposing something other than the candidate commit"
            }
            Self::FastWithoutCandidateSource => {
                "a fast publication citing a verification rather than the candidate record that \
                 judged the commit being published"
            }
            Self::FastWithVerification => {
                "a fast publication carrying a verification record: an exact-base publication \
                 runs no integration verification for it to carry"
            }
            Self::StaleWithoutPreparedRef => {
                "a stale publication without the pin keeping its proposal reachable"
            }
            Self::AlreadyPresentMovesTheHead => {
                "an already-present publication proposing a commit other than the head it claims \
                 already contains the change"
            }
            Self::VerifiedWithoutVerificationSource => {
                "a verified publication citing the candidate record rather than the verification \
                 that judged what is being published"
            }
            Self::VerifiedWithoutRecord => {
                "a verified publication without a terminal verification record"
            }
            Self::VerificationDidNotPass => "a publication whose verification did not pass",
        })
    }
}

impl MergePrepared {
    pub fn candidate(&self) -> CandidateRef {
        CandidateRef {
            key: self.key,
            generation: self.generation,
            commit_sha: self.candidate_sha.clone(),
            candidate_ref: self.candidate_ref.clone(),
        }
    }

    pub fn self_consistency(&self) -> Result<(), PreparedDefect> {
        match self.disposition {
            PreparedDisposition::Fast => {
                if self.prepared_ref.is_some() {
                    return Err(PreparedDefect::FastWithPreparedRef);
                }
                if self.proposed_sha != self.candidate_sha {
                    return Err(PreparedDefect::FastProposesAnotherCommit);
                }
                if !matches!(
                    self.verification_source,
                    VerificationSource::CandidatePrepared { .. }
                ) {
                    return Err(PreparedDefect::FastWithoutCandidateSource);
                }
                if self.verification.is_some() {
                    return Err(PreparedDefect::FastWithVerification);
                }
            }
            PreparedDisposition::StaleClean | PreparedDisposition::AlreadyPresent => {
                if self.disposition == PreparedDisposition::StaleClean
                    && self.prepared_ref.is_none()
                {
                    return Err(PreparedDefect::StaleWithoutPreparedRef);
                }
                if self.disposition == PreparedDisposition::AlreadyPresent
                    && self.proposed_sha != self.expected_head
                {
                    return Err(PreparedDefect::AlreadyPresentMovesTheHead);
                }
                if !matches!(
                    self.verification_source,
                    VerificationSource::Verification { .. }
                ) {
                    return Err(PreparedDefect::VerifiedWithoutVerificationSource);
                }
                let record = self
                    .verification
                    .as_ref()
                    .ok_or(PreparedDefect::VerifiedWithoutRecord)?;
                if !record.passed() {
                    return Err(PreparedDefect::VerificationDidNotPass);
                }
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "disposition", rename_all = "snake_case", deny_unknown_fields)]
pub enum RejectionDisposition {
    Conflict {
        #[serde(deserialize_with = "strict::field")]
        paths: PathSet,
    },
    CodeRejected {
        verification: VerificationRecord,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "lease_effect", rename_all = "snake_case", deny_unknown_fields)]
pub enum RejectionLeaseEffect {
    CreatesLineage {
        root: TaskKey,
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
pub struct MergeRejected {
    pub sequence: SequenceId,
    pub candidate: CandidateRef,
    pub rejecting_head: CommitSha,
    pub disposition: RejectionDisposition,
    pub repair: FrozenSpawn,
    pub lease_effect: RejectionLeaseEffect,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "release", rename_all = "snake_case", deny_unknown_fields)]
pub enum MergeLeaseRelease {
    Candidate {
        key: TaskKey,
        generation: GenerationId,
    },
    Lineage {
        root: TaskKey,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskMerged {
    pub sequence: SequenceId,
    pub merged_sha: CommitSha,
    pub satisfies: Vec<TaskKey>,
    pub lease_release: MergeLeaseRelease,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HaltCarrier {
    TaskFailure {
        key: TaskKey,
        generation: GenerationId,
        attempt: AttemptNumber,
    },
    DeclinedQuestion {
        key: TaskKey,
        question: QuestionId,
    },
}

impl HaltCarrier {
    pub fn key(&self) -> TaskKey {
        match self {
            Self::TaskFailure { key, .. } | Self::DeclinedQuestion { key, .. } => *key,
        }
    }
}
