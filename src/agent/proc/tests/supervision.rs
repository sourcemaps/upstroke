#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::time::{Duration, Instant};

#[cfg(all(unix, target_os = "macos"))]
use super::DARWIN_PROC_FLAG_INEXIT;
#[cfg(not(windows))]
use super::join_ambient_job;
#[cfg(windows)]
use super::join_ambient_job_with;
#[cfg(windows)]
use super::{AMBIENT_REFUSAL_PREFIX, AMBIENT_REFUSAL_SIMULATED};
use super::{
    DRAIN_GRACE_EXIT, HELD_ANSWER, HELD_FLOOD_LIMIT, HELD_MARKER, HookPhase, Injection, NoHooks,
    OUTPUT_LIMIT_BYTES, ProcessFailure, ProcessFate, ProcessOutput, ProcessSite, SpawnHooks,
    SubEffectPoint, UpstrokeError,
    a_fault_at_the_terminate_funnel_settles_the_child_and_reports_its_fate, finish_pipe_reports,
    held_command, memoised_outcome, run_with_timeout, run_with_timeout_and_limit, shell, worker,
};
#[cfg(unix)]
use super::{
    ReapedChild, await_exit_without_reaping, finish_failed_supervision_cleanup,
    observe_child_group, termination,
};

#[test]
fn a_memoised_establishment_failure_reaches_every_later_caller() {
    assert_eq!(memoised_outcome::<()>(&Ok(())), Ok(()));

    for message in [
        "it could not be created (Access is denied. (os error 5))",
        "it could not be configured (os error 87)",
        "AssignProcessToJobObject refused",
    ] {
        assert_eq!(
            memoised_outcome::<()>(&Err(message.to_owned())),
            Err(message.to_owned()),
            "a remembered failure must come back as that failure"
        );
    }

    let memo: Result<(), String> = Err("it could not be created".to_owned());
    assert_eq!(memoised_outcome(&memo), memoised_outcome(&memo));
    assert!(memoised_outcome(&memo).is_err());
}

#[test]
fn captures_stdout_and_exit_code() {
    let out =
        run_with_timeout(shell("echo hello"), "", Duration::from_secs(30)).expect("spawn shell");
    assert_eq!(out.code, Some(0));
    assert!(out.stdout.contains("hello"));
    assert!(!out.timed_out);
    assert!(!out.output_limited);
}

fn held_call(
    mode: &str,
    marker: Option<&[u8]>,
    timeout: Duration,
    stop: &dyn Fn() -> bool,
    limit: usize,
) -> Result<ProcessOutput, ProcessFailure> {
    run_with_timeout_and_limit(
        ProcessSite::Spawn,
        ProcessSite::Terminate,
        held_command(mode),
        b"request\n",
        marker,
        timeout,
        limit,
        &[],
        stop,
        &mut NoHooks,
    )
}

#[test]
fn input_stays_open_until_the_child_answers_and_the_child_then_reads_end_of_input() {
    let out = held_call(
        "answer",
        Some(HELD_MARKER),
        Duration::from_secs(60),
        &|| false,
        OUTPUT_LIMIT_BYTES,
    )
    .expect("supervise the answering helper");
    assert_eq!(out.code, Some(7), "{out:?}");
    assert!(!out.timed_out, "{out:?}");
    assert!(
        out.stdout.contains(HELD_ANSWER),
        "the helper's answer line is missing from stdout: {out:?}"
    );
}

#[test]
fn a_child_that_never_answers_is_ended_by_the_timeout_with_input_still_open() {
    let out = held_call(
        "eof",
        Some(HELD_MARKER),
        Duration::from_secs(2),
        &|| false,
        OUTPUT_LIMIT_BYTES,
    )
    .expect("supervise the silent helper");
    assert!(out.timed_out, "the held input was closed early: {out:?}");
    assert!(out.code.is_none(), "{out:?}");
}

