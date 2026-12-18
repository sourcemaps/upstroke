#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use super::*;
use crate::observations::OBSERVATIONS_ENV;
use crate::topology::effects::{
    ClassHistogram, EventSite, InjectionMode, ObjectResidue, ProcessSite, ResidueClass, RunDirSite,
    SamplingRecord, SnapshotSite, SubEffectPoint, SyntheticRecord, WorktreeSite, check_bijection,
};

#[cfg(test)]
mod adapter_exclusions;
#[cfg(test)]
mod export_and_records;
#[cfg(test)]
mod funnel_witnesses;
#[cfg(test)]
mod process_witnesses;
#[cfg(test)]
mod registry_and_claims;
#[cfg(test)]
mod residue_sampling;

use self::export_and_records::sequential_histogram_path;

pub(super) fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

pub(super) fn shared_harness() -> Arc<Mutex<HookHarness>> {
    Arc::new(Mutex::new(HookHarness::new()))
}

pub(super) fn saw(harness: &Arc<Mutex<HookHarness>>, site: EffectSiteId, phase: HookPhase) -> bool {
    harness
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .observed(site, phase)
}

pub(super) fn assert_both_phases(harness: &Arc<Mutex<HookHarness>>, site: EffectSiteId) {
    assert!(saw(harness, site, HookPhase::Before), "`{site}` before");
    assert!(saw(harness, site, HookPhase::After), "`{site}` after");
}

pub(super) const KILL_SITE_ENV: &str = "UPSTROKE_TEST_KILL_SITE";
pub(super) const KILL_DIR_ENV: &str = "UPSTROKE_TEST_KILL_DIR";

pub(super) fn kill_coordinate() -> (EffectSiteId, SubEffectPoint) {
    let spec = std::env::var(KILL_SITE_ENV).expect("the parent named the coordinate");
    let (site, point) = spec
        .split_once('/')
        .expect("the coordinate is `<site>/<point>`");
    let site = EffectSiteId::from_name(site).expect("a site of the inventory");
    let point = site
        .sub_effects()
        .iter()
        .copied()
        .find(|candidate| candidate.name() == point)
        .expect("a point the site exposes");
    (site, point)
}

#[test]
fn registered_test_matching_accepts_direct_and_nested_tests() {
    adapter_exclusions::registered_test_matching_accepts_direct_and_nested_tests();
}

#[test]
fn registered_test_matching_rejects_siblings_empty_modules_and_source_text() {
    adapter_exclusions::registered_test_matching_rejects_siblings_empty_modules_and_source_text();
}

#[test]
fn adapter_exclusion_guard_rejects_moved_adapter_test_even_when_old_prefix_has_unrelated_tests() {
    adapter_exclusions::adapter_exclusion_guard_rejects_moved_adapter_test_even_when_old_prefix_has_unrelated_tests();
}

#[test]
fn every_adapter_exclusion_names_a_module_that_holds_a_test_and_covers_adapter_unit_tests() {
    adapter_exclusions::every_adapter_exclusion_names_a_module_that_holds_a_test_and_covers_adapter_unit_tests();
}

#[test]
fn the_export_loader_passes_over_the_histogram_the_sampler_writes_beside_the_records() {
    export_and_records::the_export_loader_passes_over_the_histogram_the_sampler_writes_beside_the_records();
}

#[test]
fn a_cut_short_export_leaves_the_earlier_record_whole() {
    export_and_records::a_cut_short_export_leaves_the_earlier_record_whole();
}

#[test]
fn overlapping_exports_of_one_test_take_turns_and_keep_every_observation() {
    export_and_records::overlapping_exports_of_one_test_take_turns_and_keep_every_observation();
}

#[test]
fn the_sequential_histogram_lives_beside_the_export_or_under_the_build_never_under_effects() {
    export_and_records::the_sequential_histogram_lives_beside_the_export_or_under_the_build_never_under_effects();
}

#[test]
fn the_inventory_is_claimed_at_every_required_phase_on_both_hosts() {
    registry_and_claims::the_inventory_is_claimed_at_every_required_phase_on_both_hosts();
}

#[test]
fn every_claim_names_a_test_defined_exactly_once_under_src() {
    registry_and_claims::every_claim_names_a_test_defined_exactly_once_under_src();
}

#[test]
fn the_sequential_registry_is_pinned() {
    registry_and_claims::the_sequential_registry_is_pinned();
}

