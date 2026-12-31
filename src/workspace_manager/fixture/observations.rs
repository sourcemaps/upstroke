#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::cell::{Cell, RefCell};
use std::marker::PhantomData;
use std::path::Path;

// -----------------------------------------------------------------------
// Observing the removal retry
// -----------------------------------------------------------------------

/// What to run after each of this thread's removal attempts.
///
/// A named alias because the raw shape trips `clippy::type_complexity`, and
/// because the two `thread_local!` slots below read better for having it.
type AttemptObserver = Box<dyn FnMut(u32)>;

// The most attempts one call of `remove_tree_once_handles_close` has made **on
// this thread**, and the observer to run after each attempt.
//
// Thread-local rather than global, and that is the whole reason it is sound:
// the suite runs tests in parallel and several of them remove worktrees, so a
// process-wide counter would be another test's number as often as this one's.
// The primitive runs on the thread that called `remove_worktree`, so a
// thread-local counts exactly the removals the observing test drove.
//
// `PR5-R1-CFG-TEST-SHRINKS-THE-DOMAIN` is why the parent's half of this seam
// is declared at the bottom of `src/workspace_manager.rs` rather than beside
// the primitive: `effects::production_region` truncates a source at its first
// `#[cfg(test)]`, so a `#[cfg(test)]` item above `update_ref` and the Git
// runners would hide them from every census that reads that file's production
// half.
//
// `//` rather than `///`: rustdoc does not document a macro invocation, and
// `-D unused-doc-comments` says so.
thread_local! {
    static REMOVAL_ATTEMPTS: Cell<u32> = const { Cell::new(0) };
    static REMOVAL_ATTEMPT_OBSERVER: RefCell<Option<AttemptObserver>> =
        const { RefCell::new(None) };
    static MARKER_READ_ATTEMPTS: Cell<u32> = const { Cell::new(0) };
    static SLEPT_PAUSES: Cell<u64> = const { Cell::new(0) };
    static MARKER_READ_ATTEMPT_OBSERVER: RefCell<Option<AttemptObserver>> =
        const { RefCell::new(None) };
    static REFUSED_BARRIERS_OBSERVER: RefCell<Option<AttemptObserver>> =
        const { RefCell::new(None) };
    static ACCESS_PLANT: RefCell<Option<AccessPlant>> = const { RefCell::new(None) };
    static WRITE_ACT: RefCell<Option<(WriteMoment, WriteAct)>> = const { RefCell::new(None) };
}

/// A live observation of this thread's removal attempts, ended by dropping it.
///
/// Held by the observing test for exactly as long as the observation is wanted;
/// its `Drop` uninstalls the observer, so a test that unwinds cannot leave a
/// closure behind for whatever runs next on this thread.
pub(crate) struct AttemptObservation {
    /// Not `Send`: the counter and the observer are this thread's.
    _not_send: PhantomData<*const ()>,
}

impl AttemptObservation {
    /// The most attempts one removal made since the observation began. Each
    /// call of the primitive numbers its attempts from one, and a forced
    /// removal makes two calls — the checkout's and, since #329's targeted
    /// removal, its registration's — so this is the larger count, never their
    /// sum and never the later call's alone.
    pub(crate) fn count(&self) -> u32 {
        REMOVAL_ATTEMPTS.with(Cell::get)
    }
}

impl Drop for AttemptObservation {
    fn drop(&mut self) {
        REMOVAL_ATTEMPT_OBSERVER.with(|slot| {
            if let Ok(mut slot) = slot.try_borrow_mut() {
                *slot = None;
            }
        });
    }
}

/// Start counting this thread's removal attempts, running `observer` after each.
///
/// The observer runs **on the removing thread, after the attempt has already
/// returned**, which is the property the closing-handle control is built on: a
/// test that releases a held handle from here knows the attempt it is releasing
/// against has completed, rather than hoping it has. Nothing outside the loop
/// can establish that, which is why this seam exists at all.
pub(crate) fn observe_removal_attempts(observer: AttemptObserver) -> AttemptObservation {
    REMOVAL_ATTEMPTS.with(|count| count.set(0));
    REMOVAL_ATTEMPT_OBSERVER.with(|slot| {
        if let Ok(mut slot) = slot.try_borrow_mut() {
            *slot = Some(observer);
        }
    });
    AttemptObservation {
        _not_send: PhantomData,
    }
}