#[test]
fn a_child_that_exits_without_answering_is_collected_with_its_own_exit_code() {
    struct SpawnClock {
        asked: Option<Instant>,
    }

    impl SpawnHooks for SpawnClock {
        fn point(&mut self, _point: SubEffectPoint) -> Injection {
            Injection::Proceed
        }

        fn phase(&mut self, site: ProcessSite, phase: HookPhase) -> Injection {
            if site == ProcessSite::Spawn && phase == HookPhase::Before {
                self.asked = Some(crate::util::test_ambient::instant_now());
            }
            Injection::Proceed
        }
    }

    let mut hooks = SpawnClock { asked: None };
    let out = run_with_timeout_and_limit(
        ProcessSite::Spawn,
        ProcessSite::Terminate,
        held_command("exit"),
        b"request\n",
        Some(HELD_MARKER),
        Duration::from_secs(60),
        OUTPUT_LIMIT_BYTES,
        &[],
        &|| false,
        &mut hooks,
    )
    .expect("supervise the exiting helper");
    let Some(before_spawn) = hooks.asked else {
        panic!("the call never asked its spawn site's before phase: {out:?}");
    };
    let since = before_spawn.elapsed();
    assert!(
        since >= out.duration,
        "the run's clock started before the spawn site's before phase was asked, so \
         the {since:?} since that phase does not hold the whole run: {out:?}"
    );
    let beyond = since.saturating_sub(out.duration);
    assert_eq!(out.code, Some(7), "{out:?}");
    assert!(!out.timed_out, "{out:?}");
    assert!(
        beyond < DRAIN_GRACE_EXIT,
        "collecting the exited child took {beyond:?} beyond its run, so the \
         held input outlived the child: {out:?}"
    );
}

#[test]
fn standard_error_never_closes_input() {
    let out = held_call(
        "stderr",
        Some(HELD_MARKER),
        Duration::from_secs(2),
        &|| false,
        OUTPUT_LIMIT_BYTES,
    )
    .expect("supervise the stderr helper");
    assert!(
        out.timed_out,
        "a marker line on stderr closed the input: {out:?}"
    );
    assert!(out.code.is_none(), "{out:?}");
}

#[test]
fn a_call_with_no_marker_closes_input_after_its_last_byte() {
    let out = held_call(
        "eof",
        None,
        Duration::from_secs(60),
        &|| false,
        OUTPUT_LIMIT_BYTES,
    )
    .expect("supervise the reading helper");
    assert_eq!(out.code, Some(0), "{out:?}");
    assert!(!out.timed_out, "{out:?}");
}

#[test]
fn a_stop_during_a_hold_ends_the_call() {
    let out = held_call(
        "eof",
        Some(HELD_MARKER),
        Duration::from_secs(60),
        &|| true,
        OUTPUT_LIMIT_BYTES,
    )
    .expect("supervise the held helper");
    assert!(out.code.is_none(), "{out:?}");
    assert!(!out.timed_out, "the stop never ended the hold: {out:?}");
}

#[test]
fn an_output_limit_during_a_hold_ends_the_call() {
    let out = held_call(
        "flood",
        Some(HELD_MARKER),
        Duration::from_secs(60),
        &|| false,
        HELD_FLOOD_LIMIT,
    )
    .expect("supervise the flooding helper");
    assert!(out.output_limited, "{out:?}");
    assert!(
        !out.timed_out,
        "the output limit never ended the hold: {out:?}"
    );
}

