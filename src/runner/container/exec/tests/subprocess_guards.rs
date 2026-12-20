#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]
use super::super::recorded_volumes;
#[cfg(unix)]
use super::assert_unresolved_removal_fate;
#[cfg(target_os = "linux")]
use super::helpers::LEASE_KILL_ROOT;
use super::helpers::gate_id;
#[cfg(unix)]
use super::helpers::{FIXTURE_CHILD_BOUND, INCARNATION_1};
#[cfg(unix)]
use super::pure_builders::armed_for;
use super::pure_builders::{
    CancelAfter, IMAGE_REFERENCE, OTHER_IMAGE_ID, assert_settled_and_released,
    assert_unresolved_and_held, container_policy, prompt, shell_probe_id, worker_id,
};
use super::{Fixture, agent_probe_named, run_admitted};
use crate::error::ProcessFate;
use crate::gates::ShellKind;
use crate::runner::container::resolve::{MountContext, fixtures};
use crate::runner::container::runtime::{ContainerExecution, RuntimeOp};
use crate::runner::container::view::fixtures as repo;
use crate::runner::container::{RecordingHooks, list_intents};
use crate::runner::{AgentId, Runner as _, RunnerCall, gate_request, host, worker_request};
use crate::topology::effects::ContainerSite;
use crate::topology::events::RunnerKind;
use std::time::Duration;

#[cfg(unix)]
pub(super) const UNRESOLVED_REMOVAL_PATH: &str = "UPSTROKE_TEST_UNRESOLVED_REMOVAL_PATH";

#[cfg(unix)]
pub(super) const UNRESOLVED_REMOVAL_ENDING: &str = "UPSTROKE_TEST_UNRESOLVED_REMOVAL_ENDING";

#[cfg(unix)]
pub(super) fn unresolved_removal_in_an_owned_helper(cancelled: bool) {
    let path = if cancelled { "cancelled" } else { "completed" };
    for ending in ["return", "unwind"] {
        let ended = crate::agent::proc::test_support::run_test_isolated(
            "runner::container::exec::tests::unresolved_removal_child",
            &[
                (UNRESOLVED_REMOVAL_PATH, std::ffi::OsStr::new(path)),
                (UNRESOLVED_REMOVAL_ENDING, std::ffi::OsStr::new(ending)),
            ],
            FIXTURE_CHILD_BOUND,
        );
        assert!(
            ended.status.is_some_and(|status| status.success())
                && ended.stdout.contains("1 passed")
                && ended
                    .stderr
                    .matches("collected retained mock reaper ")
                    .count()
                    == 1
                && ended
                    .stderr
                    .matches("collected isolated job-control guard ")
                    .count()
                    == 1
                && ended
                    .stderr
                    .matches("isolated helper has no direct children (ECHILD)")
                    .count()
                    == 1,
            "{path}/{ending}: the owned helper must prove the unresolved fate and collect its \
             retained reaper before succeeding: {ended}"
        );
        crate::workspace_manager::fixture::say(&format!("removal {path}/{ending}: {ended}"));
    }
}

#[cfg(unix)]
pub(super) fn unresolved_removal_child() {
    use crate::agent::proc::test_support::{
        IsolatedJobControl, RetainedMockReaper, assert_no_children_in_isolated_test,
    };

    let job_control = IsolatedJobControl::new();
    let path = std::env::var(UNRESOLVED_REMOVAL_PATH).expect("the parent names the removal path");
    let cancelled = match path.as_str() {
        "cancelled" => true,
        "completed" => false,
        _ => panic!("an unknown removal path: {path}"),
    };
    let ending =
        std::env::var(UNRESOLVED_REMOVAL_ENDING).expect("the parent names the helper ending");
    assert!(matches!(ending.as_str(), "return" | "unwind"), "{ending}");
    let fixture = Fixture::new(&format!("unresolved-removal-{path}-{ending}"), !cancelled);
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let job_control = job_control;
        let reaper = RetainedMockReaper::new(&fixture.private_root, INCARNATION_1);
        assert_unresolved_removal_fate(&fixture, cancelled);
        assert!(
            armed_for(&fixture.private_root, INCARNATION_1),
            "the runner's drop exercised the production retained-reaper backstop"
        );
        assert!(
            ending != "unwind",
            "deliberate unwind after retained reaper"
        );
        reaper.collect();
        job_control.collect();
    }));
    if ending == "unwind" {
        let payload = outcome.expect_err("the deliberate unwind exercised guard cleanup");
        assert_eq!(
            payload.downcast_ref::<&str>(),
            Some(&"deliberate unwind after retained reaper")
        );
    } else if let Err(payload) = outcome {
        std::panic::resume_unwind(payload);
    }
    assert_no_children_in_isolated_test();
}

