#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

#[cfg(test)]
mod prepared_commits;
#[cfg(test)]
mod questions_and_answers;
#[cfg(test)]
mod recorded_gates;
#[cfg(test)]
mod resume_refusals;
#[cfg(test)]
mod run_directories;
#[cfg(test)]
mod status_and_follow;

#[cfg(windows)]
pub(super) use self::questions_and_answers::run_ambient_job_join_error_resume;
pub(super) use self::questions_and_answers::{
    a_kill_at_the_question_payload_write_is_recovered_by_the_resume,
    run_parking_settlement_kill_child, run_question_payload_kill_child,
};

#[test]
fn resume_refuses_schema_two_failed_attempt_without_recorded_decision() {
    resume_refusals::run_resume_refuses_schema_two_failed_attempt_without_recorded_decision();
}

#[test]
fn resume_refuses_when_the_branch_moved_under_it() {
    resume_refusals::run_resume_refuses_when_the_branch_moved_under_it();
}

#[test]
fn resume_refuses_when_the_frozen_plan_changed() {
    resume_refusals::run_resume_refuses_when_the_frozen_plan_changed();
}

#[test]
fn status_export_and_resume_refuse_mutated_normalized_plan_bytes() {
    resume_refusals::run_status_export_and_resume_refuse_mutated_normalized_plan_bytes();
}

#[test]
fn resume_refuses_schema_two_spend_question_without_task_parked() {
    resume_refusals::run_resume_refuses_schema_two_spend_question_without_task_parked();
}

#[test]
fn legacy_status_still_refuses_a_mismatched_self_reported_plan_hash() {
    resume_refusals::run_legacy_status_still_refuses_a_mismatched_self_reported_plan_hash();
}

#[test]
fn legacy_readers_accept_an_authentic_schema_3_plan_and_refuse_a_retitled_one() {
    resume_refusals::run_legacy_readers_accept_an_authentic_schema_3_plan_and_refuse_a_retitled_one(
    );
}

#[test]
fn legacy_readers_accept_an_authentic_schema_2_plan_and_refuse_another_source_hash() {
    resume_refusals::run_legacy_readers_accept_an_authentic_schema_2_plan_and_refuse_another_source_hash();
}

#[test]
fn legacy_upgrade_never_blesses_a_modified_normalized_snapshot() {
    resume_refusals::run_legacy_upgrade_never_blesses_a_modified_normalized_snapshot();
}

#[test]
fn resume_compares_canonical_source_semantics_to_the_recorded_plan_digest() {
    resume_refusals::run_resume_compares_canonical_source_semantics_to_the_recorded_plan_digest();
}

#[test]
fn resume_refuses_when_routing_moved_under_a_recorded_rung() {
    resume_refusals::run_resume_refuses_when_routing_moved_under_a_recorded_rung();
}

#[test]
fn resume_runs_the_gates_the_run_recorded_not_todays() {
    recorded_gates::run_resume_runs_the_gates_the_run_recorded_not_todays();
}

#[test]
fn a_resume_with_a_gate_record_is_not_refused_over_todays_gates_section() {
    recorded_gates::run_a_resume_with_a_gate_record_is_not_refused_over_todays_gates_section();
}

#[test]
fn a_resume_with_no_gate_record_refuses_the_gate_shapes_a_fresh_run_refuses() {
    recorded_gates::run_a_resume_with_no_gate_record_refuses_the_gate_shapes_a_fresh_run_refuses();
}

#[test]
fn the_report_labels_gates_from_the_record_not_todays_config() {
    recorded_gates::run_the_report_labels_gates_from_the_record_not_todays_config();
}

#[test]
fn a_resume_whose_gates_did_not_move_says_nothing_about_them() {
    recorded_gates::run_a_resume_whose_gates_did_not_move_says_nothing_about_them();
}

#[test]
fn a_gate_difference_is_described_without_inventing_edits() {
    recorded_gates::run_a_gate_difference_is_described_without_inventing_edits();
}

#[test]
fn a_log_that_predates_the_gate_record_rederives_and_says_what_it_can() {
    recorded_gates::run_a_log_that_predates_the_gate_record_rederives_and_says_what_it_can();
}

#[test]
fn the_resume_that_rederives_an_old_logs_gates_records_them_for_the_next_one() {
    recorded_gates::run_the_resume_that_rederives_an_old_logs_gates_records_them_for_the_next_one();
}

#[test]
fn an_old_gateless_log_is_not_warned_at_about_nothing() {
    recorded_gates::run_an_old_gateless_log_is_not_warned_at_about_nothing();
}

