use super::*;

#[cfg(test)]
mod append_and_kill_recovery;
#[cfg(test)]
mod coordinator_waits_and_timers;
#[cfg(test)]
mod registry_pause_witnesses;
#[cfg(test)]
mod run_end_completion;
#[cfg(test)]
mod shutdown_waits;
#[cfg(all(test, unix))]
mod verification_snapshots;
#[cfg(test)]
mod width_one_and_continued;

fn two_held(tag: &str) -> Wide {
    let tasks = two_independent();
    Wide::started_with(tag, &tasks, 2, WidePlans::default(), holding(&tasks, &[]))
}

fn first_invoking(view: &Quiescent<'_>) -> Option<Release> {
    let mut invoking = view.invoking.clone();
    invoking.sort();
    invoking.first().cloned().map(Release::Invocation)
}

fn gamma_halts_while_alpha_gates(view: &Quiescent<'_>) -> Option<Release> {
    let alpha_gating = view.invoking.iter().any(|invocation| {
        attempt_key(invocation) == Some(0)
            && matches!(role_of(invocation), Some(AttemptRole::Gate(_)))
    });
    if alpha_gating {
        released(view, |invocation| worker(invocation) == Some(TaskKey(2)))
    } else {
        released(view, |invocation| worker(invocation) == Some(TaskKey(0)))
    }
}

#[test]
fn a_pipeline_is_granted_while_a_continued_dispatchs_worktree_check_waits_on_a_torn_registration() {
    width_one_and_continued::run_a_pipeline_is_granted_while_a_continued_dispatchs_worktree_check_waits_on_a_torn_registration();
}

#[test]
fn the_width_one_step_runs_the_same_transitions_and_its_access_waits_by_sleeping() {
    width_one_and_continued::run_the_width_one_step_runs_the_same_transitions_and_its_access_waits_by_sleeping();
}

#[test]
fn every_append_of_the_width_one_step_a_retrys_settlement_included_folds_through_the_callers_hooks()
{
    width_one_and_continued::run_every_append_of_the_width_one_step_a_retrys_settlement_included_folds_through_the_callers_hooks();
}

#[test]
fn a_shutdown_answered_inside_a_dispatchs_head_check_dispatches_and_spawns_nothing() {
    shutdown_waits::run_a_shutdown_answered_inside_a_dispatchs_head_check_dispatches_and_spawns_nothing();
}

#[test]
fn a_shutdown_answered_inside_a_dispatchs_intent_starts_no_attempt_and_spawns_nothing() {
    shutdown_waits::run_a_shutdown_answered_inside_a_dispatchs_intent_starts_no_attempt_and_spawns_nothing();
}

#[test]
fn a_delayed_release_whose_worker_panicked_fails_its_witness() {
    shutdown_waits::run_a_delayed_release_whose_worker_panicked_fails_its_witness();
}

#[test]
fn a_shutdown_answered_inside_a_slow_dispatchs_intent_starts_no_attempt_and_spawns_nothing() {
    shutdown_waits::run_a_shutdown_answered_inside_a_slow_dispatchs_intent_starts_no_attempt_and_spawns_nothing();
}

#[test]
fn a_shutdown_answered_inside_a_continued_dispatchs_wait_starts_no_attempt() {
    shutdown_waits::run_a_shutdown_answered_inside_a_continued_dispatchs_wait_starts_no_attempt();
}

#[test]
fn a_shutdown_answered_inside_a_retrys_wait_starts_no_retry() {
    shutdown_waits::run_a_shutdown_answered_inside_a_retrys_wait_starts_no_retry();
}

#[test]
fn a_shutdown_answered_inside_a_settlements_wait_promotes_nothing() {
    shutdown_waits::run_a_shutdown_answered_inside_a_settlements_wait_promotes_nothing();
}

#[test]
fn a_shutdown_answered_inside_a_verifications_wait_starts_no_retry() {
    shutdown_waits::run_a_shutdown_answered_inside_a_verifications_wait_starts_no_retry();
}

#[test]
fn a_shutdown_answered_inside_a_repairs_wait_starts_no_repair_attempt() {
    shutdown_waits::run_a_shutdown_answered_inside_a_repairs_wait_starts_no_repair_attempt();
}

#[test]
fn a_shutdown_answered_inside_an_integrations_decision_prepares_and_publishes_nothing() {
    shutdown_waits::run_a_shutdown_answered_inside_an_integrations_decision_prepares_and_publishes_nothing();
}

#[test]
fn a_shutdown_answered_inside_a_publications_wait_publishes_nothing() {
    shutdown_waits::run_a_shutdown_answered_inside_a_publications_wait_publishes_nothing();
}