#[cfg(unix)]
pub(super) const UNRESOLVED_PROCESS_CASE: &str = "UPSTROKE_TEST_UNRESOLVED_PROCESS_CASE";

#[cfg(unix)]
pub(super) const UNRESOLVED_PROCESS_ENDING: &str = "UPSTROKE_TEST_UNRESOLVED_PROCESS_ENDING";

#[cfg(unix)]
pub(super) fn unresolved_process_in_an_owned_helper(case: &str) {
    for ending in ["return", "unwind"] {
        let ended = crate::agent::proc::test_support::run_test_isolated(
            "runner::container::exec::tests::unresolved_process_child",
            &[
                (UNRESOLVED_PROCESS_CASE, std::ffi::OsStr::new(case)),
                (UNRESOLVED_PROCESS_ENDING, std::ffi::OsStr::new(ending)),
            ],
            FIXTURE_CHILD_BOUND,
        );
        assert!(
            ended.status.is_some_and(|status| status.success())
                && ended.stdout.contains("1 passed")
                && ended
                    .stderr
                    .matches("collected retained mock reaper ")
                    .count()
                    == 1
                && ended
                    .stderr
                    .matches("collected isolated job-control guard ")
                    .count()
                    == 1
                && ended
                    .stderr
                    .matches("isolated helper has no direct children (ECHILD)")
                    .count()
                    == 1,
            "{case}/{ending}: the owned helper must prove the fate and collect its retained \
             reaper before succeeding: {ended}"
        );
        crate::workspace_manager::fixture::say(&format!("{case}/{ending}: {ended}"));
    }
}

#[cfg(unix)]
pub(super) fn unresolved_process_child() {
    use crate::agent::proc::test_support::{
        IsolatedJobControl, RetainedMockReaper, assert_no_children_in_isolated_test,
    };

    let job_control = IsolatedJobControl::new();
    let case =
        std::env::var(UNRESOLVED_PROCESS_CASE).expect("the parent names the unresolved case");
    let ending =
        std::env::var(UNRESOLVED_PROCESS_ENDING).expect("the parent names the helper ending");
    assert!(
        matches!(
            case.as_str(),
            "start" | "observation" | "prestart-cleanup" | "volume-inspection"
        ),
        "{case}"
    );
    assert!(matches!(ending.as_str(), "return" | "unwind"), "{ending}");
    let fixture = Fixture::new(&format!("unresolved-{case}-{ending}"), false);
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let job_control = job_control;
        let reaper = RetainedMockReaper::new(&fixture.private_root, INCARNATION_1);
        match case.as_str() {
            "start" => assert_unresolved_start_fate(&fixture),
            "observation" => assert_unresolved_observation_fate(&fixture),
            "prestart-cleanup" => assert_unresolved_prestart_cleanup_fate(&fixture),
            "volume-inspection" => assert_unresolved_volume_inspection_fate(&fixture),
            _ => panic!("an unknown unresolved-process case: {case}"),
        }
        assert!(
            armed_for(&fixture.private_root, INCARNATION_1),
            "the runner's drop exercised the production retained-reaper backstop"
        );
        assert!(
            ending != "unwind",
            "deliberate unwind after retained reaper"
        );
        reaper.collect();
        job_control.collect();
    }));
    if ending == "unwind" {
        let payload = outcome.expect_err("the deliberate unwind exercised guard cleanup");
        assert_eq!(
            payload.downcast_ref::<&str>(),
            Some(&"deliberate unwind after retained reaper")
        );
    } else if let Err(payload) = outcome {
        std::panic::resume_unwind(payload);
    }
    assert_no_children_in_isolated_test();
}

pub(super) fn assert_unresolved_start_fate(fixture: &Fixture) {
    use crate::error::ProcessFate;

    fixture.runtime.leaves_its_start_unresolved();
    let request = gate_request(
        ShellKind::Sh.spec("exit 0"),
        fixture.task_a.clone(),
        Duration::from_secs(10),
        gate_id(0),
    );

    let error = fixture
        .runner()
        .run_blocking(&request)
        .expect_err("the start left a process unresolved");
    assert_eq!(error.fate, ProcessFate::Unresolved, "{error}");
    let message = error.to_string();
    assert!(
        message.contains(ProcessFate::Unresolved.describe()),
        "{message}"
    );
    let ops = fixture.trace.ops();
    assert!(
        ops.contains(&RuntimeOp::Start) && ops.contains(&RuntimeOp::Remove),
        "the start ran and the cancel removed the container: {ops:?}"
    );
    assert_eq!(
        fixture.runtime.fake().container_names(),
        Vec::<String>::new(),
        "the cancel completed"
    );
}

