//! Per-repository worktree registry lock and tolerant registry access.

// **This child states its own lint level and inherits nothing.** A Rust lint
// level is scoped by the module tree rather than by the file, so an out-of-line
// child of `src/workspace_manager.rs` would otherwise inherit that file's inner
// `#![allow(clippy::disallowed_methods, clippy::disallowed_types)]` silently
// (`PR6-LANEF-004`). Nothing here reaches a governed primitive, so all three
// are forbidden and this module takes no `effects/allowlist.toml` row.
#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::path::{Path, PathBuf};

use crate::error::UpstrokeError;

/// One lock per repository's worktree registry (`<common git dir>/worktrees`),
/// shared by every [`super::WorkspaceManager`] of that repository in this process:
/// the working record's R-X (`48f2af7a:reviews/2026-10-01-pr11-follow-up-b-record.md`).
///
/// **Why a lock, and why it is no longer what keeps the registry whole.** From
/// PR11 several pipelines of one run add and remove snapshots while the
/// coordinator adds and removes task and staging worktrees, all through clones
/// of one manager, and Git's registry is not safe against itself: `git worktree
/// add` makes the administrative directory before it writes `locked`, `gitdir`
/// and `commondir`, and every enumeration — `git worktree list`, the one `add`
/// makes of its siblings, and this module's own scan in
/// [`super::WorkspaceManager::remove_worktree_proving`] — reads each entry's files and
/// dies (or, here, refuses) on one half written. Measured with four concurrent
/// loops: an add raced by a prune failed 2–3 times in 600
/// (`~/orch-pr11/logs/pr11_research_c/git-worktree-add-prune-race-*.log`), and a
/// `git worktree list` raced by adds and prunes failed 7–10 times in about 7,500,
/// and once in about 2,000 against adds alone
/// (`~/orch-pr11/logs/pr11_impl_c/git-worktree-list-race.log`); serially, never.
/// PR11 serialised every registry access of one process behind this lock, and
/// that could not reach a writer in another process: two coordinators of one
/// repository in two checkouts each held their own
/// (`PR11-LINKED-CHECKOUTS-RACE-THE-SHARED-WORKTREE-REGISTRY`). Since #329 every
/// access survives another's half-done work through
/// [`tolerant_registry_access`], whoever the writer is, so the lock no longer
/// serialises anything that tolerance covers.
///
/// **What it still guards.** One exclusion tolerance cannot replace: the
/// torn-registration plan ([`super::WorkspaceManager::repair_torn_registrations`])
/// reads an empty `commondir` as a dead add's residue and removes that
/// instance, and an add of this same process in flight passes through that
/// state for the writes between `commondir`'s open and its write. The run lock
/// keeps other processes of the run out; nothing else keeps this process's own
/// adds out. So it is a read-write lock: **adds hold it shared**, so two adds
/// of one process never wait for each other; **the plan holds it alone**; the
/// list, a removal's scan and a removal's mutation take nothing. (A mutex taken
/// by every access under a bounded wait refused 3 of 120 cycles of
/// `concurrent_snapshot_adds_and_removals_on_one_repository_never_fail`: bounding
/// a wait for a lock that serialises everything turns queueing into refusals —
/// the record's §3.4.)
///
/// **Protocol.** Keyed by the canonical common git directory, so two managers
/// of one repository share it. Every acquisition is a `try_read` or `try_write`
/// loop that sleeps outside the lock and gives up at the access's deadline
/// ([`with_registry`]), so no wait for it is unbounded. A holder holds it around
/// one attempt — one `git worktree add` child, or the plan's scan — and calls no
/// hook and no registry reader under it, so it is never taken twice on one
/// thread and adds no wait cycle. (Phase 3 held it across a removal's hooks, and
/// an observer that listed the worktrees from one waited on its own caller for
/// ever: the PR11 record, §13, round R1, `R1-REG-1`.) A poisoned lock is taken
/// anyway: it protects an ordering, not a value. **What it cannot guard:**
/// another process; that is what tolerance is for.
///
/// The table holds one entry per repository this process has managed and is
/// never pruned; shared ownership is the lifecycle — each access of the
/// repository holds the `Arc` only while it holds or waits for the lock.
static REGISTRY_LOCKS: std::sync::Mutex<
    std::collections::BTreeMap<PathBuf, std::sync::Arc<std::sync::RwLock<()>>>,
