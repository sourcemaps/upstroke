#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

#[cfg(test)]
mod closure_outcomes;
#[cfg(test)]
mod closure_scrub_and_faults;
#[cfg(test)]
mod deferred_closure;
#[cfg(test)]
mod lease_holds;
#[cfg(test)]
mod mount_and_staging_kills;

pub(super) const STAGING_PATH_KILL_CHILD: &str =
    "engine::topology::recover::tests::staging_path_kill_child";

fn plant_live(
    fixture: &Fixture,
    handle: &mut RunHandle,
    bodies: Vec<TopologyEventBody>,
    hooks: &mut dyn TopologyHooks,
) {
    use crate::engine::topology::emit::{EmitState, RunIdentity, emit};
    use crate::engine::topology::identity::Reservations;
    let identity = RunIdentity {
        run_id: RUN_ID.to_owned(),
        inputs: fixture.inputs(),
        committed_first_line_sha256: Some(handle.committed_first_line_sha256.clone()),
    };
    let mut reservations = Reservations::new();
    let mut warnings = Vec::new();
    for body in bodies {
        let kind = body.kind().to_owned();
        let mut state = EmitState {
            fold: &mut handle.fold,
            log: &mut handle.log,
            events: &mut handle.events,
            reservations: &mut reservations,
            warnings: &mut warnings,
        };
        emit(&identity, &mut state, &Frozen, body, hooks)
            .unwrap_or_else(|error| panic!("`{kind}` is appended in the live epoch: {error:?}"));
    }
}

fn refuses_end(fold: &TopologyFold, outcome: RunOutcome, halted_at: Option<TaskKey>) -> String {
    let refused = fold
        .plan_transition(&event(run_finished(outcome.clone(), halted_at)))
        .expect_err("the fold refuses this end");
    assert!(
        matches!(
            refused,
            crate::topology::fold::FoldError::OutcomeMismatch { .. }
        ),
        "`run_finished({outcome:?})` is refused as an outcome mismatch and not as anything else: \
         {refused}"
    );
    refused.to_string()
}

fn accepts_end(fold: &TopologyFold, outcome: RunOutcome, halted_at: Option<TaskKey>) {
    fold.plan_transition(&event(run_finished(outcome.clone(), halted_at)))
        .unwrap_or_else(|error| panic!("`run_finished({outcome:?})` is the derived end: {error}"));
}

#[test]
fn a_kill_before_the_gate_containers_git_view_is_mounted_is_reclaimed_by_the_next_resume() {
    mount_and_staging_kills::run_a_kill_before_the_gate_containers_git_view_is_mounted_is_reclaimed_by_the_next_resume();
}

#[test]
fn a_kill_after_the_gate_containers_git_view_is_mounted_is_reclaimed_by_the_next_resume() {
    mount_and_staging_kills::run_a_kill_after_the_gate_containers_git_view_is_mounted_is_reclaimed_by_the_next_resume();
}

#[cfg(unix)]
#[test]
fn a_resume_over_a_creation_prefix_waits_out_a_lease_copy_a_sibling_fork_kept_from_its_ref_write() {
    lease_holds::run_a_resume_over_a_creation_prefix_waits_out_a_lease_copy_a_sibling_fork_kept_from_its_ref_write();
}

#[cfg(unix)]
#[test]
fn a_lease_copy_a_sibling_fork_kept_from_the_first_resume_is_waited_out_before_its_death_is_read() {
    lease_holds::run_a_lease_copy_a_sibling_fork_kept_from_the_first_resume_is_waited_out_before_its_death_is_read();
}

#[cfg(unix)]
#[test]
fn a_lease_copy_that_outlives_the_bound_still_fails_the_first_incarnations_death() {
    lease_holds::run_a_lease_copy_that_outlives_the_bound_still_fails_the_first_incarnations_death(
    );
}

#[cfg(unix)]
#[test]
fn a_lease_observation_that_fails_still_fails_the_first_incarnations_death_at_once() {
    lease_holds::run_a_lease_observation_that_fails_still_fails_the_first_incarnations_death_at_once();
}