pub(super) fn assert_unresolved_observation_fate(fixture: &Fixture) {
    use crate::error::ProcessFate;

    fixture.runtime.leaves_its_observation_unresolved();
    let request = gate_request(
        ShellKind::Sh.spec("exit 0"),
        fixture.task_a.clone(),
        Duration::from_secs(10),
        gate_id(0),
    );

    let error = fixture
        .runner()
        .run_blocking(&request)
        .expect_err("the supervision's observation left a process unresolved");
    assert_eq!(error.fate, ProcessFate::Unresolved, "{error}");
    assert!(
        error
            .to_string()
            .contains(ProcessFate::Unresolved.describe()),
        "{error}"
    );
    let ops = fixture.trace.ops();
    assert!(
        ops.contains(&RuntimeOp::Start)
            && ops.contains(&RuntimeOp::Remove)
            && !ops.contains(&RuntimeOp::Collect),
        "the container started, nothing was collected, and the release removed it: {ops:?}"
    );
    assert_eq!(
        fixture.runtime.fake().container_names(),
        Vec::<String>::new(),
        "the release completed, and the invocation is still unresolved"
    );
}

pub(super) fn assert_unresolved_prestart_cleanup_fate(fixture: &Fixture) {
    let runner = fixture.runner();

    let (control, control_name) = agent_probe_named(0);
    fixture
        .runtime
        .fake()
        .substitute_reported_image_id(control_name.as_str(), OTHER_IMAGE_ID);
    let settled = run_admitted(fixture, &runner, &control, &control_name);
    assert_settled_and_released("a mismatch whose cleanup is clean", &settled);

    for (ordinal, case, primary) in [
        (
            1,
            "a reported image id that differs from the record",
            "reports image id",
        ),
        (2, "a create the runtime refuses", "armed failing"),
    ] {
        let (request, name) = agent_probe_named(ordinal);
        if ordinal == 1 {
            fixture
                .runtime
                .fake()
                .substitute_reported_image_id(name.as_str(), OTHER_IMAGE_ID);
        } else {
            fixture.runtime.fake().set_failing(RuntimeOp::Create);
        }
        fixture
            .runtime
            .fake()
            .leave_a_process_unresolved_at_removal(name.as_str());
        let end = run_admitted(fixture, &runner, &request, &name);
        assert_unresolved_and_held(case, &end);
        assert!(
            end.message.contains(primary) && end.message.contains("unresolved at its removal"),
            "{case}: the primary failure and the cleanup's own fact are both reported: {}",
            end.message
        );
        assert!(
            fixture.runtime.fake().container(name.as_str()).is_none(),
            "{case}: the cleanup removed what the runtime created; only a process is unknown"
        );
    }
    assert!(
        !fixture.trace.ops().contains(&RuntimeOp::Start),
        "no invocation here reached `docker start`: {:?}",
        fixture.trace.ops()
    );
}

