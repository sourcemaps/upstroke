#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::kept_pin_capture::*;
use super::*;

#[cfg(test)]
mod branch_and_head;
#[cfg(test)]
mod bundle_copies;
#[cfg(test)]
mod capture_and_settlement;
#[cfg(test)]
mod checkout_and_discard;
#[cfg(test)]
mod config_and_index;
#[cfg(test)]
mod filters;
#[cfg(test)]
mod inherited_git;
#[cfg(test)]
mod store_faults_and_crashes;

fn the_restore_brings_the_output_back(repo: &Path, report: &RunReport, pin: &str) {
    let warning = kept_pin_warning(report).expect("the resume names the kept pin");
    assert!(warning.contains(pin), "{warning}");
    follow_the_restore(repo, warning, pin);
    let differences = differences_from_the_pin(repo, pin);
    assert!(
        differences.is_empty(),
        "the restore reproduces the pin: {differences:?}"
    );
}

#[cfg(unix)]
fn mode_bits_bind(directory: &Path) -> bool {
    let probe = directory.join("upstroke-mode-probe");
    match fs_write(&probe, "probe\n") {
        Ok(()) => {
            let _ = fs_remove_file(&probe);
            false
        }
        Err(_) => true,
    }
}

fn a_pinned_refusal(repo: &Path, adapters: impl AdapterSource + Send + 'static) -> String {
    let run = bounded_run(
        "the pinned refusal",
        repo,
        Some(tear_after_capture),
        adapters,
    );
    let refusal = registry_refusal_text(&run, "the pinned refusal");
    assert!(refusal.contains("pinned at"), "{refusal}");
    repair_the_torn_registration(repo);
    kept_pin_of(repo, 1)
}

#[test]
fn a_branch_moved_before_capture_and_back_keeps_the_output_through_the_first_resume() {
    branch_and_head::a_branch_moved_before_capture_and_back_keeps_the_output_through_the_first_resume();
}

#[test]
fn a_branch_moved_before_capture_and_reset_hard_back_keeps_the_output_in_the_pin() {
    branch_and_head::a_branch_moved_before_capture_and_reset_hard_back_keeps_the_output_in_the_pin(
    );
}

#[test]
fn a_branch_moved_after_capture_keeps_the_output_pinned_at_its_captured_identity() {
    branch_and_head::a_branch_moved_after_capture_keeps_the_output_pinned_at_its_captured_identity(
    );
}

#[test]
fn a_kept_pin_is_written_whatever_head_is_when_the_snapshot_is_refused() {
    branch_and_head::a_kept_pin_is_written_whatever_head_is_when_the_snapshot_is_refused();
}

#[cfg(unix)]
#[test]
fn one_storage_fault_that_refuses_the_snapshot_and_the_pin_loses_nothing() {
    store_faults_and_crashes::one_storage_fault_that_refuses_the_snapshot_and_the_pin_loses_nothing(
    );
}

#[cfg(unix)]
#[test]
fn a_resume_refuses_while_the_ref_store_cannot_take_the_kept_pin() {
    store_faults_and_crashes::a_resume_refuses_while_the_ref_store_cannot_take_the_kept_pin();
}

#[test]
fn a_resume_writes_the_kept_pin_a_blocked_name_refused_and_refuses_while_it_is_blocked() {
    store_faults_and_crashes::a_resume_writes_the_kept_pin_a_blocked_name_refused_and_refuses_while_it_is_blocked();
}

#[test]
fn a_foreign_ref_at_the_kept_name_is_neither_trusted_nor_named_as_the_output() {
    store_faults_and_crashes::a_foreign_ref_at_the_kept_name_is_neither_trusted_nor_named_as_the_output();
}

#[test]
fn a_run_that_dies_after_its_capture_loses_nothing_on_resume() {
    store_faults_and_crashes::a_run_that_dies_after_its_capture_loses_nothing_on_resume();
}

#[cfg(unix)]
#[test]
fn a_run_that_dies_between_its_pins_commit_and_its_ref_loses_nothing_on_resume() {
    store_faults_and_crashes::a_run_that_dies_between_its_pins_commit_and_its_ref_loses_nothing_on_resume();
}

#[test]
fn a_kept_pin_removed_before_the_resume_is_written_again_from_the_checkout() {
    bundle_copies::a_kept_pin_removed_before_the_resume_is_written_again_from_the_checkout();
}

