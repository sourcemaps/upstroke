//! Bounded polling and exit status reporting for the Unix guard and reaper.
//! `termination` supplies the native waits. `agent::proc::tests::termination_seccomp` drives
//! the ignored Linux seccomp fixtures in `agent::proc::termination::tests`.

#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::thread;
use std::time::Duration;

use super::{INTERRUPTED_WAIT_ATTEMPTS, rest_once};

/// How long a **bounded** ending of a helper polls for it after the
/// `SIGKILL`, before leaving it behind. The signal is the only thing this
/// process can do about a helper it is abandoning; the wait after it is a
/// courtesy, and a courtesy that can be waited on for ever is a defect.
/// A helper that has not become collectable within this is one the kernel
/// is not ready to hand back — it is in uninterruptible I/O with the
/// signal pending, say — so the caller is told that and released, and the
/// helper is left for this process's own exit to collect. The same two
/// seconds `HELPER_READY_BUDGET` gives a helper to start.
///
/// The wait after a CLEANUP or CANCEL the reaper **acknowledged** is
/// deliberately not bounded by this; see `ReaperEnding::AcknowledgedExit`.
/// The wait after a CLEANUP it did not acknowledge is, and so is every
/// ending of a helper that is being abandoned.
pub(super) const HELPER_END_BUDGET: Duration = Duration::from_secs(2);

/// The pause between the polls a bounded ending makes inside
/// `HELPER_END_BUDGET`. A helper that ends when it is signalled is
/// collectable within one of these, so the common ending costs one pause
/// and not the budget.
const HELPER_END_POLL_SLICE: Duration = Duration::from_millis(1);

/// What a bounded wait answers when its budget ran out with a child of
/// that number still there: the zero `waitpid(pid, ..., WNOHANG)` itself
/// returned. It says *not collectable yet* and never *this pid*, which is
/// the distinction row `PR125-CLOSE-PID-IDENTITY-UNDER-A-HOST-WILDCARD-WAITER`
/// turns on — an embedding host's wildcard reap may already have taken the
/// helper and left its number to another of that host's forks, and no
/// `WNOHANG` zero tells the two apart. Nothing downstream may read it as
/// the helper.
pub(in crate::agent::proc) const STILL_THERE_AT_THE_BUDGET: libc::pid_t = 0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use = "the end of a helper is what its kill and its wait answered; report it"]
pub(in crate::agent::proc) struct HelperEnd {
    pub(in crate::agent::proc) kill_errno: libc::c_int,
    pub(in crate::agent::proc) waited: libc::pid_t,
    pub(in crate::agent::proc) wait_errno: libc::c_int,
    pub(in crate::agent::proc) status: Option<libc::c_int>,
    pub(in crate::agent::proc) through_identity: bool,
}

pub(super) fn describe_helper_end(end: HelperEnd) -> String {
    let (by, wait) = if end.through_identity {
        (" through the helper's identity", "the wait through it")
    } else {
        ("", "the wait")
    };
    let signalled = match end.kill_errno {
        0 => format!("SIGKILL was delivered{by}"),
        libc::ESRCH if end.through_identity => {
            "SIGKILL answered ESRCH through the helper's identity, so nothing it named was \
             there"
                .to_owned()
        }
        libc::ESRCH => "SIGKILL answered ESRCH, so nothing of that number was there".to_owned(),
        errno => format!(
            "SIGKILL{by} failed: {}",
            std::io::Error::from_raw_os_error(errno)
        ),
    };
    let reaped = if end.waited > 0 {
        match end.status {
            None => format!("and {wait} collected it, asking for no exit status"),
            Some(status) if libc::WIFSIGNALED(status) => format!(
                "and {wait} collected it, killed by signal {}",
                libc::WTERMSIG(status)
            ),
            Some(status) if libc::WIFEXITED(status) => format!(
                "and {wait} collected it, having already exited with status {}",
                libc::WEXITSTATUS(status)
            ),
            Some(status) => format!("and {wait} collected it with raw status {status}"),
        }
    } else if end.waited == STILL_THERE_AT_THE_BUDGET && end.wait_errno == 0 {
        // A `WNOHANG` zero says *not collectable yet*. By number that is
        // all it says, so this names what it saw rather than the helper;
        // through an identity the descriptor does name the helper.
        let left = if end.through_identity {
            "the helper"
        } else {
            "a child of that number"
        };
        format!(
            "and {wait} collected nothing within {HELPER_END_BUDGET:?}, so {left} is left for \
             this process's exit to collect"
        )
    } else if end.through_identity && end.wait_errno == 0 {
        "and nothing was waited for, because the signal was not delivered".to_owned()
    } else {
        format!(
            "and {wait} collected nothing: {}",
            std::io::Error::from_raw_os_error(end.wait_errno)
        )
    };
    format!("{signalled}, {reaped}")
}

