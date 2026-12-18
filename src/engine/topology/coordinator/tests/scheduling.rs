#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

#[cfg(test)]
mod completions;
#[cfg(test)]
mod dispatch_and_halt;
#[cfg(test)]
mod shutdown;
#[cfg(test)]
mod torn_dispatch_and_probers;
#[cfg(test)]
mod torn_repair_and_stale_integration;
#[cfg(test)]
mod torn_settlement_and_scrub;

#[test]
fn two_independent_tasks_overlap_merge_through_one_queue_and_the_dependent_starts_on_both() {
    dispatch_and_halt::two_independent_tasks_overlap_merge_through_one_queue_and_the_dependent_starts_on_both();
}

#[test]
fn disjoint_hints_dispatch_together_overlapping_and_absent_hints_serialize() {
    dispatch_and_halt::disjoint_hints_dispatch_together_overlapping_and_absent_hints_serialize();
}

#[test]
fn the_coordinator_settles_promotes_and_dispatches_while_a_verification_is_open() {
    dispatch_and_halt::the_coordinator_settles_promotes_and_dispatches_while_a_verification_is_open(
    );
}

#[test]
fn halt_cancels_in_flight_attempt_at_width_three() {
    dispatch_and_halt::halt_cancels_in_flight_attempt_at_width_three();
}

#[test]
fn halt_interrupts_verification() {
    dispatch_and_halt::halt_interrupts_verification();
}

#[test]
fn stale_duplicate_and_mismatched_completions_are_discarded_with_a_warning_and_counted() {
    completions::stale_duplicate_and_mismatched_completions_are_discarded_with_a_warning_and_counted();
}

#[test]
fn a_pipelines_completion_naming_another_attempt_of_its_task_is_discarded_and_its_pipeline_kept() {
    completions::a_pipelines_completion_naming_another_attempt_of_its_task_is_discarded_and_its_pipeline_kept();
}

#[test]
fn a_pipelines_completion_carrying_another_live_pipelines_identity_is_discarded_and_settles_nothing()
 {
    completions::a_pipelines_completion_carrying_another_live_pipelines_identity_is_discarded_and_settles_nothing();
}

#[test]
fn a_pipelines_completion_for_an_identity_the_fold_closed_is_discarded_and_settles_nothing() {
    completions::a_pipelines_completion_for_an_identity_the_fold_closed_is_discarded_and_settles_nothing();
}

#[test]
fn a_shutdown_cancels_every_live_pipeline_and_ends_the_command_resumably() {
    shutdown::a_shutdown_cancels_every_live_pipeline_and_ends_the_command_resumably();
}

#[test]
fn a_shutdown_releases_each_invocation_once_whether_pending_unstarted_running_or_finished() {
    shutdown::a_shutdown_releases_each_invocation_once_whether_pending_unstarted_running_or_finished();
}

#[test]
fn a_shutdown_with_pipelines_in_flight_is_settled_by_the_next_resume_whose_ledgers_start_empty() {
    shutdown::a_shutdown_with_pipelines_in_flight_is_settled_by_the_next_resume_whose_ledgers_start_empty();
}

#[test]
fn a_verification_beside_another_processs_registration_write_in_flight_spends_no_deferral() {
    torn_dispatch_and_probers::a_verification_beside_another_processs_registration_write_in_flight_spends_no_deferral();
}

#[test]
fn a_verification_beside_a_registration_that_stays_torn_ends_resumably_and_its_resume_reverifies() {
    torn_dispatch_and_probers::a_verification_beside_a_registration_that_stays_torn_ends_resumably_and_its_resume_reverifies();
}

#[test]
fn a_foreign_writer_whose_handshake_never_arrives_writes_nothing_and_says_so() {
    torn_dispatch_and_probers::a_foreign_writer_whose_handshake_never_arrives_writes_nothing_and_says_so();
}

#[test]
fn a_foreign_writer_is_cancelled_and_joined_before_its_fixture_is_reclaimed() {
    torn_dispatch_and_probers::a_foreign_writer_is_cancelled_and_joined_before_its_fixture_is_reclaimed();
}

#[test]
fn a_prober_cancelled_after_the_attempt_it_waits_for_reports_it_and_finishes_the_tear() {
    torn_dispatch_and_probers::a_prober_cancelled_after_the_attempt_it_waits_for_reports_it_and_finishes_the_tear();
}

#[test]
fn a_prober_cancelled_before_anything_it_waits_for_leaves_the_tear_and_says_so() {
    torn_dispatch_and_probers::a_prober_cancelled_before_anything_it_waits_for_leaves_the_tear_and_says_so();
}

#[test]
fn a_pipeline_is_granted_while_a_dispatchs_head_check_waits_on_a_torn_registration() {
    torn_dispatch_and_probers::a_pipeline_is_granted_while_a_dispatchs_head_check_waits_on_a_torn_registration();
}