pub(super) fn assert_unresolved_volume_inspection_fate(fixture: &Fixture) {
    let volume = "upstroke-creds-claude";
    let context = MountContext::bind_with(
        &fixture.repo,
        fixtures::plain_checkout(&fixture.repo.join(".git")),
        &fixture.private_root,
        &[],
    )
    .expect("the fixture binds a mount context");
    let selection = crate::config::RunnerSelection {
        kind: RunnerKind::Container,
        image: Some(IMAGE_REFERENCE.to_owned()),
        credential_volumes: recorded_volumes(&container_policy()),
        mounts: Vec::new(),
        from_config: true,
    };
    let resolved = crate::runner::container::resolve::resolve_container(
        &fixture.runtime,
        &selection,
        &context,
    )
    .expect("the run's preflight finds every recorded credential volume");
    assert_eq!(
        resolved.credential_volumes,
        container_policy().credential_volumes,
        "the premise: the initial resolution recorded the volumes the runner mounts"
    );
    let runner = fixture.runner();

    fixture.runtime.fake().remove_volume(volume);
    let (absent, absent_name) = agent_probe_named(0);
    let refused = run_admitted(fixture, &runner, &absent, &absent_name);
    assert_settled_and_released("an absent volume", &refused);
    assert!(
        refused
            .message
            .contains("is not present in the container runtime"),
        "{}",
        refused.message
    );
    fixture.runtime.fake().add_volume(volume);

    fixture.runtime.fake().set_failing(RuntimeOp::InspectVolume);
    let (failed, failed_name) = agent_probe_named(1);
    let failure = run_admitted(fixture, &runner, &failed, &failed_name);
    assert_settled_and_released("an inspection that failed", &failure);

    fixture.runtime.leaves_its_volume_inspections_unresolved();
    let (request, name) = agent_probe_named(2);
    let end = run_admitted(fixture, &runner, &request, &name);
    assert_unresolved_and_held("an unresolved inspection", &end);
    assert!(
        end.message
            .contains("could not be asked whether the credential volume")
            && end.message.contains(volume),
        "the contextual R20 refusal is kept beside the fate: {}",
        end.message
    );
    let ops = fixture.trace.ops();
    assert!(
        !ops.contains(&RuntimeOp::Create)
            && ops.contains(&RuntimeOp::Stop)
            && ops.contains(&RuntimeOp::Remove),
        "no container was ever created, and each cancel's stop and removal were asked: {ops:?}"
    );
    assert!(
        fixture.runtime.fake().container_names().is_empty(),
        "the runtime established the never-created container absent, which settles nothing \
         about the inspection's process"
    );
}

pub(super) fn output_beyond_the_bound_is_truncated_and_reported_as_limited() {
    for (tag, bytes, limited) in [("under", 8_usize, false), ("over", 40_usize, true)] {
        let fixture = Fixture::new(&format!("bound-{tag}"), true);
        fixture.runtime.scripts(ContainerExecution {
            exit_code: Some(0),
            stdout: vec![b'x'; bytes],
            stderr: Vec::new(),
            output_limited: false,
        });
        let runner = fixture.runner().with_output_limit(16);
        let request = gate_request(
            ShellKind::Sh.spec("yes"),
            fixture.task_a.clone(),
            Duration::from_secs(10),
            gate_id(0),
        );
        let output = runner.run_blocking(&request).expect("runs");
        assert_eq!(output.output_limited, limited, "{tag}");
        assert_eq!(output.stdout.len(), bytes.min(16), "{tag}");
        assert_eq!(output.code, Some(0), "{tag}: the exit status is held fixed");

        let probe = host::run_shell_probe(
            &fixture.runner().with_output_limit(16),
            ShellKind::Sh,
            fixture.task_a.clone(),
            shell_probe_id(),
        );
        if limited {
            let refusal = probe.expect_err("a shell that printed too much is refused");
            assert!(
                refusal.to_string().contains("bounded output allowance"),
                "{refusal}"
            );
        } else {
            probe.expect("and an ordinary one is not");
        }
    }
}

pub(super) fn a_launch_that_fails_after_a_cancellation_reports_the_cancellation() {
    let fixture = Fixture::new("cancel-failed-start", false);
    fixture.runtime.fake().set_failing(RuntimeOp::Start);
    let runner = fixture.runner();
    let request = worker_request(
        ShellKind::Sh
            .spec("cat")
            .stdin(prompt("cancelled-start", 4 * 1024)),
        fixture.task_a.clone(),
        AgentId::new("claude-code"),
        Duration::from_secs(600),
        worker_id(0),
    );
    let cancellation = crate::runner::Cancellation::new();
    let mut observer = CancelAfter {
        inner: RecordingHooks::new(fixture.trace.clone()),
        cancellation: cancellation.clone(),
        at: crate::topology::effects::EffectSiteId::Container(ContainerSite::Create),
    };

    let error = runner
        .run_blocking_with(
            &request,
            RunnerCall::new(cancellation).observed_in_container_by(&mut observer),
        )
        .expect_err("a start that fails reports an error");
    assert!(
        error.is_cancelled(),
        "a launch that fails once a cancellation is requested reports the cancellation: {error}"
    );
    assert_eq!(
        error.fate,
        ProcessFate::Gone,
        "with the fate the reclaim established: {error}"
    );
    assert!(fixture.runtime.fake().container_names().is_empty());
    assert!(
        list_intents(&fixture.private_root)
            .expect("scan")
            .is_empty()
    );
}