#[test]
fn an_empty_marker_or_one_holding_a_line_feed_is_refused_before_the_reaper_starts() {
    // Records every point and phase it is asked, and answers as `NoHooks`.
    struct Recorder(Vec<String>);

    impl SpawnHooks for Recorder {
        fn point(&mut self, point: SubEffectPoint) -> Injection {
            self.0.push(format!("point {point}"));
            Injection::Proceed
        }

        fn phase(&mut self, site: ProcessSite, phase: HookPhase) -> Injection {
            self.0.push(format!("phase {} {phase}", site.name()));
            Injection::Proceed
        }
    }

    let markers: [&[u8]; 2] = [b"", b"QX7\nEND"];
    for marker in markers {
        let mut hooks = Recorder(Vec::new());
        let failure = run_with_timeout_and_limit(
            ProcessSite::Spawn,
            ProcessSite::Terminate,
            held_command("exit"),
            b"request\n",
            Some(marker),
            Duration::from_secs(60),
            OUTPUT_LIMIT_BYTES,
            &[],
            &|| false,
            &mut hooks,
        )
        .expect_err("a marker no answer line can hold is refused");
        assert_eq!(
            failure.fate,
            ProcessFate::NeverStarted,
            "{marker:?}: {}",
            failure.error
        );
        assert!(
            hooks.0.is_empty(),
            "the refused call with marker {marker:?} asked its hooks: {:?}",
            hooks.0
        );
    }
}

pub(super) struct TerminateFaultAt {
    pub(super) inner: crate::runner::HarnessHooks,
    pub(super) at: HookPhase,
}

impl SpawnHooks for TerminateFaultAt {
    fn point(&mut self, point: SubEffectPoint) -> Injection {
        self.inner.point(point)
    }

    fn point_mode(
        &mut self,
        point: SubEffectPoint,
        mode: crate::topology::effects::InjectionMode,
    ) -> Injection {
        self.inner.point_mode(point, mode)
    }

    fn phase(&mut self, site: ProcessSite, phase: HookPhase) -> Injection {
        let answered = self.inner.phase(site, phase);
        if site == ProcessSite::Terminate && phase == self.at {
            Injection::Error
        } else {
            answered
        }
    }

    fn child_created(&mut self, pid: u32) {
        self.inner.child_created(pid);
    }
}

#[cfg(not(target_os = "macos"))]
pub(super) struct SpawnAfterThenTerminateAfterFault {
    pub(super) inner: crate::runner::HarnessHooks,
    pub(super) created: Vec<(u32, u64)>,
}

#[cfg(not(target_os = "macos"))]
impl SpawnHooks for SpawnAfterThenTerminateAfterFault {
    fn point(&mut self, point: SubEffectPoint) -> Injection {
        self.inner.point(point)
    }

    fn point_mode(
        &mut self,
        point: SubEffectPoint,
        mode: crate::topology::effects::InjectionMode,
    ) -> Injection {
        self.inner.point_mode(point, mode)
    }

    fn phase(&mut self, site: ProcessSite, phase: HookPhase) -> Injection {
        let answered = self.inner.phase(site, phase);
        if phase == HookPhase::After {
            Injection::Error
        } else {
            answered
        }
    }

    fn child_created(&mut self, pid: u32) {
        #[cfg(windows)]
        let created = super::super::ambient::process_creation_time(pid)
            .expect("the created child's creation time");
        #[cfg(not(windows))]
        let created = 0_u64;
        self.created.push((pid, created));
        self.inner.child_created(pid);
    }
}

#[test]
fn a_fault_before_the_terminate_primitive_settles_the_child_and_leaves_its_fate_unresolved() {
    a_fault_at_the_terminate_funnel_settles_the_child_and_reports_its_fate(
        HookPhase::Before,
        "terminate-fault-before",
    );
}

#[test]
fn a_fault_after_the_terminate_primitive_reports_the_child_gone() {
    a_fault_at_the_terminate_funnel_settles_the_child_and_reports_its_fate(
        HookPhase::After,
        "terminate-fault-after",
    );
}

#[test]
fn nonzero_exit_is_reported_not_an_error() {
    let out = run_with_timeout(shell("exit 3"), "", Duration::from_secs(30)).expect("spawn shell");
    assert_eq!(out.code, Some(3));
}

