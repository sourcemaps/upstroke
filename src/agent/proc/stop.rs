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
//! the monitor saw the signal, or when a second signal comes after `REPEAT_GRACE`. The bound
//! runs on the monitor's own thread, so a lock, a full disk or a slow write cannot extend it.

#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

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
    pub(super) fn ask(&self) -> Stop {
        let seen = Instant::now();
        let listeners = self.entries().clone();
        for listener in &listeners {
            (listener.ask)();
        }
        Stop { seen, listeners }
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

/// The listeners one terminating signal asked, and when it was seen.
#[cfg(unix)]
pub(super) struct Stop {
    seen: Instant,
    listeners: Vec<Arc<Listener>>,
}

#[cfg(unix)]
pub(super) fn ask() -> Stop {
    LISTENERS.ask()
}

#[cfg(unix)]
impl Stop {
    /// Waits until no listener owes a record, or the bound is over. `repeated` says whether
    /// another signal has come since it was last called.
    pub(super) fn wait(&self, repeated: impl Fn() -> bool) {
        while self.seen.elapsed() < RECORD_BOUND
            && self
                .listeners
                .iter()
                .any(|listener| listener.owes.load(Ordering::SeqCst))
        {
            // Read on every pass, so that a repeat within the grace is dropped.
            let again = repeated();
            if again && self.seen.elapsed() >= REPEAT_GRACE {
                return;
            }
            std::thread::sleep(POLL);
        }
    }
}