/// Record that attempt `attempt` has completed, and run the observer.
///
/// Called from `crate::workspace_manager::note_removal_attempt`, the `#[cfg(test)]` half of the
/// primitive's seam. `try_borrow_mut` rather than `borrow_mut` so that an
/// observer which somehow removes a tree of its own is a no-op here instead of
/// a panic inside production code.
pub(crate) fn note_removal_attempt(attempt: u32) {
    REMOVAL_ATTEMPTS.with(|count| count.set(count.get().max(attempt)));
    REMOVAL_ATTEMPT_OBSERVER.with(|slot| {
        if let Ok(mut slot) = slot.try_borrow_mut() {
            if let Some(observer) = slot.as_mut() {
                observer(attempt);
            }
        }
    });
}

/// A live observation of this thread's registration-marker read attempts
/// (`read_marker_once_handles_close`), ended by dropping it: the removal
/// seam's twin for the classifier's read, kept apart from it so a control
/// that counts one is never counting the other.
pub(crate) struct MarkerReadObservation {
    /// Not `Send`: the counter and the observer are this thread's.
    _not_send: PhantomData<*const ()>,
}

impl MarkerReadObservation {
    /// Attempts made since the observation began.
    pub(crate) fn count(&self) -> u32 {
        MARKER_READ_ATTEMPTS.with(Cell::get)
    }
}

impl Drop for MarkerReadObservation {
    fn drop(&mut self) {
        MARKER_READ_ATTEMPT_OBSERVER.with(|slot| {
            if let Ok(mut slot) = slot.try_borrow_mut() {
                *slot = None;
            }
        });
    }
}

/// Start counting this thread's marker read attempts, running `observer`
/// after each — on the reading thread, after the attempt has returned, as
/// [`observe_removal_attempts`] does, and for the same reason.
pub(crate) fn observe_marker_read_attempts(observer: AttemptObserver) -> MarkerReadObservation {
    MARKER_READ_ATTEMPTS.with(|count| count.set(0));
    MARKER_READ_ATTEMPT_OBSERVER.with(|slot| {
        if let Ok(mut slot) = slot.try_borrow_mut() {
            *slot = Some(observer);
        }
    });
    MarkerReadObservation {
        _not_send: PhantomData,
    }
}

/// Record that marker read attempt `attempt` has completed, and run the
/// observer. Called from `crate::workspace_manager::note_marker_read_attempt`.
pub(crate) fn note_marker_read_attempt(attempt: u32) {
    MARKER_READ_ATTEMPTS.with(|count| count.set(attempt));
    MARKER_READ_ATTEMPT_OBSERVER.with(|slot| {
        if let Ok(mut slot) = slot.try_borrow_mut() {
            if let Some(observer) = slot.as_mut() {
                observer(attempt);
            }
        }
    });
}

/// A live observation of this thread's refused attempts at a registration
/// store's barriers (`repeat_while_a_handle_closes`), ended by dropping it.
pub(crate) struct RefusedBarriersObservation {
    /// Not `Send`: the observer is this thread's.
    _not_send: PhantomData<*const ()>,
}

impl Drop for RefusedBarriersObservation {
    fn drop(&mut self) {
        REFUSED_BARRIERS_OBSERVER.with(|slot| {
            if let Ok(mut slot) = slot.try_borrow_mut() {
                *slot = None;
            }
        });
    }
}

/// Run `observer` after each attempt at a store's barriers that this thread
/// was refused, on the thread that made it and before the next one, as
/// [`observe_removal_attempts`] does for a removal.
pub(crate) fn observe_refused_barriers(observer: AttemptObserver) -> RefusedBarriersObservation {
    REFUSED_BARRIERS_OBSERVER.with(|slot| {
        if let Ok(mut slot) = slot.try_borrow_mut() {
            *slot = Some(observer);
        }
    });
    RefusedBarriersObservation {
        _not_send: PhantomData,
    }
}

/// Attempt `attempt` at a store's barriers was refused: run the observer.
/// Called from `crate::workspace_manager::note_refused_barriers`.
pub(crate) fn note_refused_barriers(attempt: u32) {
    REFUSED_BARRIERS_OBSERVER.with(|slot| {
        if let Ok(mut slot) = slot.try_borrow_mut() {
            if let Some(observer) = slot.as_mut() {
                observer(attempt);
            }
        }
    });
}

// -----------------------------------------------------------------------
// Acting just before one registry access
// -----------------------------------------------------------------------

/// What a test does just before one registry access of its own thread, given
/// the access's common git dir: plant a registration the access will meet.
pub(crate) type AccessAct = Box<dyn FnOnce(&Path)>;

/// The armed act and how many accesses on this thread are still to start
/// before it runs (1: the next).
struct AccessPlant {
    skip: usize,
    act: AccessAct,
}

/// An act armed before one registry access of this thread, disarmed by
/// dropping it, so a test that unwinds leaves nothing for whatever runs next
/// on this thread.
pub(crate) struct AccessPlanting {
    /// Not `Send`: the armed act is this thread's.
    _not_send: PhantomData<*const ()>,
}

