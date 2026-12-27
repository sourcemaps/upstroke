#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

#[cfg(test)]
mod census_and_finalization;
#[cfg(test)]
mod generations_and_reclaim;
#[cfg(test)]
mod integration_refs;
#[cfg(test)]
mod records_and_barrier;
#[cfg(test)]
mod runner_and_preflight;

pub(super) use self::integration_refs::{
    a_resume_over_a_creation_that_stopped_after_its_marker_was_removed_converges,
    upstroke_refs_on_disk,
};
pub(super) use self::records_and_barrier::run_an_error_after_the_logs_torn_tail_is_truncated_refuses_the_resume_before_any_effect_and_the_next_resume_converges;

pub(super) struct ProbeContainerRunner<'a> {
    pub(super) runtime: &'a dyn ContainerRuntime,
    pub(super) private_root: PathBuf,
    pub(super) run_dir: PathBuf,
    pub(super) repo_key: String,
    pub(super) incarnation: String,
    pub(super) policy_digest: String,
    pub(super) failing: String,
}

impl crate::runner::contract::tests::InlineRunner for ProbeContainerRunner<'_> {
    fn run_inline(&self, request: &RunnerRequest) -> Result<ProcessOutput, RunnerError> {
        use crate::runner::container::intent::{ContainerIntent, ContainerName};
        use crate::runner::container::runtime::CreateSpec;
        use crate::runner::container::{
            GitViewRequest, NoHooks as ContainerNoHooks, launch, release,
        };

        let name = ContainerName::new(
            &self.repo_key,
            RUN_ID,
            &self.incarnation,
            &request.invocation,
        )
        .map_err(|error| RunnerError::never_started(&request.invocation, error))?;
        let intent = ContainerIntent::new(
            RUN_ID.to_owned(),
            &self.run_dir,
            self.incarnation.clone(),
            self.repo_key.clone(),
            request.invocation.render(),
            self.policy_digest.clone(),
        );
        let plan = crate::runner::container::LaunchPlan {
            private_root: self.private_root.clone(),
            name: name.clone(),
            invocation: request.invocation.clone(),
            intent: intent.clone(),
            spec: CreateSpec {
                name: name.as_str().to_owned(),
                image_id: IMAGE_ID.to_owned(),
                labels: intent.labels(&self.private_root),
                mounts: Vec::new(),
                env: Vec::new(),
                command: std::iter::once(request.command.program.clone())
                    .chain(request.command.args.iter().cloned())
                    .collect(),
                workdir: Some("/".to_owned()),
                read_only_root: true,
                user: None,
                open_stdin: false,
            },
            view: GitViewRequest {
                path: crate::runner::container::exec::view_dir(&self.private_root, &name),
                workspace: request.workspace.clone(),
                head: None,
            },
        };
        let mut hooks = ContainerNoHooks;
        let view = DisposableDirView::new(ContainerTrace::off());
        let launched = launch(&mut hooks, self.runtime, &view, &plan)
            .map_err(|error| RunnerError::never_started(&request.invocation, error))?;
        let code = if request.command.program == self.failing {
            127
        } else {
            0
        };
        release(
            &mut hooks,
            self.runtime,
            &view,
            &self.private_root,
            &launched,
        )
        .map_err(|error| RunnerError::unresolved(&request.invocation, error))?;
        Ok(ProcessOutput {
            code: Some(code),
            stdout: String::new(),
            stderr: "the recorded shell is not in this image".to_owned(),
            duration: Duration::from_millis(1),
            timed_out: false,
            output_limited: false,
        })
    }
}

#[test]
fn resume_of_nondefault_root_run_reclaims_earlier_incarnation_intents_in_recorded_root() {
    let fixture = Fixture::healthy("earlier-incarnation");
    let harness = harness();
    let runtime = runtime_holding_the_record();

    let invocation = crate::runner::InvocationId::probe(
        crate::runner::ProbeTarget::Agent(crate::runner::AgentId::new(AGENT)),
        0,
    )
    .expect("the agent probe identity");
    let name = crate::runner::container::intent::ContainerName::new(
        fixture.repo_key.as_str(),
        RUN_ID,
        CREATOR,
        &invocation,
    )
    .expect("a container name for the creator incarnation");
    let record = crate::runner::container::intent::ContainerIntent::new(
        RUN_ID.to_owned(),
        &fixture.public(),
        CREATOR.to_owned(),
        fixture.repo_key.as_str().to_owned(),
        invocation.render(),
        crate::runner::policy::runner_policy_sha256(&fixture.started.runner),
    );
    let mut container_hooks = crate::runner::container::NoHooks;
    crate::runner::container::write_intent(
        &mut container_hooks,
        crate::topology::effects::ContainerSite::WriteIntent,
        &fixture.private_root,
        &name,
        &record,
    )
    .expect("the container funnel writes the intent");
    runtime.seed_container(
        name.as_str(),
        record.labels(&fixture.private_root),
        IMAGE_ID,
        IMAGE_ID,
        crate::runner::container::runtime::Liveness::Running,
    );

    let censused = chain_to_census(
        &fixture,
        &harness,
        &runtime,
        &IncarnationId(RESUMER.to_owned()),
    )
    .expect("the census completes");
    let report = censused.containers();

    assert_eq!(
        report.private_root, fixture.private_root,
        "the census scanned the recorded root, not today's default"
    );
    assert!(
        report
            .reclaimed
            .iter()
            .any(|entry| entry.name == name && entry.incarnation == CREATOR),
        "the creator incarnation's container is dead by construction and is reclaimed: {:?}",
        report.reclaimed
    );
    assert!(
        !runtime
            .container_names()
            .contains(&name.as_str().to_owned()),
        "and it is gone from the runtime"
    );
}

