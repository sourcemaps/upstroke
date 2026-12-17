use std::path::Path;

use super::super::seams::TopologyHooks;
use super::{
    CandidateJournal, CandidateNames, JudgedTree, PinnedCandidate, PromotingCandidate,
    QueuedCandidate, Refusal, UnpinnedCandidate, is_promoting,
};
use crate::error::UpstrokeError;
use crate::topology::effects::{EffectSiteId, ObjectResidue, ObjectSite, RefSite};
use crate::topology::events::{
    CandidatePrepared, CandidateRef, CommitSha, GenerationId, GitRef, TaskCandidateCreated,
    TopologyEventBody,
};
use crate::topology::registry::TaskKey;
use crate::workspace_manager::{
    ResidueTarget, Slot, WorkspaceManager, classify_object_residue, is_object_id,
};

pub fn write_candidate_commit(
    manager: &WorkspaceManager,
    hooks: &mut dyn TopologyHooks,
    run_id: &str,
    judged: JudgedTree,
) -> Result<UnpinnedCandidate, UpstrokeError> {
    let names = CandidateNames::of(run_id, judged.key, judged.generation);
    let commit = manager.candidate_commit_tree(
        hooks.effects(),
        judged.tree_sha.as_str(),
        judged.base_sha.as_str(),
        &judged.message,
    )?;
    let commit_sha = CommitSha(commit);
    refuse_malformed_commit(judged.key, judged.generation, &commit_sha)?;
    Ok(UnpinnedCandidate {
        judged,
        names,
        commit_sha,
    })
}

pub fn pin_candidate(
    manager: &WorkspaceManager,
    hooks: &mut dyn TopologyHooks,
    unpinned: UnpinnedCandidate,
) -> Result<PinnedCandidate, UpstrokeError> {
    let UnpinnedCandidate {
        judged,
        names,
        commit_sha,
    } = unpinned;
    manager.create_ref_zero_old(
        hooks.effects(),
        RefSite::PinCandidatePrepared,
        names.prepared_ref.as_str(),
        commit_sha.as_str(),
    )?;
    Ok(PinnedCandidate {
        judged,
        names,
        commit_sha,
    })
}

pub fn append_candidate_prepared(
    journal: &mut dyn CandidateJournal,
    pinned: PinnedCandidate,
) -> Result<PromotingCandidate, UpstrokeError> {
    let PinnedCandidate {
        judged,
        names,
        commit_sha,
    } = pinned;
    let prepared = CandidatePrepared {
        key: judged.key,
        generation: judged.generation,
        attempt: judged.attempt,
        base_sha: judged.base_sha.clone(),
        parent_sha: judged.base_sha.clone(),
        tree_sha: judged.tree_sha.clone(),
        commit_sha,
        message: judged.message,
        prepared_ref: names.prepared_ref.clone(),
        candidate_ref: names.candidate_ref,
        actual_paths: judged.actual_paths,
        lease_effect: judged.lease_effect,
    };
    let candidate = prepared.candidate();
    journal.emit(TopologyEventBody::CandidatePrepared {
        data: Box::new(prepared),
    })?;
    Ok(PromotingCandidate {
        candidate,
        prepared_ref: names.prepared_ref,
        base: judged.base_sha,
        tree: judged.tree_sha,
    })
}

pub fn complete_promotion(
    manager: &WorkspaceManager,
    hooks: &mut dyn TopologyHooks,
    journal: &mut dyn CandidateJournal,
    worktree: &Slot,
    promoting: PromotingCandidate,
) -> Result<QueuedCandidate, UpstrokeError> {
    let referenced = create_candidates_ref(manager, hooks, promoting)?;
    let created = append_candidate_created(journal, referenced)?;
    reclaim_after_creation(manager, hooks, worktree, created)
}

#[derive(Debug)]
#[must_use = "a candidate with its ref and no `task_candidate_created` is a \
              generation still Promoting"]
pub struct ReferencedCandidate {
    candidate: CandidateRef,
    prepared_ref: GitRef,
}

#[derive(Debug)]
#[must_use = "a created candidate still owns its pin and its worktree"]
pub struct CreatedCandidate {
    candidate: CandidateRef,
    prepared_ref: GitRef,
}