> = std::sync::Mutex::new(std::collections::BTreeMap::new());

pub(super) fn registry_lock_of(common_git_dir: &Path) -> std::sync::Arc<std::sync::RwLock<()>> {
    let mut table = REGISTRY_LOCKS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    std::sync::Arc::clone(table.entry(common_git_dir.to_path_buf()).or_default())
}

/// How a registry access takes this process's registry lock (R-X) around each
/// attempt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RegistryHold {
    /// Not at all: a list, a scan, a removal.
    Unheld,
    /// Shared: an add. Adds of one process do not wait for each other.
    Shared,
    /// Alone: the torn-registration plan, which must not read this process's
    /// add in flight as a dead add's residue.
    Exclusive,
}

/// What a registry access does after a failed attempt, as the caller's veto
/// answers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Again {
    /// Attempt again, while the deadline allows.
    Attempt,
    /// Return this attempt's error, unchanged: the failure is the operation's
    /// own.
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "the contract's third answer, published for follow-up D's legacy add (the \
                      record's §5.5 and §7.6); the topology's own accesses never return Git state \
                      and answer only `Attempt` or `Undecidable`, and the contract's witnesses \
                      give it"
        )
    )]
    Return,
    /// The caller could not decide: refuse now, as
    /// [`UpstrokeError::RegistryRefused`], naming why.
    Undecidable { why: String },
}

/// The production halves of the registry access seams (deadline, clock,
/// contention/start/sleep notifications); the `#[cfg(test)]` twin sits at the
/// bottom of this file for the reason [`super::note_removal_attempt`] gives.
#[cfg(not(test))]
mod seams {
    use std::path::Path;

    /// How long one registry access may wait for R-X, attempt again and sleep:
    /// ten seconds in production. A writer's registration is torn only for the few
    /// file writes between its `mkdir` and its `commondir`, microseconds, and a
    /// removal's for the deletion of one directory; ten seconds is four orders of
    /// magnitude over both, and a registration still in the way then is static, so
    /// the access refuses resumably. The `#[cfg(test)]` twin, at the bottom of this
    /// file for the reason [`super::super::note_removal_attempt`] gives, is 500 ms,
    /// so that a test meeting a tear it planted does not wait out this one.
    pub(super) const REGISTRY_ACCESS_DEADLINE: std::time::Duration =
        std::time::Duration::from_secs(10);

    /// The deadline of a registry access over `common_git_dir`: always
    /// [`REGISTRY_ACCESS_DEADLINE`] in a production build. The `#[cfg(test)]`
    /// twin, at the bottom of this file for the reason
    /// [`super::super::note_removal_attempt`] gives, lets a test give its own
    /// repository's accesses another deadline.
    pub(super) const fn registry_access_deadline(_common_git_dir: &Path) -> std::time::Duration {
        REGISTRY_ACCESS_DEADLINE
    }

    /// The time as a registry access over `common_git_dir` reads it: always the
    /// monotonic clock in a production build. The `#[cfg(test)]` twin, at the
    /// bottom of this file for the reason [`super::super::note_removal_attempt`]
    /// gives, lets a test give its own repository's accesses a clock it moves
    /// itself.
    #[inline]
    pub(super) fn registry_now(_common_git_dir: &Path) -> std::time::Instant {
        crate::workspace_manager::monotonic_now()
    }

    /// Record that a registry access decided to attempt again, so that a test
    /// can finish the tear it planted only after the access has failed once on
    /// it (the helper contract's `CONTENDED_ATTEMPTS`, the record's §6.4). A
    /// no-op in a production build; the `#[cfg(test)]` twin sits at the bottom
    /// of this file for the same reason [`super::super::note_removal_attempt`]'s
    /// twin sits at the bottom of `src/workspace_manager.rs`.
    #[inline]
    pub(super) fn note_contended(_common_git_dir: &Path) {}

    /// Record that a registry access over `common_git_dir` is about to make its
    /// first attempt on this thread, so that a test can change the store just
    /// before one particular access of its own thread. A no-op in a production
    /// build; the `#[cfg(test)]` twin sits beside [`note_contended`]'s.
    #[inline]
    pub(super) fn note_access_start(_common_git_dir: &Path) {}