#[test]
fn the_recording_refs_refuse_a_null_new_value_as_the_real_primitive_does() {
    integration_refs::the_recording_refs_refuse_a_null_new_value_as_the_real_primitive_does();
}

#[test]
fn resume_with_explicit_private_root_mismatch_refused_before_any_lock() {
    records_and_barrier::resume_with_explicit_private_root_mismatch_refused_before_any_lock();
}

#[test]
fn a_given_private_root_is_compared_with_the_recorded_one_as_that_is_written() {
    records_and_barrier::a_given_private_root_is_compared_with_the_recorded_one_as_that_is_written(
    );
}

#[cfg(unix)]
#[test]
fn a_given_private_root_that_cannot_be_resolved_is_an_io_error_and_not_a_refusal() {
    records_and_barrier::a_given_private_root_that_cannot_be_resolved_is_an_io_error_and_not_a_refusal();
}

#[cfg(unix)]
#[test]
fn a_given_private_root_that_leads_nowhere_is_an_io_error_and_not_another_root() {
    records_and_barrier::a_given_private_root_that_leads_nowhere_is_an_io_error_and_not_another_root();
}

#[test]
fn malformed_recorded_locator_refused_before_any_lock() {
    records_and_barrier::malformed_recorded_locator_refused_before_any_lock();
}

#[test]
fn resume_derives_private_root_from_record_when_default_changed() {
    records_and_barrier::resume_derives_private_root_from_record_when_default_changed();
}

#[test]
fn resume_refuses_missing_private_half() {
    records_and_barrier::resume_refuses_missing_private_half();
}

#[cfg(unix)]
#[test]
fn a_private_half_that_cannot_be_looked_at_under_the_locks_is_an_io_error() {
    records_and_barrier::a_private_half_that_cannot_be_looked_at_under_the_locks_is_an_io_error();
}

#[cfg(unix)]
#[test]
fn a_private_half_behind_a_link_that_leads_nowhere_is_an_io_error_under_the_locks() {
    records_and_barrier::a_private_half_behind_a_link_that_leads_nowhere_is_an_io_error_under_the_locks();
}

#[cfg(unix)]
#[test]
fn a_link_in_place_of_the_private_half_is_refused_under_the_locks_however_the_recorded_path_ends() {
    records_and_barrier::a_link_in_place_of_the_private_half_is_refused_under_the_locks_however_the_recorded_path_ends();
}

#[test]
fn resume_refuses_missing_or_disagreeing_owner_record() {
    records_and_barrier::resume_refuses_missing_or_disagreeing_owner_record();
}

#[test]
fn resume_refuses_commit_record_digest_mismatch() {
    records_and_barrier::resume_refuses_commit_record_digest_mismatch();
}

#[test]
fn resume_refuses_commit_record_digest_that_is_not_a_digest_as_malformed() {
    records_and_barrier::resume_refuses_commit_record_digest_that_is_not_a_digest_as_malformed();
}

#[test]
fn resume_refuses_owner_record_runner_mismatch() {
    records_and_barrier::resume_refuses_owner_record_runner_mismatch();
}

#[test]
fn resume_refuses_digest_mismatch() {
    records_and_barrier::resume_refuses_digest_mismatch();
}

#[test]
fn resume_establishes_stable_prefix_barrier_before_any_fold_derived_effect() {
    records_and_barrier::resume_establishes_stable_prefix_barrier_before_any_fold_derived_effect();
}

#[test]
fn resume_refuses_before_any_fold_derived_effect_when_prefix_sync_fails() {
    records_and_barrier::resume_refuses_before_any_fold_derived_effect_when_prefix_sync_fails();
}

#[test]
fn resume_finalizes_halted_then_refuses() {
    census_and_finalization::resume_finalizes_halted_then_refuses();
}

#[test]
fn resume_rebuilds_runner_from_record_and_warns_on_config_drift() {
    runner_and_preflight::resume_rebuilds_runner_from_record_and_warns_on_config_drift();
}

