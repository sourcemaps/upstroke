#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

#[cfg(test)]
mod deferrals_and_parking;
#[cfg(test)]
mod design_defects_and_declines;
#[cfg(test)]
mod feedback_and_records;
#[cfg(test)]
mod question_markers_and_classification;
#[cfg(test)]
mod replacement_witnesses;
#[cfg(test)]
mod replay_and_crash_recovery;

#[test]
fn the_legacy_ingest_writes_an_unclassified_design_defect() {
    design_defects_and_declines::run_the_legacy_ingest_writes_an_unclassified_design_defect();
}

#[test]
fn the_resume_repair_writes_an_unclassified_design_defect() {
    design_defects_and_declines::run_the_resume_repair_writes_an_unclassified_design_defect();
}

#[test]
fn declining_fails_the_task_and_halt_is_the_default() {
    design_defects_and_declines::run_declining_fails_the_task_and_halt_is_the_default();
}

#[test]
fn resume_repairs_every_decline_settlement_crash_prefix() {
    design_defects_and_declines::run_resume_repairs_every_decline_settlement_crash_prefix();
}

#[test]
fn schema_two_decline_prefix_preserves_or_refuses_unknown_halt_policy() {
    design_defects_and_declines::run_schema_two_decline_prefix_preserves_or_refuses_unknown_halt_policy();
}

#[test]
fn on_task_failure_continue_keeps_independent_work_moving() {
    design_defects_and_declines::run_on_task_failure_continue_keeps_independent_work_moving();
}

#[test]
fn a_rate_limit_defers_without_spending_an_attempt() {
    deferrals_and_parking::run_a_rate_limit_defers_without_spending_an_attempt();
}

#[test]
fn a_pool_that_never_returns_ends_at_the_human_rung() {
    deferrals_and_parking::run_a_pool_that_never_returns_ends_at_the_human_rung();
}

#[test]
fn an_unavailable_reviewer_defers_the_task_instead_of_escalating_it() {
    deferrals_and_parking::run_an_unavailable_reviewer_defers_the_task_instead_of_escalating_it();
}

#[test]
fn a_reviewer_asking_for_a_human_parks_without_spending_the_chain() {
    deferrals_and_parking::run_a_reviewer_asking_for_a_human_parks_without_spending_the_chain();
}

#[test]
fn a_worker_can_stop_and_ask_rather_than_guess() {
    deferrals_and_parking::run_a_worker_can_stop_and_ask_rather_than_guess();
}

#[test]
fn ci_mode_parks_rather_than_failing_and_says_so() {
    deferrals_and_parking::run_ci_mode_parks_rather_than_failing_and_says_so();
}

#[test]
fn an_unanswerable_question_is_never_asked_twice() {
    deferrals_and_parking::run_an_unanswerable_question_is_never_asked_twice();
}

#[test]
fn agent_errors_and_empty_diffs_carry_feedback_the_retry_can_use() {
    feedback_and_records::run_agent_errors_and_empty_diffs_carry_feedback_the_retry_can_use();
}

#[test]
fn an_unparseable_reviewer_fails_after_one_reask() {
    feedback_and_records::run_an_unparseable_reviewer_fails_after_one_reask();
}

#[test]
fn gate_logs_are_named_by_the_collision_free_stem() {
    feedback_and_records::run_gate_logs_are_named_by_the_collision_free_stem();
}

#[test]
fn the_trail_summarizes_the_ladder() {
    feedback_and_records::run_the_trail_summarizes_the_ladder();
}

#[test]
fn the_legacy_wire_and_report_carry_no_feedback_on_the_attempt_record() {
    feedback_and_records::run_the_legacy_wire_and_report_carry_no_feedback_on_the_attempt_record();
}

#[test]
fn an_explicit_null_detail_survives_the_strict_door() {
    feedback_and_records::run_an_explicit_null_detail_survives_the_strict_door();
}

#[test]
fn both_feedback_sources_reach_the_durable_attempt_record() {
    feedback_and_records::run_both_feedback_sources_reach_the_durable_attempt_record();
}

#[test]
fn a_worker_question_is_read_from_the_marker_onward() {
    question_markers_and_classification::run_a_worker_question_is_read_from_the_marker_onward();
}

#[test]
fn inline_quoted_and_fenced_marker_mentions_do_not_trigger_a_question() {
    question_markers_and_classification::run_inline_quoted_and_fenced_marker_mentions_do_not_trigger_a_question();
}