    /// Record that a wait of a registry access slept on this thread, so that a
    /// test can tell a topology coordinator whose waits answered its messages
    /// from one that slept on its own thread (the record's §9.16, I2-2). A
    /// no-op in a production build; the `#[cfg(test)]` twin sits beside
    /// [`note_contended`]'s.
    #[inline]
    pub(super) fn note_slept_pause() {}
}

/// The longest backoff sleep between two attempts of one registry access; the
/// first is one millisecond, and each doubles up to this.
const REGISTRY_BACKOFF_CEILING: std::time::Duration = std::time::Duration::from_millis(50);

/// Run `attempt` under R-X as `hold` says, waiting for R-X by a `try_read` or
/// `try_write` loop that waits outside it through `pause_for` and gives up at
/// `deadline`. `Ok(None)` when R-X stayed held elsewhere in this process until
/// then, and then no attempt ran; the error of a wait that `pause_for` ended
/// (the topology coordinator's, once its command is ending), and then no
/// attempt ran either. R-X is released when the attempt returns.
fn with_registry<T>(
    common_git_dir: &Path,
    hold: RegistryHold,
    deadline: std::time::Instant,
    pause_for: &mut dyn FnMut(std::time::Duration) -> Result<(), UpstrokeError>,
    attempt: &mut dyn FnMut() -> Result<T, UpstrokeError>,
) -> Result<Option<Result<T, UpstrokeError>>, UpstrokeError> {
    if hold == RegistryHold::Unheld {
        return Ok(Some(attempt()));
    }
    let registry = registry_lock_of(common_git_dir);
    let mut pause = std::time::Duration::from_millis(1);
    loop {
        match hold {
            RegistryHold::Unheld => return Ok(Some(attempt())),
            RegistryHold::Shared => match registry.try_read() {
                Ok(_held) => return Ok(Some(attempt())),
                Err(std::sync::TryLockError::Poisoned(poisoned)) => {
                    let _held = poisoned.into_inner();
                    return Ok(Some(attempt()));
                }
                Err(std::sync::TryLockError::WouldBlock) => {}
            },
            RegistryHold::Exclusive => match registry.try_write() {
                Ok(_held) => return Ok(Some(attempt())),
                Err(std::sync::TryLockError::Poisoned(poisoned)) => {
                    let _held = poisoned.into_inner();
                    return Ok(Some(attempt()));
                }
                Err(std::sync::TryLockError::WouldBlock) => {}
            },
        }
        let now = seams::registry_now(common_git_dir);
        if now >= deadline {
            return Ok(None);
        }
        pause_for(pause.min(deadline.saturating_duration_since(now)))?;
        pause = pause.saturating_mul(2).min(REGISTRY_BACKOFF_CEILING);
    }
}

/// One wait of a registry access, slept on the calling thread: what
/// [`super::EffectHooks::registry_pause`] does by default, and what an access made
/// with no hooks waits by. A `pause_for`'s `Result` carries a wait that a
/// caller's own pause ends early (the topology coordinator's, once its command
/// is ending); a sleep never ends early, so this is always `Ok`.
///
/// # Errors
///
/// None.
pub(super) fn sleep_for(pause: std::time::Duration) -> Result<(), UpstrokeError> {
    seams::note_slept_pause();
    std::thread::sleep(pause);
    Ok(())
}

