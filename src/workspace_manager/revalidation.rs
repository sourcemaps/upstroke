//! Execution-root containment revalidation and acted-through chain checks.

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

use std::fs;
use std::path::{Component, Path, PathBuf};

use crate::error::UpstrokeError;

use super::{
    ActedThrough, EffectHooks, GitWorkingDirectory, InstanceTag, Leaf, Primitive, Refusal, Slot,
    Whole, WorkspaceManager, canonical_prefix, is_at_or_inside, read_refused,
    refuse_reparse_points, refuse_unreal_directory, registration_whole, safe_component, sleep_for,
};

impl WorkspaceManager {
    /// The three containment conditions, re-checked.
    ///
    /// This is the **gate**, run before a funnel is entered: it refuses
    /// before any hook runs, and it is the check that asks Git for the
    /// worktree list. The chain half of it runs again *inside* every funnel
    /// primitive, immediately before the effect, as
    /// [`Self::revalidate_chain`]; that doc says why the two are separate.
    ///
    /// `execution_root`: "created only when the managed base is a real
    /// directory with no symlink/reparse point on the chain, the canonical root
    /// is inside no repository worktree, and no repository worktree is inside
    /// it; **every create/reclaim/delete revalidates**".
    ///
    /// The third clause is evaluated as *no foreign* worktree is inside it. The
    /// manager's own worktrees are inside the root by construction — that is
    /// what the root is for — so a literal reading would make the second
    /// `add` refuse. A worktree is the manager's when its path is
    /// `<root>/{tasks,merge,snapshots}/<component>`; anything else inside the
    /// root is foreign and refuses.
    ///
    /// The worktree list and the resolution of each path it names are one
    /// registry access ([`Self::visit_resolved_records`]), so a sibling whose
    /// checkout another removal is deleting while this reads it does not fail
    /// the gate (`48f2af7a:reviews/2026-10-01-pr11-follow-up-b-record.md`, §9.14, R7).
    ///
    /// # Errors
    ///
    /// The containment refusals, a refusal of a link on a listed path, an I/O
    /// error resolving the execution root, or
    /// [`UpstrokeError::RegistryRefused`] when the list, or a path it names,
    /// could not be read by the access's deadline.
    pub fn revalidate(&self) -> Result<(), UpstrokeError> {
        self.revalidate_with(&mut sleep_for)
    }

    /// [`Self::revalidate`], its registry list waiting out its pauses through
    /// `hooks` ([`EffectHooks::registry_pause`]): the form the topology
    /// coordinator's own calls take, so that a list another process's write
    /// fails does not keep a pipeline from its grants (the record's §9.13).
    ///
    /// # Errors
    ///
    /// As [`Self::revalidate`].
    pub fn revalidate_pausing(&self, hooks: &mut dyn EffectHooks) -> Result<(), UpstrokeError> {
        self.revalidate_with(&mut |pause| hooks.registry_pause(pause))
    }

    pub(super) fn revalidate_with(
        &self,
        pause_for: &mut dyn FnMut(std::time::Duration) -> Result<(), UpstrokeError>,
    ) -> Result<(), UpstrokeError> {
        self.revalidate_chain(&self.execution_root)?;
        let root = canonical_prefix(&self.execution_root)?;
        // The visit runs again on every attempt, so a refusal it answers holds
        // a copy of the root rather than the root itself; the one copy is made
        // on the refusal (§6).
        let refused = self.visit_resolved_records(pause_for, &|record, worktree| {
            if is_at_or_inside(worktree, &root) {
                return Some(Refusal::RootInsideRepositoryWorktree {
                    root: root.clone(),
                    worktree: record.into_path(),
                });
            }
            if is_at_or_inside(&root, worktree) && !self.is_manager_slot_path(&root, worktree) {
                return Some(Refusal::WorktreeInsideRoot {
                    root: root.clone(),
                    worktree: record.into_path(),
                });
            }
            None
        })?;
        refused.map_or(Ok(()), |refusal| Err(refusal.into()))
    }

