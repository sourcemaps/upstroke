//! Runtime refusals ([`Refusal`], [`NotAbsolute`]) and R18 repository-key /
//! execution-root derivation ([`repo_key_v1`], [`execution_root_of`]).
//!
//! Pure error types, formatting, and SHA-256 / path derivation; zero I/O or
//! subprocess spawns.

// **This child states its own lint level and inherits nothing.** A Rust lint
// level is scoped by the module tree rather than by the file, so an out-of-line
// child of `src/workspace_manager.rs` inherits that file's inner
// `#![allow(clippy::disallowed_methods, disallowed_types, disallowed_macros)]`
// unless it says otherwise -- `PR6-LANEF-004`. Nothing here reaches a governed
// primitive, so all three are forbidden and this module takes no
// `effects/allowlist.toml` row.
#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};
use thiserror::Error;

use crate::error::UpstrokeError;

use super::{SnapshotObject, is_canonical_ulid};

/// The runtime refusals this module owns, as values.
///
/// A variant rather than a message so a test pins the *reason* rather than a
/// substring: `expected_failures_refusals` names six runtime refusals in this
/// lane's scope and a suite that matched on prose would pass when the wrong one
/// fired.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum Refusal {
    /// `expected_failures_refusals[0]`, and
    /// `transaction_fault_matrix[T-DISPATCH].refusal_condition`: "worktree path
    /// outside execution root **or on a reparse point**".
    #[error(
        "refusing {}: `{}` on the chain is a symlink or reparse point, and DESIGN.md §15 creates an \
         execution root only when the chain from the authorized private root carries none",
        .chain.display(),
        .at.display()
    )]
    ReparsePointOnChain {
        /// The path whose chain was walked.
        chain: PathBuf,
        /// The component that is a symlink, junction, or other reparse point.
        at: PathBuf,
    },

    /// `DESIGN.md` §15 places the execution root at
    /// `<private root>/workspaces/<repo-key>/<run-id>`, recorded exactly. The
    /// reparse-point walk is anchored at the authorized private root and
    /// inspects the chain **below** it, one plain component at a time. A root
    /// that does not lie below the private root as plain components — no
    /// common prefix, or a prefix, a root or `..` in the remainder — has no
    /// such chain, and the walk refuses it rather than answer "no reparse
    /// point" for a chain it never inspected. [`Refusal::RunId`] refuses the
    /// run ids that would build such a root before any path exists; this is
    /// the walk's own guarantee behind that one.
    #[error(
        "refusing execution root {}: it does not lie below the authorized private root {} as a \
         chain of plain components, and DESIGN.md §15 places every execution root at \
         <private root>/workspaces/<repo-key>/<run-id>",
        .root.display(),
        .private_root.display()
    )]
    RootOutsidePrivateRoot {
        /// The candidate execution root.
        root: PathBuf,
        /// The authorized private root the walk is anchored at.
        private_root: PathBuf,
    },

    /// Every Git command runs with `core.hooksPath` at `hooks-none`, an
    /// empty directory, so that no hook of a hooks directory runs inside an
    /// engine worktree; an entry in it is a hook Git would run, and a directory
    /// that is real and link-free but holds one is exactly what a check for the
    /// directory alone does not see. The hooks Git's configuration names stand
    /// in no directory: those are switched off on the command line
    /// (`WorkspaceManager::program_switches`).
    #[error(
        "refusing to run Git: {} carries `{}`, and every command runs hook-free with \
         `core.hooksPath` at an empty directory",
        .path.display(),
        .entry.to_string_lossy()
    )]
    HooksPathNotEmpty {
        /// The hooks path.
        path: PathBuf,
        /// The first entry found in it.
        entry: OsString,
    },

    /// `execution_root`: "the canonical root is inside no repository worktree".
    #[error(
        "refusing execution root {}: it is inside the repository worktree {}",
        .root.display(),
        .worktree.display()
    )]
    RootInsideRepositoryWorktree {
        /// The candidate execution root.
        root: PathBuf,
        /// The worktree that contains it.
        worktree: PathBuf,
    },

    /// `execution_root`: "and no repository worktree is inside it".
    #[error(
        "refusing execution root {}: the repository worktree {} is inside it and is not one this \
         manager registered",
        .root.display(),
        .worktree.display()
    )]
    WorktreeInsideRoot {
        /// The candidate execution root.
        root: PathBuf,
        /// The foreign worktree inside it.
        worktree: PathBuf,
    },

    /// `transaction_fault_matrix[T-SCRUB].refusal_condition`: "path outside
    /// execution root". Also `cleanup`: "cleanup is expected-path, contained,
    /// idempotent, and never establishes authority".
    #[error(
        "refusing to touch {}: it is outside the execution root {}",
        .path.display(),
        .root.display()
    )]
    PathOutsideExecutionRoot {
        /// The execution root.
        root: PathBuf,
        /// The path that is not inside it.
        path: PathBuf,
    },

    /// `execution_root`: "created only when the managed base is a real
    /// directory".
    #[error("refusing to manage {}: the managed base is not a real directory", .path.display())]
    BaseIsNotADirectory {
        /// The base that was offered.
        path: PathBuf,
    },

    /// `ref_rules`: "symbolic refs refused". `INV-17`.
    #[error(
        "refusing to touch `{refname}`: it is a symbolic ref pointing at `{target}`, and \
         INV-17 makes every engine ref direct"
    )]
    SymbolicRef {
        /// The ref that was to be created, moved, or deleted.
        refname: String,
        /// What it points at.
        target: String,
    },

    /// `expected_failures_refusals[4]`: "checked-out integration ref".
    /// `integration_ref`: "never checked out".
    #[error(
        "refusing to publish `{refname}`: it is checked out in the worktree {}, and \
         decisions.workspace_candidates.integration_ref says the integration ref is never checked \
         out",
        .worktree.display()
    )]
    CheckedOutRef {
        /// The ref.
        refname: String,
        /// The worktree that has it checked out.
        worktree: PathBuf,
    },

    /// `expected_failures_refusals[2]`: "unexpected refs under the run
    /// namespace". `transaction_fault_matrix[T-CAND-OBJ].refusal_condition`:
    /// "pin symbolic or an unexpected ref under the run namespace".
    #[error("refusing the run namespace `{namespace}`: it carries the unexpected ref `{refname}`")]
    UnexpectedRefUnderNamespace {
        /// The namespace that was censused.
        namespace: String,
        /// The ref that nothing expected.
        refname: String,
    },

    /// `INV-17`: "moved or deleted only **expected-old**".
    ///
    /// Measured, git 2.43: `git update-ref --no-deref -d <ref>
    /// 0000000000000000000000000000000000000000` **succeeds and deletes the
    /// ref**, because the null object id means "must not exist" rather than
    /// "must be this". A caller that reached this primitive with a recorded
    /// value it had never filled in would therefore perform an *unconditional*
    /// delete through an API whose whole contract is that it cannot. A
    /// non-null wrong value refuses correctly; only this one does not, so it is
    /// refused here.
    #[error(
        "refusing to move or delete `{refname}` against the null object id: `git update-ref` reads \
         it as \"must not exist\" and would delete unconditionally, and INV-17 makes every engine \
         ref move or delete expected-old"
    )]
    NullExpectedOld {
        /// The ref that was to be moved or deleted.
        refname: String,
    },

    /// The other side of the null-id rule (`design/26` step 5): the new value
    /// of a create or compare-and-swap was the null object id.
    ///
    /// Measured, git 2.43: `git update-ref --no-deref <ref> 0{40} <old>`
    /// **succeeds and deletes the ref** when `<old>` matches, and with `""`
    /// as the old value succeeds and creates nothing when the ref is absent,
    /// because a null new value means "must not exist afterwards" (a
    /// mismatched old value, or an existing ref on the create path, exits 128
    /// and preserves the ref, as for any new value). A compare-and-swap that
    /// deletes the integration ref, or a create that reports success with no
    /// ref behind it, is not what either primitive's name promises, so it is
    /// refused here.
    #[error(
        "refusing to create or swap `{refname}` to the null object id: `git update-ref` reads it \
         as \"must not exist afterwards\", so it would delete the ref when the expected old \
         matches, or create nothing while reporting success when the ref is absent"
    )]
    NullNew {
        /// The ref that was to be created or swapped.
        refname: String,
    },

    /// An object id that is not a full hexadecimal id.
    #[error(
        "refusing `{value}` as the {role} object id of `{refname}`: an engine ref primitive takes \
         a full hexadecimal object id"
    )]
    MalformedObjectId {
        /// The ref.
        refname: String,
        /// Which side of the update it was.
        role: &'static str,
        /// The value as it was offered.
        value: String,
    },

    /// A `<ref>.lock` under the run's own namespace whose content names an
    /// object this write would not produce. Git writes the new object id into
    /// the lock before the rename that publishes it, so the interrupted writer
    /// was writing something else, and whoever it was the lock is not this
    /// engine's to reclaim ([`WorkspaceManager::reclaim_own_ref_lock`](super::WorkspaceManager::reclaim_own_ref_lock)).
    #[error(
        "refusing to write `{refname}`: Git's lock file {} exists and names a value this write \
         would not produce, so it is not the residue of an engine write of this ref; it is left in \
         place for an operator, and the write is resumable once it is gone",
        .lock.display()
    )]
    RefLockNamesAnotherWrite {
        /// The ref whose write was refused.
        refname: String,
        /// The lock file, left as it was found.
        lock: PathBuf,
    },

    /// A `<ref>.lock` on a ref that `packed-refs` also holds. `git pack-refs
    /// --prune` takes exactly this lock, after committing the packed copy, for
    /// the instant in which it deletes the loose ref; with the ref packed,
    /// nothing the repository records separates a prune holding the lock now
    /// from an engine writer that died holding it, so it is left
    /// ([`WorkspaceManager::reclaim_own_ref_lock`](super::WorkspaceManager::reclaim_own_ref_lock)).
    #[error(
        "refusing to write `{refname}`: Git's lock file {} exists and the ref is in packed-refs, \
         so a `git pack-refs --prune` may hold the lock at this instant and nothing the repository \
         records says otherwise; it is left in place for an operator, and the write is resumable \
         once it is gone",
        .lock.display()
    )]
    RefLockOnPackedRef {
        /// The ref whose write was refused.
        refname: String,
        /// The lock file, left as it was found.
        lock: PathBuf,
    },

    /// After a reclaimed lock, the compare-and-swap completed and
    /// `packed-refs` now carries the ref at another value: a `pack-refs`
    /// committed between the reclaim's read and the swap, and its prune may
    /// remove the loose ref the swap wrote. The swap is therefore not
    /// recorded; the next resume reads the ref as it then stands
    /// ([`WorkspaceManager::compare_and_swap_ref`](super::WorkspaceManager::compare_and_swap_ref)).
    #[error(
        "`{refname}` was swapped to {new} after its lock file was reclaimed, and packed-refs now \
         holds it at {packed}: a `git pack-refs` ran during the reclaim and its prune may remove \
         the loose ref, so the publication is not recorded; the next resume reads the ref again"
    )]
    RefRepackedDuringReclaim {
        /// The ref that was swapped.
        refname: String,
        /// The value the swap wrote.
        new: String,
        /// The value packed-refs holds.
        packed: String,
    },

    /// A value offered as an [`ObjectId`](super::ObjectId) that is not one: not a full
    /// hexadecimal id of either hash length, or the null id, which
    /// `design/26` step 5 measures as a condition rather than an id. An exact
    /// snapshot is taken of, and checked out at, values that name an object,
    /// so [`SnapshotInput`](super::SnapshotInput) and [`Snapshot`](super::Snapshot) are built from this type only.
    #[error("refusing `{value}` as an object id: {why}")]
    NotAnObjectId {
        /// The value as it was offered.
        value: String,
        /// What is wrong with it.
        why: &'static str,
    },

    /// A snapshot input the repository does not resolve to itself. An
    /// [`ObjectId`](super::ObjectId) is a spelling; a ref spelt as hexadecimal of the other
    /// object format's length is one too, and `git worktree add` follows it
    /// (measured, git 2.43: in a SHA-256 repository a branch named with forty
    /// hexadecimal characters checks out wherever the branch points, and the
    /// inverse in a SHA-1 repository). So `add_snapshot` asks the repository
    /// to resolve each input to the object type its role requires and accepts
    /// only an answer equal to the input; anything else is not an exact
    /// snapshot input.
    #[error(
        "refusing `{value}` as the snapshot {role}: the repository peels it to {}, not to \
         itself, so it does not name a {} of this repository as it stands{} -- a ref spelt in \
         hexadecimal, an object of another type, an id of the other object format's length, or \
         no object at all",
        .resolved.as_deref().unwrap_or("nothing"),
        .role.object_type(),
        .found_type.as_deref().map_or_else(String::new, names_a_type)
    )]
    SnapshotInputResolvesElsewhere {
        /// Which id of the input.
        role: SnapshotObject,
        /// The id as it was offered.
        value: String,
        /// What the repository resolved it to, when it resolved it at all.
        resolved: Option<String>,
        /// The object type the value does name, when the repository was asked
        /// (only the unpeelable case asks: see
        /// [`WorkspaceManager::refuse_unless_resolves_to_itself`](super::WorkspaceManager::refuse_unless_resolves_to_itself)).
        found_type: Option<String>,
    },

    /// A slot name that is not the shape `workspace_candidates` gives it.
    /// Containment is by construction: a name that could carry a separator or
    /// `..` would put a worktree outside the execution root without any
    /// later check noticing.
    #[error("refusing the {kind} slot name `{name}`: {why}")]
    SlotName {
        /// Which slot kind.
        kind: &'static str,
        /// The name as it was offered.
        name: String,
        /// What is wrong with it.
        why: &'static str,
    },

    /// A run id that is not the canonical ULID `DESIGN.md` §15 specifies.
    ///
    /// §15 places the execution root at
    /// `<private root>/workspaces/<repo-key>/<run-id>` with "run-id = ULID".
    /// `Path::join` would let an absolute id replace that prefix while `.`,
    /// `..` and an empty id alias the repo-key directory or a peer run's
    /// root, and a lowercase spelling of an uppercase id names the same root
    /// on a case-insensitive filesystem. So only the generator's own spelling
    /// is accepted — twenty-six uppercase Crockford base32 characters, the
    /// first `0` to `7` — refused before any path is built.
    #[error(
        "refusing the run id `{name}`: {why}, and DESIGN.md §15 places every execution root at \
         <private root>/workspaces/<repo-key>/<run-id>"
    )]
    RunId {
        /// The id as it was offered.
        name: String,
        /// What is wrong with it.
        why: &'static str,
    },

    /// `slice_contract.invariants_introduced[1]`: "worktree and snapshot
    /// intents **synced before** the add".
    ///
    /// The two are separate sites — the cancellation clause is per clause, and
    /// `WriteIntent` and `Add` each carry their own hooks — so the ordering
    /// cannot be a single funnel body. It is enforced here instead: an add
    /// whose intent is not already durable would create a worktree that
    /// [`WorkspaceManager::reclaim_intents`](super::WorkspaceManager::reclaim_intents) can never find, which is exactly
    /// the leak `enforcement_domains.external_physical` writes the intent to
    /// prevent ("a durable per-owner recovery record in its row, reclaimed at
    /// process start (never 'empty')").
    #[error(
        "refusing `git worktree add` for `{slot}`: its durable intent {} does not exist, and \
         the intent is synced before the add so that an interrupted add is always reclaimable",
        .intent.display()
    )]
    AddWithoutIntent {
        /// The slot whose add was refused.
        slot: String,
        /// Where its intent was looked for.
        intent: PathBuf,
    },

    /// An add whose new worktree's `$GIT_DIR` Git for Windows would refuse:
    /// longer, in UTF-8 bytes as Git for Windows renders the path, than its
    /// `PATH_MAX - 40`, 220 (`setup.c`'s `strlen` check, which dies with
    /// "'$GIT_DIR' too big" in the add's checkout child after the add has
    /// begun). Refused at once, before any registry access, so no retry of
    /// the tolerant registry access can mistake it for contention (the
    /// follow-up C record, §4.7, and the decision appendix's
    /// FUC-D5-WINPATHBYTES).
    #[error(
        "refusing `git worktree add`: the `$GIT_DIR` Git for Windows would be handed, `{git_dir}`, \
         is {bytes} bytes in UTF-8, over Git's budget of {budget} (`PATH_MAX - 40`). A run cannot \
         move its private root, since a resume refuses an explicit root other than the recorded \
         one, so this run must be finished by a binary whose slot names fit under its root, or \
         abandoned"
    )]
    GitDirOverBudget {
        /// The `$GIT_DIR`, as Git for Windows would render it.
        git_dir: String,
        /// Its length in UTF-8 bytes.
        bytes: usize,
        /// Git for Windows' budget.
        budget: usize,
    },

    /// The store pin lost (`RegistrationStore`): a removal bound its
    /// registration while the registration store was the link pinned at
    /// derivation, and the store is no longer that link resolving to the
    /// pinned target. It is gone, a plain directory or anything else that is
    /// not a link, or a link that resolves elsewhere or not at all. The
    /// removal refuses before its checkout is touched and does not fall back
    /// to the walk from the common git dir: what stands at the store now is
    /// not the store the registration was bound in.
    #[error(
        "refusing to remove the registration {}: the registration store {} was a link to {} when \
         this run's manager was derived, and it {}; a removal acts only below the store pinned \
         then, and nothing of this one has been deleted",
        .registration.display(),
        .store.display(),
        .pinned.display(),
        .found
    )]
    PinnedStoreLost {
        /// The registration the removal's scan bound, as the scan spelled it.
        registration: PathBuf,
        /// The store, `<common git dir>/worktrees`.
        store: PathBuf,
        /// The canonical target pinned at derivation.
        pinned: PathBuf,
        /// What the store was found to be instead.
        found: String,
    },

    /// R-C-RELSTORE's start refusal ([`refuse_relative_repository_wide_names`](super::env::refuse_relative_repository_wide_names)):
    /// the coordinator inherits a repository-wide name whose value, or one of
    /// whose alternates entries, is not an absolute path. It names the variable
    /// and says to export it as an absolute path.
    #[error(
        "refusing to start or resume a schema-4 run: the inherited `{name}` {why}. A Git child \
         the engine runs in a work tree it made, or a role started in one, would resolve it from \
         that work tree rather than from the checkout the run was started in; export `{name}` as \
         an absolute path"
    )]
    RelativeRepositoryWideName {
        /// The variable.
        name: &'static str,
        /// What in its value is not an absolute path.
        why: NotAbsolute,
    },

    /// R-C-REGISTRY part 1's start refusal ([`refuse_linked_registry`](super::env::refuse_linked_registry)): the
    /// run's `worktrees` registry resolves outside its common directory and no
    /// `GIT_COMMON_DIR` is inherited. It names the entry and its target.
    #[error(
        "refusing to start or resume a schema-4 run: the worktree registry {} of the run's \
         common directory resolves to {}, whose parent is not that common directory, and no \
         `GIT_COMMON_DIR` is inherited, so the `../..` record Git writes for a new work tree \
         would name another directory. The run stays refused until the link is removed or a \
         `GIT_COMMON_DIR` is exported",
        .entry.display(),
        .target.display()
    )]
    LinkedWorktreesRegistry {
        /// The `worktrees` entry of the run's common directory.
        entry: PathBuf,
        /// Its canonical path.
        target: PathBuf,
    },
}

