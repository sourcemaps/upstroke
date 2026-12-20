#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use crate::agent::proc::termination::tests::{
    a_stand_in_reaper_ended_by, begin_suspend, claim_launch, describe_helper_end,
    describe_ready_wait, end_suspend, groups_when_registered, listed_pid_bytes,
    parent_has_stably_resumed, poll_for_an_ended_helper, release_launch, remove_unpinned_group,
    render_container_argv, saturating_tv_sec,
};
#[cfg(target_os = "linux")]
use crate::agent::proc::termination::tests::{
    helper_identity_path_on, parse_linux_process_stat, parse_linux_stat_bytes,
};
use crate::agent::proc::termination::{
    EndingRest, EndingRetry, Guard, HelperEnd, INTERRUPTED_WAIT_ATTEMPTS, NO_HELPER_IDENTITY,
    REAPER_RESUME_STABLE_POLLS, ReadyWait, ReaperContainers, RegisteredGroup,
    STILL_THERE_AT_THE_BUDGET, SetupFailure, SetupStep, State, set_container_reclaim_scope,
};

#[test]
fn a_pid_enumeration_that_failed_is_not_an_empty_process_group() {
    const BUFFER: usize = 65_536;

    assert_eq!(listed_pid_bytes(0, libc::ENOMEM, BUFFER), None);
    assert_eq!(listed_pid_bytes(0, libc::EINVAL, BUFFER), None);
    assert_eq!(listed_pid_bytes(0, libc::ESRCH, BUFFER), None);

    assert_eq!(listed_pid_bytes(0, 0, BUFFER), Some(0));

    assert_eq!(listed_pid_bytes(8, 0, BUFFER), Some(8));
    assert_eq!(
        listed_pid_bytes(
            i32::try_from(BUFFER - 4).expect("the buffer fits an i32"),
            libc::ENOMEM,
            BUFFER
        ),
        Some(BUFFER - 4)
    );

    assert_eq!(
        listed_pid_bytes(
            i32::try_from(BUFFER).expect("the buffer fits an i32"),
            0,
            BUFFER
        ),
        None
    );
    assert_eq!(listed_pid_bytes(-1, 0, BUFFER), None);
}

#[test]
fn reaper_distinguishes_a_probe_pulse_from_a_stable_parent_resume() {
    let mut running_polls = 0;
    for _ in 1..REAPER_RESUME_STABLE_POLLS {
        assert!(!parent_has_stably_resumed(Some(false), &mut running_polls));
    }
    assert!(!parent_has_stably_resumed(Some(true), &mut running_polls));
    assert_eq!(running_polls, 0);

    for _ in 1..REAPER_RESUME_STABLE_POLLS {
        assert!(!parent_has_stably_resumed(Some(false), &mut running_polls));
    }
    assert!(parent_has_stably_resumed(Some(false), &mut running_polls));
    assert!(!parent_has_stably_resumed(None, &mut running_polls));
    assert_eq!(running_polls, 0);
}

#[test]
fn a_launch_cannot_enter_after_the_suspend_snapshot() {
    let state = Arc::new(Mutex::new(State {
        spawning: 0,
        groups: vec![RegisteredGroup {
            pgid: 41,
            signal_leases: 0,
        }],
        terminating: false,
        suspending: false,
        guard: Guard {
            command_fd: -1,
            ack_fd: -1,
            _command_keepalive_fd: -1,
            pid: -1,
            identity: NO_HELPER_IDENTITY,
        },
    }));
    let (groups, _) = begin_suspend(&state).expect("begin suspend transition");
    assert_eq!(&*groups, &[41]);

    let waiting = Arc::clone(&state);
    let (sent, received) = std::sync::mpsc::channel();
    let launch = thread::spawn(move || {
        claim_launch(&waiting).expect("launch after resume");
        sent.send(()).expect("report launch");
        release_launch(&waiting);
    });
    assert!(
        received.recv_timeout(Duration::from_millis(50)).is_err(),
        "a launch entered while the frozen process-group snapshot was active"
    );

    let resumed = end_suspend(&state);
    assert_eq!(&*resumed, &[41]);
    drop(resumed);
    drop(groups);
    received
        .recv_timeout(Duration::from_secs(2))
        .expect("launch released after resume");
    launch.join().expect("join launch");
    let locked = state
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    assert_eq!(locked.spawning, 0);
}

