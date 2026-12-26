//! Worktree registration store inspection, wholeness checks, and torn-registration planning.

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
use std::path::{Component, Path, PathBuf, Prefix};

use crate::error::UpstrokeError;

#[cfg(windows)]
use super::{ATTEMPTS, STEP};
use super::{
    Again, ComposedCommonDir, EffectHooks, InstanceTag, ReadAt, Refusal, RegistryHold, Slot,
    SlotInstance, WorkspaceManager, WriterProof, canonical_prefix, common_git_dir, containment,
    decode_path, empty_gitdir_refusal, is_at_or_inside, missing_gitdir_refusal,
    registration_checkout, strip_verbatim, tolerant_registry_access, trim_gitdir,
};

/// The repository's registration store, `<common git dir>/worktrees`, as
/// [`WorkspaceManager::derive`] found it: the anchor of a removal's
/// [`super::ActedThrough::Registration`] walk.
///
/// **The pin.** When the store is a link, or another reparse point, that
/// resolves to a real directory as the manager is derived, that directory is
/// pinned then, by its canonical path, as the common git dir and the
/// authorized private root are: that one link, at exactly that path, and
/// whatever real directory it names. The pin is filesystem-based and
/// unconditional. It reads no `GIT_COMMON_DIR`, and its target may be any
/// real directory; a link into another repository's store is the layout
/// R-C-REGISTRY's part 2 adopts (C4's and C5's). Git writes the registration
/// of every engine add through such a link, so a removal binds its
/// registration below the target, where a walk from the common git dir would
/// meet the link and refuse every removal of an engine worktree.
///
/// **What it changes.** A removal that bound its registration under a pinned
/// store re-checks the pin before it touches anything, and refuses when the
/// store is no longer that link ([`WorkspaceManager::registration_spelled`]).
/// Otherwise it walks and deletes only its bound registration below the
/// target, and never removes the link or the target. A link made at the store
/// after derivation is not pinned and refuses as any link on the chain does.
/// Nothing else reads the pin: capture, the registry reads and their context
/// refusals are unchanged, so a configuration they refuse still fails as a
/// run, while the cleanup of its own bound registrations now completes.
///
/// **Its limits.** The pin is a path, not the identity of the directory
/// there: a plain directory exchanged in at the pinned path is not seen, and
/// neither is an exchange between the check and the syscall, as for every
/// walked path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum RegistrationStore {
    /// The store was not a link at derivation, or not one that resolved to a
    /// real directory: every registration is walked from the common git dir,
    /// through plain components only.
    Own,
    /// The store was a link, or another reparse point, whose canonical target
    /// was this real directory.
    Pinned(PathBuf),
}

impl RegistrationStore {
    /// The store under `common_git_dir` as it stands now. Every failure to
    /// read or resolve it is [`Self::Own`], so derivation refuses nothing it
    /// did not refuse before, and the walk decides as it always has.
    pub(super) fn of(common_git_dir: &Path) -> Self {
        let link = common_git_dir.join("worktrees");
        let linked = fs::symlink_metadata(&link)
            .is_ok_and(|metadata| containment::is_reparse_point(&metadata));
        if !linked {
            return Self::Own;
        }
        match fs::canonicalize(&link) {
            Ok(target) if target.is_dir() => Self::Pinned(strip_verbatim(target)),
            _ => Self::Own,
        }
    }
}

/// What is at an add's destination, read without following a link.
pub(super) enum AtDestination {
    /// Nothing.
    Absent,
    /// A directory, not a link or reparse point, holding no entry.
    EmptyDirectory,
    /// Anything else: a directory holding entries, a file, a link or reparse
    /// point; named for the message.
    Other(&'static str),
    /// Its metadata, or its listing, could not be read.
    Unreadable(std::io::Error),
}

impl AtDestination {
    pub(super) fn read(path: &Path) -> Self {
        let metadata = match fs::symlink_metadata(path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Self::Absent,
            Err(error) => return Self::Unreadable(error),
        };
        if containment::is_reparse_point(&metadata) {
            return Self::Other("a link or reparse point");
        }
        if !metadata.is_dir() {
            return Self::Other("a file");
        }
        match fs::read_dir(path).map(|mut entries| entries.next()) {
            Ok(None) => Self::EmptyDirectory,
            Ok(Some(Ok(_))) => Self::Other("a directory holding entries"),
            Ok(Some(Err(error))) | Err(error) => Self::Unreadable(error),
        }
    }
}

impl WorkspaceManager {
    /// The per-worktree administrative directory of a linked worktree.
    pub(super) fn worktree_git_dir(&self, path: &Path) -> Result<Option<PathBuf>, UpstrokeError> {
        let pointer = path.join(".git");
        let text = match fs::read_to_string(&pointer) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(source) => {
                return Err(UpstrokeError::Io {
                    path: pointer,
                    source,
                });
            }
        };
        let Some(target) = text.trim().strip_prefix("gitdir:") else {
            return Ok(None);
        };
        Ok(Some(PathBuf::from(target.trim())))
    }

