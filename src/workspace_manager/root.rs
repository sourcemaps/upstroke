//! R18 execution-root creation and removal funnels (`Worktree.CreateExecutionRoot`,
//! `Worktree.RemoveExecutionRoot`).

// Allowlist placement: the funnel section of `effects/allowlist.toml`, which
// carries this module's review clause. `effect_site_inventory.mechanism` (2).
#![allow(clippy::disallowed_methods)]
#![forbid(clippy::disallowed_types, clippy::disallowed_macros)]

use std::borrow::Cow;
use std::fs;
use std::path::Path;

use crate::error::UpstrokeError;
use crate::topology::effects::{EffectSiteId, WorktreeSite};

use super::{
    DurabilityLedger, EffectHooks, Leaf, Primitive, RegistrationStore, WorkspaceManager,
    WriterProof, barriers_once_handles_close, directory_is_empty, funnel, refuse_reparse_points,
    strip_verbatim, sync_directory,
};

/// How `Worktree.CreateExecutionRoot` makes the root itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RootLeaf {
    /// `create_dir_all`: a root already there is reused.
    Reused,
    /// The parent chain with `create_dir_all`, then the root with one
    /// exclusive `create_dir`: a root already there — empty scaffolding, a
    /// link, anything — is refused, never adopted.
    Exclusive,
}

/// A manager's execution root, as a **fresh** run claims it.
///
/// `resource_accounting[R18]` lets a run account for, and remove, only a root
/// it made. [`WorkspaceManager::create_execution_root`] reuses whatever is at
/// the path, which is right for a resume recreating its recorded root and
/// wrong for a run that has never had one: a directory another actor put
/// there — empty scaffolding included — would become this run's to prune. So a
/// fresh run creates through this, and the answer says whether it claimed.
///
/// Its one method is the same `Worktree.CreateExecutionRoot` funnel under the
/// same name — the same revalidation, containment and reparse checks,
/// scaffolding, durability barrier and hook phases — differing only in the
/// leaf ([`RootLeaf::Exclusive`]), so the site, its inventory row and its
/// classification are the ones already there.
#[derive(Debug, Clone, Copy)]
pub struct FreshExecutionRoot<'a>(pub &'a WorkspaceManager);

impl FreshExecutionRoot<'_> {
    /// `Worktree.CreateExecutionRoot` (R18), claiming the root exclusively.
    ///
    /// # Errors
    ///
    /// [`FreshRootFailure::Unclaimed`] when nothing at the root's path is this
    /// call's: it was already there, a containment or reparse refusal or the
    /// before-phase hook stopped it, or the parent chain or the root could not
    /// be made. [`FreshRootFailure::Claimed`] when this call made the root and
    /// then failed — a scaffolding directory, the durability barrier, or the
    /// after-phase hook — so the root, whole or in part, is the caller's.
    pub fn create_execution_root(
        &self,
        hooks: &mut dyn EffectHooks,
    ) -> Result<(), FreshRootFailure> {
        let mut claimed = false;
        self.0
            .create_execution_root_as(hooks, RootLeaf::Exclusive, &mut claimed)
            .map_err(|error| {
                if claimed {
                    FreshRootFailure::Claimed(error)
                } else {
                    FreshRootFailure::Unclaimed(error)
                }
            })
    }
}

/// Why [`FreshExecutionRoot::create_execution_root`] failed, and whose the
/// root is.
#[derive(Debug)]
pub enum FreshRootFailure {
    /// Nothing at the root's path was made by this call: it is not the
    /// caller's to claim, change or delete.
    Unclaimed(UpstrokeError),
    /// This call made the root, then failed: the root, whole or in part, is
    /// the caller's.
    Claimed(UpstrokeError),
}

/// Whose execution root [`WorkspaceManager::remove_execution_root`] removes,
/// which decides whether the registration store is synced before it goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RootRemoval {
    /// The root of a run that is finalized, whose removals may have deleted
    /// registrations: the store's barriers are taken first.
    AtFinalization,
    /// The root of a run whose creation was aborted before it committed. It
    /// never made a registration, so no barrier is taken and none can keep the
    /// root.
    OfAbortedCreation,
}

