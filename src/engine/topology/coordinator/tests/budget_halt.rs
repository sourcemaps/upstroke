#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

#[cfg(test)]
mod budget_stop_and_drain;
#[cfg(test)]
mod concurrency_invariants;
#[cfg(test)]
mod halt_and_lineage_cancellation;
#[cfg(test)]
mod pipeline_faults;
#[cfg(test)]
mod run_finished_outcomes;
#[cfg(test)]
mod seeded_projections;

#[test]
fn over_budget_prefix_without_budget_exceeded_is_not_ending_at_width_three() {
    budget_stop_and_drain::over_budget_prefix_without_budget_exceeded_is_not_ending_at_width_three(
    );
}

#[test]
fn a_budget_stop_drains_live_pipelines_to_their_settlements_and_ends_budget_exceeded() {
    budget_stop_and_drain::a_budget_stop_drains_live_pipelines_to_their_settlements_and_ends_budget_exceeded();
}

#[test]
fn the_overshoot_notes_bound_the_remaining_spend_of_every_pipeline_live_at_the_stop() {
    budget_stop_and_drain::the_overshoot_notes_bound_the_remaining_spend_of_every_pipeline_live_at_the_stop();
}

#[test]
fn run_finished_halted_and_budget_exceeded_accepted_with_deferred_items_at_width_three() {
    run_finished_outcomes::run_finished_halted_and_budget_exceeded_accepted_with_deferred_items_at_width_three();
}

#[test]
fn run_finished_budget_exceeded_refused_after_halting_drain_settlement_at_width_three() {
    budget_stop_and_drain::run_finished_budget_exceeded_refused_after_halting_drain_settlement_at_width_three();
}

#[test]
fn a_halting_settlement_drained_after_a_budget_stop_cancels_the_live_worker_and_ends_halted_at_width_three()
 {
    budget_stop_and_drain::a_halting_settlement_drained_after_a_budget_stop_cancels_the_live_worker_and_ends_halted_at_width_three();
}

#[test]
fn a_halt_whose_cancelled_process_is_unresolved_ends_the_command_without_closing() {
    halt_and_lineage_cancellation::a_halt_whose_cancelled_process_is_unresolved_ends_the_command_without_closing();
}

#[test]
fn run_finished_complete_refused_with_queued_candidate_at_width_three() {
    run_finished_outcomes::run_finished_complete_refused_with_queued_candidate_at_width_three();
}

#[test]
fn run_finished_parked_refused_with_admissible_work_at_width_three() {
    run_finished_outcomes::run_finished_parked_refused_with_admissible_work_at_width_three();
}

#[test]
fn run_finished_parked_or_complete_refused_while_deferred_items_exist_at_width_three() {
    run_finished_outcomes::run_finished_parked_or_complete_refused_while_deferred_items_exist_at_width_three();
}

#[test]
fn run_finished_halted_accepted_after_declined_verification_park_at_width_three() {
    run_finished_outcomes::run_finished_halted_accepted_after_declined_verification_park_at_width_three();
}

#[test]
fn replayed_conflicting_outcome_refused_at_width_three() {
    run_finished_outcomes::replayed_conflicting_outcome_refused_at_width_three();
}

#[test]
fn a_verifications_review_spend_is_charged_before_the_next_selection() {
    budget_stop_and_drain::a_verifications_review_spend_is_charged_before_the_next_selection();
}

#[test]
fn a_closure_never_settles_in_flight_work_its_coordinator_did_not_cancel() {
    halt_and_lineage_cancellation::a_closure_never_settles_in_flight_work_its_coordinator_did_not_cancel();
}

#[test]
fn one_seed_reproduces_one_run_down_to_what_each_process_saw_when_it_started() {
    seeded_projections::one_seed_reproduces_one_run_down_to_what_each_process_saw_when_it_started();
}

#[test]
fn out_of_order_completions_bind_to_their_own_identities_under_seeded_permutations() {
    seeded_projections::out_of_order_completions_bind_to_their_own_identities_under_seeded_permutations();
}

#[test]
fn independent_tasks_dispatch_together_and_keep_per_key_projections_under_every_seed() {
    seeded_projections::independent_tasks_dispatch_together_and_keep_per_key_projections_under_every_seed();
}

#[test]
fn selecting_attempt_level_events_by_a_kind_field_keeps_nothing_and_is_rejected() {
    seeded_projections::selecting_attempt_level_events_by_a_kind_field_keeps_nothing_and_is_rejected();
}

#[test]
fn a_keys_attempt_level_projection_depends_on_its_own_trace_alone() {
    seeded_projections::a_keys_attempt_level_projection_depends_on_its_own_trace_alone();
}

#[test]
fn a_chain_plan_projects_identically_at_widths_three_and_one() {
    seeded_projections::a_chain_plan_projects_identically_at_widths_three_and_one();
}

#[test]
fn concurrent_attempts_at_one_generation_and_attempt_use_distinct_snapshot_slots() {
    concurrency_invariants::concurrent_attempts_at_one_generation_and_attempt_use_distinct_snapshot_slots();
}

#[test]
fn live_state_equals_replay_after_every_append_at_width_three() {
    concurrency_invariants::live_state_equals_replay_after_every_append_at_width_three();
}

#[test]
fn a_retained_retry_is_admitted_beside_other_pipelines_and_regates_on_fresh_snapshots() {
    concurrency_invariants::a_retained_retry_is_admitted_beside_other_pipelines_and_regates_on_fresh_snapshots();
}

#[test]
fn adversarial_orders_with_one_slot_per_agent_and_pool_always_reach_run_finished() {
    concurrency_invariants::adversarial_orders_with_one_slot_per_agent_and_pool_always_reach_run_finished();
}

#[test]
fn a_pipeline_error_cancels_the_others_and_ends_the_command_resumably() {
    pipeline_faults::a_pipeline_error_cancels_the_others_and_ends_the_command_resumably();
}

#[test]
fn a_panicking_pipeline_ends_the_command_with_a_defined_error() {
    pipeline_faults::a_panicking_pipeline_ends_the_command_with_a_defined_error();
}

#[test]
fn an_unresolved_end_keeps_its_pair_and_no_waiting_invocation_starts_on_it() {
    pipeline_faults::an_unresolved_end_keeps_its_pair_and_no_waiting_invocation_starts_on_it();
}

#[test]
fn an_unreported_end_keeps_its_pair_and_no_waiting_invocation_starts_on_it() {
    pipeline_faults::an_unreported_end_keeps_its_pair_and_no_waiting_invocation_starts_on_it();
}

#[test]
fn a_fatal_verification_completion_interrupts_on_receipt_without_waiting_for_the_snapshots() {
    pipeline_faults::a_fatal_verification_completion_interrupts_on_receipt_without_waiting_for_the_snapshots();
}

#[test]
fn a_declined_embedded_question_stops_the_verification_its_lineage_had_started() {
    halt_and_lineage_cancellation::a_declined_embedded_question_stops_the_verification_its_lineage_had_started();
}

#[test]
fn a_declined_embedded_question_stops_a_running_sibling_attempt() {
    halt_and_lineage_cancellation::a_declined_embedded_question_stops_a_running_sibling_attempt();
}

#[test]
fn a_halt_answers_a_request_its_intake_still_buffers() {
    halt_and_lineage_cancellation::a_halt_answers_a_request_its_intake_still_buffers();
}
