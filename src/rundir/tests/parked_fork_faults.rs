#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

#[cfg(unix)]
use super::*;

/// Collect `child`, a process this one spawned and still owns, within
/// `bound`: `try_wait` -- one `waitpid` with `WNOHANG` -- every 5 ms, each rest
/// one `nanosleep` capped at what is left of the bound ([`rest_within`]).
/// Its status, or `None` for a child not collected by the end of the bound.
/// Through the `Child`, so that a child std has already collected is
/// answered from std's record and no number is waited on twice.
#[cfg(unix)]
pub(super) fn try_collect_within(
    child: &mut std::process::Child,
    bound: Duration,
) -> Option<std::process::ExitStatus> {
    let deadline = Instant::now() + bound;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Some(status),
            Ok(None) => {}
            Err(_) => return None,
        }
        let reading = Instant::now();
        if reading >= deadline {
            return None;
        }
        rest_within(
            Duration::from_millis(5),
            deadline.saturating_duration_since(reading),
        );
    }
}
/// Run `act` on a thread of its own and wait for its answer within `bound`:
/// the test's failure bound around a step that must itself be bounded, so a
/// step that is not fails the test instead of hanging it. The thread's
/// handle comes back with the answer, or with the timeout, for the caller to
/// unblock and join; the thread's send is best effort by design, because a
/// caller whose bound ran out reports that bound and not the late answer.
#[cfg(unix)]
pub(super) fn on_a_thread_within<T: Send + 'static>(
    bound: Duration,
    act: impl FnOnce() -> T + Send + 'static,
) -> (
    Result<T, std::sync::mpsc::RecvTimeoutError>,
    std::thread::JoinHandle<()>,
) {
    let (sender, receiver) = std::sync::mpsc::channel();
    let handle = std::thread::spawn(move || {
        if sender.send(act()).is_err() {
            // The caller stopped waiting: its failure bound expired and it
            // reports that, which is the outcome this late answer confirms.
        }
    });
    (receiver.recv_timeout(bound), handle)
}
/// A parked child that never reads its release -- stopped, here, so that it
/// cannot -- is killed at the end of the reap bound and collected, and the
/// release returns its status saying so. The release runs on a thread of
/// its own so that a release which blocked past every bound would fail this
/// test rather than hang it: the outer bound is the failure bound, thirty
/// times the reap bound.
///
/// The body runs in a process of its own
/// (`release-a-stopped-parked-fork-that-never-reads-its-release`,
/// [`release_a_stopped_parked_fork_that_never_reads_its_release`]), its
/// assertions this test's: on the failing path the scenario fails at the
/// failure bound and exits, its stuck thread with it, and the stopped child
/// ends with the scenario's group. The test continued the stopped child by
/// its number instead so that a blocked release could finish, and the
/// release it waited on might already have collected that number
/// (`PR320-R6-MAIN-002`).
#[cfg(unix)]
#[test]
fn a_parked_child_that_never_reads_its_release_is_killed_and_reaped_within_the_bound() {
    let text = assert_the_scenario_ran_to_its_end(
        "release-a-stopped-parked-fork-that-never-reads-its-release",
    );
    assert!(
        text.contains("released after"),
        "the release returned its status: {text}"
    );
}
/// Dropping a parked fork releases and reaps its child on the same bound: a
/// child that cannot read the release because it is stopped is killed at the
/// end of the reap bound and collected before the drop returns. In a process
/// of its own (`drop-a-stopped-parked-fork`,
/// [`drop_a_stopped_parked_fork`]), as the test above.
#[cfg(unix)]
#[test]
fn dropping_a_parked_fork_reaps_its_child_even_when_the_child_is_stopped() {
    let text = assert_the_scenario_ran_to_its_end("drop-a-stopped-parked-fork");
    assert!(
        text.contains("the child collected"),
        "the drop returned having collected the child: {text}"
    );
}
/// A release whose every observation a policy interrupts -- `wait4`
/// answering `EINTR` on the owner's thread alone, installed after the child
/// is acknowledged -- ends at its bounds instead of inside a retry of its
/// own: the owner sends the kill at the end of the reap bound and, the child
/// not collectable within another, the release panics naming the pid, the
/// signal sent and the interrupted observation (`PR320-R4-MAIN-001`,
/// `PR320-R4-REG-002`); the unwinding drop spends the same two bounds again
/// and prints. The child is live, as in REG's probe: it reads its release
/// byte and ends by itself, which its owner cannot see, so the signal
/// reaches a zombie, and the child, collected here from a thread the policy
/// does not bind, has the status of its own exit -- the owner said what it
/// observed and no more. The release runs on a thread of its own because
/// the policy is the thread's for good. Linux, for the policy.
///
/// The body runs in a process of its own
/// (`release-a-parked-fork-whose-every-observation-is-interrupted`,
/// [`release_a_parked_fork_whose_every_observation_is_interrupted`]), in a
/// group of its own, and this test holds it to having run to its end
/// ([`assert_the_scenario_ran_to_its_end`]). On the failing path the scenario
/// fails at its own bound and exits, and the wrapper's kill of its group ends
/// the child the stuck owner still holds -- the scenario's pid uncollected at
/// the kill, so no number is signalled that could have been handed out again --
/// before the group is observed empty: nothing in this process waits on, or is
/// left behind with, a thread spinning under a policy (`PR320-R5-MAIN-004`,
/// `PR320-R5-REG-004`).
#[cfg(target_os = "linux")]
#[test]
fn a_release_whose_every_observation_is_interrupted_ends_at_its_bounds_and_says_the_child_is_uncollected()
 {
    assert_the_scenario_ran_to_its_end(
        "release-a-parked-fork-whose-every-observation-is-interrupted",
    );
}
/// Dropping a parked fork whose every observation a policy interrupts
/// returns within its bounds too -- the kill sent at the end of the reap
/// bound, the collection given the reap bound again and then given up --
/// and never panics; what the drop could not do is on stderr, which
/// `dropping_a_parked_fork_whose_kill_the_os_refuses_says_so_and_what_is_left`
/// reads from a process of its own. The child is stopped, as in MAIN's
/// probe, so it cannot read its release and the kill is what ends it: its
/// status, collected here from a thread the policy does not bind, says so.
/// Linux, for the policy.
///
/// The body runs in a process of its own
/// (`drop-a-stopped-parked-fork-whose-every-observation-is-interrupted`,
/// [`drop_a_stopped_parked_fork_whose_every_observation_is_interrupted`]), in a
/// group of its own, and this test holds it to having run to its end
/// ([`assert_the_scenario_ran_to_its_end`]). On the failing path the scenario
/// fails at its own bound and exits, and the wrapper's kill of its group ends
/// the child the stuck owner still holds -- the scenario's pid uncollected at
/// the kill, so no number is signalled that could have been handed out again --
/// before the group is observed empty: nothing in this process waits on, or is
/// left behind with, a thread spinning under a policy (`PR320-R5-MAIN-004`,
/// `PR320-R5-REG-004`).
#[cfg(target_os = "linux")]
#[test]
fn dropping_a_parked_fork_whose_every_observation_is_interrupted_returns_within_its_bounds() {
    assert_the_scenario_ran_to_its_end(
        "drop-a-stopped-parked-fork-whose-every-observation-is-interrupted",
    );
}
/// A liveness observation a policy interrupts for the whole reap bound
/// fails instead of answering: `is_alive` makes an interrupted observation
/// again at the tick within the bound, and at its end panics naming the
/// pid, the bound and the interruption -- neither alive nor ended
/// (`PR320-R4-MAIN-001`, `PR320-R4-REG-002`). The fork is then dropped on
/// the same thread, bounded as the drop is, and the child, live and
/// released by that drop, is collected here from a thread the policy does
/// not bind. Linux, for the policy.
///
/// The body runs in a process of its own
/// (`observe-a-parked-fork-whose-every-observation-is-interrupted`,
/// [`observe_a_parked_fork_whose_every_observation_is_interrupted`]), in a
/// group of its own, and this test holds it to having run to its end
/// ([`assert_the_scenario_ran_to_its_end`]). On the failing path the scenario
/// fails at its own bound and exits, and the wrapper's kill of its group ends
/// the child the stuck owner still holds -- the scenario's pid uncollected at
/// the kill, so no number is signalled that could have been handed out again --
/// before the group is observed empty: nothing in this process waits on, or is
/// left behind with, a thread spinning under a policy (`PR320-R5-MAIN-004`,
/// `PR320-R5-REG-004`).
#[cfg(target_os = "linux")]
#[test]
fn a_liveness_observation_interrupted_for_the_whole_bound_fails_instead_of_answering() {
    assert_the_scenario_ran_to_its_end(
        "observe-a-parked-fork-whose-every-observation-is-interrupted",
    );
}