    /// Revalidate containment without asking Git to parse a registration that
    /// recovery exists to remove.
    ///
    /// A zero-length `commondir` makes `git worktree list` fail before it emits
    /// any records. The registration's `gitdir` is still sufficient evidence
    /// when read byte-for-byte: it names the checkout's `.git`, whose parent
    /// must canonical-prefix to the exact slot target. Any unreadable or
    /// partial `gitdir` refuses, and so do an empty one and, beside a
    /// `locked`, a missing one under [`WriterProof::Unknown`] — one boundary
    /// for the two states an interrupted add leaves; guessing from the admin
    /// directory's basename would authorize deletion from a Git-generated,
    /// collision-suffixed name. An entry with neither `locked` nor `gitdir`
    /// is what `git worktree prune` removes: it binds nothing and is skipped.
    ///
    /// Under [`WriterProof::NoWriterAlive`] an entry that names nothing — no
    /// `gitdir` beside a `locked`, or an empty `gitdir` — is what Git's own
    /// reader makes of it: not a registration of any checkout. It binds to no
    /// slot, is passed over and reported, and is left as it is; the scan
    /// still reads every entry that does name a checkout, so the containment
    /// checks run against the list Git itself would enumerate.
    pub(super) fn revalidate_removal_proving(
        &self,
        target: &Path,
        proof: WriterProof,
    ) -> Result<RemovalBinding, UpstrokeError> {
        self.revalidate_chain(&self.execution_root)?;
        let root = canonical_prefix(&self.execution_root)?;
        let target = canonical_prefix(target)?;
        let base = canonical_prefix(&self.base)?;
        if is_at_or_inside(&base, &root) {
            return Err(Refusal::RootInsideRepositoryWorktree {
                root,
                worktree: self.base.clone(),
            }
            .into());
        }
        if is_at_or_inside(&root, &base) {
            return Err(Refusal::WorktreeInsideRoot {
                root,
                worktree: self.base.clone(),
            }
            .into());
        }

        let worktrees = self.common_git_dir.join("worktrees");
        let entries = match fs::read_dir(&worktrees) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                // No registrations at all. Nothing to remove only if the
                // target is absent too, or is an empty directory — the
                // destination an add makes before Git runs, left by a
                // coordinator killed before Git's first write, which no
                // registration can name and which holds nothing to lose — or
                // is a checkout whose `.git` names an entry of this
                // repository's own store, which a prune no engine process
                // started removed with the last entry in it (closure 3 of the
                // external-prune finding): no registration is left to bind,
                // and the checkout is removed with nothing of the store
                // touched, so finalization converges. A target that is
                // anything else there with no registration directory is the
                // I/O failure it looks like, and a target that cannot be read
                // is its own.
                return match fs::symlink_metadata(&target) {
                    Err(absent) if absent.kind() == std::io::ErrorKind::NotFound => {
                        Ok(RemovalBinding::unbound())
                    }
                    Ok(_)
                        if matches!(
                            AtDestination::read(&target),
                            AtDestination::EmptyDirectory
                        ) =>
                    {
                        Ok(RemovalBinding::unbound())
                    }
                    Ok(metadata) if metadata.is_dir() && names_an_entry_of(&target, &worktrees) => {
                        Ok(RemovalBinding::unbound())
                    }
                    Ok(_) => Err(UpstrokeError::Io {
                        path: worktrees,
                        source: error,
                    }),
                    Err(source) => Err(UpstrokeError::Io {
                        path: target,
                        source,
                    }),
                };
            }
            Err(source) => {
                return Err(UpstrokeError::Io {
                    path: worktrees,
                    source,
                });
            }
        };
        let mut matched = None;
        let mut passed_over = Vec::new();
        for entry in entries {
            let entry = entry.map_err(|source| UpstrokeError::Io {
                path: worktrees.clone(),
                source,
            })?;
            let admin = entry.path();
            let gitdir = admin.join("gitdir");
            let bytes = match fs::read(&gitdir) {
                Ok(bytes) => bytes,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    // No `gitdir` at all: Git prunes the entry itself unless
                    // its `locked` is there, in which case the add died
                    // between the two writes and nothing will ever prune it —
                    // the same unbindable entry an empty `gitdir` is, under
                    // the same proof.
                    if !locked_present(&admin)? {
                        continue;
                    }
                    match proof {
                        WriterProof::Unknown => return Err(missing_gitdir_refusal(&admin)),
                        WriterProof::NoWriterAlive => {
                            passed_over.push(admin);
                            continue;
                        }
                    }
                }
                Err(source) => {
                    return Err(UpstrokeError::Io {
                        path: gitdir,
                        source,
                    });
                }
            };
            if trim_gitdir(&bytes).is_empty() {
                match proof {
                    WriterProof::Unknown => return Err(empty_gitdir_refusal(&admin)),
                    WriterProof::NoWriterAlive => {
                        passed_over.push(admin);
                        continue;
                    }
                }
            }
            let checkout = registration_checkout(&admin, &bytes)?;
            let worktree = canonical_prefix(&checkout)?;
            if is_at_or_inside(&worktree, &root) {
                return Err(Refusal::RootInsideRepositoryWorktree {
                    root,
                    worktree: checkout.clone(),
                }
                .into());
            }
            if is_at_or_inside(&root, &worktree) && !self.is_manager_slot_path(&root, &worktree) {
                return Err(Refusal::WorktreeInsideRoot {
                    root,
                    worktree: checkout.clone(),
                }
                .into());
            }
            if worktree != target {
                continue;
            }
            if matched.replace(admin).is_some() {
                return Err(UpstrokeError::Git {
                    message: format!(
                        "more than one worktree registration names {}",
                        checkout.display()
                    ),
                });
            }
        }
        passed_over.sort();
        Ok(RemovalBinding {
            admin: matched,
            passed_over,
        })
    }

    /// Re-read the registration identity at the destructive administration
    /// boundary. `false` is convergence, not permission to select the admin by
    /// another property: the `gitdir` or its directory is already gone.
    pub(super) fn registration_still_names(
        &self,
        admin: &Path,
        target: &Path,
    ) -> Result<bool, UpstrokeError> {
        let gitdir = admin.join("gitdir");
        let bytes = match fs::read(&gitdir) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Err(source) => {
                return Err(UpstrokeError::Io {
                    path: gitdir,
                    source,
                });
            }
        };
        let checkout = registration_checkout(admin, &bytes)?;
        if canonical_prefix(&checkout)? != canonical_prefix(target)? {
            return Err(UpstrokeError::Git {
                message: format!(
                    "worktree registration {} changed identity before removal",
                    admin.display()
                ),
            });
        }
        Ok(true)
    }

    /// The registration `admin` a removal's scan bound, spelled where its walk
    /// and its removal act ([`RegistrationStore`]).
    ///
    /// For the repository's own store, unchanged: walked from the common git
    /// dir. For a store pinned at derivation, `admin` is the entry the scan read
    /// through the link, `<common_git_dir>/worktrees/<entry>`, and it is
    /// re-spelled `<target>/<entry>` once the store is proven still to be a
    /// link that resolves to the pinned target. The walk then starts at the
    /// target ([`Self::registration_anchor`]), and the removal reads, unlinks
    /// and deletes below that directory through no link, so a link re-pointed
    /// after this check cannot carry the deletion elsewhere.
    ///
    /// **No fallback.** A store that is no longer that link — gone, a plain
    /// directory or anything else that is not a link, or a link that resolves
    /// elsewhere or not at all — is not the store the registration was bound
    /// in, and the removal refuses here, before its checkout is touched
    /// ([`Refusal::PinnedStoreLost`]). Walking from the common git dir instead
    /// would delete the checkout past a store with nothing there, or remove a
    /// copy of the entry from a directory planted in its place.
    ///
    /// # Errors
    ///
    /// [`Refusal::PinnedStoreLost`], or a refusal of a binding that is not one
    /// entry of the store, which the scan never makes.
    pub(super) fn registration_spelled(&self, admin: &Path) -> Result<PathBuf, UpstrokeError> {
        let RegistrationStore::Pinned(target) = &self.store else {
            return Ok(admin.to_path_buf());
        };
        let store = self.common_git_dir.join("worktrees");
        let not_an_entry = || UpstrokeError::Refused {
            message: format!(
                "internal: the removal bound {}, which is not one entry of the registration store \
                 {}",
                admin.display(),
                store.display()
            ),
        };
        let Ok(rest) = admin.strip_prefix(&store) else {
            return Err(not_an_entry());
        };
        let mut rest = rest.components();
        let (Some(Component::Normal(entry)), None) = (rest.next(), rest.next()) else {
            return Err(not_an_entry());
        };
        let found = match fs::symlink_metadata(&store) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => "is gone".to_owned(),
            Err(error) => format!("could not be read ({error})"),
            Ok(metadata) if !containment::is_reparse_point(&metadata) => {
                if metadata.is_dir() {
                    "is now a plain directory, not a link".to_owned()
                } else {
                    "is now neither a link nor a directory".to_owned()
                }
            }
            Ok(_) => match fs::canonicalize(&store).map(strip_verbatim) {
                Ok(resolved) if resolved == *target => return Ok(target.join(entry)),
                Ok(resolved) => format!("now resolves to {}", resolved.display()),
                Err(error) => format!("no longer resolves ({error})"),
            },
        };
        Err(Refusal::PinnedStoreLost {
            registration: admin.to_path_buf(),
            store,
            pinned: target.clone(),
            found,
        }
        .into())
    }

    /// Where `admin`'s registration walk starts: the pinned target, for an
    /// entry [`Self::registration_spelled`] spelled below it, and the common
    /// git dir for every other spelling, the original walk.
    pub(super) fn registration_anchor(&self, admin: &Path) -> PathBuf {
        match &self.store {
            RegistrationStore::Pinned(target) if admin.starts_with(target) => target.clone(),
            _ => self.common_git_dir.clone(),
        }
    }

    /// The repair [`Self::remove_intent`] and [`Self::verify_worktree`] run
    /// when Git's enumeration refuses: the forced removal of every instance
    /// whose registration is torn, of every slot the walks reach
    /// ([`Self::intents`]) but `excluding`, answering whether it found any, so
    /// the caller knows to ask Git again.
    ///
    /// Each is [`Self::remove_instance_proving`] itself, under the torn
    /// instance's own slot's removal site: its gate binds that instance's
    /// registration from the byte-safe `gitdir`, the checkout goes with its
    /// durability barrier, and the registration is removed directly on the
    /// proof it has always used, with no `git worktree prune` (which could take
    /// the store from a checkout the plan passed over). **Only the instance the
    /// plan proved torn is removed.** The tear proves nothing of another
    /// instance of its slot: an earlier incarnation's late add, torn beside the
    /// successor's live instance of the same slot, leaves the successor's
    /// checkout, its registration and its paid edits where they are (the
    /// follow-up C record, §6.10). Every instance goes when the step that owns
    /// the slot retires it ([`Self::remove_worktree_proving`]). Only the intent
    /// is left, for that step, whose own forced removal then finds nothing of
    /// the torn instance to remove and converges. The checkout goes with the
    /// registration because a checkout left behind without one converges only
    /// while `<common git dir>/worktrees` survives: once nothing else is
    /// registered, the store is removed with its last registration, and the
    /// forced removal refuses a checkout that is present with no registration
    /// directory at all, on every attempt.
    /// Traced on Git 2.43, `git worktree add` writes `commondir` before it
    /// populates the checkout, so a torn registration is an add that never
    /// populated its checkout, and no step has a checkout to keep.
    ///
    /// **Not the slot whose intent is being removed** — the `excluding` of
    /// [`Self::remove_intent`]. Its caller removes its worktree first, which
    /// repairs its own torn registration, and an intent's removal never
    /// deletes the checkout that intent names; a torn registration of that
    /// slot keeps the enumeration's refusal. A verification excludes nothing.
    ///
    /// **The run lock is the caller's to hold**, as it is for the forced
    /// removal itself: it is what keeps a live coordinator of this run from
    /// adding a slot the repair removes. What a killed conductor's orphaned
    /// `git worktree add` may still be doing is the exposure
    /// [`WriterProof::Unknown`] describes, which the empty-`commondir` branch
    /// of the forced removal has always taken for the slot being removed.
    /// [`Self::derive`] runs before a resume takes the lock and takes no
    /// hooks; it does not repair.
    ///
    /// **Best effort, and nothing without the proof.** The plan binds under
    /// [`WriterProof::Unknown`], whatever the caller holds, because an intent's
    /// removal is not told. When any step of the plan cannot be taken — an
    /// intent that does not parse, a registration the gate refuses to bind,
    /// such as one whose `gitdir` is empty — nothing is removed and `false` is
    /// returned, and the caller returns the enumeration's own refusal, as it
    /// did before this repair existed. A torn registration no walk reaches —
    /// this incarnation's own instance that no intent names ([`Self::intents`])
    /// — is never touched; the enumeration keeps dying on it and the removal
    /// keeps refusing.
    ///
    /// # Errors
    ///
    /// A forced removal's error, once a plan has been made.
    pub(super) fn repair_torn_registrations(
        &self,
        hooks: &mut dyn EffectHooks,
        excluding: Option<&Slot>,
    ) -> Result<bool, UpstrokeError> {
        let Ok(torn) = self
            .instances_with_torn_registrations(excluding, &mut |pause| hooks.registry_pause(pause))
        else {
            return Ok(false);
        };
        for (slot, tag) in &torn {
            self.remove_instance_proving(hooks, slot, tag.as_ref(), WriterProof::Unknown)?;
        }
        Ok(!torn.is_empty())
    }

    /// The plan of [`Self::repair_torn_registrations`]: every instance, of
    /// every slot the walks reach but `excluding`, whose registration the
    /// forced removal's gate binds and whose `commondir` holds no bytes, each
    /// named by its slot and its tag. Reads only.
    ///
    /// A tolerant registry access holding R-X **alone** (`REGISTRY_LOCKS`):
    /// the plan reads an empty `commondir` as a dead add's residue, and an add
    /// of this process in flight passes through that state, so no add of this
    /// process runs while it reads. A plan that cannot take R-X, or meets a
    /// store it cannot read, by its deadline refuses, and
    /// [`Self::repair_torn_registrations`] answers `false`.
    fn instances_with_torn_registrations(
        &self,
        excluding: Option<&Slot>,
        pause_for: &mut dyn FnMut(std::time::Duration) -> Result<(), UpstrokeError>,
    ) -> Result<Vec<(Slot, Option<InstanceTag>)>, UpstrokeError> {
        tolerant_registry_access(
            &self.common_git_dir,
            RegistryHold::Exclusive,
            pause_for,
            &mut || Again::Attempt,
            &mut || self.torn_plan(excluding),
        )
    }

    /// One attempt of [`Self::instances_with_torn_registrations`].
    ///
    /// Every instance of each slot is read ([`Self::instance_tags_of`]), so an
    /// earlier incarnation's add a kill left torn is repaired whichever
    /// instance of its slot the tear is in, and each torn instance is named
    /// by its tag, so that the repair removes it and no other instance.
    fn torn_plan(
        &self,
        excluding: Option<&Slot>,
    ) -> Result<Vec<(Slot, Option<InstanceTag>)>, UpstrokeError> {
        let mut torn = Vec::new();
        for slot in self.logical_slots(self.registered_instances_once()?)? {
            if excluding == Some(&slot) {
                continue;
            }
            slot.validate()?;
            for tag in self.instance_tags_of(&slot)? {
                let target = self.instance_path(&slot, tag.as_ref());
                let Some(admin) = self
                    .revalidate_removal_proving(&target, WriterProof::Unknown)?
                    .admin
                else {
                    continue;
                };
                let commondir = admin.join("commondir");
                match fs::metadata(&commondir) {
                    Ok(metadata) if metadata.len() == 0 => torn.push((slot.clone(), tag)),
                    Ok(_) => {}
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                    Err(source) => {
                        return Err(UpstrokeError::Io {
                            path: commondir,
                            source,
                        });
                    }
                }
            }
        }
        Ok(torn)
    }
}