/// Run one registry access as a series of attempts: the tolerant registry
/// access (the working record `48f2af7a:reviews/2026-10-01-pr11-follow-up-b-record.md`,
/// §5.3 to §5.5 with §6.4 and §7.6 as the contract's current text).
///
/// **Nothing is classified.** It reads no store state, no error text and no
/// timestamp: whether another process's registry write caused a failure cannot
/// be told from outside Git (rounds 3 to 5 of the record tried, and every round's
/// reviewers built a state the reads did not see). It reads the monotonic clock
/// for its deadline and takes R-X as `hold` says; the only things that decide
/// another attempt are `again` and the deadline.
///
/// **When it attempts again.**
/// 1. It runs `attempt`, under R-X as `hold` says, released when the attempt
///    returns. A wait for R-X that reaches the deadline refuses, and no attempt
///    runs.
/// 2. On `Ok`, it returns at once. `again` is never called before the first
///    attempt or after a success.
/// 3. On `Err`, it calls `again()` once, outside R-X.
/// 4. On [`Again::Return`], it returns that `Err` exactly as the attempt
///    returned it. This is the only way it returns `UpstrokeError::Git`.
/// 5. On [`Again::Undecidable`], it refuses at once, naming why; no further
///    attempt runs. A veto that cannot be evaluated is never returned as Git
///    state and never attempted past.
/// 6. On [`Again::Attempt`], it counts the answer for the test handshake
///    (`note_contended`). If the attempt that failed began at or after the
///    deadline, it refuses: that attempt was the final one. Otherwise, if the
///    deadline has not passed, it waits out the backoff through `pause_for` —
///    one millisecond, doubling, at most [`REGISTRY_BACKOFF_CEILING`], each
///    wait asked for no longer than the time left before the deadline — and
///    goes back to 1; if the deadline has passed, it asks for no wait and goes
///    back to 1.
/// 7. So the first attempt that begins at or after the deadline is made, and
///    it is the last: the attempt after a wait the deadline cut short or, when
///    the deadline passed during an attempt, its veto or the count, the next
///    attempt, with no wait asked for before it. A store a writer leaves whole
///    by the deadline is passed.
///
/// **Where it waits.** Every wait — each backoff, and each turn of the wait
/// for R-X — is one call of `pause_for`. A caller passes the call's
/// [`super::EffectHooks::registry_pause`], whose default sleeps on the caller's
/// thread; the topology coordinator answers its messages for the length of
/// the wait instead, so no wait of an access it makes keeps a pipeline from
/// its grants (the record's §9.13, R1). A wait may therefore end after its
/// length, by the time the coordinator takes to answer a message; the
/// deadline and every check against it are unchanged.
///
/// **A wait that ends the access.** A `pause_for` that returns an error ends
/// the access at once with that error: no attempt follows it. A sleep never
/// does. The topology coordinator's does once a message it answered during the
/// wait has ended its command — a shutdown, or an error that ends it — so the
/// transition waiting on the access stops there (the record's §9.16, I2-1).
///
/// **The bound, end to end.** One nominal deadline,
/// [`seams::REGISTRY_ACCESS_DEADLINE`] after the call begins, and one admission rule:
/// no attempt is admitted after the first that begins at or after the
/// deadline. Each wait, for R-X or a backoff, is asked for no longer than the
/// time left before the deadline, and none is asked for once it has passed.
/// Nothing else is bounded here: when a wait wakes, how the thread is
/// scheduled, the bookkeeping between an attempt and its check (the count — in
/// a test build `note_contended` and its locks — and the clock read), and the
/// runtime of each attempt and of each veto. Nothing interrupts an attempt or a
/// veto that has started — killing a Git writer mid-write is exactly what
/// leaves a torn registration — so the access ends after the last attempt it
/// admits and the veto after it, at a time this function does not bound.
///
/// **What it returns:** `Ok` from the first successful attempt; the failed
/// attempt's own error, unchanged, when `again` answers `Return`; the error of
/// a wait `pause_for` ended; otherwise [`UpstrokeError::RegistryRefused`],
/// whose message names the store, the deadline, the attempt count, the last
/// failure's text and, for a veto that could not decide, why — resumable, and
/// never `UpstrokeError::Git`.
///
/// `common_git_dir` is the canonical common git directory, as
/// [`super::WorkspaceManager::common_git_dir`] holds it: R-X's key, and the store a
/// refusal names is `<common_git_dir>/worktrees`. A caller that passes another
/// spelling shares no R-X with this process's manager of the repository.
///
/// # Errors
///
/// The attempt's own error when `again` answers `Return`, the error of a wait
/// `pause_for` ended, and [`UpstrokeError::RegistryRefused`] as above.
pub(crate) fn tolerant_registry_access<T>(
    common_git_dir: &Path,
    hold: RegistryHold,
    pause_for: &mut dyn FnMut(std::time::Duration) -> Result<(), UpstrokeError>,
    again: &mut dyn FnMut() -> Again,
    attempt: &mut dyn FnMut() -> Result<T, UpstrokeError>,
) -> Result<T, UpstrokeError> {
    seams::note_access_start(common_git_dir);
    let limit = seams::registry_access_deadline(common_git_dir);
    let deadline = seams::registry_now(common_git_dir) + limit;
    let store = common_git_dir.join("worktrees");
    let mut pause = std::time::Duration::from_millis(1);
    let mut attempts: u32 = 0;
    let mut last: Option<UpstrokeError> = None;
    loop {
        let mut began = None;
        let Some(outcome) =
            with_registry(common_git_dir, hold, deadline, &mut *pause_for, &mut || {
                began = Some(seams::registry_now(common_git_dir));
                attempt()
            })?
        else {
            return Err(registry_lock_refusal(
                &store,
                hold,
                limit,
                attempts,
                last.as_ref(),
            ));
        };
        attempts = attempts.saturating_add(1);
        let failure = match outcome {
            Ok(value) => return Ok(value),
            Err(failure) => failure,
        };
        match again() {
            Again::Return => return Err(failure),
            Again::Undecidable { why } => {
                return Err(UpstrokeError::RegistryRefused {
                    message: format!(
                        "a worktree registry access of {} stopped after {attempts} attempt(s): \
                         whether another attempt is safe could not be decided ({why}); the last \
                         attempt failed with: {failure}",
                        store.display()
                    ),
                });
            }
            Again::Attempt => {}
        }
        seams::note_contended(common_git_dir);
        if began.is_none_or(|began| began >= deadline) {
            return Err(UpstrokeError::RegistryRefused {
                message: format!(
                    "the worktree registry {} kept this access from completing until its \
                     deadline ({limit:?}): {attempts} attempt(s), the last \
                     failed with: {failure}",
                    store.display()
                ),
            });
        }
        let now = seams::registry_now(common_git_dir);
        if now < deadline {
            pause_for(pause.min(deadline.saturating_duration_since(now)))?;
            pause = pause.saturating_mul(2).min(REGISTRY_BACKOFF_CEILING);
        }
        last = Some(failure);
    }
}