#[test]
fn stdin_reaches_the_child() {
    let script = if cfg!(windows) { "findstr ping" } else { "cat" };
    let out = run_with_timeout(shell(script), "ping pong\n", Duration::from_secs(30))
        .expect("spawn shell");
    assert!(out.stdout.contains("ping"), "stdout: {}", out.stdout);
}

#[test]
fn a_child_can_exit_without_consuming_its_input() {
    let input = "x".repeat(1 << 20);
    let out = run_with_timeout(shell("exit 0"), &input, Duration::from_secs(30))
        .expect("the child may decline the remaining input");
    assert_eq!(out.code, Some(0));
}

#[test]
fn timeout_kills_the_process_tree_quickly() {
    let script = if cfg!(windows) {
        "ping -n 30 127.0.0.1 > NUL"
    } else {
        "sleep 30"
    };
    let started = crate::util::test_ambient::instant_now();
    let out = run_with_timeout(shell(script), "", Duration::from_millis(300)).expect("spawn shell");
    assert!(out.timed_out);
    assert!(out.code.is_none());
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "supervisor returned promptly, no orphan stall: {:?}",
        started.elapsed()
    );
}

#[cfg(unix)]
#[test]
fn a_successful_direct_exit_settles_its_group_before_the_transcript_is_collected() {
    let out = run_with_timeout(
        shell("sh -c 'sleep 1; printf ESCAPED' & exit 0"),
        "",
        Duration::from_secs(30),
    )
    .expect("spawn shell");
    assert_eq!(out.code, Some(0), "{out:?}");
    assert!(
        !out.stdout.contains("ESCAPED"),
        "a grandchild outlived the successful direct child and wrote into its \
         transcript: {}",
        out.stdout
    );
}

#[cfg(unix)]
#[test]
fn every_unix_containment_point_is_gated_on_unix_and_not_on_one_unix() {
    let source = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/agent/proc.rs"),
    )
    .expect("read the funnel's own source");
    let lines: Vec<&str> = source.lines().collect();

    let mut gates: Vec<(&str, &str)> = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        const CALL: &str = "hooks.point(SubEffectPoint::";
        let Some(at) = line.find(CALL) else {
            continue;
        };
        let Some(point) = line[at + CALL.len()..].split(')').next() else {
            continue;
        };
        let gate = lines[..index]
            .iter()
            .rev()
            .find(|earlier| earlier.trim_start().starts_with("#[cfg("))
            .map(|earlier| earlier.trim())
            .unwrap_or("<none>");
        gates.push((point, gate));
    }

    let expected = vec![
        ("ReaperStarted", "#[cfg(unix)]"),
        ("PreExecPgidAndRegister", "#[cfg(unix)]"),
        ("Exec", "#[cfg(unix)]"),
        ("Registered", "#[cfg(unix)]"),
    ];
    let unix_gates: Vec<(&str, &str)> = gates
        .into_iter()
        .filter(|(point, _)| {
            matches!(
                *point,
                "ReaperStarted" | "PreExecPgidAndRegister" | "Exec" | "Registered"
            )
        })
        .collect();
    assert_eq!(
        unix_gates, expected,
        "a Unix containment point is compiled behind something other than \
         `cfg(unix)`; `os_matrix` says Linux **and macOS**"
    );
}

#[cfg(windows)]
#[test]
fn a_real_ambient_join_failure_refuses_the_write_command() {
    let error = join_ambient_job_with(&mut NoHooks, || {
        Err("it could not be created (simulated OS failure)".to_owned())
    })
    .expect_err("a failed ambient join must refuse the write command");
    let message = error.to_string();
    assert!(
        message.starts_with(AMBIENT_REFUSAL_PREFIX),
        "the refusal must carry the diagnostic: {message}"
    );
    assert!(
        message.contains("simulated OS failure"),
        "the OS's own reason must survive into the refusal: {message}"
    );
    assert!(
        message.contains("No process was spawned"),
        "the refusal must say nothing was started: {message}"
    );
    assert!(
        !message.contains(AMBIENT_REFUSAL_SIMULATED),
        "a real failure was reported as the injected one: {message}"
    );
    assert!(
        matches!(error, UpstrokeError::Refused { .. }),
        "a refusal, not an agent error: {error:?}"
    );

    join_ambient_job_with(&mut NoHooks, || Ok(())).expect("a successful ambient join proceeds");
}