/// The body of
/// `parked_fork_faults::a_release_whose_every_observation_is_interrupted_ends_at_its_bounds_and_says_the_child_is_uncollected`,
/// in a process of its own
/// (`release-a-parked-fork-whose-every-observation-is-interrupted`): its
/// assertions are that test's, and a failed one fails this process, which the
/// test reads.
#[cfg(target_os = "linux")]
pub(super) fn release_a_parked_fork_whose_every_observation_is_interrupted() {
    use crate::workspace_manager::fixture::ParkedFork;
    use std::os::fd::AsRawFd as _;

    const BOUND: Duration = Duration::from_millis(100);
    let (pid_sender, pid_receiver) = std::sync::mpsc::channel();
    let (answered, releasing) = on_a_thread_within(BOUND * 60, move || {
        let anchor = File::open("/dev/null").expect("a descriptor for the fork to keep");
        let parked = ParkedFork::holding(anchor.as_raw_fd()).reap_bound(BOUND);
        pid_sender
            .send(parked.pid())
            .expect("the test waits for the pid");
        refuse_syscall_on_this_thread(libc::SYS_wait4, libc::EINTR);
        let started = Instant::now();
        let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| parked.release()));
        (
            unwound.map_err(|payload| {
                payload
                    .downcast_ref::<String>()
                    .cloned()
                    .unwrap_or_default()
            }),
            started.elapsed(),
        )
    });
    let pid = pid_receiver
        .recv_timeout(Duration::from_secs(60))
        .expect("the fork was made and said which pid");
    // The answer is checked before the join: a thread spinning under a policy
    // that is its own for good cannot be unblocked, so a bound that ran out is
    // this scenario's failure, and the thread is left to end with this
    // process. The child does not end with it by itself -- a stopped child
    // cannot read the EOF its parent's death gives it -- and it is the
    // wrapper's kill of this process's group, made once this process has
    // exited and before its collection, that ends it (`PR320-R5-MAIN-004`,
    // `PR320-R5-REG-004`).
    let (released, took) = answered.expect(
        "the release returned within sixty times its reap bound; a release that makes an \
         interrupted observation again inside itself is the defect this test holds",
    );
    releasing.join().expect("the releasing thread ends");
    let message =
        released.expect_err("a release that could not observe its child is a panic, not a status");
    assert!(
        message.contains(&format!(
            "release the parked child {pid}: the parked child {pid} was sent SIGKILL at the end \
             of {BOUND:?} and not collected within another {BOUND:?}; unobserved, the last \
             observation answering: "
        )) && message.contains("(os error 4)"),
        "the panic names the pid, the signal sent, the second bound and the interruption: \
         {message}"
    );
    assert!(
        took >= BOUND * 2 && took < BOUND * 60,
        "the release spent the reap bound, then the reap bound again after the kill, and \
         returned: {took:?}"
    );
    let status = collect_child_within(pid, Duration::from_secs(5))
        .expect("the child is this test's to collect once its owner gave up");
    assert_eq!(
        status.code(),
        Some(0),
        "the child read its release and ended by itself, unseen by its owner: {status:?}"
    );
    assert!(is_reaped(pid), "and is collected now");
}

/// The body of
/// `parked_fork_faults::dropping_a_parked_fork_whose_every_observation_is_interrupted_returns_within_its_bounds`,
/// in a process of its own
/// (`drop-a-stopped-parked-fork-whose-every-observation-is-interrupted`): its
/// assertions are that test's, and a failed one fails this process, which the
/// test reads.
#[cfg(target_os = "linux")]
pub(super) fn drop_a_stopped_parked_fork_whose_every_observation_is_interrupted() {
    use crate::workspace_manager::fixture::ParkedFork;
    use std::os::fd::AsRawFd as _;
    use std::os::unix::process::ExitStatusExt as _;

    const BOUND: Duration = Duration::from_millis(100);
    let (pid_sender, pid_receiver) = std::sync::mpsc::channel();
    let (dropped, dropping) = on_a_thread_within(BOUND * 60, move || {
        let anchor = File::open("/dev/null").expect("a descriptor for the fork to keep");
        let parked = ParkedFork::holding(anchor.as_raw_fd()).reap_bound(BOUND);
        stop_parked_child(parked.pid());
        pid_sender
            .send(parked.pid())
            .expect("the test waits for the pid");
        refuse_syscall_on_this_thread(libc::SYS_wait4, libc::EINTR);
        let started = Instant::now();
        drop(parked);
        started.elapsed()
    });
    let pid = pid_receiver
        .recv_timeout(Duration::from_secs(60))
        .expect("the fork was made and said which pid");
    // The answer is checked before the join: a thread spinning under a policy
    // that is its own for good cannot be unblocked, so a bound that ran out is
    // this scenario's failure, and the thread is left to end with this
    // process. The child does not end with it by itself -- a stopped child
    // cannot read the EOF its parent's death gives it -- and it is the
    // wrapper's kill of this process's group, made once this process has
    // exited and before its collection, that ends it (`PR320-R5-MAIN-004`,
    // `PR320-R5-REG-004`).
    let took = dropped.expect(
        "the drop returned within sixty times its reap bound; a drop that makes an interrupted \
         observation again inside itself is the defect this test holds",
    );
    dropping.join().expect("the dropping thread ends");
    assert!(
        took >= BOUND * 2 && took < BOUND * 60,
        "the drop spent the reap bound, then the reap bound again after the kill, and returned: \
         {took:?}"
    );
    let status = collect_child_within(pid, Duration::from_secs(5))
        .expect("the killed child is this test's to collect once its owner gave up");
    assert_eq!(
        status.signal(),
        Some(libc::SIGKILL),
        "the child was killed at the end of the reap bound: {status:?}"
    );
    assert!(is_reaped(pid), "and is collected now");
}

/// The body of
/// `parked_fork_faults::a_liveness_observation_interrupted_for_the_whole_bound_fails_instead_of_answering`,
/// in a process of its own
/// (`observe-a-parked-fork-whose-every-observation-is-interrupted`): its
/// assertions are that test's, and a failed one fails this process, which the
/// test reads.
#[cfg(target_os = "linux")]
pub(super) fn observe_a_parked_fork_whose_every_observation_is_interrupted() {
    use crate::workspace_manager::fixture::ParkedFork;
    use std::os::fd::AsRawFd as _;

    const BOUND: Duration = Duration::from_millis(100);
    let (pid_sender, pid_receiver) = std::sync::mpsc::channel();
    let (answered, observing) = on_a_thread_within(BOUND * 60, move || {
        let anchor = File::open("/dev/null").expect("a descriptor for the fork to keep");
        let parked = ParkedFork::holding(anchor.as_raw_fd()).reap_bound(BOUND);
        pid_sender
            .send(parked.pid())
            .expect("the test waits for the pid");
        refuse_syscall_on_this_thread(libc::SYS_wait4, libc::EINTR);
        let started = Instant::now();
        let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| parked.is_alive()));
        let took = started.elapsed();
        drop(parked);
        (
            unwound.map_err(|payload| {
                payload
                    .downcast_ref::<String>()
                    .cloned()
                    .unwrap_or_default()
            }),
            took,
        )
    });
    let pid = pid_receiver
        .recv_timeout(Duration::from_secs(60))
        .expect("the fork was made and said which pid");
    // The answer is checked before the join: a thread spinning under a policy
    // that is its own for good cannot be unblocked, so a bound that ran out is
    // this scenario's failure, and the thread is left to end with this
    // process. The child does not end with it by itself -- a stopped child
    // cannot read the EOF its parent's death gives it -- and it is the
    // wrapper's kill of this process's group, made once this process has
    // exited and before its collection, that ends it (`PR320-R5-MAIN-004`,
    // `PR320-R5-REG-004`).
    let (answer, took) = answered.expect(
        "the observation returned within sixty times its reap bound; one that makes an \
         interrupted observation again forever is the defect this test holds",
    );
    observing.join().expect("the observing thread ends");
    let message = answer
        .expect_err("an observation interrupted for the whole bound is a failure, not an answer");
    assert!(
        message.contains(&format!(
            "waitpid({pid}, WNOHANG) was interrupted at every observation for {BOUND:?}"
        )) && message.contains("(os error 4)"),
        "the panic names the pid, the bound and the interruption: {message}"
    );
    assert!(
        took >= BOUND && took < BOUND * 60,
        "the observation spent its bound and no more: {took:?}"
    );
    let status = collect_child_within(pid, Duration::from_secs(5))
        .expect("the child is this test's to collect once its owner gave up");
    assert_eq!(
        status.code(),
        Some(0),
        "the child read the release the drop wrote and ended by itself: {status:?}"
    );
    assert!(is_reaped(pid), "and is collected now");
}

