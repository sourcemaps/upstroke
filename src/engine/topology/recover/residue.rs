use crate::error::UpstrokeError;
use crate::topology::events::{CommitSha, GitRef, SequenceId, TopologyEvent, TopologyEventBody};
use crate::topology::fold::TopologyFold;
use crate::topology::registry::TaskKey;
use crate::workspace_manager::WorkspaceManager;

use super::super::create::{IntegrationRefs, ensure_integration_ref};
use super::super::seams::TopologyHooks;
use super::{EmitContext, PreflightCertified, emit, events_of, fold_of, started_of, task_keys};

pub fn finish_integration(
    certified: &mut PreflightCertified,
    manager: &WorkspaceManager,
    context: &mut EmitContext<'_>,
) -> Result<(), UpstrokeError> {
    use crate::topology::fold::TransactionClass;
    let Some(transaction) = fold_of(certified).transaction() else {
        return reclaim_snapshot_residue(manager, context);
    };
    let sequence = transaction.sequence;
    match &transaction.class {
        TransactionClass::Prepared { .. } => {
            let authorized =
                crate::engine::topology::integrate::Authorized::from_fold(fold_of(certified))?
                    .ok_or_else(|| UpstrokeError::Refused {
                        message: "the proven prefix records a Prepared transaction the recovery \
                                  could not read as an authorization"
                            .to_owned(),
                    })?;
            let mut journal = RecoveryJournal { certified, context };
            crate::engine::topology::integrate::publish(&mut journal, manager, authorized)?;
        }
        TransactionClass::VerificationStarted {
            basis,
            proposed_sha,
            ..
        } => {
            let pin = match basis {
                crate::topology::events::VerificationBasis::StaleClean { prepared_ref } => {
                    Some((prepared_ref.clone(), proposed_sha.clone()))
                }
                crate::topology::events::VerificationBasis::AlreadyPresent => None,
            };
            let cancelled = fold_of(certified).task_state(transaction.candidate.key)
                == Some(crate::topology::fold::TaskState::Failed);
            emit(
                certified,
                context,
                TopologyEventBody::MergeVerificationInterrupted {
                    data: crate::topology::events::MergeVerificationInterrupted {
                        sequence,
                        detail: if cancelled {
                            "a decline, or a lineage member's failed settlement, failed this \
                             verification's lineage and cancelled it, and the coordinator that \
                             started it did not survive it; recovery step (f) settles it \
                             interrupted, and its candidate, whose task failed, is not verified \
                             again"
                        } else {
                            "the coordinator that started this verification did not survive \
                             it; recovery step (f) settles it interrupted and the candidate \
                             re-verifies under a new sequence"
                        }
                        .to_owned(),
                    },
                },
            )?;
            let staging = crate::engine::topology::integrate::staging_slot(sequence);
            if let Some((pin, proposed)) = &pin {
                crate::engine::topology::integrate::prune_pin(
                    context.hooks,
                    manager,
                    pin,
                    proposed,
                )?;
            }
            manager.remove_worktree(context.hooks.effects(), &staging)?;
            manager.remove_intent(context.hooks.effects(), &staging)?;
        }
    }
    reclaim_snapshot_residue(manager, context)
}

pub(super) fn reclaim_snapshot_residue(
    manager: &WorkspaceManager,
    context: &mut EmitContext<'_>,
) -> Result<(), UpstrokeError> {
    for slot in manager.intents()? {
        if matches!(slot, crate::workspace_manager::Slot::Snapshot { .. }) {
            manager.remove_worktree(context.hooks.effects(), &slot)?;
            manager.remove_intent(context.hooks.effects(), &slot)?;
        }
    }
    Ok(())
}

struct PinnedSequence {
    sequence: SequenceId,
    pin: GitRef,
    proposed: CommitSha,
}

fn pinned_sequences(events: &[TopologyEvent]) -> Vec<PinnedSequence> {
    events
        .iter()
        .filter_map(|event| match &event.body {
            TopologyEventBody::MergeVerificationStarted { data } => match &data.basis {
                crate::topology::events::VerificationBasis::StaleClean { prepared_ref } => {
                    Some(PinnedSequence {
                        sequence: data.sequence,
                        pin: prepared_ref.clone(),
                        proposed: data.proposed_sha.clone(),
                    })
                }
                crate::topology::events::VerificationBasis::AlreadyPresent => None,
            },
            _ => None,
        })
        .collect()
}

