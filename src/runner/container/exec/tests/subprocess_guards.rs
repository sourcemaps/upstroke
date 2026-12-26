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
#[cfg(target_os = "linux")]
use super::proc_children::children_of;
#[cfg(target_os = "linux")]
use super::proc_stat::{Identified, Observed, helper_reaper_candidates, pids_at, stat_of};
#[cfg(target_os = "linux")]
use super::pure_builders::IMAGE_ID;
#[cfg(unix)]
use super::pure_builders::armed_for;
use super::pure_builders::{
    CancelAfter, IMAGE_REFERENCE, OTHER_IMAGE_ID, assert_settled_and_released,
    assert_unresolved_and_held, container_policy, prompt, shell_probe_id, worker_id,
};
use super::{Fixture, agent_probe_named, run_admitted};
#[cfg(target_os = "linux")]
use super::{
    LEASE_KILL_ACK, LEASE_KILL_BACKSTOPS, LEASE_KILL_CASE, Layout, OwnedCollection,
    OwnedDescendants, observed,
};
use crate::error::ProcessFate;
use crate::gates::ShellKind;
use crate::runner::container::resolve::{MountContext, fixtures};
use crate::runner::container::runtime::{ContainerExecution, RuntimeOp};
use crate::runner::container::view::fixtures as repo;
use crate::runner::container::{RecordingHooks, list_intents};
use crate::runner::{AgentId, Runner as _, RunnerCall, gate_request, host, worker_request};
use crate::topology::effects::ContainerSite;
use crate::topology::events::RunnerKind;
#[cfg(target_os = "linux")]
use std::path::PathBuf;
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
    let path = crate::util::test_ambient::env_var(UNRESOLVED_REMOVAL_PATH)
        .expect("the parent names the removal path");
    let cancelled = match path.as_str() {
        "cancelled" => true,
        "completed" => false,
        _ => panic!("an unknown removal path: {path}"),
    };
    let ending = crate::util::test_ambient::env_var(UNRESOLVED_REMOVAL_ENDING)
        .expect("the parent names the helper ending");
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
    let case = crate::util::test_ambient::env_var(UNRESOLVED_PROCESS_CASE)
        .expect("the parent names the unresolved case");
    let ending = crate::util::test_ambient::env_var(UNRESOLVED_PROCESS_ENDING)
        .expect("the parent names the helper ending");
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

pub(super) fn assert_review_deadline_cases(timeout: Duration) {
    use crate::runner::invocation::AttemptRole;
    use crate::runner::{InvocationId, review_request};
    use crate::topology::events::{AttemptNumber, GenerationId};
    use crate::topology::registry::TaskKey;

    assert_eq!(
        timeout,
        Duration::from_secs(9_223_372_036_854_775_807),
        "the premise: both readers accept the configured timeout"
    );

    for (case, timeout, representable) in [
        (
            "configured",
            timeout,
            crate::util::test_ambient::instant_now()
                .checked_add(timeout)
                .is_some(),
        ),
        ("representable", Duration::from_secs(60), true),
        ("unrepresentable", Duration::MAX, false),
    ] {
        assert_eq!(
            crate::util::test_ambient::instant_now()
                .checked_add(timeout)
                .is_some(),
            representable,
            "{case}: the platform holds the intended deadline premise"
        );
        let fixture = Fixture::new(&format!("review-deadline-{case}"), true);
        let request = review_request(
            ShellKind::Sh.spec("exit 0"),
            fixture.task_a.clone(),
            AgentId::new("claude-code"),
            timeout,
            InvocationId::attempt(
                TaskKey(0),
                GenerationId(0),
                AttemptNumber(1),
                AttemptRole::ReviewPass(0),
                0,
            ),
        );
        let runner = fixture.runner().with_poll(Duration::from_millis(10));
        let Ok(ran) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            runner.run_blocking(&request)
        })) else {
            panic!("{case}: the runner unwound on a review timeout");
        };
        if representable {
            let output = ran.expect("a representable review deadline permits the invocation");
            assert_eq!(output.code, Some(0), "{case}: {output:?}");
            assert!(!output.timed_out, "{case}: {output:?}");
            let trace = fixture.trace.rendered();
            for operation in ["rt:start:", "rt:collect:", "rt:remove:"] {
                assert!(
                    trace.iter().any(|entry| entry.starts_with(operation)),
                    "{case}: {trace:?}"
                );
            }
        } else {
            let error =
                ran.expect_err("an invocation whose deadline no instant can hold is refused");
            assert_eq!(error.fate, ProcessFate::NeverStarted, "{case}: {error}");
            assert!(!error.is_cancelled(), "{case}: {error}");
            assert!(
                error
                    .to_string()
                    .contains(&format!("{} s", timeout.as_secs())),
                "{case}: the refusal names the timeout: {error}"
            );
            assert_eq!(
                fixture.trace.rendered(),
                Vec::<String>::new(),
                "{case}: nothing was asked of the funnel or the runtime"
            );
        }
        assert!(
            list_intents(&fixture.private_root)
                .expect("the container namespace reads")
                .is_empty(),
            "{case}: no intent remains"
        );
        assert!(
            fixture.runtime.fake().container_names().is_empty(),
            "{case}: no container remains"
        );
    }
}

