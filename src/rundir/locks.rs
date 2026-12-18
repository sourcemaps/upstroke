//! Lock-group funnels (`Lock.AcquireRun`, `Lock.AcquireWorktree`,
//! `Lock.ProbeCleanupExclusive`, `Lock.Release`, `Lock.CreateWorktreeLockFile`,
//! `Lock.ObserveCleanupHold`), run/worktree lock handles (`WorktreeLock`,
//! `RunLock`), liveness probe (`is_running`), and platform lock primitives.

// Allowlist placement: the funnel section of `effects/allowlist.toml`, which
// carries this module's review clause. `effect_site_inventory.mechanism` (2).
#![allow(clippy::disallowed_methods)]
#![forbid(clippy::disallowed_types, clippy::disallowed_macros)]

use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use crate::error::UpstrokeError;
use crate::topology::effects::{EffectSiteId, LockSite};
use crate::workspace::Workspace;

use super::{NoHooks, RunDirHooks, cleanup, funnel, public_dir, run_dir_names};

/// The lock beside one run's ops surface.
///
/// Takes the public directory rather than a whole [`super::RunPaths`] because
/// the lock lives in the public half by construction. Two callers only ever
/// want to know whether a run is live — `upstroke answer`, and the resume that
/// must claim the run *before* it has read where the private half went — and
/// neither has a private path to offer. Asking them for one invited passing
/// the public path twice, which would have quietly become wrong the moment
/// liveness consulted anything but the lock.
pub fn lock_file(public: &Path) -> PathBuf {
    public.join("run.lock")
}

/// The physical worktree's lock file: what [`WorktreeLock`] takes, and what a
/// container runner's dormant label backstop asks `F_GETLK` of at its
/// coordinator's death before it may act (`PR12-INV9-CONTAINER-HELPER-CLEANUP-LEASE`).
pub(crate) fn worktree_lock_file(worktree_git_dir: &Path) -> PathBuf {
    worktree_git_dir.join("upstroke-worktree.lock")
}

/// An exclusive lease on the physical worktree shared by every run directory.
///
/// A per-run lock protects one log, but two distinct runs still share HEAD, the
/// index, and every working-tree byte. The engine therefore holds this outer
/// lease before either a fresh run or a resume can inspect or mutate Git state.
#[derive(Debug)]
pub struct WorktreeLock {
    _file: Option<File>,
    claim: PathBuf,
}

impl Drop for WorktreeLock {
    fn drop(&mut self) {
        release_claim_after_file(self._file.take(), &self.claim, || {});
    }
}

impl WorktreeLock {
    /// Acquire the lease for `repo_root` without placing coordination state in
    /// the working tree. Kept as the public convenience API for existing
    /// callers; the engine already has the resolved [`Workspace`] and uses
    /// [`Self::acquire_in`] to avoid opening it twice.
    pub fn acquire(repo_root: &Path) -> Result<Self, UpstrokeError> {
        let workspace = Workspace::open(repo_root)?;
        let worktree_git_dir = workspace.worktree_git_dir()?;
        Self::acquire_in(workspace.root(), &worktree_git_dir)
    }

    pub(crate) fn acquire_in(
        repo_root: &Path,
        worktree_git_dir: &Path,
    ) -> Result<Self, UpstrokeError> {
        Self::acquire_in_hooked(repo_root, worktree_git_dir, &mut NoHooks)
    }