/// Run `scenario` in a process of its own and hold it to having run to its
/// end: exit 0, which the scenario's assertions give only when all of them
/// held, and the wrapper's notes saying that the scenario's group was killed
/// or found empty and then observed empty, so that whatever the scenario
/// left -- a child a refused kill left stopped, or one a stuck owner still
/// held when the scenario failed -- has ended with the group; and the
/// lifeline's readings, taken before the text was returned, saying that
/// every process of the scenario had exited when the wrapper returned and
/// that the cut which followed left nothing ([`run_parked_fork_scenario`]).
/// The scenario's text, the wrapper's notes and the lifeline's with it, is in
/// every message, and is returned for the caller's own assertions.
#[cfg(unix)]
pub(super) fn assert_the_scenario_ran_to_its_end(scenario: &str) -> String {
    let (status, text) = run_parked_fork_scenario(scenario);
    assert!(
        status.is_some_and(|status| status.success()),
        "the scenario `{scenario}`, in a process of its own, ran to its end: {status:?}\n{text}"
    );
    assert!(
        (text.contains("the scenario's process group was killed")
            || text.contains("the scenario's process group was already empty"))
            && text.contains("the scenario's group was empty"),
        "and the wrapper ended its group and observed it empty: {text}"
    );
    assert!(
        every_process_had_exited_when_the_wrapper_returned(&text),
        "and every process of the scenario had exited when the wrapper returned: {text}"
    );
    assert!(
        the_cut_ended_everything(&text),
        "and the lifeline's cut left nothing: {text}"
    );
    text
}
/// A scenario whose owner never answers fails at its own bound, and the
/// stopped child that owner still holds ends with the scenario's group: in a
/// process of its own
/// (`fail-at-the-bound-holding-a-stopped-child-on-a-worker-that-never-answers`),
/// a worker holds a parked fork whose child is stopped and never answers,
/// as the owner's worker under a first-bad mutation spins, and the scenario
/// fails at its bound and exits with the child held. The wrapper then kills
/// the scenario's group -- the scenario uncollected at the kill, so the
/// group id is still its own -- and the child, which could read neither a
/// release nor an EOF, has ended when the wrapper returns. This is the
/// failing path of the three interruption regressions above, held without a
/// mutation: a bounded failure that leaves no child (`PR320-R5-MAIN-004`,
/// `PR320-R5-REG-004`). Whether the child had ended when the wrapper
/// returned is the lifeline's reading, taken before this test's assertions
/// and before the cut that ends whatever the wrapper left, through the
/// group's warden rather than by the child's number (`PR320-R6-MAIN-002`).
/// Linux, for the policy the three regressions stand behind.
#[cfg(target_os = "linux")]
#[test]
fn a_scenario_whose_owner_never_answers_fails_at_its_bound_and_its_stopped_child_ends_with_the_group()
 {
    let (status, text) = run_parked_fork_scenario(
        "fail-at-the-bound-holding-a-stopped-child-on-a-worker-that-never-answers",
    );
    let child = descendants_named_in(&text, 1)
        .first()
        .copied()
        .expect("the scenario named its child");
    let ended = every_process_had_exited_when_the_wrapper_returned(&text);
    assert_eq!(
        status.and_then(|status| status.code()),
        Some(101),
        "the scenario failed at its own bound, as the failing path it stands for does: \
         {status:?}\n{text}"
    );
    assert!(
        text.contains("the worker answered within its bound"),
        "with its own bounded failure: {text}"
    );
    assert!(
        text.contains("the scenario's process group was killed")
            && text.contains("the scenario's group was empty"),
        "the wrapper killed the scenario's group and observed it empty: {text}"
    );
    assert!(
        ended,
        "the stopped child the stuck worker held, {child}, had ended when the wrapper returned: \
         {text}"
    );
    assert!(
        the_cut_ended_everything(&text),
        "and the lifeline's cut left nothing of the scenario: {text}"
    );
}
/// A parked fork's drop whose kill and every write to stderr a policy
/// refuses -- the kill `EPERM`, the writes `EINTR`, installed on the
/// dropping thread after the child is stopped and acknowledged, and each
/// seen in force before the drop -- returns within its bounds: it spends the
/// reap bound, meets the refused kill, tries its line once and gives up on
/// it, never making the interrupted write again (`PR320-R5-MAIN-001`,
/// `PR320-R5-REG-001`). The line reaches no one, and the child is left
/// stopped, as a refused kill leaves it; the wrapper's kill of the
/// scenario's group ends it. In a process of its own
/// (`drop-a-parked-fork-whose-kill-and-stderr-writes-are-refused`): a drop
/// that retried would spin on a thread nothing can unblock. Linux, for the
/// policy.
#[cfg(target_os = "linux")]
#[test]
fn a_parked_forks_drop_whose_kill_and_every_stderr_write_are_refused_returns_within_its_bounds() {
    let text = assert_the_scenario_ran_to_its_end(
        "drop-a-parked-fork-whose-kill-and-stderr-writes-are-refused",
    );
    let pid = descendants_named_in(&text, 1)
        .first()
        .copied()
        .expect("the scenario named its fork");
    assert!(
        text.lines().any(|line| line.ends_with("left=T")),
        "the refused kill left the child stopped after the drop: {text}"
    );
    assert!(
        !text.contains(&format!("[the parked child {pid} ")),
        "the drop's line met the refused writes and reached no one: {text}"
    );
    assert!(
        every_process_had_exited_when_the_wrapper_returned(&text),
        "the stopped child the refused kill left, {pid}, had ended with the scenario's group \
         when the wrapper returned: {text}"
    );
}
/// A parked fork's drop whose kill a policy refuses and whose every write to
/// stderr answers `EIO` neither panics nor aborts: dropped plainly it
/// returns within its bounds, and dropped by a caller already unwinding from
/// a failure of its own it lets that unwinding reach the caller's catch, a
/// second panic being an abort (`PR320-R5-MAIN-001`). In a process of its
/// own (`drop-parked-forks-whose-kill-is-refused-and-stderr-answers-eio`),
/// whose abort this test would read as a signal; both children are left
/// stopped by the refused kills and end with the scenario's group. Linux,
/// for the policy.
#[cfg(target_os = "linux")]
#[test]
fn a_parked_forks_drop_whose_stderr_answers_errors_neither_panics_nor_aborts_an_unwinding_caller() {
    let text = assert_the_scenario_ran_to_its_end(
        "drop-parked-forks-whose-kill-is-refused-and-stderr-answers-eio",
    );
    assert!(
        text.lines()
            .any(|line| line.contains("unwound and caught") && line.ends_with("left=T T")),
        "both drops returned, the second through the caught unwinding, and left their children \
         stopped: {text}"
    );
    let children = descendants_named_in(&text, 2);
    assert!(
        every_process_had_exited_when_the_wrapper_returned(&text),
        "the stopped children the refused kills left, {children:?}, had ended with the \
         scenario's group when the wrapper returned: {text}"
    );
}
/// A scenario owner's drop whose kill and every write to stderr a policy
/// refuses (`EPERM`, `EINTR`) returns within its bounds: the leader, which
/// exited by itself, is collected, the refusal noted, and the line the drop
/// tries once reaches no one; the print macro it replaces retried the
/// interrupted write forever (`PR320-R5-MAIN-001`, `PR320-R5-REG-001`). In a
/// process of its own
/// (`drop-a-scenario-owner-whose-kill-and-stderr-writes-are-refused`), the
/// member of the owned group ended first so that nothing is left whatever
/// the drop does. Linux, for the policy.
#[cfg(target_os = "linux")]
#[test]
fn a_scenario_owners_drop_whose_kill_and_every_stderr_write_are_refused_returns_within_its_bounds()
{
    let text = assert_the_scenario_ran_to_its_end(
        "drop-a-scenario-owner-whose-kill-and-stderr-writes-are-refused",
    );
    let leader = text
        .lines()
        .find_map(|line| line.strip_prefix("leader="))
        .and_then(|pid| pid.trim().parse::<libc::pid_t>().ok())
        .expect("the scenario named the leader its owner held");
    assert!(
        text.contains(&format!("dropped the owner of {leader} after")),
        "the drop returned: {text}"
    );
    assert!(
        !text.contains(&format!("[the scenario process {leader} was dropped")),
        "the drop's line met the refused writes and reached no one: {text}"
    );
}
/// A scenario owner's drop whose kill a policy refuses and whose every write
/// to stderr answers `EIO` does not panic: the print macro it replaces
/// panicked on the failed write (`PR320-R5-REG-002`, `PR320-R5-MAIN-001`).
/// In a process of its own
/// (`drop-a-scenario-owner-whose-kill-is-refused-and-stderr-answers-eio`).
/// Linux, for the policy.
#[cfg(target_os = "linux")]
#[test]
fn a_scenario_owners_drop_whose_stderr_answers_an_error_does_not_panic() {
    let text = assert_the_scenario_ran_to_its_end(
        "drop-a-scenario-owner-whose-kill-is-refused-and-stderr-answers-eio",
    );
    assert!(
        text.contains("dropped the owner of"),
        "the drop returned: {text}"
    );
}
/// A scenario owner's drop run by the unwinding of a caller's own failure,
/// its kill refused by a policy and every write to stderr answering `EIO`,
/// lets that unwinding reach the caller's catch: the print macro it
/// replaces panicked on the failed write, and a panic while unwinding
/// aborted the process (`PR320-R5-REG-002`, `PR320-R5-MAIN-001`). In a
/// process of its own
/// (`unwind-through-a-scenario-owner-whose-kill-is-refused-and-stderr-answers-eio`),
/// whose abort this test reads as a signal. Linux, for the policy.
#[cfg(target_os = "linux")]
#[test]
fn a_scenario_owners_drop_whose_stderr_answers_an_error_does_not_abort_an_unwinding_caller() {
    let text = assert_the_scenario_ran_to_its_end(
        "unwind-through-a-scenario-owner-whose-kill-is-refused-and-stderr-answers-eio",
    );
    assert!(
        text.contains("unwound through the owner of") && text.contains("and caught it"),
        "the unwinding was caught: {text}"
    );
}
/// A scenario owner's drop whose group observation a policy interrupts at
/// every open of what it lists -- every open but a directory's answering
/// `EINTR` on the dropping thread, the refusal seen in force first --
/// returns within its bounds and says what it could and could not do: the
/// group killed, the leader collected with its status 23, and the group
/// neither observed empty nor read as empty, its members not accounted for.
/// `File::open` made the interrupted open again inside itself, and the drop
/// never came back to its bound (`PR320-R5-MAIN-002`). The drop's own kill
/// is made, so the member has ended when the drop returns. In a process of
/// its own (`drop-a-scenario-owner-whose-group-observation-opens-are-interrupted`).
/// Linux, for the policy and `/proc`.
#[cfg(target_os = "linux")]
#[test]
fn a_scenario_owners_drop_whose_group_observation_opens_are_interrupted_returns_and_says_the_group_is_unaccounted_for()
 {
    let text = assert_the_scenario_ran_to_its_end(
        "drop-a-scenario-owner-whose-group-observation-opens-are-interrupted",
    );
    let leader = text
        .lines()
        .find_map(|line| line.strip_prefix("leader="))
        .and_then(|pid| pid.trim().parse::<libc::pid_t>().ok())
        .expect("the scenario named the leader its owner held");
    assert!(
        text.contains(&format!(
            "[the scenario process {leader} was dropped by its owner with its cleanup \
             incomplete: the group was killed; the process was collected (exit status: 23); \
             the group was not observed empty within the bound:"
        )),
        "the drop said the kill, the collection and a group it did not observe empty: {text}"
    );
    assert!(
        text.contains(
            "[the scenario's group could not be observed: Interrupted system call (os error \
             4); its members are not accounted for]"
        ),
        "with the interrupted observation as it was: {text}"
    );
    let members = descendants_named_in(&text, 1);
    assert!(
        every_process_had_exited_when_the_wrapper_returned(&text),
        "the member the drop's own kill reached, {members:?}, had ended when the wrapper \
         returned: {text}"
    );
}
/// A scenario owner's observation of its group whose every step succeeds
/// but whose steps together outlast its deadline is not read as the group
/// empty. Over the real `/proc`, the owner's leader having exited 23 and been
/// collected after the owner killed its group, the group is empty; asked with
/// a 50 ms bound and a clock the test drives 10 ms a reading, the owner meets
/// its deadline inside the first pass, answers that the group was not
/// observed to its end and notes its members as not accounted for -- and the
/// same owner asked again with the wall clock finds the group empty, so it is
/// the deadline that withheld the answer. Before, a pass took no deadline
/// and an empty answer returned before the loop read its own: finite,
/// successful steps held the owner 646 ms against a 100 ms bound and its drop
/// 3.2 s against 2 s (`PR320-R6-MAIN-001`). Linux, for `/proc`.
#[cfg(target_os = "linux")]
#[test]
fn a_scenario_owners_group_observation_whose_steps_all_succeed_but_outlast_its_deadline_is_not_read_as_empty()
 {
    const STEP: Duration = Duration::from_millis(10);
    let (mut owned, leader) = an_owner_whose_leader_exited(false);
    assert!(
        owned.kill_group(),
        "the owner kills its group, the leader {leader} still its own: {}",
        owned.text()
    );
    assert_eq!(
        owned
            .collect_within(SCENARIO_GROUP_BOUND)
            .and_then(|status| status.code()),
        Some(23),
        "the leader is collected with its own status: {}",
        owned.text()
    );
    let origin = Instant::now();
    let readings = std::cell::Cell::new(0_u32);
    let ended = owned.await_group_end_or_note_by(Duration::from_millis(50), &mut || {
        let reading = origin + STEP * readings.get();
        readings.set(readings.get() + 1);
        reading
    });
    let text = owned.text();
    assert!(
        !ended,
        "a pass that met its deadline does not say the group is empty: {text}"
    );
    assert!(
        text.contains("the scenario's group was not observed to its end within 50ms")
            && text.contains("its members are not accounted for")
            && !text.contains("the scenario's group was empty"),
        "the owner notes the unfinished pass and never an empty group: {text}"
    );
    assert!(
        readings.get() <= 7,
        "the pass stopped at its deadline, five steps of 10 ms in, not at the end of /proc: {} \
         readings",
        readings.get()
    );
    assert!(
        owned.await_group_end_or_note(SCENARIO_GROUP_BOUND),
        "the group is empty, as the wall clock's observation finds: {}",
        owned.text()
    );
}
/// A scenario owner's observation that found a member of its group running
/// and then met its deadline in a later pass notes the member as running, not
/// only the pass the deadline cut short. Over the real `/proc`, the owner's
/// leader having exited 23 and its silent member left running, asked with a
/// 1 s bound and a clock the test drives 100 µs a reading: every pass that
/// finishes finds the member running, and the pass the deadline cuts short
/// says nothing of the group. Before, that last pass was all the note said
/// -- the observation met its deadline after so many entries, after none
/// when the rest before it, capped at the deadline, left it no step to take
/// -- so an owner whose group kept a member running read as one that ran out
/// of time (the round-seven control `LC1-M1-and-no-cut`). Then the owner
/// kills its group, the leader still its own, and finds it empty. Linux, for
/// `/proc`.
#[cfg(target_os = "linux")]
#[test]
fn a_scenario_owners_group_observation_that_found_a_member_running_says_so_when_a_later_pass_meets_its_deadline()
 {
    const STEP: Duration = Duration::from_micros(100);
    let (mut owned, leader) = an_owner_whose_leader_exited(false);
    let origin = Instant::now();
    let readings = std::cell::Cell::new(0_u32);
    let ended = owned.await_group_end_or_note_by(Duration::from_secs(1), &mut || {
        let reading = origin + STEP * readings.get();
        readings.set(readings.get() + 1);
        reading
    });
    let text = owned.text();
    assert!(
        !ended,
        "a group whose member runs is not said to be empty: {text}"
    );
    assert!(
        text.contains("a member of it was still running at the last pass that finished")
            || text
                .contains("a member of the scenario's group was still running 1s after the kill"),
        "the owner notes the member it found running, not only the pass the deadline cut short: \
         {text}"
    );
    assert!(
        owned.kill_group(),
        "the owner kills its group, the leader {leader} still its own: {}",
        owned.text()
    );
    assert_eq!(
        owned
            .collect_within(SCENARIO_GROUP_BOUND)
            .and_then(|status| status.code()),
        Some(23),
        "the leader is collected with its own status: {}",
        owned.text()
    );
    assert!(
        owned.await_group_end_or_note(SCENARIO_GROUP_BOUND),
        "the group is empty after the kill: {}",
        owned.text()
    );
}
/// An observation of a process group without a signal that found a process
/// of it running and then met its deadline in a later pass reports the
/// process as running, not only the pass the deadline cut short -- the
/// observation each lifeline makes of a scenario's groups after the cut
/// ([`Lifeline::account`]). Over the real `/proc`, a scenario owner's leader
/// having exited 23, uncollected, and its silent member left running, the
/// group is observed with a 1 s bound and a clock the test drives 100 µs a
/// reading: every pass that finishes finds the member, and the report says
/// so. Before, it said only that the observation met its deadline, after 0
/// entries when the capped rest left the last pass no step to take (the
/// round-seven control `LC1-M1-and-no-cut`). Then the owner kills its group,
/// the leader still its own, and finds it empty. Linux, for `/proc`.
#[cfg(target_os = "linux")]
#[test]
fn a_group_observation_that_found_a_process_running_says_so_when_a_later_pass_meets_its_deadline() {
    const STEP: Duration = Duration::from_micros(100);
    let (mut owned, leader) = an_owner_whose_leader_exited(false);
    let origin = Instant::now();
    let readings = std::cell::Cell::new(0_u32);
    let seen = group_observed_empty_within_by(leader, Duration::from_secs(1), &mut || {
        let reading = origin + STEP * readings.get();
        readings.set(readings.get() + 1);
        reading
    });
    assert!(
        seen.as_ref().is_err_and(|why| {
            why.starts_with("a process of it was still running at the last pass that finished")
                || why == "a process of it was still running at the end of 1s"
        }),
        "the observation reports the process it found running, not only the pass the deadline \
         cut short: {seen:?}; {}",
        owned.text()
    );
    assert!(
        owned.kill_group(),
        "the owner kills its group, the leader {leader} still its own: {}",
        owned.text()
    );
    assert_eq!(
        owned
            .collect_within(SCENARIO_GROUP_BOUND)
            .and_then(|status| status.code()),
        Some(23),
        "the leader is collected with its own status: {}",
        owned.text()
    );
    assert!(
        owned.await_group_end_or_note(SCENARIO_GROUP_BOUND),
        "the group is empty after the kill: {}",
        owned.text()
    );
}
/// A parked fork's drop whose every rest a policy refuses -- `clock_nanosleep`
/// and `nanosleep` both answering `EINTR` on the dropping thread, the refusal
/// seen in force first -- still comes back to its bound between
/// observations: it spends the reap bound, kills the stopped child and
/// collects it, and returns. `std::thread::sleep` made the refused rest
/// again inside itself and the drop never reached the kill
/// (`PR320-R5-MAIN-006`). In a process of its own
/// (`drop-a-stopped-parked-fork-whose-every-rest-is-refused`), a drop that
/// never came back being a thread nothing can unblock. Linux, for the
/// policy.
#[cfg(target_os = "linux")]
#[test]
fn a_parked_forks_drop_whose_every_rest_is_refused_kills_and_collects_the_stopped_child_within_its_bounds()
 {
    let text = assert_the_scenario_ran_to_its_end(
        "drop-a-stopped-parked-fork-whose-every-rest-is-refused",
    );
    assert!(
        text.lines()
            .any(|line| line.starts_with("dropped after") && line.ends_with("the child collected")),
        "the drop killed and collected the child within its bounds: {text}"
    );
}
/// The scenario wrapper whose every rest a policy refuses still ends its
/// scenario at its bound: its loop comes back to the bound after every
/// refused rest, kills the group and accounts for it, and returns
/// (`PR320-R5-MAIN-006`, the rests of the scenario owner's own loops). In a
/// process of its own (`run-a-scenario-wrapper-whose-every-rest-is-refused`),
/// the wrapper's scenario spawned before the policy so that it is not the
/// policy's. Linux, for the policy.
#[cfg(target_os = "linux")]
#[test]
fn a_scenario_wrapper_whose_every_rest_is_refused_still_ends_its_scenario_at_its_bound() {
    let text =
        assert_the_scenario_ran_to_its_end("run-a-scenario-wrapper-whose-every-rest-is-refused");
    assert!(
        text.contains("the wrapper ended its scenario after"),
        "the wrapper returned: {text}"
    );
}
/// A wait for a run's cleanup lease whose every rest a policy refuses still
/// comes back to its bound between observations: a parked fork holds the
/// lease, and `lease_released_within`, its rests `clock_nanosleep` and
/// `nanosleep` both answering `EINTR` on the waiting thread and the refusal
/// seen in force first, reports the lease held past its 100 ms bound and
/// returns, the holder alive. `std::thread::sleep` made the refused rest
/// again inside itself, and the wait never returned (`PR320-R6-REG-001`; the
/// recovery trunks' twin of this wait holds the same in
/// `engine::topology::recover::tests::a_later_resume_through_resume_with_whose_every_rest_is_refused_reaches_production_at_its_bound`
/// and its two siblings). In a process of its own
/// (`a-lease-wait-whose-every-rest-is-refused`), a wait that never came back
/// being a thread nothing can unblock. Linux, for the policy.
#[cfg(target_os = "linux")]
#[test]
fn a_lease_wait_whose_every_rest_is_refused_returns_at_its_bound() {
    let text = assert_the_scenario_ran_to_its_end("a-lease-wait-whose-every-rest-is-refused");
    assert!(
        text.contains("the lease wait returned after"),
        "the wait returned: {text}"
    );
}
/// A readiness wait whose every rest a policy refuses still times out at its
/// bound: a producer that never publishes, and `readiness::await_signal`,
/// its rests refused on the waiting thread, the refusal seen in force first,
/// answers `TimedOut` at its 100 ms bound. `thread::sleep` made the refused
/// rest again inside itself, so the wait this pull request split out
/// (`await_signal_by`) never came back to its deadline: the same retry as the
/// lease waits' (`PR320-R6-REG-001`). In a process of its own
/// (`a-readiness-wait-whose-every-rest-is-refused`). Linux, for the policy.
#[cfg(target_os = "linux")]
#[test]
fn a_readiness_wait_whose_every_rest_is_refused_times_out_at_its_bound() {
    let text = assert_the_scenario_ran_to_its_end("a-readiness-wait-whose-every-rest-is-refused");
    assert!(
        text.contains("the readiness wait timed out after"),
        "the wait returned: {text}"
    );
}
/// A warden refuses to arm anywhere but its scenario's own group, and a
/// refusing warden signals nothing: asked for in a group its parent does not
/// lead, it refuses and the group's keeper runs on; asked for in the group
/// named as the test harness's, it refuses and its parent runs on. Every
/// scenario arms one ([`arm_this_groups_warden`]) and is not run without it,
/// so this is the other half: a warden never ends a group that is not a
/// scenario's own, and never the harness's (`PR320-R6-MAIN-002`,
/// `PR320-R6-REG-002`). The groups asked about are of the scenario's own
/// making, so that a warden that armed there anyway could end nothing else.
/// In a process of its own
/// (`a-warden-refuses-to-arm-outside-its-scenarios-own-group`). Linux.
#[cfg(target_os = "linux")]
#[test]
fn a_warden_refuses_to_arm_outside_its_scenarios_own_group_and_signals_nothing() {
    let text = assert_the_scenario_ran_to_its_end(
        "a-warden-refuses-to-arm-outside-its-scenarios-own-group",
    );
    assert!(
        text.contains("the warden refused both groups and signalled nothing"),
        "both refusals were made and read: {text}"
    );
}
#[cfg(unix)]
#[test]
fn a_late_presence_eof_still_proves_the_peer_closed_before_the_cut() {
    // Supply the late observation and the macOS shutdown answer directly.
    let late = SentinelHeldPastBound {
        bound: LEFTOVER_BOUND,
        waited: LEFTOVER_BOUND + Duration::from_millis(1),
        observations: 0,
        eof_late: true,
    };
    let not_connected = std::io::Error::from(std::io::ErrorKind::NotConnected);
    let expected_cut = Cut::NothingHeldIt(not_connected.to_string());
    let mut eof = std::io::empty();
    let leftovers = Lifeline::account_after_cut(Err(late), Err(not_connected), &mut eof, &[]);

    let first = leftovers
        .when_the_wrapper_returned
        .expect_err("the first finding still records the missed deadline");
    assert_eq!(first.to_string(), late.to_string());
    assert_eq!(leftovers.cut, Ok(expected_cut));
    assert!(leftovers.cleaned(), "{}", leftovers.notes());
}
/// A parked fork's drop whose release a policy refuses -- the send answering
/// `EINTR` on the dropping thread, the refusal seen in force first -- with
/// the child stopped, so that no EOF can release it instead, kills the child
/// at the end of the reap bound and collects it, and says so: the release
/// could not be written, and the child was killed and collected, with its
/// status. It says nothing of a child left uncollected, which it is not; a
/// drop that read the write's failure as the collection's said so
/// (`PR320-R5-MAIN-003`, `PR320-R5-REG-003`). In a process of its own
/// (`drop-a-stopped-parked-fork-whose-release-send-is-interrupted`), whose
/// stderr this test reads. Linux, for the policy.
#[cfg(target_os = "linux")]
#[test]
fn a_parked_forks_drop_whose_release_send_is_interrupted_says_the_child_was_killed_and_collected() {
    let text = assert_the_scenario_ran_to_its_end(
        "drop-a-stopped-parked-fork-whose-release-send-is-interrupted",
    );
    let pid = descendants_named_in(&text, 1)
        .first()
        .copied()
        .expect("the scenario named its fork");
    assert!(
        text.contains(&format!(
            "[the parked child {pid} could not be released by its owner's drop: Interrupted \
             system call (os error 4); it was killed at the end of 100ms and collected: signal: \
             9 (SIGKILL)]"
        )),
        "the drop said the release failed and the child was killed and collected: {text}"
    );
    assert!(
        !text.contains("left uncollected"),
        "and never that the collected child was left uncollected: {text}"
    );
}
/// A parked fork's release whose send a policy refuses (`EINTR`), the child
/// stopped so that no EOF releases it, panics saying both what failed and
/// what was done: the release could not be written, and the child was
/// killed at the end of the reap bound and collected, with its status
/// (`PR320-R5-MAIN-003`, `PR320-R5-REG-003`). In a process of its own
/// (`release-a-stopped-parked-fork-whose-release-send-is-interrupted`).
/// Linux, for the policy.
#[cfg(target_os = "linux")]
#[test]
fn a_parked_forks_release_whose_send_is_interrupted_panics_saying_the_child_was_killed_and_collected()
 {
    let text = assert_the_scenario_ran_to_its_end(
        "release-a-stopped-parked-fork-whose-release-send-is-interrupted",
    );
    assert!(
        text.contains("released: release the parked child"),
        "the release's panic was caught and read: {text}"
    );
}
/// A progressing write ends at the first answer that is not progress:
/// `write_while_progressing` asks a writer that answers an interruption
/// once and hands the interruption back, asks one that answers an error
/// once, stops at a write that takes nothing, and writes on only while each
/// write takes something -- so an interrupted or refused channel costs one
/// write and is never asked again (`PR320-R5-MAIN-001`, `PR320-R5-REG-001`).
/// Each writer answers otherwise when asked a second time, so a retry shows
/// as a second attempt, never as a hang.
#[cfg(unix)]
#[test]
fn a_progressing_write_ends_at_the_first_answer_that_is_not_progress() {
    use crate::workspace_manager::fixture::write_while_progressing;

    let line = b"[a line an owner's drop says]\n";
    let mut attempts = 0_usize;
    let mut interrupted = Writing(|bytes: &[u8]| {
        attempts += 1;
        if attempts == 1 {
            Err(std::io::Error::from(std::io::ErrorKind::Interrupted))
        } else {
            Ok(bytes.len())
        }
    });
    assert_eq!(
        write_while_progressing(&mut interrupted, line).map_err(|error| error.kind()),
        Err(std::io::ErrorKind::Interrupted),
        "the interruption is the answer"
    );
    assert_eq!(attempts, 1, "the interrupted write was not made again");

    let mut attempts = 0_usize;
    let mut failing = Writing(|bytes: &[u8]| {
        attempts += 1;
        if attempts == 1 {
            Err(std::io::Error::from_raw_os_error(libc::EIO))
        } else {
            Ok(bytes.len())
        }
    });
    assert_eq!(
        write_while_progressing(&mut failing, line).map_err(|error| error.raw_os_error()),
        Err(Some(libc::EIO)),
        "the error is the answer"
    );
    assert_eq!(attempts, 1, "the failed write was not made again");

    let mut attempts = 0_usize;
    let mut nothing = Writing(|bytes: &[u8]| {
        attempts += 1;
        if attempts == 1 {
            Ok(0)
        } else {
            Ok(bytes.len())
        }
    });
    assert_eq!(
        write_while_progressing(&mut nothing, line).map_err(|error| error.kind()),
        Err(std::io::ErrorKind::WriteZero),
        "a write that took nothing is the end"
    );
    assert_eq!(attempts, 1, "and is not made again");

    let mut attempts = 0_usize;
    let mut taken = Vec::new();
    let mut short = Writing(|bytes: &[u8]| {
        attempts += 1;
        let piece = bytes.get(..3).unwrap_or(bytes);
        taken.extend_from_slice(piece);
        Ok(piece.len())
    });
    write_while_progressing(&mut short, line).expect("every write took something");
    assert_eq!(taken, line, "the whole line, in order");
    assert_eq!(
        attempts,
        line.len().div_ceil(3),
        "one write per piece of progress and no more"
    );
}
/// The release is one write of its byte and never a second: a writer that
/// answers `Interrupted` is asked once and the interruption is the answer,
/// one that answers the byte written is asked once, and one that answers
/// nothing written is a `WriteZero`. `write_all` would ask again on the
/// interruption inside itself, outside the reap bound the owner keeps
/// (`PR320-R4-REG-002`). The actual owner meets a refused send in processes
/// of their own
/// (`a_parked_forks_drop_whose_release_send_is_interrupted_says_the_child_was_killed_and_collected`,
/// `a_parked_forks_release_whose_send_is_interrupted_panics_saying_the_child_was_killed_and_collected`);
/// here the count of attempts is driven through the writer, the interrupted
/// case on a thread of its own so that a writer asked forever fails this
/// test rather than hangs it.
#[cfg(unix)]
#[test]
fn a_release_write_is_one_attempt_whatever_the_writer_answers() {
    use crate::workspace_manager::fixture::write_release;

    let (answered, writing) = on_a_thread_within(Duration::from_secs(10), || {
        let mut attempts = 0_u32;
        let mut interrupted = Writing(|_: &[u8]| {
            attempts += 1;
            Err(std::io::Error::from(std::io::ErrorKind::Interrupted))
        });
        let answer = write_release(&mut interrupted).map_err(|error| error.kind());
        (answer, attempts)
    });
    let (answer, attempts) = answered.expect(
        "the release write returned; one that asks an interrupted writer again forever is the \
         defect this test holds",
    );
    writing.join().expect("the writing thread ends");
    assert_eq!(answer, Err(std::io::ErrorKind::Interrupted));
    assert_eq!(attempts, 1, "the interrupted write was not made again");
    let mut attempts = 0_u32;
    let mut written = Writing(|bytes: &[u8]| {
        attempts += 1;
        Ok(bytes.len())
    });
    write_release(&mut written).expect("the byte written is the release");
    assert_eq!(attempts, 1, "one write");
    let mut nothing = Writing(|_: &[u8]| Ok(0));
    assert_eq!(
        write_release(&mut nothing)
            .expect_err("nothing written is not a release")
            .kind(),
        std::io::ErrorKind::WriteZero
    );
}
/// A test that unwinds with a parked fork in scope leaves no child behind:
/// the unwinding drops the fork, which releases and collects its child.
#[cfg(unix)]
#[test]
fn a_test_that_unwinds_past_a_parked_fork_leaves_no_child_behind() {
    use crate::workspace_manager::fixture::ParkedFork;
    use std::os::fd::AsRawFd as _;

    let anchor = File::open("/dev/null").expect("a descriptor for the fork to keep");
    let pid = std::cell::Cell::new(0);
    let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let parked = ParkedFork::holding(anchor.as_raw_fd());
        pid.set(parked.pid());
        assert!(parked.is_alive(), "the parked fork is alive");
        panic!("an assertion made with the fork in scope fails");
    }));
    assert!(unwound.is_err(), "the closure unwound");
    assert_ne!(pid.get(), 0, "the fork was made before the unwinding");
    assert!(
        is_reaped(pid.get()),
        "the unwinding dropped the fork, which released and collected its child {}",
        pid.get()
    );
}
/// One BPF instruction of a seccomp policy.
#[cfg(target_os = "linux")]
fn seccomp_instruction(code: u32, jt: u8, jf: u8, k: u32) -> libc::sock_filter {
    libc::sock_filter {
        code: u16::try_from(code).expect("a BPF instruction class fits the kernel's field"),
        jt,
        jf,
        k,
    }
}
/// Load the word at `offset` of the `seccomp_data`: 0 is the syscall
/// number, 16 the low word of the first argument on a little-endian machine.
#[cfg(target_os = "linux")]
fn seccomp_load(offset: u32) -> libc::sock_filter {
    seccomp_instruction(libc::BPF_LD | libc::BPF_W | libc::BPF_ABS, 0, 0, offset)
}
/// Jump `jt` instructions when the loaded word equals `k`, `jf` otherwise.
#[cfg(target_os = "linux")]
fn seccomp_jump_if_equal(k: u32, jt: u8, jf: u8) -> libc::sock_filter {
    seccomp_instruction(libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K, jt, jf, k)
}
/// Answer the syscall with `k`: `SECCOMP_RET_ALLOW`, or `SECCOMP_RET_ERRNO`
/// carrying the errno.
#[cfg(target_os = "linux")]
fn seccomp_return(k: u32) -> libc::sock_filter {
    seccomp_instruction(libc::BPF_RET | libc::BPF_K, 0, 0, k)
}
/// A syscall number, descriptor or errno as the word a policy compares.
#[cfg(target_os = "linux")]
fn seccomp_word(value: libc::c_long) -> u32 {
    u32::try_from(value).expect("a syscall number, descriptor or errno fits the kernel's field")
}
/// Refuse the syscall `number` for this thread and every process it forks,
/// answering `errno` instead: four instructions.
#[cfg(target_os = "linux")]
pub(super) fn refuse_syscall_on_this_thread(number: libc::c_long, errno: libc::c_int) {
    let mut program = [
        seccomp_load(0),
        seccomp_jump_if_equal(seccomp_word(number), 0, 1),
        seccomp_return(libc::SECCOMP_RET_ERRNO | seccomp_word(libc::c_long::from(errno))),
        seccomp_return(libc::SECCOMP_RET_ALLOW),
    ];
    install_seccomp_policy(&mut program);
}
/// Refuse the `close` of `descriptor` for this thread and every process it
/// forks, answering `errno`, and refuse `close_range` with `ENOSYS` so that
/// a sweep reaches that close: eight instructions, the descriptor read from
/// the low word of the first argument.
#[cfg(target_os = "linux")]
pub(super) fn refuse_closing_on_this_thread(descriptor: libc::c_int, errno: libc::c_int) {
    // `seccomp_data`: the number at 0, the architecture and the instruction
    // pointer, then the six 64-bit arguments from 16; the low word of the
    // first argument is at 16 on a little-endian machine and at 20 otherwise.
    let first_argument_low = if cfg!(target_endian = "little") {
        16
    } else {
        20
    };
    let mut program = [
        seccomp_load(0),
        seccomp_jump_if_equal(seccomp_word(libc::SYS_close_range), 0, 1),
        seccomp_return(libc::SECCOMP_RET_ERRNO | seccomp_word(libc::c_long::from(libc::ENOSYS))),
        seccomp_jump_if_equal(seccomp_word(libc::SYS_close), 0, 3),
        seccomp_load(first_argument_low),
        seccomp_jump_if_equal(seccomp_word(libc::c_long::from(descriptor)), 0, 1),
        seccomp_return(libc::SECCOMP_RET_ERRNO | seccomp_word(libc::c_long::from(errno))),
        seccomp_return(libc::SECCOMP_RET_ALLOW),
    ];
    install_seccomp_policy(&mut program);
}
/// Refuse this thread's writes to descriptor 2 with `errno`, and every
/// process it forks the same; a write to any other descriptor is made. Six
/// instructions, the descriptor read from the low word of the first
/// argument.
#[cfg(target_os = "linux")]
pub(super) fn refuse_stderr_writes_on_this_thread(errno: libc::c_int) {
    let first_argument_low = if cfg!(target_endian = "little") {
        16
    } else {
        20
    };
    let mut program = [
        seccomp_load(0),
        seccomp_jump_if_equal(seccomp_word(libc::SYS_write), 0, 3),
        seccomp_load(first_argument_low),
        seccomp_jump_if_equal(seccomp_word(libc::c_long::from(libc::STDERR_FILENO)), 0, 1),
        seccomp_return(libc::SECCOMP_RET_ERRNO | seccomp_word(libc::c_long::from(errno))),
        seccomp_return(libc::SECCOMP_RET_ALLOW),
    ];
    install_seccomp_policy(&mut program);
}
/// Refuse this thread's opens of anything but a directory with `errno`, and
/// every process it forks the same: an `openat` whose flags (`args[2]`, low
/// word at byte offset 32 on little-endian or 36 on big-endian) lack
/// `O_DIRECTORY`, and on `x86_64` also an `open` (`SYS_open`) whose flags
/// (`args[1]`, low word at byte offset 24) lack `O_DIRECTORY`. A listing's
/// `opendir` sets `O_DIRECTORY` and is allowed, so a pass over `/proc` meets
/// the refusal at the opens of what it lists, which is where a retry hid
/// (`PR320-R5-MAIN-002`). Eleven instructions on `x86_64`, six on other Linux
/// architectures.
#[cfg(target_os = "linux")]
pub(super) fn refuse_nondirectory_opens_on_this_thread(errno: libc::c_int) {
    // `seccomp_data`: the number at 0, the architecture and the instruction
    // pointer, then the six 64-bit arguments from 16, so `args[1]` starts at
    // 24 and `args[2]` starts at 32; `args[2]`'s low word is at 32 on a
    // little-endian machine and at 36 otherwise.
    let third_argument_low = if cfg!(target_endian = "little") {
        32
    } else {
        36
    };
    let mut program = vec![seccomp_load(0)];
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        // On `x86_64` (little-endian), `SYS_open(path, flags, mode)` passes
        // `flags` in `args[1]`, whose low 32-bit word sits at offset 24.
        // Placed before `SYS_openat` with its own `SECCOMP_RET_ALLOW` and
        // `jf = 4` so a non-`SYS_open` call falls through to `SYS_openat`
        // with `nr` still in the accumulator, keeping every jump offset exact
        // on both `x86_64` and non-`x86_64` Linux.
        const SECOND_ARGUMENT_LOW: u32 = 24;
        program.extend([
            seccomp_jump_if_equal(seccomp_word(libc::SYS_open), 0, 4),
            seccomp_load(SECOND_ARGUMENT_LOW),
            seccomp_instruction(
                libc::BPF_JMP | libc::BPF_JSET | libc::BPF_K,
                1,
                0,
                seccomp_word(libc::c_long::from(libc::O_DIRECTORY)),
            ),
            seccomp_return(libc::SECCOMP_RET_ERRNO | seccomp_word(libc::c_long::from(errno))),
            seccomp_return(libc::SECCOMP_RET_ALLOW),
        ]);
    }
    program.extend([
        seccomp_jump_if_equal(seccomp_word(libc::SYS_openat), 0, 3),
        seccomp_load(third_argument_low),
        seccomp_instruction(
            libc::BPF_JMP | libc::BPF_JSET | libc::BPF_K,
            1,
            0,
            seccomp_word(libc::c_long::from(libc::O_DIRECTORY)),
        ),
        seccomp_return(libc::SECCOMP_RET_ERRNO | seccomp_word(libc::c_long::from(errno))),
        seccomp_return(libc::SECCOMP_RET_ALLOW),
    ]);
    install_seccomp_policy(&mut program);
}
/// Refuse both `clock_nanosleep` and `nanosleep` for this thread and every
/// process it forks, answering `errno` instead: five instructions. glibc's
/// `nanosleep` dispatches through `clock_nanosleep`, whereas musl uses
/// `nanosleep` directly, so matching both covers either libc.
#[cfg(target_os = "linux")]
pub(super) fn refuse_sleep_syscalls_on_this_thread(errno: libc::c_int) {
    let mut program = [
        seccomp_load(0),
        seccomp_jump_if_equal(seccomp_word(libc::SYS_clock_nanosleep), 1, 0),
        seccomp_jump_if_equal(seccomp_word(libc::SYS_nanosleep), 0, 1),
        seccomp_return(libc::SECCOMP_RET_ERRNO | seccomp_word(libc::c_long::from(errno))),
        seccomp_return(libc::SECCOMP_RET_ALLOW),
    ];
    install_seccomp_policy(&mut program);
}
/// Whether a call that answered `failed` answered `errno`, read at once: `Ok`
/// for the refusal, and what the call answered otherwise.
#[cfg(target_os = "linux")]
pub(super) fn refused_with(failed: bool, errno: libc::c_int, call: &str) -> Result<(), String> {
    let error = std::io::Error::last_os_error();
    match (failed, error.raw_os_error()) {
        (true, Some(answered)) if answered == errno => Ok(()),
        (true, _) => Err(format!("{call} answered {error}, not the refusal")),
        (false, _) => Err(format!("{call} was made: the refusal is not in force")),
    }
}
/// Install every refusal of `refusals` on this thread -- a refused stderr
/// last, so that nothing installed after it can panic into a channel it has
/// closed -- and ask each the calls it must now refuse: the denial under test
/// is entered, not assumed.
#[cfg(target_os = "linux")]
pub(super) fn refuse_on_this_thread(refusals: &[Refusal]) -> Result<(), String> {
    let (stderr, others): (Vec<Refusal>, Vec<Refusal>) = refusals
        .iter()
        .copied()
        .partition(|refusal| matches!(refusal, Refusal::StderrWrites(_)));
    for refusal in others.iter().chain(&stderr) {
        refusal.install();
    }
    for refusal in refusals {
        refusal
            .in_force()
            .map_err(|error| format!("{refusal:?}: {error}"))?;
    }
    Ok(())
}
/// Drop `owner` on a thread of its own under `refusals`, waiting for the drop
/// within `bound`: how long it took. The refusals bind the dropping thread
/// alone, the calling thread keeping every call, and each is asked the calls
/// it must now refuse before the drop, so the drop meets the denial under
/// test. Nothing on the dropping thread panics or prints -- a refused stderr
/// would make either a hang or a silence -- and the caller asserts instead.
///
/// # Panics
///
/// When a refusal was not in force, when the drop panicked, or when it did
/// not return within `bound`: the last is what a drop that makes a refused
/// call again inside itself does, and its thread is then left to end with
/// this process, whose group the scenario's wrapper kills once it has
/// exited.
#[cfg(target_os = "linux")]
pub(super) fn drop_under<T: Send + 'static>(
    owner: T,
    refusals: &'static [Refusal],
    bound: Duration,
) -> Duration {
    let (answered, dropping) = on_a_thread_within(bound, move || {
        refuse_on_this_thread(refusals)?;
        let started = Instant::now();
        drop(owner);
        Ok::<Duration, String>(started.elapsed())
    });
    let took = settled_within(answered, bound, "the drop");
    dropping.join().expect("the dropping thread ends");
    took
}
/// Unwind through `owner` on a thread of its own under `refusals`: a failure
/// of that thread's own, raised with `owner` in scope, so that its drop runs
/// in the unwinding, and the unwinding caught -- whether it was, within
/// `bound`. A drop that panicked while unwinding would abort the process,
/// which the wrapper reads as a signal, never as a caught failure.
///
/// # Panics
///
/// As [`drop_under`].
#[cfg(target_os = "linux")]
pub(super) fn unwind_through_under<T: Send + 'static>(
    owner: T,
    refusals: &'static [Refusal],
    bound: Duration,
) -> bool {
    let (answered, unwinding) = on_a_thread_within(bound, move || {
        refuse_on_this_thread(refusals)?;
        let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
            let _owner = owner;
            panic!("the failure an owner's drop runs in the unwinding of");
        }));
        Ok::<bool, String>(unwound.is_err())
    });
    let caught = settled_within(answered, bound, "the unwinding through the owner");
    unwinding.join().expect("the unwinding thread ends");
    caught
}
/// The answer of a thread [`on_a_thread_within`] ran under refusals, or the
/// panic that says why there is none: a refusal not in force, a thread that
/// ended without answering -- it panicked -- or `what` not done within
/// `bound`.
#[cfg(target_os = "linux")]
pub(super) fn settled_within<T>(
    answered: Result<Result<T, String>, std::sync::mpsc::RecvTimeoutError>,
    bound: Duration,
    what: &str,
) -> T {
    match answered {
        Ok(Ok(answer)) => answer,
        Ok(Err(not_in_force)) => {
            panic!("a refusal {what} was to meet was not in force: {not_in_force}")
        }
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
            panic!("{what} ended its thread without an answer: it panicked, which it must not")
        }
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => panic!(
            "{what} returned within {bound:?}; one that makes a refused or interrupted call again \
             inside itself is the defect this holds"
        ),
    }
}
/// `close_range` unavailable -- `ENOSYS`, Linux before 5.9 -- makes the
/// sweep close by number instead, and the child is isolated all the same:
/// the sentinel proof under a policy that answers `ENOSYS` to `close_range`
/// for this thread and the child it forks.
#[cfg(target_os = "linux")]
#[test]
fn a_parked_fork_isolates_its_child_when_close_range_is_unavailable() {
    refuse_syscall_on_this_thread(libc::SYS_close_range, libc::ENOSYS);
    assert_close_range_answers(libc::ENOSYS);
    assert_a_parked_fork_isolates_a_sentinel(
        "childlease-close-range-enosys",
        "close_range unavailable",
    );
}
/// `close_range` refused -- `EPERM`, a policy's answer -- makes the sweep
/// close by number instead, and the child is isolated all the same.
#[cfg(target_os = "linux")]
#[test]
fn a_parked_fork_isolates_its_child_when_close_range_is_refused() {
    refuse_syscall_on_this_thread(libc::SYS_close_range, libc::EPERM);
    assert_close_range_answers(libc::EPERM);
    assert_a_parked_fork_isolates_a_sentinel("childlease-close-range-eperm", "close_range refused");
}
/// A close the policy answers `EINTR` to, without making it, is verified and
/// found not made: the parked fork's constructor fails, naming the descriptor
/// and the error, after the child has been collected -- the helper never
/// announces a child whose sentinel copy the sweep left open. In a process
/// of its own, as the `EIO` witness is, because the policy is the thread's
/// for good. A native Linux witness of a denied operation: it says nothing
/// about an `EINTR` an ordinary Linux or macOS `close` answers, which the
/// same verification reads as the close it was.
#[cfg(target_os = "linux")]
#[test]
fn a_parked_fork_whose_sweep_is_denied_a_close_with_eintr_fails_before_announcing_the_child() {
    let (status, stderr) = run_parked_fork_scenario("a-close-denied-with-eintr");
    assert!(
        status.is_some_and(|status| status.success()),
        "the scenario held in its own process: {status:?}\n{stderr}"
    );
}
/// A close the policy answers `EBADF` to, without making it, is read from
/// the descriptor table and found open: the parked fork's constructor fails,
/// naming the descriptor and the error, after the child has been collected.
/// `EBADF` is the answer the sweep takes as a number not open when the table
/// says so, and a policy's `EBADF` says nothing about the table
/// (`PR320-R3-REG-002`); in a process of its own, as the `EIO` and `EINTR`
/// witnesses are.
#[cfg(target_os = "linux")]
#[test]
fn a_parked_fork_whose_sweep_is_denied_a_close_with_ebadf_fails_before_announcing_the_child() {
    let (status, stderr) = run_parked_fork_scenario("a-close-denied-with-ebadf");
    assert!(
        status.is_some_and(|status| status.success()),
        "the scenario held in its own process: {status:?}\n{stderr}"
    );
}