/// How long each Unix reaper of the killed coordinator takes over its
/// settlement after it has ended its group (the reaper's own test-build delay,
/// `UPSTROKE_TEST_CLEANUP_DELAY_MS`): the window in which the contender must
/// find admission refused while the killed coordinator's reapers are still
/// settling.
#[cfg(target_os = "linux")]
const LEASE_KILL_SETTLEMENT_DELAY_MS: &str = "3000";

/// The `docker` on the killed coordinator's `PATH`. It pauses at an
/// acknowledged boundary of one bounded runtime question of the worker's
/// invocation -- the synchronous `docker create` (`worker-create`); the
/// attached client's `docker start --attach`, on the thread the attached start
/// spawns (`attached-start`); the credential volume's `docker volume inspect`,
/// which `create_container` asks before any create and so before any
/// container name exists (`credential-volume`); or the `docker stop` of the
/// cancellation that follows a create refused before it was asked
/// (`pre-create-cancel`, whose volume inspection the stub will not answer) --
/// by writing its pid to the acknowledgement path (a temporary name, then
/// `mv`) and becoming a long `sleep`. Otherwise `container inspect` answers the
/// recorded image id, `ps` answers `created` for the observed name and nothing
/// for a backstop's label listing, and every other verb succeeds with nothing
/// to say.
#[cfg(target_os = "linux")]
pub(super) fn lease_kill_stub(case: &str) -> String {
    let pause = "printf '%s' \"$$\" > \"$UPSTROKE_TEST_LEASE_KILL_ACK.tmp\" && \
                 mv \"$UPSTROKE_TEST_LEASE_KILL_ACK.tmp\" \"$UPSTROKE_TEST_LEASE_KILL_ACK\" && \
                 exec sleep 600";
    let unanswered = "printf '%s\\n' 'Error response from daemon: the lease-kill stub does not \
                      answer this question' >&2; exit 1";
    let (volume, create, start, stop) = match case {
        "worker-create" => ("exit 0", pause, "exit 0", "exit 0"),
        "attached-start" => ("exit 0", "exit 0", pause, "exit 0"),
        "credential-volume" => (pause, "exit 0", "exit 0", "exit 0"),
        "pre-create-cancel" => (unanswered, "exit 0", "exit 0", pause),
        other => panic!("unknown lease-kill case `{other}`"),
    };
    format!(
        "#!/bin/sh\n\
         case \"$1\" in\n\
         volume) {volume} ;;\n\
         create) {create} ;;\n\
         start) {start} ;;\n\
         stop) {stop} ;;\n\
         container) printf '%s\\n' '{IMAGE_ID}' ;;\n\
         ps) for argument in \"$@\"; do case \"$argument\" in name=*) printf '%s\\037created\\n' \"${{argument#name=}}\" ;; esac; done ;;\n\
         *) exit 0 ;;\n\
         esac\n"
    )
}