/// Git for Windows' budget for a `$GIT_DIR`, in bytes: `PATH_MAX - 40`, with
/// its `PATH_MAX` of 260. Measured on the CI guest with Git 2.50.1.windows.1:
/// a `.git` path of 220 characters adds, 221 fails "'$GIT_DIR' too big"
/// (`~/pr10-evidence/fix-g5-b/r9/guest/gitdir-threshold.log`, lines 12-13 and
/// 23-24), and Git compares `strlen`, so a non-ASCII character counts its
/// UTF-8 bytes.
#[cfg(any(windows, test))]
const WINDOWS_GIT_DIR_BUDGET: usize = 220;

/// Refuse an add at `checkout` whose `$GIT_DIR`, `<checkout>/.git` as `rule`
/// renders it — Git for Windows' own spelling, no verbatim prefix and `/`
/// separators — is longer than [`WINDOWS_GIT_DIR_BUDGET`] in UTF-8 bytes.
///
/// [`WorkspaceManager::add_worktree`] calls it on Windows only, before any
/// registry access; it is compiled for tests everywhere so that the rendering
/// and the boundary are pinned on every platform.
///
/// # Errors
///
/// [`Refusal::GitDirOverBudget`], or a Git error for a path that is not UTF-8,
/// which Git for Windows could not be handed exactly.
#[cfg(any(windows, test))]
pub(super) fn refuse_git_dir_over_budget(
    checkout: &Path,
    rule: crate::runner::host::GitdirRule,
) -> Result<(), UpstrokeError> {
    let git_dir = checkout.join(".git");
    let Some(text) = git_dir.to_str() else {
        return Err(UpstrokeError::Git {
            message: format!(
                "refusing `git worktree add` at {}: its `$GIT_DIR` is not UTF-8, so Git for \
                 Windows cannot be handed it exactly",
                checkout.display()
            ),
        });
    };
    let rendered = rule.spelling(text.as_bytes());
    if rendered.len() > WINDOWS_GIT_DIR_BUDGET {
        return Err(Refusal::GitDirOverBudget {
            git_dir: String::from_utf8_lossy(&rendered).into_owned(),
            bytes: rendered.len(),
            budget: WINDOWS_GIT_DIR_BUDGET,
        }
        .into());
    }
    Ok(())
}