#[test]
fn a_resume_refuses_while_the_checkout_holds_more_than_its_kept_pin() {
    checkout_and_discard::a_resume_refuses_while_the_checkout_holds_more_than_its_kept_pin();
}

#[test]
fn leftovers_with_no_attempt_in_flight_are_discarded_as_before() {
    checkout_and_discard::leftovers_with_no_attempt_in_flight_are_discarded_as_before();
}

#[cfg(unix)]
#[test]
fn a_foreign_index_reset_during_the_resumes_capture_cannot_change_the_kept_tree() {
    checkout_and_discard::a_foreign_index_reset_during_the_resumes_capture_cannot_change_the_kept_tree();
}

#[test]
fn an_assume_unchanged_entry_holding_output_is_kept_before_the_discard() {
    checkout_and_discard::an_assume_unchanged_entry_holding_output_is_kept_before_the_discard();
}

#[cfg(unix)]
#[test]
fn the_output_survives_a_pin_deleted_after_the_resumes_last_pin_check() {
    bundle_copies::the_output_survives_a_pin_deleted_after_the_resumes_last_pin_check();
}

#[test]
fn an_ignore_rule_that_changes_with_the_discard_exposes_nothing_to_it() {
    checkout_and_discard::an_ignore_rule_that_changes_with_the_discard_exposes_nothing_to_it();
}

#[test]
fn an_interrupted_text_write_does_not_stop_the_resume() {
    checkout_and_discard::an_interrupted_text_write_does_not_stop_the_resume();
}

#[cfg(any(unix, windows))]
#[test]
fn a_discard_stopped_part_way_finishes_on_the_next_resume_without_operator_cleanup() {
    bundle_copies::a_discard_stopped_part_way_finishes_on_the_next_resume_without_operator_cleanup(
    );
}

#[test]
fn an_undecodable_diff_keeps_the_output_pinned() {
    capture_and_settlement::an_undecodable_diff_keeps_the_output_pinned();
}

#[cfg(unix)]
#[test]
fn a_branch_moved_during_the_capture_keeps_the_output_pinned() {
    branch_and_head::a_branch_moved_during_the_capture_keeps_the_output_pinned();
}

#[test]
fn a_reviewed_candidate_refused_on_a_moved_head_is_kept_and_pinned() {
    branch_and_head::a_reviewed_candidate_refused_on_a_moved_head_is_kept_and_pinned();
}

#[test]
fn a_candidate_captured_on_another_branch_is_kept_and_pinned() {
    branch_and_head::a_candidate_captured_on_another_branch_is_kept_and_pinned();
}

#[test]
fn a_reviewed_candidate_whose_settlement_is_not_appended_is_kept() {
    capture_and_settlement::a_reviewed_candidate_whose_settlement_is_not_appended_is_kept();
}

#[cfg(unix)]
#[test]
fn an_unreadable_leftover_and_a_nested_repository_are_left_in_place_and_named() {
    checkout_and_discard::an_unreadable_leftover_and_a_nested_repository_are_left_in_place_and_named();
}

#[test]
fn an_operators_new_file_after_a_pinned_refusal_stays_in_the_checkout() {
    checkout_and_discard::an_operators_new_file_after_a_pinned_refusal_stays_in_the_checkout();
}

#[test]
fn the_discard_reads_the_checkouts_per_worktree_ignore_rules() {
    checkout_and_discard::the_discard_reads_the_checkouts_per_worktree_ignore_rules();
}

#[cfg(unix)]
#[test]
fn a_branch_moved_during_the_discard_refuses_with_the_output_kept() {
    branch_and_head::a_branch_moved_during_the_discard_refuses_with_the_output_kept();
}

#[test]
fn a_nested_repository_with_a_commit_does_not_wedge_the_resume() {
    checkout_and_discard::a_nested_repository_with_a_commit_does_not_wedge_the_resume();
}

#[cfg(any(unix, windows))]
#[test]
fn a_retry_after_a_deleted_pin_restores_it_from_the_untouched_copy() {
    bundle_copies::a_retry_after_a_deleted_pin_restores_it_from_the_untouched_copy();
}