#[cfg(unix)]
#[test]
fn a_lease_observation_that_fails_still_fails_a_creation_prefixs_first_resume_at_once() {
    lease_holds::run_a_lease_observation_that_fails_still_fails_a_creation_prefixs_first_resume_at_once();
}

#[cfg(unix)]
#[test]
fn a_lease_copy_that_outlives_the_bound_still_refuses_a_creation_prefixs_first_resume() {
    lease_holds::run_a_lease_copy_that_outlives_the_bound_still_refuses_a_creation_prefixs_first_resume();
}

#[test]
fn a_kill_after_the_staging_intent_leaves_an_intent_the_next_resume_reclaims_and_the_candidate_integrates()
 {
    mount_and_staging_kills::run_a_kill_after_the_staging_intent_leaves_an_intent_the_next_resume_reclaims_and_the_candidate_integrates();
}

#[test]
fn a_kill_before_the_staging_worktree_is_added_leaves_an_intent_the_next_resume_reclaims_and_the_candidate_integrates()
 {
    mount_and_staging_kills::run_a_kill_before_the_staging_worktree_is_added_leaves_an_intent_the_next_resume_reclaims_and_the_candidate_integrates();
}

#[test]
fn a_kill_after_the_proposals_pin_leaves_a_pinned_staging_worktree_the_next_resume_reclaims_with_its_pin_and_the_candidate_integrates()
 {
    mount_and_staging_kills::run_a_kill_after_the_proposals_pin_leaves_a_pinned_staging_worktree_the_next_resume_reclaims_with_its_pin_and_the_candidate_integrates();
}

#[test]
fn closure_refuses_an_in_flight_generation_and_an_unresolved_transaction_before_any_append() {
    closure_outcomes::run_closure_refuses_an_in_flight_generation_and_an_unresolved_transaction_before_any_append();
}

#[test]
fn a_live_worktree_missing_close_reclaims_the_generations_worktree_and_intent() {
    closure_scrub_and_faults::run_a_live_worktree_missing_close_reclaims_the_generations_worktree_and_intent();
}

#[test]
fn over_budget_prefix_without_budget_exceeded_is_not_ending() {
    closure_outcomes::run_over_budget_prefix_without_budget_exceeded_is_not_ending();
}

#[test]
fn run_finished_complete_refused_with_queued_candidate() {
    closure_outcomes::run_run_finished_complete_refused_with_queued_candidate();
}

#[test]
fn run_finished_parked_refused_with_admissible_work() {
    closure_outcomes::run_run_finished_parked_refused_with_admissible_work();
}

#[test]
fn run_finished_parked_or_complete_refused_while_deferred_items_exist() {
    deferred_closure::run_run_finished_parked_or_complete_refused_while_deferred_items_exist();
}

#[test]
fn run_finished_halted_and_budget_exceeded_accepted_with_deferred_items() {
    deferred_closure::run_run_finished_halted_and_budget_exceeded_accepted_with_deferred_items();
}

#[test]
fn a_fault_between_the_closure_close_and_its_scrub_is_reclaimed_by_the_next_resume() {
    closure_scrub_and_faults::run_a_fault_between_the_closure_close_and_its_scrub_is_reclaimed_by_the_next_resume();
}

#[test]
fn an_append_error_at_the_run_ending_close_ends_the_command_and_the_next_resume_closes_the_generation()
 {
    closure_scrub_and_faults::run_an_append_error_at_the_run_ending_close_ends_the_command_and_the_next_resume_closes_the_generation();
}

#[test]
fn run_finished_budget_exceeded_refused_after_halting_drain_settlement() {
    closure_outcomes::run_run_finished_budget_exceeded_refused_after_halting_drain_settlement();
}

#[test]
fn run_finished_halted_accepted_after_declined_verification_park() {
    closure_outcomes::run_run_finished_halted_accepted_after_declined_verification_park();
}

#[test]
fn replayed_conflicting_outcome_refused() {
    closure_outcomes::run_replayed_conflicting_outcome_refused();
}