pub fn create_candidates_ref(
    manager: &WorkspaceManager,
    hooks: &mut dyn TopologyHooks,
    promoting: PromotingCandidate,
) -> Result<ReferencedCandidate, UpstrokeError> {
    let PromotingCandidate {
        candidate,
        prepared_ref,
        base,
        tree,
    } = promoting;

    verify_object(manager, hooks.effects(), &candidate, &base, &tree)?;

    match manager.direct_ref_target(candidate.candidate_ref.as_str())? {
        None => manager.create_ref_zero_old(
            hooks.effects(),
            RefSite::CreateCandidates,
            candidate.candidate_ref.as_str(),
            candidate.commit_sha.as_str(),
        )?,
        Some(found) if found == candidate.commit_sha.0 => {}
        Some(found) => {
            return Err(Refusal::RefAtAnotherSha {
                refname: candidate.candidate_ref.0.clone(),
                found,
                expected: candidate.commit_sha.0.clone(),
            }
            .into());
        }
    }

    Ok(ReferencedCandidate {
        candidate,
        prepared_ref,
    })
}

pub fn append_candidate_created(
    journal: &mut dyn CandidateJournal,
    referenced: ReferencedCandidate,
) -> Result<CreatedCandidate, UpstrokeError> {
    let ReferencedCandidate {
        candidate,
        prepared_ref,
    } = referenced;

    if is_promoting(journal.fold(), candidate.key, candidate.generation) {
        journal.emit(TopologyEventBody::TaskCandidateCreated {
            data: TaskCandidateCreated {
                candidate: candidate.clone(),
            },
        })?;
    }

    Ok(CreatedCandidate {
        candidate,
        prepared_ref,
    })
}

pub fn reclaim_after_creation(
    manager: &WorkspaceManager,
    hooks: &mut dyn TopologyHooks,
    worktree: &Slot,
    created: CreatedCandidate,
) -> Result<QueuedCandidate, UpstrokeError> {
    let CreatedCandidate {
        candidate,
        prepared_ref,
    } = created;

    if let Some(found) = manager.direct_ref_target(prepared_ref.as_str())? {
        if found != candidate.commit_sha.0 {
            return Err(Refusal::RefAtAnotherSha {
                refname: prepared_ref.0.clone(),
                found,
                expected: candidate.commit_sha.0.clone(),
            }
            .into());
        }
        manager.delete_ref_expected_old(
            hooks.effects(),
            RefSite::DeleteCandidatePin,
            prepared_ref.as_str(),
            &found,
        )?;
    }

    manager.remove_worktree(hooks.effects(), worktree)?;
    manager.remove_intent(hooks.effects(), worktree)?;

    Ok(QueuedCandidate { candidate })
}

pub fn promote(
    manager: &WorkspaceManager,
    hooks: &mut dyn TopologyHooks,
    journal: &mut dyn CandidateJournal,
    worktree: &Slot,
    pinned: PinnedCandidate,
) -> Result<QueuedCandidate, UpstrokeError> {
    let promoting = append_candidate_prepared(journal, pinned)?;
    complete_promotion(manager, hooks, journal, worktree, promoting)
}

fn verify_object(
    manager: &WorkspaceManager,
    effects: &mut dyn crate::workspace_manager::EffectHooks,
    candidate: &CandidateRef,
    base: &CommitSha,
    tree: &CommitSha,
) -> Result<(), UpstrokeError> {
    let repository: &Path = manager.base();
    let residue = classify_object_residue(
        EffectSiteId::Object(ObjectSite::CandidateCommitTree),
        &ResidueTarget::new(repository).published(candidate.commit_sha.as_str()),
    )?;
    if residue != ObjectResidue::After {
        return Err(Refusal::ObjectMissing {
            key: candidate.key.0,
            generation: candidate.generation.0,
            commit: candidate.commit_sha.0.clone(),
        }
        .into());
    }

    let parent = manager.commit_parent_pausing(effects, candidate.commit_sha.as_str())?;
    if parent.as_deref() != Some(base.as_str()) {
        return Err(Refusal::ObjectMissing {
            key: candidate.key.0,
            generation: candidate.generation.0,
            commit: candidate.commit_sha.0.clone(),
        }
        .into());
    }

    let found = manager.commit_tree_sha_pausing(effects, candidate.commit_sha.as_str())?;
    if found.as_deref() != Some(tree.as_str()) {
        return Err(Refusal::ObjectMissing {
            key: candidate.key.0,
            generation: candidate.generation.0,
            commit: candidate.commit_sha.0.clone(),
        }
        .into());
    }
    Ok(())
}

pub(super) fn refuse_malformed_commit(
    key: TaskKey,
    generation: GenerationId,
    commit: &CommitSha,
) -> Result<(), Refusal> {
    if is_object_id(commit.as_str()) {
        return Ok(());
    }
    Err(Refusal::MalformedCommit {
        key: key.0,
        generation: generation.0,
        value: commit.0.clone(),
    })
}
