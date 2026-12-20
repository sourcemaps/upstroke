#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

pub(super) use self::repair_admission_and_answers::{
    a_kill_at_the_answer_ingestion_converges_on_the_next_incarnation, answers_of,
    run_a_binding_answer_naming_no_frozen_option_is_refused_before_any_append,
    run_answer_ingest_kill_child,
};

#[cfg(test)]
mod outages_and_entitlements;
#[cfg(test)]
mod proposal_verification;
#[cfg(test)]
mod repair_admission_and_answers;
#[cfg(test)]
mod residue_and_ref_locks;
#[cfg(test)]
mod resume_bounds_and_census;
#[cfg(test)]
mod review_spend_and_parking;

pub(super) use self::outages_and_entitlements::{
    run_a_gate_spawn_failure_during_integration_verification_defers_inside_max_defers,
    run_a_lost_gate_container_is_reclaimed_by_the_next_resume_before_the_verification_is_settled,
    run_repeated_container_launch_outages_before_start_consume_defers_through_the_production_runner,
};
pub(super) use self::review_spend_and_parking::run_the_cost_of_a_parked_verification_still_refuses_the_next_integration_after_a_restart;

// Callers can drop the parsed log before checking the terminal records.
pub(super) fn unavailable_terminals(
    log: &[TopologyEvent],
) -> Vec<crate::topology::events::MergeVerificationUnavailable> {
    log.iter()
        .filter_map(|event| match &event.body {
            TopologyEventBody::MergeVerificationUnavailable { data } => Some(data.clone()),
            _ => None,
        })
        .collect()
}

// The runner owns its policy and paths. Its runtime handle must see the
// same containers and outages as the test across resumes.
pub(super) fn production_container_runner(
    fixture: &Fixture,
    fake: &FakeRuntime,
) -> crate::runner::container::exec::ContainerRunner {
    crate::runner::container::exec::ContainerRunner::new(
        fixture.started.runner.clone(),
        crate::runner::container::exec::RunIdentity {
            private_root: fixture.private_root.clone(),
            run_id: RUN_ID.to_owned(),
            run_dir: fixture.public(),
            incarnation: RESUMER.to_owned(),
            repo_key: fixture.repo_key.as_str().to_owned(),
        },
        &fixture.repo_root,
        crate::runner::container::resolve::fixtures::plain_checkout(
            &fixture.repo_root.join(".git"),
        ),
        crate::runner::container::env::ContainerEnvironment::from_image(vec![
            ("PATH".to_owned(), "/usr/bin:/bin".to_owned()),
            ("HOME".to_owned(), "/root".to_owned()),
        ]),
        Box::new(fake.clone()),
    )
    .expect("the fixture records a container policy")
    .with_view(Box::new(DisposableDirView::new(ContainerTrace::default())))
    .with_poll(Duration::ZERO)
}

pub(super) const RUNTIME_LOST_MID_GATE: [crate::runner::container::runtime::RuntimeOp; 3] = [
    crate::runner::container::runtime::RuntimeOp::Observe,
    crate::runner::container::runtime::RuntimeOp::Stop,
    crate::runner::container::runtime::RuntimeOp::Remove,
];

pub(super) fn last_event_kind(fixture: &Fixture) -> String {
    TopologyFold::parse_log(&fixture.log_bytes())
        .expect("the log parses")
        .last()
        .map(|event| event.body.kind().to_owned())
        .expect("the log has events")
}

pub(super) fn snapshot_intents(fixture: &Fixture) -> Vec<crate::workspace_manager::Slot> {
    fixture
        .manager()
        .intents()
        .expect("intents")
        .into_iter()
        .filter(|slot| matches!(slot, crate::workspace_manager::Slot::Snapshot { .. }))
        .collect()
}

#[cfg(target_os = "linux")]
pub(super) fn assert_a_later_resume_whose_every_rest_is_refused_reaches_production(trunk: &str) {
    let status = crate::workspace_manager::fixture::run_kill_child_within(
        "engine::topology::recover::tests::a_later_resume_whose_every_rest_is_refused_child",
        &[(
            "UPSTROKE_TEST_REST_REFUSED_TRUNK",
            std::ffi::OsStr::new(trunk),
        )],
        Duration::from_secs(60),
    );
    assert!(
        status.is_some_and(|status| status.success()),
        "the later resume through `{trunk}`, every rest of its thread refused, came back to its \
         100 ms bound and reached production in a process of its own: {status:?} -- `None` is a \
         wait that never came back, its process killed at the end of the bound"
    );
}

#[test]
fn a_gate_whose_runner_lost_it_after_start_and_reclaimed_it_defers_as_an_outage() {
    outages_and_entitlements::run_a_gate_whose_runner_lost_it_after_start_and_reclaimed_it_defers_as_an_outage();
}

#[test]
fn an_unresolved_verification_leaves_its_entitlements_with_the_open_transaction() {
    outages_and_entitlements::run_an_unresolved_verification_leaves_its_entitlements_with_the_open_transaction();
}

#[test]
fn a_git_error_observed_by_the_verification_settles_an_infrastructure_outage() {
    outages_and_entitlements::run_a_git_error_observed_by_the_verification_settles_an_infrastructure_outage();
}