#[test]
#[ignore = "rewrites effects/sequential-registry.json from the claims and the evidence files; run on purpose"]
fn write_the_sequential_registry() {
    registry_and_claims::write_the_sequential_registry();
}

#[test]
fn a_recovery_proven_entrys_n_is_held_to_the_declarations() {
    registry_and_claims::a_recovery_proven_entrys_n_is_held_to_the_declarations();
}

#[test]
fn an_observation_record_merges_by_the_larger_count_and_round_trips() {
    export_and_records::an_observation_record_merges_by_the_larger_count_and_round_trips();
}

#[test]
#[ignore = "reads the observation export a full suite run wrote under UPSTROKE_HOOK_OBSERVATIONS"]
fn st07_the_sequential_range_is_a_bijection_over_the_exported_observations() {
    registry_and_claims::st07_the_sequential_range_is_a_bijection_over_the_exported_observations();
}

#[test]
fn the_question_and_answer_funnels_execute_both_phases_under_the_production_adapter() {
    funnel_witnesses::the_question_and_answer_funnels_execute_both_phases_under_the_production_adapter();
}

#[test]
fn every_error_return_point_of_the_event_funnels_fires_under_the_production_adapter() {
    funnel_witnesses::every_error_return_point_of_the_event_funnels_fires_under_the_production_adapter();
}

#[test]
#[ignore = "spawned as a subprocess by the event kill-point witness"]
fn event_kill_child() {
    funnel_witnesses::event_kill_child();
}

#[test]
fn every_kill_point_of_the_event_funnels_kills_the_child_under_the_production_adapter() {
    funnel_witnesses::every_kill_point_of_the_event_funnels_kills_the_child_under_the_production_adapter();
}

#[test]
#[ignore = "spawned as a subprocess by the process hook-phase witness"]
fn sleeps_until_terminated() {
    process_witnesses::sleeps_until_terminated();
}

#[test]
fn the_process_funnel_fires_both_hook_phases_of_spawn_and_terminate_under_the_production_adapter() {
    process_witnesses::the_process_funnel_fires_both_hook_phases_of_spawn_and_terminate_under_the_production_adapter();
}

/// The child of `every_kill_point_of_the_process_funnel_kills_the_child_on_this_host`:
/// arms one `Process.Spawn` point in kill mode on the production adapter and
/// runs one command through the host runner, which consults the point on the
/// parent side and dies there. The ambient-job point is consulted by the
/// containment step rather than the spawn, so that one is driven through
/// `contain_write_command`. On Windows the hooks also record the grandchild
/// the spawn creates, for the parent's gone-check; elsewhere nothing is
/// recorded.
#[test]
#[ignore = "spawned as a subprocess by the process kill-point witness"]
fn spawn_kill_child() {
    let (site, point) = kill_coordinate();
    assert_eq!(site, crate::runner::SPAWN_SITE);
    let dir = PathBuf::from(std::env::var(KILL_DIR_ENV).expect("the parent named the directory"));
    let harness = shared_harness();
    harness
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .arm(site, point, InjectionMode::Kill)
        .expect("the site exposes the point in kill mode");
    let mut hooks = crate::runner::HarnessHooks::new(Arc::clone(&harness));
    if point == SubEffectPoint::AmbientJobJoined {
        let outcome = crate::runner::host::contain_write_command(&mut hooks);
        panic!("the kill at `{site}`/{point} did not take this process: {outcome:?}");
    }
    crate::runner::host::contain_write_command(&mut crate::agent::proc::NoHooks)
        .expect("the kill child is contained, as every write command is before it spawns");
    #[cfg(windows)]
    let hooks = process_witnesses::RecordsTheGrandchild {
        inner: hooks,
        pid_file: dir.join(process_witnesses::SPAWNED_GRANDCHILD_PID),
    };
    let runner = crate::runner::host::HostRunner::new().with_hooks(Box::new(hooks));
    let outcome =
        crate::runner::Runner::run_blocking(&runner, &process_witnesses::trivial_request(&dir));
    panic!("the kill at `{site}`/{point} did not take this process: {outcome:?}");
}

#[test]
fn every_kill_point_of_the_process_funnel_kills_the_child_on_this_host() {
    process_witnesses::every_kill_point_of_the_process_funnel_kills_the_child_on_this_host();
}