/// The instance a canonical `checkout` is when it sits directly under one of
/// the slot namespaces of the canonical execution root `root` and its name is
/// an instance of a valid slot; `None` for anything else, the user's own
/// worktrees and other runs' included.
pub(super) fn instance_under(root: &Path, checkout: &Path) -> Option<SlotInstance> {
    let relative = checkout.strip_prefix(root).ok()?;
    let mut components = relative.components();
    let (Some(Component::Normal(namespace)), Some(Component::Normal(name)), None) =
        (components.next(), components.next(), components.next())
    else {
        return None;
    };
    SlotInstance::from_entry(namespace.to_str()?, name.to_str()?)
        .filter(|instance| instance.slot().validate().is_ok())
}

pub(super) fn git_dir_of(worktree: &Path) -> Result<Option<PathBuf>, UpstrokeError> {
    let pointer = worktree.join(".git");
    match fs::metadata(&pointer) {
        Ok(metadata) if metadata.is_dir() => return Ok(Some(pointer)),
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(source) => {
            return Err(UpstrokeError::Io {
                path: pointer,
                source,
            });
        }
    }
    let text = fs::read_to_string(&pointer).map_err(|source| UpstrokeError::Io {
        path: pointer.clone(),
        source,
    })?;
    Ok(text
        .trim()
        .strip_prefix("gitdir:")
        .map(|target| PathBuf::from(target.trim())))
}

/// Whether the checkout at `target` has a `.git` that is a regular file
/// `gitdir: <entry>` whose entry, resolved against `target` when relative, is a
/// child of `store`, compared after [`canonical_prefix`] on both sides: the
/// store is absent when this is asked, so neither path canonicalizes whole
/// (closure 3 of the external-prune finding,
/// [`WorkspaceManager::revalidate_removal_proving`]'s store-absent branch).
/// Anything that cannot be read, and any other pointer, is `false`, and keeps
/// that branch's answer.
fn names_an_entry_of(target: &Path, store: &Path) -> bool {
    let pointer = target.join(".git");
    if !fs::symlink_metadata(&pointer).is_ok_and(|metadata| metadata.file_type().is_file()) {
        return false;
    }
    let Ok(text) = fs::read(&pointer) else {
        return false;
    };
    let Some(named) = text.strip_prefix(b"gitdir:") else {
        return false;
    };
    let Ok(entry) = decode_path(named.trim_ascii()) else {
        return false;
    };
    let entry = if entry.is_absolute() {
        entry
    } else {
        target.join(entry)
    };
    match (canonical_prefix(&entry), canonical_prefix(store)) {
        (Ok(entry), Ok(store)) => entry.parent() == Some(store.as_path()),
        _ => false,
    }
}