pub(super) fn a_container_call_cancelled_before_it_starts_writes_no_intent() {
    let fixture = Fixture::new("cancel-before", true);
    let runner = fixture.runner();
    let request = worker_request(
        ShellKind::Sh.spec("exit 0"),
        fixture.task_a.clone(),
        AgentId::new("claude-code"),
        Duration::from_secs(60),
        worker_id(1),
    );
    let cancellation = crate::runner::Cancellation::new();
    cancellation.cancel();
    let error = runner
        .run_blocking_with(&request, RunnerCall::new(cancellation))
        .expect_err("a cancelled call reports an error");
    assert!(error.is_cancelled(), "{error}");
    assert_eq!(error.fate, ProcessFate::NeverStarted, "{error}");
    assert!(
        fixture.trace.rendered().is_empty(),
        "nothing was reached: {:#?}",
        fixture.trace.rendered()
    );
    assert!(fixture.runtime.fake().container_names().is_empty());
    assert!(
        list_intents(&fixture.private_root)
            .expect("scan")
            .is_empty()
    );
}

pub(super) fn a_call_that_holds_input_open_is_refused_before_any_container_question() {
    let fixture = Fixture::new("hold-input", true);
    let runner = fixture.runner();
    let request = worker_request(
        ShellKind::Sh.spec("exit 0"),
        fixture.task_a.clone(),
        AgentId::new("claude-code"),
        Duration::from_secs(60),
        worker_id(1),
    );
    let error = runner
        .run_blocking_with(
            &request,
            RunnerCall::new(crate::runner::Cancellation::new()).holding_input_until(b"QX7"),
        )
        .expect_err("a call that holds input open is refused");
    assert!(!error.is_cancelled(), "{error}");
    assert_eq!(error.fate, ProcessFate::NeverStarted, "{error}");
    assert!(
        fixture.trace.rendered().is_empty(),
        "nothing was reached: {:#?}",
        fixture.trace.rendered()
    );
    assert!(fixture.runtime.fake().container_names().is_empty());
    assert!(
        list_intents(&fixture.private_root)
            .expect("scan")
            .is_empty()
    );
}

pub(super) fn review_timeouts_obey_the_platform_deadline_range() {
    let tree = repo::scratch("review-deadline-helper");
    let executable = std::env::current_exe().expect("the test binary");
    let command = crate::runner::CommandSpec::new(
        executable
            .to_str()
            .expect("the test binary has a UTF-8 path"),
    )
    .arg("runner::container::exec::tests::review_deadline_child")
    .arg("--exact")
    .arg("--ignored")
    .arg("--nocapture")
    .arg("--test-threads=1");
    let request = gate_request(
        command,
        tree.path().to_path_buf(),
        Duration::from_secs(120),
        gate_id(0),
    );
    let output = host::HostRunner::new()
        .run_blocking(&request)
        .expect("supervise the review deadline helper");
    assert!(
        !output.timed_out,
        "the review deadline helper exceeded its bound: {output:?}"
    );
    assert_eq!(output.code, Some(0), "{output:?}");
    assert!(
        output.stdout.contains("1 passed"),
        "the helper ran its assertions: {output:?}"
    );
}

/// A child that ends at once, for the focused ownership check of
/// [`RunningTestChild`]'s cleanup.
#[cfg(target_os = "linux")]
pub(super) fn a_child_that_ends_at_once() {}

/// [`RunningTestChild`] fails closed: with its child's status already taken by
/// another waiter, ending the handle signals nothing -- its own `try_wait`
/// answers `ECHILD`, so the group it would have signalled is not known to be
/// its own -- records that collection is not established, and answers `None`,
/// which the harnesses in `exec/tests.rs` (`lease_kill_harness_child`,
/// `handoff_harness_child`, and `running_test_child_ownership_harness_child`)
/// report as no collection.
#[cfg(target_os = "linux")]
pub(super) fn a_running_test_child_whose_status_another_waiter_took_is_neither_signalled_nor_credited()
 {
    let tree = repo::scratch("running-test-child-ownership");
    let ended = crate::agent::proc::test_support::run_test_isolated(
        "runner::container::exec::tests::running_test_child_ownership_harness_child",
        &[(LEASE_KILL_ROOT, tree.path().as_os_str())],
        Duration::from_secs(120),
    );
    assert!(
        ended.status.is_some_and(|status| status.success()) && ended.stdout.contains("1 passed"),
        "the isolated harness ended: {ended}"
    );
    let said = format!("{}{}", ended.stdout, ended.stderr);
    for line in [
        "running test child collection: not established for ",
        "its own wait failed before any signal",
        "a handle whose child another waiter collected credited nothing: true",
    ] {
        assert!(said.contains(line), "missing `{line}`: {ended}");
    }
}