/// What in an inherited value [`Refusal::RelativeRepositoryWideName`] refuses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotAbsolute {
    /// The value, which is not an absolute path by the platform's rule.
    Value(OsString),
    /// An entry of the alternates list, split and unquoted as Git splits and
    /// unquotes it, which is not an absolute path by the platform's rule.
    Entry(OsString),
    /// An entry of the alternates list this check cannot classify exactly, and
    /// why.
    Unclassified(&'static str),
}

impl std::fmt::Display for NotAbsolute {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Value(value) if value.is_empty() => {
                formatter.write_str("is empty, and an empty value is not an absolute path")
            }
            Self::Value(value) => write!(
                formatter,
                "is `{}`, which is not an absolute path",
                Path::new(value).display()
            ),
            Self::Entry(entry) => write!(
                formatter,
                "holds the entry `{}`, which is not an absolute path, once the list is split and \
                 unquoted as Git splits and unquotes it",
                Path::new(entry).display()
            ),
            Self::Unclassified(why) => write!(
                formatter,
                "holds an entry this check cannot classify exactly: {why}"
            ),
        }
    }
}

impl From<Refusal> for UpstrokeError {
    fn from(refusal: Refusal) -> Self {
        Self::Refused {
            message: refusal.to_string(),
        }
    }
}