/// What the store binds a slot's removal to: the administrative directory
/// whose `gitdir` names the slot, if one does, and the entries that name
/// nothing, which the scan passed over under [`WriterProof::NoWriterAlive`].
pub(super) struct RemovalBinding {
    pub(super) admin: Option<PathBuf>,
    pub(super) passed_over: Vec<PathBuf>,
}

impl RemovalBinding {
    const fn unbound() -> Self {
        Self {
            admin: None,
            passed_over: Vec::new(),
        }
    }
}

/// Whether `admin` carries Git's `locked` marker, in either form the add
/// leaves it: written, or opened and never written.
fn locked_present(admin: &Path) -> Result<bool, UpstrokeError> {
    let locked = admin.join("locked");
    match fs::symlink_metadata(&locked) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(source) => Err(UpstrokeError::Io {
            path: locked,
            source,
        }),
    }
}

/// What one read of a registration marker found.
enum MarkerRead {
    /// The marker's bytes.
    Bytes(Vec<u8>),
    /// No such name — an actual not-found, or a delete-pending name that
    /// finished disappearing while the read waited for it.
    Absent,
    /// The name is there and its bytes could not be read within the whole
    /// budget: a handle another process holds — the just-terminated `git
    /// worktree add` whose last handle is still closing, or a scanner's —
    /// keeps it. Windows only: the Unix arm never answers it, so the variant
    /// is not compiled there.
    #[cfg(windows)]
    Held,
}

/// Read a registration marker — Git's `locked` — tolerating, on Windows, the
/// window in which a just-terminated writer's handle still holds the name.
///
/// `git worktree add` writes `locked` first and unlinks it last, and a
/// process the samplers terminate (`TerminateProcess`, then the reap) can
/// leave that unlink **delete-pending**: the name stays in the directory
/// until the last handle on it closes, and every open of it answers
/// `ERROR_ACCESS_DENIED` until then — the shape
/// [`super::remove_tree_once_handles_close`] tolerates for a removal, and the one
/// `PR247-SAMPLER-REFUSED-A-LOCKED-INDEX-ON-WINDOWS` records for a sampler's
/// `index.lock`. CI's Windows leg met it at this reader in PR10's round 6
/// (`Worktree.Add`, one sample of eight, `locked: Access is denied (os error
/// 5)`), and a classifier that propagated the error left the sample
/// unclassified for a state the frozen enums register a class for.
///
/// So on Windows an `ERROR_ACCESS_DENIED` or `ERROR_SHARING_VIOLATION` answer
/// is retried on the removal's own budget — [`ATTEMPTS`] attempts, [`STEP`]
/// asleep between them, `(ATTEMPTS - 1) * STEP` (975 ms) spent sleeping, and
/// longer on the wall clock under load, for the reasons that budget's doc
/// gives. A name that has gone by a later attempt is [`MarkerRead::Absent`],
/// which for a delete-pending marker is the state its deleter meant; a name
/// still held when the budget is spent is [`MarkerRead::Held`], and the
/// caller reads it as the lock it is rather than as an inspection that
/// failed: the classifier is total over the registered classes, and a held
/// marker is a registration whose lock nobody has released (the
/// `RegisteredUnpopulatedWorktree` element, the class the inventory names
/// for a `locked` marker that stands). Every other error is the caller's to
/// see (§7). On Unix a read either succeeds, finds nothing, or fails for a
/// reason no wait would change, so the Unix arm makes one attempt and the
/// retry is not compiled in there; both arms record their attempts through
/// [`seams::note_marker_read_attempt`], the seam the Windows control observes.
#[cfg(windows)]
fn read_marker_once_handles_close(path: &Path) -> std::io::Result<MarkerRead> {
    use windows_sys::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_SHARING_VIOLATION};

    let mut attempt = 1_u32;
    loop {
        let outcome = fs::read(path);
        // After the attempt has returned and before its result is interpreted,
        // as the removal's seam does, so an observer released from here is
        // released against an attempt that has already happened.
        seams::note_marker_read_attempt(attempt);
        let error = match outcome {
            Ok(bytes) => return Ok(MarkerRead::Bytes(bytes)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(MarkerRead::Absent);
            }
            Err(error) => error,
        };
        let closing = matches!(
            error.raw_os_error(),
            Some(code)
                if code == ERROR_SHARING_VIOLATION as i32 || code == ERROR_ACCESS_DENIED as i32
        );
        if !closing {
            return Err(error);
        }
        if attempt >= ATTEMPTS {
            return Ok(MarkerRead::Held);
        }
        attempt += 1;
        std::thread::sleep(STEP);
    }
}

