#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

#[cfg(test)]
mod amendment_lifecycle;
#[cfg(test)]
mod amendment_validation;
#[cfg(test)]
mod held_offers;
#[cfg(test)]
mod mounts_and_prompts;
#[cfg(test)]
mod offer_recomposition;

#[test]
fn a_resume_handed_an_amendment_appends_it_before_anything_else_and_the_next_worker_reads_the_new_text()
 {
    amendment_lifecycle::run_a_resume_handed_an_amendment_appends_it_before_anything_else_and_the_next_worker_reads_the_new_text();
}

#[test]
fn a_refused_amendment_ends_the_resume_with_nothing_dispatched_and_the_run_resumes_without_it() {
    amendment_lifecycle::run_a_refused_amendment_ends_the_resume_with_nothing_dispatched_and_the_run_resumes_without_it();
}

#[test]
fn an_applied_amendment_is_replayed_and_the_same_edit_offered_again_is_refused_as_unchanged() {
    amendment_lifecycle::run_an_applied_amendment_is_replayed_and_the_same_edit_offered_again_is_refused_as_unchanged();
}

#[test]
fn status_and_the_run_end_report_list_the_amendment_a_resume_appended() {
    amendment_lifecycle::run_status_and_the_run_end_report_list_the_amendment_a_resume_appended();
}

#[test]
fn an_edit_file_writing_empty_artifact_lists_over_a_tasks_lists_is_a_file_problem_and_hands_a_resume_nothing()
 {
    amendment_validation::run_an_edit_file_writing_empty_artifact_lists_over_a_tasks_lists_is_a_file_problem_and_hands_a_resume_nothing();
}

#[test]
fn an_amendment_for_a_run_that_is_not_schema_4_is_refused_before_any_lock() {
    amendment_validation::run_an_amendment_for_a_run_that_is_not_schema_4_is_refused_before_any_lock();
}

#[test]
fn the_same_file_and_basis_offered_after_a_later_amendment_is_refused_and_another_basis_applies_it()
{
    amendment_validation::run_the_same_file_and_basis_offered_after_a_later_amendment_is_refused_and_another_basis_applies_it();
}

#[test]
fn an_amendment_composed_from_another_log_is_refused_before_it_is_appended() {
    amendment_validation::run_an_amendment_composed_from_another_log_is_refused_before_it_is_appended();
}

#[test]
fn an_offer_composed_before_a_later_amendment_of_its_task_is_refused_with_no_amendment_appended() {
    held_offers::run_an_offer_composed_before_a_later_amendment_of_its_task_is_refused_with_no_amendment_appended();
}

#[test]
fn each_of_a_tasks_four_values_is_compared_with_what_the_offer_read() {
    held_offers::run_each_of_a_tasks_four_values_is_compared_with_what_the_offer_read();
}

#[test]
fn an_offer_held_while_another_task_is_amended_is_applied() {
    held_offers::run_an_offer_held_while_another_task_is_amended_is_applied();
}

#[test]
fn a_held_offer_of_two_edits_is_refused_naming_its_first_changed_task_in_its_own_order() {
    held_offers::run_a_held_offer_of_two_edits_is_refused_naming_its_first_changed_task_in_its_own_order();
}

#[test]
fn an_offer_composed_after_an_amendment_is_applied_and_lists_what_its_file_changes_now() {
    offer_recomposition::run_an_offer_composed_after_an_amendment_is_applied_and_lists_what_its_file_changes_now();
}

#[test]
fn held_options_applied_once_are_refused_as_composed_over_other_text_and_a_new_offer_as_already_applied()
 {
    offer_recomposition::run_held_options_applied_once_are_refused_as_composed_over_other_text_and_a_new_offer_as_already_applied();
}

#[test]
fn a_resume_refuses_an_offer_whose_read_entry_is_not_the_logs_with_no_record_between() {
    offer_recomposition::run_a_resume_refuses_an_offer_whose_read_entry_is_not_the_logs_with_no_record_between();
}

#[test]
fn a_key_the_resumed_log_has_not_registered_is_left_to_the_fold() {
    offer_recomposition::run_a_key_the_resumed_log_has_not_registered_is_left_to_the_fold();
}

#[cfg(unix)]
#[test]
fn a_mount_inside_an_inherited_common_directory_is_refused_by_run_and_resume_before_the_runtime_is_asked()
 {
    mounts_and_prompts::run_a_mount_inside_an_inherited_common_directory_is_refused_by_run_and_resume_before_the_runtime_is_asked();
}

#[cfg(unix)]
#[test]
#[ignore = "subprocess helper"]
fn inherited_common_dir_mount_child() {
    mounts_and_prompts::run_inherited_common_dir_mount_child();
}

#[cfg(unix)]
#[test]
fn a_recorded_mount_whose_target_a_fresh_run_refuses_is_refused_by_the_resume_before_the_runtime_is_asked()
 {
    mounts_and_prompts::run_a_recorded_mount_whose_target_a_fresh_run_refuses_is_refused_by_the_resume_before_the_runtime_is_asked();
}

#[cfg(unix)]
#[test]
#[ignore = "subprocess helper"]
fn recorded_target_resume_child() {
    mounts_and_prompts::run_recorded_target_resume_child();
}

#[test]
fn opposite_acceptance_criteria_stay_distinguishable_in_the_prompt() {
    mounts_and_prompts::run_opposite_acceptance_criteria_stay_distinguishable_in_the_prompt();
}