#[cfg(unix)]
#[test]
fn the_output_survives_its_pin_deleted_after_the_restore() {
    bundle_copies::the_output_survives_its_pin_deleted_after_the_restore();
}

#[cfg(any(unix, windows))]
#[test]
fn a_kept_pin_moved_from_its_copy_refuses_and_discards_nothing() {
    bundle_copies::a_kept_pin_moved_from_its_copy_refuses_and_discards_nothing();
}

#[test]
fn a_copy_cut_short_before_its_rename_is_never_taken_for_the_copy() {
    bundle_copies::a_copy_cut_short_before_its_rename_is_never_taken_for_the_copy();
}

#[cfg(unix)]
#[test]
fn a_copy_cut_short_is_never_restored_from() {
    bundle_copies::a_copy_cut_short_is_never_restored_from();
}

#[test]
fn an_ignored_directory_where_head_has_a_file_is_pinned_before_the_discard() {
    checkout_and_discard::an_ignored_directory_where_head_has_a_file_is_pinned_before_the_discard();
}

#[test]
fn an_ignored_file_where_head_has_a_directory_is_pinned_before_the_discard() {
    checkout_and_discard::an_ignored_file_where_head_has_a_directory_is_pinned_before_the_discard();
}

#[test]
fn an_obstruction_a_refusals_pin_lacks_is_refused_and_kept() {
    checkout_and_discard::an_obstruction_a_refusals_pin_lacks_is_refused_and_kept();
}

#[cfg(unix)]
#[test]
fn an_unreadable_file_in_the_discards_way_is_refused_and_kept() {
    checkout_and_discard::an_unreadable_file_in_the_discards_way_is_refused_and_kept();
}

#[test]
fn a_nested_repository_in_the_discards_way_is_refused_and_kept() {
    checkout_and_discard::a_nested_repository_in_the_discards_way_is_refused_and_kept();
}

#[cfg(unix)]
#[test]
fn a_file_written_after_the_capture_is_never_written_over() {
    checkout_and_discard::a_file_written_after_the_capture_is_never_written_over();
}

#[test]
fn a_branch_conditioned_configuration_is_the_captures_configuration() {
    config_and_index::a_branch_conditioned_configuration_is_the_captures_configuration();
}

#[test]
fn an_exact_gitdir_conditioned_configuration_is_the_captures_configuration() {
    config_and_index::an_exact_gitdir_conditioned_configuration_is_the_captures_configuration();
}

#[test]
fn a_suffix_gitdir_conditioned_configuration_is_the_captures_configuration() {
    config_and_index::a_suffix_gitdir_conditioned_configuration_is_the_captures_configuration();
}

#[test]
fn a_relative_include_in_the_worktree_configuration_is_the_captures_configuration() {
    config_and_index::a_relative_include_in_the_worktree_configuration_is_the_captures_configuration();
}

#[test]
fn a_remote_conditioned_configuration_is_read_alike() {
    config_and_index::a_remote_conditioned_configuration_is_read_alike();
}

#[test]
fn a_condition_only_a_private_directory_meets_changes_no_byte() {
    config_and_index::a_condition_only_a_private_directory_meets_changes_no_byte();
}

#[test]
fn a_capture_leaves_a_split_index_readable_and_pins() {
    config_and_index::a_capture_leaves_a_split_index_readable_and_pins();
}

#[test]
fn a_resume_capture_leaves_a_split_index_readable() {
    config_and_index::a_resume_capture_leaves_a_split_index_readable();
}

#[test]
fn an_inherited_split_index_variable_expires_nothing() {
    config_and_index::an_inherited_split_index_variable_expires_nothing();
}

#[cfg(unix)]
#[test]
fn the_discard_never_queries_the_checkouts_fsmonitor() {
    config_and_index::the_discard_never_queries_the_checkouts_fsmonitor();
}

#[cfg(unix)]
#[test]
fn a_resume_writes_and_syncs_its_own_copy_before_the_revert() {
    bundle_copies::a_resume_writes_and_syncs_its_own_copy_before_the_revert();
}

#[cfg(unix)]
#[test]
fn a_pin_restored_from_a_copy_is_copied_afresh_before_the_revert() {
    bundle_copies::a_pin_restored_from_a_copy_is_copied_afresh_before_the_revert();
}