#[test]
fn resume_refuses_when_the_run_branch_is_gone() {
    resume_refusals::run_resume_refuses_when_the_run_branch_is_gone();
}

#[test]
fn resume_refuses_to_switch_over_uncommitted_work() {
    resume_refusals::run_resume_refuses_to_switch_over_uncommitted_work();
}

#[test]
fn resume_refuses_a_run_that_already_finished_or_halted() {
    resume_refusals::run_resume_refuses_a_run_that_already_finished_or_halted();
}

#[test]
fn resume_refuses_while_another_process_holds_the_run() {
    resume_refusals::run_resume_refuses_while_another_process_holds_the_run();
}

#[test]
fn an_unknown_run_id_lists_what_is_there() {
    resume_refusals::run_an_unknown_run_id_lists_what_is_there();
}

#[test]
fn status_reports_a_live_run_and_the_ledger_reads_from_the_log() {
    status_and_follow::run_status_reports_a_live_run_and_the_ledger_reads_from_the_log();
}

#[test]
fn following_a_finished_run_replays_it_and_stops() {
    status_and_follow::run_following_a_finished_run_replays_it_and_stops();
}

#[test]
fn follow_ignores_a_terminal_marker_superseded_by_resume() {
    status_and_follow::run_follow_ignores_a_terminal_marker_superseded_by_resume();
}

#[test]
fn follow_waits_at_held_historical_terminal_until_resume_marker() {
    status_and_follow::run_follow_waits_at_held_historical_terminal_until_resume_marker();
}

#[test]
fn transcripts_live_outside_the_workspace_and_survive_a_rollback() {
    run_directories::run_transcripts_live_outside_the_workspace_and_survive_a_rollback();
}

#[test]
fn resume_adopts_the_commit_it_made_but_never_recorded() {
    prepared_commits::run_resume_adopts_the_commit_it_made_but_never_recorded();
}

#[test]
fn resume_recovers_every_prepared_commit_ref_crash_prefix() {
    prepared_commits::run_resume_recovers_every_prepared_commit_ref_crash_prefix();
}

#[test]
fn resume_removes_a_pin_whose_successful_settlement_never_landed() {
    prepared_commits::run_resume_removes_a_pin_whose_successful_settlement_never_landed();
}

#[test]
fn resume_refuses_a_substituted_prepared_pin_without_deleting_it() {
    prepared_commits::run_resume_refuses_a_substituted_prepared_pin_without_deleting_it();
}

#[test]
fn resume_refuses_symbolic_run_ref_at_already_published_prepared_prefix() {
    prepared_commits::run_resume_refuses_symbolic_run_ref_at_already_published_prepared_prefix();
}

#[test]
fn recovered_prepared_commit_precedes_unrelated_answer_defect_repair() {
    prepared_commits::run_recovered_prepared_commit_precedes_unrelated_answer_defect_repair();
}

#[test]
fn resume_refuses_an_arbitrary_tree_with_the_same_parent_and_subject() {
    prepared_commits::run_resume_refuses_an_arbitrary_tree_with_the_same_parent_and_subject();
}

#[test]
fn legacy_success_without_prepared_identity_is_never_adopted_by_subject() {
    prepared_commits::run_legacy_success_without_prepared_identity_is_never_adopted_by_subject();
}

#[test]
fn resume_writes_where_the_run_recorded_not_where_defaults_point() {
    run_directories::run_resume_writes_where_the_run_recorded_not_where_defaults_point();
}

// Delete this test when no log of schema 1 to 3 can be resumed any more.
#[test]
fn an_older_run_goes_on_only_in_the_private_folder_its_log_records() {
    run_directories::run_an_older_run_goes_on_only_in_the_private_folder_its_log_records();
}

// Delete this test when no log of schema 1 to 3 can be resumed any more.
#[test]
fn a_resume_whose_accepted_id_now_leads_to_another_run_is_refused() {
    run_directories::run_a_resume_whose_accepted_id_now_leads_to_another_run_is_refused();
}

#[test]
fn a_short_id_of_an_older_run_is_looked_up_once_and_the_refusal_names_that_run() {
    run_directories::run_a_short_id_of_an_older_run_is_looked_up_once_and_the_refusal_names_that_run();
}

#[test]
fn the_refusal_of_an_older_run_names_the_log_that_was_read() {
    run_directories::run_the_refusal_of_an_older_run_names_the_log_that_was_read();
}

#[test]
fn a_log_whose_first_line_cannot_be_read_any_more_is_not_called_an_older_run() {
    run_directories::run_a_log_whose_first_line_cannot_be_read_any_more_is_not_called_an_older_run(
    );
}