#[test]
fn signal_snapshot_pins_a_group_until_delivery_finishes() {
    let state = Arc::new(Mutex::new(State {
        spawning: 0,
        groups: vec![RegisteredGroup {
            pgid: 41,
            signal_leases: 0,
        }],
        terminating: false,
        suspending: false,
        guard: Guard {
            command_fd: -1,
            ack_fd: -1,
            _command_keepalive_fd: -1,
            pid: -1,
            identity: NO_HELPER_IDENTITY,
        },
    }));
    let snapshot = groups_when_registered(&state, false).expect("group snapshot");
    {
        let mut locked = state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        assert_eq!(locked.groups[0].signal_leases, 1);
        assert!(
            !remove_unpinned_group(&mut locked, 41),
            "finish exposed the group id while a signal snapshot held it"
        );
    }
    drop(snapshot);
    let mut locked = state
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    assert!(remove_unpinned_group(&mut locked, 41));
    assert!(locked.groups.is_empty());
}

#[cfg(target_os = "linux")]
#[test]
fn linux_stat_parser_handles_spaces_and_closing_parentheses_in_comm() {
    let stat = "123 (reviewer ) helper) T 7 123 123 0 -1 0";
    assert_eq!(parse_linux_process_stat(stat), Some((123, b'T')));
    assert_eq!(parse_linux_stat_bytes(stat.as_bytes()), Some((123, b'T')));
    assert_eq!(parse_linux_process_stat("malformed"), None);
    assert_eq!(parse_linux_stat_bytes(b"malformed"), None);
}

#[test]
fn the_reaper_program_is_resolved_to_an_absolute_path_before_the_fork() {
    use crate::runner::container::census::ReaperContainerScope;
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt as _;
    use std::path::Path;

    const ROOT: &str = "/srv/upstroke-reaper-resolve/private";
    const INCARNATION: &str = "01KZTBBBBBBBBBBBBBBBBBBBBB";

    fn scope(program: &str) -> ReaperContainerScope {
        ReaperContainerScope::new(program, Path::new(ROOT), INCARNATION)
            .expect("a well-formed scope")
    }
    fn execd(rendered: &ReaperContainers) -> std::path::PathBuf {
        std::path::PathBuf::from(OsStr::from_bytes(rendered.program.as_bytes()))
    }

    let rendered = render_container_argv(&scope("git")).expect("git is on PATH");
    let program = execd(&rendered);
    assert!(
        program.is_absolute(),
        "`execv` was handed `{}`, which it will not search `PATH` for",
        program.display()
    );
    assert!(
        program.is_file(),
        "`{}` is not a file on this machine",
        program.display()
    );
    assert_eq!(
        program.file_name(),
        Some(OsStr::new("git")),
        "the resolution found something other than the program it was asked for: {}",
        program.display()
    );
    let argv0 = unsafe { std::ffi::CStr::from_ptr(rendered.ps_argv[0]) };
    assert_eq!(argv0.to_bytes(), program.as_os_str().as_bytes());

    let absent = scope("upstroke-definitely-not-a-real-docker");
    let message = match render_container_argv(&absent) {
        Ok(_) => panic!("an unresolvable bare program was accepted"),
        Err(error) => error.to_string(),
    };
    assert!(
        message.contains("PATH") && message.contains("upstroke-definitely-not-a-real-docker"),
        "{message}"
    );
    assert!(
        set_container_reclaim_scope(Some(&absent)).is_err(),
        "arming accepted a scope whose program cannot be executed"
    );

    let rendered = render_container_argv(&scope("/usr/bin/docker")).expect("a path");
    assert_eq!(execd(&rendered), Path::new("/usr/bin/docker"));
    let rendered = render_container_argv(&scope("./docker")).expect("a relative path");
    assert_eq!(execd(&rendered), Path::new("./docker"));
}

