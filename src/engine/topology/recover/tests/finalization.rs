#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

#[cfg(test)]
mod ledger_balance;
#[cfg(test)]
mod live_runs_and_projections;
#[cfg(test)]
mod recorded_mounts;
#[cfg(test)]
mod reports_and_answers;
#[cfg(test)]
mod slot_preservation;
#[cfg(test)]
mod torn_registrations;

pub(super) fn tear(
    manager: &crate::workspace_manager::WorkspaceManager,
    checkout: &Path,
) -> PathBuf {
    let admin = crate::workspace_manager::fixture::tear_registration(manager, checkout);
    let name = admin
        .file_name()
        .expect("an administrative directory has a name")
        .to_string_lossy()
        .into_owned();
    let refused = message(
        &manager
            .worktree_records()
            .expect_err("Git's enumeration dies on a zero-length commondir"),
    );
    assert!(
        refused.contains(&name) && refused.contains("commondir"),
        "the enumeration dies on {name}'s commondir: {refused}"
    );
    admin
}

#[test]
fn a_kill_at_every_cell_of_a_complete_finalization_converges_on_the_next_resume_before_the_effect()
{
    kill_at_every_finalization_cell(&RunOutcome::Complete, HookPhase::Before);
}

#[test]
fn a_kill_at_every_cell_of_a_complete_finalization_converges_on_the_next_resume_after_the_effect() {
    kill_at_every_finalization_cell(&RunOutcome::Complete, HookPhase::After);
}

#[test]
fn a_kill_at_every_cell_of_a_halted_finalization_converges_on_the_next_resume_before_the_effect() {
    kill_at_every_finalization_cell(&RunOutcome::Halted, HookPhase::Before);
}

#[test]
fn a_kill_at_every_cell_of_a_halted_finalization_converges_on_the_next_resume_after_the_effect() {
    kill_at_every_finalization_cell(&RunOutcome::Halted, HookPhase::After);
}

#[test]
fn halted_report_lists_candidate_refs() {
    reports_and_answers::run_halted_report_lists_candidate_refs();
}

#[test]
fn answer_files_untouched_by_finalization() {
    reports_and_answers::run_answer_files_untouched_by_finalization();
}

#[test]
fn late_answer_after_finalization_is_inert_and_reported_not_live() {
    reports_and_answers::run_late_answer_after_finalization_is_inert_and_reported_not_live();
}

#[test]
fn late_answer_before_halting_settlement_is_inert_and_retained() {
    reports_and_answers::run_late_answer_before_halting_settlement_is_inert_and_retained();
}

#[test]
fn private_records_untouched_by_finalization() {
    reports_and_answers::run_private_records_untouched_by_finalization();
}

#[test]
fn finalized_report_names_runner_identity() {
    reports_and_answers::run_finalized_report_names_runner_identity();
}

#[test]
fn max_parallel_one_completes_a_two_task_chain_with_one_linear_commit_per_task_and_the_checkout_unchanged()
 {
    live_runs_and_projections::run_max_parallel_one_completes_a_two_task_chain_with_one_linear_commit_per_task_and_the_checkout_unchanged();
}

#[test]
fn projections_are_equal_between_live_and_replay_at_every_prefix() {
    live_runs_and_projections::run_projections_are_equal_between_live_and_replay_at_every_prefix();
}

#[test]
fn the_ledger_balances_at_complete() {
    ledger_balance::run_the_ledger_balances_at_complete();
}

#[test]
fn the_ledger_balances_at_parked() {
    ledger_balance::run_the_ledger_balances_at_parked();
}

#[test]
fn the_ledger_balances_at_halted() {
    ledger_balance::run_the_ledger_balances_at_halted();
}

#[test]
fn a_closed_settlement_scrubs_the_generations_worktree_and_intent() {
    live_runs_and_projections::run_a_closed_settlement_scrubs_the_generations_worktree_and_intent();
}

#[test]
fn the_ledger_balances_at_budget_exceeded() {
    ledger_balance::run_the_ledger_balances_at_budget_exceeded();
}

#[test]
fn the_ledger_is_resumably_open_when_no_run_finished_and_balances_after_the_resume() {
    ledger_balance::run_the_ledger_is_resumably_open_when_no_run_finished_and_balances_after_the_resume();
}