    /// The chain half of [`Self::revalidate`], re-run inside every funnel
    /// primitive immediately before its effect: the managed base is a real
    /// directory, the authorized private root is still the directory it was
    /// resolved as, and the chain below it **down to `below`** is plain
    /// components with no reparse point or regular file among them.
    ///
    /// `below` is the deepest path the effect acts through — the execution
    /// root, a scaffolding directory, an intent's `intents/` directory, a
    /// slot's checkout — so the walk covers the effect's own parent and not
    /// only the root. A non-recursive `remove_file` or a `create_dir_all`
    /// follows a link in its parent as readily as a link at the root, and an
    /// `intents/` exchanged for a link to a victim directory between the
    /// gate and the effect would otherwise delete or write there with every
    /// check passed. The one path every Git-running primitive acts through
    /// besides its target, `hooks-none`, is walked by the Git runner itself
    /// immediately before each command ([`Self::revalidate_hooks_path`]).
    ///
    /// `DESIGN.md` §15: every create, reclaim and delete revalidates before
    /// its funnel and re-checks the chain inside it. Between the gate and the
    /// effect sit the funnel's `Before` hook and whatever else the machine
    /// does in that window, and a private root exchanged for a link there
    /// would have every path under it resolve elsewhere with nothing left to
    /// notice — `a_registration_rebound_after_validation_keeps_its_admin_state`
    /// already drives a `Before` hook that rewrites filesystem identity. So
    /// the checks that decide *where the effect lands* run again here,
    /// adjacent to the syscall.
    ///
    /// Only these, and not the whole gate: `git worktree list` inside a
    /// primitive would make a removal depend on Git parsing the very
    /// registration that recovery exists to remove (see
    /// [`Self::revalidate_removal_proving`]), and the worktree comparisons the gate
    /// makes need no filesystem effect to stay true. The window this leaves
    /// is the one between this check and the syscall itself: a writer that
    /// exchanges a component in that gap is not seen, and no re-check closes
    /// it. Only directory-relative syscalls close it — `openat` and
    /// `unlinkat` against a directory descriptor held from the check — and
    /// that is platform code for a later change, not this one.
    ///
    /// # Errors
    ///
    /// [`Refusal::BaseIsNotADirectory`], [`Refusal::RootOutsidePrivateRoot`],
    /// [`Refusal::ReparsePointOnChain`], or an I/O error naming the component
    /// that could not be read or is a regular file.
    pub(super) fn revalidate_chain(&self, below: &Path) -> Result<(), UpstrokeError> {
        refuse_unreal_directory(&self.base)?;
        refuse_reparse_points(&self.private_root, below, Leaf::Directory)
    }

    /// Every path `primitive` acts through, resolved for this manager: the
    /// anchor its chain is walked from, the path, and what its leaf may be.
    ///
    /// `slot` is required by the slot roles and `registration` by
    /// [`ActedThrough::Registration`]; a primitive whose table names a role
    /// its caller cannot supply is a programming error, reported rather than
    /// skipped, because a skipped path is exactly an unwalked one.
    ///
    /// # Errors
    ///
    /// The role's requirement not met.
    pub(crate) fn acted_through_paths(
        &self,
        primitive: Primitive,
        slot: Option<&Slot>,
        registration: Option<&Path>,
    ) -> Result<Vec<(PathBuf, PathBuf, Leaf)>, UpstrokeError> {
        self.acted_through_instance_paths(
            primitive,
            slot.map(|slot| (slot, Some(&self.tag))),
            registration,
        )
    }

