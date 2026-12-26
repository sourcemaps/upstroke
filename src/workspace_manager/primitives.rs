//! The paths and Git working directories each funnel primitive acts through,
//! plus reclaim and writer-proof value types.
//!
//! Pure data model; zero I/O or subprocess spawns.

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

use std::path::PathBuf;

use super::Slot;

/// One kind of path a funnel primitive acts through after its `Before` hook.
///
/// A primitive's set is data ([`Primitive::acted_through`]) so that one helper
/// can walk all of it immediately before the syscalls and one test can plant a
/// link at each path in turn.
///
/// **These nine roles are what the walk covers; they are not every path a
/// primitive acts through, and the table says which ones it does not walk
/// rather than leaving them unsaid.** Git resolves its repository from the
/// working directory of every child a funnel spawns, before it does anything
/// else, and no role here covers that resolution:
/// [`Primitive::git_working_dirs`] names the working directories each
/// primitive runs a Git child in, [`WorkspaceManager::git_discovery_paths`](super::WorkspaceManager::git_discovery_paths)
/// resolves the discovery paths behind them — the `.git` directory, file or
/// link of the base and of the checkout, and `commondir`, `objects`, `refs`,
/// `packed-refs`, `index` and `config` read through it — and
/// [`Primitive::git_working_dirs`] states the trust boundary those paths sit
/// inside, what was measured about it, and what it is not
/// (`DESIGN.md` §4, `CODING_STANDARDS.md` §14,
/// `standards/SWEEP.md` queue row 11).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ActedThrough {
    /// The execution root, as a directory.
    ExecutionRoot,
    /// The five scaffolding directories under the root.
    Scaffolding,
    /// `intents/`, as a directory: what an intent write, removal or read
    /// resolves through.
    IntentsDirectory,
    /// The slot's intent file: the record an add authorises on, a write's
    /// rename target, a removal's target.
    IntentFile,
    /// The slot's parent directory (`tasks/`, `merge/` or `snapshots/`).
    SlotParent,
    /// The slot's checkout as Git's working directory.
    SlotCheckoutDirectory,
    /// The slot's checkout as a target that may be anything yet: what an add
    /// creates, what a removal deletes.
    SlotCheckoutEntry,
    /// `hooks-none`, every Git command's `core.hooksPath`.
    HooksPath,
    /// The worktree's registration under the common git dir, or under the
    /// store's target pinned at derivation ([`RegistrationStore`](super::RegistrationStore)): its admin
    /// directory, and the `gitdir` and `locked` entries inside it.
    Registration,
}

/// What [`WorkspaceManager::reclaim_intents`](super::WorkspaceManager::reclaim_intents) did and what it left alone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reclaimed {
    /// The slots whose intents were found and whose worktree and intent were
    /// removed, in directory order.
    pub slots: Vec<Slot>,
    /// Leftovers of the staging shape `write_intent` produces, reported and
    /// left in place: a write interrupted before its rename was not durable,
    /// but no filename proves who wrote a file, so this crate deletes none.
    pub staging_leftovers: Vec<PathBuf>,
}

/// What a caller of a forced removal can prove about writers of the
/// execution root, which decides what the removal does with a registration
/// that names no checkout.
///
/// The store of linked-worktree registrations is the repository's, and
/// `git worktree add` writes its files one at a time — `locked`, `gitdir`,
/// the checkout's `.git`, `HEAD`, `commondir` — each opened and truncated
/// before it is written, so a process killed inside the add leaves a
/// registration in one of two states nothing binds to a slot: `locked`
/// alone, or `locked` beside an empty `gitdir`. On disk that state is
/// indistinguishable from an add in flight in the same window, and a
/// removal that passed it over with a writer alive was measured to delete
/// the checkout beneath the live writer's registration (PR #151, pass 1):
/// the plain funnel refuses it, and the refusal is not relaxed on disk state
/// alone. What relaxes it is a proof about writers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WriterProof {
    /// Nothing: an add of some slot of this root may be in flight. A
    /// registration whose `gitdir` is empty refuses the removal before any
    /// mutation, as [`WorkspaceManager::remove_worktree`](super::WorkspaceManager::remove_worktree) documents.
    Unknown,
    /// No add of this execution root's slots is alive — an add being the
    /// one child that creates a registration, and so the one writer this
    /// proof is about. Terminal finalization holds it: a durable
    /// `run_finished` means the loop passed every add it made, each of them
    /// synchronous, and step (b)'s finalizer holds the run lock and the
    /// run's cleanup lease besides. The kill samplers hold it once their
    /// child is reaped. A resume's reclaims do **not** hold it and keep the
    /// plain funnel's refusal: a conductor killed inside an add leaves a
    /// child the cleanup lease does not cover, which only `update-ref`
    /// children hold (`RESIDUE-UNBINDABLE-TASK-REGISTRATION-HAS-NO-DESIGN-SENTENCE`),
    /// so what a resume finds in the store proves nothing about that child.
    /// Under the proof a registration that names nothing is passed over —
    /// reported on the outcome, never bound by its Git-generated,
    /// collision-suffixed name, never touched — and the contained checkout
    /// and the intent converge.
    NoWriterAlive,
}