/// The refusal of an access whose wait for R-X reached its deadline: what held
/// it, and what the attempts before the wait met, if any ran.
fn registry_lock_refusal(
    store: &Path,
    hold: RegistryHold,
    limit: std::time::Duration,
    attempts: u32,
    last: Option<&UpstrokeError>,
) -> UpstrokeError {
    let holder = match hold {
        RegistryHold::Exclusive => "its adds or another torn-registration plan",
        RegistryHold::Unheld | RegistryHold::Shared => "its torn-registration plan",
    };
    let before = match last {
        Some(failure) => format!("{attempts} attempt(s) ran, the last failed with: {failure}"),
        None => "no attempt ran".to_owned(),
    };
    UpstrokeError::RegistryRefused {
        message: format!(
            "this process's registry lock for the worktree registry {} stayed held by {holder} \
             until the access's deadline ({limit:?}); {before}",
            store.display()
        ),
    }
}

#[cfg(test)]
pub(super) mod seams {
    use std::path::{Path, PathBuf};

    /// How many times a registry access has decided to attempt again, per common
    /// git dir exactly as the caller passed it: the test handshake of
    /// [`super::tolerant_registry_access`]'s contract (`CONTENDED_ATTEMPTS`, the record's
    /// §6.4). A test that must finish a tear only after an access has failed once
    /// on it waits, with a watchdog, for [`contended_attempts`] to exceed its value
    /// before the access began. Never reset or decremented, and keyed per
    /// repository, so two such tests in one suite do not overwrite each other.
    pub(crate) static CONTENDED_ATTEMPTS: std::sync::Mutex<
        std::collections::BTreeMap<PathBuf, usize>,
    > = std::sync::Mutex::new(std::collections::BTreeMap::new());

    /// The count of [`CONTENDED_ATTEMPTS`] for one common git dir; 0 before any.
    pub(crate) fn contended_attempts(common_git_dir: &Path) -> usize {
        CONTENDED_ATTEMPTS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(common_git_dir)
            .copied()
            .unwrap_or(0)
    }