    /// [`Self::acted_through_paths`] for the instance of a slot that a tag
    /// names, this incarnation's or another's: the slot roles resolve to that
    /// instance's checkout and intent. Every primitive acts through this
    /// incarnation's instance but the forced removal and the intent removal,
    /// which act through every instance of their slot in turn.
    fn acted_through_instance_paths(
        &self,
        primitive: Primitive,
        instance: Option<(&Slot, Option<&InstanceTag>)>,
        registration: Option<&Path>,
    ) -> Result<Vec<(PathBuf, PathBuf, Leaf)>, UpstrokeError> {
        let mut paths = Vec::new();
        let anchor = self.private_root.clone();
        let need_slot = |role: ActedThrough| {
            instance.ok_or_else(|| UpstrokeError::Refused {
                message: format!(
                    "internal: {primitive:?} acts through {role:?} but was given no slot"
                ),
            })
        };
        for role in primitive.acted_through() {
            match role {
                ActedThrough::ExecutionRoot => {
                    paths.push((anchor.clone(), self.execution_root.clone(), Leaf::Directory));
                }
                ActedThrough::Scaffolding => {
                    for directory in [
                        self.execution_root.join("intents"),
                        self.execution_root.join("tasks"),
                        self.execution_root.join("merge"),
                        self.execution_root.join("snapshots"),
                        self.hooks_dir(),
                    ] {
                        paths.push((anchor.clone(), directory, Leaf::Directory));
                    }
                }
                ActedThrough::IntentsDirectory => {
                    paths.push((
                        anchor.clone(),
                        self.execution_root.join("intents"),
                        Leaf::Directory,
                    ));
                }
                ActedThrough::IntentFile => {
                    let (slot, tag) = need_slot(*role)?;
                    paths.push((
                        anchor.clone(),
                        self.instance_intent_path(slot, tag),
                        Leaf::Entry,
                    ));
                }
                ActedThrough::SlotParent => {
                    let (slot, tag) = need_slot(*role)?;
                    let parent = self
                        .instance_path(slot, tag)
                        .parent()
                        .map(Path::to_path_buf)
                        .unwrap_or_else(|| self.execution_root.clone());
                    paths.push((anchor.clone(), parent, Leaf::Directory));
                }
                ActedThrough::SlotCheckoutDirectory => {
                    let (slot, tag) = need_slot(*role)?;
                    paths.push((
                        anchor.clone(),
                        self.instance_path(slot, tag),
                        Leaf::Directory,
                    ));
                }
                ActedThrough::SlotCheckoutEntry => {
                    let (slot, tag) = need_slot(*role)?;
                    paths.push((anchor.clone(), self.instance_path(slot, tag), Leaf::Entry));
                }
                ActedThrough::HooksPath => {
                    paths.push((anchor.clone(), self.hooks_dir(), Leaf::Directory));
                }
                ActedThrough::Registration => {
                    if let Some(admin) = registration {
                        let anchor = self.registration_anchor(admin);
                        paths.push((anchor.clone(), admin.to_path_buf(), Leaf::Directory));
                        paths.push((anchor.clone(), admin.join("gitdir"), Leaf::Entry));
                        paths.push((anchor, admin.join("locked"), Leaf::Entry));
                    }
                }
            }
        }
        Ok(paths)
    }