pub(in crate::agent::proc) fn logged(dir: &std::path::Path, verb: &str) -> Vec<String> {
    std::fs::read_to_string(dir.join("argv.log"))
        .unwrap_or_default()
        .lines()
        .filter(|line| line.split_whitespace().next() == Some(verb))
        .map(str::to_owned)
        .collect()
}

fn killed_and_removed_ids(dir: &std::path::Path) -> (BTreeSet<String>, BTreeSet<String>) {
    let killed = logged(dir, "kill")
        .into_iter()
        .map(|line| {
            line.get("kill ".len()..)
                .expect("the logged kill command reaches the container ID offset")
                .to_owned()
        })
        .collect();
    let removed = logged(dir, "rm")
        .into_iter()
        .map(|line| {
            line.get("rm --force --volumes ".len()..)
                .expect("the logged rm command reaches the container ID offset")
                .to_owned()
        })
        .collect();
    (killed, removed)
}

pub(in crate::agent::proc) fn assert_reaper_settled_all_rounds(
    dir: &std::path::Path,
    rounds: usize,
) {
    let (killed, removed) = killed_and_removed_ids(dir);
    let expected: BTreeSet<String> = (1..=rounds).map(|n| format!("{n:064}")).collect();
    assert_eq!(
        killed,
        expected,
        "the reaper stopped early: it killed {} of {rounds}",
        killed.len()
    );
    assert_eq!(removed, expected, "kill and rm did not settle the same set");
    assert!(
        logged(dir, "ps").len() > rounds,
        "{} listings for {rounds} rounds plus the empty one that ends the loop",
        logged(dir, "ps").len()
    );
}

pub(in crate::agent::proc) fn assert_reaper_settled_multiple_listings(
    dir: &std::path::Path,
    containers: usize,
    expected: &BTreeSet<String>,
) {
    let (killed, removed) = killed_and_removed_ids(dir);
    assert_eq!(
        killed,
        *expected,
        "{} of {containers} containers were killed; the ids past the end of the first \
         listing were dropped rather than settled by a later round",
        killed.len()
    );
    assert_eq!(removed, *expected);
    assert_eq!(
        std::fs::read_dir(dir.join("ids"))
            .expect("the id set")
            .count(),
        0,
        "the stub still holds containers the reaper never removed"
    );
    assert!(
        logged(dir, "ps").len() >= 3,
        "one listing cannot hold 130 ids"
    );
}

pub(in crate::agent::proc) fn assert_reaper_stopped_on_repeated_listing(dir: &std::path::Path) {
    assert_eq!(
        logged(dir, "ps").len(),
        2,
        "a repeated listing was acted on again: {:?}",
        logged(dir, "ps")
    );
    assert_eq!(logged(dir, "kill").len(), 2, "{:?}", logged(dir, "kill"));
    assert_eq!(logged(dir, "rm").len(), 2, "{:?}", logged(dir, "rm"));
}

