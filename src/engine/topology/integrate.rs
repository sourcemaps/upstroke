mod stale;
mod types;

use crate::error::UpstrokeError;
use crate::topology::effects::RefSite;
use crate::topology::events::{
    CandidateRef, CommitSha, GitRef, MergeLeaseRelease, MergePrepared, PreparedDisposition,
    RunStarted4, SequenceId, TaskMerged, TopologyEvent, TopologyEventBody, VerificationSource,
};
use crate::topology::fold::{TopologyFold, TransactionClass};
use crate::topology::paths::PathSet;
use crate::topology::registry::TaskKey;
use crate::workspace_manager::{Slot, WorkspaceManager};

use super::candidate::RUN_REF_ROOT;
use super::create::IntegrationRefs;
use super::seams::{IdSource, TopologyHooks};

pub use self::stale::Terminal;
#[cfg_attr(
    not(test),
    expect(
        unused_imports,
        reason = "code_record is pub(super) in engine::topology::integrate; preserve engine::topology::integrate::code_record across test and non-test builds"
    )
)]
pub(super) use self::stale::code_record;
use self::stale::integrate_stale;
use self::types::refused;
pub use self::types::{IntegrationRequest, Refusal, Verified, VerifyRequest};

#[must_use]
pub fn prepared_pin_ref(run_id: &str, sequence: SequenceId) -> GitRef {
    GitRef(format!("{RUN_REF_ROOT}/{run_id}/prepared/{}", sequence.0))
}

#[must_use]
pub fn staging_slot(sequence: SequenceId) -> Slot {
    Slot::Staging {
        sequence: u64::from(sequence.0),
    }
}

pub trait IntegrationJournal {
    fn emit(&mut self, body: TopologyEventBody) -> Result<(), UpstrokeError>;

    fn fold(&self) -> &TopologyFold;

    fn hooks(&mut self) -> &mut dyn TopologyHooks;

    fn converted(&mut self, key: TaskKey) -> Result<(), UpstrokeError>;
}