    /// The same lease, observed.
    ///
    /// Two sites, two rows: `Lock.CreateWorktreeLockFile` is the file itself
    /// (R25, repository-scoped, "created on first acquisition by any write
    /// command through the lock funnel … spans runs; never removed by a run"),
    /// and `Lock.AcquireWorktree` is this process's hold on it (R17, "released
    /// at process exit"). One `open` serves both because `create(true)` is how
    /// the file comes to exist; the funnel names the create even when the file
    /// was already there, since the alternative is a stat that another process
    /// can invalidate between the question and the answer.
    pub(crate) fn acquire_in_hooked(
        repo_root: &Path,
        worktree_git_dir: &Path,
        hooks: &mut dyn RunDirHooks,
    ) -> Result<Self, UpstrokeError> {
        let path = worktree_lock_file(worktree_git_dir);
        let claim = claim_key(worktree_git_dir).join("upstroke-worktree.lock");
        if !claims().insert(claim.clone()) {
            return Err(worktree_refused(repo_root, &path, Some(std::process::id())));
        }
        let taken = funnel(
            hooks,
            EffectSiteId::Lock(LockSite::CreateWorktreeLockFile),
            || {
                File::options()
                    .create(true)
                    .truncate(false)
                    .write(true)
                    .read(true)
                    .open(&path)
                    .map_err(|source| UpstrokeError::Io {
                        path: path.clone(),
                        source,
                    })
            },
        )
        .and_then(|file| {
            funnel(
                hooks,
                EffectSiteId::Lock(LockSite::AcquireWorktree),
                || match imp::take(&file) {
                    Holder::Nobody => Ok(()),
                    Holder::Someone { pid } => Err(worktree_refused(repo_root, &path, pid)),
                    Holder::Unknown(source) => Err(UpstrokeError::Io {
                        path: path.clone(),
                        source,
                    }),
                },
            )
            .map(|()| file)
        });
        match taken {
            Ok(file) => {
                // A killed conductor releases the primary worktree lease, but
                // its Unix cleanup reaper deliberately retains the old run's
                // cleanup lease until every agent process is gone, and so does
                // a `git update-ref` it spawned, for as long as that child
                // lives (`hold_cleanup_lease_for_child`). Check only after
                // taking the primary lease, closing the race where the
                // conductor dies between a scan and this acquisition.
                //
                // `run_dir_names`, not `list_runs`: the reader returns
                // committed directories only, and the run most likely to have
                // a reaper still settling its groups is precisely the one that
                // died before its log committed. Scanning the readers' view
                // would leave R28 held and unobserved for exactly that run.
                if let Some(cleaning) = run_dir_names(repo_root)
                    .into_iter()
                    .map(|run_id| public_dir(repo_root, &run_id))
                    .find(|public| observe_cleanup_hold(public, hooks))
                {
                    release_claim_after_file(Some(file), &claim, || {});
                    return Err(UpstrokeError::Refused {
                        message: format!(
                            "run `{}` still has a process of its own alive in worktree {} -- an agent-cleanup reaper, or a Git child writing one of its refs -- and that process holds the run's cleanup lease; refusing overlapping engine ownership",
                            cleaning.file_name().unwrap_or_default().to_string_lossy(),
                            repo_root.display()
                        ),
                    });
                }
                Ok(Self {
                    _file: Some(file),
                    claim,
                })
            }
            Err(error) => {
                claims().remove(&claim);
                Err(error)
            }
        }
    }
}

/// An exclusive hold on one run, released when this value drops.
///
/// Two engines on one run directory would interleave events into the log and
/// fight over the same git branch and working tree. An advisory OS lock is the
/// right shape for that because the operating system releases the primary
/// hold when the conductor dies. On Unix, live crash reapers retain only the
/// shared cleanup lease until their agent groups are quiescent. Neither hold
/// leaves a stale marker to clear by hand.
///
/// Which OS lock, though, is not a detail. See [`imp`].
#[derive(Debug)]
pub struct RunLock {
    pub(super) _file: Option<File>,
    _cleanup: cleanup::CleanupLease,
    /// The run this claimed in [`claims`], given back on drop.
    pub(super) claim: PathBuf,
}

impl Drop for RunLock {
    fn drop(&mut self) {
        self.release_file_then(|| {});
    }
}

impl RunLock {
    /// Close the process-scoped OS lock before publishing this process's claim
    /// as free. On POSIX, closing the old descriptor after another thread has
    /// acquired the same inode would release *all* of this process's locks on
    /// that inode, silently stripping the new owner's exclusion.
    pub(super) fn release_file_then(&mut self, after_close: impl FnOnce()) {
        release_claim_after_file(self._file.take(), &self.claim, after_close);
    }

    /// Take the lock on a run's public directory, or explain who has it.
    pub fn acquire(public: &Path) -> Result<Self, UpstrokeError> {
        Self::acquire_hooked(public, &mut NoHooks)
    }