impl WorkspaceManager {
    // -----------------------------------------------------------------------
    // R18 funnels
    // -----------------------------------------------------------------------

    /// `Worktree.CreateExecutionRoot` (R18).
    ///
    /// Idempotent: a root that is already there is reused, which is what a
    /// resume recreating its recorded root, recovery and the fixtures rely on.
    /// A fresh run claims its root with [`FreshExecutionRoot`] instead.
    ///
    /// # Errors
    ///
    /// The containment refusals, or an I/O error creating the directories.
    pub fn create_execution_root(&self, hooks: &mut dyn EffectHooks) -> Result<(), UpstrokeError> {
        self.create_execution_root_as(hooks, RootLeaf::Reused, &mut false)
    }

    /// The one primitive behind both forms of `Worktree.CreateExecutionRoot`:
    /// the same revalidation, funnel, scaffolding and barrier, and only the
    /// leaf's creation differs. `claimed` is set in the statement after an
    /// [`RootLeaf::Exclusive`] create of the leaf succeeds, inside the funnel,
    /// so a caller reads it after any error the funnel returns — a scaffolding
    /// directory, the barrier or the after-phase hook — and knows the root is
    /// its own.
    fn create_execution_root_as(
        &self,
        hooks: &mut dyn EffectHooks,
        leaf: RootLeaf,
        claimed: &mut bool,
    ) -> Result<(), UpstrokeError> {
        self.revalidate_pausing(hooks)?;
        let ledger = hooks.durability_ledger();
        funnel(
            hooks,
            EffectSiteId::Worktree(WorktreeSite::CreateExecutionRoot),
            || {
                self.revalidate_acted_through(Primitive::CreateExecutionRoot, None, None)?;
                match leaf {
                    RootLeaf::Reused => {
                        fs::create_dir_all(&self.execution_root).map_err(|source| {
                            UpstrokeError::Filesystem {
                                operation: "create",
                                path: self.execution_root.clone(),
                                source,
                            }
                        })?
                    }
                    RootLeaf::Exclusive => {
                        if let Some(parent) = self.execution_root.parent() {
                            fs::create_dir_all(parent).map_err(|source| {
                                UpstrokeError::Filesystem {
                                    operation: "create",
                                    path: parent.to_path_buf(),
                                    source,
                                }
                            })?;
                        }
                        fs::create_dir(&self.execution_root).map_err(|source| {
                            UpstrokeError::Filesystem {
                                operation: "create",
                                path: self.execution_root.clone(),
                                source,
                            }
                        })?;
                        *claimed = true;
                    }
                }
                for directory in [
                    self.execution_root.join("intents"),
                    self.execution_root.join("tasks"),
                    self.execution_root.join("merge"),
                    self.execution_root.join("snapshots"),
                    self.hooks_dir(),
                ] {
                    fs::create_dir_all(&directory).map_err(|source| UpstrokeError::Filesystem {
                        operation: "create",
                        path: directory,
                        source,
                    })?;
                }
                sync_directory(&self.execution_root, &ledger)
            },
        )
    }

