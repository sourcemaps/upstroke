//! Pure worker-pool reaping, connection-ceiling accounting, warning
//! throttling, and non-blocking accept-drain logic for `upstroke capacity serve`.

#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread;

use crate::util::terminal::one_line;

pub(super) const MAX_CONCURRENT_CONNECTIONS: usize = 64;

pub(super) const MAX_ACCEPTS_PER_POLL_BATCH: usize = MAX_CONCURRENT_CONNECTIONS;

pub(super) const ACCEPT_ERROR_BACKOFF_MS: libc::c_int = 50;

pub(super) enum AcceptOutcome {
    Drained,
    TransientError,
}

pub(super) struct DrainState<'a> {
    pub(super) shutting_down: &'a AtomicBool,
    pub(super) workers: &'a mut Vec<thread::JoinHandle<()>>,
    pub(super) worker_panicked: &'a mut bool,
    pub(super) accept_error_warned: &'a mut bool,
    pub(super) spawn_error_warned: &'a mut bool,
}

pub(super) fn reap_finished_workers(workers: &mut Vec<thread::JoinHandle<()>>) -> bool {
    let mut panicked = false;
    let mut i = 0;
    while i < workers.len() {
        if workers.get(i).is_some_and(thread::JoinHandle::is_finished) {
            let handle = workers.swap_remove(i);
            if handle.join().is_err() {
                panicked = true;
            }
        } else {
            i += 1;
        }
    }
    panicked
}

pub(super) fn try_reserve_slot(active: &AtomicUsize) -> bool {
    let mut current = active.load(Ordering::Acquire);
    loop {
        if current >= MAX_CONCURRENT_CONNECTIONS {
            return false;
        }
        match active.compare_exchange_weak(
            current,
            current + 1,
            Ordering::AcqRel,
            Ordering::Acquire,
        ) {
            Ok(_) => return true,
            Err(observed) => current = observed,
        }
    }
}

pub(super) fn record_accept_error(
    err: &std::io::Error,
    warned: &mut bool,
    on_warning: &mut dyn FnMut(&str),
) {
    if !*warned {
        *warned = true;
        on_warning(&one_line(format!(
            "capacity serve accept failed ({err}); backing off {ACCEPT_ERROR_BACKOFF_MS}ms before \
             retrying"
        )));
    }
}

pub(super) fn record_spawn_error(
    err: &std::io::Error,
    warned: &mut bool,
    on_warning: &mut dyn FnMut(&str),
) {
    if !*warned {
        *warned = true;
        on_warning(&one_line(format!(
            "capacity serve worker thread spawn failed ({err}); closing accepted connection"
        )));
    }
}

pub(super) fn drain_pending_connections<S, G>(
    mut accept_next: impl FnMut() -> std::io::Result<S>,
    mut reserve_slot: impl FnMut() -> Option<G>,
    mut spawn_for_stream: impl FnMut(S, G) -> std::io::Result<thread::JoinHandle<()>>,
    state: &mut DrainState<'_>,
    on_warning: &mut dyn FnMut(&str),
) -> AcceptOutcome {
    for _ in 0..MAX_ACCEPTS_PER_POLL_BATCH {
        if state.shutting_down.load(Ordering::Acquire) {
            return AcceptOutcome::Drained;
        }
        match accept_next() {
            Ok(stream) => {
                *state.accept_error_warned = false;
                *state.worker_panicked |= reap_finished_workers(state.workers);
                if let Some(slot_guard) = reserve_slot() {
                    match spawn_for_stream(stream, slot_guard) {
                        Ok(handle) => {
                            *state.spawn_error_warned = false;
                            state.workers.push(handle);
                        }
                        Err(err) => {
                            record_spawn_error(&err, state.spawn_error_warned, on_warning);
                        }
                    }
                } else {
                    drop(stream);
                }
            }
            Err(err)
                if matches!(
                    err.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::Interrupted
                ) =>
            {
                return AcceptOutcome::Drained;
            }
            Err(err) => {
                record_accept_error(&err, state.accept_error_warned, on_warning);
                return AcceptOutcome::TransientError;
            }
        }
    }
    AcceptOutcome::Drained
}
