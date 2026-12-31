//! What a terminating signal waits for: the records a run still owes its log.
//!
//! Concurrency protocol. Owner: the one list [`LISTENERS`]. A [`Registration`] owns its entry
//! and takes it out when it is dropped. The list's mutex is held only to add, remove or copy
//! entries, never while a listener is asked and never during the wait. `owes` is written by the
//! listener's thread and read by the signal monitor.
//!
//! Order: the signal handler stores the signal, then the monitor asks every listener, then it
//! kills the agents, then it waits. So a listener that reads [`requested`] before it acts on the
//! end of a process never takes one the monitor killed for an ordinary failure.
//!
//! End: the wait is over when no listener owes a record, when [`RECORD_BOUND`] has passed since
//! the monitor saw the signal, or when a second signal comes after `REPEAT_GRACE`. One within the
//! grace is dropped, however late the monitor comes to this wait. The bound runs on the monitor's
//! own thread, so a lock, a full disk or a slow write cannot extend it.

#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use crate::error::UpstrokeError;

/// The longest a terminating signal waits for a run's records.
pub(crate) const RECORD_BOUND: Duration = Duration::from_secs(5);

/// How long a listener that has written its records waits for the signal to end the process. It
/// outlasts the monitor's own bound, so it runs out only if the monitor is gone.
const PARK_BOUND: Duration = RECORD_BOUND.saturating_add(Duration::from_secs(1));

/// A repeated signal within this time of the first is the same request: a terminal, a wrapper
/// and a service manager each may send one more within milliseconds.
#[cfg(unix)]
pub(super) const REPEAT_GRACE: Duration = Duration::from_millis(500);

const POLL: Duration = Duration::from_millis(5);

/// Why no process starts once a terminating signal is stored.
pub(super) const LAUNCH_REFUSED: &str = "process launch interrupted by a termination signal";

struct Listener {
    #[cfg(unix)]
    ask: Box<dyn Fn() + Send + Sync>,
    owes: AtomicBool,
}

pub(super) struct Listeners(Mutex<Vec<Arc<Listener>>>);

static LISTENERS: Listeners = Listeners::new();

impl Listeners {
    pub(super) const fn new() -> Self {
        Self(Mutex::new(Vec::new()))
    }

    fn entries(&self) -> MutexGuard<'_, Vec<Arc<Listener>>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn listen(&self, ask: impl Fn() + Send + Sync + 'static) -> Registration<'_> {
        // No signal monitor runs off Unix, so nothing would ever ask.
        #[cfg(not(unix))]
        drop(ask);
        let listener = Arc::new(Listener {
            #[cfg(unix)]
            ask: Box::new(ask),
            owes: AtomicBool::new(true),
        });
        self.entries().push(Arc::clone(&listener));
        Registration {
            list: self,
            listener,
        }
    }

    #[cfg(unix)]
    pub(super) fn ask(&self) -> Stop<impl Fn(Duration) -> Duration> {
        let seen = Instant::now();
        self.ask_with(move |pause| {
            std::thread::sleep(pause);
            seen.elapsed()
        })
    }

    #[cfg(unix)]
    pub(super) fn ask_with<C>(&self, clock: C) -> Stop<C> {
        let listeners = self.entries().clone();
        for listener in &listeners {
            (listener.ask)();
        }
        Stop { clock, listeners }
    }
}

/// One listener's entry. It owes a record from the start until it says otherwise or is dropped.
pub(crate) struct Registration<'l> {
    list: &'l Listeners,
    listener: Arc<Listener>,
}

impl Registration<'_> {
    /// Says whether the listener has anything a terminating signal should wait for.
    pub(crate) fn owes(&self, owes: bool) {
        self.listener.owes.store(owes, Ordering::SeqCst);
    }

    /// Says that every record is written. If a signal asked for them, this thread then waits for
    /// the signal to end the process, so that the caller's own exit does not end it first.
    pub(crate) fn recorded(&self) {
        self.owes(false);
        let parked = Instant::now();
        while requested() && parked.elapsed() < PARK_BOUND {
            std::thread::sleep(POLL);
        }
    }
}

impl Drop for Registration<'_> {
    fn drop(&mut self) {
        self.owes(false);
        self.list
            .entries()
            .retain(|entry| !Arc::ptr_eq(entry, &self.listener));
    }
}

