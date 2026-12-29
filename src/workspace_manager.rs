//! `WorkspaceManager` — the typed funnels for the execution root, the detached
//! worktrees, the exact snapshots, the engine refs, and the Git-object creation
//! contexts.
//!
//! `decisions.workspace_candidates.manager`: "WorkspaceManager
//! (src/workspace_manager.rs) owns execution-root derivation and containment,
//! detached linked worktrees with durable synced intents (tasks/k<key>-g<gen>,
//! merge/s<seq>), exact snapshot worktrees with intents, engine refs, byte-safe
//! changed-path capture, worktree quiescence verification, object-residue
//! classification, and forced removal; the user's checkout is read only for
//! base capture; every worktree, snapshot, ref, pin, Git object, lock,
//! reservation, container start, event-log open or append, and run-directory
//! write goes through typed funnel APIs that take a typed site".
//!
//! # What a funnel is here
//!
//! `decisions.effect_site_inventory.identity`: "every effectful funnel API
//! takes its group's site by value, and the funnel itself calls
//! `hook(Before, site) -> primitive -> hook(After, site)`, so hooks exist for
//! every site by construction". [`funnel`] is that sentence, once, and every
//! primitive in this module goes through it. Production passes [`NoHooks`],
//! which answers [`Injection::Proceed`](crate::topology::effects::Injection::Proceed)
//! and records nothing; the ST-07 subset passes [`HarnessEffects`], which records
//! into PR3's [`HookHarness`](crate::topology::effects::HookHarness).
//!
//! The after hook is **not** called when the primitive returned `Err`. The
//! after phase's claim is `AfterEffect::Referenced` / `Unreferenced` /
//! `Released` — "the artifact is present and referenced by the row `row()`
//! names" — and a funnel that ran it after a failed primitive would record an
//! execution of a phase whose claim is false, which is the same false report
//! [`HookHarness`](crate::topology::effects::HookHarness) exists to prevent.
//!
//! # Nothing here is a production caller
//!
//! `slice_contract.non_goals[0]` is "production topology callers", and
//! `production_effect` is "none in behavior". These primitives are reached by
//! the suite and by gate evidence; the schema-4 coordinator that will call them
//! arrives in PR7–PR10. That is why this module adds no call site to
//! `src/engine/**` and changes no existing behaviour.
//!
//! # The reading trap of the packet, applied once here
//!
//! Every sentence quoted in this module comes from `decisions.*`, `invariants`,
//! or `transaction_fault_matrix`. `*_verification_dispositions`,
//! `finding_dispositions[].rationale` and the `v4_`..`v15_` keys are the
//! packet's disposition history and are quoted nowhere.
//!
//! # Allowlist placement
//!
//! `decisions.effect_site_inventory.mechanism` names this file first in the
//! **funnel section** of `effects/allowlist.toml`: "funnel modules
//! (src/workspace_manager.rs, …) each reviewed to perform effects only inside
//! site-taking APIs and never to return writable handles". Both halves of that
//! review are structural here: every effect is issued inside a [`funnel`] call
//! that takes an [`EffectSiteId`] by value, and no public function returns a
//! `File`, an `OpenOptions`, or a `Command` — the only handles that leave this
//! module are paths, object ids, and values.

#![allow(clippy::disallowed_methods, clippy::disallowed_types)]
#![cfg_attr(not(test), forbid(clippy::disallowed_macros))]

use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use crate::error::UpstrokeError;
use crate::topology::effects::{EffectSiteId, ResourceRow, SnapshotSite, WorktreeSite};
use crate::util::{DurabilityLedger, DurableStep};

// ---------------------------------------------------------------------------
// The Git environment every upstroke process runs under
// ---------------------------------------------------------------------------

mod env;
#[allow(
    unused_imports,
    reason = "preserves crate::workspace_manager::* pub(crate) re-export paths for constants consumed inside env.rs and workspace_manager::tests; #[expect] fails under --all-targets because test targets use them"
)]
pub(crate) use self::env::{ALTERNATE_OBJECT_DIRECTORIES, REPOSITORY_WIDE_PATHS};
pub(crate) use self::env::{
    COMMON_DIR, INDEX_SELECTOR, PROGRAM_VARIABLES, WORK_TREE_SELECTORS, configuration_names_filter,
    configured_hook_switches, keeps_common_dir, refuse_relative_repository_wide_names,
};
pub use self::env::{ComposedCommonDir, NO_REPLACEMENT_OBJECTS, RUN_REF_ROOT};
use self::env::{
    ENGINE_GIT_ENVIRONMENT, ENGINE_GIT_SWITCHES, HOOK_EVENTS_SWITCHED_OFF, refuse_linked_registry,
};

// ---------------------------------------------------------------------------
// Hooks
// ---------------------------------------------------------------------------

mod hooks;
pub use self::hooks::{EffectHooks, HarnessEffects, NoHooks};
use self::hooks::{consult, funnel, funnel_lending, point};

// ---------------------------------------------------------------------------
// Refusals and R18: the repository key and the execution root
// ---------------------------------------------------------------------------

mod refusal;
use self::refusal::refuse_unplain_run_id;
pub use self::refusal::{NotAbsolute, Refusal, execution_root_of, repo_key_v1};

// ---------------------------------------------------------------------------
// Path hygiene
// ---------------------------------------------------------------------------

mod containment;
pub(crate) use self::containment::strip_verbatim;
use self::containment::{
    Leaf, canonical_prefix, is_at_or_inside, refuse_reparse_points, refuse_unreal_directory,
};

// ---------------------------------------------------------------------------
// The paths each funnel primitive acts through
// ---------------------------------------------------------------------------

mod primitives;
pub(crate) use self::primitives::{ActedThrough, GitWorkingDirectory, Primitive};
pub use self::primitives::{Reclaimed, WriterProof};

// ---------------------------------------------------------------------------
// Slots: the worktree, staging, and snapshot names the packet gives
// ---------------------------------------------------------------------------

mod naming;
use self::naming::safe_component;
pub use self::naming::{
    InstanceTag, IntentKind, IntentRecord, IntentRecordError, Slot, SlotId, SlotIdError,
    SlotInstance, SnapshotName,
};

/// The slot's effect-site vocabulary: which [`EffectSiteId`] each of its four
/// funnel positions runs under, and the [`ResourceRow`] that accounts for it.
///
/// Kept in this file rather than in `naming` with the rest of [`Slot`]
/// because these five methods are the only place eleven of the inventory's
/// sites are named as literals, and
/// `effects::tests::every_site_the_inventory_declares_has_a_funnel_that_names_it_or_is_recorded_absent`
/// reads `src/workspace_manager.rs` together with its non-test allowlisted
/// `[[funnel]]` children (`intents.rs`, `objects.rs`, `refs.rs`, `root.rs`,
/// `worktree_ops.rs`) — not `#![forbid(...)]` `naming.rs`. Moving these
/// methods into `naming` would take those eleven site literals out of the
/// funnel modules that census scans. `naming` keeps the pure name arithmetic;
/// the shared site mapping stays here in the facade for the `intents` and
/// `worktree_ops` funnel children.
impl Slot {
    /// The row that accounts for this slot.
    ///
    /// Taken from the frozen site enums rather than restated: `R9`, `R10` and
    /// `R24` are what `WorktreeSite::Add.row()`, `AddStaging.row()` and
    /// `SnapshotSite::Add.row()` already answer.
    #[must_use]
    pub fn row(&self) -> ResourceRow {
        self.add_site().row()
    }

    /// The site the slot's `git worktree add` runs under.
    #[must_use]
    pub fn add_site(&self) -> EffectSiteId {
        match self {
            Self::Task { .. } => EffectSiteId::Worktree(WorktreeSite::Add),
            Self::Staging { .. } => EffectSiteId::Worktree(WorktreeSite::AddStaging),
            Self::Snapshot { .. } => EffectSiteId::Snapshot(SnapshotSite::Add),
        }
    }

