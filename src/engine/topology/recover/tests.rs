#[cfg(unix)]
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use super::*;
use crate::agent::{AdapterSource, AgentAdapter, Caps, ProcessOutput, TaskRun};
use crate::engine::topology::identity::{InvocationLedger, ReservationKind, Reservations};
use crate::engine::topology::ledger::{
    self, Fact, Ledger, Outcome as LedgerOutcome, PhysicalInventory, ProcessLocal, Row,
};
use crate::engine::topology::preflight::RunPreflight;
use crate::engine::topology::run::Progress;
use crate::engine::topology::seams::{HarnessTopologyHooks, TopologyHooks};
use crate::engine::topology::startup::{FailedStep, RunDirOutcome};
use crate::events::BudgetKind;
use crate::events::log::{BarrierStep, EventLog, TopologyLine};
use crate::gates::ShellKind;
use crate::ir::{Effort, Outcome, Task, TaskId, TaskKind, Tier};
use crate::review::PassBinding;
use crate::rundir::{self, NoHooks, OwnerRecord, RepoKey, RetainReason};
use crate::runner::container::resolve::RunnerPreflight;
use crate::runner::container::runtime::{ContainerRuntime, ContainerTrace};
use crate::runner::container::{DisposableDirView, FakeOwnerLiveness, FakeRuntime};
use crate::runner::policy::runner_policy_sha256;
use crate::runner::{CommandSpec, Runner, RunnerError, RunnerRequest};
use crate::topology::effects::{
    EffectSiteId, EventSite, HookHarness, HookPhase, Injection, InjectionMode, LockSite,
    ObjectSite, RefSite, RunDirSite, SnapshotSite, SubEffectPoint, WorktreeSite,
};
use crate::topology::events::{
    AttemptFinished4, AttemptSettlement, AttemptStarted4, BudgetExceeded4, CommitSha, Epoch,
    GitRef, IncarnationId, LeaseGrant, RunFinished4, RungBinding, RunnerContract, RunnerKind,
    RunnerPolicy, SessionId, SettlementTransition, TaskDispatched, TopologyEvent,
};
use crate::topology::fold::{FrozenInputs, TaskState};
use crate::topology::paths::{GitPath, PathSet};
use crate::topology::registry::{TaskKey, TaskRegistry};
use crate::topology::schema::TOPOLOGY_SCHEMA;

#[cfg(test)]
mod builders;
#[cfg(test)]
mod candidate_and_staging;
#[cfg(test)]
mod crash_and_answers;
#[cfg(test)]
mod drive_and_verification;
#[cfg(test)]
mod fault_matrix;
#[cfg(test)]
mod finalization;
#[cfg(test)]
mod finalization_and_closure;
#[cfg(test)]
mod fixture;
#[cfg(test)]
mod handoff;
#[cfg(test)]
mod harness;
#[cfg(test)]
mod kills_and_closure;
#[cfg(test)]
mod plants;
#[cfg(test)]
mod process_and_lease_faults;
#[cfg(test)]
mod publication;
#[cfg(test)]
mod repairs;
#[cfg(test)]
mod report_barriers;
#[cfg(test)]
mod resume_core;
#[cfg(test)]
mod verification;

use self::builders::*;
use self::candidate_and_staging::*;
use self::crash_and_answers::*;
use self::drive_and_verification::*;
use self::finalization_and_closure::*;
use self::fixture::*;
use self::harness::*;
use self::kills_and_closure::STAGING_PATH_KILL_CHILD;
use self::plants::*;
use self::process_and_lease_faults::*;
use self::report_barriers::BarrierHooks;
use self::verification::{
    RUNTIME_LOST_MID_GATE, last_event_kind, production_container_runner, snapshot_intents,
    unavailable_terminals,
};
#[cfg(target_os = "linux")]
use verification::assert_a_later_resume_whose_every_rest_is_refused_reaches_production;