    /// Every Git repository-discovery path `primitive` acts through, resolved
    /// for this manager, and the other half of the table: the half
    /// [`Self::revalidate_acted_through`] does **not** walk. The boundary that
    /// puts these paths outside the walk is stated on [`GitWorkingDirectory`].
    ///
    /// Two paths per working directory, because two is what Git resolves and
    /// what a substitution can be planted at:
    ///
    /// * the working directory's `.git`, which Git reads first — and for the
    ///   managed base that *is* the common git dir, named here by the
    ///   canonical spelling the manager holds so that the two are one path on
    ///   every platform rather than two spellings of one directory;
    /// * the common git dir, which a linked worktree's `.git` names by way of
    ///   its admin directory's `commondir`.
    ///
    /// `commondir`, `objects`, `refs`, `packed-refs`, `index` and `config` are
    /// not listed separately: Git resolves each of them from the directory
    /// `.git` names, so a substitution at either path here carries all of
    /// them, and a test that plants a link at each path this returns drives
    /// the whole class.
    ///
    /// # Errors
    ///
    /// [`GitWorkingDirectory::SlotCheckout`] named with no slot, which is the
    /// programming error [`Self::acted_through_paths`] reports for the same
    /// reason: a skipped path is exactly an unexamined one.
    #[cfg_attr(
        not(test),
        allow(
            dead_code,
            reason = "the half of the table the walk does not read: it is the declaration of \
                      what is *not* walked, held to the code by the suite instead \
                      (`every_git_discovery_path_the_table_names_is_outside_the_walk` and \
                      `no_primitive_acts_through_a_git_working_directory_the_table_does_not_name`)"
        )
    )]
    pub(super) fn git_discovery_paths(
        &self,
        primitive: Primitive,
        slot: Option<&Slot>,
    ) -> Result<Vec<(PathBuf, Leaf)>, UpstrokeError> {
        let mut paths: Vec<(PathBuf, Leaf)> = Vec::new();
        for directory in primitive.git_working_dirs() {
            let resolved = match directory {
                GitWorkingDirectory::ManagedBase => vec![self.common_git_dir.clone()],
                GitWorkingDirectory::SlotCheckout => {
                    let slot = slot.ok_or_else(|| UpstrokeError::Refused {
                        message: format!(
                            "internal: {primitive:?} runs a Git child in a slot checkout but was \
                             given no slot"
                        ),
                    })?;
                    vec![
                        self.slot_path(slot).join(".git"),
                        self.common_git_dir.clone(),
                    ]
                }
            };
            for path in resolved {
                if !paths.iter().any(|(already, _)| *already == path) {
                    paths.push((path, Leaf::Entry));
                }
            }
        }
        Ok(paths)
    }

    /// Walk every path the table names for `primitive`, immediately before
    /// its syscalls: the managed base is a real directory, and each path's
    /// chain from its anchor down is plain components, each a real directory
    /// (or, at an [`Leaf::Entry`] leaf, anything but a reparse point), read
    /// with `symlink_metadata` so that no link anywhere on it is followed;
    /// and a hooks path in the set is proven empty as well.
    ///
    /// This runs inside the funnel, after the `Before` hook, so a path
    /// exchanged for a link there refuses. The window that remains is between
    /// this walk and each syscall, which only directory-relative syscalls
    /// close.
    ///
    /// # Errors
    ///
    /// [`Refusal::BaseIsNotADirectory`], [`Refusal::RootOutsidePrivateRoot`],
    /// [`Refusal::ReparsePointOnChain`], or an I/O error naming the component
    /// that could not be read or is a regular file where a directory must be.
    pub(super) fn revalidate_acted_through(
        &self,
        primitive: Primitive,
        slot: Option<&Slot>,
        registration: Option<&Path>,
    ) -> Result<(), UpstrokeError> {
        self.revalidate_walked(
            primitive,
            self.acted_through_paths(primitive, slot, registration)?,
        )
    }

    /// [`Self::revalidate_acted_through`] at the paths of the instance of a
    /// slot that a tag names ([`Self::acted_through_instance_paths`]).
    pub(super) fn revalidate_acted_through_instance(
        &self,
        primitive: Primitive,
        instance: Option<(&Slot, Option<&InstanceTag>)>,
        registration: Option<&Path>,
    ) -> Result<(), UpstrokeError> {
        self.revalidate_walked(
            primitive,
            self.acted_through_instance_paths(primitive, instance, registration)?,
        )
    }

    /// The walk of [`Self::revalidate_acted_through`] over `paths`, resolved
    /// for `primitive`.
    fn revalidate_walked(
        &self,
        primitive: Primitive,
        paths: Vec<(PathBuf, PathBuf, Leaf)>,
    ) -> Result<(), UpstrokeError> {
        refuse_unreal_directory(&self.base)?;
        for (anchor, path, leaf) in paths {
            refuse_reparse_points(&anchor, &path, leaf)?;
        }
        if primitive.acted_through().contains(&ActedThrough::HooksPath) {
            self.refuse_hooks_entries()?;
        }
        Ok(())
    }

    /// Refuse a `hooks-none` that holds anything at all.
    ///
    /// A real, link-free directory is not enough: a hook written into it
    /// runs under every Git command. Absence is fine — a root not yet
    /// created has no hooks directory, and Git runs no hook from a path that
    /// does not exist.
    ///
    /// # Errors
    ///
    /// [`Refusal::HooksPathNotEmpty`], or an I/O error reading the directory.
    pub(super) fn refuse_hooks_entries(&self) -> Result<(), UpstrokeError> {
        let hooks = self.hooks_dir();
        let mut entries = match fs::read_dir(&hooks) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(source) => {
                return Err(UpstrokeError::Io {
                    path: hooks,
                    source,
                });
            }
        };
        match entries.next() {
            None => Ok(()),
            Some(Ok(entry)) => Err(Refusal::HooksPathNotEmpty {
                path: hooks,
                entry: entry.file_name(),
            }
            .into()),
            Some(Err(source)) => Err(UpstrokeError::Io {
                path: hooks,
                source,
            }),
        }
    }

    /// Whether `worktree` occupies one of this manager's own slot namespaces.
    pub(super) fn is_manager_slot_path(&self, root: &Path, worktree: &Path) -> bool {
        let Ok(relative) = worktree.strip_prefix(root) else {
            return false;
        };
        let components: Vec<_> = relative.components().collect();
        if components.len() != 2 {
            return false;
        }
        let Component::Normal(namespace) = components[0] else {
            return false;
        };
        let Component::Normal(name) = components[1] else {
            return false;
        };
        matches!(
            namespace.to_str(),
            Some("tasks") | Some("merge") | Some("snapshots")
        ) && name
            .to_str()
            .is_some_and(|name| safe_component(name).is_ok())
    }

    /// The slot's path, with its name validated first.
    ///
    /// Every primitive that turns a [`Slot`] into a path goes through this
    /// rather than through [`Self::slot_path`]. `Slot`'s fields are public, so
    /// the name is caller data at every entry point, not only at the two that
    /// happen to create something: `git add -A`, `git write-tree`,
    /// `git cherry-pick` and `git diff` all run with the slot path as their
    /// working directory, and a name carrying a separator would run them
    /// outside the execution root. [`Refusal::SlotName`]'s own doc comment says
    /// containment here is "by construction" — this is where that construction
    /// is applied uniformly.
    ///
    /// # Errors
    ///
    /// [`Refusal::SlotName`].
    pub(super) fn slot_target(&self, slot: &Slot) -> Result<PathBuf, UpstrokeError> {
        slot.validate()?;
        Ok(self.slot_path(slot))
    }

    /// Refuse a path that is not inside the execution root.
    ///
    /// `transaction_fault_matrix[T-SCRUB].refusal_condition` is "path outside
    /// execution root", and it is the whole of what makes the forced removals
    /// safe: they delete a directory tree.
    pub(super) fn contained(&self, path: &Path) -> Result<PathBuf, UpstrokeError> {
        let root = canonical_prefix(&self.execution_root)?;
        let candidate = canonical_prefix(path)?;
        if candidate == root || !candidate.starts_with(&root) {
            return Err(Refusal::PathOutsideExecutionRoot {
                root,
                path: path.to_path_buf(),
            }
            .into());
        }
        Ok(candidate)
    }

    /// Closure 1's check on an answer read from a slot's index (placement 1's
    /// answer arm). Git reads a deleted `index` as an empty one and answers
    /// without failing, so an answer read from the index is used only while the
    /// slot's worktree registration is whole ([`registration_whole`]). Files
    /// only: it starts no process, takes no lock and makes no registry access.
    pub(super) fn answered_whole<T>(
        &self,
        checkout: &Path,
        read: &str,
        answer: T,
    ) -> Result<T, UpstrokeError> {
        match registration_whole(
            checkout,
            &self.common_git_dir,
            &self.composed_common_dir(checkout),
        ) {
            Whole::Yes => Ok(answer),
            Whole::No(found) => Err(read_refused(checkout, read, &found)),
        }
    }

    /// Placement 1's error arm: a Git error of a command run in a slot's
    /// checkout is a registry refusal while the registration is not whole
    /// ([`registration_whole`]), and so is one of the object format question
    /// that is asked in the base repository before such a command. Every other
    /// error passes through. It is applied to a function's error as the
    /// function returns, so a Git error the function constructs itself is
    /// covered as a child's is.
    pub(super) fn refused_if_pruned(&self, checkout: &Path, error: UpstrokeError) -> UpstrokeError {
        match error {
            UpstrokeError::Git { message } => match registration_whole(
                checkout,
                &self.common_git_dir,
                &self.composed_common_dir(checkout),
            ) {
                Whole::Yes => UpstrokeError::Git { message },
                Whole::No(found) => read_refused(checkout, &message, &found),
            },
            other => other,
        }
    }
}