#[cfg(not(windows))]
#[test]
fn the_unix_ambient_join_is_a_no_op_that_consults_no_observer() {
    use crate::topology::effects::InjectionMode;

    #[derive(Default)]
    struct Refusing {
        consulted: Vec<(SubEffectPoint, Option<InjectionMode>)>,
        children: Vec<u32>,
    }

    impl SpawnHooks for Refusing {
        fn point(&mut self, point: SubEffectPoint) -> Injection {
            self.consulted.push((point, None));
            Injection::Error
        }

        fn point_mode(&mut self, point: SubEffectPoint, mode: InjectionMode) -> Injection {
            self.consulted.push((point, Some(mode)));
            Injection::Error
        }

        fn child_created(&mut self, pid: u32) {
            self.children.push(pid);
        }
    }

    let mut hooks = Refusing::default();
    join_ambient_job(&mut hooks).expect("on Unix the ambient join has nothing that can refuse");
    assert!(
        hooks.consulted.is_empty(),
        "a Unix host consulted the observer at a Windows containment point: {:?}",
        hooks.consulted
    );
    assert!(
        hooks.children.is_empty(),
        "the Unix ambient join created a process: {:?}",
        hooks.children
    );
}

#[test]
fn pipe_cleanup_reports_preserve_the_primary_without_duplicate_prefixes() {
    let input = worker::FailureReport::default();
    input.record("writing stdin: write refused");
    let output = worker::FailureReport::default();
    output.record("reading stdout: read refused");
    let error = finish_pipe_reports::<()>(
        Err(UpstrokeError::Agent {
            message: "starting stderr worker: thread refused".to_owned(),
        }),
        [Some(input), Some(output), None],
    )
    .expect_err("startup and both worker failures survive");
    assert_eq!(
        error.to_string(),
        "agent error: starting stderr worker: thread refused; additional cleanup failure: agent error: writing stdin: write refused; additional cleanup failure: agent error: reading stdout: read refused"
    );
    let UpstrokeError::WithCleanup(bundle) = error else {
        panic!("typed cleanup bundle")
    };
    assert!(
        matches!(bundle.primary.as_ref(), UpstrokeError::Agent { message } if message == "starting stderr worker: thread refused")
    );
    assert_eq!(bundle.additional.len(), 2);
}

#[cfg(unix)]
#[test]
fn startup_failure_survives_reaper_kill_and_wait_failures() {
    let primary = UpstrokeError::Agent {
        message: "starting stdout worker: thread refused".to_owned(),
    }
    .with_cleanup(Err(UpstrokeError::Agent {
        message: "reaper refused".to_owned(),
    }));
    let error = finish_failed_supervision_cleanup(
        primary,
        Err(std::io::Error::other("kill refused")),
        Err(std::io::Error::other("wait refused")),
    );
    assert_eq!(
        error.to_string(),
        "agent error: starting stdout worker: thread refused; additional cleanup failure: agent error: reaper refused; additional cleanup failure: agent error: killing agent after supervision failure: kill refused; additional cleanup failure: agent error: reaping agent after supervision failure: wait refused"
    );
}

#[cfg(unix)]
#[test]
fn a_reaped_child_makes_the_racing_kill_error_irrelevant() {
    let primary = UpstrokeError::Agent {
        message: "startup refused".to_owned(),
    };
    let error = finish_failed_supervision_cleanup(
        primary,
        Err(std::io::Error::other("already exited")),
        Ok(()),
    );
    assert!(matches!(error, UpstrokeError::Agent { message } if message == "startup refused"));
}