#[test]
fn a_helper_ending_is_described_by_what_the_kill_and_the_wait_answered() {
    let exited_one = 1 << 8;
    let killed_by_nine = 9;
    assert_eq!(
        describe_helper_end(HelperEnd {
            kill_errno: 0,
            waited: 4321,
            wait_errno: 0,
            status: Some(exited_one),
            through_identity: false,
        }),
        "SIGKILL was delivered, and the wait collected it, having already exited with \
         status 1",
        "a helper that had already failed its own setup"
    );
    assert_eq!(
        describe_helper_end(HelperEnd {
            kill_errno: 0,
            waited: 4321,
            wait_errno: 0,
            status: Some(killed_by_nine),
            through_identity: false,
        }),
        "SIGKILL was delivered, and the wait collected it, killed by signal 9",
        "a helper that was still there when the parent gave up"
    );
    assert_eq!(
        describe_helper_end(HelperEnd {
            kill_errno: 0,
            waited: 4321,
            wait_errno: 0,
            status: None,
            through_identity: false,
        }),
        "SIGKILL was delivered, and the wait collected it, asking for no exit status",
        "a helper collected by a wait that asked for no status"
    );
    let gone = describe_helper_end(HelperEnd {
        kill_errno: libc::ESRCH,
        waited: -1,
        wait_errno: libc::ECHILD,
        status: None,
        through_identity: false,
    });
    assert!(
        gone.contains("SIGKILL answered ESRCH, so nothing of that number was there")
            && gone.contains("the wait collected nothing"),
        "a helper already gone and already collected elsewhere: {gone}"
    );
    let refused = describe_helper_end(HelperEnd {
        kill_errno: libc::EPERM,
        waited: -1,
        wait_errno: libc::ECHILD,
        status: None,
        through_identity: false,
    });
    assert!(
        refused.starts_with("SIGKILL failed:") && !refused.contains("ESRCH"),
        "a signal the host refused is not the same as a helper that was gone: {refused}"
    );
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::agent::proc) enum ReportedEnding {
    ItsOwnExit,
    TheParentsKill,
}

pub(in crate::agent::proc) fn reported_ending(
    message: &str,
    through_identity: bool,
) -> Option<ReportedEnding> {
    let (by, wait) = if through_identity {
        (" through the helper's identity", "the wait through it")
    } else {
        ("", "the wait")
    };
    let (_, ending) = message.rsplit_once("; ending it: ")?;
    let delivered = format!("SIGKILL was delivered{by}, and {wait} collected it, ");
    match ending.strip_prefix(delivered.as_str())? {
        "having already exited with status 1" => Some(ReportedEnding::ItsOwnExit),
        "killed by signal 9" => Some(ReportedEnding::TheParentsKill),
        _ => None,
    }
}

#[cfg(target_os = "linux")]
pub(in crate::agent::proc) fn the_identity_path_is_on() -> bool {
    helper_identity_path_on()
}

#[cfg(not(target_os = "linux"))]
pub(in crate::agent::proc) fn the_identity_path_is_on() -> bool {
    false
}

pub(in crate::agent::proc) fn assert_either_ending_and_no_other_is_accepted(
    through_identity: bool,
) {
    let lease = std::ffi::CString::new("/runs/01J/cleanup.lock").expect("a path");
    let report = describe_ready_wait(
        "reaper",
        ReadyWait::SetupFailed(SetupFailure {
            step: SetupStep::LockCleanupLease,
            index: 0,
            errno: libc::EWOULDBLOCK,
        }),
        std::slice::from_ref(&lease),
    );
    let message = |end: HelperEnd| format!("{report}; ending it: {}", describe_helper_end(end));

    let accepted = [ReportedEnding::ItsOwnExit, ReportedEnding::TheParentsKill].map(|ending| {
        let (end, left) = a_stand_in_reaper_ended_by(ending);
        assert_eq!(
            end.through_identity, through_identity,
            "the stand-in was ended on the other path{left}: {end:?}"
        );
        assert_eq!(
            reported_ending(&message(end), through_identity),
            Some(ending),
            "a stand-in ended by {ending:?} was not accepted{left}: {}",
            message(end)
        );
        end
    });

    let ended_as = |kill_errno, waited, wait_errno, status| HelperEnd {
        kill_errno,
        waited,
        wait_errno,
        status,
        through_identity,
    };
    let collected: libc::pid_t = 4321;
    let exited = |code: libc::c_int| Some(code << 8);
    let refused = [
        ("another exit status", ended_as(0, collected, 0, exited(7))),
        (
            "an exit status that only begins with 1",
            ended_as(0, collected, 0, exited(17)),
        ),
        (
            "another signal",
            ended_as(0, collected, 0, Some(libc::SIGTERM)),
        ),
        (
            "a child that stopped rather than ended",
            ended_as(0, collected, 0, Some((libc::SIGSTOP << 8) | 0x7f)),
        ),
        (
            "a collection that asked for no status",
            ended_as(0, collected, 0, None),
        ),
        (
            "a child still there when the wait gave up",
            ended_as(0, STILL_THERE_AT_THE_BUDGET, 0, None),
        ),
        (
            "a wait that collected nothing",
            ended_as(0, -1, libc::ECHILD, None),
        ),
        (
            "a SIGKILL that answered ESRCH",
            ended_as(libc::ESRCH, collected, 0, exited(1)),
        ),
    ];
    for (what, end) in refused {
        assert_eq!(
            reported_ending(&message(end), through_identity),
            None,
            "{what} was accepted: {}",
            message(end)
        );
    }
    for end in accepted {
        let other = HelperEnd {
            through_identity: !through_identity,
            ..end
        };
        assert_eq!(
            reported_ending(&message(other), through_identity),
            None,
            "the other path's words were accepted: {}",
            message(other)
        );
    }
    let [_, killed] = accepted;
    let continued = format!("{}; and then more", message(killed));
    assert_eq!(
        reported_ending(&continued, through_identity),
        None,
        "an ending followed by more was accepted: {continued}"
    );
    assert_eq!(
        reported_ending(&report, through_identity),
        None,
        "a message with no ending was accepted: {report}"
    );
}