    /// The `#[cfg(test)]` half of the contended-attempt seam: one more `Attempt`
    /// answer for `common_git_dir`, counted before the deadline check and the
    /// sleep. See the `#[cfg(not(test))]` twin beside `REGISTRY_ACCESS_DEADLINE`.
    ///
    /// When a test holds the next such answer for `common_git_dir`
    /// ([`hold_next_contended`]), the access waits here, after counting it and
    /// before its deadline check and its sleep, until the holder releases it: so a
    /// test that samples what the failed attempt and its veto left reads it
    /// before the next attempt and the next veto can change it. The hold is taken
    /// by the first answer and serves only it.
    pub(super) fn note_contended(common_git_dir: &Path) {
        {
            let mut table = CONTENDED_ATTEMPTS
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let count = table.entry(common_git_dir.to_path_buf()).or_default();
            *count = count.saturating_add(1);
        }
        let held = CONTENDED_HOLDS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(common_git_dir);
        if let Some(released) = held {
            // Bounded: a holder that never releases is a wedged test, and the
            // access then goes on to its deadline as if nothing held it. A sender
            // dropped unsent releases the access at once, as a send does, so the
            // code under test never waits on a holder that is gone. Whether the
            // holder let go or failed is not this access's to judge: it may run on
            // a pipeline, whose panic becomes a judgement, so the test that owns
            // the holder joins it and fails on its failure (standards §10).
            let _ = released.recv_timeout(std::time::Duration::from_secs(60));
        }
    }

    /// The holds tests have placed on the next `Attempt` answer of an access, per
    /// common git dir exactly as the caller passed it ([`note_contended`]).
    static CONTENDED_HOLDS: std::sync::Mutex<
        std::collections::BTreeMap<PathBuf, std::sync::mpsc::Receiver<()>>,
    > = std::sync::Mutex::new(std::collections::BTreeMap::new());

    /// Hold the next `Attempt` answer of an access over `common_git_dir` until the
    /// returned sender sends or is dropped ([`note_contended`]). A drop releases
    /// the access as a send does, so the release alone cannot tell a holder that
    /// let go from one that failed: a test that hands the sender to a thread joins
    /// that thread and fails on its failure (standards §10).
    pub(crate) fn hold_next_contended(common_git_dir: &Path) -> std::sync::mpsc::Sender<()> {
        let (release, released) = std::sync::mpsc::channel();
        CONTENDED_HOLDS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(common_git_dir.to_path_buf(), released);
        release
    }

    /// The `#[cfg(test)]` half of the access-start seam; see the
    /// `#[cfg(not(test))]` twin beside `REGISTRY_ACCESS_DEADLINE`.
    #[inline]
    pub(super) fn note_access_start(common_git_dir: &Path) {
        super::super::fixture::note_access_start(common_git_dir);
    }

    /// The `#[cfg(test)]` half of the slept-pause seam; see the
    /// `#[cfg(not(test))]` twin beside [`super::sleep_for`].
    #[inline]
    pub(super) fn note_slept_pause() {
        super::super::fixture::note_slept_pause();
    }

    /// The registry access deadline under test: short, so that a test meeting a
    /// tear it planted does not wait out the production one. See the
    /// `#[cfg(not(test))]` twin.
    pub(in super::super) const REGISTRY_ACCESS_DEADLINE: std::time::Duration =
        std::time::Duration::from_millis(500);

    /// The deadlines tests have given the registry accesses over one common git
    /// dir, exactly as the caller passes it, each with the number of live guards
    /// that hold it ([`RegistryDeadline`]). Keyed per repository, as
    /// [`CONTENDED_ATTEMPTS`] is, so a deadline one test sets reaches no other
    /// test's accesses, on whichever thread they run.
    static REGISTRY_DEADLINES: std::sync::Mutex<
        std::collections::BTreeMap<PathBuf, (std::time::Duration, usize)>,
    > = std::sync::Mutex::new(std::collections::BTreeMap::new());

    /// The `#[cfg(test)]` half of the deadline seam: [`REGISTRY_ACCESS_DEADLINE`],
    /// unless a live [`RegistryDeadline`] gives `common_git_dir` another. See the
    /// `#[cfg(not(test))]` twin beside `REGISTRY_ACCESS_DEADLINE`.
    pub(super) fn registry_access_deadline(common_git_dir: &Path) -> std::time::Duration {
        REGISTRY_DEADLINES
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(common_git_dir)
            .map_or(REGISTRY_ACCESS_DEADLINE, |(deadline, _)| *deadline)
    }