#[test]
fn code_only_finds_a_real_call_and_not_a_commented_out_one_or_one_in_a_string() {
    process_witnesses::code_only_finds_a_real_call_and_not_a_commented_out_one_or_one_in_a_string();
}

#[test]
fn the_spawn_kill_child_is_contained_before_it_spawns() {
    process_witnesses::the_spawn_kill_child_is_contained_before_it_spawns();
}

#[cfg(windows)]
#[test]
fn the_ambient_job_join_error_return_point_fires_under_the_process_funnel() {
    process_witnesses::the_ambient_job_join_error_return_point_fires_under_the_process_funnel();
}

/// `Container.WriteIntent`, `Container.MountGitView`, `Container.Create` and
/// `Container.Start`: the launch half of the container funnels, driven
/// through the production adapter against the fake runtime. The sequential
/// topology's own suites reach only the stop-and-remove half under the
/// harness.
#[test]
fn the_container_launch_funnels_execute_both_phases_under_the_production_adapter() {
    use crate::runner::container::intent::{ContainerIntent, ContainerName};
    use crate::runner::container::runtime::{ContainerTrace, CreateSpec, Mount};
    use crate::runner::container::{
        DisposableDirView, FakeRuntime, GitViewRequest, HarnessHooks, LaunchPlan, launch,
    };
    use crate::topology::effects::ContainerSite;
    use crate::workspace_manager::fixture;

    const REPO_KEY: &str = "0123456789abcdef";
    const RUN: &str = "01KZST07000000000000000000";
    const INCARNATION: &str = "01KZST07000000000000000001";
    const IMAGE_ID: &str =
        "sha256:1111111111111111111111111111111111111111111111111111111111111111";

    let tree = fixture::scratch("st07-container-launch");
    let root = tree.path().to_path_buf();
    let trace = ContainerTrace::recording();
    let runtime = FakeRuntime::new(trace.clone());
    runtime.add_image(IMAGE_ID, None);
    let invocation = crate::runner::InvocationId::attempt(
        crate::topology::registry::TaskKey(0),
        crate::topology::events::GenerationId(0),
        crate::topology::events::AttemptNumber(1),
        crate::runner::invocation::AttemptRole::Gate(1),
        0,
    );
    let intent = ContainerIntent {
        run_id: RUN.to_owned(),
        run_dir: format!("/srv/public/{RUN}"),
        incarnation: INCARNATION.to_owned(),
        repo_key: REPO_KEY.to_owned(),
        invocation: invocation.render(),
        runner_policy_sha256:
            "sha256:4444444444444444444444444444444444444444444444444444444444444444".to_owned(),
    };
    let name = ContainerName::new(REPO_KEY, RUN, INCARNATION, &invocation).expect("a name");
    let spec = CreateSpec {
        name: name.as_str().to_owned(),
        image_id: IMAGE_ID.to_owned(),
        labels: intent.labels(&root),
        mounts: vec![Mount::Path {
            source: PathBuf::from("/srv/work/task"),
            target: "/work".to_owned(),
            read_only: false,
        }],
        env: vec![("HOME".to_owned(), "/home/upstroke".to_owned())],
        command: vec!["/bin/sh".to_owned(), "-c".to_owned(), "exit 0".to_owned()],
        workdir: Some("/work".to_owned()),
        read_only_root: true,
        user: None,
        open_stdin: false,
    };
    let plan = LaunchPlan {
        private_root: root.clone(),
        view: GitViewRequest {
            path: root.join("views").join(name.as_str()),
            workspace: PathBuf::from("/srv/work/task"),
            head: Some("0".repeat(40)),
        },
        name,
        invocation,
        intent,
        spec,
    };
    let harness = shared_harness();
    let mut hooks = HarnessHooks::new(Arc::clone(&harness));
    let view = DisposableDirView::new(trace);
    let launched = launch(&mut hooks, &runtime, &view, &plan).expect("the fake runtime launches");
    assert_eq!(launched.name, plan.name);
    assert!(launched.intent_path.is_file(), "the intent was written");
    for site in [
        ContainerSite::WriteIntent,
        ContainerSite::MountGitView,
        ContainerSite::Create,
        ContainerSite::Start,
    ] {
        assert_both_phases(&harness, EffectSiteId::Container(site));
    }
}

#[test]
fn sampled_git_child_kills_of_the_remaining_residue_sites_are_classified_and_recovered() {
    residue_sampling::sampled_git_child_kills_of_the_remaining_residue_sites_are_classified_and_recovered();
}