    /// The site the slot's intent is written under.
    #[must_use]
    pub fn write_intent_site(&self) -> EffectSiteId {
        match self {
            Self::Task { .. } => EffectSiteId::Worktree(WorktreeSite::WriteIntent),
            Self::Staging { .. } => EffectSiteId::Worktree(WorktreeSite::WriteStagingIntent),
            Self::Snapshot { .. } => EffectSiteId::Snapshot(SnapshotSite::WriteIntent),
        }
    }

    /// The site the slot's forced removal runs under.
    #[must_use]
    pub fn remove_site(&self) -> EffectSiteId {
        match self {
            Self::Task { .. } => EffectSiteId::Worktree(WorktreeSite::Remove),
            Self::Staging { .. } => EffectSiteId::Worktree(WorktreeSite::RemoveStaging),
            Self::Snapshot { .. } => EffectSiteId::Snapshot(SnapshotSite::Remove),
        }
    }

    /// The site the slot's intent removal runs under.
    #[must_use]
    pub fn remove_intent_site(&self) -> EffectSiteId {
        match self {
            Self::Task { .. } => EffectSiteId::Worktree(WorktreeSite::RemoveIntent),
            Self::Staging { .. } => EffectSiteId::Worktree(WorktreeSite::RemoveStagingIntent),
            Self::Snapshot { .. } => EffectSiteId::Snapshot(SnapshotSite::RemoveIntent),
        }
    }
}

// ---------------------------------------------------------------------------
// The manager
// ---------------------------------------------------------------------------

mod worktree;
pub use self::worktree::{Quiescence, VerifyFailure, WorktreeRecord};

mod manifest;
use self::manifest::name_spelling;
pub use self::manifest::{
    DELETED_KEYWORD, Declaration, DeclaredResolution, ManifestName, Materialized, ProposalState,
    RESOLUTION_MANIFEST, RESOLVED_KEYWORD, ResolutionKind, ResolutionManifest,
};

/// The owner of an execution root and everything inside it.
#[derive(Debug, Clone)]
pub struct WorkspaceManager {
    base: PathBuf,
    common_git_dir: PathBuf,
    repo_key: String,
    run_id: String,
    incarnation: String,
    /// The tag of this incarnation's slot instances, from `incarnation`
    /// alone: every slot this manager adds, verifies or runs a command in is
    /// this incarnation's instance of it (naming's module doc, "A slot has
    /// one instance per coordinator incarnation").
    tag: InstanceTag,
    /// The operator's authorized private root, canonicalized. It is the anchor
    /// the reparse-point walk starts at — see `containment::reparse_point_below`.
    ///
    /// Named rather than linked: the split left that function private to the
    /// child, which is narrower than the module-wide visibility it had here, so
    /// no path from this module resolves to it and a link would be broken.
    /// Widening it to `pub(super)` to make the link work would be a visibility
    /// change made for a doc comment.
    private_root: PathBuf,
    execution_root: PathBuf,
    /// The registration store as [`Self::derive`] found it: where a removal's
    /// registration walk is anchored ([`RegistrationStore`]).
    store: RegistrationStore,
}

// ---------------------------------------------------------------------------
// Extracted domain modules: pure helpers and effectful funnel children
// ---------------------------------------------------------------------------

mod registry;
use self::registry::sleep_for;
pub(crate) use self::registry::{Again, RegistryHold, tolerant_registry_access};

mod revalidation;

mod registration;
#[cfg(any(windows, test))]
use self::registration::refuse_git_dir_over_budget;
use self::registration::{
    AtDestination, REF_LOCK_READ_BOUND, RegistrationStore, RemovalBinding, Whole,
    directory_is_empty, git_dir_of, holds_anything, instance_under, is_canonical_ulid, read_prefix,
    read_refused, registration_for, registration_whole, staging_kind, staging_name,
};

mod inspect;
use self::inspect::{
    common_git_dir, head_commit, index_differs_from_head, object_exists,
    worktree_has_unstaged_changes,
};
pub use self::inspect::{object_directory, temporary_object_files, unreachable_objects};

mod conflicts;

mod root;
pub use self::root::{FreshExecutionRoot, FreshRootFailure};

mod intents;
mod objects;
mod refs;
mod worktree_ops;

/// `fs::remove_dir_all`, tolerating the window in which a just-killed process's
/// handles are still closing.
///
/// A Windows process that has exited can still hold the last references to files in
/// its worktree. The kernel answers a delete with `ERROR_SHARING_VIOLATION`, and with
/// `ERROR_ACCESS_DENIED` once a name is delete-pending — the same shape
/// `runner::container` already documents for container directories. Both clear on
/// their own in milliseconds.
///
/// This matters because the engine kills agents as ordinary control flow rather than
/// as an error path: the container runner reclaims on every cancellation, so removal
/// *races* that closure instead of meeting it occasionally. Without the retry the
/// engine reports a hard `Filesystem` failure for a condition that was already resolving.
///
/// Unix needs none of it — unlinking detaches the name regardless of open descriptors,
/// so the first attempt succeeds — and the retry is not compiled in there. The bound
/// is deliberate: a handle that survives all `ATTEMPTS` attempts is treated as a lock
/// rather than a closing process, and the **last attempt's** error is returned rather
/// than masked. It is not necessarily the first attempt's — a permanent ACL denial and
/// a closing handle both answer error 5. Exhausting the attempts does **not** tell those
/// two apart, and nothing available here can: it bounds how long the ambiguity is
/// tolerated before the caller is told, which is the only decision this function is in
/// a position to make.
///
/// The loop sleeps *between* attempts and not after the last, so it sleeps
/// `(ATTEMPTS - 1) * STEP` — and that is time spent **sleeping**, not a deadline. A
/// loaded machine stretches its wall clock well past that, which is the direction to be
/// wrong in: a machine too busy to schedule this loop is equally too busy to let a
/// dying process close its handles, so a wall-clock bound would shrink the tolerance
/// exactly when the condition it tolerates lasts longest, and report a lock that is
/// not one. Nothing may read the budget as elapsed time — a test did, and became a
/// flake on a starved runner.
///
/// **This is not `runner::container::racing_removal`, and the two must not be merged.**
/// That one resolves a *handoff*: two threads racing on one path, where the loser needs
/// only the winner's in-flight call to return. It spends `RACING_YIELD_ATTEMPTS` cheap
/// `yield_now`s first, and sleeps `RACING_SLEEP` for the rest of `RACING_ACCESS_ATTEMPTS`
/// only because the winner's last step — closing the handle that marked the name — can be
/// descheduled for a quantum, which no yield on another processor reaches. This one waits
/// on a *kernel* condition with a longer timescale: a dying process closing every handle it
/// holds. Give either race the other's budget and both stop working: the handoff would
/// sleep a second for a microsecond problem, and this would give up on a dead process's
/// handles long before they closed.
/// How many times [`remove_tree_once_handles_close`] tries before it calls a
/// handle a lock rather than a closing process.
///
/// Module scope rather than a function-local `const`, because the control that
/// proves the retry has to reason about the budget in the units that produce it
/// and must not restate them: `ATTEMPTS * STEP` is what decides whether a
/// process closing its handles `d` after the removal starts is tolerated, and a
/// test asserting only "more than one attempt" passes with the budget cut to two
/// -- measured, and the reason this is not a local any more.
#[cfg(windows)]
const ATTEMPTS: u32 = 40;

/// How long [`remove_tree_once_handles_close`] sleeps between attempts.
///
/// The loop sleeps *between* attempts and not after the last, so it sleeps
/// `(ATTEMPTS - 1) * STEP`. See [`ATTEMPTS`] for why both are visible here.
#[cfg(windows)]
const STEP: std::time::Duration = std::time::Duration::from_millis(25);

