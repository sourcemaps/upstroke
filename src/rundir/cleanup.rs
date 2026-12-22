//! R28 crash-cleanup lease probes (`take`, `is_held`) and per-thread cleanup
//! scope guards (`CleanupLease`, `CleanupScope`, `enter`,
//! `enter_carried_cleanup_scope`, `active_paths`).
//!
//! The private lock primitives (`take`, `is_held`) are called solely inside
//! `src/rundir/locks.rs`'s `Lock.ProbeCleanupExclusive` and
//! `Lock.ObserveCleanupHold` funnels.

// Allowlist placement: the funnel section of `effects/allowlist.toml`, which
// carries this module's review clause. `effect_site_inventory.mechanism` (2).
#![allow(clippy::disallowed_methods)]
#![forbid(clippy::disallowed_types, clippy::disallowed_macros)]

#[cfg(unix)]
mod scopes;

use std::marker::PhantomData;
use std::path::Path;
use std::rc::Rc;

use crate::error::UpstrokeError;

#[cfg(unix)]
use self::scopes::ACTIVE;
#[cfg(unix)]
use super::locks::refused;
#[cfg(unix)]
use std::fs::File;
#[cfg(unix)]
use std::os::fd::AsRawFd;
#[cfg(unix)]
use std::path::PathBuf;

/// A second, Unix-only lock used as a crash-cleanup lease. Each external agent
/// reaper opens its own shared hold; `resume` needs the exclusive side, so a
/// hard-killed conductor cannot hand over the run before cleanup is complete.
#[cfg(unix)]
pub(super) fn cleanup_lock_file(public: &Path) -> PathBuf {
    public.join("cleanup.lock")
}

#[cfg(unix)]
#[derive(Debug)]
pub(super) struct CleanupLease {
    path: PathBuf,
}

#[cfg(unix)]
#[derive(Debug)]
pub(crate) struct CleanupScope {
    path: PathBuf,
    _thread: PhantomData<Rc<()>>,
}

#[cfg(unix)]
impl Drop for CleanupScope {
    fn drop(&mut self) {
        ACTIVE.with(|active| {
            let mut active = active.borrow_mut();
            let remove = if let Some(count) = active.get_mut(&self.path) {
                *count = count.saturating_sub(1);
                *count == 0
            } else {
                false
            };
            if remove {
                active.remove(&self.path);
            }
        });
    }
}

#[cfg(unix)]
pub(super) fn enter(lease: &CleanupLease) -> CleanupScope {
    ACTIVE.with(|active| {
        let mut active = active.borrow_mut();
        *active.entry(lease.path.clone()).or_default() += 1;
    });
    CleanupScope {
        path: lease.path.clone(),
        _thread: PhantomData,
    }
}

/// Enter, on this thread and for as long as the returned scopes live, the
/// cleanup scope of each lease path a call carried across a thread
/// boundary (`CallParts::leases`, which a worker or pipeline's `Carried`
/// call fills from its coordinator's own scope).
///
/// `spawn_reaper` merges the asking thread's scope into every reaper it
/// forks, so a container invocation that enters its carried paths here
/// for its whole duration has every bounded runtime question it asks on
/// this thread -- whatever runtime method asks it, the ones that take no
/// lease argument included -- fork its helper's reaper holding them
/// (`PR12-INV9-CONTAINER-HELPER-CLEANUP-LEASE`). Each scope is the
/// existing guard and leaves its path's scope at its drop; nothing here
/// opens a file, takes a lock or reaches another thread.
#[cfg(unix)]
pub(crate) fn enter_carried_cleanup_scope(paths: &[PathBuf]) -> Vec<CleanupScope> {
    paths
        .iter()
        .map(|path| {
            ACTIVE.with(|active| {
                *active.borrow_mut().entry(path.clone()).or_default() += 1;
            });
            CleanupScope {
                path: path.clone(),
                _thread: PhantomData,
            }
        })
        .collect()
}

#[cfg(unix)]
pub(super) fn take(public: &Path) -> Result<CleanupLease, UpstrokeError> {
    let path = cleanup_lock_file(public);
    let file = File::options()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(&path)
        .map_err(|source| UpstrokeError::Io {
            path: path.clone(),
            source,
        })?;
    let result = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    if result != 0 {
        let source = std::io::Error::last_os_error();
        if matches!(
            source.raw_os_error(),
            Some(code) if code == libc::EWOULDBLOCK || code == libc::EAGAIN
        ) {
            return Err(refused(public, &path, None));
        }
        return Err(UpstrokeError::Io { path, source });
    }
    // This probe proves no prior crash reaper remains. Do not retain the
    // lock in the conductor: arbitrary forked children would inherit its
    // open file description and recreate the false-liveness window the
    // primary fcntl lock deliberately avoids. Each cleanup reaper instead
    // reopens `path` and owns an independent shared hold.
    if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_UN) } != 0 {
        return Err(UpstrokeError::Io {
            path,
            source: std::io::Error::last_os_error(),
        });
    }
    Ok(CleanupLease { path })
}

#[cfg(unix)]
pub(super) fn is_held(public: &Path) -> bool {
    let path = cleanup_lock_file(public);
    let file = match File::options().read(true).write(true).open(&path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return false,
        // An existing lease file that cannot be inspected is not evidence
        // that cleanup finished. Keep liveness fail-closed just as the
        // primary lock does for an unreportable holder.
        Err(_) => return true,
    };
    if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
        let _ = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_UN) };
        false
    } else {
        true
    }
}

#[cfg(unix)]
pub(crate) fn active_paths() -> Vec<PathBuf> {
    ACTIVE.with(|active| active.borrow().keys().cloned().collect())
}

#[cfg(not(unix))]
#[derive(Debug)]
pub(super) struct CleanupLease;

#[cfg(not(unix))]
#[derive(Debug)]
pub(crate) struct CleanupScope {
    _thread: PhantomData<Rc<()>>,
}

#[cfg(not(unix))]
impl Drop for CleanupScope {
    fn drop(&mut self) {}
}

#[cfg(not(unix))]
pub(super) fn take(_: &Path) -> Result<CleanupLease, UpstrokeError> {
    Ok(CleanupLease)
}

#[cfg(not(unix))]
pub(super) fn is_held(_: &Path) -> bool {
    false
}

#[cfg(not(unix))]
pub(super) fn enter(_lease: &CleanupLease) -> CleanupScope {
    CleanupScope {
        _thread: PhantomData,
    }
}