    /// While this guard lives, every registry access over its common git dir that
    /// begins waits to the guard's deadline rather than to
    /// [`REGISTRY_ACCESS_DEADLINE`]. For a test whose own act ends the access's
    /// wait once the code under test reaches the point the test is about -- a
    /// prober that finishes its tear, a scheduler that injects a shutdown -- so
    /// that how long the platform takes to get there does not make the access
    /// refuse first, as long as time remains when it reads its clock after a
    /// failed attempt's veto and count: with the guard's deadline passed by then,
    /// it asks for no wait (the record's §9.34). Guards over one directory nest;
    /// its entry goes when the last drops.
    pub(crate) struct RegistryDeadline {
        common_git_dir: PathBuf,
    }

    impl RegistryDeadline {
        pub(crate) fn hold(common_git_dir: &Path, deadline: std::time::Duration) -> Self {
            let mut table = REGISTRY_DEADLINES
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let held = table
                .entry(common_git_dir.to_path_buf())
                .or_insert((deadline, 0));
            *held = (deadline, held.1.saturating_add(1));
            Self {
                common_git_dir: common_git_dir.to_path_buf(),
            }
        }
    }

    impl Drop for RegistryDeadline {
        fn drop(&mut self) {
            let mut table = REGISTRY_DEADLINES
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(held) = table.get_mut(&self.common_git_dir) {
                held.1 = held.1.saturating_sub(1);
                if held.1 == 0 {
                    table.remove(&self.common_git_dir);
                }
            }
        }
    }

    /// The clocks tests have given the registry accesses over one common git dir,
    /// exactly as the caller passes it, each with its reading and the number of
    /// live guards that hold it ([`RegistryClock`]). Keyed per repository, as
    /// [`REGISTRY_DEADLINES`] is, so a clock one test holds reaches no other
    /// test's accesses, on whichever thread they run.
    pub(in super::super) static REGISTRY_CLOCKS: std::sync::Mutex<
        std::collections::BTreeMap<PathBuf, (std::time::Instant, usize)>,
    > = std::sync::Mutex::new(std::collections::BTreeMap::new());

    /// The `#[cfg(test)]` half of the clock seam: the monotonic clock, unless a
    /// live [`RegistryClock`] gives `common_git_dir` its own. See the
    /// `#[cfg(not(test))]` twin beside `REGISTRY_ACCESS_DEADLINE`.
    pub(in super::super) fn registry_now(common_git_dir: &Path) -> std::time::Instant {
        REGISTRY_CLOCKS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(common_git_dir)
            .map_or_else(crate::workspace_manager::monotonic_now, |(reading, _)| {
                *reading
            })
    }

    /// While this guard lives, every registry access over its common git dir
    /// reads its time from a logical clock instead of the monotonic one. The clock
    /// reads the monotonic clock once, when the first guard is taken, and from
    /// then on moves only by [`RegistryClock::advance`]: by what the test moves it
    /// by, and by the waits the access asks its `pause_for` for, when the test's
    /// `pause_for` advances it by them. How the host schedules the test's threads
    /// therefore neither moves the clock nor reorders what the test did by it (the
    /// record's §9.33). Guards over one directory nest and share one clock; its
    /// entry goes when the last drops, on an unwinding as on a return. The clock
    /// takes only its table's lock, and waits for nothing else.
    pub(crate) struct RegistryClock {
        common_git_dir: PathBuf,
    }

    impl RegistryClock {
        pub(crate) fn hold(common_git_dir: &Path) -> Self {
            let mut table = REGISTRY_CLOCKS
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let held = table
                .entry(common_git_dir.to_path_buf())
                .or_insert((crate::workspace_manager::monotonic_now(), 0));
            held.1 = held.1.saturating_add(1);
            Self {
                common_git_dir: common_git_dir.to_path_buf(),
            }
        }

        /// The clock's reading: what the accesses over its directory read.
        pub(crate) fn now(&self) -> std::time::Instant {
            registry_now(&self.common_git_dir)
        }

        /// Move the clock on by `by`.
        pub(crate) fn advance(&self, by: std::time::Duration) {
            if let Some(held) = REGISTRY_CLOCKS
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .get_mut(&self.common_git_dir)
            {
                held.0 += by;
            }
        }
    }

    impl Drop for RegistryClock {
        fn drop(&mut self) {
            let mut table = REGISTRY_CLOCKS
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(held) = table.get_mut(&self.common_git_dir) {
                held.1 = held.1.saturating_sub(1);
                if held.1 == 0 {
                    table.remove(&self.common_git_dir);
                }
            }
        }
    }
}