pub(super) fn reclaim_stale_residue(
    certified: &PreflightCertified,
    manager: &WorkspaceManager,
    context: &mut EmitContext<'_>,
) -> Result<Option<GitRef>, UpstrokeError> {
    let fold = fold_of(certified);
    let run_id = fold
        .started()
        .ok_or_else(|| UpstrokeError::Refused {
            message: "the proven prefix has no run".to_owned(),
        })?
        .run_id
        .as_str();
    let open = fold.transaction().map(|transaction| transaction.sequence);
    let live_staging = open.map(crate::engine::topology::integrate::staging_slot);

    for slot in manager.intents()? {
        if matches!(slot, crate::workspace_manager::Slot::Staging { .. })
            && Some(&slot) != live_staging.as_ref()
        {
            manager.remove_worktree(context.hooks.effects(), &slot)?;
            manager.remove_intent(context.hooks.effects(), &slot)?;
        }
    }

    let mut live_pin = None;
    for pinned in pinned_sequences(events_of(certified)) {
        // The first-line digest does not authenticate later events, so the pin is compared with the
        // name generated for this run and sequence.
        let own = crate::engine::topology::integrate::prepared_pin_ref(run_id, pinned.sequence);
        if pinned.pin != own {
            return Err(UpstrokeError::Refused {
                message: format!(
                    "verification `{}` records pin `{}`. Expected `{}`. Restore a trusted copy of \
                     the run or start a new run",
                    pinned.sequence.0, pinned.pin.0, own.0
                ),
            });
        }
        if Some(pinned.sequence) == open {
            if let Some(found) = manager.direct_ref_target(pinned.pin.as_str())? {
                if found != pinned.proposed.0 {
                    return Err(
                        crate::engine::topology::integrate::Refusal::PinSubstituted {
                            sequence: pinned.sequence.0,
                            refname: pinned.pin.0,
                            found,
                            expected: pinned.proposed.0,
                        }
                        .into(),
                    );
                }
            }
            live_pin = Some(pinned.pin);
        } else {
            crate::engine::topology::integrate::prune_pin(
                context.hooks,
                manager,
                &pinned.pin,
                &pinned.proposed,
            )?;
        }
    }

    if open.is_none() {
        let next = fold.next_sequence().ok_or_else(|| UpstrokeError::Refused {
            message: "the proven prefix has no run".to_owned(),
        })?;
        let orphan = crate::engine::topology::integrate::prepared_pin_ref(run_id, next);
        if let Some(found) = manager.direct_ref_target(orphan.as_str())? {
            manager.delete_ref_expected_old(
                context.hooks.effects(),
                crate::topology::effects::RefSite::DeletePreparedPin,
                orphan.as_str(),
                &found,
            )?;
        }
    }
    Ok(live_pin)
}

pub fn finish_promotions(
    certified: &mut PreflightCertified,
    manager: &WorkspaceManager,
    context: &mut EmitContext<'_>,
) -> Result<Vec<TaskKey>, UpstrokeError> {
    let run_id = fold_of(certified)
        .started()
        .ok_or_else(|| UpstrokeError::Refused {
            message: "the proven prefix has no run".to_owned(),
        })?
        .run_id
        .clone();

    let mut unfinished = Vec::new();
    let mut orphans = Vec::new();
    {
        let fold = fold_of(certified);
        for key in task_keys(fold) {
            let recovery =
                crate::engine::topology::candidate::recovery_for(manager, &run_id, fold, key)?;
            if let Some(promoting) = recovery.promotion {
                unfinished.push(promoting);
            }
            if let Some(orphan) = recovery.orphan_pin {
                orphans.push(orphan);
            }
        }
    }

    for orphan in orphans {
        crate::engine::topology::candidate::prune_orphan_pin(manager, context.hooks, orphan)?;
    }

    let mut finished = Vec::new();
    for promoting in unfinished {
        let key = promoting.candidate().key;
        let generation = promoting.candidate().generation;
        let slot = crate::engine::topology::dispatch::task_slot(key, generation);

        let referenced = crate::engine::topology::candidate::create_candidates_ref(
            manager,
            &mut *context.hooks,
            promoting,
        )?;
        let created = {
            let mut journal = RecoveryJournal { certified, context };
            crate::engine::topology::candidate::append_candidate_created(&mut journal, referenced)?
        };
        crate::engine::topology::candidate::reclaim_after_creation(
            manager,
            &mut *context.hooks,
            &slot,
            created,
        )?;
        finished.push(key);
    }
    Ok(finished)
}

struct RecoveryJournal<'c, 'e, 'x> {
    certified: &'c mut PreflightCertified,
    context: &'e mut EmitContext<'x>,
}

impl crate::engine::topology::candidate::CandidateJournal for RecoveryJournal<'_, '_, '_> {
    fn emit(&mut self, body: TopologyEventBody) -> Result<(), UpstrokeError> {
        emit(self.certified, self.context, body)
    }

    fn fold(&self) -> &TopologyFold {
        fold_of(self.certified)
    }
}

impl crate::engine::topology::integrate::IntegrationJournal for RecoveryJournal<'_, '_, '_> {
    fn emit(&mut self, body: TopologyEventBody) -> Result<(), UpstrokeError> {
        emit(self.certified, self.context, body)
    }

    fn fold(&self) -> &TopologyFold {
        fold_of(self.certified)
    }

    fn hooks(&mut self) -> &mut dyn TopologyHooks {
        self.context.hooks
    }

    fn converted(&mut self, _key: TaskKey) -> Result<(), UpstrokeError> {
        Ok(())
    }
}

pub fn ensure_recorded_integration_ref(
    certified: &PreflightCertified,
    refs: &dyn IntegrationRefs,
    hooks: &mut dyn TopologyHooks,
) -> Result<(), UpstrokeError> {
    let started = started_of(certified);
    let refname = started.integration_ref.as_str();
    let authorized =
        crate::engine::topology::integrate::authorized_head(started, events_of(certified));
    let Some(sequence) = authorized.published_by else {
        return ensure_integration_ref(refs, hooks.effects(), refname, started.base_sha.as_str());
    };
    let published = authorized.head;
    refs.assert_publishable(refname)?;
    match refs.direct_target(refname)? {
        Some(at) if at == published.0 => Ok(()),
        Some(at) => Err(UpstrokeError::Refused {
            message: format!(
                "the integration ref `{refname}` is at {at} and the log's latest publication, \
                 sequence {}, put it at {published}; the log and the integration ref no longer \
                 describe the same run, so nothing is moved and the run does not continue",
                sequence.0
            ),
        }),
        None => Err(UpstrokeError::Refused {
            message: format!(
                "the integration ref `{refname}` names nothing and the log's latest publication, \
                 sequence {}, put it at {published}; a published run's ref is never recreated \
                 from its base, so nothing is created and the run does not continue",
                sequence.0
            ),
        }),
    }
}