#[test]
fn resume_warns_when_reference_moved_and_uses_recorded_image_id() {
    runner_and_preflight::resume_warns_when_reference_moved_and_uses_recorded_image_id();
}

#[test]
fn resume_refuses_by_inspection_before_any_spawn_when_runtime_image_id_or_volume_absent() {
    runner_and_preflight::resume_refuses_by_inspection_before_any_spawn_when_runtime_image_id_or_volume_absent();
}

#[test]
fn resume_reclaims_a_provable_husk_beside_the_run_and_retains_a_possibly_committed_one() {
    census_and_finalization::resume_reclaims_a_provable_husk_beside_the_run_and_retains_a_possibly_committed_one();
}

#[test]
fn resume_completes_past_a_husk_whose_private_half_cannot_be_removed() {
    census_and_finalization::resume_completes_past_a_husk_whose_private_half_cannot_be_removed();
}

#[test]
fn the_resume_census_reports_the_husk_it_could_not_reclaim() {
    census_and_finalization::the_resume_census_reports_the_husk_it_could_not_reclaim();
}

#[test]
fn resume_refused_while_reaper_hold_observed_then_succeeds() {
    census_and_finalization::resume_refused_while_reaper_hold_observed_then_succeeds();
}

#[test]
fn resume_clears_budget_stop_and_wakes_deferred() {
    generations_and_reclaim::resume_clears_budget_stop_and_wakes_deferred();
}

#[test]
fn steps_d_and_e_reach_every_generation_not_the_first() {
    generations_and_reclaim::steps_d_and_e_reach_every_generation_not_the_first();
}

#[test]
fn an_interrupted_attempts_worktree_and_intent_are_reclaimed_by_recovery() {
    generations_and_reclaim::an_interrupted_attempts_worktree_and_intent_are_reclaimed_by_recovery(
    );
}

#[test]
fn an_interrupted_attempts_reclaim_the_closing_recovery_never_reached_is_finished_by_the_next() {
    generations_and_reclaim::an_interrupted_attempts_reclaim_the_closing_recovery_never_reached_is_finished_by_the_next();
}

#[test]
fn a_retained_generations_reclaim_the_closing_recovery_never_reached_is_finished_by_the_next() {
    generations_and_reclaim::a_retained_generations_reclaim_the_closing_recovery_never_reached_is_finished_by_the_next();
}

#[test]
fn retry_refused_after_resume() {
    generations_and_reclaim::retry_refused_after_resume();
}

#[test]
fn a_retained_generation_left_by_a_dead_incarnation_is_closed_by_the_next_resume_and_its_worktree_reclaimed()
 {
    generations_and_reclaim::a_retained_generation_left_by_a_dead_incarnation_is_closed_by_the_next_resume_and_its_worktree_reclaimed();
}

#[test]
fn run_resumed_records_identical_runner_identity() {
    runner_and_preflight::run_resumed_records_identical_runner_identity();
}

#[test]
fn forged_run_resumed_with_different_runner_identity_refused_on_replay() {
    runner_and_preflight::forged_run_resumed_with_different_runner_identity_refused_on_replay();
}

#[test]
fn resume_after_append_error_follows_surviving_prefix() {
    runner_and_preflight::resume_after_append_error_follows_surviving_prefix();
}

#[test]
fn an_append_error_during_recovery_cancels_the_reservation_and_every_running_invocation() {
    runner_and_preflight::an_append_error_during_recovery_cancels_the_reservation_and_every_running_invocation();
}

#[test]
fn resume_refuses_by_preflight_probe_when_shell_or_cli_fails_before_any_recovery_event() {
    runner_and_preflight::resume_refuses_by_preflight_probe_when_shell_or_cli_fails_before_any_recovery_event();
}

#[test]
fn ledgers_empty_after_resume() {
    runner_and_preflight::ledgers_empty_after_resume();
}

#[test]
fn resume_preflight_probe_containers_reclaimed_after_refusal() {
    runner_and_preflight::resume_preflight_probe_containers_reclaimed_after_refusal();
}

#[test]
fn kill_after_run_started_creates_integration_ref() {
    integration_refs::kill_after_run_started_creates_integration_ref();
}

#[test]
fn a_resume_adopts_an_integration_ref_already_at_the_recorded_base() {
    integration_refs::a_resume_adopts_an_integration_ref_already_at_the_recorded_base();
}

#[test]
fn a_resume_refuses_an_integration_ref_at_another_sha_before_touching_anything() {
    integration_refs::a_resume_refuses_an_integration_ref_at_another_sha_before_touching_anything();
}

#[test]
fn a_resume_refuses_a_symbolic_or_checked_out_integration_ref() {
    integration_refs::a_resume_refuses_a_symbolic_or_checked_out_integration_ref();
}

#[test]
fn the_p7_p8_step_runs_after_the_refusals_that_bound_it() {
    integration_refs::the_p7_p8_step_runs_after_the_refusals_that_bound_it();
}