    /// `Worktree.RemoveExecutionRoot` (R18).
    ///
    /// `resource_accounting[R18].lifecycle`: "pruned by finalization when
    /// empty; otherwise resumably_open". The answer says which happened, so a
    /// caller cannot read "did nothing" as "removed".
    ///
    /// **The final sweep comes first** ([`Self::sweep_earlier_instances`]):
    /// terminal finalization calls this last, after its scrubs, and an earlier
    /// incarnation's writer that recreated its instance after its kind's scrub
    /// would otherwise keep the root with no walk left to reach it (the
    /// follow-up C record, §5.4). The R18 site itself still removes only the
    /// scaffolding and the root.
    ///
    /// **Then, at finalization, the registration store's barriers**, whether or
    /// not the sweep removed anything, while the root is there and before the
    /// site removes anything ([`Self::sync_registration_store`]). The root of
    /// an aborted creation takes none ([`RootRemoval::OfAbortedCreation`]).
    ///
    /// # Errors
    ///
    /// The containment refusals, the sweep's refusals, at finalization the
    /// refusal of a store that is no longer the one the manager was derived
    /// over, or an I/O error.
    pub fn remove_execution_root(
        &self,
        hooks: &mut dyn EffectHooks,
        removal: RootRemoval,
    ) -> Result<bool, UpstrokeError> {
        self.revalidate_pausing(hooks)?;
        self.sweep_earlier_instances(hooks)?;
        let ledger = hooks.durability_ledger();
        funnel(
            hooks,
            EffectSiteId::Worktree(WorktreeSite::RemoveExecutionRoot),
            || {
                self.revalidate_acted_through(Primitive::RemoveExecutionRoot, None, None)?;
                match fs::symlink_metadata(&self.execution_root) {
                    Ok(_) => {}
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                        return Ok(false);
                    }
                    Err(source) => {
                        return Err(UpstrokeError::Io {
                            path: self.execution_root.clone(),
                            source,
                        });
                    }
                }
                if removal == RootRemoval::AtFinalization {
                    barriers_once_handles_close(|| self.sync_registration_store(&ledger))?;
                }
                for scaffolding in [
                    self.hooks_dir(),
                    self.execution_root.join("intents"),
                    self.execution_root.join("tasks"),
                    self.execution_root.join("merge"),
                    self.execution_root.join("snapshots"),
                ] {
                    if !directory_is_empty(&scaffolding)? {
                        continue;
                    }
                    // Empty a moment ago, so a failure to remove it is a
                    // failure to report, not a race to swallow: a scaffolding
                    // directory nothing can remove is what keeps the root.
                    match fs::remove_dir(&scaffolding) {
                        Ok(()) => {}
                        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                        Err(source) => {
                            return Err(UpstrokeError::Filesystem {
                                operation: "remove",
                                path: scaffolding,
                                source,
                            });
                        }
                    }
                }
                if !directory_is_empty(&self.execution_root)? {
                    return Ok(false);
                }
                // Empty a moment ago; gone now means another remover won,
                // and the answer is the same: the root is pruned.
                match fs::remove_dir(&self.execution_root) {
                    Ok(()) => Ok(true),
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(true),
                    Err(source) => Err(UpstrokeError::Filesystem {
                        operation: "remove",
                        path: self.execution_root.clone(),
                        source,
                    }),
                }
            },
        )
    }

    /// Take the barriers of a registration's removal once more, on the store
    /// this manager was derived over: the store's, that of the directory above
    /// it, and that of the common git directory, which holds the store or the
    /// link to it.
    ///
    /// A removal refused its barrier is made again by the walk that finds its
    /// slot, by its intent, its directory or its registration. An instance an
    /// earlier incarnation's writer added has no intent, so once its checkout
    /// and registration are deleted no walk finds it. The root's removal is the
    /// run's last step, with none after it that would take the barrier, so one
    /// refused here keeps the root and everything in it.
    ///
    /// The store is proven first, as it is for a removal that binds no
    /// registration, because a barrier taken through a link to another
    /// directory would answer for that directory: the repository's own must not
    /// be a link, and the link of one pinned at derivation must still lead to
    /// its target. A store that is gone, by its name or behind its link
    /// ([`Self::store_gone_behind_link`]), has nothing to sync, and its absence
    /// is held by the directory above it. Whether it is gone behind its link is
    /// asked only of a store that could not be proven, because it may go while
    /// it is being proven. The caller waits while another removal is taking the
    /// store away ([`barriers_once_handles_close`]).
    ///
    /// # Errors
    ///
    /// The refusal of a store that is a link where none was pinned, or whose
    /// link leads to another directory, or an I/O error, which a removed link
    /// is, and one that leads nowhere while the pinned target is still there.
    fn sync_registration_store(&self, ledger: &DurabilityLedger) -> Result<(), UpstrokeError> {
        let named = self.common_git_dir.join("worktrees");
        let proven = match &self.store {
            RegistrationStore::Own => {
                refuse_reparse_points(&self.common_git_dir, &named, Leaf::Directory)
                    .map(|()| Cow::Owned(named))
            }
            RegistrationStore::Pinned(target) => {
                refuse_another_store(&named, target).map(|()| Cow::Borrowed(target.as_path()))
            }
        };
        let store = proven.or_else(|refused| self.store_gone_behind_link()?.ok_or(refused))?;
        sync_directory_if_there(&store, ledger)?;
        // A store at the root of its volume has nothing above it.
        let above = store
            .parent()
            .filter(|above| *above != self.common_git_dir.as_path());
        if let Some(above) = above {
            sync_directory_if_there(above, ledger)?;
        }
        sync_directory(&self.common_git_dir, ledger)
    }

    /// Terminal finalization's final sweep: every instance of an earlier
    /// incarnation, or untagged, that the execution root's slot namespaces or
    /// the registry hold ([`Self::earlier_instances`], sources 2 and 3 of
    /// [`Self::intents`], over all three namespaces), each removed with
    /// force through its own kind's removal site, bound to its own
    /// registration, as every walk removes one.
    ///
    /// **What it leaves.** This incarnation's own instances: at the last step
    /// of a `Complete` or `Halted` finalization the scrubs have removed them,
    /// a torn one no intent names stays the finalizer's refusal, and a live
    /// one keeps the root. And whatever a still-running earlier writer
    /// creates after the sweep's scan: the scan narrows the window to itself
    /// and cannot close it (the record, §5.4's table; R-UR).
    ///
    /// The proof is [`WriterProof::NoWriterAlive`], the finalizer's own: an
    /// entry that names nothing yet, an add still writing it, is passed over
    /// and left as it is, never bound by its Git-generated name.
    ///
    /// A removal that fails refuses the sweep, resumably, and so the
    /// finalization: the root is not removed over an instance that is still
    /// there.
    ///
    /// Every registry access of the sweep — its read of the registry and each
    /// removal's scan — waits through `hooks`, so on the topology coordinator
    /// a wait answers its messages, and one that ends the command ends the
    /// sweep there (the follow-up C record, §6.11).
    ///
    /// # Errors
    ///
    /// An I/O error, [`UpstrokeError::RegistryRefused`], the error of a wait
    /// `hooks` ended, or a removal's error.
    fn sweep_earlier_instances(&self, hooks: &mut dyn EffectHooks) -> Result<(), UpstrokeError> {
        let registered = self.registered_instances(&mut |pause| hooks.registry_pause(pause))?;
        for instance in self.earlier_instances(registered)? {
            self.remove_instance_proving(
                hooks,
                instance.slot(),
                instance.tag(),
                WriterProof::NoWriterAlive,
            )?;
        }
        Ok(())
    }
}