#[test]
fn fences_in_lists_blockquotes_and_unclosed_blocks_do_not_hide_a_question() {
    question_markers_and_classification::run_fences_in_lists_blockquotes_and_unclosed_blocks_do_not_hide_a_question();
}

#[test]
fn an_echoed_marker_does_not_swallow_the_real_question() {
    question_markers_and_classification::run_an_echoed_marker_does_not_swallow_the_real_question();
}

#[test]
fn an_outage_is_never_reclassified_as_a_question() {
    question_markers_and_classification::run_an_outage_is_never_reclassified_as_a_question();
}

#[test]
fn a_rate_limited_failure_carries_a_limit_from_stderr_without_changing_its_reason() {
    question_markers_and_classification::run_a_rate_limited_failure_carries_a_limit_from_stderr_without_changing_its_reason();
}

#[test]
fn a_halted_run_stops_asking_and_keeps_naming_the_real_cause() {
    design_defects_and_declines::run_a_halted_run_stops_asking_and_keeps_naming_the_real_cause();
}

#[test]
fn unreported_cost_stays_unreported_rather_than_zero() {
    feedback_and_records::run_unreported_cost_stays_unreported_rather_than_zero();
}

#[test]
fn live_state_equals_replayed_state_across_every_ladder_path() {
    replay_and_crash_recovery::run_live_state_equals_replayed_state_across_every_ladder_path();
}

#[test]
fn an_aborting_error_still_leaves_a_replayable_log() {
    replay_and_crash_recovery::run_an_aborting_error_still_leaves_a_replayable_log();
}

#[test]
fn a_run_that_has_spent_nothing_totals_positive_zero() {
    feedback_and_records::run_a_run_that_has_spent_nothing_totals_positive_zero();
}

#[test]
fn a_live_run_reads_as_running_rather_than_halted() {
    replay_and_crash_recovery::run_a_live_run_reads_as_running_rather_than_halted();
}

#[test]
fn a_truncated_run_resumes_without_spending_the_interrupted_attempt() {
    replay_and_crash_recovery::run_a_truncated_run_resumes_without_spending_the_interrupted_attempt(
    );
}

#[test]
fn killing_a_run_mid_attempt_leaves_a_resumable_record() {
    replay_and_crash_recovery::run_killing_a_run_mid_attempt_leaves_a_resumable_record();
}

#[test]
#[ignore = "spawned by killing_a_run_mid_attempt_leaves_a_resumable_record"]
fn crash_child_dies_inside_an_attempt() {
    replay_and_crash_recovery::run_crash_child_dies_inside_an_attempt();
}

#[test]
fn the_v1_conductor_runs_and_resumes_on_the_graph_its_own_workspace_wrote() {
    replacement_witnesses::run_the_v1_conductor_runs_and_resumes_on_the_graph_its_own_workspace_wrote();
}

#[test]
#[ignore = "subprocess helper"]
fn v1_object_graph_helper() {
    replacement_witnesses::run_v1_object_graph_helper();
}

#[test]
fn a_checkout_a_replacement_rewrote_is_refused_with_a_check_the_reader_can_run() {
    replacement_witnesses::run_a_checkout_a_replacement_rewrote_is_refused_with_a_check_the_reader_can_run();
}

#[test]
#[ignore = "subprocess helper"]
fn replaced_head_refusal_helper() {
    replacement_witnesses::run_replaced_head_refusal_helper();
}

#[test]
fn a_parked_run_is_answered_out_of_band_and_resumed() {
    deferrals_and_parking::run_a_parked_run_is_answered_out_of_band_and_resumed();
}

#[test]
fn an_answer_arriving_mid_run_unparks_without_a_hard_block() {
    deferrals_and_parking::run_an_answer_arriving_mid_run_unparks_without_a_hard_block();
}

#[test]
fn blocking_propagates_transitively_and_against_plan_order() {
    deferrals_and_parking::run_blocking_propagates_transitively_and_against_plan_order();
}

#[test]
fn answering_a_blocker_releases_the_chain_behind_it() {
    deferrals_and_parking::run_answering_a_blocker_releases_the_chain_behind_it();
}

#[test]
fn an_exhausted_pool_and_a_silent_operator_still_terminate() {
    deferrals_and_parking::run_an_exhausted_pool_and_a_silent_operator_still_terminate();
}
