#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

#[cfg(test)]
mod barrier_and_order;
#[cfg(test)]
mod driver_execution;
#[cfg(test)]
mod escalation_and_briefs;
#[cfg(test)]
mod profiles_and_plans;
#[cfg(test)]
mod settlement_and_refusals;

pub(super) use self::driver_execution::{
    run_a_dependent_task_is_dispatched_into_its_dependencys_merged_work,
    run_a_dispatch_recorded_before_this_rule_resumes_at_the_base_it_recorded,
};
pub(super) use self::escalation_and_briefs::run_the_retaining_incarnation_retries_in_place;

#[test]
fn the_barrier_is_the_only_topology_route_from_a_proven_prefix_to_an_append_handle() {
    barrier_and_order::run_the_barrier_is_the_only_topology_route_from_a_proven_prefix_to_an_append_handle();
}

#[test]
fn the_recovery_order_performs_every_step_the_packet_names() {
    barrier_and_order::run_the_recovery_order_performs_every_step_the_packet_names();
}

#[test]
fn the_transcribed_recovery_steps_are_the_packets_eleven() {
    barrier_and_order::run_the_transcribed_recovery_steps_are_the_packets_eleven();
}

#[test]
fn resume_recreates_an_open_no_attempt_worktree_at_its_base() {
    barrier_and_order::run_resume_recreates_an_open_no_attempt_worktree_at_its_base();
}

#[test]
fn an_inherited_lease_on_an_ordinary_task_is_refused_at_the_barrier_before_step_g() {
    barrier_and_order::run_an_inherited_lease_on_an_ordinary_task_is_refused_at_the_barrier_before_step_g();
}

#[test]
fn the_recovery_order_hands_the_run_on_rather_than_dropping_it() {
    barrier_and_order::run_the_recovery_order_hands_the_run_on_rather_than_dropping_it();
}

#[test]
fn the_driver_takes_over_from_the_recovery_order_and_steps() {
    driver_execution::run_the_driver_takes_over_from_the_recovery_order_and_steps();
}

#[test]
fn a_run_assembled_with_a_profiled_pool_hands_its_worker_that_profile() {
    profiles_and_plans::run_a_run_assembled_with_a_profiled_pool_hands_its_worker_that_profile();
}

#[test]
fn the_driver_carries_an_accepted_attempt_through_the_candidate_sequence() {
    driver_execution::run_the_driver_carries_an_accepted_attempt_through_the_candidate_sequence();
}

#[test]
fn a_runs_spend_is_the_same_live_as_on_replay() {
    driver_execution::run_a_runs_spend_is_the_same_live_as_on_replay();
}

#[test]
fn the_driver_settles_an_outage_from_the_folds_deferral_count() {
    settlement_and_refusals::run_the_driver_settles_an_outage_from_the_folds_deferral_count();
}

#[test]
fn the_driver_parks_an_attempt_with_the_question_it_raised() {
    settlement_and_refusals::run_the_driver_parks_an_attempt_with_the_question_it_raised();
}

#[test]
fn the_driver_refuses_a_tree_a_filter_has_transformed() {
    settlement_and_refusals::run_the_driver_refuses_a_tree_a_filter_has_transformed();
}

#[test]
fn a_refused_step_leaves_no_entitlement_held() {
    settlement_and_refusals::run_a_refused_step_leaves_no_entitlement_held();
}

#[test]
fn a_retried_worker_is_told_what_the_last_attempt_failed_on() {
    escalation_and_briefs::run_a_retried_worker_is_told_what_the_last_attempt_failed_on();
}

#[test]
fn the_driver_escalates_onto_the_rung_above() {
    escalation_and_briefs::run_the_driver_escalates_onto_the_rung_above();
}

#[test]
fn the_driver_dispatches_at_the_rung_the_log_records() {
    escalation_and_briefs::run_the_driver_dispatches_at_the_rung_the_log_records();
}

#[test]
fn a_crash_does_not_erase_what_the_last_attempt_was_told_to_fix() {
    escalation_and_briefs::run_a_crash_does_not_erase_what_the_last_attempt_was_told_to_fix();
}

#[test]
fn an_escalation_after_a_crash_carries_the_accumulated_feedback() {
    escalation_and_briefs::run_an_escalation_after_a_crash_carries_the_accumulated_feedback();
}

#[test]
fn a_log_predating_the_detail_field_folds_and_resumes() {
    escalation_and_briefs::run_a_log_predating_the_detail_field_folds_and_resumes();
}

#[test]
fn the_driver_spends_the_allowance_the_log_records() {
    settlement_and_refusals::run_the_driver_spends_the_allowance_the_log_records();
}

#[test]
fn the_loop_continues_an_attempt_recovery_recreated() {
    driver_execution::run_the_loop_continues_an_attempt_recovery_recreated();
}

#[test]
fn a_reviewer_runs_at_the_review_effort_not_the_implementers() {
    profiles_and_plans::run_a_reviewer_runs_at_the_review_effort_not_the_implementers();
}

#[test]
fn a_plan_carries_the_credential_profile_of_its_pool() {
    profiles_and_plans::run_a_plan_carries_the_credential_profile_of_its_pool();
}

#[test]
fn the_loop_inherits_the_committed_digest_recovery_verified() {
    barrier_and_order::run_the_loop_inherits_the_committed_digest_recovery_verified();
}

#[test]
fn a_prepared_pin_without_a_candidate_record_is_orphan_residue() {
    barrier_and_order::run_a_prepared_pin_without_a_candidate_record_is_orphan_residue();
}

#[test]
fn a_rate_limited_included_pool_never_moves_the_run_to_a_paid_pool_of_its_agent() {
    profiles_and_plans::run_a_rate_limited_included_pool_never_moves_the_run_to_a_paid_pool_of_its_agent();
}

#[test]
fn a_reviewer_is_planned_on_its_agents_included_pool_though_a_paid_one_is_listed_first() {
    profiles_and_plans::run_a_reviewer_is_planned_on_its_agents_included_pool_though_a_paid_one_is_listed_first();
}