// ---------------------------------------------------------------------------
// R18: the repository key and the execution root
// ---------------------------------------------------------------------------

/// The domain-separation prefix of `repo_key` v1 (`DESIGN.md` §15).
const REPO_KEY_V1_DOMAIN: &[u8] = b"upstroke-repo-key-v1";

/// How many hex characters `hex16` keeps.
///
/// Read as sixteen hex *characters* — eight bytes of the digest. The other
/// reading, sixteen bytes rendered as thirty-two characters, is available and
/// is not what "hex16" says: the value is a directory component in
/// `<private_root>/workspaces/<repo_key>/<run_id>`, and every other short
/// digest this project renders (`invocation`'s hash) is named for the character
/// count it produces.
const REPO_KEY_HEX_CHARS: usize = 16;

/// The v1 key for the canonical common Git directory (`DESIGN.md` §15).
#[must_use]
pub fn repo_key_v1(canonical_common_git_dir: &Path) -> String {
    let mut hasher = Sha256::new();
    hasher.update(REPO_KEY_V1_DOMAIN);
    hasher.update([0u8]);
    hasher.update(canonical_common_git_dir.as_os_str().as_encoded_bytes());
    let digest = hasher.finalize();
    let mut key = String::with_capacity(REPO_KEY_HEX_CHARS);
    for byte in digest.iter().take(REPO_KEY_HEX_CHARS.div_ceil(2)) {
        use std::fmt::Write as _;
        let _ = write!(key, "{byte:02x}");
    }
    key.truncate(REPO_KEY_HEX_CHARS);
    key
}

