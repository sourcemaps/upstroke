#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;
#[cfg(unix)]
use crate::topology::effects::{HookPhase, ProcessSite};

#[derive(Debug, Default)]
struct Witness {
    children: Vec<u32>,
    points: Vec<SubEffectPoint>,
    threads: Vec<std::thread::ThreadId>,
}

impl SpawnHooks for Witness {
    fn point(&mut self, point: SubEffectPoint) -> Injection {
        self.points.push(point);
        Injection::Proceed
    }

    fn child_created(&mut self, pid: u32) {
        self.children.push(pid);
        self.threads.push(std::thread::current().id());
    }
}

pub(super) fn scratch_tree(tag: &str) -> crate::rundir::scratch_tree::ScratchTree {
    let parent = std::env::temp_dir();
    match crate::rundir::scratch_tree::acquire(&parent, tag) {
        Ok(tree) => tree,
        Err(refusal) => panic!(
            "a scratch tree for `{tag}` under {}: {refusal:?}",
            parent.display()
        ),
    }
}

pub(super) fn wait_for_file(path: &Path, within: Duration) -> bool {
    let deadline = std::time::Instant::now() + within;
    while !path.exists() {
        if std::time::Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    true
}

#[test]
fn the_blocking_adapter_supervises_the_process_on_the_calling_thread() {
    let runner = HostRunner::new();
    let request = crate::runner::gate_request(
        native().spec("exit 0"),
        std::env::temp_dir(),
        Duration::from_secs(60),
        gate_invocation(),
    );
    let mut seen = Witness::default();
    let output = runner
        .run_blocking_with(&request, RunnerCall::default().observed_by(&mut seen))
        .expect("the gate runs");
    assert_eq!(output.code, Some(0), "{output:?}");
    assert_eq!(
        seen.threads,
        vec![std::thread::current().id()],
        "the child was created from the thread that called the adapter"
    );
    assert!(
        !seen.points.is_empty(),
        "the call's own observer saw the spawn's containment points"
    );
}

#[test]
fn a_call_cancelled_before_it_starts_spawns_nothing() {
    let runner = HostRunner::new();
    let request = crate::runner::gate_request(
        native().spec("exit 0"),
        std::env::temp_dir(),
        Duration::from_secs(60),
        gate_invocation(),
    );
    let cancellation = crate::runner::Cancellation::new();
    cancellation.cancel();
    let resolutions = program_resolutions();
    let mut seen = Witness::default();
    let error = runner
        .run_blocking_with(
            &request,
            RunnerCall::new(cancellation).observed_by(&mut seen),
        )
        .expect_err("a cancelled call reports an error");
    assert!(error.is_cancelled(), "{error}");
    assert_eq!(error.fate, ProcessFate::NeverStarted, "{error}");
    assert!(
        seen.children.is_empty() && seen.points.is_empty(),
        "nothing was spawned: {seen:?}"
    );
    assert_eq!(
        program_resolutions(),
        resolutions,
        "the call was refused before its program was even resolved"
    );
}

// The held-input helper of `agent::proc`'s tests, run as this test executable:
// it reads its input to the end and exits 0, so only input held open keeps it
// running until a timeout ends it. It never prints the marker these tests hold
// its input for.
fn held_input_helper_command() -> CommandSpec {
    CommandSpec {
        program: this_test_binary(),
        args: vec![
            "held_input_helper".to_owned(),
            "--ignored".to_owned(),
            "--nocapture".to_owned(),
        ],
        env: vec![("UPSTROKE_HELD_INPUT".to_owned(), "eof".to_owned())],
        stdin: b"request\n".to_vec(),
        settings_file: None,
    }
}

#[test]
fn the_host_runner_hands_the_calls_marker_to_the_funnel() {
    let runner = HostRunner::new();
    let unheld = crate::runner::gate_request(
        held_input_helper_command(),
        std::env::temp_dir(),
        Duration::from_secs(60),
        gate_invocation(),
    );
    let output = runner
        .run_blocking_with(&unheld, RunnerCall::default())
        .expect("the helper runs with no marker");
    assert!(
        !output.timed_out && output.code == Some(0),
        "with no marker the helper's input closes, so it reads to the end and exits 0 on \
         its own: {output:?}"
    );

    let request = crate::runner::gate_request(
        held_input_helper_command(),
        std::env::temp_dir(),
        Duration::from_secs(2),
        gate_invocation(),
    );
    let output = runner
        .run_blocking_with(
            &request,
            RunnerCall::default().holding_input_until(b"QX7-HELD-ANSWER"),
        )
        .expect("the held helper is supervised to its timeout");
    assert!(
        output.timed_out,
        "the call's marker never appears on the helper's output, so the funnel holds its \
         input open until the timeout ends it; it ended on its own: {output:?}"
    );
}

#[test]
fn an_empty_marker_or_one_holding_a_line_feed_is_refused_before_any_process() {
    let runner = HostRunner::new();
    let request = crate::runner::gate_request(
        held_input_helper_command(),
        std::env::temp_dir(),
        Duration::from_secs(2),
        gate_invocation(),
    );
    for marker in [b"".as_slice(), b"QX7\nEND".as_slice()] {
        let mut seen = Witness::default();
        let error = runner
            .run_blocking_with(
                &request,
                RunnerCall::default()
                    .holding_input_until(marker)
                    .observed_by(&mut seen),
            )
            .expect_err("a marker the funnel cannot watch for is refused");
        assert!(!error.is_cancelled(), "{marker:?}: {error}");
        assert_eq!(error.fate, ProcessFate::NeverStarted, "{marker:?}: {error}");
        assert!(
            error.to_string().contains("input marker"),
            "{marker:?}: the funnel's marker rule refused the call: {error}"
        );
        assert!(
            seen.children.is_empty() && seen.points.is_empty(),
            "{marker:?}: nothing was spawned: {seen:?}"
        );
    }
}

#[test]
fn cancelling_a_running_invocation_terminates_it_and_reports_it_cancelled() {
    let tree = scratch_tree("cancel-running");
    let dir = tree.path().to_path_buf();
    let ready = dir.join("ready");
    let script = if cfg!(windows) {
        "echo ready> \"%UPSTROKE_READY%\" & ping -n 300 127.0.0.1 > NUL"
    } else {
        ": > \"$UPSTROKE_READY\"; sleep 300"
    };
    let mut command = native().spec(script);
    command.env.push((
        "UPSTROKE_READY".to_owned(),
        ready.to_string_lossy().into_owned(),
    ));
    let request = crate::runner::gate_request(
        command,
        dir.clone(),
        Duration::from_secs(600),
        gate_invocation(),
    );
    let runner = HostRunner::new();
    let cancellation = crate::runner::Cancellation::new();
    let mut seen = Witness::default();
    let (outcome, after_cancel) = std::thread::scope(|scope| {
        let driver = scope.spawn(|| {
            runner.run_blocking_with(
                &request,
                RunnerCall::new(cancellation.clone()).observed_by(&mut seen),
            )
        });
        let started = wait_for_file(&ready, Duration::from_secs(60));
        let cancelled_at = std::time::Instant::now();
        cancellation.cancel();
        let outcome = driver.join().expect("the driving thread");
        assert!(started, "the child never announced itself");
        (outcome, cancelled_at.elapsed())
    });
    let error = outcome.expect_err("a cancelled invocation reports an error, not an output");
    assert!(error.is_cancelled(), "{error}");
    assert_eq!(
        error.fate,
        ProcessFate::Gone,
        "the Runner terminated the process before it reported: {error}"
    );
    assert_eq!(error.invocation, request.invocation);
    assert_eq!(seen.children.len(), 1, "{seen:?}");
    assert!(
        after_cancel < Duration::from_secs(60),
        "the cancellation took {after_cancel:?} to end a child that would have run 300 seconds"
    );
}

/// Sends the stop once the child has ended by itself, before its supervisor has looked at it.
#[cfg(unix)]
#[derive(Default)]
struct StopAfterTheEnd(Option<u32>);

#[cfg(unix)]
impl SpawnHooks for StopAfterTheEnd {
    fn point(&mut self, _point: SubEffectPoint) -> Injection {
        Injection::Proceed
    }

    fn child_created(&mut self, pid: u32) {
        self.0 = Some(pid);
    }

    fn phase(&mut self, _site: ProcessSite, phase: HookPhase) -> Injection {
        if let (HookPhase::After, Some(pid)) = (phase, self.0) {
            proc::stop::alone::await_end(pid);
            proc::stop::alone::signal();
        }
        Injection::Proceed
    }
}

#[cfg(unix)]
#[test]
fn a_host_result_that_exited_before_the_signal_keeps_its_output() {
    proc::stop::alone::run(
        "runner::host::tests::cancellation_and_concurrency::a_host_call_before_a_signal",
        &["exited"],
    );
}

#[cfg(unix)]
#[test]
#[ignore = "subprocess helper"]
fn a_host_call_before_a_signal() {
    if proc::stop::alone::case().is_none() {
        return;
    }
    let request = crate::runner::gate_request(
        native().spec("echo reply"),
        std::env::temp_dir(),
        Duration::from_secs(60),
        gate_invocation(),
    );
    let mut stopping = StopAfterTheEnd::default();
    let output = HostRunner::new()
        .run_blocking_with(&request, RunnerCall::default().observed_by(&mut stopping))
        .expect("a process that ended before the signal has a result");
    assert!(proc::stop::requested());
    assert_eq!((output.code, output.stdout.trim()), (Some(0), "reply"));
}

pub(super) const RENDEZVOUS_OWN: &str = "UPSTROKE_RENDEZVOUS_OWN";

pub(super) const RENDEZVOUS_PEER: &str = "UPSTROKE_RENDEZVOUS_PEER";

pub(super) const RENDEZVOUS_WITHIN_MS: &str = "UPSTROKE_RENDEZVOUS_WITHIN_MS";

fn rendezvous_request(
    dir: &Path,
    own: &Path,
    peer: &Path,
    ordinal: u32,
    within: Option<Duration>,
) -> RunnerRequest {
    let mut env = vec![
        (
            RENDEZVOUS_OWN.to_owned(),
            own.to_string_lossy().into_owned(),
        ),
        (
            RENDEZVOUS_PEER.to_owned(),
            peer.to_string_lossy().into_owned(),
        ),
    ];
    if let Some(within) = within {
        env.push((
            RENDEZVOUS_WITHIN_MS.to_owned(),
            within.as_millis().to_string(),
        ));
    }
    crate::runner::gate_request(
        CommandSpec {
            program: this_test_binary(),
            args: vec![
                "rendezvous_helper".to_owned(),
                "--ignored".to_owned(),
                "--nocapture".to_owned(),
            ],
            env,
            stdin: Vec::new(),
            settings_file: None,
        },
        dir.to_path_buf(),
        Duration::from_secs(180),
        InvocationId::attempt(
            TaskKey(0),
            GenerationId(0),
            AttemptNumber(1),
            AttemptRole::Gate(ordinal),
            0,
        ),
    )
}

fn reported_pid(output: &ProcessOutput) -> u32 {
    output
        .stdout
        .split("<<PID ")
        .nth(1)
        .and_then(|rest| rest.split(" PID>>").next())
        .and_then(|pid| pid.trim().parse().ok())
        .unwrap_or_else(|| panic!("the helper reported no pid: {output:?}"))
}

#[test]
fn two_invocations_on_one_host_runner_run_at_once_each_carrying_its_own_observation() {
    let tree = scratch_tree("rendezvous");
    let dir = tree.path().to_path_buf();
    let (a, b) = (dir.join("a"), dir.join("b"));
    let runner = HostRunner::new();

    let mut alone = Witness::default();
    let lone = rendezvous_request(&dir, &dir.join("alone"), &dir, 9, None);
    runner
        .run_blocking_with(&lone, RunnerCall::default().observed_by(&mut alone))
        .expect("a lone rendezvous finds its peer already there");

    let request_a = rendezvous_request(&dir, &a, &b, 0, None);
    let request_b = rendezvous_request(&dir, &b, &a, 1, None);
    let mut seen_a = Witness::default();
    let mut seen_b = Witness::default();
    let (output_a, output_b) = std::thread::scope(|scope| {
        let first = scope.spawn(|| {
            runner.run_blocking_with(&request_a, RunnerCall::default().observed_by(&mut seen_a))
        });
        let second = scope.spawn(|| {
            runner.run_blocking_with(&request_b, RunnerCall::default().observed_by(&mut seen_b))
        });
        (
            first.join().expect("the first driving thread"),
            second.join().expect("the second driving thread"),
        )
    });
    let output_a = output_a.expect("the first invocation runs");
    let output_b = output_b.expect("the second invocation runs");
    assert_eq!(
        (output_a.code, output_b.code),
        (Some(0), Some(0)),
        "each child waited for the other's marker, so both succeed only if they overlapped: \
         {output_a:?} {output_b:?}"
    );
    let (pid_a, pid_b) = (reported_pid(&output_a), reported_pid(&output_b));
    assert_ne!(pid_a, pid_b);
    assert_eq!(
        seen_a.children,
        vec![pid_a],
        "the first observer saw its own child only"
    );
    assert_eq!(
        seen_b.children,
        vec![pid_b],
        "the second observer saw its own child only"
    );
    assert_eq!(
        seen_a.points, alone.points,
        "the first observer saw one spawn's points, none of the other's"
    );
    assert_eq!(
        seen_b.points, alone.points,
        "the second observer saw one spawn's points, none of the other's"
    );
}

#[test]
fn a_runner_level_observer_still_takes_invocations_one_at_a_time() {
    let tree = scratch_tree("rendezvous-serialized");
    let dir = tree.path().to_path_buf();
    let (a, b) = (dir.join("a"), dir.join("b"));
    let runner = HostRunner::new().with_hooks(Box::new(Witness::default()));
    let within = Some(Duration::from_secs(3));
    let request_a = rendezvous_request(&dir, &a, &b, 0, within);
    let request_b = rendezvous_request(&dir, &b, &a, 1, within);
    let (output_a, output_b) = std::thread::scope(|scope| {
        let first = scope.spawn(|| runner.run_blocking(&request_a));
        let second = scope.spawn(|| runner.run_blocking(&request_b));
        (
            first.join().expect("the first driving thread"),
            second.join().expect("the second driving thread"),
        )
    });
    let codes = [
        output_a.expect("the first invocation runs").code,
        output_b.expect("the second invocation runs").code,
    ];
    assert_eq!(
        codes.iter().filter(|code| **code == Some(0)).count(),
        1,
        "under one runner-level observer the invocations take turns, so exactly one child \
         outlived its wait for the other: {codes:?}"
    );
}