#[test]
fn a_gate_that_times_out_during_integration_verification_defers_instead_of_registering_a_repair() {
    outages_and_entitlements::run_a_gate_that_times_out_during_integration_verification_defers_instead_of_registering_a_repair();
}

#[test]
fn a_test_candidate_whose_test_was_already_published_is_verified_not_rejected_for_provenance() {
    proposal_verification::run_a_test_candidate_whose_test_was_already_published_is_verified_not_rejected_for_provenance();
}

#[test]
fn the_production_verifier_judges_the_recorded_proposal_and_removes_its_snapshots_after_the_terminal()
 {
    proposal_verification::run_the_production_verifier_judges_the_recorded_proposal_and_removes_its_snapshots_after_the_terminal();
}

#[test]
fn a_paid_review_that_parks_is_charged_live_and_its_cost_replays() {
    review_spend_and_parking::run_a_paid_review_that_parks_is_charged_live_and_its_cost_replays();
}

#[test]
fn an_unjudgeable_proposal_parks_the_candidate_for_a_person() {
    proposal_verification::run_an_unjudgeable_proposal_parks_the_candidate_for_a_person();
}

#[test]
fn an_integration_reviews_cost_reaches_the_run_spend() {
    review_spend_and_parking::run_an_integration_reviews_cost_reaches_the_run_spend();
}

#[test]
fn a_verification_park_answer_is_ingested_and_the_candidate_re_verifies() {
    review_spend_and_parking::run_a_verification_park_answer_is_ingested_and_the_candidate_re_verifies();
}

#[test]
fn an_over_limit_repair_spends_nothing_until_its_answer_activates_it() {
    repair_admission_and_answers::run_an_over_limit_repair_spends_nothing_until_its_answer_activates_it();
}

#[test]
fn a_repair_admission_answer_activates_the_repair_which_materializes_and_merges_through_the_queue()
{
    repair_admission_and_answers::run_a_repair_admission_answer_activates_the_repair_which_materializes_and_merges_through_the_queue();
}

#[test]
fn a_delivered_answer_is_ingested_before_unrelated_runnable_work_dispatches() {
    repair_admission_and_answers::run_a_delivered_answer_is_ingested_before_unrelated_runnable_work_dispatches();
}

#[test]
fn synthetic_cherry_pick_residue_unreferenced_objects_and_cherry_pick_head_then_forced_reclaim_converges()
 {
    residue_and_ref_locks::run_synthetic_cherry_pick_residue_unreferenced_objects_and_cherry_pick_head_then_forced_reclaim_converges();
}

#[test]
fn an_empty_ref_lock_left_by_a_killed_compare_and_swap_is_reclaimed_and_the_publication_completes()
{
    residue_and_ref_locks::run_an_empty_ref_lock_left_by_a_killed_compare_and_swap_is_reclaimed_and_the_publication_completes();
}

#[test]
fn a_ref_lock_naming_the_authorized_proposal_is_reclaimed_with_or_without_its_newline() {
    residue_and_ref_locks::run_a_ref_lock_naming_the_authorized_proposal_is_reclaimed_with_or_without_its_newline();
}

#[test]
fn a_ref_lock_naming_another_object_is_left_and_refuses_resumably_until_removed() {
    residue_and_ref_locks::run_a_ref_lock_naming_another_object_is_left_and_refuses_resumably_until_removed();
}

#[test]
fn a_ref_lock_on_a_packed_integration_ref_is_left_and_refuses_resumably_until_removed() {
    residue_and_ref_locks::run_a_ref_lock_on_a_packed_integration_ref_is_left_and_refuses_resumably_until_removed();
}

#[cfg(unix)]
#[test]
fn a_surviving_ref_writer_of_the_dead_coordinator_refuses_the_resume_until_it_exits() {
    residue_and_ref_locks::run_a_surviving_ref_writer_of_the_dead_coordinator_refuses_the_resume_until_it_exits();
}

#[cfg(target_os = "linux")]
#[test]
fn a_later_resume_through_resume_as_certified_by_whose_every_rest_is_refused_reaches_production_at_its_bound()
 {
    resume_bounds_and_census::run_a_later_resume_through_resume_as_certified_by_whose_every_rest_is_refused_reaches_production_at_its_bound();
}

#[cfg(target_os = "linux")]
#[test]
fn a_later_resume_through_resume_holding_manager_whose_every_rest_is_refused_reaches_production_at_its_bound()
 {
    resume_bounds_and_census::run_a_later_resume_through_resume_holding_manager_whose_every_rest_is_refused_reaches_production_at_its_bound();
}

#[test]
fn every_packet_named_recovery_action_has_a_production_caller() {
    resume_bounds_and_census::run_every_packet_named_recovery_action_has_a_production_caller();
}

#[test]
fn a_completed_integration_review_is_charged_when_the_next_reviewers_snapshot_fails() {
    review_spend_and_parking::run_a_completed_integration_review_is_charged_when_the_next_reviewers_snapshot_fails();
}

#[test]
fn a_reviewer_whose_process_never_started_is_a_runner_spawn_failure() {
    outages_and_entitlements::run_a_reviewer_whose_process_never_started_is_a_runner_spawn_failure(
    );
}
