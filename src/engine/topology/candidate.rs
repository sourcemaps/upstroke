use thiserror::Error;

use super::seams::TopologyHooks;
use crate::error::UpstrokeError;
use crate::events::AttemptRecord;
use crate::topology::effects::RefSite;
use crate::topology::events::{
    CandidateLeaseEffect, CandidateRef, CommitSha, GenerationId, GitRef, TopologyEventBody,
};
use crate::topology::fold::{GenerationClass, TopologyFold};
use crate::topology::paths::PathSet;
use crate::topology::registry::TaskKey;
use crate::workspace_manager::WorkspaceManager;

pub use crate::workspace_manager::RUN_REF_ROOT;

#[must_use]
pub fn run_namespace(run_id: &str) -> String {
    format!("{RUN_REF_ROOT}/{run_id}/")
}

#[must_use]
pub fn candidate_pin_ref(run_id: &str, key: TaskKey, generation: GenerationId) -> GitRef {
    GitRef(format!(
        "{RUN_REF_ROOT}/{run_id}/candidate-prepared/{}/{}",
        key.0, generation.0
    ))
}

#[must_use]
pub fn candidates_ref(run_id: &str, key: TaskKey, generation: GenerationId) -> GitRef {
    GitRef(format!(
        "{RUN_REF_ROOT}/{run_id}/candidates/{}/{}",
        key.0, generation.0
    ))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CandidateNames {
    pub prepared_ref: GitRef,
    pub candidate_ref: GitRef,
}

impl CandidateNames {
    #[must_use]
    pub fn of(run_id: &str, key: TaskKey, generation: GenerationId) -> Self {
        Self {
            prepared_ref: candidate_pin_ref(run_id, key, generation),
            candidate_ref: candidates_ref(run_id, key, generation),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum Refusal {
    #[error(
        "refusing to promote `{key}`/`{generation}`: its candidate commit {commit} is not an \
         object in this repository, and a candidates ref may only be created for the exact commit \
         `candidate_prepared` recorded"
    )]
    ObjectMissing {
        key: u32,
        generation: u32,
        commit: String,
    },

    #[error(
        "refusing to promote `{refname}`: it is present at {found} and `candidate_prepared` \
         recorded {expected}. The candidates ref is authoritative (R11) and is never moved, \
         and the prepared pin binds to the recorded commit; neither is removed on a \
         mismatch, so the substitution stays visible"
    )]
    RefAtAnotherSha {
        refname: String,
        found: String,
        expected: String,
    },

    #[error(
        "refusing `{value}` as the candidate commit of `{key}`/`{generation}`: the sequence takes \
         a full hexadecimal object id"
    )]
    MalformedCommit {
        key: u32,
        generation: u32,
        value: String,
    },
}

impl From<Refusal> for UpstrokeError {
    fn from(refusal: Refusal) -> Self {
        Self::Refused {
            message: refusal.to_string(),
        }
    }
}

pub trait CandidateJournal {
    fn emit(&mut self, body: TopologyEventBody) -> Result<(), UpstrokeError>;

    fn fold(&self) -> &TopologyFold;
}

#[derive(Debug, Clone, PartialEq)]
pub struct JudgedTree {
    pub key: TaskKey,
    pub generation: GenerationId,
    pub attempt: Box<AttemptRecord>,
    pub base_sha: CommitSha,
    pub tree_sha: CommitSha,
    pub message: String,
    pub actual_paths: PathSet,
    pub lease_effect: CandidateLeaseEffect,
}

#[derive(Debug, PartialEq)]
#[must_use = "an unpinned candidate commit is Git's until `pin_candidate` takes it"]
pub struct UnpinnedCandidate {
    judged: JudgedTree,
    names: CandidateNames,
    commit_sha: CommitSha,
}

impl UnpinnedCandidate {
    #[must_use]
    pub fn commit_sha(&self) -> &CommitSha {
        &self.commit_sha
    }
}

#[derive(Debug, PartialEq)]
#[must_use = "a pin with no `candidate_prepared` is the orphan a resume prunes"]
pub struct PinnedCandidate {
    judged: JudgedTree,
    names: CandidateNames,
    commit_sha: CommitSha,
}

#[derive(Debug, PartialEq, Eq)]
#[must_use = "a Promoting generation is always promoted before any run_finished"]
pub struct PromotingCandidate {
    candidate: CandidateRef,
    prepared_ref: GitRef,
    base: CommitSha,
    tree: CommitSha,
}

impl PromotingCandidate {
    #[must_use]
    pub fn candidate(&self) -> &CandidateRef {
        &self.candidate
    }

    #[must_use]
    pub fn prepared_ref(&self) -> &GitRef {
        &self.prepared_ref
    }

    #[must_use]
    #[allow(dead_code)]
    pub fn base(&self) -> &CommitSha {
        &self.base
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct QueuedCandidate {
    candidate: CandidateRef,
}

impl QueuedCandidate {
    #[must_use]
    pub fn candidate(&self) -> &CandidateRef {
        &self.candidate
    }
}

mod promote;
#[expect(
    unused_imports,
    reason = "preserves engine::topology::candidate::* public re-export paths"
)]
pub use self::promote::{CreatedCandidate, ReferencedCandidate};
pub use self::promote::{
    append_candidate_created, append_candidate_prepared, create_candidates_ref, pin_candidate,
    reclaim_after_creation, write_candidate_commit,
};
#[cfg_attr(
    not(test),
    expect(
        unused_imports,
        reason = "preserves engine::topology::candidate::* public re-export paths used by candidate::tests"
    )
)]
pub use self::promote::{complete_promotion, promote};