/// Registers `ask`, which the signal monitor calls on its own thread, once, before it kills the
/// agents. It must return at once.
pub(crate) fn listen(ask: impl Fn() + Send + Sync + 'static) -> Registration<'static> {
    LISTENERS.listen(ask)
}

/// Whether a terminating signal has asked this process to end.
#[cfg(unix)]
pub(crate) fn requested() -> bool {
    super::termination::PENDING_TERMINATION.load(Ordering::SeqCst) != 0
}

/// Whether a terminating signal has asked this process to end: never, because no handler is
/// installed here.
#[cfg(not(unix))]
pub(crate) fn requested() -> bool {
    false
}

/// Whether `error`, for which a runner started nothing, is a terminating signal's refusal of the
/// launch. The container runner holds the refusal of its client as text, and after its cause it
/// names what the cleanup could not do, which the signal may have refused as well: that part is
/// not the cause.
pub(crate) fn refused_the_launch(error: &UpstrokeError) -> bool {
    match error {
        UpstrokeError::Agent { message } => message == LAUNCH_REFUSED,
        UpstrokeError::Refused { message } => {
            let cause = message.split(". The cancel could not release").next();
            let refusal = format!("could not be started: agent error: {LAUNCH_REFUSED}");
            cause.is_some_and(|cause| cause.contains(&refusal))
        }
        _ => false,
    }
}

/// Whether a terminating signal came after the grace of an earlier one: closed (0) until the
/// monitor opens it (1) after the grace, so that only a later repeat marks it (2).
#[cfg(unix)]
pub(super) struct Repeats(std::sync::atomic::AtomicU8);

#[cfg(unix)]
impl Repeats {
    pub(super) const fn new() -> Self {
        Self(std::sync::atomic::AtomicU8::new(0))
    }

    /// Notes a repeat. The signal handler calls it, so it is one atomic operation.
    pub(super) fn came(&self) {
        let _ = (self.0).compare_exchange(1, 2, Ordering::SeqCst, Ordering::SeqCst);
    }
}

/// The listeners one terminating signal asked. The clock rests for a pause, and returns the time
/// since the signal was seen.
#[cfg(unix)]
pub(super) struct Stop<C> {
    clock: C,
    listeners: Vec<Arc<Listener>>,
}

#[cfg(unix)]
pub(super) fn ask() -> Stop<impl Fn(Duration) -> Duration> {
    LISTENERS.ask()
}

#[cfg(unix)]
impl<C: Fn(Duration) -> Duration> Stop<C> {
    /// Rests, returns the time since the signal was seen, and opens `repeats` after the grace.
    fn rest(&self, repeats: &Repeats, pause: Duration) -> Duration {
        let since = (self.clock)(pause);
        if since >= REPEAT_GRACE {
            let _ = (repeats.0).compare_exchange(0, 1, Ordering::SeqCst, Ordering::SeqCst);
        }
        since
    }

    /// Asks for the process groups until no spawn is under way, and returns them.
    pub(super) fn registered<T>(&self, repeats: &Repeats, groups: impl Fn() -> Option<T>) -> T {
        loop {
            if let Some(groups) = groups() {
                return groups;
            }
            self.rest(repeats, Duration::from_millis(1));
        }
    }

    /// Waits until no listener owes a record, the bound is over, or a repeat ends the wait.
    pub(super) fn wait(&self, repeats: &Repeats) {
        let mut since = self.rest(repeats, Duration::ZERO);
        while since < RECORD_BOUND
            && self
                .listeners
                .iter()
                .any(|listener| listener.owes.load(Ordering::SeqCst))
        {
            if repeats.0.load(Ordering::SeqCst) == 2 {
                return;
            }
            since = self.rest(repeats, POLL);
        }
    }
}

/// For a test of what follows a stop. The flag [`requested`] reads is one for the whole process
/// and stays set, so such a test runs in a process of its own.
#[cfg(unix)]
#[cfg(test)]
pub(crate) mod alone {
    use crate::workspace_manager::fixture::{LINK_BOUND, LinkedChild};

    const CASE: &str = "UPSTROKE_STOP_CASE";

    /// Runs the ignored test `child` once for each of `cases`, each in a process of its own.
    pub(crate) fn run(child: &str, cases: &[&str]) {
        let mut failed = Vec::new();
        for case in cases {
            let tree = crate::rundir::scratch_tree::acquire(&std::env::temp_dir(), "stop-case")
                .expect("a scratch tree");
            let stderr = tree.path().join("stderr");
            let (process, lines) = LinkedChild::spawn(child, &[(CASE, case.as_ref())], &stderr);
            let ended = process.wait_within(LINK_BOUND);
            // The count too, because a name that no test has ends well.
            if !(ended.is_some_and(|status| status.success())
                && lines.iter().any(|line| line.contains("1 passed")))
            {
                let said = std::fs::read_to_string(&stderr).unwrap_or_default();
                failed.push(format!("{case}: {ended:?}\n{said}"));
            }
        }
        assert!(failed.is_empty(), "{}", failed.join("\n"));
    }

    /// The case this process was started for: none where every ignored test is run.
    pub(crate) fn case() -> Option<String> {
        std::env::var(CASE).ok()
    }

    /// Stores a terminating signal as the handler does. The monitor, where one runs, stays in
    /// its question to this listener, so it kills nothing and does not end the process.
    pub(crate) fn signal() {
        std::mem::forget(super::listen(|| {
            loop {
                std::thread::park();
            }
        }));
        super::super::termination::PENDING_TERMINATION
            .store(libc::SIGTERM, super::Ordering::SeqCst);
    }

    /// Returns once the child `pid` has ended. It stays unreaped.
    pub(crate) fn await_end(pid: u32) {
        while !super::super::exited_unreaped(pid).expect("a child of this process") {
            std::thread::yield_now();
        }
    }
}
