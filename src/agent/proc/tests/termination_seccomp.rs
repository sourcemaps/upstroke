#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::time::Duration;

use crate::agent::proc::termination::tests::{
    assert_the_process_is_gone, install_seccomp_policy, run_fixture, run_fixture_within,
};
use crate::agent::proc::termination::{HELPER_IDENTITY_ON, HELPER_IDENTITY_SWITCH};

const IDENTITY_ON: (&str, &str) = (HELPER_IDENTITY_SWITCH, HELPER_IDENTITY_ON);

const EXIT_BEFORE_READY_WITH_SEVEN: (&str, &str) = ("UPSTROKE_TEST_HELPER_EXIT_BEFORE_READY", "7");

fn assert_fixture_succeeded(fixture: &str, output: &std::process::Output) {
    use std::os::unix::process::ExitStatusExt;

    assert!(
        output.status.success(),
        "{fixture}: status {} (code {:?}, signal {:?})\n{}\n{}",
        output.status,
        output.status.code(),
        output.status.signal(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

pub(in crate::agent::proc) fn fixture_variable(name: &str) -> Option<String> {
    std::env::var_os(name).map(|value| {
        value
            .into_string()
            .unwrap_or_else(|value| panic!("{name} is not text: {value:?}"))
    })
}

#[test]
fn the_end_of_a_helper_follows_its_identity_and_not_its_number() {
    let output = run_fixture(
        "identity_teardown_helper",
        &[("UPSTROKE_IDENTITY_TEARDOWN_HELPER", "1"), IDENTITY_ON],
    );
    assert_fixture_succeeded("identity teardown helper", &output);
}

#[test]
fn a_launched_helper_is_named_by_a_descriptor_taken_at_its_fork() {
    let output = run_fixture(
        "launched_helper_identity_helper",
        &[
            ("UPSTROKE_LAUNCHED_HELPER_IDENTITY_HELPER", "named"),
            IDENTITY_ON,
        ],
    );
    assert_fixture_succeeded("launched-helper identity helper (path on)", &output);
}

#[test]
fn the_switch_is_on_only_when_it_holds_exactly_one() {
    for (value, expectation) in [("0", "by-number"), ("yes", "by-number"), ("", "by-number")] {
        let output = run_fixture(
            "launched_helper_identity_helper",
            &[
                ("UPSTROKE_LAUNCHED_HELPER_IDENTITY_HELPER", expectation),
                (HELPER_IDENTITY_SWITCH, value),
            ],
        );
        assert_fixture_succeeded(
            &format!("launched-helper identity helper ({HELPER_IDENTITY_SWITCH}={value:?})"),
            &output,
        );
    }
}

#[test]
fn a_wait_through_an_identity_answers_the_status_waitpid_answers() {
    let output = run_fixture(
        "identity_wait_status_helper",
        &[("UPSTROKE_IDENTITY_WAIT_STATUS_HELPER", "1"), IDENTITY_ON],
    );
    assert_fixture_succeeded("identity wait-status helper", &output);
}

#[test]
fn a_helper_that_ended_before_ready_is_collected_through_its_identity() {
    let output = run_fixture(
        "identity_ready_failure_helper",
        &[
            ("UPSTROKE_IDENTITY_READY_FAILURE_HELPER", "1"),
            EXIT_BEFORE_READY_WITH_SEVEN,
            IDENTITY_ON,
        ],
    );
    assert_fixture_succeeded("identity READY-failure helper", &output);
}

#[test]
fn a_reaper_that_reported_may_end_either_way_through_its_identity() {
    let output = run_fixture(
        "reported_ending_identity_helper",
        &[
            ("UPSTROKE_REPORTED_ENDING_IDENTITY_HELPER", "1"),
            IDENTITY_ON,
        ],
    );
    assert_fixture_succeeded("reported-ending identity helper", &output);
}

fn seccomp_instruction(code: u32, jt: u8, jf: u8, k: u32) -> libc::sock_filter {
    libc::sock_filter {
        code: u16::try_from(code).expect("a BPF instruction class fits the kernel's field"),
        jt,
        jf,
        k,
    }
}

fn seccomp_load(offset: u32) -> libc::sock_filter {
    seccomp_instruction(libc::BPF_LD | libc::BPF_W | libc::BPF_ABS, 0, 0, offset)
}

fn seccomp_jump_if_equal(k: u32, jt: u8, jf: u8) -> libc::sock_filter {
    seccomp_instruction(libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K, jt, jf, k)
}

fn seccomp_return(k: u32) -> libc::sock_filter {
    seccomp_instruction(libc::BPF_RET | libc::BPF_K, 0, 0, k)
}

pub(in crate::agent::proc) fn seccomp_refuse_with(errno: libc::c_int) -> u32 {
    libc::SECCOMP_RET_ERRNO | u32::try_from(errno).expect("an errno fits u32")
}

fn seccomp_syscall_number(number: libc::c_long) -> u32 {
    u32::try_from(number).expect("a syscall number fits the kernel's field")
}

const SECCOMP_DATA_NR_OFFSET: u32 = 0;

fn seccomp_argument_words(index: u32) -> (u32, u32) {
    const SECCOMP_DATA_ARGS_OFFSET: u32 = 16;
    const ARGUMENT_WIDTH: u32 = 8;
    let base = SECCOMP_DATA_ARGS_OFFSET + index * ARGUMENT_WIDTH;
    if cfg!(target_endian = "little") {
        (base, base + 4)
    } else {
        (base + 4, base)
    }
}

pub(in crate::agent::proc) fn answer_call_with(number: libc::c_long, action: u32) {
    let mut program = [
        seccomp_load(SECCOMP_DATA_NR_OFFSET),
        seccomp_jump_if_equal(seccomp_syscall_number(number), 0, 1),
        seccomp_return(action),
        seccomp_return(libc::SECCOMP_RET_ALLOW),
    ];
    install_seccomp_policy(&mut program);
}

pub(in crate::agent::proc) fn answer_either_call_with(
    first: libc::c_long,
    second: libc::c_long,
    action: u32,
) {
    let mut program = [
        seccomp_load(SECCOMP_DATA_NR_OFFSET),
        seccomp_jump_if_equal(seccomp_syscall_number(first), 1, 0),
        seccomp_jump_if_equal(seccomp_syscall_number(second), 0, 1),
        seccomp_return(action),
        seccomp_return(libc::SECCOMP_RET_ALLOW),
    ];
    install_seccomp_policy(&mut program);
}

pub(in crate::agent::proc) fn answer_the_wait_on_a_descriptor_with(action: u32) {
    let (target_low, target_high) = seccomp_argument_words(0);
    let mut program = [
        seccomp_load(SECCOMP_DATA_NR_OFFSET),
        seccomp_jump_if_equal(seccomp_syscall_number(libc::SYS_waitid), 0, 4),
        seccomp_load(target_high),
        seccomp_jump_if_equal(0, 0, 2),
        seccomp_load(target_low),
        seccomp_jump_if_equal(libc::P_PIDFD, 1, 0),
        seccomp_return(libc::SECCOMP_RET_ALLOW),
        seccomp_return(action),
    ];
    install_seccomp_policy(&mut program);
}

/// A wait by number whose options are anything but `WNOHANG`.
/// The mirror of `answer_a_wait_by_number_with_options_with`, and the
/// policy the abandoning teardowns are held to now that their wait is
/// polled rather than blocked in: a wait that went back to blocking
/// passes `0` here and is fatal.
pub(in crate::agent::proc) fn answer_a_wait_by_number_polling_for_nothing_with(action: u32) {
    let (options_low, _) = seccomp_argument_words(2);
    let polling = u32::try_from(libc::WNOHANG).expect("WNOHANG fits the kernel's field");
    let mut program = [
        seccomp_load(SECCOMP_DATA_NR_OFFSET),
        seccomp_jump_if_equal(seccomp_syscall_number(libc::SYS_wait4), 0, 2),
        seccomp_load(options_low),
        seccomp_jump_if_equal(polling, 0, 1),
        seccomp_return(libc::SECCOMP_RET_ALLOW),
        seccomp_return(action),
    ];
    install_seccomp_policy(&mut program);
}

fn seccomp_jump_if_set(k: u32, jt: u8, jf: u8) -> libc::sock_filter {
    seccomp_instruction(libc::BPF_JMP | libc::BPF_JSET | libc::BPF_K, jt, jf, k)
}

pub(in crate::agent::proc) fn answer_a_wait_by_number_that_would_block_with(action: u32) {
    let (options_low, _) = seccomp_argument_words(2);
    let polling = u32::try_from(libc::WNOHANG).expect("WNOHANG fits the kernel's field");
    let mut program = [
        seccomp_load(SECCOMP_DATA_NR_OFFSET),
        seccomp_jump_if_equal(seccomp_syscall_number(libc::SYS_wait4), 0, 2),
        seccomp_load(options_low),
        seccomp_jump_if_set(polling, 0, 1),
        seccomp_return(libc::SECCOMP_RET_ALLOW),
        seccomp_return(action),
    ];
    install_seccomp_policy(&mut program);
}

pub(in crate::agent::proc) fn answer_a_wait_by_number_with_options_with(action: u32) {
    let (options_low, _) = seccomp_argument_words(2);
    let mut program = [
        seccomp_load(SECCOMP_DATA_NR_OFFSET),
        seccomp_jump_if_equal(seccomp_syscall_number(libc::SYS_wait4), 0, 2),
        seccomp_load(options_low),
        seccomp_jump_if_equal(0, 0, 1),
        seccomp_return(libc::SECCOMP_RET_ALLOW),
        seccomp_return(action),
    ];
    install_seccomp_policy(&mut program);
}

pub(in crate::agent::proc) fn answer_a_wait_by_number_with_a_status_pointer_with(action: u32) {
    let (status_low, status_high) = seccomp_argument_words(1);
    let mut program = [
        seccomp_load(SECCOMP_DATA_NR_OFFSET),
        seccomp_jump_if_equal(seccomp_syscall_number(libc::SYS_wait4), 0, 4),
        seccomp_load(status_low),
        seccomp_jump_if_equal(0, 0, 3),
        seccomp_load(status_high),
        seccomp_jump_if_equal(0, 0, 1),
        seccomp_return(libc::SECCOMP_RET_ALLOW),
        seccomp_return(action),
    ];
    install_seccomp_policy(&mut program);
}

pub(in crate::agent::proc) const IDENTITY_CALLS: [&str; 3] =
    ["clone3", "pidfd_send_signal", "waitid_on_a_descriptor"];

pub(in crate::agent::proc) fn answer_the_identity_call_with(which: &str, action: u32) {
    match which {
        "clone3" => answer_call_with(libc::SYS_clone3, action),
        "pidfd_send_signal" => answer_call_with(libc::SYS_pidfd_send_signal, action),
        "waitid_on_a_descriptor" => answer_the_wait_on_a_descriptor_with(action),
        other => panic!("no identity call is named {other}"),
    }
}

pub(in crate::agent::proc) const DEFAULT_TEARDOWN_WORDS: &str = "ending it: SIGKILL was delivered, and the wait \
                                      collected it, having already exited with status 7";

#[test]
fn a_policy_fatal_on_an_identity_call_is_not_reached_with_the_path_off() {
    for which in IDENTITY_CALLS {
        for (shape, extra) in [
            ("launch", None),
            ("ready-failure", Some(EXIT_BEFORE_READY_WITH_SEVEN)),
        ] {
            let mut vars = vec![
                ("UPSTROKE_FATAL_IDENTITY_POLICY_HELPER", which),
                ("UPSTROKE_FATAL_IDENTITY_POLICY_SHAPE", shape),
            ];
            vars.extend(extra);
            let output = run_fixture("fatal_identity_policy_helper", &vars);
            assert_fixture_succeeded(&format!("fatal-policy helper ({which}, {shape})"), &output);
        }
    }
}

#[test]
fn the_default_teardown_makes_the_waits_it_always_made() {
    for (shape, extra) in [
        ("options", Some(EXIT_BEFORE_READY_WITH_SEVEN)),
        ("status-pointer", None),
    ] {
        let mut vars = vec![("UPSTROKE_DEFAULT_WAIT_SHAPES_HELPER", shape)];
        vars.extend(extra);
        let output = run_fixture("default_wait_shapes_helper", &vars);
        assert_fixture_succeeded(&format!("default wait-shapes helper ({shape})"), &output);
    }
}

#[test]
fn a_launch_that_cannot_name_its_helper_forks_none() {
    let output = run_fixture(
        "identity_descriptor_shortage_helper",
        &[
            ("UPSTROKE_IDENTITY_DESCRIPTOR_SHORTAGE_HELPER", "1"),
            IDENTITY_ON,
        ],
    );
    assert_fixture_succeeded("identity descriptor-shortage helper", &output);
}

#[test]
fn a_host_that_refuses_clone3_fails_the_launch_with_the_path_on_and_forks_nothing() {
    let output = run_fixture(
        "identity_clone_refused_helper",
        &[("UPSTROKE_IDENTITY_CLONE_REFUSED_HELPER", "1"), IDENTITY_ON],
    );
    assert_fixture_succeeded("identity clone-refused helper", &output);
}

#[test]
fn a_signal_the_host_refuses_through_the_identity_is_neither_retried_by_number_nor_waited_for() {
    for answer in ["EPERM", "ESRCH"] {
        let output = run_fixture(
            "identity_signal_refused_helper",
            &[
                ("UPSTROKE_IDENTITY_SIGNAL_REFUSED_HELPER", answer),
                ("UPSTROKE_TEST_REAPER_READY_DELAY_MS", "3000"),
                IDENTITY_ON,
            ],
        );
        assert_fixture_succeeded(
            &format!("identity signal-refused helper ({answer})"),
            &output,
        );
    }
}

#[test]
fn a_wait_the_host_refuses_through_the_identity_is_not_retried_by_number() {
    for answer in ["EPERM", "ECHILD"] {
        let output = run_fixture(
            "identity_wait_refused_helper",
            &[
                ("UPSTROKE_IDENTITY_WAIT_REFUSED_HELPER", answer),
                EXIT_BEFORE_READY_WITH_SEVEN,
                IDENTITY_ON,
            ],
        );
        assert_fixture_succeeded(&format!("identity wait-refused helper ({answer})"), &output);
    }
}

#[test]
fn the_path_on_makes_no_wait_by_number_and_opens_no_descriptor_after_the_fork() {
    for (shape, extra) in [
        ("launch", None),
        ("ready-failure", Some(EXIT_BEFORE_READY_WITH_SEVEN)),
    ] {
        let mut vars = vec![("UPSTROKE_IDENTITY_CALL_SET_HELPER", shape), IDENTITY_ON];
        vars.extend(extra);
        let output = run_fixture("identity_call_set_helper", &vars);
        assert_fixture_succeeded(&format!("identity call-set helper ({shape})"), &output);
    }
}

/// Refuse `fcntl` on one descriptor number with `EPERM`, and answer
/// every other call as the kernel does.
pub(in crate::agent::proc) fn refuse_fcntl_on(fd: libc::c_int) {
    let (fd_low, fd_high) = seccomp_argument_words(0);
    let fd = u32::try_from(fd).expect("a descriptor fits the argument word");
    let mut program = [
        seccomp_load(SECCOMP_DATA_NR_OFFSET),
        seccomp_jump_if_equal(seccomp_syscall_number(libc::SYS_fcntl), 0, 4),
        seccomp_load(fd_high),
        seccomp_jump_if_equal(0, 0, 2),
        seccomp_load(fd_low),
        seccomp_jump_if_equal(fd, 1, 0),
        seccomp_return(libc::SECCOMP_RET_ALLOW),
        seccomp_return(seccomp_refuse_with(libc::EPERM)),
    ];
    install_seccomp_policy(&mut program);
}

#[test]
fn the_end_of_an_aborted_guard_is_what_its_kill_and_its_wait_answered() {
    for (answer, extra) in [
        ("delivered", None),
        ("EPERM", None),
        ("ESRCH", None),
        ("wait-with-status-refused", None),
        ("wait-with-status-killed", None),
        ("identity", Some(IDENTITY_ON)),
    ] {
        let mut vars = vec![("UPSTROKE_GUARD_ABORT_END_HELPER", answer)];
        vars.extend(extra);
        let output = run_fixture("guard_abort_end_helper", &vars);
        assert_fixture_succeeded(&format!("guard abort-end helper ({answer})"), &output);
    }
}

#[test]
fn a_guard_whose_descriptors_cannot_be_configured_reports_its_end() {
    for (answer, extra) in [
        ("delivered", None),
        ("EPERM", None),
        ("ESRCH", None),
        ("wait-with-status-refused", None),
        ("wait-with-status-killed", None),
        ("identity", Some(IDENTITY_ON)),
    ] {
        let mut vars = vec![("UPSTROKE_GUARD_DESCRIPTOR_FAILURE_END_HELPER", answer)];
        vars.extend(extra);
        let output = run_fixture("guard_descriptor_failure_end_helper", &vars);
        assert_fixture_succeeded(
            &format!("guard descriptor-failure end helper ({answer})"),
            &output,
        );
    }
}

/// A guard that is alive when it is given up on is ended by the signal
/// and not by its pipes closing under it. With the identity path off,
/// `abort-setup` and `descriptor-failure` ask for no exit status, so
/// nothing could be read there, and they run with the path on only.
/// Every shape runs, and the failures are reported together.
#[test]
fn a_guard_that_is_alive_when_it_is_given_up_on_is_ended_by_the_signal() {
    let mut failures = Vec::new();
    for (shape, extra) in [
        ("ready-failure", None),
        ("ready-failure", Some(IDENTITY_ON)),
        ("abort-setup", Some(IDENTITY_ON)),
        ("descriptor-failure", Some(IDENTITY_ON)),
    ] {
        let mut vars = vec![("UPSTROKE_GUARD_ENDING_ORDER_HELPER", shape)];
        vars.extend(extra);
        let output = run_fixture("guard_ending_order_helper", &vars);
        if !output.status.success() {
            let path = if extra.is_some() { "on" } else { "off" };
            failures.push(format!(
                "guard ending-order helper ({shape}, identity path {path}): status {}\n{}\n{}",
                output.status,
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// The wall-clock deadline for a fixture whose every wait by number
/// is answered `EINTR`: a retry that lost its bound must FAIL here,
/// never hang CI.
///
/// **Fixed, and deliberately not derived from
/// `INTERRUPTED_WAIT_ATTEMPTS`.** A deadline computed from the constant
/// it guards moves when that constant moves. Measured: a first version
/// of this took `60ms × INTERRUPTED_WAIT_ATTEMPTS`, and against a
/// mutation that set the bound to `u32::MAX` — round 4's shape — the
/// deadline grew to years while the exhausted wait ran for 301s, so
/// both drivers passed a tree whose retry was effectively unbounded.
/// Against this fixed one they fail inside a minute.
const INTERRUPTED_WAIT_DEADLINE: Duration = Duration::from_secs(60);

/// What exhausting the bound is allowed to cost, asserted inside the
/// fixture so a failure names the retry rather than the fixture's own
/// startup. `INTERRUPTED_WAIT_ATTEMPTS` refused waits cost single-digit
/// milliseconds; this is a fixed ceiling for the same reason the
/// deadline above is one.
pub(in crate::agent::proc) const AN_EXHAUSTED_ENDING_RETURNS_WITHIN: Duration =
    Duration::from_secs(10);

#[test]
fn a_descriptor_failure_whose_wait_is_interrupted_reports_that_and_returns() {
    run_fixture_within(
        "guard_descriptor_failure_interrupted_wait_helper",
        &[(
            "UPSTROKE_GUARD_DESCRIPTOR_FAILURE_INTERRUPTED_WAIT_HELPER",
            "1",
        )],
        INTERRUPTED_WAIT_DEADLINE,
    );
}

#[test]
fn an_aborted_guard_whose_waits_are_all_interrupted_reports_that_and_returns() {
    run_fixture_within(
        "guard_abort_interrupted_wait_helper",
        &[("UPSTROKE_GUARD_ABORT_INTERRUPTED_WAIT_HELPER", "1")],
        INTERRUPTED_WAIT_DEADLINE,
    );
}

/// What a bounded ending of a helper that will not die is allowed to
/// cost, asserted inside the fixture so a failure names the ending
/// rather than the fixture's own startup.
///
/// **Fixed, and deliberately not derived from `HELPER_END_BUDGET`.**
/// A ceiling computed from the budget it guards moves when the budget
/// moves: a budget raised to a year would be checked against a year
/// and pass, which is the defect
/// `INTERRUPTED_WAIT_DEADLINE` records for the retry bound beside it.
/// Against this fixed one, a raised budget fails here.
pub(in crate::agent::proc) const A_BOUNDED_ENDING_RETURNS_WITHIN: Duration =
    Duration::from_secs(10);

/// The wall-clock deadline for a fixture whose ending must *return*:
/// an ending that lost its bound must FAIL here, never hang CI. Fixed
/// for the same reason `INTERRUPTED_WAIT_DEADLINE` is.
const A_BOUNDED_ENDING_DEADLINE: Duration = Duration::from_secs(60);

/// How long the acknowledged-exit wait must still be blocking before
/// this suite will believe it is unbounded. Longer than
/// `HELPER_END_BUDGET` by enough that a wait which had taken that
/// budget would have returned several times over, and fixed rather
/// than computed from it so that raising the budget does not raise
/// this with it.
pub(in crate::agent::proc) const THE_CARVE_OUT_IS_STILL_WAITING_AFTER: Duration =
    Duration::from_secs(6);

/// A seccomp action that answers a call **successfully without making
/// it**: `SECCOMP_RET_ERRNO` with a zero datum, which the kernel turns
/// into a return of `-0`. Applied to `kill` it is the finding's own
/// case and not an approximation of it — the caller reads a delivered
/// `SIGKILL` and the helper does not die, exactly as it does not when
/// it is in uninterruptible I/O with the signal pending. `EPERM` would
/// be a different case: there the caller has a refused signal to read.
pub(in crate::agent::proc) fn seccomp_succeed_without_acting() -> u32 {
    libc::SECCOMP_RET_ERRNO
}

#[test]
fn an_ending_returns_within_its_budget_when_the_helper_will_not_die() {
    for shape in [
        "ready-failure",
        "descriptor-failure",
        "abort-setup",
        "reaper-abandon",
        "identity",
    ] {
        run_a_stand_in_fixture(
            "ending_a_helper_that_will_not_die_helper",
            "UPSTROKE_ENDING_A_HELPER_THAT_WILL_NOT_DIE_HELPER",
            shape,
        );
    }
}

/// Run one shape of a fixture that leaves a live stand-in behind on
/// purpose, then hold the obligation that takes on: once the fixture
/// has exited, the stand-in it recorded is gone too. The record is
/// named for the fixture as well as the shape, because drivers run
/// side by side in one process and two fixtures share shape names.
fn run_a_stand_in_fixture(fixture: &str, variable: &str, shape: &str) {
    let parent = std::env::temp_dir();
    let tree = match crate::rundir::scratch_tree::acquire(&parent, "stand-in") {
        Ok(tree) => tree,
        Err(refusal) => panic!(
            "a scratch tree for `stand-in` under {}: {refusal:?}",
            parent.display()
        ),
    };
    let record = tree.path().join(format!("{fixture}-{shape}.pid"));
    let path = record.to_str().expect("a UTF-8 temporary path");
    run_fixture_within(
        fixture,
        &[(variable, shape), ("UPSTROKE_STAND_IN_PID_PATH", path)],
        A_BOUNDED_ENDING_DEADLINE,
    );
    let recorded = std::fs::read_to_string(&record)
        .unwrap_or_else(|error| panic!("read the {shape} stand-in's pid: {error}"));
    let stand_in: libc::pid_t = recorded
        .trim()
        .parse()
        .unwrap_or_else(|error| panic!("the {shape} stand-in's pid: {error}"));
    // The obligation the bound takes on: a helper left behind is the
    // exiting process's to shed, not a leak into the run.
    assert_the_process_is_gone(stand_in, &format!("the {fixture} {shape} stand-in"));
}

#[test]
fn the_acknowledged_exit_wait_after_cleanup_or_cancel_is_still_unbounded() {
    for witness in ["shape-cleanup", "shape-cancel", "syscall"] {
        run_fixture_within(
            "the_acknowledged_exit_wait_is_unbounded_helper",
            &[("UPSTROKE_ACKNOWLEDGED_EXIT_WAIT_HELPER", witness)],
            A_BOUNDED_ENDING_DEADLINE,
        );
    }
}

#[test]
fn a_cleanup_the_reaper_did_not_acknowledge_returns_within_its_budget() {
    for shape in ["no-answer", "refused", "unwritable", "identity", "finish"] {
        run_a_stand_in_fixture(
            "unacknowledged_cleanup_helper",
            "UPSTROKE_UNACKNOWLEDGED_CLEANUP_HELPER",
            shape,
        );
    }
}

/// A wait on a descriptor whose options are anything but `options`.
/// The descriptor's twin of `answer_a_wait_by_number_with_options_with`:
/// a `waitid` on any other id type, and every other call, is answered
/// as the kernel does.
pub(in crate::agent::proc) fn answer_a_wait_on_a_descriptor_with_options_other_than(
    options: libc::c_int,
    action: u32,
) {
    let (target_low, target_high) = seccomp_argument_words(0);
    let (options_low, _) = seccomp_argument_words(3);
    let options = u32::try_from(options).expect("wait options fit the kernel's field");
    let mut program = [
        seccomp_load(SECCOMP_DATA_NR_OFFSET),
        seccomp_jump_if_equal(seccomp_syscall_number(libc::SYS_waitid), 0, 6),
        seccomp_load(target_high),
        seccomp_jump_if_equal(0, 0, 4),
        seccomp_load(target_low),
        seccomp_jump_if_equal(libc::P_PIDFD, 0, 2),
        seccomp_load(options_low),
        seccomp_jump_if_equal(options, 0, 1),
        seccomp_return(libc::SECCOMP_RET_ALLOW),
        seccomp_return(action),
    ];
    install_seccomp_policy(&mut program);
}

/// A process group no reaper can have registered: no pid Linux issues
/// is this large.
pub(in crate::agent::proc) const A_GROUP_NO_REAPER_REGISTERED: libc::pid_t = libc::pid_t::MAX;

#[test]
fn each_helper_wait_passes_the_options_documented_for_it() {
    for (shape, extra) in [
        ("acknowledged-through-identity", None),
        ("unacknowledged-cleanup-through-identity", None),
        (
            "abandoned-through-identity",
            Some(EXIT_BEFORE_READY_WITH_SEVEN),
        ),
        ("acknowledged-by-number", None),
        ("unacknowledged-cleanup-by-number", None),
        ("abandoned-by-number", Some(EXIT_BEFORE_READY_WITH_SEVEN)),
    ] {
        let mut vars = vec![("UPSTROKE_HELPER_WAIT_OPTIONS_HELPER", shape)];
        if shape.ends_with("-through-identity") {
            vars.push(IDENTITY_ON);
        }
        vars.extend(extra);
        run_fixture_within(
            "helper_wait_options_helper",
            &vars,
            A_BOUNDED_ENDING_DEADLINE,
        );
    }
}