#[cfg(unix)]
#[test]
fn a_resume_that_cannot_write_its_own_copy_refuses_and_discards_nothing() {
    bundle_copies::a_resume_that_cannot_write_its_own_copy_refuses_and_discards_nothing();
}

#[test]
fn an_error_after_the_worker_wrote_and_before_its_capture_keeps_the_output_pinned() {
    capture_and_settlement::an_error_after_the_worker_wrote_and_before_its_capture_keeps_the_output_pinned();
}

#[test]
fn an_earlier_attempts_retained_output_is_kept_when_the_next_worker_cannot_start() {
    capture_and_settlement::an_earlier_attempts_retained_output_is_kept_when_the_next_worker_cannot_start();
}

#[cfg(unix)]
#[test]
fn a_store_fault_at_the_pins_objects_or_its_reflog_loses_nothing() {
    store_faults_and_crashes::a_store_fault_at_the_pins_objects_or_its_reflog_loses_nothing();
}

#[test]
fn every_kind_of_change_is_pinned_and_an_ignored_file_survives() {
    checkout_and_discard::every_kind_of_change_is_pinned_and_an_ignored_file_survives();
}

#[cfg(target_os = "linux")]
#[test]
fn a_leftover_whose_name_is_not_utf8_is_pinned_then_reverted() {
    checkout_and_discard::a_leftover_whose_name_is_not_utf8_is_pinned_then_reverted();
}

#[cfg(unix)]
#[test]
fn a_resume_that_dies_before_its_revert_is_finished_by_the_next() {
    store_faults_and_crashes::a_resume_that_dies_before_its_revert_is_finished_by_the_next();
}

#[cfg(unix)]
#[test]
fn a_hostile_repository_keeps_its_index_readable_and_its_monitor_unqueried() {
    config_and_index::a_hostile_repository_keeps_its_index_readable_and_its_monitor_unqueried();
}

#[test]
fn a_filtered_output_the_pin_cannot_capture_is_kept_and_its_warning_says_how_to_resume() {
    filters::a_filtered_output_the_pin_cannot_capture_is_kept_and_its_warning_says_how_to_resume();
}

#[test]
fn a_resume_over_a_filtered_output_refuses_saying_how_and_pins_it_once_the_attribute_is_gone() {
    filters::a_resume_over_a_filtered_output_refuses_saying_how_and_pins_it_once_the_attribute_is_gone();
}

#[cfg(unix)]
#[test]
fn no_engine_git_child_runs_the_filter_a_worker_attributes_its_output_to() {
    filters::no_engine_git_child_runs_the_filter_a_worker_attributes_its_output_to();
}

#[test]
fn a_tracked_filtered_path_moved_out_stays_refused_and_is_pinned_once_its_attribute_is_gone() {
    filters::a_tracked_filtered_path_moved_out_stays_refused_and_is_pinned_once_its_attribute_is_gone();
}

#[cfg(unix)]
#[test]
fn a_legacy_run_under_an_inherited_selection_checks_its_review_input_at_the_selected_repository() {
    inherited_git::a_legacy_run_under_an_inherited_selection_checks_its_review_input_at_the_selected_repository();
}

#[cfg(unix)]
#[test]
#[ignore = "subprocess helper"]
fn inherited_selection_run_helper() {
    inherited_git::inherited_selection_run_helper();
}

#[cfg(unix)]
#[test]
fn a_gated_legacy_run_under_an_absolute_common_dir_keeps_its_snapshot_in_the_run_repository() {
    inherited_git::a_gated_legacy_run_under_an_absolute_common_dir_keeps_its_snapshot_in_the_run_repository();
}

#[cfg(unix)]
#[test]
#[ignore = "subprocess helper"]
fn absolute_common_dir_run_helper() {
    inherited_git::absolute_common_dir_run_helper();
}

#[cfg(unix)]
#[test]
fn a_gated_legacy_run_under_a_relative_common_dir_through_a_linked_registry_keeps_its_snapshot_in_the_run_repository()
 {
    inherited_git::a_gated_legacy_run_under_a_relative_common_dir_through_a_linked_registry_keeps_its_snapshot_in_the_run_repository();
}

#[cfg(unix)]
#[test]
#[ignore = "subprocess helper"]
fn relative_common_dir_run_helper() {
    inherited_git::relative_common_dir_run_helper();
}
