use std::path::Path;

use super::root::RootDerived;
use crate::error::UpstrokeError;
use crate::rundir::{RunDirHooks, RunLock, WorktreeLock};

// This witness owns the worktree lease and run lock for recovery's sole writer.
// `take` acquires the worktree lease before the run lock. The funnels arbitrate
// ownership through atomic claims and OS locks, refusing competing owners or
// surviving cleanup holds. If run-lock acquisition fails, the local worktree
// guard drops. Later failures and command exit drop both guards; process death
// releases the OS locks. Keep `_run` before `_worktree`: declaration-order drop
// releases the run lock first, reversing acquisition.
#[derive(Debug)]
pub struct LocksHeld {
    root: RootDerived,
    _run: RunLock,
    _worktree: WorktreeLock,
}

impl LocksHeld {
    pub fn take(
        root: RootDerived,
        repo_root: &Path,
        worktree_git_dir: &Path,
        hooks: &mut dyn RunDirHooks,
    ) -> Result<Self, UpstrokeError> {
        let worktree = WorktreeLock::acquire_in_hooked(repo_root, worktree_git_dir, hooks)?;
        let run = RunLock::acquire_hooked(root.public_dir(), hooks)?;
        Ok(Self {
            root,
            _run: run,
            _worktree: worktree,
        })
    }

    #[must_use]
    pub fn root(&self) -> &RootDerived {
        &self.root
    }

    #[must_use]
    pub fn cleanup_scope(&self) -> crate::rundir::CleanupScope {
        self._run.enter_cleanup_scope()
    }

    #[must_use]
    pub fn into_guards(self) -> (RunLock, WorktreeLock, RootDerived) {
        // Transfer live guards without unlocking. The recipient keeps both for
        // the command and must release the run lock before the worktree lease.
        (self._run, self._worktree, self.root)
    }
}