#[cfg(target_os = "linux")]
pub(super) fn wait_status_of(code: libc::c_int, value: libc::c_int) -> libc::c_int {
    const EXIT_SHIFT: libc::c_int = 8;
    const EXIT_MASK: libc::c_int = 0xff;
    const SIGNAL_MASK: libc::c_int = 0x7f;
    const CORE_FLAG: libc::c_int = 0x80;
    match code {
        libc::CLD_EXITED => (value & EXIT_MASK) << EXIT_SHIFT,
        libc::CLD_DUMPED => (value & SIGNAL_MASK) | CORE_FLAG,
        _ => value & SIGNAL_MASK,
    }
}

/// How a site answers an interrupted wait, which is a per-site choice for
/// the same reason `EndingWait` is: these sites do not all wait alike.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::agent::proc) enum EndingRetry {
    /// Report the first interrupted wait rather than making it again. This
    /// is what the descriptor-configuration failure and the readiness
    /// failure have each always done.
    Once,
    /// Make the wait again while it is interrupted, up to
    /// `INTERRUPTED_WAIT_ATTEMPTS` times, because giving up on the first
    /// `EINTR` is what would leave the killed helper unreaped. This is what
    /// `Guard::abort_setup` has always done, now with the bound §7 requires:
    /// a wait that is always interrupted returns instead of never returning.
    WhileInterrupted,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::agent::proc) enum EndingRest {
    Resuming,
    SingleAttempt,
}

pub(super) fn rest_between_polls(rest: EndingRest) {
    match rest {
        EndingRest::Resuming => thread::sleep(HELPER_END_POLL_SLICE),
        EndingRest::SingleAttempt => rest_once(HELPER_END_POLL_SLICE),
    }
}

impl EndingRetry {
    /// How many interrupted waits a site tolerates before it reports one.
    fn attempts(self) -> u32 {
        match self {
            EndingRetry::Once => 1,
            EndingRetry::WhileInterrupted => INTERRUPTED_WAIT_ATTEMPTS,
        }
    }
}

/// `wait_for_an_ended_helper`'s loop, over what each `ask` answered: the
/// value `waitpid` returned, the errno it left, and the status it filled.
/// Split from the call so the loop's two bounds can be driven with *not
/// yet* and `EINTR` interleaved, a sequence the stateless seccomp policies
/// installed by the Linux fixtures in `termination::tests` cannot produce.
///
/// A collected pid returns at once. *Not yet* is asked again after
/// `HELPER_END_POLL_SLICE` until `budget` has passed, and is never counted.
/// `EINTR` is counted, across the whole ending, and returns once the count
/// reaches `retry`'s attempts or `budget` has passed. Any other answer
/// returns as it was given.
pub(super) fn poll_for_an_ended_helper(
    budget: Duration,
    retry: EndingRetry,
    rest: EndingRest,
    mut ask: impl FnMut() -> (libc::pid_t, libc::c_int, libc::c_int),
) -> (libc::pid_t, libc::c_int, libc::c_int) {
    let deadline = crate::agent::proc::monotonic_now() + budget;
    let attempts = retry.attempts();
    let mut interruptions = 0_u32;
    loop {
        let (waited, wait_errno, status) = ask();
        if waited > 0 {
            return (waited, 0, status);
        }
        if waited == STILL_THERE_AT_THE_BUDGET {
            // Not collectable yet. Never read as the pid: see
            // `STILL_THERE_AT_THE_BUDGET`.
            if crate::agent::proc::monotonic_now() >= deadline {
                return (STILL_THERE_AT_THE_BUDGET, 0, 0);
            }
            rest_between_polls(rest);
            continue;
        }
        if wait_errno != libc::EINTR {
            return (waited, wait_errno, 0);
        }
        interruptions = interruptions.saturating_add(1);
        if interruptions >= attempts || crate::agent::proc::monotonic_now() >= deadline {
            return (waited, wait_errno, 0);
        }
    }
}