fn ledger_inventory(
    fixture: &Fixture,
    fold: &TopologyFold,
    released: &[String],
    store_before: &[String],
) -> PhysicalInventory {
    let manager = fixture.manager();
    let namespace = crate::engine::topology::candidate::run_namespace(RUN_ID);
    let public = fixture.public();
    let private_dir = fixture.private_root.join("runs").join(RUN_ID);
    let refs = |prefix: &str| {
        u32::try_from(
            manager
                .refs_under(&format!("{namespace}{prefix}"))
                .expect("refs")
                .len(),
        )
        .expect("a small count")
    };
    let missing = released
        .iter()
        .filter(|object| !manager.object_exists(object).unwrap_or(false))
        .count();
    let store = store_objects(&fixture.repo_root);
    let store_missing = store_before
        .iter()
        .filter(|object| store.binary_search(object).is_err())
        .count();
    let no_volume_site = EffectSiteId::all()
        .iter()
        .all(|site| !site.variant().contains("Volume"));
    let volumes_recorded = fold
        .started()
        .map(|started| started.runner.credential_volumes.clone());
    PhysicalInventory {
        task_slots: slots_present(&manager, "tasks", |slot| {
            matches!(slot, crate::workspace_manager::Slot::Task { .. })
        }),
        staging_slots: slots_present(&manager, "merge", |slot| {
            matches!(slot, crate::workspace_manager::Slot::Staging { .. })
        }),
        snapshot_slots: slots_present(&manager, "snapshots", |slot| {
            matches!(slot, crate::workspace_manager::Slot::Snapshot { .. })
        }),
        candidates_refs: refs("candidates/"),
        prepared_pins: refs("prepared/"),
        candidate_pins: refs("candidate-prepared/"),
        integration_ref_present: ref_target(fixture, fixture.started.integration_ref.as_str())
            .is_some(),
        execution_root_present: manager.execution_root().exists(),
        event_log_present: fixture.log().exists(),
        plan_present: public.join(rundir::PLAN).exists(),
        report_present: public.join("report.json").exists(),
        question_payloads: files_ending_with(&public.join("questions"), ".json"),
        answer_files: files_ending_with(&public.join("answers"), ".json"),
        partial_files: files_ending_with(&public.join("answers"), ".partial"),
        marker_present: public.join(rundir::MARKER).exists(),
        owner_record_present: private_dir.join(rundir::OWNER_RECORD).exists(),
        commit_record_present: private_dir.join(rundir::COMMIT_RECORD).exists(),
        private_artifacts: ["transcripts", "reviews", "settings", "gates"]
            .iter()
            .map(|dir| files_under(&private_dir.join(dir)))
            .sum(),
        run_lock_file_present: rundir::lock_file(&public).exists(),
        cleanup_lock_file_present: public.join("cleanup.lock").exists(),
        worktree_lock_file_present: fixture.worktree_lock_file().exists(),
        container_intents: files_ending_with(
            &crate::runner::container::intent::containers_dir(&fixture.private_root),
            ".intent",
        ),
        volumes_unchanged: no_volume_site
            && volumes_recorded == Some(fixture.started.runner.credential_volumes.clone()),
        unreachable_objects: u32::try_from(
            crate::workspace_manager::unreachable_objects(&fixture.repo_root)
                .expect("fsck")
                .len(),
        )
        .expect("a small count"),
        store_objects: u32::try_from(store.len()).expect("a small count"),
        store_objects_missing: u32::try_from(store_missing).expect("a small count"),
        released_objects_checked: u32::try_from(released.len()).expect("a small count"),
        released_objects_missing: u32::try_from(missing).expect("a small count"),
    }
}

// ===========================================================================
// Pinned test entrypoints delegating to themed child modules
// ===========================================================================

#[test]
fn a_kill_before_an_answer_is_read_leaves_the_question_open_and_the_next_incarnation_ingests_it() {
    a_kill_at_the_answer_ingestion_converges_on_the_next_incarnation(
        HookPhase::Before,
        "answer-ingest-kill-before",
    );
}

#[test]
fn a_kill_after_an_answer_is_read_appends_nothing_and_the_next_incarnation_ingests_it() {
    a_kill_at_the_answer_ingestion_converges_on_the_next_incarnation(
        HookPhase::After,
        "answer-ingest-kill-after",
    );
}

#[test]
fn a_fault_before_the_worktree_lock_file_is_created_ends_the_resume_and_the_next_resume_creates_it()
{
    a_fault_at_the_worktree_lease_ends_the_resume_and_the_next_resume_converges(
        LockSite::CreateWorktreeLockFile,
        HookPhase::Before,
        "resume-lease-create-before",
    );
}

#[test]
fn a_fault_after_the_worktree_lock_file_is_created_ends_the_resume_and_the_next_resume_adopts_it() {
    a_fault_at_the_worktree_lease_ends_the_resume_and_the_next_resume_converges(
        LockSite::CreateWorktreeLockFile,
        HookPhase::After,
        "resume-lease-create-after",
    );
}