#[cfg(windows)]
fn remove_tree_once_handles_close(path: &Path) -> std::io::Result<()> {
    use windows_sys::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_SHARING_VIOLATION};

    let mut attempt = 1_u32;
    loop {
        let outcome = fs::remove_dir_all(path);
        // After the attempt has returned and before its result is interpreted,
        // so an observer released from here is released against an attempt that
        // has already happened rather than one that is about to.
        note_removal_attempt(attempt);
        let error = match outcome {
            Ok(()) => return Ok(()),
            // The path is gone, which for a *removal* is the requested outcome.
            // On Windows this is exactly how a delete-pending name resolves: an
            // earlier attempt answered `ERROR_ACCESS_DENIED`, the last handle
            // closed, and the name went away — with no second actor involved, so
            // the sequence arises on its own rather than needing a race with
            // another remover. Reporting failure there would skip the Git-admin
            // cleanup below for a tree that is already deleted.
            // `runner::container::racing_removal` treats `NotFound` the same way.
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(error) => error,
        };
        let closing = matches!(
            error.raw_os_error(),
            Some(code)
                if code == ERROR_SHARING_VIOLATION as i32 || code == ERROR_ACCESS_DENIED as i32
        );
        if !closing || attempt >= ATTEMPTS {
            return Err(error);
        }
        attempt += 1;
        std::thread::sleep(STEP);
    }
}