    /// The same lock, observed. `Lock.AcquireRun` (R17) around the hold, and
    /// `Lock.ProbeCleanupExclusive` (R17, Unix) around the momentary exclusive
    /// probe that refuses while a surviving reaper still holds R28.
    pub fn acquire_hooked(
        public: &Path,
        hooks: &mut dyn RunDirHooks,
    ) -> Result<Self, UpstrokeError> {
        let path = lock_file(public);
        let claim = claim_key(public);
        // This process first, and not only as an optimisation: the OS lock
        // below is per-*process*, so it cannot tell one thread here from
        // another. `claims` is what makes two `acquire`s in one process behave
        // the way two engines do, and it is exact rather than advisory.
        if !claims().insert(claim.clone()) {
            return Err(refused(public, &path, Some(std::process::id())));
        }
        let taken = funnel(hooks, EffectSiteId::Lock(LockSite::AcquireRun), || {
            File::options()
                .create(true)
                .truncate(false)
                .write(true)
                .read(true)
                .open(&path)
                .map_err(|source| UpstrokeError::Io {
                    path: path.clone(),
                    source,
                })
                .and_then(|file| match imp::take(&file) {
                    Holder::Nobody => Ok(file),
                    Holder::Someone { pid } => Err(refused(public, &path, pid)),
                    // A lock that cannot be taken is not a lock that was taken.
                    // Say what actually failed rather than blaming an engine
                    // that may not exist.
                    Holder::Unknown(source) => Err(UpstrokeError::Io {
                        path: path.clone(),
                        source,
                    }),
                })
        });
        match taken {
            Ok(file) => match funnel(
                hooks,
                EffectSiteId::Lock(LockSite::ProbeCleanupExclusive),
                || cleanup::take(public),
            ) {
                Ok(cleanup) => Ok(Self {
                    _file: Some(file),
                    _cleanup: cleanup,
                    claim,
                }),
                Err(error) => {
                    release_claim_after_file(Some(file), &claim, || {});
                    Err(error)
                }
            },
            Err(error) => {
                claims().remove(&claim);
                Err(error)
            }
        }
    }

    /// Give the hold back, naming `Lock.Release`.
    ///
    /// `Drop` does the same thing through [`NoHooks`], so the release happens
    /// whether or not anybody asks for it — including when the process dies and
    /// the OS does it. This exists so the site can be observed executing.
    pub fn release(mut self, hooks: &mut dyn RunDirHooks) {
        let _ = funnel(hooks, EffectSiteId::Lock(LockSite::Release), || {
            self.release_file_then(|| {});
            Ok::<(), UpstrokeError>(())
        });
    }

    /// Bind subprocess cleanup started on this thread to this run.
    ///
    /// The lock itself remains `Send`; callers enter the scope only while
    /// synchronously driving the run, so a future executor can move ownership
    /// first and establish the context on its actual worker thread.
    ///
    /// The scope is owned rather than borrowed from the lock: the topology run
    /// carries its lock inside the handle it drives, and a scope borrowing that
    /// lock could not coexist with the `&mut self` every step needs. Each site
    /// that spawns host processes under the lock enters a scope for exactly
    /// that stretch and drops it before it returns, so no scope outlives the
    /// hold it names. The cover review of `8a5f59e8` found the integration
    /// path's reapers holding no lease at all (`PR8-R4-CLEANUP-LEASE`).
    pub(crate) fn enter_cleanup_scope(&self) -> cleanup::CleanupScope {
        cleanup::enter(&self._cleanup)
    }
}

/// `Lock.ObserveCleanupHold` — R28, observed and never owned.
///
/// `resource_accounting` R28: "a surviving Unix cleanup reaper's shared
/// `cleanup.lock` hold (one per reaper; a reaper may outlive the coordinator
/// while it settles its process groups) … observed (never owned or reset) by
/// the next coordinator through `cleanup::is_held` at worktree-lease
/// acquisition and through the exclusive cleanup probe at run-lock
/// acquisition, **both of which refuse until the hold is released**".
///
/// Read-only, which is why `LockSite::ObserveCleanupHold::is_read_only()` is
/// the one `true` in its group — and hooked all the same, because a site that
/// never calls its hooks cannot be shown to have executed.
#[must_use]
pub fn observe_cleanup_hold(public: &Path, hooks: &mut dyn RunDirHooks) -> bool {
    funnel(
        hooks,
        EffectSiteId::Lock(LockSite::ObserveCleanupHold),
        || Ok::<bool, UpstrokeError>(cleanup::is_held(public)),
    )
    .unwrap_or(
        // An observation that was made to fail is not an observation that
        // found nothing. R28 held is the fail-closed answer, exactly as
        // `is_running` treats a lock the OS will not report on.
        true,
    )
}