/// The owned, bounded harness of the lease-kill guards.
///
/// It adopts every process the coordinator will leave ([`OwnedDescendants`],
/// ended at the drop of [`OwnedCollection`]) and has the kernel confirm it has
/// no child of its own; starts the coordinator over the fixture its parent
/// built, with the stub `docker` first on its `PATH`; and waits for the paused
/// helper's acknowledgement and the backstop reports. While the coordinator is
/// alive it identifies, through the coordinator's children lists, the covered
/// processes: the paused helper, the command reaper that registered the
/// helper's process group (the parent of the group's anchor), and the
/// container-label backstop, which lists its labels at its coordinator's death and,
/// finding nothing, ends having taken nothing. Then it kills the coordinator and
/// collects it, and asks for the run's admission -- the exclusive cleanup probe of
/// `RunLock::acquire` -- and for a different run's admission to the worktree --
/// `WorktreeLock`'s scan of every run's cleanup hold -- requiring both refused
/// while the helper's reaper is live, owing its settlement, both before and
/// after the ask; asks again until admitted, requiring every covered
/// process's ending established by then by an owned fact; and lets every
/// process the coordinator left end on its own and collects it, to the kernel's
/// own account that none remains. Every wait has its own deadline inside the
/// parent's isolation bound.
#[cfg(target_os = "linux")]
pub(super) fn lease_kill_harness_child() {
    use crate::agent::proc::test_support::RunningTestChild;
    use std::ffi::OsStr;

    let case =
        crate::util::test_ambient::env_var(LEASE_KILL_CASE).expect("the parent names the case");
    let root = PathBuf::from(
        crate::util::test_ambient::env_var_os(LEASE_KILL_ROOT)
            .expect("the parent names the fixture"),
    );
    let Layout {
        repo, paths: run, ..
    } = Layout::of(&root);
    let public = run.public;
    let git_dir = repo.join(".git");
    let bin = root.join("bin");
    let ack = root.join("paused-helper.pid");
    let backstops = root.join("backstops.pid");
    let inherited = crate::util::test_ambient::env_var_os("PATH").unwrap_or_default();
    let path =
        std::env::join_paths(std::iter::once(bin.clone()).chain(std::env::split_paths(&inherited)))
            .expect("a PATH with the stub first");
    let (out, err) = (
        root.join("coordinator.stdout"),
        root.join("coordinator.stderr"),
    );
    let mut owned = OwnedCollection {
        owned: OwnedDescendants::adopt(),
    };
    assert!(
        owned.owned.has_no_child(),
        "{case}: before its coordinator starts this harness has no child of its own: {:?}",
        owned.owned.errors
    );
    let mut coordinator = RunningTestChild::start(
        "runner::container::exec::tests::lease_kill_coordinator_child",
        &[
            ("PATH", path.as_os_str()),
            (LEASE_KILL_CASE, OsStr::new(&case)),
            (LEASE_KILL_ROOT, root.as_os_str()),
            (LEASE_KILL_ACK, ack.as_os_str()),
            (LEASE_KILL_BACKSTOPS, backstops.as_os_str()),
            (
                "UPSTROKE_TEST_CLEANUP_DELAY_MS",
                OsStr::new(LEASE_KILL_SETTLEMENT_DELAY_MS),
            ),
        ],
        &out,
        &err,
    );
    let told = || {
        format!(
            "stdout:\n{}\nstderr:\n{}",
            std::fs::read_to_string(&out).unwrap_or_default(),
            std::fs::read_to_string(&err).unwrap_or_default()
        )
    };
    let paused_by = crate::util::test_ambient::instant_now() + Duration::from_secs(60);
    let (helper, backstop_pids) = loop {
        if let (Some(helper), Some(armed)) = (pids_at(&ack), pids_at(&backstops)) {
            if let Some(helper) = helper.first() {
                break (*helper, armed);
            }
        }
        if let Some(status) = coordinator.exited() {
            panic!(
                "{case}: the coordinator ended ({status:?}) before its helper paused: {}",
                told()
            );
        }
        assert!(
            crate::util::test_ambient::instant_now() < paused_by,
            "{case}: the helper never acknowledged its pause, or the backstops were not reported: \
             {}",
            told()
        );
        crate::workspace_manager::fixture::rest(Duration::from_millis(10));
    };

    // The covered processes, identified while the coordinator still lives.
    let coordinator_pid = coordinator
        .pid()
        .expect("the coordinator's pid")
        .to_string();
    let forks = children_of(&coordinator_pid).expect("the coordinator's children lists");
    let helper_id = stat_of(helper).expect("the paused helper's identity").id;
    assert!(
        forks.contains(&helper),
        "{case}: the paused helper is the coordinator's child"
    );
    // The helper's reaper: the one child of the coordinator, neither the helper
    // nor in its group, whose own child anchors the helper's group, found alike
    // by a second scan. None or several is refused, never resolved by the order
    // of a scan.
    let candidates = helper_reaper_candidates(helper, &forks);
    let [(helper_reaper, anchor)] = candidates.as_slice() else {
        panic!(
            "{case}: not exactly one child of the coordinator other than the paused helper \
             {helper}, and outside its group, anchors the helper's group: {candidates:?} among \
             {forks:?}"
        );
    };
    let rescanned = helper_reaper_candidates(
        helper,
        &children_of(&coordinator_pid).expect("the coordinator's children lists"),
    );
    assert_eq!(
        rescanned, candidates,
        "{case}: a second scan did not find the same reaper and anchor of the paused helper"
    );
    crate::workspace_manager::fixture::say(&format!(
        "{case}: the paused helper {} ({}) is anchored by {} ({}), a child of its reaper {} ({})",
        helper_id.pid,
        helper_id.comm,
        anchor.pid,
        anchor.comm,
        helper_reaper.pid,
        helper_reaper.comm
    ));
    let helper_reaper = helper_reaper.clone();
    for pid in &backstop_pids {
        assert!(
            forks.contains(pid),
            "{case}: the backstop {pid} is the coordinator's child"
        );
    }
    let backstop_ids: Vec<Identified> = backstop_pids
        .iter()
        .map(|pid| stat_of(*pid).expect("the backstop's identity").id)
        .collect();
    let covered: Vec<Identified> = std::iter::once(helper_id.clone())
        .chain(std::iter::once(helper_reaper.clone()))
        .chain(backstop_ids.iter().cloned())
        .collect();

    assert!(
        coordinator.kill_and_collect().is_some(),
        "{case}: the coordinator was killed and collected"
    );
    let before = observed(&helper_reaper, &owned.owned);
    let refused = crate::rundir::RunLock::acquire(&public).err();
    let refused_worktree = crate::rundir::WorktreeLock::acquire_in(&repo, &git_dir).err();
    let after = observed(&helper_reaper, &owned.owned);
    let owing = before == Observed::Live && after == Observed::Live;
    crate::workspace_manager::fixture::say(&format!(
        "{case}: admission refused while the paused helper's reaper still owed its settlement: \
         {} (reaper {} before the ask {before:?}, after it {after:?}; the run refused {}; a \
         different run's worktree admission refused {})",
        owing && refused.is_some() && refused_worktree.is_some(),
        helper_reaper.pid,
        refused.is_some(),
        refused_worktree.is_some()
    ));
    assert!(
        owing && refused.is_some() && refused_worktree.is_some(),
        "{case}: with the killed coordinator's helper reaper still settling, the run's admission \
         and a different run's worktree admission refused (before {before:?}, after {after:?}, \
         refusals {refused:?} and {refused_worktree:?})"
    );

    let admitted_by = crate::util::test_ambient::instant_now() + Duration::from_secs(60);
    let admitted = loop {
        let _ = owned.owned.collect_ended();
        let admitted =
            crate::rundir::WorktreeLock::acquire_in(&repo, &git_dir).and_then(|worktree| {
                crate::rundir::RunLock::acquire(&public).map(|run| (worktree, run))
            });
        match admitted {
            Ok(locks) => break locks,
            Err(error) => {
                assert!(
                    crate::util::test_ambient::instant_now() < admitted_by,
                    "{case}: admission never came once the settlement ended: {error}"
                );
                crate::workspace_manager::fixture::rest(Duration::from_millis(20));
            }
        }
    };
    let at_admission: Vec<(libc::pid_t, String, Observed)> = covered
        .iter()
        .map(|who| (who.pid, who.comm.clone(), observed(who, &owned.owned)))
        .collect();
    drop(admitted);
    // Linux `do_exit()` runs `exit_mm()` (`vsize == 0`) and `exit_files()`
    // (closing the reaper's `cleanup.lock` descriptor and releasing its `flock`)
    // strictly before `exit_notify()` marks the task `'Z'`. A covered process
    // whose `flock` release just admitted the contender can therefore read as
    // `Observed::Exiting` until `exit_notify()` completes; `settle_naturally_within`
    // immediately below collects it with zero signals sent and verifies its
    // identity was collected here.
    let not_ended: Vec<&(libc::pid_t, String, Observed)> = at_admission
        .iter()
        .filter(|(_, _, observed)| !matches!(observed, Observed::Ended(_) | Observed::Exiting(_)))
        .collect();
    crate::workspace_manager::fixture::say(&format!(
        "{case}: admitted only after every covered helper, reaper and backstop had ended: {} \
         (at admission {at_admission:?})",
        not_ended.is_empty()
    ));
    assert!(
        not_ended.is_empty(),
        "{case}: at admission a covered process was live, or its ending was not established: \
         {not_ended:?}"
    );

    let settled = owned.owned.settle_naturally_within(Duration::from_secs(30));
    let remaining: Vec<String> = owned
        .owned
        .own_children()
        .unwrap_or_default()
        .into_iter()
        .map(|pid| {
            stat_of(pid).map_or_else(
                |error| format!("{pid}: {error}"),
                |stat| {
                    format!(
                        "{pid} {} {} pgrp {}",
                        stat.id.comm, stat.state, stat.id.pgrp
                    )
                },
            )
        })
        .collect();
    crate::workspace_manager::fixture::say(&format!(
        "{case}: every process the killed coordinator left ended on its own and was collected \
         here: {settled} ({} collected; remaining {remaining:?}; errors {:?})",
        owned.owned.collected.len(),
        owned.owned.errors
    ));
    assert!(
        settled,
        "{case}: after admission every process the killed coordinator left ended on its own and \
         this harness collected it, to the kernel's own account (remaining {remaining:?})"
    );
    let uncollected: Vec<&Identified> = covered
        .iter()
        .filter(|who| {
            !owned
                .owned
                .collected
                .iter()
                .any(|(collected, _)| collected.pid == who.pid && collected.start == who.start)
        })
        .collect();
    assert!(
        uncollected.is_empty(),
        "{case}: after natural settlement every covered process was collected here with its \
         identity (uncollected {uncollected:?})"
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