/// The funnel primitives, each with the paths it acts through.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Primitive {
    CreateExecutionRoot,
    RemoveExecutionRoot,
    WriteIntent,
    RemoveIntent,
    AddWorktree,
    VerifyWorktree,
    RemoveWorktree,
    CandidateStage,
    CandidateWriteTree,
    ProposalCherryPick,
    RepairMaterialize,
    SnapshotCommitTree,
    CandidateCommitTree,
    CreateRef,
    CompareAndSwapRef,
    DeleteRef,
}

/// A working directory a funnel primitive runs a Git child in after its
/// `Before` hook, and so the repository-discovery paths it acts through that
/// `WorkspaceManager::revalidate_acted_through` does **not** walk.
///
/// **What Git resolves, and what the walk covers.** A Git child discovers its
/// repository from its working directory before it does anything else: it
/// reads `<cwd>/.git` — a directory in the managed base, a `gitdir:` file in a
/// linked worktree's checkout — and reaches `commondir`, `objects`, `refs`,
/// `packed-refs`, `index` and `config` through whatever that names. Not one of
/// those is among the nine roles [`ActedThrough`] lists, so a link planted at
/// one of them at the `Before` hook is followed: measured on git 2.43, with
/// `A/.git` renamed away and `A/.git -> B/.git` planted, `git update-ref` in
/// `A` exits `0`, creates the ref in `B`, and leaves `A` unchanged
/// (`the_ref_funnel_follows_a_git_discovery_link_planted_at_the_before_hook`).
///
/// **The trust boundary these paths sit inside.** They are not walked because
/// every writer that can reach them is one the execution root already trusts,
/// and, save the sandboxed implementer the third bullet names, the redirect
/// gives such a writer nothing it does not already hold:
///
/// * A repository's own hooks cannot plant one. Every command this manager
///   builds runs with `core.hooksPath` at `hooks-none`, an empty directory
///   proven real, link-free and empty adjacent to the spawn
///   (`WorkspaceManager::command`, `WorkspaceManager::revalidate_hooks_path`);
///   measured on git 2.43, a `post-checkout` hook in the repository does not
///   run under it, and a `core.hooksPath` the repository's own config sets is
///   overridden by the command line's.
/// * A repository's own *content* cannot plant one: measured on git 2.43,
///   `git worktree add` of a commit whose tree carries a top-level `.git`
///   symlink fails with `error: invalid path '.git'`, exit `128`, and checks
///   nothing out.
/// * What can plant one is a process already executing inside the execution
///   root as this engine's own user. `design/15` states that boundary for
///   the shipped host runner in terms: adapter deny rules are "defence in
///   depth, not an OS boundary", repository-controlled gates "execute
///   candidate build/test code as the Upstroke user", and untrusted input
///   belongs on "a dedicated OS account or VM". Under the host runner the
///   file tools of an agent with no OS sandbox, and a repository-authored
///   gate command, can already write wherever that user can, so redirecting
///   a funnel's Git child adds no capability to them. That premise does not
///   hold for a sandboxed implementer — Codex under
///   `--sandbox workspace-write`, confined to its workspace and holding that
///   user's authority only through a gate that executes its code. It can
///   still reach the checkout's `.git` pointer: its workspace is the slot
///   checkout, the pointer is a `gitdir:` file at that checkout's root,
///   inside what the sandbox leaves writable, and no measurement shows the
///   sandbox exempting it. What a redirect there gives it is recorded as
///   `PR313-ACCEPTED-RISK-RATIONALE-FALSE-FOR-A-SANDBOXED-IMPLEMENTER`.
/// * Under the container runner the same party is confined to its mounts,
///   and the slot checkout is one of them — read-write for an implementer or
///   a gate. What keeps it from the checkout's `.git` is not
///   `Withheld::AuthoritativeGit`, which names the repository's own Git
///   directories and the request's common git dir but not `<slot>/.git`; it
///   is the mount set itself (`runner::container`'s
///   `ContainerRunner::mounts`). The `.git` position inside the mounted
///   checkout is a mount of its own, overlaid by the role view's gitfile, so
///   Git in the container resolves the projected view and the host's pointer
///   underneath is out of reach. Of the common git dir only `objects` is
///   mounted, read-only: the view's `HEAD`, `config` and `index` are copies
///   written for that container, and `commondir`, `worktrees` and
///   `packed-refs` are not projected at all. No process the engine starts
///   there can reach these paths, so the writers left are the engine user's
///   own processes outside the engine, which the host-runner case covers.
///
/// **What this is not.** Naming these paths does not close them, and it does
/// not narrow the check-to-syscall window the nine walked roles leave either.
/// One change closes both — directory-handle-relative operations (`openat`,
/// `unlinkat` against a descriptor held from the check) — and that is what a
/// writer this boundary does not cover would need.
// `allow` and not `#[expect]`, which §16 otherwise asks for: `dead_code` fires
// for these three on stable and does not fire for two of them on the 1.85 MSRV
// (measured -- `cargo +1.85.0 check --locked --all-targets --all-features`
// reports `this lint expectation is unfulfilled` at the enum and at
// `git_working_dirs`, which CI's `RUSTFLAGS: -D warnings` makes an error on all
// three platforms), so an expectation cannot be fulfilled on both legs and
// `allow` is the only level that says the same thing to each.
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
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GitWorkingDirectory {
    /// The managed base: where `worktree add`, `commit-tree` and `update-ref`
    /// run, and where the manager's reads run. A removal runs no Git child
    /// since #329 removed its `git worktree prune`, and is named here because
    /// it acts through what `<base>/.git` resolves to: the common git dir, from
    /// which it removes its registration and the store it emptied. The execution
    /// root's removal is named here for the same directory, which it syncs at
    /// finalization together with the store.
    ManagedBase,
    /// The slot's checkout: where `add`, `write-tree`, `cherry-pick` and the
    /// per-worktree reads run.
    SlotCheckout,
}