#[test]
fn a_fault_before_the_worktree_lease_is_taken_ends_the_resume_and_the_next_resume_takes_it() {
    a_fault_at_the_worktree_lease_ends_the_resume_and_the_next_resume_converges(
        LockSite::AcquireWorktree,
        HookPhase::Before,
        "resume-lease-acquire-before",
    );
}

#[test]
fn a_fault_after_the_worktree_lease_is_taken_ends_the_resume_with_it_released_and_the_next_resume_takes_it_again()
 {
    a_fault_at_the_worktree_lease_ends_the_resume_and_the_next_resume_converges(
        LockSite::AcquireWorktree,
        HookPhase::After,
        "resume-lease-acquire-after",
    );
}

#[test]
fn a_fault_before_the_workers_termination_ends_the_step_and_the_next_resume_converges() {
    a_fault_at_the_workers_termination_ends_the_step_and_the_next_resume_converges(
        HookPhase::Before,
        "terminate-fault-before-engine",
    );
}

#[test]
fn a_fault_after_the_workers_termination_ends_the_step_and_the_next_resume_converges() {
    a_fault_at_the_workers_termination_ends_the_step_and_the_next_resume_converges(
        HookPhase::After,
        "terminate-fault-after-engine",
    );
}

#[test]
fn a_resume_over_a_creation_that_stopped_after_removing_its_marker_creates_the_integration_ref_once()
 {
    a_resume_over_a_creation_that_stopped_after_its_marker_was_removed_converges(
        false,
        "creation-stopped-at-p7",
        &|_| {},
    );
}

#[test]
fn a_resume_over_a_creation_that_stopped_after_creating_its_integration_ref_adopts_it() {
    a_resume_over_a_creation_that_stopped_after_its_marker_was_removed_converges(
        true,
        "creation-stopped-at-p8",
        &|_| {},
    );
}

#[test]
fn kill_after_report_before_each_cleanup_step_before_the_effect() {
    fault_at_every_finalization_cell(HookPhase::Before);
    a_kill_at_the_candidate_pins_deletion_converges_on_the_next_resume(HookPhase::Before);
}

#[test]
fn kill_after_report_before_each_cleanup_step_after_the_effect() {
    fault_at_every_finalization_cell(HookPhase::After);
    a_kill_at_the_candidate_pins_deletion_converges_on_the_next_resume(HookPhase::Before);
    a_kill_at_the_candidate_pins_deletion_converges_on_the_next_resume(HookPhase::After);
}

#[cfg(target_os = "linux")]
#[test]
fn a_later_resume_through_resume_with_whose_every_rest_is_refused_reaches_production_at_its_bound()
{
    assert_a_later_resume_whose_every_rest_is_refused_reaches_production("resume_with");
}

#[test]
#[ignore = "spawned as a subprocess by kill_during_recovery_repeats_recovery"]
fn recovery_kill_child() {
    crash_and_answers::run_recovery_kill_child();
}

#[test]
fn kill_during_recovery_repeats_recovery() {
    crash_and_answers::run_kill_during_recovery_repeats_recovery();
}

#[test]
#[ignore = "spawned as a subprocess by the two-crash proof"]
fn two_crash_kill_child() {
    crash_and_answers::run_two_crash_kill_child();
}

#[test]
fn barrier_sync_failure_before_cas_issues_no_cas_and_converges_after_loss() {
    crash_and_answers::run_barrier_sync_failure_before_cas_issues_no_cas_and_converges_after_loss();
}

#[test]
fn a_gate_spawn_failure_during_integration_verification_defers_inside_max_defers() {
    drive_and_verification::run_a_gate_spawn_failure_during_integration_verification_defers_inside_max_defers();
}

#[test]
fn a_lost_gate_container_is_reclaimed_by_the_next_resume_before_the_verification_is_settled() {
    drive_and_verification::run_a_lost_gate_container_is_reclaimed_by_the_next_resume_before_the_verification_is_settled();
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "run in a process of its own by the later-resume rest-refused regressions"]
fn a_later_resume_whose_every_rest_is_refused_child() {
    process_and_lease_faults::run_a_later_resume_whose_every_rest_is_refused_child();
}

#[test]
fn a_dependent_task_is_dispatched_into_its_dependencys_merged_work() {
    drive_and_verification::run_a_dependent_task_is_dispatched_into_its_dependencys_merged_work();
}

#[test]
fn a_dispatch_recorded_before_this_rule_resumes_at_the_base_it_recorded() {
    drive_and_verification::run_a_dispatch_recorded_before_this_rule_resumes_at_the_base_it_recorded();
}

