#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

#[cfg(test)]
mod capture_hooks;
#[cfg(test)]
mod capture_refusals;
#[cfg(test)]
mod pin_helpers;
#[cfg(test)]
mod restore_and_naming;
#[cfg(test)]
mod shapes_and_children;
#[cfg(test)]
mod shim_evidence;
#[cfg(test)]
mod shim_evidence_tests;

pub(super) use self::capture_hooks::{
    advance_the_branch_after_capture, after_capture_failed,
    block_above_the_kept_pin_and_tear_after_capture, block_the_kept_pin_and_tear_after_capture,
    captured, delete_the_branch_and_tear_after_capture, detach_and_tear_after_capture,
    make_the_branch_symbolic_and_tear_after_capture,
    make_the_kept_name_symbolic_and_tear_after_capture, move_back_and_tear_after_capture,
    move_head_and_tear_after_capture, plant_a_foreign_ref_at_the_kept_name_and_tear_after_capture,
    record_shared_indexes_and_fail_after_capture, repair_the_torn_registration,
    reset_hard_back_and_tear_after_capture, shared_indexes_marker, shared_indexes_of,
    switch_away_and_tear_after_capture, tear_after_capture,
};
#[cfg(unix)]
pub(super) use self::capture_hooks::{
    git_after_capture, make_the_refs_read_only_and_tear_after_capture,
    make_the_store_read_only_after_capture, mode_of,
};
pub(super) use self::pin_helpers::{
    OneAdapter, blob_at, differences_from_the_pin, file_bytes, follow_the_restore,
    forget_every_unreferenced_object, kept_copies, kept_pin_of, kept_pin_warning, kept_pins,
    pin_target, rd1_repo, recorded, registry_refusal_text, restore_the_pin_from, resume_refusal,
    shaped_repo, shaped_worker, status_of, tree_of, warning_with,
};
pub(super) use self::shapes_and_children::{
    Shape, bounded, bounded_child, bounded_resume, bounded_run, child_engine, crlf_output,
    die_inside_an_attempt, git_from_a_shape, ignored_directory_where_head_has_a_file,
    move_the_branch_then_write, paid_edit_to_a_tracked_file, paid_output,
    paid_output_in_a_new_directory, resume_and_die_inside_the_attempt, shaping, this_test_binary,
    write_into,
};
#[cfg(unix)]
pub(super) use self::shim_evidence::{GitShim, ShimRule, assert_the_shim_fired, git_shim};

#[test]
fn a_registry_refusal_after_capture_keeps_and_pins_the_captured_candidate_across_both_resumes() {
    capture_refusals::run_a_registry_refusal_after_capture_keeps_and_pins_the_captured_candidate_across_both_resumes();
}

#[test]
fn a_kept_pin_holds_the_captured_tree_when_the_index_changed_after_capture() {
    capture_refusals::run_a_kept_pin_holds_the_captured_tree_when_the_index_changed_after_capture();
}

#[test]
fn following_the_kept_pin_warning_at_its_parent_restores_deletions_too() {
    capture_refusals::run_following_the_kept_pin_warning_at_its_parent_restores_deletions_too();
}

#[test]
fn following_the_kept_pin_warning_on_a_later_head_applies_exactly_the_kept_change() {
    capture_refusals::run_following_the_kept_pin_warning_on_a_later_head_applies_exactly_the_kept_change();
}

#[test]
fn a_topology_slots_torn_registration_refuses_a_legacy_snapshot_and_keeps_its_output() {
    capture_refusals::run_a_topology_slots_torn_registration_refuses_a_legacy_snapshot_and_keeps_its_output();
}

#[test]
fn an_attempt_error_that_is_not_a_registry_refusal_keeps_the_output_pinned() {
    capture_refusals::run_an_attempt_error_that_is_not_a_registry_refusal_keeps_the_output_pinned();
}

#[test]
fn a_snapshot_failure_that_is_not_the_registrys_keeps_the_output_pinned() {
    capture_refusals::run_a_snapshot_failure_that_is_not_the_registrys_keeps_the_output_pinned();
}

#[test]
fn a_kept_pin_that_cannot_be_written_is_reported_and_nothing_is_discarded() {
    capture_refusals::run_a_kept_pin_that_cannot_be_written_is_reported_and_nothing_is_discarded();
}

#[test]
fn a_review_snapshot_refused_after_capture_keeps_and_pins_the_candidate() {
    capture_refusals::run_a_review_snapshot_refused_after_capture_keeps_and_pins_the_candidate();
}

#[test]
fn a_legacy_run_completes_past_a_tear_its_writer_finishes() {
    capture_refusals::run_a_legacy_run_completes_past_a_tear_its_writer_finishes();
}