/// Release a process-scoped POSIX lock before another thread can observe the
/// in-process claim as free. This ordering is shared by ordinary `Drop` and by
/// rollback after the primary lock succeeded but the cleanup lease did not.
pub(super) fn release_claim_after_file(
    file: Option<File>,
    claim: &Path,
    after_close: impl FnOnce(),
) {
    drop(file);
    after_close();
    claims().remove(claim);
}

pub(super) fn refused(public: &Path, path: &Path, pid: Option<u32>) -> UpstrokeError {
    let who = match pid {
        Some(pid) => format!(" (pid {pid})"),
        None => String::new(),
    };
    UpstrokeError::Refused {
        message: format!(
            "another upstroke process{who} is already driving run `{}` (lock held on {}). Two \
             engines would interleave events and fight over the same branch — wait for it to \
             finish, or stop it first.",
            public.file_name().unwrap_or_default().to_string_lossy(),
            path.display()
        ),
    }
}

fn worktree_refused(repo_root: &Path, path: &Path, pid: Option<u32>) -> UpstrokeError {
    let who = match pid {
        Some(pid) => format!(" (pid {pid})"),
        None => String::new(),
    };
    UpstrokeError::Refused {
        message: format!(
            "another upstroke process{who} is already driving worktree {} (lock held on {}). Different run ids still share HEAD, the index, and working-tree bytes; wait for it to finish, or stop it first.",
            repo_root.display(),
            path.display()
        ),
    }
}

/// Who holds a run's lock.
#[derive(Debug)]
pub(super) enum Holder {
    Nobody,
    /// Somebody does. `pid` where the platform will say.
    Someone {
        pid: Option<u32>,
    },
    /// The call failed without answering the question.
    Unknown(io::Error),
}

/// Run and worktree locks this process holds, so that two `acquire`s here
/// behave like two engines.
///
/// It also keeps [`is_running`] away from a lock file this process already
/// holds — which on Unix is not tidiness but a correctness requirement, because
/// closing *any* descriptor for a file releases every `fcntl` lock this process
/// has on it. A bare `File::open` + drop in the holder would silently hand the
/// run away. Answering from here means that open never happens.
fn claims() -> &'static Claims {
    static CLAIMS: Claims = Claims {
        runs: Mutex::new(BTreeSet::new()),
    };
    &CLAIMS
}

#[derive(Debug)]
struct Claims {
    runs: Mutex<BTreeSet<PathBuf>>,
}

impl Claims {
    /// `true` if this process did not already hold it.
    fn insert(&self, key: PathBuf) -> bool {
        self.held().insert(key)
    }

    fn remove(&self, key: &Path) {
        self.held().remove(key);
    }

    fn contains(&self, key: &Path) -> bool {
        self.held().contains(key)
    }