#[test]
fn a_shutdown_answered_inside_a_publications_swap_recheck_publishes_nothing() {
    shutdown_waits::run_a_shutdown_answered_inside_a_publications_swap_recheck_publishes_nothing();
}

#[test]
fn a_shutdown_answered_inside_a_stale_picks_wait_classifies_nothing_into_the_log() {
    shutdown_waits::run_a_shutdown_answered_inside_a_stale_picks_wait_classifies_nothing_into_the_log();
}

#[test]
fn a_shutdown_answered_inside_a_closures_wait_closes_nothing_further() {
    shutdown_waits::run_a_shutdown_answered_inside_a_closures_wait_closes_nothing_further();
}

#[test]
fn a_shutdown_answered_inside_a_finalizations_wait_finalizes_nothing_further() {
    shutdown_waits::run_a_shutdown_answered_inside_a_finalizations_wait_finalizes_nothing_further();
}

/// The follow-up C record's §6.11, with the proposed frozen hunk C-R1: a
/// shutdown answered inside a wait of the finalization scrub's registry
/// read ends the command there. Nothing is scrubbed and the execution root
/// stays, and the run is resumable.
#[test]
fn a_shutdown_answered_inside_a_finalizations_scrub_discovery_finalizes_nothing_further() {
    shutdown_waits::run_a_shutdown_answered_inside_a_finalizations_scrub_discovery_finalizes_nothing_further();
}

/// The follow-up C record's §6.11: a shutdown answered inside a wait of
/// the final sweep's registry read ends the command there. The sweep
/// removes nothing further, the execution root stays, and the run is
/// resumable, as B's contract has it for every wait on the coordinator.
#[test]
fn a_shutdown_answered_inside_a_final_sweeps_wait_removes_nothing_further() {
    shutdown_waits::run_a_shutdown_answered_inside_a_final_sweeps_wait_removes_nothing_further();
}

#[test]
fn a_shutdown_answered_during_a_registry_pause_dispatches_nothing_and_appends_nothing() {
    registry_pause_witnesses::run_a_shutdown_answered_during_a_registry_pause_dispatches_nothing_and_appends_nothing();
}

#[test]
fn a_shutdown_answered_during_an_admitted_dispatchs_pause_spawns_no_pipeline() {
    registry_pause_witnesses::run_a_shutdown_answered_during_an_admitted_dispatchs_pause_spawns_no_pipeline();
}

#[test]
fn a_shutdown_consumed_during_a_registry_wait_publishes_no_candidate() {
    registry_pause_witnesses::run_a_shutdown_consumed_during_a_registry_wait_publishes_no_candidate(
    );
}

#[test]
fn a_dispatch_begun_after_a_wait_answered_a_shutdown_appends_nothing() {
    registry_pause_witnesses::run_a_dispatch_begun_after_a_wait_answered_a_shutdown_appends_nothing(
    );
}

#[test]
fn a_publication_begun_after_a_wait_answered_a_shutdown_moves_no_ref() {
    registry_pause_witnesses::run_a_publication_begun_after_a_wait_answered_a_shutdown_moves_no_ref(
    );
}

#[test]
fn a_finalizations_registry_wait_answers_on_the_coordinator() {
    coordinator_waits_and_timers::run_a_finalizations_registry_wait_answers_on_the_coordinator();
}

#[test]
fn a_closures_registry_wait_answers_on_the_coordinator() {
    coordinator_waits_and_timers::run_a_closures_registry_wait_answers_on_the_coordinator();
}

/// The follow-up C record's §6.11, the proposed frozen hunk C-R1: the
/// frozen finalization's scrub enumerates through the coordinator's hooks
/// (`finalize.rs`'s `scrub_slots`, `intents_pausing`), so the registry read
/// that discovers earlier incarnations' instances waits through the
/// coordinator. It is the first registry access after `run_finished`. Without
/// C-R1 (`2c3e413c`) the read slept on the coordinator's thread.
#[test]
fn a_finalizations_scrub_discovery_answers_on_the_coordinator() {
    coordinator_waits_and_timers::run_a_finalizations_scrub_discovery_answers_on_the_coordinator();
}

#[test]
fn a_final_sweeps_registry_read_answers_on_the_coordinator() {
    coordinator_waits_and_timers::run_a_final_sweeps_registry_read_answers_on_the_coordinator();
}

#[test]
fn a_closures_snapshot_discovery_answers_on_the_coordinator() {
    coordinator_waits_and_timers::run_a_closures_snapshot_discovery_answers_on_the_coordinator();
}