#[test]
fn a_reaper_that_reported_may_end_by_its_own_exit_or_the_parents_kill_and_nothing_else() {
    assert_either_ending_and_no_other_is_accepted(the_identity_path_is_on());
}

/// A guard ended on the ordinary path answered delivery and was
/// collected; anything else is printed as the calls answered it.
#[cfg(target_os = "linux")]
pub(in crate::agent::proc) fn assert_guard_ended(end: HelperEnd, what: &str) {
    assert!(
        end.kill_errno == 0 && end.waited > 0,
        "{what} did not end as expected: {}",
        describe_helper_end(end)
    );
}

/// `INTERRUPTED_WAIT_ATTEMPTS` counts interruptions, never calls, and
/// every interruption in an ending rather than only those in a row;
/// `Once` reports the first interruption however many answers of *not
/// yet* came before it. Driven through `poll_for_an_ended_helper` with
/// the answers scripted, since no policy this suite installs can
/// interleave them, and with a budget no sequence here comes near, so
/// that only the count can end one early.
///
/// Each sequence fails a different miscount: counting calls ends the
/// first at its lone `EINTR`, counting only interruptions in a row
/// never ends the second before its collection, and treating `Once`
/// as one call ends the third at its first *not yet*.
#[test]
fn the_retry_bound_counts_interruptions_in_an_ending_and_not_calls() {
    type Answer = (libc::pid_t, libc::c_int, libc::c_int);
    const NOT_YET: Answer = (STILL_THERE_AT_THE_BUDGET, 0, 0);
    const INTERRUPTED: Answer = (-1, libc::EINTR, 0);
    const COLLECTED: Answer = (4321, 0, 9);
    // What an ending that asks past the end of its script is told, so
    // it returns rather than polls, and fails the comparison.
    const PAST_THE_SCRIPT: Answer = (-1, libc::EIO, 0);
    const OUT_OF_REACH: Duration = Duration::from_secs(60);

    fn poll_over(script: &[Answer], retry: EndingRetry) -> (Answer, usize) {
        let mut asked = 0_usize;
        let answered = poll_for_an_ended_helper(OUT_OF_REACH, retry, EndingRest::Resuming, || {
            let answer = script.get(asked).copied().unwrap_or(PAST_THE_SCRIPT);
            asked = asked.saturating_add(1);
            answer
        });
        (answered, asked)
    }

    let attempts = usize::try_from(INTERRUPTED_WAIT_ATTEMPTS).expect("the bound fits usize");

    // One answer of *not yet* fewer than there are attempts, then one
    // interruption: the interruption is the ending's first, and the
    // wait goes on to collect the helper.
    let mut calls_are_not_interruptions = vec![NOT_YET; attempts.saturating_sub(1)];
    calls_are_not_interruptions.extend([INTERRUPTED, COLLECTED]);
    assert_eq!(
        poll_over(&calls_are_not_interruptions, EndingRetry::WhileInterrupted),
        (COLLECTED, attempts.saturating_add(1)),
        "{} answers of not yet and one EINTR ended the wait before it collected the \
         helper; the bound counted calls",
        attempts.saturating_sub(1)
    );

    // Every interruption apart: the count reaches the bound at the
    // last of them, before the helper is collected.
    let mut apart = Vec::with_capacity(attempts.saturating_mul(2));
    for _ in 0..attempts {
        apart.extend([NOT_YET, INTERRUPTED]);
    }
    apart.push(COLLECTED);
    assert_eq!(
        poll_over(&apart, EndingRetry::WhileInterrupted),
        (INTERRUPTED, attempts.saturating_mul(2)),
        "{attempts} EINTRs, each after an answer of not yet, did not exhaust the bound; \
         it counted only interruptions in a row"
    );

    // `Once`: the first interruption is reported, however late.
    let mut once = vec![NOT_YET; 5];
    once.extend([INTERRUPTED, COLLECTED]);
    assert_eq!(
        poll_over(&once, EndingRetry::Once),
        (INTERRUPTED, 6),
        "Once did not report the first interruption after five answers of not yet"
    );
}