#[cfg(not(windows))]
fn remove_tree_once_handles_close(path: &Path) -> std::io::Result<()> {
    let outcome = fs::remove_dir_all(path);
    // One attempt, and it is recorded like the Windows arm's so that "how many
    // attempts did this removal make" is a question with the same meaning on
    // both platforms — and so the production no-op above is never dead code on
    // the leg that does not compile the retry.
    note_removal_attempt(1);
    match outcome {
        // Same convergence rule as the Windows arm, so the two agree on what a
        // removal *means*. Unix reaches it only by racing another remover rather
        // than by delete-pending, but the answer is the same: the path is gone.
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

/// Record that a removal attempt has completed, so a test can observe the retry.
///
/// This is the only thing in this file that exists for a test, and it is here
/// because nothing outside the loop can see an *attempt*. The funnel's `Before`
/// phase — the last seam a test otherwise has — fires before the primitive is
/// entered, so a control built on it can only assume that its first attempt ran
/// against the condition it planted. That assumption is what
/// `PR109-ORACLE-OBSERVES-TIMING-NOT-ATTEMPTS` records as unsound: a remover
/// descheduled between the hook and the loop lets the condition clear first, and
/// the retry-deleted mutant then passes.
///
/// In a production build this is the no-op below and the call compiles away. The
/// `#[cfg(test)]` twin is declared at the **bottom** of this file, beside the
/// other test-only declarations: `effects::production_region` truncates a source
/// at its first `#[cfg(test)]`, so putting the twin here would hide `update_ref`
/// and the Git subprocess runners below it from every census that reads this
/// file's production half (`the_one_update_ref_spawn_gives_its_child_the_cleanup_lease`,
/// `no_production_argv_of_the_manager_names_prune`, and the `effects::tests::`
/// censuses — `PR5-R1-CFG-TEST-SHRINKS-THE-DOMAIN`). `#[cfg(not(test))]` carries
/// no such cut, which is why this half can sit where it is read.
///
/// The shape — a `#[cfg(test)]` item and a `#[cfg(not(test))]` twin of the same
/// name — is `engine::coordinator::legacy_append_hooks`'s, already in the tree.
#[cfg(not(test))]
#[inline]
fn note_removal_attempt(_attempt: u32) {}

/// An add's destination, which the access makes before Git's add runs and
/// reads after each failed attempt
/// (`48f2af7a:reviews/2026-10-01-pr11-follow-up-b-record.md`, §5.3, §7.2 and §8.2).
///
/// **Why it is made first.** Git's add scans its siblings, makes its entry and
/// that entry's `locked`, and only then takes the destination over
/// (`junk_work_tree`; 2.43.0 `builtin/worktree.c:489`, 2.50.1 `:504`, 2.55.0
/// `:538`). On every failure after that it runs `remove_junk`, which removes the
/// entry and then the destination with `remove_dir_recursively`, ending, for an
/// empty destination, in the `rmdir` this access performs. So a destination
/// still there and empty after a failure, which this access can remove, holds
/// nothing to lose, and the add is attempted again. It does not prove Git never
/// took it over: a Git killed after the takeover, before it wrote anything
/// there, leaves it empty too (FUB-D9-TAKEOVERWORD), and that is a failure
/// another attempt meets as residue, never Git state. A destination that is
/// gone, or that this access cannot remove, may have been taken over — by a
/// checkout that cannot be made, or by another process's prune deleting the
/// entry after the takeover, which leave the same end state (§6.2) — and
/// refuses resumably, never as Git state (§7.3).
///
/// **Why a destination that is not an empty directory is Git state at once.**
/// Git's add runs its sibling scan before it checks its destination
/// (`get_worktrees`, then `check_candidate_path`), so attempting such an add
/// returned a torn sibling's registry error as Git state; and its check follows
/// a link to an empty directory and checks out through it (§8.2). It is
/// answered before `git worktree add` runs, and only after the add's gate
/// passed: the gate's list ([`WorkspaceManager::revalidate`]) is an access of
/// its own, so a store that list fails on refuses as the registry's first,
/// whatever is at the destination (the record's §9.13, R4).
struct Destination<'p> {
    path: &'p Path,
    /// Whether this access made the directory at `path`, rather than finding
    /// it there empty.
    made: bool,
}

impl<'p> Destination<'p> {
    /// Before the first attempt: make the destination as an empty directory,
    /// or take the empty directory already there. Anything else at the path,
    /// and a destination that cannot be made or read, is Git state, before
    /// `git worktree add` runs.
    ///
    /// # Errors
    ///
    /// [`UpstrokeError::Git`] naming the path and what is there or the OS
    /// error.
    fn prepare(path: &'p Path) -> Result<Self, UpstrokeError> {
        let refused = |what: String| UpstrokeError::Git {
            message: format!(
                "the worktree destination {} {what}; `git worktree add` did not run",
                path.display()
            ),
        };
        match AtDestination::read(path) {
            AtDestination::EmptyDirectory => Ok(Self { path, made: false }),
            AtDestination::Absent => match fs::create_dir(path) {
                Ok(()) => Ok(Self { path, made: true }),
                Err(error) => Err(refused(format!("could not be made: {error}"))),
            },
            AtDestination::Other(what) => Err(refused(format!("already exists as {what}"))),
            AtDestination::Unreadable(error) => Err(refused(format!("could not be read: {error}"))),
        }
    }

    /// After a failed attempt: the removal proof. An empty directory this
    /// access can remove is untouched, so it is removed and made again and the
    /// answer is [`Again::Attempt`]; anything else, and a directory that cannot
    /// be made again, is [`Again::Undecidable`]. It runs no Git command and
    /// reads and writes nothing but the destination.
    fn untouched(&mut self) -> Again {
        let undecidable = |path: &Path, what: String| Again::Undecidable {
            why: format!("the worktree destination {} {what}", path.display()),
        };
        match AtDestination::read(self.path) {
            AtDestination::EmptyDirectory => {
                if let Err(error) = fs::remove_dir(self.path) {
                    return undecidable(
                        self.path,
                        format!(
                            "is an empty directory this access cannot remove ({error}), so Git \
                             may have taken it over"
                        ),
                    );
                }
                match fs::create_dir(self.path) {
                    Ok(()) => {
                        self.made = true;
                        Again::Attempt
                    }
                    Err(error) => undecidable(
                        self.path,
                        format!("was removed untouched and could not be made again: {error}"),
                    ),
                }
            }
            AtDestination::Absent => undecidable(
                self.path,
                "is gone: Git took it over, or may have".to_owned(),
            ),
            AtDestination::Other(what) => undecidable(self.path, format!("now holds {what}")),
            AtDestination::Unreadable(error) => {
                undecidable(self.path, format!("could not be read: {error}"))
            }
        }
    }

    /// After a refused access: remove the destination this access made, when
    /// it is still an empty directory.
    fn settle(&self) {
        if self.made
            && matches!(
                AtDestination::read(self.path),
                AtDestination::EmptyDirectory
            )
        {
            // Best effort, as Git's own junk removal is: a directory this
            // access cannot remove stays empty, and the slot's forced removal
            // binds nothing for an empty directory and takes it, store or no
            // store (`revalidate_removal_proving`).
            let _ = fs::remove_dir(self.path);
        }
    }
}

impl WorkspaceManager {
    /// Derive the execution root of `run_id` from the managed base and the
    /// authorized private root, and refuse every containment condition
    /// `DESIGN.md` §15 names.
    ///
    /// # Errors
    ///
    /// [`Refusal::RunId`], [`Refusal::BaseIsNotADirectory`],
    /// [`Refusal::RootOutsidePrivateRoot`], [`Refusal::ReparsePointOnChain`],
    /// [`Refusal::RootInsideRepositoryWorktree`] and
    /// [`Refusal::WorktreeInsideRoot`]; R5's two schema-4 start refusals,
    /// [`Refusal::RelativeRepositoryWideName`] before the manager's first Git
    /// child and [`Refusal::LinkedWorktreesRegistry`] once that child has found
    /// the common directory, both before any registry access, so a resume
    /// refuses before it reuses a slot; [`UpstrokeError::Io`] when the base or
    /// the private root cannot be read or resolved, or when the common
    /// directory's `worktrees` entry cannot be; [`UpstrokeError::RegistryRefused`]
    /// when the worktree list, or a registered worktree's path, cannot be read by
    /// the registry access's deadline ([`Self::revalidate`]); and a Git error
    /// when the base is not a repository.
    pub fn derive(
        base: &Path,
        private_root: &Path,
        run_id: &str,
        incarnation: &str,
    ) -> Result<Self, UpstrokeError> {
        refuse_unplain_run_id(run_id)?;
        refuse_unreal_directory(base)?;
        refuse_unreal_directory(private_root)?;

        refuse_relative_repository_wide_names()?;
        let common_git_dir = common_git_dir(ReadAt::Base, base)?;
        refuse_linked_registry(&common_git_dir, std::env::var_os(COMMON_DIR).is_some())?;
        let store = RegistrationStore::of(&common_git_dir);
        let repo_key = repo_key_v1(&common_git_dir);
        let private_root = canonical_prefix(private_root)?;
        let execution_root = execution_root_of(&private_root, &repo_key, run_id);
        let manager = Self {
            base: canonical_prefix(base)?,
            common_git_dir,
            repo_key,
            run_id: run_id.to_owned(),
            incarnation: incarnation.to_owned(),
            tag: InstanceTag::of_incarnation(incarnation),
            private_root,
            execution_root,
            store,
        };
        manager.revalidate()?;
        Ok(manager)
    }

    /// The canonicalized authorized private root the execution root hangs from.
    #[must_use]
    pub fn private_root(&self) -> &Path {
        &self.private_root
    }

    /// The managed base checkout. Read only, for base capture.
    #[must_use]
    pub fn base(&self) -> &Path {
        &self.base
    }

    /// The repository's canonical common git dir — the bytes `repo_key` is
    /// taken over.
    #[must_use]
    pub fn common_git_dir(&self) -> &Path {
        &self.common_git_dir
    }

    /// `repo_key` v1 of the managed repository.
    #[must_use]
    pub fn repo_key(&self) -> &str {
        &self.repo_key
    }

    /// The execution root, recorded exactly.
    #[must_use]
    pub fn execution_root(&self) -> &Path {
        &self.execution_root
    }

    /// Where this incarnation's instance of a slot lives: the only worktree of
    /// the slot this manager adds, verifies or runs a command in.
    #[must_use]
    pub fn slot_path(&self, slot: &Slot) -> PathBuf {
        self.instance_path(slot, Some(&self.tag))
    }

    /// Where this incarnation's intent for a slot lives.
    #[must_use]
    pub fn intent_path(&self, slot: &Slot) -> PathBuf {
        self.instance_intent_path(slot, Some(&self.tag))
    }

    /// The tag of this incarnation's slot instances.
    #[must_use]
    pub fn instance_tag(&self) -> &InstanceTag {
        &self.tag
    }

    /// Where the instance of `slot` that `tag` names lives, whichever
    /// incarnation created it: `None` is the untagged name.
    fn instance_path(&self, slot: &Slot, tag: Option<&InstanceTag>) -> PathBuf {
        self.execution_root.join(slot.instance_relative(tag))
    }

    /// Where the intent of the instance of `slot` that `tag` names lives.
    fn instance_intent_path(&self, slot: &Slot, tag: Option<&InstanceTag>) -> PathBuf {
        self.execution_root
            .join("intents")
            .join(slot.instance_intent_name(tag))
    }

    /// The empty directory every funnel points `core.hooksPath` at.
    ///
    /// `decisions.workspace_candidates.candidate` calls the commit "hook-free",
    /// and a repository hook that ran inside an engine worktree would be an
    /// effect no site accounts for.
    fn hooks_dir(&self) -> PathBuf {
        self.execution_root.join("hooks-none")
    }

    /// Refuse a run namespace carrying anything `expected` does not name.
    ///
    /// `expected_failures_refusals[2]`: "unexpected refs under the run
    /// namespace".
    ///
    /// # Errors
    ///
    /// [`Refusal::UnexpectedRefUnderNamespace`] or a Git error.
    pub fn refuse_unexpected_refs(
        &self,
        namespace: &str,
        expected: &[String],
    ) -> Result<(), UpstrokeError> {
        for (refname, _) in self.refs_under(namespace)? {
            if !expected.contains(&refname) {
                return Err(Refusal::UnexpectedRefUnderNamespace {
                    namespace: namespace.to_owned(),
                    refname,
                }
                .into());
            }
        }
        Ok(())
    }

    /// `git update-ref <args>` in the base, with the child holding the run's
    /// cleanup lease (R28) for as long as it lives.
    ///
    /// The lease is what makes a lock file this child leaves reclaimable
    /// ([`Self::reclaim_own_ref_lock`], fact 1): a resume is refused at its
    /// run-lock acquisition while any holder of the lease is alive, so by the
    /// time a resume writes a ref, no writer of the run it resumes can still
    /// be inside `git update-ref`. The hold is the child's: taken before the
    /// spawn, inherited across it, and the copy this process keeps is dropped
    /// once the child has exited, so it says "a ref write of this run is in
    /// flight" and nothing about this coordinator.
    fn update_ref(&self, args: &[&str]) -> Result<(), UpstrokeError> {
        let mut argv = vec![OsString::from("update-ref")];
        argv.extend(args.iter().map(OsString::from));
        let mut command = self.prepared(&self.base, &argv)?;
        let _lease = crate::rundir::hold_cleanup_lease_for_child(
            &mut command,
            &crate::rundir::public_dir(&self.base, &self.run_id),
        )?;
        let output = command.output().map_err(|error| UpstrokeError::Git {
            message: format!("failed to run git: {error}"),
        })?;
        if output.status.success() {
            Ok(())
        } else {
            Err(git_failure(&self.base, &argv, &output))
        }
    }

    // -----------------------------------------------------------------------
    // Git plumbing
    // -----------------------------------------------------------------------

    /// The hooks path, walked immediately before every command the manager
    /// runs ([`Self::prepared`]).
    ///
    /// That set is the funnel primitives' commands (`worktree add`, `add`,
    /// `write-tree`, `cherry-pick`, `commit-tree`, `update-ref`)
    /// and the manager's reads through the same runner (`worktree list`,
    /// `for-each-ref`, `show-ref`, `rev-parse`, `diff`), with the read of the
    /// configuration's names that comes first where a command could start a
    /// program they name ([`Self::program_switches`]). The two free
    /// functions `read_only_git` and `read_only_git_ok` are not in it: they
    /// have no manager and set no `core.hooksPath`, and the plumbing they run
    /// (`rev-parse`, `cat-file`, `fsck`, `diff`, `status`, `worktree list`, and
    /// `config` for the names a read in a work tree runs with) invokes no
    /// hook, so there is nothing for the check to guard there; a check would
    /// need the private root they do not have, and is not added.
    ///
    /// Every command run here uses `core.hooksPath` at [`Self::hooks_dir`], and a
    /// hook that ran from there would be an effect no site accounts for. The
    /// in-funnel chain check walks the effect's own target and not this path,
    /// so a `hooks-none` exchanged for a link to a directory holding an
    /// executable `post-checkout` after that check would have Git execute it.
    /// So the chain from the private root down to `hooks-none` is walked
    /// here, adjacent to the spawn, for every command: each component a real
    /// directory and no reparse point, and the directory itself empty, since
    /// a hook written into a real `hooks-none` runs too. Absence is allowed — a root not yet
    /// created has no hooks directory, and Git runs no hook from a path that
    /// does not exist — and the same window between check and spawn remains
    /// that [`Self::revalidate_chain`] describes. A hook that Git's
    /// configuration names stands in no directory and is no matter of this
    /// walk: [`Self::program_switches`] keeps those from running.
    ///
    /// # Errors
    ///
    /// [`Refusal::BaseIsNotADirectory`], [`Refusal::ReparsePointOnChain`], or
    /// an I/O error naming the component that could not be read.
    fn revalidate_hooks_path(&self) -> Result<(), UpstrokeError> {
        refuse_reparse_points(&self.private_root, &self.hooks_dir(), Leaf::Directory)?;
        self.refuse_hooks_entries()
    }

    /// Run Git in `cwd` with the hooks, the fsmonitor and the replacement
    /// mechanism disabled, and, in a slot, each clean, smudge and process
    /// filter and each merge driver the configuration names switched off too
    /// ([`Self::prepared`]).
    fn git(&self, cwd: &Path, args: &[OsString]) -> Result<Output, UpstrokeError> {
        self.prepared(cwd, args)?
            .output()
            .map_err(|error| UpstrokeError::Git {
                message: format!("failed to run git: {error}"),
            })
    }

    /// `git <args>` in `cwd`, ready to start: every command this manager runs,
    /// but for the read of the names itself, is made here.
    ///
    /// The switches of [`Self::program_switches`] are read first, and the hooks
    /// path is walked ([`Self::revalidate_hooks_path`]) after them, directly
    /// before the spawn.
    ///
    /// # Errors
    ///
    /// What [`Self::program_switches`] and [`Self::revalidate_hooks_path`]
    /// refuse. No command is made then.
    fn prepared(&self, cwd: &Path, args: &[OsString]) -> Result<Command, UpstrokeError> {
        let switches = self.program_switches(cwd, args)?;
        self.revalidate_hooks_path()?;
        Ok(self.command_with(cwd, &switches, args))
    }

    /// The switches one command, `args` in `cwd`, runs with:
    /// [`configured_program_switches`] over the names the configuration gives
    /// in `cwd`, for the sections [`programs_in_reach`] answers. In a slot
    /// those are the hooks, the filters and the merge drivers, and none for
    /// `rev-parse` and `ls-files`, which start no program. At the managed base
    /// they are the hooks alone, and none for a command that reaches no hook.
    /// Where no section is in reach, no names are read.
    ///
    /// The names are read for every command and never kept from one command
    /// to the next, because the configuration of a slot can change between
    /// two. They are read with `GIT_CONFIG` removed: `git config` alone among
    /// Git's commands obeys an inherited `GIT_CONFIG`, and then lists only
    /// that file's keys, while the command the switches are for reads no such
    /// variable and every key Git reads there. `git worktree add` runs at the
    /// managed base, so it still starts a smudge filter the configuration
    /// names, and it runs no hook, with the limit [`HOOK_EVENTS_SWITCHED_OFF`]
    /// states for Git 2.54.
    ///
    /// # Errors
    ///
    /// The hooks path's refusals, the read's own Git error ([`git_failure`]),
    /// and [`configured_program_switches`]'s refusal of a name.
    fn program_switches(
        &self,
        cwd: &Path,
        args: &[OsString],
    ) -> Result<Vec<OsString>, UpstrokeError> {
        let sections = programs_in_reach(cwd == self.base.as_path(), args);
        if sections.is_empty() {
            return Ok(Vec::new());
        }
        let argv: Vec<OsString> = CONFIGURED_NAMES_ARGV.iter().map(OsString::from).collect();
        self.revalidate_hooks_path()?;
        let output = self
            .command(cwd, &argv)
            .env_remove("GIT_CONFIG")
            .output()
            .map_err(|error| UpstrokeError::Git {
                message: format!("failed to run git: {error}"),
            })?;
        if !output.status.success() {
            return Err(git_failure(cwd, &argv, &output));
        }
        configured_program_switches(&output.stdout, sections)
    }

    /// The one place every command this manager runs is built, and so the one
    /// place its environment is set.
    ///
    /// **`GIT_NO_REPLACE_OBJECTS=1` on all of them.** `git replace A B` makes
    /// Git read `B` wherever `A` is named, while `rev-parse` still prints `A`:
    /// measured on git 2.43, with a replacement in place `rev-parse --verify
    /// --quiet A^{tree}` prints `A`, `commit-tree A -p P` records the raw tree
    /// `A`, and `worktree add --detach` on that commit materialises the
    /// *contents of `B`*. So [`Self::add_snapshot`]'s resolve-once check, which
    /// compares `rev-parse`'s answer with the input, cannot see it, and a
    /// snapshot of the judged tree would run gates and reviewers over another
    /// tree entirely -- against `DESIGN.md` §15's exact snapshot. The
    /// mechanism is refused rather than detected: with the variable set Git
    /// ignores every replacement, and the same command materialises `A`
    /// (measured, both ways). It is set here rather than in the snapshot
    /// funnel because this is where the commands are built, and the reason
    /// holds for all of them: every funnel primitive (`worktree add`, `add`,
    /// `write-tree`, `cherry-pick`, `commit-tree`, `update-ref`) and every
    /// read the manager makes through
    /// [`Self::git`] and [`Self::git_with_identity`] (`rev-parse`, `worktree
    /// list`, `for-each-ref`, `show-ref`, `diff`) is about the objects the
    /// repository actually holds.
    ///
    /// **What this builder covers, and who covers the rest.** Only children
    /// this builder spawns, which is not every process that reads the snapshot:
    /// measured on git 2.43, a role process running `git show HEAD:f` in a
    /// snapshot of a tree with a replacement installed reads the replacement,
    /// and `git status --porcelain` calls an untouched snapshot modified. A
    /// gate or a reviewer gets the environment its runner composes, which
    /// clears the ambient one, less the work-tree context the runner sheds in
    /// a work tree the engine made, the four selectors, and with a relative
    /// `GIT_COMMON_DIR` given as the absolute path it names at the started
    /// checkout; the free functions [`read_only_git`] and
    /// [`read_only_git_ok`], which `quiescence` uses, are outside this builder
    /// as they are outside the hooks-path walk. Each of those now sets the same
    /// pair from the same [`NO_REPLACEMENT_OBJECTS`] constant, so the snapshot's
    /// filesystem and every process inspecting it through Git see one tree --
    /// the judged one. `design/15_design_event_log_resume_run_layout.md`, "What
    /// an exact snapshot is exact against", is the product sentence that says
    /// so, and its second paragraph is how the v0.1 conductor, which takes no
    /// snapshot from this manager, reads the recorded graph over the workspace
    /// it does take.
    fn command(&self, cwd: &Path, args: &[OsString]) -> Command {
        self.command_with(cwd, &[], args)
    }

    /// [`Self::command`] with `switches`, `-c` switches read for this command,
    /// directly before `args`. The two are apart because the environment of a
    /// command at the managed base depends on the first of `args`.
    fn command_with(&self, cwd: &Path, switches: &[OsString], args: &[OsString]) -> Command {
        let mut hooks_config = OsString::from("core.hooksPath=");
        hooks_config.push(self.hooks_dir());
        let mut command = Command::new("git");
        if cwd == self.base.as_path() {
            if args
                .first()
                .is_some_and(|first| first.as_os_str() == OsStr::new("worktree"))
            {
                command.env_remove(INDEX_SELECTOR);
            }
        } else {
            in_work_tree(&mut command, &self.base);
        }
        for name in PROGRAM_VARIABLES {
            command.env_remove(name);
        }
        command
            .arg("-C")
            .arg(cwd)
            .arg("-c")
            .arg(hooks_config)
            .args(["-c", "core.fsmonitor=false"])
            .args(["-c", "protocol.file.allow=never"])
            .args(ENGINE_GIT_SWITCHES)
            .env(NO_REPLACEMENT_OBJECTS.0, NO_REPLACEMENT_OBJECTS.1)
            .args(switches)
            .args(args)
            .stdin(Stdio::null());
        for (key, value) in ENGINE_GIT_ENVIRONMENT {
            command.env(key, value);
        }
        command
    }

    /// The [`COMMON_DIR`] the Git child [`Self::command`] builds for `cwd` is
    /// started with, read from the builder itself: the builder's own setting
    /// where it makes one, and otherwise the value this process holds, which
    /// the child inherits, since the builder clears nothing and never removes
    /// [`COMMON_DIR`]. It removes [`PROGRAM_VARIABLES`], which name no
    /// directory, from every command. Beside those, in a work tree the manager
    /// made it removes only [`WORK_TREE_SELECTORS`], and sets [`COMMON_DIR`]
    /// only to give a relative inherited value as the absolute path it names at
    /// the managed base ([`in_work_tree`]); at the base it removes only
    /// [`INDEX_SELECTOR`], for a `git worktree` command. A change to what the
    /// builder sets is therefore a change to what this reports. Closure 1's
    /// check reads it as the context of the manager's guarded reads and
    /// commands and of its kept-instance guard ([`registration_whole`]), and
    /// the topology's twin reads it for the reads it guards.
    #[must_use]
    pub fn composed_common_dir(&self, cwd: &Path) -> ComposedCommonDir {
        let command = self.command(cwd, &[]);
        let set = command
            .get_envs()
            .find(|(name, _)| *name == OsStr::new(COMMON_DIR));
        match set {
            Some((_, Some(value))) => ComposedCommonDir::Present(value.to_os_string()),
            Some((_, None)) => ComposedCommonDir::Absent,
            None => std::env::var_os(COMMON_DIR)
                .map_or(ComposedCommonDir::Absent, ComposedCommonDir::Present),
        }
    }

    fn git_with_identity(&self, cwd: &Path, args: &[OsString]) -> Result<Output, UpstrokeError> {
        self.prepared(cwd, args)?
            // Environment identity overrides repository and global config and
            // any inherited GIT_AUTHOR_*/GIT_COMMITTER_*, so a commit-tree is a
            // function of its inputs and not of the machine.
            .env("GIT_AUTHOR_NAME", "upstroke")
            .env("GIT_AUTHOR_EMAIL", "upstroke@upstroke.local")
            .env("GIT_AUTHOR_DATE", "@0 +0000")
            .env("GIT_COMMITTER_NAME", "upstroke")
            .env("GIT_COMMITTER_EMAIL", "upstroke@upstroke.local")
            .env("GIT_COMMITTER_DATE", "@0 +0000")
            .output()
            .map_err(|error| UpstrokeError::Git {
                message: format!("failed to run git: {error}"),
            })
    }

    /// [`Self::git_ok`] through [`Self::git_with_identity`], for the one commit
    /// the manager makes by replaying rather than by `commit-tree`: the
    /// proposal cherry-pick ([`Self::proposal_cherry_pick`]).
    ///
    /// Git takes a commit's committer from the environment before any
    /// configuration. Without it, a repository with no `user.name`/`user.email`
    /// fails the cherry-pick ("unable to auto-detect email address", the CLI
    /// scenario's case C at `ad513bdf`). The legacy engine never asked the
    /// operator for an identity: every commit it put on a run's branch was
    /// `commit-tree` with `upstroke`'s (`Workspace::commit_tree_with_upstroke_identity`
    /// at `b9d15bdb`). This manager's own `commit-tree` already takes its
    /// identity and dates from [`Self::git_with_identity`], so a candidate is a
    /// function of its inputs and not of the machine. The proposal takes the
    /// same, and its committer is `upstroke` at `@0`, like the candidate it
    /// replays. A fast-path merge already put such commits on the integration
    /// branch, and now a stale one does too. A replay of the same candidate
    /// onto the same tip is then the same commit.
    fn git_ok_as_engine(&self, cwd: &Path, args: &[OsString]) -> Result<Vec<u8>, UpstrokeError> {
        let output = self.git_with_identity(cwd, args)?;
        if !output.status.success() {
            return Err(git_failure(cwd, args, &output));
        }
        Ok(output.stdout)
    }

    fn git_ok(&self, cwd: &Path, args: &[OsString]) -> Result<Vec<u8>, UpstrokeError> {
        let output = self.git(cwd, args)?;
        if !output.status.success() {
            return Err(git_failure(cwd, args, &output));
        }
        Ok(output.stdout)
    }

    fn git_line(&self, cwd: &Path, args: &[&str]) -> Result<String, UpstrokeError> {
        let argv: Vec<OsString> = args.iter().map(OsString::from).collect();
        let output = self.git_ok(cwd, &argv)?;
        let text = String::from_utf8(output).map_err(|error| UpstrokeError::Git {
            message: format!("git {} returned non-UTF-8 output: {error}", args.join(" ")),
        })?;
        Ok(text.trim().to_owned())
    }
}

// ---------------------------------------------------------------------------
// Git output decoders
// ---------------------------------------------------------------------------

mod parsers;
pub use self::parsers::decode_changed_paths;
use self::parsers::{
    decode_path, empty_gitdir_refusal, missing_gitdir_refusal, parse_worktree_records,
    registration_checkout, trim_gitdir,
};

mod snapshot_ref;
use self::snapshot_ref::SnapshotHead;
pub use self::snapshot_ref::{ObjectId, Snapshot, SnapshotInput, SnapshotObject};

// ---------------------------------------------------------------------------
// Residue classification
// ---------------------------------------------------------------------------

mod residue;
use self::residue::administrative_residue_at;
pub use self::residue::{
    ResidueTarget, classify_object_residue, element_breaks_quiescence, observed_residue_elements,
    residue_classified_sites,
};

/// Run one of the manager's reads.
///
/// **`--no-optional-locks` on every one of them**, which is what makes these
/// reads read-only rather than nearly. Git's porcelain takes the index lock
/// opportunistically to write back a refreshed stat cache, and that is a write
/// to `.git/index`: measured on git 2.43, `git status --porcelain` moves the
/// index's hash after nothing but an unchanged file's timestamp did, and the
/// flag stops it. `PR5-CONF-002` established the rule at one call site
/// ([`WorkspaceManager::index_differs_from`]); it belongs here, where a read
/// added later inherits it, because a read that writes the index writes it
/// outside every effect hook.
///
/// **[`NO_REPLACEMENT_OBJECTS`] on every one of them too**, for the same reason
/// [`WorkspaceManager::command`] sets it: these reads answer *what does this
/// worktree hold*, and `git replace` would have `diff-index`, `cat-file`,
/// `status` and `fsck` answer about the replacing object instead. Quiescence is
/// where that bites -- `index_differs_from` compares the index against the
/// recorded tree, and a replacement of that tree turns an untouched worktree
/// into a `TreeMismatch` -- so this is not a second copy of a manager
/// precaution but the same one, at the reads the manager makes outside its
/// builder.
///
/// **[`ENGINE_GIT_SWITCHES`] and [`ENGINE_GIT_ENVIRONMENT`] too**, the switch
/// set the manager's own builder gives every command, so the two builders
/// carry one set; none of these reads reaches rerere or maintenance itself.
///
/// **No configured program starts.** A read in a work tree, but for
/// `rev-parse` and `ls-files`, which start none, first reads the names the
/// configuration gives there ([`configured_names`]), and is then built with
/// [`configured_program_switches`] in front of its arguments: no clean,
/// smudge or process filter and no merge driver the configuration names
/// starts, where `status` would run a clean filter over a stat-dirty file
/// (measured on 2.43 and 2.55). A read at the base is a read of the object
/// store, starts none, and is built as it always was. Hooks are not asked
/// about: with `--no-optional-locks` none of these reads writes an index, and
/// none reaches a hook.
fn read_only_git(at: ReadAt<'_>, cwd: &Path, args: &[&str]) -> Result<Output, UpstrokeError> {
    let switches = match at {
        ReadAt::WorkTree { .. }
            if !args
                .first()
                .is_some_and(|first| STARTS_NO_PROGRAM.contains(first)) =>
        {
            configured_program_switches(&configured_names(at, cwd)?, &["filter", "merge"])?
        }
        ReadAt::WorkTree { .. } | ReadAt::Base => Vec::new(),
    };
    read_only_command(at, cwd, &[])
        .args(switches)
        .args(args)
        .output()
        .map_err(|error| UpstrokeError::Git {
            message: format!("failed to run git: {error}"),
        })
}

/// The name of every key Git reads in `cwd`, as [`CONFIGURED_NAMES_ARGV`]
/// prints them, read by a command [`read_only_command`] builds for the same
/// place, with `GIT_CONFIG` removed for the reason
/// [`WorkspaceManager::program_switches`] gives.
///
/// # Errors
///
/// The read's own Git error ([`git_failure`]).
fn configured_names(at: ReadAt<'_>, cwd: &Path) -> Result<Vec<u8>, UpstrokeError> {
    let output = read_only_command(at, cwd, &CONFIGURED_NAMES_ARGV)
        .env_remove("GIT_CONFIG")
        .output()
        .map_err(|error| UpstrokeError::Git {
            message: format!("failed to run git: {error}"),
        })?;
    if !output.status.success() {
        let argv: Vec<OsString> = CONFIGURED_NAMES_ARGV.iter().map(OsString::from).collect();
        return Err(git_failure(cwd, &argv, &output));
    }
    Ok(output.stdout)
}

/// The sections of the configuration whose programs `git <args>` could start,
/// at the managed base or in a slot: what [`WorkspaceManager::program_switches`]
/// switches off for it.
///
/// At the base a command counts as one that reaches a hook unless it is known
/// to reach none ([`REACHES_NO_HOOK`], and `worktree list`). Filters and merge
/// drivers are not switched off there, so the name of one stops no command at
/// the base.
fn programs_in_reach(at_base: bool, args: &[OsString]) -> &'static [&'static str] {
    let is = |at: usize, name: &str| {
        args.get(at)
            .is_some_and(|argument| argument.as_os_str() == OsStr::new(name))
    };
    let is_one_of = |names: &[&str]| names.iter().any(|name| is(0, name));
    if at_base {
        if is_one_of(&REACHES_NO_HOOK) || (is(0, "worktree") && is(1, "list")) {
            &[]
        } else {
            &["hook"]
        }
    } else if is_one_of(&STARTS_NO_PROGRAM) {
        &[]
    } else {
        &["filter", "hook", "merge"]
    }
}