#[test]
fn a_pipeline_is_granted_while_a_dispatchs_revalidation_waits_on_a_torn_registration() {
    torn_dispatch_and_probers::a_pipeline_is_granted_while_a_dispatchs_revalidation_waits_on_a_torn_registration();
}

#[test]
fn a_pipeline_is_granted_while_a_dispatchs_intent_waits_on_a_torn_registration() {
    torn_dispatch_and_probers::a_pipeline_is_granted_while_a_dispatchs_intent_waits_on_a_torn_registration();
}

#[test]
fn a_pipeline_is_granted_while_a_dispatchs_add_gate_waits_on_a_torn_registration() {
    torn_dispatch_and_probers::a_pipeline_is_granted_while_a_dispatchs_add_gate_waits_on_a_torn_registration();
}

#[test]
fn a_pipeline_is_granted_while_a_dispatchs_add_waits_on_a_torn_registration() {
    torn_dispatch_and_probers::a_pipeline_is_granted_while_a_dispatchs_add_waits_on_a_torn_registration();
}

#[test]
fn a_pipeline_is_served_while_a_settlements_path_read_waits_on_a_torn_registration() {
    torn_settlement_and_scrub::a_pipeline_is_served_while_a_settlements_path_read_waits_on_a_torn_registration();
}

#[test]
fn a_pipeline_is_served_while_a_settlements_parent_check_waits_on_a_torn_registration() {
    torn_settlement_and_scrub::a_pipeline_is_served_while_a_settlements_parent_check_waits_on_a_torn_registration();
}

#[test]
fn a_pipeline_is_served_while_a_settlements_tree_check_waits_on_a_torn_registration() {
    torn_settlement_and_scrub::a_pipeline_is_served_while_a_settlements_tree_check_waits_on_a_torn_registration();
}

#[test]
fn a_pipeline_is_served_while_a_settlements_worktree_removal_waits_on_a_torn_registration() {
    torn_settlement_and_scrub::a_pipeline_is_served_while_a_settlements_worktree_removal_waits_on_a_torn_registration();
}

#[test]
fn a_pipeline_is_served_while_a_settlements_intent_removal_waits_on_a_torn_registration() {
    torn_settlement_and_scrub::a_pipeline_is_served_while_a_settlements_intent_removal_waits_on_a_torn_registration();
}

#[test]
fn a_pipeline_is_served_while_an_integrations_decision_waits_on_a_torn_registration() {
    torn_settlement_and_scrub::a_pipeline_is_served_while_an_integrations_decision_waits_on_a_torn_registration();
}

#[test]
fn a_pipeline_is_served_while_an_integrations_publication_waits_on_a_torn_registration() {
    torn_settlement_and_scrub::a_pipeline_is_served_while_an_integrations_publication_waits_on_a_torn_registration();
}

#[test]
fn a_pipeline_is_served_while_a_publications_swap_recheck_waits_on_a_torn_registration() {
    torn_settlement_and_scrub::a_pipeline_is_served_while_a_publications_swap_recheck_waits_on_a_torn_registration();
}

#[test]
fn a_pipeline_is_served_while_a_retrys_worktree_check_waits_on_a_torn_registration() {
    torn_settlement_and_scrub::a_pipeline_is_served_while_a_retrys_worktree_check_waits_on_a_torn_registration();
}

#[test]
fn a_pipeline_is_served_while_an_earlier_instances_repair_removal_waits_on_a_torn_registration() {
    torn_repair_and_stale_integration::a_pipeline_is_served_while_an_earlier_instances_repair_removal_waits_on_a_torn_registration();
}

#[test]
fn a_pipeline_is_served_while_a_verifications_earlier_instance_repair_removal_waits() {
    torn_repair_and_stale_integration::a_pipeline_is_served_while_a_verifications_earlier_instance_repair_removal_waits();
}

#[test]
fn a_pipeline_is_served_while_an_intent_removals_repair_plan_waits_on_a_torn_registration() {
    torn_repair_and_stale_integration::a_pipeline_is_served_while_an_intent_removals_repair_plan_waits_on_a_torn_registration();
}

#[test]
fn a_pipeline_is_served_while_an_intent_removals_repair_removal_waits_on_a_torn_registration() {
    torn_repair_and_stale_integration::a_pipeline_is_served_while_an_intent_removals_repair_removal_waits_on_a_torn_registration();
}

#[test]
fn a_pipeline_is_served_while_an_intent_removals_second_revalidation_waits_on_a_torn_registration()
{
    torn_repair_and_stale_integration::a_pipeline_is_served_while_an_intent_removals_second_revalidation_waits_on_a_torn_registration();
}