#[cfg(not(windows))]
fn read_marker_once_handles_close(path: &Path) -> std::io::Result<MarkerRead> {
    let outcome = fs::read(path);
    // One attempt, recorded like the Windows arm's, so "how many attempts did
    // this read make" means the same on both platforms.
    seams::note_marker_read_attempt(1);
    match outcome {
        Ok(bytes) => Ok(MarkerRead::Bytes(bytes)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(MarkerRead::Absent),
        Err(error) => Err(error),
    }
}

/// The production half of the marker-read seam; the `#[cfg(test)]` twin is
/// at the bottom of this file for the same reason
/// [`super::note_removal_attempt`]'s twin sits at the bottom of
/// `src/workspace_manager.rs`.
#[cfg(not(test))]
mod seams {
    #[inline]
    pub(super) fn note_marker_read_attempt(_attempt: u32) {}
}

/// A linked-worktree registration read from the repository's store, the way
/// the removal binds one: by its `gitdir` bytes.
pub(super) struct Registration {
    /// Git's `locked` marker reads `initializing`, which `git worktree add`
    /// writes first and unlinks last, so an add that never finished holds it
    /// — and so does a marker whose name a terminated add's handle still
    /// holds past the read's whole budget ([`MarkerRead::Held`]).
    pub(super) initializing: bool,
}

/// The registration `repository`'s store holds for `worktree`, if any.
///
/// Read from the store's files, not from `git worktree list`: a registration an
/// interrupted add left with an empty `commondir` makes that enumeration fail
/// whole (Git reads the zero-length file as a failed read and dies), and one
/// left with an empty `HEAD` is a record the porcelain prints without a branch
/// or a detached mark, so a classifier that asked Git could not answer for
/// exactly the residue it exists to classify (`SWEEP-WORKTREE-012`,
/// `PR172-SAMPLER-REFUSED-A-TORN-WORKTREE-LIST-RECORD`). The binding is the
/// removal's own — `registration_checkout` over the bytes, canonical prefixes
/// compared — and an entry that names nothing (no `gitdir`, or an empty one)
/// names this worktree no more than any other and is passed, as Git's own
/// reader passes it. The question is asked of the **repository**, never of the
/// worktree: a killed add can leave a registration whose checkout directory
/// does not exist, and asking a directory that is not there would answer
/// "nothing is registered" for the residue this is here to see.
///
/// # Errors
///
/// A Git error resolving the repository's common directory, an I/O error
/// reading the store, or a `gitdir` the platform cannot decode.
pub(super) fn registration_for(
    repository: &Path,
    worktree: &Path,
) -> Result<Option<Registration>, UpstrokeError> {
    let store = common_git_dir(ReadAt::Base, repository)?.join("worktrees");
    let entries = match fs::read_dir(&store) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(source) => {
            return Err(UpstrokeError::Io {
                path: store,
                source,
            });
        }
    };
    let wanted = canonical_prefix(worktree)?;
    for entry in entries {
        let entry = entry.map_err(|source| UpstrokeError::Io {
            path: store.clone(),
            source,
        })?;
        let admin = entry.path();
        let gitdir = admin.join("gitdir");
        let bytes = match fs::read(&gitdir) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(source) => {
                return Err(UpstrokeError::Io {
                    path: gitdir,
                    source,
                });
            }
        };
        if trim_gitdir(&bytes).is_empty() {
            continue;
        }
        let checkout = registration_checkout(&admin, &bytes)?;
        if canonical_prefix(&checkout)? != wanted {
            continue;
        }
        let locked = admin.join("locked");
        let initializing = match read_marker_once_handles_close(&locked) {
            Ok(MarkerRead::Bytes(reason)) => trim_gitdir(&reason) == b"initializing",
            Ok(MarkerRead::Absent) => false,
            // A marker still held past the whole budget is a lock nobody has
            // released: the add's own `initializing` reading, whatever the
            // bytes behind the held name say.
            #[cfg(windows)]
            Ok(MarkerRead::Held) => true,
            Err(source) => {
                return Err(UpstrokeError::Io {
                    path: locked,
                    source,
                });
            }
        };
        return Ok(Some(Registration { initializing }));
    }
    Ok(None)
}

/// A fresh staging name: `.stage-<kind>-<ULID>.tmp`, unique per call and at
/// most 46 bytes (`snapshot` is the longest kind).
pub(super) fn staging_name(kind: &'static str) -> String {
    format!(".stage-{kind}-{}.tmp", crate::ulid::ulid())
}

/// The intent kind a name of exactly the shape [`staging_name`] produces
/// carries, or `None` for any other name.
///
/// Exact: the prefix, one of the three kinds, one `-`, a ULID as this
/// crate's generator spells it — twenty-six uppercase Crockford base32
/// characters, the first `0` to `7` because 128 bits fill 26 characters
/// with two bits to spare — and the suffix. The §8 staging protocol's
/// recovery rule: a staging file is never an intent, so
/// `WorkspaceManager::intents` ignores this shape and a leftover can never
/// poison recovery; and no filename proves who wrote a file, so
/// `WorkspaceManager::reclaim_intents` reports leftovers on its outcome and
/// this crate deletes none of them. A name that merely resembles one, such
/// as `.stage-report.tmp`, is reported by `intents` as the malformed file it
/// is.
pub(super) fn staging_kind(name: &str) -> Option<&'static str> {
    let rest = name.strip_prefix(".stage-")?.strip_suffix(".tmp")?;
    let (kind, ulid) = rest.rsplit_once('-')?;
    if !is_canonical_ulid(ulid) {
        return None;
    }
    match kind {
        "task" => Some("task"),
        "staging" => Some("staging"),
        "snapshot" => Some("snapshot"),
        _ => None,
    }
}

/// Whether `text` is a ULID as this crate's generator spells it: twenty-six
/// uppercase Crockford base32 characters, the first `0` to `7`.
pub(super) fn is_canonical_ulid(text: &str) -> bool {
    const CROCKFORD: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
    text.len() == 26
        && text.bytes().all(|byte| CROCKFORD.contains(&byte))
        && text
            .as_bytes()
            .first()
            .is_some_and(|first| (b'0'..=b'7').contains(first))
}

