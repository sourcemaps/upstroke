use thiserror::Error;

use crate::error::UpstrokeError;
use crate::topology::events::{
    CandidateRef, CommitSha, GitRef, InfrastructureKind, MergeLeaseRelease, SequenceId,
    TopologyEvent,
};
use crate::topology::fold::TopologyFold;
use crate::topology::registry::TaskKey;
use crate::workspace_manager::Slot;

use super::super::attempt::Judgement;
use super::{AuthorizedHead, authorized_head, lease_release, prepared_base};

pub enum Verified {
    Judged(Judgement),
    Unavailable {
        kind: InfrastructureKind,
        detail: String,
        reviews: Vec<crate::events::ReviewRecord>,
    },
}

pub struct VerifyRequest<'a> {
    pub candidate: &'a CandidateRef,
    pub sequence: SequenceId,
    pub staging: &'a Slot,
    pub head: &'a CommitSha,
    pub proposed: &'a CommitSha,
    pub already_present: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum Refusal {
    #[error(
        "refusing to integrate task {key} generation {generation}: no `candidate_prepared` in \
         the proven prefix records that candidate, and an integration publishes only a commit \
         the log judged"
    )]
    NoCandidateRecord { key: u32, generation: u32 },

    #[error(
        "the integration ref `{refname}` names nothing; a run publishes onto the ref \
         `run_started` recorded, and this one has no target to decide the exact-base case \
         against"
    )]
    IntegrationRefAbsent { refname: String },

    #[error(
        "refusing to open sequence {sequence}: the integration ref `{refname}` is at {found}, and \
         the log authorizes {authorized} ({authority}); a head the log did not put there is \
         foreign integration state, so nothing is decided, staged or appended against it, and \
         the ref is neither moved nor recreated \
         (decisions.coordinator_integration.integration_sequence; DESIGN §26)"
    )]
    ForeignHead {
        sequence: u32,
        refname: String,
        found: String,
        authorized: String,
        authority: String,
    },

    #[error(
        "refusing to dispatch task {key}: the integration ref `{refname}` is at {found}, and the \
         log authorizes {authorized} ({authority}); a dispatch takes the run's integration head \
         at dispatch, and a head the log did not put there is foreign integration state, so no \
         worktree is created and nothing is appended against it \
         (DESIGN §26 verdict 1; decisions.coordinator_integration.integration_sequence)"
    )]
    DispatchHeadForeign {
        key: u32,
        refname: String,
        found: String,
        authorized: String,
        authority: String,
    },

    #[error(
        "refusing to dispatch task {key}: the integration ref `{refname}` names nothing, and the \
         log authorizes {authorized} ({authority}); a dispatch takes the run's integration head \
         at dispatch and never recreates the ref to find one, so no worktree is created and \
         nothing is appended (DESIGN §26 verdict 1)"
    )]
    DispatchHeadAbsent {
        key: u32,
        refname: String,
        authorized: String,
        authority: String,
    },

    #[error(
        "refusing to publish sequence {sequence}: the integration ref `{refname}` is at {found}, \
         and the authorization expects {expected} before the move and {proposed} after it; a \
         third SHA is foreign history and is never adopted"
    )]
    ThirdSha {
        sequence: u32,
        refname: String,
        found: String,
        expected: String,
        proposed: String,
    },

    #[error(
        "refusing to prune the pin `{refname}`: it is at {found} and the publication it pinned \
         proposed {expected}; the substitution stays visible rather than being deleted"
    )]
    PinAtAnotherSha {
        refname: String,
        found: String,
        expected: String,
    },

    #[error(
        "refusing to resume sequence {sequence}: its pin `{refname}` is at {found} and the \
         verification recorded the proposal {expected}; a substituted ref is neither adopted nor \
         deleted, and the transaction stays open until the pin names its record again"
    )]
    PinSubstituted {
        sequence: u32,
        refname: String,
        found: String,
        expected: String,
    },
}

impl From<Refusal> for UpstrokeError {
    fn from(refusal: Refusal) -> Self {
        Self::Refused {
            message: refusal.to_string(),
        }
    }
}

pub(super) fn refused(message: &str) -> UpstrokeError {
    UpstrokeError::Refused {
        message: message.to_owned(),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IntegrationRequest {
    pub candidate: CandidateRef,
    pub sequence: SequenceId,
    pub base_sha: CommitSha,
    pub authorized: AuthorizedHead,
    pub satisfies: Vec<TaskKey>,
    pub lease_release: MergeLeaseRelease,
    pub integration_ref: GitRef,
}

impl IntegrationRequest {
    pub fn from_log(
        fold: &TopologyFold,
        events: &[TopologyEvent],
        candidate: &CandidateRef,
    ) -> Result<Self, UpstrokeError> {
        let started = fold
            .started()
            .ok_or_else(|| refused("the run has not started, so nothing can be integrated"))?;
        let sequence = fold
            .next_sequence()
            .ok_or_else(|| refused("the run has not started, so no sequence can be opened"))?;
        let satisfies = fold
            .satisfies_closure(candidate.key)
            .ok_or_else(|| refused("the run has not started, so nothing can be satisfied"))?;
        let base_sha = prepared_base(fold, candidate)?;
        Ok(Self {
            candidate: candidate.clone(),
            sequence,
            base_sha,
            authorized: authorized_head(started, events),
            satisfies,
            lease_release: lease_release(fold, candidate),
            integration_ref: started.integration_ref.clone(),
        })
    }
}