#[test]
fn a_torn_snapshot_registration_does_not_wedge_the_snapshot_reclaim() {
    torn_registrations::run_a_torn_snapshot_registration_does_not_wedge_the_snapshot_reclaim();
}

#[test]
fn a_torn_task_registration_does_not_wedge_the_snapshot_reclaim() {
    torn_registrations::run_a_torn_task_registration_does_not_wedge_the_snapshot_reclaim();
}

#[test]
fn a_torn_staging_registration_does_not_wedge_the_stale_staging_reclaim() {
    torn_registrations::run_a_torn_staging_registration_does_not_wedge_the_stale_staging_reclaim();
}

#[test]
fn a_torn_snapshot_registration_does_not_wedge_the_stale_staging_reclaim() {
    torn_registrations::run_a_torn_snapshot_registration_does_not_wedge_the_stale_staging_reclaim();
}

#[test]
fn a_torn_snapshot_registration_does_not_wedge_an_interrupted_verifications_staging_removal() {
    torn_registrations::run_a_torn_snapshot_registration_does_not_wedge_an_interrupted_verifications_staging_removal();
}

#[test]
fn a_torn_staging_registration_does_not_wedge_an_interrupted_verifications_staging_removal() {
    torn_registrations::run_a_torn_staging_registration_does_not_wedge_an_interrupted_verifications_staging_removal();
}

#[test]
fn t_pres_1_an_in_flight_attempts_pruned_populated_slot_is_kept_and_the_resume_refuses() {
    slot_preservation::run_t_pres_1_an_in_flight_attempts_pruned_populated_slot_is_kept_and_the_resume_refuses();
}

#[test]
fn t_pres_2_a_retained_generations_pruned_populated_slot_is_closed_kept_and_the_resume_refuses() {
    slot_preservation::run_t_pres_2_a_retained_generations_pruned_populated_slot_is_closed_kept_and_the_resume_refuses();
}

#[test]
fn t_pres_3_one_name_removed_from_a_populated_slots_entry_keeps_the_slot() {
    slot_preservation::run_t_pres_3_one_name_removed_from_a_populated_slots_entry_keeps_the_slot();
}

#[test]
fn t_pres_4_a_whole_populated_slot_is_reclaimed_as_before() {
    slot_preservation::run_t_pres_4_a_whole_populated_slot_is_reclaimed_as_before();
}

#[test]
fn t_pres_5_an_empty_slot_whose_registration_is_gone_is_reclaimed() {
    slot_preservation::run_t_pres_5_an_empty_slot_whose_registration_is_gone_is_reclaimed();
}

#[test]
fn t_pres_6_an_earlier_incarnations_pruned_populated_instance_is_kept() {
    slot_preservation::run_t_pres_6_an_earlier_incarnations_pruned_populated_instance_is_kept();
}

#[test]
fn t_pres_6_an_earlier_incarnations_whole_populated_instance_is_removed() {
    slot_preservation::run_t_pres_6_an_earlier_incarnations_whole_populated_instance_is_removed();
}

#[test]
fn t_pres_7_an_earlier_instance_reached_only_through_its_directory_is_kept() {
    slot_preservation::run_t_pres_7_an_earlier_instance_reached_only_through_its_directory_is_kept(
    );
}

#[test]
fn t_pres_8_a_promoted_candidates_pruned_populated_slot_is_kept_and_the_resume_refuses() {
    slot_preservation::run_t_pres_8_a_promoted_candidates_pruned_populated_slot_is_kept_and_the_resume_refuses();
}

#[test]
fn t_pres_9_a_registration_repaired_by_the_operator_is_reclaimed_with_what_it_holds() {
    slot_preservation::run_t_pres_9_a_registration_repaired_by_the_operator_is_reclaimed_with_what_it_holds();
}

#[test]
fn a_missing_recorded_mount_source_refuses_before_any_recovery() {
    recorded_mounts::run_a_missing_recorded_mount_source_refuses_before_any_recovery();
}

#[test]
fn a_rebound_recorded_mount_source_refuses_before_any_recovery() {
    recorded_mounts::run_a_rebound_recorded_mount_source_refuses_before_any_recovery();
}

#[test]
fn a_recorded_target_a_fresh_run_refuses_refuses_the_resume_before_any_recovery_or_runtime_question()
 {
    recorded_mounts::run_a_recorded_target_a_fresh_run_refuses_refuses_the_resume_before_any_recovery_or_runtime_question();
}