pub(super) fn directory_is_empty(path: &Path) -> Result<bool, UpstrokeError> {
    match fs::read_dir(path) {
        Ok(mut entries) => Ok(entries.next().is_none()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(true),
        Err(source) => Err(UpstrokeError::Io {
            path: path.to_path_buf(),
            source,
        }),
    }
}

/// The most of a ref lock file [`WorkspaceManager::reclaim_own_ref_lock`]
/// reads. An object id of either hash length and its newline fit in 65 bytes,
/// so a prefix this long that is neither empty nor the new value is already
/// not a lock an engine write left, whatever follows it.
pub(super) const REF_LOCK_READ_BOUND: u64 = 256;

/// At most `bound` bytes from the start of `path`.
pub(super) fn read_prefix(path: &Path, bound: u64) -> std::io::Result<Vec<u8>> {
    use std::io::Read as _;
    let mut bytes = Vec::new();
    fs::File::open(path)?.take(bound).read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// What closure 1's check found of a checkout's worktree registration
/// ([`registration_whole`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Whole {
    /// Every condition of the check held.
    Yes,
    /// The first condition that failed, with the path and what was found
    /// there or the read's error.
    No(String),
}

/// Closure 1's check of the worktree registration of the checkout at
/// `checkout`, from files alone (the external-prune finding,
/// `PR329-AN-EXTERNAL-PRUNE-DELETES-AN-ENGINE-WORKTREES-REGISTRATION`; #329's
/// record §8.4), for a guarded child started with the [`super::COMMON_DIR`] that
/// `composed` reports.
///
/// The registration is whole when:
///
/// 1. the checkout's `.git` is a regular file, not a link, that begins
///    `gitdir: `, with one space, and whose rest without the line ends at its
///    end names an entry of this repository's own registration store (it ends
///    in a name, not in `..`, and its parent canonicalizes to
///    `<common_git_dir>/worktrees`), a relative pointer resolved against the
///    checkout;
/// 2. that entry holds `gitdir`, `commondir`, `HEAD` and `index`, each a
///    regular file read without following a link, the first three non-empty;
/// 3. the guarded child's Git takes the repository's common git dir:
///    - with no [`super::COMMON_DIR`] reported ([`ComposedCommonDir::Unknown`] or
///      [`ComposedCommonDir::Absent`]), `commondir` without the line ends at
///      its end, a relative one resolved against the entry, canonicalizes to
///      the repository's common git dir;
///    - with a value reported ([`ComposedCommonDir::Present`]): (a) the store
///      of the repository `commondir` names, `<commondir>/worktrees`,
///      canonicalizes to the entry's parent, so the record names the
///      repository whose store holds the entry; and then (b) the value, a
///      relative one resolved against the checkout, where the guarded child
///      starts, canonicalizes to the repository's common git dir;
/// 4. `gitdir` without the line ends at its end, a relative one resolved
///    against the entry, canonicalizes to the checkout's `.git`.
///
/// So the check takes from `.git` and `commondir` exactly the bytes Git takes
/// (`read_gitfile_gently` and `get_common_dir_noenv` in its `setup.c`): a blank
/// that is not a line end at the end is part of the path for both. A looser
/// reading finds a registration whole while Git opens another repository. On
/// Windows the two can also differ about what a path means or where a link
/// leads, so such a path is refused, and the entry's folder must be spelled as
/// the store is.
///
/// Apart from that folder on Windows, paths are compared as the same file, not
/// by spelling. Anything else is [`Whole::No`], naming the first condition that
/// failed and what was found there or the read's error; a read that fails,
/// `NotFound` or not, is one. It calls only [`fs::symlink_metadata`],
/// [`fs::read`] and [`fs::canonicalize`] and, on Windows,
/// `std::path::absolute`, which reads no file: it starts no process, takes no
/// lock and makes no registry access. It reads each file once and does not
/// retry: a prune only removes names, so a name absent at the read stays
/// absent, and the entry is written by no engine operation while it reads.
///
/// **Condition 3 with a reported value** is the external-prune follow-up's
/// integration correction to its original check, which applied the first
/// branch whatever the child was given. Where the run's `worktrees` store is
/// a link into another repository and the child is given a `GIT_COMMON_DIR`
/// naming the run's common directory (R-C-REGISTRY's part 2, C4's and C5's
/// layouts), Git writes `commondir` as `../..` through the link, so it names
/// the other repository, while the child's Git takes its object store and
/// configuration from the directory the value names. Its shared refs stay
/// those of the repository the record names, as part 2 accepts; this check
/// neither changes nor relies on that. Branch (a) keeps the record checked:
/// one that names any other repository refuses whatever the child is given.
/// The value is the child's own, reported by the code that composes its
/// environment: a value this process holds says nothing of what a child is
/// given.
///
/// **Why the engine reads it.** Git reads a deleted `index` as an empty one and
/// answers without failing, and with `HEAD`, `commondir` or the whole entry
/// deleted its commands fail; so a failure or an answer read in a checkout whose
/// registration is not whole is not the checkout's own, and is not judged. It is
/// a partial mitigation, not a closure: it cannot tell a name written again
/// before it reads from one never removed (R-REWRITE), nor see a file it does
/// not read (R-OUTSIDE), and it asserts no cause for what it finds.
///
/// `src/engine/topology/dispatch.rs` carries the topology twin, for the
/// topology modules that cannot reach this one's private items; the two must
/// answer the same for every checkout, and one test runs both over every
/// construction (`fixture::registration_constructions`).
pub(super) fn registration_whole(
    checkout: &Path,
    common_git_dir: &Path,
    composed: &ComposedCommonDir,
) -> Whole {
    match registration_found(checkout, common_git_dir, composed) {
        Ok(()) => Whole::Yes,
        Err(found) => Whole::No(found),
    }
}

/// [`registration_whole`]'s conditions in their order, the first that fails as
/// the text [`Whole::No`] carries.
fn registration_found(
    checkout: &Path,
    common_git_dir: &Path,
    composed: &ComposedCommonDir,
) -> Result<(), String> {
    let pointer = checkout.join(".git");
    let text = registration_file(&pointer, true)?;
    let Some(named) = text.strip_prefix(b"gitdir: ") else {
        return Err(format!("{} does not begin `gitdir: `", pointer.display()));
    };
    let entry = registration_path(checkout, named, &pointer)?;
    let store = common_git_dir.join("worktrees");
    // An entry has a name. A path that ends in `..` has none, and the folder
    // before the `..` says nothing of where it leads: with `link` a link to
    // the store, `link/..` is no entry of it.
    let in_store = match (entry.parent(), entry.file_name()) {
        (Some(parent), Some(_)) => {
            registration_canonical(parent)? == registration_canonical(&store)?
        }
        _ => false,
    };
    if !in_store {
        return Err(format!(
            "{} names {}, which is not an entry of this repository's registration store {}",
            pointer.display(),
            entry.display(),
            store.display()
        ));
    }
    // On Windows the way to the store must also be spelled as the store is, so
    // that no link stands on it: Git for Windows can follow one by other rules
    // than the system, whose answer is read here. Git spells it so.
    if cfg!(windows) {
        let spelled = entry
            .parent()
            .and_then(|parent| std::path::absolute(parent).ok());
        let real = strip_verbatim(registration_canonical(&store)?);
        if spelled.as_ref() != Some(&store) && spelled != Some(real) {
            return Err(format!(
                "{} names {}, which Git for Windows can read as another path",
                pointer.display(),
                entry.display()
            ));
        }
    }
    for (name, non_empty) in [
        ("gitdir", true),
        ("commondir", true),
        ("HEAD", true),
        ("index", false),
    ] {
        registration_metadata(&entry.join(name), non_empty)?;
    }
    let commondir = entry.join("commondir");
    let named = registration_file(&commondir, false)?;
    // Git resolves the links on the way to the entry before it goes back from
    // it. Linux and macOS do so too; Windows takes the `..` away by text.
    let real_entry = strip_verbatim(registration_canonical(&entry)?);
    let common = registration_path(&real_entry, &named, &commondir)?;
    match composed {
        ComposedCommonDir::Unknown | ComposedCommonDir::Absent => {
            if registration_canonical(&common)? != registration_canonical(common_git_dir)? {
                return Err(format!(
                    "{} names {}, which is not this repository's common git dir {}",
                    commondir.display(),
                    common.display(),
                    common_git_dir.display()
                ));
            }
        }
        ComposedCommonDir::Present(value) => {
            let Some(holder) = entry.parent() else {
                return Err(format!("{} has no parent directory", entry.display()));
            };
            let recorded_store = registration_canonical(&common)?.join("worktrees");
            if registration_canonical(&recorded_store)? != registration_canonical(holder)? {
                return Err(format!(
                    "{} names {}, whose registration store {} is not {}, the store that holds \
                     this entry",
                    commondir.display(),
                    common.display(),
                    recorded_store.display(),
                    holder.display()
                ));
            }
            let given = checkout.join(value);
            if registration_canonical(&given)? != registration_canonical(common_git_dir)? {
                return Err(format!(
                    "the guarded child's `GIT_COMMON_DIR` {} names {}, which is not this \
                     repository's common git dir {}",
                    Path::new(value).display(),
                    given.display(),
                    common_git_dir.display()
                ));
            }
        }
    }
    let gitdir = entry.join("gitdir");
    let named = registration_file(&gitdir, false)?;
    let named_checkout = registration_path(&real_entry, &named, &gitdir)?;
    if registration_canonical(&named_checkout)? != registration_canonical(&pointer)? {
        return Err(format!(
            "{} names {}, which is not this checkout's {}",
            gitdir.display(),
            named_checkout.display(),
            pointer.display()
        ));
    }
    Ok(())
}

/// `path`'s metadata, read without following a link: a regular file, and, when
/// `non_empty`, one longer than zero bytes.
fn registration_metadata(path: &Path, non_empty: bool) -> Result<(), String> {
    let metadata = fs::symlink_metadata(path)
        .map_err(|error| format!("{} cannot be read: {error}", path.display()))?;
    let kind = metadata.file_type();
    if !kind.is_file() {
        return Err(format!(
            "{} is {}, not a regular file",
            path.display(),
            if kind.is_dir() {
                "a directory"
            } else if kind.is_symlink() {
                "a symbolic link"
            } else {
                "neither a regular file nor a directory"
            }
        ));
    }
    if non_empty && metadata.len() == 0 {
        return Err(format!("{} is empty", path.display()));
    }
    Ok(())
}

/// The bytes of the regular file at `path` without the line ends at its end,
/// which is all Git takes off a `.git` file or a `commondir`. Any other blank
/// is part of the path for Git, so it is part of the path here. The file is
/// checked first as [`registration_metadata`] checks it when `checked` (the
/// checkout's `.git`, which nothing has checked yet).
fn registration_file(path: &Path, checked: bool) -> Result<Vec<u8>, String> {
    if checked {
        registration_metadata(path, false)?;
    }
    let mut bytes =
        fs::read(path).map_err(|error| format!("{} cannot be read: {error}", path.display()))?;
    while let Some(b'\n' | b'\r') = bytes.last() {
        bytes.pop();
    }
    Ok(bytes)
}

/// The path `named` spells, read from `file`, resolved against `base` when it
/// is relative. A Windows path that Git can read as another one is refused.
fn registration_path(base: &Path, named: &[u8], file: &Path) -> Result<PathBuf, String> {
    let path = decode_path(named).map_err(|error| {
        format!(
            "{} names a path that is not UTF-8 from byte {}",
            file.display(),
            error.valid_up_to()
        )
    })?;
    // Git for Windows and the standard library read some Windows paths as two
    // different ones, so only three forms go on: a drive letter with its slash,
    // a share, and a relative path without a `:`. For Git any first character
    // before a `:` is a drive, for the standard library only a letter. A drive
    // without its slash, or a slash without a drive, starts from the folder a
    // program runs in. Behind `\\?\` only Git still rewrites a name. Git
    // writes none of these.
    let read_otherwise = match path.components().next() {
        Some(Component::Prefix(prefix)) => {
            !path.is_absolute() || !matches!(prefix.kind(), Prefix::Disk(_) | Prefix::UNC(..))
        }
        Some(Component::RootDir) => !path.is_absolute(),
        _ => cfg!(windows) && named.contains(&b':'),
    };
    // Git writes every `..` at the start. One after a name can stand behind a
    // link: Windows takes both away by text, and Git for Windows follows the
    // link first when the path is long.
    let climbs_back = cfg!(windows)
        && path
            .components()
            .skip_while(|part| !matches!(part, Component::Normal(_)))
            .any(|part| matches!(part, Component::ParentDir));
    if read_otherwise || climbs_back {
        return Err(format!(
            "{} names {}, which Git for Windows can read as another path",
            file.display(),
            path.display()
        ));
    }
    Ok(base.join(path))
}

/// `path`, canonicalized, or why it cannot be.
fn registration_canonical(path: &Path) -> Result<PathBuf, String> {
    fs::canonicalize(path)
        .map_err(|error| format!("{} cannot be resolved: {error}", path.display()))
}

/// The refusal closure 1 returns for a read or a command in a checkout whose
/// registration is not whole. It reports the failure the check observed
/// (`found`: the first condition that failed, and what was found there or the
/// read's error) and asserts no cause for it.
pub(super) fn read_refused(checkout: &Path, what: &str, found: &str) -> UpstrokeError {
    UpstrokeError::RegistryRefused {
        message: format!(
            "{what}, in the checkout {}, is not used: the check of its worktree registration \
             failed ({found}). Git can answer without failing from a registration that is not \
             whole (a missing index reads as an empty one), so nothing read there is judged; the \
             command ends resumably",
            checkout.display()
        ),
    }
}

/// Whether anything is at `path`: false when nothing is there; for a
/// directory, true when [`fs::read_dir`] yields an entry; for a file, a link or
/// a reparse point, true. Closure 2's and the guard's population read
/// ([`WorkspaceManager::kept_instances`]).
///
/// # Errors
///
/// [`UpstrokeError::Io`] when `path` or its listing cannot be read, so the
/// caller refuses resumably rather than guessing.
pub(super) fn holds_anything(path: &Path) -> Result<bool, UpstrokeError> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(source) => {
            return Err(UpstrokeError::Io {
                path: path.to_path_buf(),
                source,
            });
        }
    };
    if !metadata.is_dir() {
        return Ok(true);
    }
    let mut entries = fs::read_dir(path).map_err(|source| UpstrokeError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    match entries.next() {
        None => Ok(false),
        Some(Ok(_)) => Ok(true),
        Some(Err(source)) => Err(UpstrokeError::Io {
            path: path.to_path_buf(),
            source,
        }),
    }
}

#[cfg(test)]
mod seams {
    /// The `#[cfg(test)]` half of the marker-read seam; see the
    /// `#[cfg(not(test))]` twin beside `read_marker_once_handles_close`.
    #[inline]
    pub(super) fn note_marker_read_attempt(attempt: u32) {
        super::super::fixture::note_marker_read_attempt(attempt);
    }
}