/// The commands the manager runs at its base that reach no hook: as it runs
/// them, each only reads, but for `commit-tree`, which writes one object and
/// moves no ref.
const REACHES_NO_HOOK: [&str; 7] = [
    "cat-file",
    "commit-tree",
    "config",
    "for-each-ref",
    "rev-parse",
    "show-ref",
    "symbolic-ref",
];

/// The two commands that start no configured program, and so read no names
/// first ([`WorkspaceManager::program_switches`], [`read_only_git`]).
const STARTS_NO_PROGRAM: [&str; 2] = ["rev-parse", "ls-files"];

/// The read of every key Git reads in a directory, the directory's own
/// configuration included, one NUL-terminated name each.
const CONFIGURED_NAMES_ARGV: [&str; 4] = ["config", "--list", "--name-only", "-z"];

/// What switches one filter off: the file's bytes are stored and written as
/// they stand (measured on Git 2.43.0 and 2.54.0).
const FILTER_SWITCHED_OFF: [&str; 4] = ["process=", "clean=", "smudge=", "required=false"];

/// What switches one merge driver off: its files get Git's own three-way
/// merge, with a conflict where the driver would have been asked (measured on
/// the same two).
const DRIVER_SWITCHED_OFF: &str =
    "driver=git merge-file -L ours -L base -L theirs --marker-size=%L %A %O %B || exit 1";