#[test]
fn a_pipeline_is_served_while_a_verifications_repair_plan_waits_on_a_torn_registration() {
    torn_repair_and_stale_integration::a_pipeline_is_served_while_a_verifications_repair_plan_waits_on_a_torn_registration();
}

#[test]
fn a_pipeline_is_served_while_a_verifications_second_revalidation_waits_on_a_torn_registration() {
    torn_repair_and_stale_integration::a_pipeline_is_served_while_a_verifications_second_revalidation_waits_on_a_torn_registration();
}

#[test]
fn a_pipeline_is_served_while_a_verifications_worktree_read_waits_on_a_torn_registration() {
    torn_repair_and_stale_integration::a_pipeline_is_served_while_a_verifications_worktree_read_waits_on_a_torn_registration();
}

#[test]
fn a_pipeline_is_served_while_a_closed_retrys_worktree_scrub_waits_on_a_torn_registration() {
    torn_settlement_and_scrub::a_pipeline_is_served_while_a_closed_retrys_worktree_scrub_waits_on_a_torn_registration();
}

#[test]
fn a_pipeline_is_served_while_a_closed_retrys_intent_scrub_waits_on_a_torn_registration() {
    torn_settlement_and_scrub::a_pipeline_is_served_while_a_closed_retrys_intent_scrub_waits_on_a_torn_registration();
}

#[test]
fn a_pipeline_is_served_while_a_failed_settlements_worktree_scrub_waits_on_a_torn_registration() {
    torn_settlement_and_scrub::a_pipeline_is_served_while_a_failed_settlements_worktree_scrub_waits_on_a_torn_registration();
}

#[test]
fn a_pipeline_is_served_while_a_failed_settlements_intent_scrub_waits_on_a_torn_registration() {
    torn_settlement_and_scrub::a_pipeline_is_served_while_a_failed_settlements_intent_scrub_waits_on_a_torn_registration();
}

#[test]
fn a_pipeline_is_served_while_a_stale_integrations_intent_waits_on_a_torn_registration() {
    torn_repair_and_stale_integration::a_pipeline_is_served_while_a_stale_integrations_intent_waits_on_a_torn_registration();
}

#[test]
fn a_pipeline_is_served_while_a_stale_integrations_add_gate_waits_on_a_torn_registration() {
    torn_repair_and_stale_integration::a_pipeline_is_served_while_a_stale_integrations_add_gate_waits_on_a_torn_registration();
}

#[test]
fn a_pipeline_is_served_while_a_stale_integrations_add_waits_on_a_torn_registration() {
    torn_repair_and_stale_integration::a_pipeline_is_served_while_a_stale_integrations_add_waits_on_a_torn_registration();
}

#[test]
fn a_pipeline_is_served_while_a_stale_integrations_pick_waits_on_a_torn_registration() {
    torn_repair_and_stale_integration::a_pipeline_is_served_while_a_stale_integrations_pick_waits_on_a_torn_registration();
}

#[test]
fn a_pipeline_is_served_while_a_publications_staging_removal_waits_on_a_torn_registration() {
    torn_repair_and_stale_integration::a_pipeline_is_served_while_a_publications_staging_removal_waits_on_a_torn_registration();
}

#[test]
fn a_pipeline_is_served_while_a_publications_staging_intent_removal_waits_on_a_torn_registration() {
    torn_repair_and_stale_integration::a_pipeline_is_served_while_a_publications_staging_intent_removal_waits_on_a_torn_registration();
}

#[test]
fn a_pipeline_is_served_while_an_integrations_snapshot_discovery_waits_on_an_unreadable_registration()
 {
    torn_repair_and_stale_integration::a_pipeline_is_served_while_an_integrations_snapshot_discovery_waits_on_an_unreadable_registration();
}

#[test]
fn a_pipeline_is_served_while_a_conflicts_classification_waits_on_a_torn_registration() {
    torn_repair_and_stale_integration::a_pipeline_is_served_while_a_conflicts_classification_waits_on_a_torn_registration();
}

#[test]
fn a_pipeline_is_served_while_a_rejections_staging_reclaim_waits_on_a_torn_registration() {
    torn_repair_and_stale_integration::a_pipeline_is_served_while_a_rejections_staging_reclaim_waits_on_a_torn_registration();
}

#[test]
fn a_pipeline_is_served_while_a_rejections_staging_intent_reclaim_waits_on_a_torn_registration() {
    torn_repair_and_stale_integration::a_pipeline_is_served_while_a_rejections_staging_intent_reclaim_waits_on_a_torn_registration();
}

#[test]
fn a_pipeline_is_served_while_a_repairs_materialization_waits_on_a_torn_registration() {
    torn_repair_and_stale_integration::a_pipeline_is_served_while_a_repairs_materialization_waits_on_a_torn_registration();
}