#[test]
fn a_helper_ending_through_its_identity_is_described_as_such() {
    let killed_by_nine = 9;
    assert_eq!(
        describe_helper_end(HelperEnd {
            kill_errno: 0,
            waited: 4321,
            wait_errno: 0,
            status: Some(killed_by_nine),
            through_identity: true,
        }),
        "SIGKILL was delivered through the helper's identity, and the wait through it \
         collected it, killed by signal 9",
        "a helper that was still there when the parent gave up"
    );
    assert_eq!(
        describe_helper_end(HelperEnd {
            kill_errno: libc::ESRCH,
            waited: -1,
            wait_errno: 0,
            status: None,
            through_identity: true,
        }),
        "SIGKILL answered ESRCH through the helper's identity, so nothing it named was \
         there, and nothing was waited for, because the signal was not delivered",
        "a helper already gone and already collected elsewhere"
    );
    assert_eq!(
        describe_helper_end(HelperEnd {
            kill_errno: libc::EPERM,
            waited: -1,
            wait_errno: 0,
            status: None,
            through_identity: true,
        }),
        "SIGKILL through the helper's identity failed: Operation not permitted (os error \
         1), and nothing was waited for, because the signal was not delivered",
        "a signal the host refused"
    );
    assert_eq!(
        describe_helper_end(HelperEnd {
            kill_errno: 0,
            waited: -1,
            wait_errno: libc::EPERM,
            status: None,
            through_identity: true,
        }),
        "SIGKILL was delivered through the helper's identity, and the wait through it \
         collected nothing: Operation not permitted (os error 1)",
        "a wait the host refused"
    );
}

#[test]
fn saturating_tv_sec_clamps_64_and_32_bit_widths() {
    let i64_max = u64::try_from(i64::MAX).expect("i64::MAX fits in u64");
    assert_eq!(saturating_tv_sec::<i64>(0), 0);
    assert_eq!(saturating_tv_sec::<i64>(42), 42);
    assert_eq!(saturating_tv_sec::<i64>(i64_max), i64::MAX);
    assert_eq!(saturating_tv_sec::<i64>(i64_max + 1), i64::MAX);
    assert_eq!(saturating_tv_sec::<i64>(u64::MAX), i64::MAX);

    let i32_max = u64::try_from(i32::MAX).expect("i32::MAX fits in u64");
    assert_eq!(saturating_tv_sec::<i32>(0), 0);
    assert_eq!(saturating_tv_sec::<i32>(42), 42);
    assert_eq!(saturating_tv_sec::<i32>(i32_max), i32::MAX);
    assert_eq!(saturating_tv_sec::<i32>(i32_max + 1), i32::MAX);
    assert_eq!(saturating_tv_sec::<i32>(u64::MAX), i32::MAX);
}