#[test]
fn a_fresh_incarnation_closes_a_retained_repair_generation_lineage_held_and_the_next_materializes_again()
 {
    drive_and_verification::run_a_fresh_incarnation_closes_a_retained_repair_generation_lineage_held_and_the_next_materializes_again();
}

#[test]
fn a_binding_answer_naming_no_frozen_option_is_refused_before_any_append() {
    crash_and_answers::run_a_binding_answer_naming_no_frozen_option_is_refused_before_any_append();
}

#[test]
#[ignore = "spawned as a subprocess by the answer-ingestion kill witnesses"]
fn answer_ingest_kill_child() {
    crash_and_answers::run_answer_ingest_kill_child();
}

#[test]
fn a_resume_after_finalization_pruned_the_execution_root_and_the_pins_recreates_the_root_and_integrates_the_queued_candidate()
 {
    candidate_and_staging::run_a_resume_after_finalization_pruned_the_execution_root_and_the_pins_recreates_the_root_and_integrates_the_queued_candidate();
}

#[test]
fn a_fault_after_the_execution_root_is_recreated_leaves_the_root_and_the_next_resume_adopts_it() {
    candidate_and_staging::run_a_fault_after_the_execution_root_is_recreated_leaves_the_root_and_the_next_resume_adopts_it();
}

#[test]
fn a_resume_over_a_stale_queued_candidate_with_nothing_staged_takes_the_staging_path_and_publishes_the_proposal()
 {
    candidate_and_staging::run_a_resume_over_a_stale_queued_candidate_with_nothing_staged_takes_the_staging_path_and_publishes_the_proposal();
}

#[test]
fn a_clean_staging_worktree_left_at_the_integration_head_is_reclaimed_and_the_candidate_integrates()
{
    candidate_and_staging::run_a_clean_staging_worktree_left_at_the_integration_head_is_reclaimed_and_the_candidate_integrates();
}

#[test]
#[ignore = "spawned as a subprocess by the candidate-sequence kill witnesses"]
fn candidate_sequence_kill_child() {
    candidate_and_staging::run_candidate_sequence_kill_child();
}

#[test]
fn a_kill_before_the_candidate_commit_is_written_is_settled_interrupted_and_the_next_generation_writes_it()
 {
    candidate_and_staging::run_a_kill_before_the_candidate_commit_is_written_is_settled_interrupted_and_the_next_generation_writes_it();
}

#[test]
fn an_error_after_the_logs_torn_tail_is_truncated_refuses_the_resume_before_any_effect_and_the_next_resume_converges()
 {
    crash_and_answers::run_an_error_after_the_logs_torn_tail_is_truncated_refuses_the_resume_before_any_effect_and_the_next_resume_converges();
}

#[test]
#[ignore = "spawned as a subprocess by the process-spawn kill witnesses"]
fn process_spawn_kill_child() {
    process_and_lease_faults::run_process_spawn_kill_child();
}

#[test]
fn an_error_before_the_workers_process_is_spawned_spawns_nothing_and_the_next_step_spawns_it() {
    process_and_lease_faults::run_an_error_before_the_workers_process_is_spawned_spawns_nothing_and_the_next_step_spawns_it();
}

#[test]
#[ignore = "spawned as a subprocess by the git-view mount kill witnesses"]
fn container_mount_kill_child() {
    process_and_lease_faults::run_container_mount_kill_child();
}

#[test]
#[ignore = "spawned as a subprocess by the staging-path kill witness"]
fn staging_path_kill_child() {
    candidate_and_staging::run_staging_path_kill_child();
}

#[test]
fn a_budget_stopped_run_with_a_retained_generation_is_closed_run_ending_and_ends() {
    finalization_and_closure::run_a_budget_stopped_run_with_a_retained_generation_is_closed_run_ending_and_ends();
}

#[test]
fn append_error_inside_closure_ends_command_and_resume_completes_closure() {
    finalization_and_closure::run_append_error_inside_closure_ends_command_and_resume_completes_closure();
}

#[test]
#[ignore = "spawned by kill_inside_closure_recovers"]
fn closure_kill_child() {
    finalization_and_closure::run_closure_kill_child();
}

#[test]
#[ignore = "spawned as a subprocess by the finalization kill tests"]
fn finalization_kill_child() {
    finalization_and_closure::run_finalization_kill_child();
}

#[test]
#[ignore = "spawned as a subprocess by the finalization kill tests"]
fn finalization_resume_child() {
    finalization_and_closure::run_finalization_resume_child();
}