/// What switches one hook off, on Git 2.54 and later (measured on 2.54.0 and
/// 2.55.0).
const HOOK_SWITCHED_OFF: &str = "enabled=false";

/// The `-c` switches that keep the programs `names` names from starting, each
/// `-c` and each assignment an argument of its own. `names` is what `git
/// config --list --name-only -z` prints. `sections` says which programs: each
/// clean, smudge and process filter (`filter`), each hook (`hook`) and each
/// merge driver (`merge`). With `hook` among them the answer begins with
/// [`HOOK_EVENTS_SWITCHED_OFF`], whatever the names are.
///
/// A key names a program when its section, the bytes before its first dot, is
/// one of `sections`, and a part stands between its first and its last dot:
/// that part is the program's name, read whole, so it can be empty and can
/// hold dots, spaces and capitals. A key with one dot, such as
/// `merge.conflictstyle` or `hook.jobs`, names none. Section and name are
/// collected in a [`BTreeSet`](std::collections::BTreeSet), so each program is
/// switched off once and in a stable order.
///
/// # Errors
///
/// [`UpstrokeError::Refused`] naming the key, for a name in one of `sections`
/// that holds an equals sign, since `-c` splits its argument at the first one
/// and cannot switch that program off; and, where an argument is not bytes but
/// UTF-8, for a name that is no UTF-8. Git's version does not matter: the
/// refusal comes also where this Git would run no hook of that name.
fn configured_program_switches(
    names: &[u8],
    sections: &[&'static str],
) -> Result<Vec<OsString>, UpstrokeError> {
    let unswitchable = |section: &str, key: &[u8], name_holds: &str| {
        let kind = if section == "merge" {
            "merge driver"
        } else {
            section
        };
        UpstrokeError::Refused {
            message: format!(
                "the Git configuration names `{}`: Git's command line cannot switch off a {kind} \
                 whose name {name_holds}, so no command that could start it runs where it is \
                 named; rename the {kind}",
                String::from_utf8_lossy(key).escape_debug()
            ),
        }
    };
    let mut programs = std::collections::BTreeSet::new();
    for key in names.split(|byte| *byte == 0) {
        let mut at_first_dot = key.splitn(2, |byte| *byte == b'.');
        let (Some(section), Some(rest)) = (at_first_dot.next(), at_first_dot.next()) else {
            continue;
        };
        let Some(section) = sections
            .iter()
            .copied()
            .find(|asked| asked.as_bytes() == section)
        else {
            continue;
        };
        let mut at_last_dot = rest.rsplitn(2, |byte| *byte == b'.');
        let (Some(_variable), Some(name)) = (at_last_dot.next(), at_last_dot.next()) else {
            continue;
        };
        if name.contains(&b'=') {
            return Err(unswitchable(section, key, "contains an equals sign"));
        }
        #[cfg(unix)]
        let name = {
            use std::os::unix::ffi::OsStrExt as _;
            OsStr::from_bytes(name).to_os_string()
        };
        #[cfg(not(unix))]
        let name = OsString::from(
            std::str::from_utf8(name)
                .map_err(|_| unswitchable(section, key, "is no UTF-8"))?
                .to_owned(),
        );
        programs.insert((section, name));
    }
    let mut switches = Vec::new();
    if sections.contains(&"hook") {
        switches.extend(HOOK_EVENTS_SWITCHED_OFF.iter().map(OsString::from));
    }
    for (section, name) in programs {
        let assignments: &[&str] = match section {
            "filter" => &FILTER_SWITCHED_OFF,
            "hook" => &[HOOK_SWITCHED_OFF],
            _ => &[DRIVER_SWITCHED_OFF],
        };
        for assignment in assignments {
            let mut setting = OsString::from(section);
            setting.push(".");
            setting.push(&name);
            setting.push(".");
            setting.push(assignment);
            switches.push(OsString::from("-c"));
            switches.push(setting);
        }
    }
    Ok(switches)
}

/// The command [`read_only_git`] runs, built and not started, so that a test
/// can read its arguments and environment. A read in a work tree the manager
/// made is given what [`in_work_tree`] gives, before the switch set and the
/// bindings; a read at the managed base keeps the inherited context.
fn read_only_command(at: ReadAt<'_>, cwd: &Path, args: &[&str]) -> Command {
    let mut command = Command::new("git");
    if let ReadAt::WorkTree { checkout } = at {
        in_work_tree(&mut command, checkout);
    }
    for name in PROGRAM_VARIABLES {
        command.env_remove(name);
    }
    command
        .arg("-C")
        .arg(cwd)
        .args(["--no-optional-locks", "-c", "core.fsmonitor=false"])
        .args(ENGINE_GIT_SWITCHES)
        .args(args)
        .env(NO_REPLACEMENT_OBJECTS.0, NO_REPLACEMENT_OBJECTS.1)
        .stdin(Stdio::null());
    for (key, value) in ENGINE_GIT_ENVIRONMENT {
        command.env(key, value);
    }
    command
}

fn read_only_git_ok(at: ReadAt<'_>, cwd: &Path, args: &[&str]) -> Result<Vec<u8>, UpstrokeError> {
    let output = read_only_git(at, cwd, args)?;
    if !output.status.success() {
        return Err(UpstrokeError::Git {
            message: format!(
                "git {} failed in {}: {}",
                args.join(" "),
                cwd.display(),
                String::from_utf8_lossy(&output.stderr).trim()
            ),
        });
    }
    Ok(output.stdout)
}

/// Where a read outside the builder runs: in the managed base, whose inherited
/// Git context it keeps as the coordinator received it, or in a work tree the
/// manager made from `checkout`, the managed base, where it is given what
/// [`in_work_tree`] gives.
#[derive(Debug, Clone, Copy)]
enum ReadAt<'a> {
    Base,
    WorkTree { checkout: &'a Path },
}

/// What a Git child the manager runs in a work tree it made goes without, and
/// the common directory it is given: [`WORK_TREE_SELECTORS`] are removed, and
/// an inherited [`COMMON_DIR`] that [`keeps_common_dir`] does not keep is
/// replaced by the absolute path it names at `checkout`, the managed base.
fn in_work_tree(command: &mut Command, checkout: &Path) {
    for name in WORK_TREE_SELECTORS {
        command.env_remove(name);
    }
    if let Some(value) = std::env::var_os(COMMON_DIR).filter(|value| !keeps_common_dir(value)) {
        command.env(COMMON_DIR, checkout.join(value));
    }
}

// ---------------------------------------------------------------------------
// Object ids and the ref-transition refusals
// ---------------------------------------------------------------------------

mod object;
use self::object::refuse_expected_old;
pub(crate) use self::object::refuse_new;
pub use self::object::{is_null_object_id, is_object_id};

// ---------------------------------------------------------------------------
// Small filesystem helpers
// ---------------------------------------------------------------------------

/// fsync a directory, on every platform, and record it (`PR5-CONF-013`).
///
/// The barrier itself is [`crate::util::fsync_dir`], shared with the run-directory
/// and Event funnels so that the one Win32 recipe there is is written once.
fn sync_directory(path: &Path, ledger: &DurabilityLedger) -> Result<(), UpstrokeError> {
    crate::util::fsync_dir(path).map_err(|source| UpstrokeError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    ledger.record(DurableStep::SyncedDirectory, path, 0);
    Ok(())
}

/// A failed Git command as the error every caller of [`WorkspaceManager::git_ok`]
/// and [`WorkspaceManager::update_ref`] reports: the argv, the directory, and
/// what Git said.
fn git_failure(cwd: &Path, args: &[OsString], output: &Output) -> UpstrokeError {
    UpstrokeError::Git {
        message: format!(
            "git {} failed in {}: {}",
            args.iter()
                .map(|arg| arg.to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join(" "),
            cwd.display(),
            String::from_utf8_lossy(&output.stderr).trim()
        ),
    }
}

/// The git, worktree and process effects a **test in another module** needs.
///
/// `src/engine/topology/**` is a topology module: `clippy.toml` denies
/// `std::fs::write`, `std::fs::create_dir_all`, `std::process::Command` and
/// their neighbours there, and the denial applies to `#[cfg(test)]` code as
/// well — measured, four errors from a probe module that did nothing but call
/// them. A schema-4 test still has to build a real repository, put bytes in a
/// worktree, and spawn a child it can kill, and no funnel owns `git init`.
///
/// So the primitives live here, in the funnel module `effects/allowlist.toml`
/// already reviews, and every one of them is `#[cfg(test)]`. Since W1 this
/// module is a **sibling file** rather than a block nested in this one, so it
/// states a lint level **of its own** — `src/workspace_manager/fixture.rs`
/// allows `disallowed_methods` and `disallowed_types`, a subset of this file's
/// three, and re-denies `disallowed_macros` — and carries its own
/// `effects/allowlist.toml` row. Inheriting this file's allow through the
/// module tree is `PR6-LANEF-004`, and that prologue exists to refuse it.
///
/// [`Fixture`] and the three helpers above it were `mod tests`'s and are
/// **moved** rather than copied. A second repository fixture maintained beside
/// this one is the class this crate has already recorded three times: two
/// hand-maintained copies of one value disagree eventually, and the copy that
/// disagrees silently is the one a census stands on.
#[cfg(test)]
pub(crate) mod fixture;

/// The `#[cfg(test)]` half of the removal-attempt seam; see the
/// `#[cfg(not(test))]` twin beside `remove_tree_once_handles_close`.
#[cfg(test)]
#[inline]
fn note_removal_attempt(attempt: u32) {
    fixture::note_removal_attempt(attempt);
}

#[cfg(test)]
use std::io::Write as _;

#[cfg(test)]
use crate::topology::effects::{HookPhase, ObjectSite, RefSite, SubEffectPoint};

#[cfg(test)]
use self::registry::registry_lock_of;
#[cfg(test)]
pub(crate) use self::registry::seams::{
    CONTENDED_ATTEMPTS, RegistryClock, RegistryDeadline, contended_attempts, hold_next_contended,
};
#[cfg(test)]
use self::registry::seams::{REGISTRY_ACCESS_DEADLINE, REGISTRY_CLOCKS, registry_now};

#[cfg(test)]
use self::inspect::holds_name_prefixed;

#[cfg(test)]
use self::env::{
    ALTERNATES_SEPARATOR, alternate_entries, not_absolute_alternates,
    refuse_relative_repository_wide_values,
};

#[cfg(test)]
mod tests;