/// `<private_root>/workspaces/<repo_key>/<run_id>`, recorded exactly.
///
/// `run_id` is the canonical ULID: [`WorkspaceManager::derive`](super::WorkspaceManager::derive) refuses any
/// other spelling with [`refuse_unplain_run_id`] before calling this, because
/// `join` would let an absolute id replace the prefix, `.` or `..` would name
/// another directory, and a case variant would name this one twice.
#[must_use]
pub fn execution_root_of(private_root: &Path, repo_key: &str, run_id: &str) -> PathBuf {
    private_root.join("workspaces").join(repo_key).join(run_id)
}

/// [`Refusal::RunId`] unless `run_id` is the canonical run id.
///
/// `DESIGN.md` §15: "run-id = ULID". The canonical spelling is the one
/// [`crate::ulid::ulid`] produces — twenty-six uppercase Crockford base32
/// characters, the first `0` to `7` — and nothing else is accepted, by
/// shape: not a lowercase or mixed-case spelling of the same id, which on a
/// case-insensitive filesystem names the same root as its uppercase twin and
/// would make two managers of one root; not a shorter or longer string; not
/// a path. Refused before any path is built.
pub(super) fn refuse_unplain_run_id(run_id: &str) -> Result<(), Refusal> {
    if is_canonical_ulid(run_id) {
        return Ok(());
    }
    let why = if run_id.is_empty() {
        "it is empty"
    } else if run_id.len() != 26 {
        "a run id is a ULID of twenty-six characters (DESIGN.md §15)"
    } else if run_id.bytes().any(|byte| byte.is_ascii_lowercase()) {
        "a run id is spelt in uppercase Crockford base32, since a case-insensitive filesystem \
         would give two spellings one root"
    } else {
        "a run id is a ULID: uppercase Crockford base32, the first character 0 to 7"
    };
    Err(Refusal::RunId {
        name: run_id.to_owned(),
        why,
    })
}

/// The ` (it names a …)` clause of [`Refusal::SnapshotInputResolvesElsewhere`]'s
/// message, when the repository resolved the input to an object of another type.
fn names_a_type(found: &str) -> String {
    format!(" (it names a {found})")
}