/// Refuse a registration store whose name, `named`, no longer leads to
/// `pinned`, the target its link had when the manager was derived.
///
/// # Errors
///
/// The refusal, or the I/O error of resolving `named`.
fn refuse_another_store(named: &Path, pinned: &Path) -> Result<(), UpstrokeError> {
    let leads_to = fs::canonicalize(named)
        .map(strip_verbatim)
        .map_err(|source| UpstrokeError::Io {
            path: named.to_path_buf(),
            source,
        })?;
    if leads_to == pinned {
        return Ok(());
    }
    Err(UpstrokeError::Refused {
        message: format!(
            "refusing to remove the execution root: the registration store {} was a link to {} \
             when this run's manager was derived, and it now leads to {}; whether the removals of \
             this run are durable cannot be settled there, so the execution root is kept",
            named.display(),
            pinned.display(),
            leads_to.display()
        ),
    })
}

/// [`sync_directory`] for a directory that may be gone, which then has nothing
/// to sync.
fn sync_directory_if_there(path: &Path, ledger: &DurabilityLedger) -> Result<(), UpstrokeError> {
    match sync_directory(path, ledger) {
        Err(UpstrokeError::Io { source, .. }) if source.kind() == std::io::ErrorKind::NotFound => {
            Ok(())
        }
        other => other,
    }
}
