#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

#[cfg(test)]
mod candidate_kills;
#[cfg(test)]
mod checkout_barriers;
#[cfg(test)]
mod helpers;
#[cfg(test)]
mod root_and_lineages;
#[cfg(test)]
mod staging_recovery;

pub(super) use self::candidate_kills::{
    AttemptResidue, a_kill_at_the_candidate_pins_deletion_converges_on_the_next_resume,
    a_kill_inside_the_attempt_is_settled_interrupted_by_the_next_resume_which_reclaims_what_it_left,
    kill_the_candidate_sequence,
    run_a_kill_before_the_candidate_commit_is_written_is_settled_interrupted_and_the_next_generation_writes_it,
    run_candidate_sequence_kill_child,
};
pub(super) use self::checkout_barriers::{
    run_a_checkouts_deletion_is_made_durable_before_its_intent_is_removed,
    run_a_failed_checkout_barrier_is_retried_before_its_intent_is_removed,
    run_a_failed_execution_root_barrier_is_retried_before_the_intent_is_removed,
    run_an_absent_checkout_retries_its_parent_barrier,
};
pub(super) use self::helpers::{
    assert_replays_twice_equal, assert_staging_residue_reclaimed,
    assert_the_candidate_integrates_under_the_next_sequence_on_the_moved_head,
    interrupted_sequences, kinds_after, object_present, plant_snapshot, plant_staging_intent,
    plant_staging_worktree, plant_stale_queued_candidate, plant_stale_verification,
    prepared_candidates_of, registered_with_git, staging, worktree_git_dir,
};
pub(super) use self::root_and_lineages::{
    run_a_fault_after_the_execution_root_is_recreated_leaves_the_root_and_the_next_resume_adopts_it,
    run_a_fresh_incarnation_closes_a_retained_repair_generation_lineage_held_and_the_next_materializes_again,
    run_a_resume_after_finalization_pruned_the_execution_root_and_the_pins_recreates_the_root_and_integrates_the_queued_candidate,
    run_two_lineages_publish_in_lineage_order_and_the_younger_candidate_waits_behind_the_older,
};
pub(super) use self::staging_recovery::{
    run_a_clean_staging_worktree_left_at_the_integration_head_is_reclaimed_and_the_candidate_integrates,
    run_a_kill_before_the_proposals_pin_leaves_a_picked_staging_worktree_the_next_resume_reclaims_and_the_candidate_integrates,
    run_a_resume_over_a_stale_queued_candidate_with_nothing_staged_takes_the_staging_path_and_publishes_the_proposal,
    run_sampled_cherry_pick_child_kills_every_residue_classified_and_recovered,
    run_staging_path_kill_child,
};

struct EffectKilledAt {
    inner: HarnessTopologyHooks,
    effects: KillingEffects,
}

struct KillingEffects {
    inner: crate::workspace_manager::HarnessEffects,
    harness: Arc<Mutex<HookHarness>>,
    at: (EffectSiteId, HookPhase),
}

impl EffectKilledAt {
    fn new(harness: &Arc<Mutex<HookHarness>>, at: (EffectSiteId, HookPhase)) -> Self {
        Self {
            inner: HarnessTopologyHooks::new(Arc::clone(harness)),
            effects: KillingEffects {
                inner: crate::workspace_manager::HarnessEffects::new(Arc::clone(harness)),
                harness: Arc::clone(harness),
                at,
            },
        }
    }
}

impl crate::workspace_manager::EffectHooks for KillingEffects {
    fn phase(&mut self, site: EffectSiteId, phase: HookPhase) -> Injection {
        let answered = self.inner.phase(site, phase);
        if (site, phase) == self.at {
            crate::observations::Exported::new(Arc::clone(&self.harness)).carried(Injection::Kill)
        } else {
            answered
        }
    }

    fn refusal_cause(&self) -> Option<String> {
        self.inner.refusal_cause()
    }
}

impl TopologyHooks for EffectKilledAt {
    fn effects(&mut self) -> &mut dyn crate::workspace_manager::EffectHooks {
        &mut self.effects
    }

    fn rundir(&mut self) -> &mut dyn rundir::RunDirHooks {
        self.inner.rundir()
    }

    fn events(&mut self) -> &mut dyn crate::events::log::EventHooks {
        self.inner.events()
    }

    fn container(&mut self) -> &mut dyn crate::runner::container::ContainerHooks {
        self.inner.container()
    }

    fn spawn(&mut self) -> &mut dyn crate::agent::proc::SpawnHooks {
        self.inner.spawn()
    }

    fn folded(&mut self, fold: &TopologyFold, events: &[TopologyEvent]) {
        self.inner.folded(fold, events);
    }
}