impl Drop for AccessPlanting {
    fn drop(&mut self) {
        ACCESS_PLANT.with(|slot| {
            if let Ok(mut slot) = slot.try_borrow_mut() {
                *slot = None;
            }
        });
    }
}

/// Run `act` on this thread just before the `nth` registry access that starts
/// on it from now (1: the next one), before that access's first attempt.
///
/// Thread-local for the reason the removal observer is: the suite runs tests
/// in parallel, and a pipeline's accesses run on its own thread, so only the
/// accesses of the thread that armed it are counted — the coordinator's, when
/// a test arms it from a hook the coordinator calls.
pub(crate) fn before_registry_access(nth: usize, act: AccessAct) -> AccessPlanting {
    ACCESS_PLANT.with(|slot| {
        if let Ok(mut slot) = slot.try_borrow_mut() {
            *slot = Some(AccessPlant {
                skip: nth.max(1),
                act,
            });
        }
    });
    AccessPlanting {
        _not_send: PhantomData,
    }
}

/// One more wait of a registry access slept on this thread (`crate::workspace_manager::sleep_for`).
/// Called from `crate::workspace_manager::note_slept_pause`.
pub(crate) fn note_slept_pause() {
    SLEPT_PAUSES.with(|slept| slept.set(slept.get().saturating_add(1)));
}

/// How many waits of a registry access have slept on this thread. A test reads
/// it before and after a topology coordinator's call, on the coordinator's own
/// thread: no difference means that no wait of an access the coordinator made
/// slept there (the record's §9.16, I2-2).
pub(crate) fn slept_pauses() -> u64 {
    SLEPT_PAUSES.with(Cell::get)
}

/// A registry access over `common_git_dir` is about to make its first attempt
/// on this thread: run the armed act when it is this access's turn. Called
/// from `crate::workspace_manager::note_access_start`; the act runs with nothing borrowed.
pub(crate) fn note_access_start(common_git_dir: &Path) {
    let due = ACCESS_PLANT.with(|slot| {
        let Ok(mut slot) = slot.try_borrow_mut() else {
            return None;
        };
        match slot.as_mut() {
            Some(plant) if plant.skip > 1 => {
                plant.skip -= 1;
                None
            }
            Some(_) => slot.take().map(|plant| plant.act),
            None => None,
        }
    });
    if let Some(act) = due {
        act(common_git_dir);
    }
}

// -----------------------------------------------------------------------
// Acting at one moment of a fixture write
// -----------------------------------------------------------------------

/// A moment of [`super::write_file`] or [`super::update_file`] at which a test can act.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WriteMoment {
    /// `write_file` has created its file, and so emptied it, and has not
    /// written its bytes: where a write cut short leaves its file empty.
    Created,
    /// `update_file` has found its path's turn taken by another update of
    /// this process, and is about to wait for it.
    Queued,
}

/// What a test does at that moment, given the path written or updated.
pub(crate) type WriteAct = Box<dyn FnOnce(&Path)>;

/// An act armed at the next moment of its kind on this thread, disarmed by
/// dropping it, so a test that unwinds leaves nothing for whatever runs next
/// on this thread.
pub(crate) struct WritePlanting {
    /// Not `Send`: the armed act is this thread's.
    _not_send: PhantomData<*const ()>,
}

impl Drop for WritePlanting {
    fn drop(&mut self) {
        WRITE_ACT.with(|slot| {
            if let Ok(mut slot) = slot.try_borrow_mut() {
                *slot = None;
            }
        });
    }
}

/// Run `act` once, on this thread, at the next `moment` that comes on it. An
/// act that panics cuts the write short there.
///
/// Thread-local for the reason the removal observer is: the suite runs tests
/// in parallel, so only the thread that armed it is watched.
pub(crate) fn at_next_write(moment: WriteMoment, act: WriteAct) -> WritePlanting {
    WRITE_ACT.with(|slot| {
        if let Ok(mut slot) = slot.try_borrow_mut() {
            *slot = Some((moment, act));
        }
    });
    WritePlanting {
        _not_send: PhantomData,
    }
}

/// Take this thread's act if it is armed at `moment`, and run it on `path`.
/// Taken before it runs, so it runs once, and a fixture write it makes itself
/// runs unwatched.
pub(super) fn act_at(moment: WriteMoment, path: &Path) {
    let mut armed = None;
    WRITE_ACT.with(|slot| {
        if let Ok(mut slot) = slot.try_borrow_mut() {
            if slot.as_ref().is_some_and(|(at, _)| *at == moment) {
                armed = slot.take();
            }
        }
    });
    if let Some((_, act)) = armed {
        act(path);
    }
}