// Delete this test when no log of schema 1 to 3 can be resumed any more.
#[test]
fn a_wrong_private_root_given_for_an_older_run_leaves_nothing_behind() {
    run_directories::run_a_wrong_private_root_given_for_an_older_run_leaves_nothing_behind();
}

// Delete this test when no log of schema 1 to 3 can be resumed any more.
#[test]
fn an_older_run_whose_opening_record_changed_after_it_was_accepted_is_refused() {
    run_directories::run_an_older_run_whose_opening_record_changed_after_it_was_accepted_is_refused(
    );
}

// Delete this test when no log of schema 1 to 3 can be resumed any more.
#[test]
fn an_older_run_whose_record_names_another_run_is_refused_and_changes_nothing() {
    run_directories::run_an_older_run_whose_record_names_another_run_is_refused_and_changes_nothing(
    );
}

// Delete this test when no log of schema 1 to 3 can be resumed any more.
#[cfg(unix)]
#[test]
fn an_older_run_goes_on_under_a_private_root_that_is_a_link_to_its_own() {
    run_directories::run_an_older_run_goes_on_under_a_private_root_that_is_a_link_to_its_own();
}

#[test]
fn resume_makes_a_stale_question_payload_agree_with_the_log() {
    questions_and_answers::run_resume_makes_a_stale_question_payload_agree_with_the_log();
}

#[test]
fn a_private_run_collision_refuses_before_early_error_cleanup() {
    run_directories::run_a_private_run_collision_refuses_before_early_error_cleanup();
}

#[test]
fn a_run_that_never_started_leaves_no_directory_behind() {
    run_directories::run_a_run_that_never_started_leaves_no_directory_behind();
}

#[test]
fn a_typed_answer_survives_another_question_being_answered_at_the_same_time() {
    questions_and_answers::run_a_typed_answer_survives_another_question_being_answered_at_the_same_time();
}

#[test]
fn an_answer_file_that_changes_nothing_does_not_spin_the_scheduler() {
    questions_and_answers::run_an_answer_file_that_changes_nothing_does_not_spin_the_scheduler();
}

#[test]
fn a_legacy_answer_file_with_a_foreign_column_still_parks_rather_than_erroring() {
    questions_and_answers::run_a_legacy_answer_file_with_a_foreign_column_still_parks_rather_than_erroring();
}

#[test]
fn following_waits_out_a_silent_live_run_and_stops_once_it_dies() {
    status_and_follow::run_following_waits_out_a_silent_live_run_and_stops_once_it_dies();
}

#[cfg(windows)]
#[test]
fn a_schema_4_resume_whose_ambient_job_join_errs_runs_nothing_and_the_next_resume_converges() {
    questions_and_answers::run_schema_4_ambient_job_join_error_resume();
}

#[cfg(windows)]
#[test]
#[ignore = "spawned by the schema 4 ambient join witness"]
fn schema_4_poisoned_ambient_resume_child() {
    questions_and_answers::run_schema_4_poisoned_ambient_resume_child();
}

#[test]
fn a_schema_4_resume_is_contained_before_it_is_prepared() {
    questions_and_answers::run_a_schema_4_resume_is_contained_before_it_is_prepared();
}

#[test]
fn a_schema_4_resume_reports_the_logged_question_whatever_its_payload_file_says() {
    questions_and_answers::run_a_schema_4_resume_reports_the_logged_question_whatever_its_payload_file_says();
}

#[test]
fn a_kill_before_a_parked_questions_payload_write_recovers_the_question_from_the_log_without_a_file()
 {
    questions_and_answers::run_a_kill_before_a_parked_questions_payload_write_recovers_the_question_from_the_log_without_a_file();
}

#[test]
fn a_kill_after_a_parked_questions_payload_write_retains_the_file_and_recovers_the_question_from_the_log()
 {
    questions_and_answers::run_a_kill_after_a_parked_questions_payload_write_retains_the_file_and_recovers_the_question_from_the_log();
}

#[test]
fn a_schema_4_question_with_a_payload_file_takes_its_answer_from_the_runs_answer_file() {
    questions_and_answers::run_a_schema_4_question_with_a_payload_file_takes_its_answer_from_the_runs_answer_file();
}

#[test]
#[ignore = "spawned by the schema 4 question witnesses"]
fn schema_4_parking_settlement_kill_child() {
    questions_and_answers::run_schema_4_parking_settlement_kill_child();
}

#[test]
fn a_schema_4_run_killed_once_its_question_is_durable_parks_on_it_again_when_resumed() {
    questions_and_answers::run_a_schema_4_run_killed_once_its_question_is_durable_parks_on_it_again_when_resumed();
}