impl Primitive {
    /// The paths of the nine roles this primitive acts through after its
    /// `Before` hook, in the order they are walked. The Git-running primitives
    /// list `HooksPath` even though the Git runner walks it again for every
    /// command ([`WorkspaceManager::revalidate_hooks_path`](super::WorkspaceManager::revalidate_hooks_path)); the runner's
    /// walk is what also covers the reads and the reference transactions.
    pub(crate) fn acted_through(self) -> &'static [ActedThrough] {
        use ActedThrough as A;
        match self {
            Self::CreateExecutionRoot | Self::RemoveExecutionRoot => {
                &[A::ExecutionRoot, A::Scaffolding]
            }
            Self::WriteIntent | Self::RemoveIntent => &[A::IntentsDirectory, A::IntentFile],
            Self::AddWorktree => &[
                A::SlotParent,
                A::SlotCheckoutEntry,
                A::IntentsDirectory,
                A::IntentFile,
                A::HooksPath,
            ],
            Self::VerifyWorktree
            | Self::CandidateStage
            | Self::CandidateWriteTree
            | Self::ProposalCherryPick
            | Self::RepairMaterialize => &[A::SlotCheckoutDirectory, A::HooksPath],
            Self::RemoveWorktree => &[A::SlotCheckoutEntry, A::HooksPath, A::Registration],
            // The commit-tree funnels' one Git child writes an object and
            // touches no path of the execution root but the hooks path, so
            // their set is the ref primitives' set. Until this pull request
            // they had no variant at all, and so no in-funnel walk: the base
            // they run in was proven a real directory before the `Before`
            // hook and never again (`WorkspaceManager::commit_tree`).
            Self::SnapshotCommitTree
            | Self::CandidateCommitTree
            | Self::CreateRef
            | Self::CompareAndSwapRef
            | Self::DeleteRef => &[A::HooksPath],
        }
    }

    /// The working directories this primitive's Git children run in after its
    /// `Before` hook — the other half of the table, whose discovery paths the
    /// walk does not cover and whose boundary [`GitWorkingDirectory`] states.
    ///
    /// Empty for a primitive that neither spawns a Git child inside its funnel
    /// nor acts on what a working directory's `.git` resolves to: the two intent
    /// primitives and the creation of the execution root, whose only Git child
    /// is [`WorkspaceManager::revalidate`](super::WorkspaceManager::revalidate)'s enumeration
    /// *before* the hook. What a primitive does before its `Before` hook is
    /// outside this table, as it is outside [`Self::acted_through`].
    ///
    /// **`pub(super)`**, where [`Self::acted_through`] is `pub(crate)`: this half
    /// is read only by `workspace_manager` and its suite (classified as
    /// `effect_free` in `effects/wrappers.toml` because it is reachable from
    /// the parent module).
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
    pub(super) fn git_working_dirs(self) -> &'static [GitWorkingDirectory] {
        use GitWorkingDirectory as G;
        match self {
            Self::CreateExecutionRoot | Self::WriteIntent | Self::RemoveIntent => &[],
            // `RemoveWorktree` runs no Git child since #329; it keeps the base
            // for the common git dir its registration is removed from, and
            // `RemoveExecutionRoot` names it for the barriers it takes there
            // (see `GitWorkingDirectory::ManagedBase`).
            Self::AddWorktree
            | Self::RemoveWorktree
            | Self::RemoveExecutionRoot
            | Self::SnapshotCommitTree
            | Self::CandidateCommitTree
            | Self::CreateRef
            | Self::CompareAndSwapRef
            | Self::DeleteRef => &[G::ManagedBase],
            Self::VerifyWorktree => &[G::ManagedBase, G::SlotCheckout],
            Self::CandidateStage
            | Self::CandidateWriteTree
            | Self::ProposalCherryPick
            | Self::RepairMaterialize => &[G::SlotCheckout],
        }
    }
}