    /// A panic in a lock holder must not take the run lock's bookkeeping with
    /// it: the set is still exactly as valid as it was before the panic.
    fn held(&self) -> std::sync::MutexGuard<'_, BTreeSet<PathBuf>> {
        self.runs
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// The run's identity for [`claims`], resolved so that two spellings of one
/// directory cannot look like two runs.
fn claim_key(public: &Path) -> PathBuf {
    fs::canonicalize(public).unwrap_or_else(|_| public.to_path_buf())
}

/// Whether a run is being driven right now, without disturbing the holder.
///
/// Read-only with respect to the run record. On Unix, `F_GETLK` asks who holds
/// the primary lock without taking one. Only when that lock is free does the
/// probe momentarily try the exclusive side of the cleanup lease; it never
/// creates or changes either file. A primary file that does not exist means
/// the run never started.
pub fn is_running(public: &Path) -> bool {
    // Asked and answered without touching the file. On Unix this is the branch
    // that keeps `fcntl`'s release-on-any-close from applying to us at all.
    if claims().contains(&claim_key(public)) {
        return true;
    }
    let file = match File::open(lock_file(public)) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return false,
        // An existing run whose lock cannot be inspected is not safe to call
        // dead. `acquire` will report the concrete IO error if a resume tries.
        Err(_) => return true,
    };
    match imp::holder(&file) {
        Holder::Nobody => observe_cleanup_hold(public, &mut NoHooks),
        Holder::Someone { .. } => true,
        // The opened-fine-but-cannot-be-locked case, which is not the same as
        // the unopenable file above and does not get the same answer. Locking
        // fails with `ENOLCK` or `EOPNOTSUPP` on filesystems that do not carry
        // locks — NFS, SMB, some container overlays — and it does so whether or
        // not an engine is driving the run.
        //
        // So the question is which way to be wrong when the OS refuses to say.
        // Answering "not running" makes `status` settle a working attempt as
        // cut off and print `state: interrupted … Continue it with: upstroke
        // resume <id>`, sending the operator to start a second engine on a
        // live run. Answering "running" costs a `status` that declines to
        // settle and says another process holds the run. One of those invents
        // a fact the operator will act on; the other admits the run may still
        // be going. `acquire` is the real guard against two engines either
        // way, and it reports this case as the IO error it is.
        Holder::Unknown(_) => true,
    }
}

/// The lock primitive, and why it is not `std`'s.
///
/// `File::try_lock` is `flock(2)` on Unix, and `flock` locks are held by the
/// *open file description*. `fork` duplicates every descriptor, so a child
/// inherits this lock and keeps holding it until it execs — which means an
/// engine that has finished and let go stays "locked" for as long as some
/// unrelated subprocess spawn is between `fork` and `exec`. Measured: hold a
/// lock, fork, release it, and a fresh probe still reports it taken.
///
/// That was papered over with a 500ms grace — believe contention only if it
/// persists — which is a timing proxy for a property the platform states
/// outright, and only ever probabilistic: a fork window longer than the grace
/// on a loaded machine still refuses a run that nothing is driving, and every
/// `status` of a live run paid the full half-second to find out.
///
/// `fcntl(F_SETLK)` locks are held by the *process*, and are documented not to
/// be inherited across `fork`. The grace disappears rather than being tuned.
///
/// Two things come with that, both measured rather than assumed:
///
/// - They do not exclude the same process from itself, which is what [`claims`]
///   is for.
/// - Closing **any** descriptor for the file releases every lock this process
///   holds on it, so a holder must never open its own lock file again.
///   [`is_running`] answers from [`claims`] before it would.
///
/// `F_OFD_SETLK` is not an escape from the first two: it is scoped to the open
/// file description, exactly like `flock`, and is inherited across `fork` in
/// exactly the same way.
///
/// Windows has neither hazard — `LockFileEx` is per-handle and there is no
/// `fork` — so it keeps std's implementation and this module is where the two
/// meet.
#[cfg(unix)]
pub(super) mod imp {
    use super::Holder;
    use std::fs::File;
    use std::io;
    use std::os::fd::AsRawFd;

    /// `F_WRLCK` and `F_UNLCK` are `c_int` on Linux and `c_short` on macOS,
    /// while `flock.l_type` is `c_short` on both. `Into<c_int>` accepts either
    /// — the reflexive conversion on Linux, the widening one on macOS — so the
    /// narrowing to `l_type` happens here and nowhere else.
    fn l_type(kind: impl Into<libc::c_int>) -> libc::c_short {
        kind.into() as libc::c_short
    }

    /// Take the exclusive lock, or say who has it.
    pub(super) fn take(file: &File) -> Holder {
        match set_lock(file, l_type(libc::F_WRLCK)) {
            Ok(()) => Holder::Nobody,
            Err(error) if would_block(&error) => Holder::Someone {
                pid: holding_pid(file),
            },
            Err(error) => Holder::Unknown(error),
        }
    }

    /// Ask who holds it, taking nothing. There is no shared lock to give back
    /// here and so no window in which this call is itself the holder.
    pub(in crate::rundir) fn holder(file: &File) -> Holder {
        match query(file) {
            Ok(Some(pid)) => Holder::Someone { pid: Some(pid) },
            Ok(None) => Holder::Nobody,
            Err(error) => Holder::Unknown(error),
        }
    }