#[derive(Debug, PartialEq, Eq)]
pub struct OrphanPin {
    pub refname: GitRef,
    pub object: CommitSha,
}

#[derive(Debug, PartialEq, Eq)]
#[must_use = "what a resume owes is not discharged by classifying it"]
pub struct CandidateRecovery {
    pub promotion: Option<PromotingCandidate>,

    pub orphan_pin: Option<OrphanPin>,

    pub settles_interrupted: bool,
}

impl CandidateRecovery {
    pub const NOTHING: Self = Self {
        promotion: None,
        orphan_pin: None,
        settles_interrupted: false,
    };

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.promotion.is_none() && self.orphan_pin.is_none() && !self.settles_interrupted
    }
}

pub fn owed_for(
    manager: &WorkspaceManager,
    run_id: &str,
    fold: &TopologyFold,
    key: TaskKey,
) -> Result<CandidateRecovery, UpstrokeError> {
    let Some(generation) = fold.task(key).and_then(|task| task.generations.last()) else {
        return Ok(CandidateRecovery::NOTHING);
    };
    let names = CandidateNames::of(run_id, key, generation.id);
    let pin = manager.direct_ref_target(names.prepared_ref.as_str())?;

    let Some(prepared) = generation.candidate.as_ref() else {
        return Ok(CandidateRecovery {
            promotion: None,
            orphan_pin: pin.map(|object| OrphanPin {
                refname: names.prepared_ref,
                object: CommitSha(object),
            }),
            settles_interrupted: matches!(generation.class, GenerationClass::InFlight { .. }),
        });
    };

    if let Some(found) = pin.as_deref() {
        if found != prepared.candidate.commit_sha.as_str() {
            return Err(Refusal::RefAtAnotherSha {
                refname: names.prepared_ref.0.clone(),
                found: found.to_owned(),
                expected: prepared.candidate.commit_sha.0.clone(),
            }
            .into());
        }
    }

    // The first-line digest does not authenticate later events.
    if prepared.candidate.candidate_ref != names.candidate_ref {
        return Err(UpstrokeError::Refused {
            message: format!(
                "task `{key}` generation `{}` records candidate ref `{}`. Expected `{}`. Restore \
                 a trusted copy of the run or start a new run",
                generation.id.0, prepared.candidate.candidate_ref.0, names.candidate_ref.0
            ),
        });
    }

    let unfinished = generation.class == GenerationClass::Promoting || pin.is_some();
    Ok(CandidateRecovery {
        promotion: unfinished.then(|| PromotingCandidate {
            candidate: prepared.candidate.clone(),
            prepared_ref: names.prepared_ref,
            base: prepared.base_sha.clone(),
            tree: prepared.tree_sha.clone(),
        }),
        orphan_pin: None,
        settles_interrupted: false,
    })
}

pub fn recovery_for(
    manager: &WorkspaceManager,
    run_id: &str,
    fold: &TopologyFold,
    key: TaskKey,
) -> Result<CandidateRecovery, UpstrokeError> {
    let owed = owed_for(manager, run_id, fold, key)?;
    if let Some(promoting) = &owed.promotion {
        super::dispatch::refuse_kept_promotion(
            manager,
            &super::dispatch::task_slot(key, promoting.candidate.generation),
            &promoting.candidate.commit_sha,
        )?;
    }
    Ok(owed)
}

pub fn prune_orphan_pin(
    manager: &WorkspaceManager,
    hooks: &mut dyn TopologyHooks,
    pin: OrphanPin,
) -> Result<(), UpstrokeError> {
    manager.delete_ref_expected_old(
        hooks.effects(),
        RefSite::DeleteCandidatePin,
        pin.refname.as_str(),
        pin.object.as_str(),
    )
}

#[must_use]
pub fn expected_refs(run_id: &str, fold: &TopologyFold) -> Vec<String> {
    let mut expected = Vec::new();
    let Some(registry) = fold.registry() else {
        return expected;
    };
    for entry in registry.entries() {
        let key = entry.key;
        let Some(task) = fold.task(key) else {
            continue;
        };
        for generation in &task.generations {
            let names = CandidateNames::of(run_id, key, generation.id);
            if generation.candidate.is_some() {
                expected.push(names.candidate_ref.0);
            }
            expected.push(names.prepared_ref.0);
        }
    }
    expected
}

fn is_promoting(fold: &TopologyFold, key: TaskKey, generation: GenerationId) -> bool {
    fold.task(key).is_some_and(|task| {
        task.generations
            .iter()
            .any(|open| open.id == generation && open.class == GenerationClass::Promoting)
    })
}

#[cfg(test)]
mod tests;
#[cfg(test)]
use self::promote::refuse_malformed_commit;
#[cfg(test)]
use crate::{
    topology::effects::{EffectSiteId, ObjectSite},
    workspace_manager::Slot,
};
#[cfg(test)]
use std::path::Path;