#[cfg(target_os = "linux")]
#[test]
fn a_wait_answers_a_queued_shutdown_when_no_thread_can_be_started() {
    coordinator_waits_and_timers::run_a_wait_answers_a_queued_shutdown_when_no_thread_can_be_started();
}

#[cfg(target_os = "linux")]
#[test]
fn a_coordinator_whose_timer_cannot_start_refuses_before_it_appends_anything() {
    coordinator_waits_and_timers::run_a_coordinator_whose_timer_cannot_start_refuses_before_it_appends_anything();
}

#[test]
fn a_wait_whose_timer_unwinds_is_still_woken_and_the_timer_serves_the_next() {
    coordinator_waits_and_timers::run_a_wait_whose_timer_unwinds_is_still_woken_and_the_timer_serves_the_next();
}

#[test]
fn a_wait_that_begins_after_a_shutdown_does_not_wait() {
    coordinator_waits_and_timers::run_a_wait_that_begins_after_a_shutdown_does_not_wait();
}

#[test]
fn a_wait_after_its_timer_has_stopped_refuses_at_once_and_never_sleeps() {
    coordinator_waits_and_timers::run_a_wait_after_its_timer_has_stopped_refuses_at_once_and_never_sleeps();
}

#[cfg(unix)]
#[test]
fn a_verification_whose_snapshot_checkout_fails_after_the_takeover_ends_resumably_and_its_resume_reverifies()
 {
    verification_snapshots::run_a_verification_whose_snapshot_checkout_fails_after_the_takeover_ends_resumably_and_its_resume_reverifies();
}

#[cfg(unix)]
#[test]
fn a_verification_whose_snapshot_destination_cannot_be_made_defers_as_before() {
    verification_snapshots::run_a_verification_whose_snapshot_destination_cannot_be_made_defers_as_before();
}

#[test]
fn append_error_under_concurrency_cancels_pipelines_and_folds_nothing_from_memory() {
    append_and_kill_recovery::run_append_error_under_concurrency_cancels_pipelines_and_folds_nothing_from_memory();
}

#[test]
fn an_append_error_releases_a_running_invocation_only_when_its_end_establishes_its_process_gone() {
    append_and_kill_recovery::run_an_append_error_releases_a_running_invocation_only_when_its_end_establishes_its_process_gone();
}

#[test]
fn append_error_inside_closure_ends_command_and_resume_completes_closure_at_width_three() {
    append_and_kill_recovery::run_append_error_inside_closure_ends_command_and_resume_completes_closure_at_width_three();
}

#[test]
fn kill_inside_closure_recovers_at_width_three() {
    append_and_kill_recovery::run_kill_inside_closure_recovers_at_width_three();
}

#[test]
fn authorized_publication_completed_at_run_end() {
    run_end_completion::run_authorized_publication_completed_at_run_end();
}

#[test]
fn prepared_publication_completed_at_run_end() {
    run_end_completion::run_prepared_publication_completed_at_run_end();
}

#[test]
fn promoting_completed_by_the_closure_at_run_end() {
    run_end_completion::run_promoting_completed_by_the_closure_at_run_end();
}

#[test]
fn retained_generation_closed_at_run_end_at_width_three() {
    run_end_completion::run_retained_generation_closed_at_run_end_at_width_three();
}

#[test]
fn a_run_whose_branch_moved_back_after_its_last_merge_is_not_recorded_complete() {
    run_end_completion::run_a_run_whose_branch_moved_back_after_its_last_merge_is_not_recorded_complete();
}

#[test]
fn a_halted_run_whose_branch_is_gone_is_not_recorded_as_ended() {
    run_end_completion::run_a_halted_run_whose_branch_is_gone_is_not_recorded_as_ended();
}

#[test]
fn a_parked_run_whose_branch_moved_back_is_not_recorded_as_ended() {
    run_end_completion::run_a_parked_run_whose_branch_moved_back_is_not_recorded_as_ended();
}

#[test]
fn a_budget_stopped_run_whose_branch_moved_back_is_not_recorded_as_ended() {
    run_end_completion::run_a_budget_stopped_run_whose_branch_moved_back_is_not_recorded_as_ended();
}

#[test]
fn a_run_with_nothing_merged_does_not_end_without_its_branch() {
    run_end_completion::run_a_run_with_nothing_merged_does_not_end_without_its_branch();
}

#[test]
fn a_halted_run_at_width_three_keeps_the_candidate_its_refused_end_promoted() {
    run_end_completion::run_a_halted_run_at_width_three_keeps_the_candidate_its_refused_end_promoted();
}
