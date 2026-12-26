//! The execution root (R18), and the one rule that settles it before either
//! run-directory half is removed during creation abort.

use std::path::Path;

use crate::error::UpstrokeError;
use crate::workspace_manager::{EffectHooks, FreshRootFailure, WorkspaceManager};

/// One run's execution root (R18) while its run has not committed: what the
/// creator's abort settles.
///
/// `resource_accounting[R18]` accounts for a root only through its run: pruned
/// by finalization, or resumably open while the run has no `run_finished`. A
/// root no run directory names is in no class, which is why P3c creates it only
/// once the marker (P1) locates the run and the owner record (P3b)
/// authenticates its halves, and why nothing deletes either of those while a
/// root this run owns is still there ([`settle_unpublished_root`]). Neither
/// record proves who made a directory at the root's path; the creator's
/// exclusive claim does.
pub trait UnpublishedRoot {
    /// The root's path: the current repository's `WorkspaceManager`'s
    /// `<authorized private root>/workspaces/<repository key>/<run id>`.
    fn path(&self) -> &Path;

    /// `Worktree.RemoveExecutionRoot`: the empty scaffolding, then the root
    /// itself if it is empty.
    ///
    /// # Errors
    ///
    /// The remover's containment refusals and I/O errors.
    fn remove(&self, hooks: &mut dyn EffectHooks) -> Result<bool, UpstrokeError>;
}

/// What P3c creates the root through.
///
/// The functions that settle a root are generic over `R: UnpublishedRoot +
/// ?Sized` rather than taking `&dyn UnpublishedRoot`, so a `&dyn RootCreation`
/// is passed as it is: coercing it to `&dyn UnpublishedRoot` is trait
/// upcasting, which Rust stabilized in 1.86, after this crate's MSRV.
pub trait RootCreation: UnpublishedRoot {
    /// `Worktree.CreateExecutionRoot`, claiming the root exclusively
    /// (`workspace_manager::FreshExecutionRoot`): a root already at the path is
    /// refused, never adopted.
    ///
    /// # Errors
    ///
    /// [`FreshRootFailure::Unclaimed`] when nothing at the path is this
    /// creator's; [`FreshRootFailure::Claimed`] when it made the root and then
    /// failed, so the root, whole or in part, is its own.
    fn create(&self, hooks: &mut dyn EffectHooks) -> Result<(), FreshRootFailure>;

    /// The run's case policy, observed at the root just created.
    fn case_fold(&self, warnings: &mut Vec<String>) -> bool;
}

impl UnpublishedRoot for WorkspaceManager {
    fn path(&self) -> &Path {
        self.execution_root()
    }

    fn remove(&self, hooks: &mut dyn EffectHooks) -> Result<bool, UpstrokeError> {
        self.remove_execution_root(
            hooks,
            crate::workspace_manager::RootRemoval::OfAbortedCreation,
        )
    }
}

/// The directories `Worktree.CreateExecutionRoot` makes inside a root, and the
/// only content a root of a run that never committed may hold for
/// [`settle_unpublished_root`] to remove it.
pub(super) const SCAFFOLDING: [&str; 5] = ["intents", "tasks", "merge", "snapshots", "hooks-none"];

/// What [`settle_unpublished_root`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RootSettled {
    /// Nothing is at the root's path.
    Absent,
    /// It was removed through `Worktree.RemoveExecutionRoot`.
    Pruned,
    /// It is still there, and why: the records that locate it, and
    /// authenticate its run, stay.
    Kept(String),
}

/// Settle the execution root of a run that never committed, **before** either
/// record that locates it and authenticates its run is deleted.
///
/// The caller holds the authority: the creator whose exclusive create at P3c
/// made this root, which is the only party that knows who made it. This adds a
/// second, conservative bound, the content condition: the root is removed only
/// while it holds nothing but the empty scaffolding the create site makes —
/// every entry read with `symlink_metadata` and never followed — so a root
/// holding anything else, slot-shaped or not, is kept and the remover, whose
/// first step sweeps slot instances of other incarnations, is not called. What
/// the remover leaves is read again rather than inferred from its answer: gone
/// is [`RootSettled::Pruned`], present or unreadable is [`RootSettled::Kept`].
pub fn settle_unpublished_root<R: UnpublishedRoot + ?Sized>(
    root: &R,
    hooks: &mut dyn EffectHooks,
) -> RootSettled {
    let path = root.path();
    match holding(path) {
        Ok(Holding::Nothing) => return RootSettled::Absent,
        Ok(Holding::Scaffolding) => {}
        Err(why) => return RootSettled::Kept(why),
    }
    let removed = root.remove(hooks);
    match (removed, std::fs::symlink_metadata(path)) {
        (Err(error), _) => RootSettled::Kept(format!(
            "removing it through `Worktree.RemoveExecutionRoot` failed: {error}"
        )),
        (Ok(_), Err(gone)) if gone.kind() == std::io::ErrorKind::NotFound => RootSettled::Pruned,
        (Ok(_), Ok(_)) => RootSettled::Kept(
            "it is still there after `Worktree.RemoveExecutionRoot` removed what it could"
                .to_owned(),
        ),
        (Ok(_), Err(unread)) => RootSettled::Kept(format!(
            "whether `Worktree.RemoveExecutionRoot` removed it cannot be read: {unread}"
        )),
    }
}

enum Holding {
    Nothing,
    Scaffolding,
}

fn holding(root: &Path) -> Result<Holding, String> {
    match std::fs::symlink_metadata(root) {
        Err(absent) if absent.kind() == std::io::ErrorKind::NotFound => {
            return Ok(Holding::Nothing);
        }
        Err(error) => return Err(format!("it cannot be read: {error}")),
        Ok(found) if !found.is_dir() => {
            return Err("it is not a directory this run made".to_owned());
        }
        Ok(_) => {}
    }
    let listed =
        std::fs::read_dir(root).map_err(|error| format!("it cannot be listed: {error}"))?;
    for entry in listed {
        let entry = entry.map_err(|error| format!("it cannot be listed: {error}"))?;
        let path = entry.path();
        let named = entry
            .file_name()
            .to_str()
            .is_some_and(|name| SCAFFOLDING.contains(&name));
        let directory = std::fs::symlink_metadata(&path)
            .map_err(|error| format!("{} cannot be read: {error}", path.display()))?
            .is_dir();
        if !named || !directory {
            return Err(format!(
                "it holds {}, which is not scaffolding this run made",
                path.display()
            ));
        }
        let mut inside = std::fs::read_dir(&path)
            .map_err(|error| format!("{} cannot be listed: {error}", path.display()))?;
        if let Some(first) = inside.next() {
            let first =
                first.map_err(|error| format!("{} cannot be listed: {error}", path.display()))?;
            return Err(format!(
                "it holds {}, which this run did not create",
                first.path().display()
            ));
        }
    }
    Ok(Holding::Scaffolding)
}