    fn describe(kind: libc::c_short) -> libc::flock {
        libc::flock {
            l_type: kind,
            l_whence: libc::SEEK_SET as libc::c_short,
            // A zero length locks the whole file, however long it grows. The
            // file's contents are never read; it exists to be locked.
            l_start: 0,
            l_len: 0,
            l_pid: 0,
        }
    }

    fn set_lock(file: &File, kind: libc::c_short) -> io::Result<()> {
        let request = describe(kind);
        // `F_SETLK` never blocks, so unlike `flock` it has no interruptible
        // wait to be cut short — the `EINTR` retry the old loop carried has
        // nothing left to guard.
        if unsafe { libc::fcntl(file.as_raw_fd(), libc::F_SETLK, &request) } == 0 {
            return Ok(());
        }
        Err(io::Error::last_os_error())
    }

    /// `Some(pid)` if a conflicting lock exists, `None` if the file is free.
    fn query(file: &File) -> io::Result<Option<u32>> {
        let mut request = describe(l_type(libc::F_WRLCK));
        if unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETLK, &mut request) } != 0 {
            return Err(io::Error::last_os_error());
        }
        if request.l_type == l_type(libc::F_UNLCK) {
            return Ok(None);
        }
        Ok(Some(u32::try_from(request.l_pid).unwrap_or_default()))
    }

    /// Best effort: the holder may let go between the refusal and the question,
    /// and a name that might be stale is worth more than no name at all.
    fn holding_pid(file: &File) -> Option<u32> {
        query(file).ok().flatten()
    }

    fn would_block(error: &io::Error) -> bool {
        // POSIX allows either, and says a portable caller must accept both.
        matches!(
            error.raw_os_error(),
            Some(code) if code == libc::EACCES || code == libc::EAGAIN
        )
    }
}

#[cfg(windows)]
pub(super) mod imp {
    use super::Holder;
    use std::fs::File;
    use std::io;
    use std::os::windows::io::AsRawHandle;

    use windows_sys::Win32::Foundation::{ERROR_LOCK_VIOLATION, HANDLE};
    use windows_sys::Win32::Storage::FileSystem::{
        LOCKFILE_EXCLUSIVE_LOCK, LOCKFILE_FAIL_IMMEDIATELY, LockFileEx, UnlockFileEx,
    };
    use windows_sys::Win32::System::IO::OVERLAPPED;

    pub(super) fn take(file: &File) -> Holder {
        try_lock(file, true)
    }

    pub(in crate::rundir) fn holder(file: &File) -> Holder {
        match try_lock(file, false) {
            Holder::Nobody => match unlock(file) {
                Ok(()) => Holder::Nobody,
                Err(source) => Holder::Unknown(source),
            },
            other => other,
        }
    }

    fn try_lock(file: &File, exclusive: bool) -> Holder {
        let mut overlapped = OVERLAPPED::default();
        let flags = LOCKFILE_FAIL_IMMEDIATELY
            | if exclusive {
                LOCKFILE_EXCLUSIVE_LOCK
            } else {
                0
            };
        // SAFETY: `file` owns a live Windows handle, `overlapped` describes
        // offset zero, and the same whole-file range is used by every holder.
        let locked = unsafe {
            LockFileEx(
                file.as_raw_handle() as HANDLE,
                flags,
                0,
                u32::MAX,
                u32::MAX,
                &mut overlapped,
            )
        };
        if locked != 0 {
            return Holder::Nobody;
        }
        let source = io::Error::last_os_error();
        if source.raw_os_error() == Some(ERROR_LOCK_VIOLATION as i32) {
            // LockFileEx names no owner, and inventing one would be worse than
            // the shorter sentence.
            Holder::Someone { pid: None }
        } else {
            Holder::Unknown(source)
        }
    }

    fn unlock(file: &File) -> io::Result<()> {
        let mut overlapped = OVERLAPPED::default();
        // SAFETY: this releases exactly the range acquired in `try_lock`.
        if unsafe {
            UnlockFileEx(
                file.as_raw_handle() as HANDLE,
                0,
                u32::MAX,
                u32::MAX,
                &mut overlapped,
            )
        } != 0
        {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }
}