/// `PR156-ASTRA-EXIT-DESTRUCTORS`. The kill-hook rationale used to justify
/// [`crate::agent::proc::hooks::apply`]'s `abort` by saying that `panic!` and
/// `std::process::exit` "both run destructors". Only the first does:
/// `std::process::exit` runs no stack destructors on any thread, and what
/// separates it from `abort` is the process-exit handlers it still runs, not
/// destructors. Pin the corrected distinction so the three deaths keep their
/// separate reasons; `src/export.rs` pins design sentences the same way.
#[test]
fn the_kill_hook_rationale_separates_unwinding_exit_handlers_and_abort() {
    const SOURCE: &str = include_str!("../hooks.rs");

    let before_apply = SOURCE
        .split_once("pub(super) fn apply(")
        .expect("hooks.rs carries `pub(super) fn apply(`")
        .0;
    let rationale: String = before_apply
        .lines()
        .rev()
        .take_while(|line| line.trim_start().starts_with("///"))
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .map(|line| line.trim_start().trim_start_matches("///"))
        .collect::<Vec<_>>()
        .join(" ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");

    for (proposition, pin) in [
        (
            "panic unwinds and runs its stack destructors",
            "`panic!` unwinds",
        ),
        (
            "process::exit runs no stack destructors",
            "runs **no** stack destructors",
        ),
        (
            "process::exit is separated from abort by exit handlers, not destructors",
            "process-exit handlers",
        ),
        (
            "abort runs neither unwinding nor an exit handler",
            "no clean-up is performed and no destructors run",
        ),
    ] {
        assert!(
            rationale.contains(pin),
            "the kill rationale must state that {proposition}; looked for {pin:?} in:\n{rationale}"
        );
    }

    assert!(
        !rationale.contains("both of those run destructors"),
        "the retired claim that `panic!` and `std::process::exit` both run \
         destructors must not come back:\n{rationale}"
    );
}

#[cfg(unix)]
pub(super) fn assert_unreaped_leader_keeps_its_group(
    mut child: ReapedChild,
    supervisor: &mut termination::Supervisor,
) {
    let pid = child.pid();
    supervisor
        .register(pid)
        .expect("register the child's group with the supervisor");

    let alive = observe_child_group(pid);
    assert!(
        !alive.had_exited_before_the_look(),
        "the child exited before it was looked at while running, so this witnesses \
         nothing about a running child: {alive}"
    );
    assert!(
        alive.leads_own_group(),
        "the pre-exec closure did not run at all, so this witnesses nothing: {alive}"
    );
    #[cfg(target_os = "macos")]
    {
        let answer = alive
            .zombie_group
            .expect("macOS proc_pidinfo answers for a running child");
        assert_ne!(
            answer.status,
            libc::SZOMB,
            "a live running child cannot carry SZOMB: {alive}"
        );
        assert_eq!(
            answer.flags & DARWIN_PROC_FLAG_INEXIT,
            0,
            "a live running child cannot carry PROC_FLAG_INEXIT: {alive}"
        );
    }

    child.close_stdin();
    if let Err(reason) = await_exit_without_reaping(pid, Duration::from_secs(30)) {
        panic!("{reason}");
    }

    let exited = observe_child_group(pid);
    assert!(
        exited.had_exited_before_the_look(),
        "the premise: the child is an exited, unreaped zombie when it is looked at: {exited}"
    );
    assert!(
        exited.leads_own_group(),
        "an exited, unreaped child stopped answering for its own group: {exited}"
    );
    #[cfg(target_os = "macos")]
    {
        let answer = exited
            .zombie_group
            .expect("macOS proc_pidinfo answers for an exited, unreaped child");
        assert_eq!(answer.pgid, pid, "zombie record pgid: {exited}");
        assert_eq!(answer.status, libc::SZOMB, "zombie record status: {exited}");
        assert_ne!(
            answer.flags & DARWIN_PROC_FLAG_INEXIT,
            0,
            "an exited XNU child must carry PROC_FLAG_INEXIT (0x4): {exited}"
        );
    }

    supervisor.finish().expect("settle the child's group");
    let status = child.wait().expect("reap the child");
    assert_eq!(status.code(), Some(0), "{status:?}");
}