pub trait Verification {
    fn verify(&mut self, request: &VerifyRequest<'_>) -> Result<Verified, UpstrokeError>;

    fn ids(&self) -> &dyn IdSource;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthorizedHead {
    pub head: CommitSha,
    pub published_by: Option<SequenceId>,
}

impl AuthorizedHead {
    #[must_use]
    pub fn describe(&self) -> String {
        match self.published_by {
            Some(sequence) => format!("the publication of sequence {} put it there", sequence.0),
            None => "the run recorded it as its base and has published nothing yet".to_owned(),
        }
    }
}

#[must_use]
pub fn authorized_head(started: &RunStarted4, events: &[TopologyEvent]) -> AuthorizedHead {
    events
        .iter()
        .rev()
        .find_map(|event| match &event.body {
            TopologyEventBody::TaskMerged { data } => Some(AuthorizedHead {
                head: data.merged_sha.clone(),
                published_by: Some(data.sequence),
            }),
            _ => None,
        })
        .unwrap_or_else(|| AuthorizedHead {
            head: started.base_sha.clone(),
            published_by: None,
        })
}

pub fn dispatch_head(
    refs: &dyn IntegrationRefs,
    started: &RunStarted4,
    events: &[TopologyEvent],
    key: TaskKey,
) -> Result<CommitSha, UpstrokeError> {
    let authorized = authorized_head(started, events);
    let authority = authorized.describe();
    let refname = started.integration_ref.as_str();
    refs.assert_publishable(refname)?;
    match refs.direct_target(refname)? {
        Some(found) if found == authorized.head.0 => Ok(authorized.head),
        Some(found) => Err(Refusal::DispatchHeadForeign {
            key: key.0,
            refname: refname.to_owned(),
            found,
            authorized: authorized.head.0,
            authority,
        }
        .into()),
        None => Err(Refusal::DispatchHeadAbsent {
            key: key.0,
            refname: refname.to_owned(),
            authorized: authorized.head.0,
            authority,
        }
        .into()),
    }
}

fn prepared_base(
    fold: &TopologyFold,
    candidate: &CandidateRef,
) -> Result<CommitSha, UpstrokeError> {
    fold.task(candidate.key)
        .and_then(|task| {
            task.generations
                .iter()
                .find(|generation| generation.id == candidate.generation)
        })
        .and_then(|generation| generation.candidate.as_ref())
        .filter(|prepared| prepared.candidate == *candidate)
        .map(|prepared| prepared.base_sha.clone())
        .ok_or_else(|| {
            Refusal::NoCandidateRecord {
                key: candidate.key.0,
                generation: candidate.generation.0,
            }
            .into()
        })
}

fn lease_release(fold: &TopologyFold, candidate: &CandidateRef) -> MergeLeaseRelease {
    fold.registry()
        .and_then(|registry| registry.get(candidate.key))
        .and_then(|entry| entry.lineage)
        .map_or(
            MergeLeaseRelease::Candidate {
                key: candidate.key,
                generation: candidate.generation,
            },
            |lineage| MergeLeaseRelease::Lineage { root: lineage.root },
        )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExactBase {
    Fast,
    Stale,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use = "a decision is followed by the sequence it selects"]
pub struct Decided {
    pub head: CommitSha,
    pub exact_base: ExactBase,
}

pub fn decide(
    manager: &WorkspaceManager,
    request: &IntegrationRequest,
) -> Result<Decided, UpstrokeError> {
    decide_pausing(&mut crate::workspace_manager::NoHooks, manager, request)
}

fn decide_pausing(
    hooks: &mut dyn crate::workspace_manager::EffectHooks,
    manager: &WorkspaceManager,
    request: &IntegrationRequest,
) -> Result<Decided, UpstrokeError> {
    let refname = request.integration_ref.as_str();
    manager.assert_publishable_pausing(hooks, refname)?;
    let head =
        manager
            .direct_ref_target(refname)?
            .ok_or_else(|| Refusal::IntegrationRefAbsent {
                refname: refname.to_owned(),
            })?;
    let head = CommitSha(head);
    if head != request.authorized.head {
        return Err(Refusal::ForeignHead {
            sequence: request.sequence.0,
            refname: refname.to_owned(),
            found: head.0,
            authorized: request.authorized.head.0.clone(),
            authority: request.authorized.describe(),
        }
        .into());
    }
    let exact_base = if head == request.base_sha {
        ExactBase::Fast
    } else {
        ExactBase::Stale
    };
    Ok(Decided { head, exact_base })
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use = "an authorized publication is always completed, never abandoned"]
pub struct Authorized {
    pub sequence: SequenceId,
    pub key: TaskKey,
    pub expected_head: CommitSha,
    pub proposed_sha: CommitSha,
    pub satisfies: Vec<TaskKey>,
    pub lease_release: MergeLeaseRelease,
    pub integration_ref: GitRef,
    pub pin: Option<GitRef>,
    pub staging: Option<Slot>,
}

impl Authorized {
    pub fn from_fold(fold: &TopologyFold) -> Result<Option<Self>, UpstrokeError> {
        let Some(transaction) = fold.transaction() else {
            return Ok(None);
        };
        let TransactionClass::Prepared {
            expected_head,
            proposed_sha,
            satisfies,
            disposition,
            prepared_ref,
        } = &transaction.class
        else {
            return Ok(None);
        };
        let started = fold
            .started()
            .ok_or_else(|| refused("the proven prefix records a transaction and no run"))?;
        let candidate = &transaction.candidate;
        let staged = *disposition != PreparedDisposition::Fast;
        Ok(Some(Self {
            sequence: transaction.sequence,
            key: candidate.key,
            expected_head: expected_head.clone(),
            proposed_sha: proposed_sha.clone(),
            satisfies: satisfies.clone(),
            lease_release: lease_release(fold, candidate),
            integration_ref: started.integration_ref.clone(),
            pin: prepared_ref.clone(),
            staging: staged.then(|| staging_slot(transaction.sequence)),
        }))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Published {
    pub sequence: SequenceId,
    pub key: TaskKey,
    pub merged_sha: CommitSha,
    pub satisfies: Vec<TaskKey>,
}

pub fn prepare_fast(
    journal: &mut dyn IntegrationJournal,
    request: &IntegrationRequest,
    head: CommitSha,
) -> Result<Authorized, UpstrokeError> {
    let candidate = &request.candidate;
    let prepared = MergePrepared {
        sequence: request.sequence,
        disposition: PreparedDisposition::Fast,
        expected_head: head.clone(),
        proposed_sha: candidate.commit_sha.clone(),
        key: candidate.key,
        generation: candidate.generation,
        candidate_sha: candidate.commit_sha.clone(),
        candidate_ref: candidate.candidate_ref.clone(),
        prepared_ref: None,
        verification_source: VerificationSource::CandidatePrepared {
            key: candidate.key,
            generation: candidate.generation,
        },
        verification: None,
        satisfies: request.satisfies.clone(),
    };
    journal.emit(TopologyEventBody::MergePrepared {
        data: Box::new(prepared),
    })?;
    journal.converted(candidate.key)?;
    Ok(Authorized {
        sequence: request.sequence,
        key: candidate.key,
        expected_head: head,
        proposed_sha: candidate.commit_sha.clone(),
        satisfies: request.satisfies.clone(),
        lease_release: request.lease_release.clone(),
        integration_ref: request.integration_ref.clone(),
        pin: None,
        staging: None,
    })
}

pub fn publish(
    journal: &mut dyn IntegrationJournal,
    manager: &WorkspaceManager,
    authorized: Authorized,
) -> Result<Published, UpstrokeError> {
    let refname = authorized.integration_ref.as_str();
    manager.assert_publishable_pausing(journal.hooks().effects(), refname)?;
    let found =
        manager
            .direct_ref_target(refname)?
            .ok_or_else(|| Refusal::IntegrationRefAbsent {
                refname: refname.to_owned(),
            })?;
    if found == authorized.expected_head.0 {
        manager.compare_and_swap_ref(
            journal.hooks().effects(),
            RefSite::CompareAndSwapIntegration,
            refname,
            authorized.expected_head.as_str(),
            authorized.proposed_sha.as_str(),
        )?;
    } else if found != authorized.proposed_sha.0 {
        return Err(Refusal::ThirdSha {
            sequence: authorized.sequence.0,
            refname: refname.to_owned(),
            found,
            expected: authorized.expected_head.0.clone(),
            proposed: authorized.proposed_sha.0.clone(),
        }
        .into());
    }

    journal.emit(TopologyEventBody::TaskMerged {
        data: TaskMerged {
            sequence: authorized.sequence,
            merged_sha: authorized.proposed_sha.clone(),
            satisfies: authorized.satisfies.clone(),
            lease_release: authorized.lease_release.clone(),
        },
    })?;

    if let Some(pin) = &authorized.pin {
        prune_pin(journal.hooks(), manager, pin, &authorized.proposed_sha)?;
    }
    if let Some(staging) = &authorized.staging {
        manager.remove_worktree(journal.hooks().effects(), staging)?;
        manager.remove_intent(journal.hooks().effects(), staging)?;
    }

    Ok(Published {
        sequence: authorized.sequence,
        key: authorized.key,
        merged_sha: authorized.proposed_sha,
        satisfies: authorized.satisfies,
    })
}

pub fn prune_pin(
    hooks: &mut dyn TopologyHooks,
    manager: &WorkspaceManager,
    pin: &GitRef,
    proposed: &CommitSha,
) -> Result<(), UpstrokeError> {
    let Some(found) = manager.direct_ref_target(pin.as_str())? else {
        return Ok(());
    };
    if found != proposed.0 {
        return Err(Refusal::PinAtAnotherSha {
            refname: pin.0.clone(),
            found,
            expected: proposed.0.clone(),
        }
        .into());
    }
    manager.delete_ref_expected_old(
        hooks.effects(),
        RefSite::DeletePreparedPin,
        pin.as_str(),
        &found,
    )
}

pub fn integrate<J: IntegrationJournal + Verification>(
    journal: &mut J,
    manager: &WorkspaceManager,
    request: &IntegrationRequest,
) -> Result<Terminal, UpstrokeError> {
    let decided = decide_pausing(journal.hooks().effects(), manager, request)?;
    match decided.exact_base {
        ExactBase::Fast => {
            let authorized = prepare_fast(journal, request, decided.head)?;
            Ok(Terminal::Merged(publish(journal, manager, authorized)?))
        }
        ExactBase::Stale => integrate_stale(journal, manager, request, decided.head),
    }
}

fn candidate_region(fold: &TopologyFold, candidate: &CandidateRef) -> PathSet {
    fold.task(candidate.key)
        .and_then(|task| {
            task.generations
                .iter()
                .find(|generation| generation.id == candidate.generation)
        })
        .and_then(|generation| generation.candidate.as_ref())
        .map_or(PathSet::RepoWide, |prepared| prepared.paths.clone())
}

fn candidate_defers(fold: &TopologyFold, candidate: &CandidateRef) -> u32 {
    fold.queue()
        .and_then(|queue| queue.get(candidate.key, candidate.generation))
        .map_or(0, |entry| entry.defers)
}

#[cfg(test)]
mod tests;