#[test]
fn kill_after_run_finished_before_report() {
    finalization_and_closure::run_kill_after_run_finished_before_report();
}

#[test]
fn kill_inside_closure_recovers() {
    finalization_and_closure::run_kill_inside_closure_recovers();
}

#[test]
fn a_checkouts_deletion_is_made_durable_before_its_intent_is_removed() {
    candidate_and_staging::run_a_checkouts_deletion_is_made_durable_before_its_intent_is_removed();
}

#[test]
fn a_failed_checkout_barrier_is_retried_before_its_intent_is_removed() {
    candidate_and_staging::run_a_failed_checkout_barrier_is_retried_before_its_intent_is_removed();
}

#[test]
fn an_absent_checkout_retries_its_parent_barrier() {
    candidate_and_staging::run_an_absent_checkout_retries_its_parent_barrier();
}

#[test]
fn a_failed_execution_root_barrier_is_retried_before_the_intent_is_removed() {
    candidate_and_staging::run_a_failed_execution_root_barrier_is_retried_before_the_intent_is_removed();
}

#[test]
fn a_kill_before_the_proposals_pin_leaves_a_picked_staging_worktree_the_next_resume_reclaims_and_the_candidate_integrates()
 {
    candidate_and_staging::run_a_kill_before_the_proposals_pin_leaves_a_picked_staging_worktree_the_next_resume_reclaims_and_the_candidate_integrates();
}

#[test]
fn two_lineages_publish_in_lineage_order_and_the_younger_candidate_waits_behind_the_older() {
    candidate_and_staging::run_two_lineages_publish_in_lineage_order_and_the_younger_candidate_waits_behind_the_older();
}

#[test]
fn unsynced_merge_prepared_two_crash_barrier_before_cas_then_power_loss_keeps_log_and_ref_agreeing()
{
    crash_and_answers::run_unsynced_merge_prepared_two_crash_barrier_before_cas_then_power_loss_keeps_log_and_ref_agreeing();
}

#[cfg(unix)]
#[test]
fn a_host_integration_reaper_holds_the_runs_cleanup_lease() {
    process_and_lease_faults::run_a_host_integration_reaper_holds_the_runs_cleanup_lease();
}

#[test]
fn a_resume_over_a_torn_open_generation_recreates_its_worktree() {
    drive_and_verification::run_a_resume_over_a_torn_open_generation_recreates_its_worktree();
}

#[test]
fn the_retaining_incarnation_retries_in_place() {
    drive_and_verification::run_the_retaining_incarnation_retries_in_place();
}

#[test]
fn a_fixture_never_builds_on_a_root_a_crashed_process_under_this_pid_left() {
    process_and_lease_faults::run_a_fixture_never_builds_on_a_root_a_crashed_process_under_this_pid_left();
}

#[test]
fn a_build_that_panics_half_way_leaves_no_tree_behind() {
    process_and_lease_faults::run_a_build_that_panics_half_way_leaves_no_tree_behind();
}

#[test]
fn repeated_container_launch_outages_before_start_consume_defers_through_the_production_runner() {
    drive_and_verification::run_repeated_container_launch_outages_before_start_consume_defers_through_the_production_runner();
}

#[test]
fn the_cost_of_a_parked_verification_still_refuses_the_next_integration_after_a_restart() {
    drive_and_verification::run_the_cost_of_a_parked_verification_still_refuses_the_next_integration_after_a_restart();
}

#[test]
fn sampled_cherry_pick_child_kills_every_residue_classified_and_recovered() {
    candidate_and_staging::run_sampled_cherry_pick_child_kills_every_residue_classified_and_recovered();
}

#[cfg(unix)]
#[test]
fn a_lease_copy_a_sibling_fork_inherited_is_waited_out_before_the_next_incarnation_resumes() {
    process_and_lease_faults::run_a_lease_copy_a_sibling_fork_inherited_is_waited_out_before_the_next_incarnation_resumes();
}

#[cfg(unix)]
#[test]
fn a_lease_holder_that_outlives_the_bound_still_refuses_the_next_incarnation() {
    process_and_lease_faults::run_a_lease_holder_that_outlives_the_bound_still_refuses_the_next_incarnation();
}

#[test]
fn a_call_census_needle_is_not_satisfied_by_a_longer_name_ending_in_it() {
    process_and_lease_faults::run_a_call_census_needle_is_not_satisfied_by_a_longer_name_ending_in_it();
}
