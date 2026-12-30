#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

#[cfg(test)]
mod attempt_slots;
#[cfg(test)]
mod classification_and_review_input;
#[cfg(test)]
mod gate_and_review_verdicts;
#[cfg(test)]
mod gate_launches;
#[cfg(test)]
mod retained_and_open;

pub(super) fn f_unstaging(and_delete_the_index: bool) -> FCheckoutAct {
    Box::new(move |checkout| {
        crate::workspace_manager::fixture::write_file(
            &checkout.join("a.txt"),
            b"an unstaged change\n",
        );
        if and_delete_the_index {
            crate::workspace_manager::fixture::remove_file(&f_entry_of(checkout).join("index"));
        }
    })
}

pub(super) fn f_report(cases: &[(String, Result<(), String>)]) {
    let failed: Vec<String> = cases
        .iter()
        .filter_map(|(label, outcome)| outcome.as_ref().err().map(|why| format!("{label}: {why}")))
        .collect();
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

pub(super) fn f_unavailable_of_gamma(events: &[TopologyEvent]) -> bool {
    let gamma = f_verification_started_of_gamma(events);
    events.iter().any(|event| {
        matches!(
            &event.body,
            TopologyEventBody::MergeVerificationUnavailable { data } if gamma.contains(&data.sequence)
        )
    })
}

pub(super) fn f_bounded_case(
    what: String,
    case: impl FnOnce() -> (String, Result<(), String>) + Send + 'static,
) -> (String, Result<(), String>) {
    let (sent, outcome) = std::sync::mpsc::channel();
    bounded(&what, move || {
        let _ = sent.send(case());
    });
    outcome
        .recv()
        .expect("a case that ended within its bound sent its outcome")
}

#[test]
fn a_stale_conflict_read_through_a_deleted_staging_index_ends_the_command_at_width_three() {
    classification_and_review_input::a_stale_conflict_read_through_a_deleted_staging_index_ends_the_command_at_width_three();
}

#[test]
fn a_classification_refused_beside_a_live_attempt_cancels_it_and_the_resume_integrates_again() {
    classification_and_review_input::a_classification_refused_beside_a_live_attempt_cancels_it_and_the_resume_integrates_again();
}

#[test]
fn a_stale_conflict_read_through_a_deleted_staging_index_ends_the_step_at_width_one() {
    classification_and_review_input::a_stale_conflict_read_through_a_deleted_staging_index_ends_the_step_at_width_one();
}

#[test]
fn a_staging_index_written_again_before_the_classification_reads_as_already_present() {
    classification_and_review_input::a_staging_index_written_again_before_the_classification_reads_as_already_present();
}

#[test]
fn a_verification_whose_staging_entry_is_pruned_before_its_diff_ends_resumably_at_width_three() {
    classification_and_review_input::a_verification_whose_staging_entry_is_pruned_before_its_diff_ends_resumably_at_width_three();
}

#[test]
fn a_verification_whose_staging_entry_is_pruned_before_its_diff_ends_resumably_at_width_one() {
    classification_and_review_input::a_verification_whose_staging_entry_is_pruned_before_its_diff_ends_resumably_at_width_one();
}

#[test]
fn a_pick_that_never_started_beside_a_tag_on_its_candidate_is_picked_again_on_resume() {
    classification_and_review_input::a_pick_that_never_started_beside_a_tag_on_its_candidate_is_picked_again_on_resume();
}

#[cfg(unix)]
#[test]
fn a_format_question_failing_over_a_pruned_staging_entry_ends_resumably() {
    crate::workspace_manager::fixture::assert_passes_with_a_failing_format_question(
        "engine::topology::coordinator::tests::staging::format_question_child",
        Duration::from_secs(300),
    );
}

#[cfg(unix)]
#[test]
#[ignore = "subprocess helper"]
fn format_question_child() {
    classification_and_review_input::a_format_question_failing_over_a_pruned_staging_entry_ends_resumably();
}

#[test]
fn a_review_input_read_failing_in_a_staging_checkout_whose_registration_is_not_whole_is_refused_at_width_three()
 {
    classification_and_review_input::a_review_input_read_failing_in_a_staging_checkout_whose_registration_is_not_whole_is_refused_at_width_three();
}

#[test]
fn a_review_input_read_failing_in_a_staging_checkout_whose_registration_is_not_whole_is_refused_at_width_one()
 {
    classification_and_review_input::a_review_input_read_failing_in_a_staging_checkout_whose_registration_is_not_whole_is_refused_at_width_one();
}

#[test]
fn a_review_input_git_error_in_a_whole_staging_registration_settles_an_outage_at_both_widths() {
    classification_and_review_input::a_review_input_git_error_in_a_whole_staging_registration_settles_an_outage_at_both_widths();
}

#[test]
fn a_review_input_problem_read_through_a_deleted_staging_index_is_refused_not_hidden() {
    classification_and_review_input::a_review_input_problem_read_through_a_deleted_staging_index_is_refused_not_hidden();
}

#[test]
fn a_review_input_problem_in_a_whole_staging_registration_is_a_review_input_failure() {
    classification_and_review_input::a_review_input_problem_in_a_whole_staging_registration_is_a_review_input_failure();
}

#[test]
fn an_attempts_review_input_problem_read_through_a_deleted_index_is_refused_not_hidden() {
    attempt_slots::an_attempts_review_input_problem_read_through_a_deleted_index_is_refused_not_hidden();
}

#[test]
fn an_attempts_review_input_problem_in_a_whole_registration_fails_the_attempt() {
    attempt_slots::an_attempts_review_input_problem_in_a_whole_registration_fails_the_attempt();
}

#[test]
fn an_attempts_failure_assessed_in_a_slot_whose_registration_is_not_whole_is_refused_not_spent() {
    attempt_slots::an_attempts_failure_assessed_in_a_slot_whose_registration_is_not_whole_is_refused_not_spent();
}

#[test]
fn an_attempts_failure_assessed_in_a_whole_registration_is_spent() {
    attempt_slots::an_attempts_failure_assessed_in_a_whole_registration_is_spent();
}

#[test]
fn a_promotions_path_read_through_a_deleted_index_ends_the_step_without_a_candidate() {
    attempt_slots::a_promotions_path_read_through_a_deleted_index_ends_the_step_without_a_candidate(
    );
}

#[test]
fn a_gate_verdict_read_in_a_snapshot_whose_registration_is_not_whole_is_refused() {
    gate_and_review_verdicts::a_gate_verdict_read_in_a_snapshot_whose_registration_is_not_whole_is_refused();
}

#[test]
fn a_genuinely_failing_gate_in_a_whole_snapshot_is_judged() {
    gate_and_review_verdicts::a_genuinely_failing_gate_in_a_whole_snapshot_is_judged();
}

#[test]
fn a_gate_that_passes_through_a_deleted_index_is_refused_not_published() {
    gate_and_review_verdicts::a_gate_that_passes_through_a_deleted_index_is_refused_not_published();
}

#[test]
fn a_gate_reading_a_whole_index_fails_on_the_forbidden_file() {
    gate_and_review_verdicts::a_gate_reading_a_whole_index_fails_on_the_forbidden_file();
}

#[test]
fn a_passing_gate_that_reads_no_git_state_in_a_pruned_snapshot_is_refused() {
    gate_and_review_verdicts::a_passing_gate_that_reads_no_git_state_in_a_pruned_snapshot_is_refused();
}

#[test]
fn the_launch_premise_names_the_deleted_head_in_either_separator_spelling_and_nothing_else() {
    gate_launches::the_launch_premise_names_the_deleted_head_in_either_separator_spelling_and_nothing_else();
}

#[test]
fn a_gate_run_failing_in_a_snapshot_whose_registration_is_not_whole_is_refused() {
    gate_launches::a_gate_run_failing_in_a_snapshot_whose_registration_is_not_whole_is_refused();
}

#[test]
fn a_container_gate_launched_in_a_whole_snapshot_is_judged() {
    gate_launches::a_container_gate_launched_in_a_whole_snapshot_is_judged();
}

#[test]
fn a_gate_launch_failing_in_a_whole_snapshot_is_the_outage_it_was() {
    gate_launches::a_gate_launch_failing_in_a_whole_snapshot_is_the_outage_it_was();
}

#[test]
fn a_cancelled_or_unresolved_gate_run_ends_the_command_as_it_did_whatever_the_registration() {
    gate_launches::a_cancelled_or_unresolved_gate_run_ends_the_command_as_it_did_whatever_the_registration();
}

#[test]
fn a_review_verdict_read_in_a_snapshot_whose_registration_is_not_whole_is_refused() {
    gate_and_review_verdicts::a_review_verdict_read_in_a_snapshot_whose_registration_is_not_whole_is_refused();
}

#[test]
fn a_review_verdict_read_in_a_whole_snapshot_is_judged() {
    gate_and_review_verdicts::a_review_verdict_read_in_a_whole_snapshot_is_judged();
}

#[test]
fn a_review_whose_process_count_disagrees_keeps_that_refusal_when_its_snapshot_is_not_whole() {
    gate_and_review_verdicts::a_review_whose_process_count_disagrees_keeps_that_refusal_when_its_snapshot_is_not_whole();
}

#[test]
fn a_review_input_read_over_a_lost_shared_index_settles_an_outage() {
    classification_and_review_input::a_review_input_read_over_a_lost_shared_index_settles_an_outage(
    );
}

#[test]
fn a_gate_index_written_again_before_the_check_reads_whole_and_is_judged() {
    gate_and_review_verdicts::a_gate_index_written_again_before_the_check_reads_whole_and_is_judged(
    );
}

#[test]
fn a_retained_retry_over_a_pruned_populated_slot_refuses_and_keeps_the_generation_retained() {
    retained_and_open::a_retained_retry_over_a_pruned_populated_slot_refuses_and_keeps_the_generation_retained();
}

#[test]
fn a_retained_retry_over_a_whole_slot_that_no_longer_holds_its_tree_closes_and_scrubs() {
    retained_and_open::a_retained_retry_over_a_whole_slot_that_no_longer_holds_its_tree_closes_and_scrubs();
}

#[test]
fn a_retained_retry_reading_residue_closes_and_scrubs_whatever_the_registration() {
    retained_and_open::a_retained_retry_reading_residue_closes_and_scrubs_whatever_the_registration(
    );
}

#[test]
fn an_open_generation_continued_live_over_a_pruned_populated_slot_is_kept_and_refused() {
    retained_and_open::an_open_generation_continued_live_over_a_pruned_populated_slot_is_kept_and_refused();
}