#[test]
fn a_legacy_run_completes_past_a_topology_slot_its_writer_finishes() {
    capture_refusals::run_a_legacy_run_completes_past_a_topology_slot_its_writer_finishes();
}

#[test]
fn the_kept_pin_restore_writes_the_recorded_blob_under_a_blob_replacement() {
    restore_and_naming::run_the_kept_pin_restore_writes_the_recorded_blob_under_a_blob_replacement(
    );
}

#[test]
fn the_kept_pin_restore_writes_the_recorded_tree_under_a_tree_replacement() {
    restore_and_naming::run_the_kept_pin_restore_writes_the_recorded_tree_under_a_tree_replacement(
    );
}

#[test]
fn the_kept_pin_pick_applies_the_recorded_change_under_a_tree_replacement() {
    restore_and_naming::run_the_kept_pin_pick_applies_the_recorded_change_under_a_tree_replacement(
    );
}

#[test]
fn the_kept_pin_pick_takes_the_recorded_parent_under_a_graft() {
    restore_and_naming::run_the_kept_pin_pick_takes_the_recorded_parent_under_a_graft();
}

#[test]
fn every_kept_pin_is_named_after_a_second_refusal_on_the_next_resume() {
    restore_and_naming::run_every_kept_pin_is_named_after_a_second_refusal_on_the_next_resume();
}

#[test]
fn a_kept_pin_is_named_after_a_resume_that_failed() {
    restore_and_naming::run_a_kept_pin_is_named_after_a_resume_that_failed();
}

#[test]
fn a_removed_kept_pin_is_named_no_more() {
    restore_and_naming::run_a_removed_kept_pin_is_named_no_more();
}

#[test]
#[ignore = "spawned by the R-D1 tests that kill a run inside its attempt"]
fn kept_shape_child_dies_inside_an_attempt() {
    shapes_and_children::run_kept_shape_child_dies_inside_an_attempt();
}

#[test]
#[ignore = "spawned by the R-D1 tests that run two resumes"]
fn kept_resume_child_dies_inside_the_attempt() {
    shapes_and_children::run_kept_resume_child_dies_inside_the_attempt();
}

#[test]
#[ignore = "spawned by the R-D1 tests that resume in a child"]
fn kept_engine_child_resumes() {
    shapes_and_children::run_kept_engine_child_resumes();
}

#[test]
#[ignore = "spawned by the R-D1 tests that run in a child"]
fn kept_engine_child_runs_and_fails_after_capture() {
    shapes_and_children::run_kept_engine_child_runs_and_fails_after_capture();
}

#[test]
#[ignore = "spawned by the R-D1 tests that run in a child"]
fn kept_engine_child_runs() {
    shapes_and_children::run_kept_engine_child_runs();
}

#[test]
#[ignore = "spawned by the R-D1 tests that run in a child"]
fn kept_engine_child_runs_and_tears_after_capture() {
    shapes_and_children::run_kept_engine_child_runs_and_tears_after_capture();
}

#[cfg(unix)]
#[test]
fn the_unfired_evidence_reports_missing_and_unreadable_files_as_such() {
    shim_evidence_tests::run_the_unfired_evidence_reports_missing_and_unreadable_files_as_such();
}

#[cfg(unix)]
#[test]
fn the_unfired_evidence_reads_a_large_file_only_in_its_two_windows() {
    shim_evidence_tests::run_the_unfired_evidence_reads_a_large_file_only_in_its_two_windows();
}

#[cfg(unix)]
#[test]
fn the_unfired_evidence_follows_no_link_and_opens_no_special_file() {
    shim_evidence_tests::run_the_unfired_evidence_follows_no_link_and_opens_no_special_file();
}

#[cfg(unix)]
#[test]
fn the_unfired_evidence_refuses_what_is_swapped_in_after_its_check() {
    shim_evidence_tests::run_the_unfired_evidence_refuses_what_is_swapped_in_after_its_check();
}

#[cfg(unix)]
#[test]
fn a_fifo_control_releases_and_joins_a_waiting_worker_and_resumes_a_panicking_one() {
    shim_evidence_tests::run_a_fifo_control_releases_and_joins_a_waiting_worker_and_resumes_a_panicking_one();
}

#[cfg(unix)]
#[test]
fn the_shim_fired_assertion_fails_as_before_and_its_message_keeps_the_evidence() {
    shim_evidence_tests::run_the_shim_fired_assertion_fails_as_before_and_its_message_keeps_the_evidence();
}

#[test]
#[ignore = "spawned by a_run_that_dies_after_its_capture_loses_nothing_on_resume"]
fn kept_capture_child_dies_after_its_capture() {
    shapes_and_children::run_kept_capture_child_dies_after_its_capture();
}