#[cfg(unix)]
pub(super) fn assert_child_in_parent_group_is_not_leader(
    mut child: ReapedChild,
    this_group: libc::pid_t,
) {
    let pid = child.pid();

    let alive = observe_child_group(pid);
    assert_eq!(
        alive.group,
        Ok(this_group),
        "the control child is not in this process's group: {alive}"
    );
    assert!(
        !alive.leads_own_group(),
        "a running child nothing moved answered for its own group: {alive}"
    );

    child.close_stdin();
    if let Err(reason) = await_exit_without_reaping(pid, Duration::from_secs(30)) {
        panic!("{reason}");
    }

    let exited = observe_child_group(pid);
    assert!(
        exited.had_exited_before_the_look(),
        "the premise: the control child is an exited, unreaped zombie when it is looked at: \
         {exited}"
    );
    assert!(
        !exited.leads_own_group(),
        "an exited child nothing moved answered for its own group: {exited}"
    );

    let status = child.wait().expect("reap the control child");
    assert_eq!(status.code(), Some(0), "{status:?}");
}

#[cfg(unix)]
pub(super) fn assert_group_leadership_ends_at_reap(
    mut child: ReapedChild,
    supervisor: &mut termination::Supervisor,
) {
    let pid = child.pid();
    supervisor
        .register(pid)
        .expect("register the child's group with the supervisor");

    child.close_stdin();
    if let Err(reason) = await_exit_without_reaping(pid, Duration::from_secs(30)) {
        panic!("{reason}");
    }
    let zombie = observe_child_group(pid);
    assert!(
        zombie.had_exited_before_the_look() && zombie.leads_own_group(),
        "the premise: as an exited, unreaped child this pid answers for its own group, \
         so the reap below is the only thing that changes: {zombie}"
    );

    supervisor.finish().expect("settle the child's group");
    let status = child.wait().expect("reap the child");
    assert_eq!(status.code(), Some(0), "{status:?}");

    let reaped = observe_child_group(pid);
    assert_eq!(
        reaped.exited_before,
        Err(libc::ECHILD),
        "the premise: the reaped pid is no longer a child of this process: {reaped}"
    );
    assert!(
        !reaped.leads_own_group(),
        "a reaped pid answered for its own group: whatever holds that pid now, this \
         process cannot see it as its own child, so the answer is about a stranger: \
         {reaped}"
    );
}

#[cfg(unix)]
pub(super) fn assert_unwind_reaps_child(mut child: ReapedChild) {
    let pid = child.pid();

    child.close_stdin();
    if let Err(reason) = await_exit_without_reaping(pid, Duration::from_secs(30)) {
        panic!("{reason}");
    }
    let exited = observe_child_group(pid);
    assert!(
        exited.had_exited_before_the_look(),
        "the premise: the child is an exited, unreaped zombie when it is looked at: {exited}"
    );

    const DELIBERATE: &str = "the premise assertion the scheduling case makes fail";
    let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
        let _owned_across_the_unwind = child;
        panic!("{DELIBERATE}");
    }));
    let payload = unwound.expect_err("the body must have left through a panic");
    let message = payload
        .downcast_ref::<String>()
        .map(String::as_str)
        .or_else(|| payload.downcast_ref::<&'static str>().copied());
    assert_eq!(
        message,
        Some(DELIBERATE),
        "the body left through some other panic, so the reap this observes is not the one claimed"
    );

    let after = observe_child_group(pid);
    assert_eq!(
        after.exited_before,
        Err(libc::ECHILD),
        "the child outlived the body that owned it as an unreaped zombie: {after}"
    );
}
