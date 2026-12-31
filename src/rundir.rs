//! Run directory layout (DESIGN.md §15) and run discovery.
//!
//! §15 draws the whole run directory under `.upstroke/runs/<run-id>/`. This
//! module splits it in two, and the reason is enforcement rather than tidiness.
//!
//! A reviewer is a read-only agent pointed at the workspace, so every path
//! inside the workspace is reachable — including, before this split, the
//! implementer's own transcript. Invariant 3 says the diff is ground truth and
//! the transcript is not, so a reviewer reading the transcript is judging the
//! wrong evidence. Permission deny rules cannot close that on their own: gates
//! execute repository code the implementer just wrote, and that code reads any
//! workspace path the deny list never sees.
//!
//! So the split follows what each file is *for*. The ops surface — what
//! `status`, `resume`, `answer`, and any future pane read — stays in the repo
//! where §15 documents it and where CI can collect it. The agent-authored text
//! moves to a user-level directory no sandboxed agent has a path into. The
//! `run_started` event records where that directory is, so the record stays
//! self-describing rather than depending on this function's defaults.
// Allowlist placement: the **funnel section** of `effects/allowlist.toml`, which
// carries this module's review clause -- shared private staging/directory
// primitives and `hold_cleanup_lease_for_child` live here (no public function
// returns a writable handle), while the site-taking funnel bodies live in the
// allowlisted child modules (`publication.rs`, `report.rs`, `husks.rs`,
// `answers.rs`, `locks.rs`) and private R28 probes in `cleanup.rs`.
// `decisions.effect_site_inventory.mechanism` (2).
#![allow(clippy::disallowed_methods, clippy::disallowed_types)]
#![cfg_attr(not(test), forbid(clippy::disallowed_macros))]

use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::error::UpstrokeError;
use crate::runner::policy::runner_policy_sha256;
use crate::util::{self, DurabilityLedger, DurableStep};

/// Created beside the repo: the run's own record and the human/UI surface.
///
/// Built from the names in `names.rs`, which the `RunPaths` accessor of each
/// directory returns too, so the array that creates a directory and the
/// accessor that reads it cannot spell it two ways (`SWEEP-NAMES-004`).
const PUBLIC_DIRS: [&str; 3] = [ARTIFACTS_DIR, QUESTIONS_DIR, ANSWERS_DIR];
/// Created outside the workspace: everything an agent wrote or that describes
/// an agent's sandbox. Built from `names.rs` for the reason [`PUBLIC_DIRS`] is.
const PRIVATE_DIRS: [&str; 5] = [
    TRANSCRIPTS_DIR,
    REVIEWS_DIR,
    SETTINGS_DIR,
    GATES_DIR,
    GATE_WORKTREES_DIR,
];

/// Where one run's files live, split by who is allowed to read them.
#[derive(Debug, Clone)]
pub struct RunPaths {
    /// `<repo>/.upstroke/runs/<run-id>` — `events.jsonl`, the frozen plan,
    /// artifacts, questions, answers, the lock. Git-ignored, but present
    /// beside the repository it describes.
    pub public: PathBuf,
    /// `~/.upstroke/runs/<run-id>` — transcripts, review verdicts, gate logs,
    /// and the per-attempt permission settings that define each sandbox.
    pub private: PathBuf,
}

impl RunPaths {
    /// Layout for a fresh run, with the private half in the home folder's `.upstroke`.
    ///
    /// # Errors
    ///
    /// [`UpstrokeError::Refused`] when no home folder is set as an absolute path.
    pub fn new(repo_root: &Path, run_id: &str) -> Result<Self, UpstrokeError> {
        // An unavailable home must not grant authority over a shared fallback.
        let root = util::user_upstroke_dir().ok_or_else(|| UpstrokeError::Refused {
            message: "RunPaths::new needs HOME (on Windows USERPROFILE) to hold an absolute path; \
                      call RunPaths::with_private_root to choose one explicitly"
                .to_owned(),
        })?;
        Ok(Self::with_private_root(repo_root, run_id, &root))
    }

    /// Layout with an explicit private root — how tests stay out of the real
    /// `~/.upstroke`, and how a caller pins the location deliberately.
    pub fn with_private_root(repo_root: &Path, run_id: &str, private_root: &Path) -> Self {
        Self {
            public: public_dir(repo_root, run_id),
            private: private_root.join("runs").join(run_id),
        }
    }

    /// Rebuild from a private directory recorded in `run_started`. Resume and
    /// status use this so they read the run that actually happened rather than
    /// wherever today's defaults would have put it.
    pub fn from_parts(public: PathBuf, private: PathBuf) -> Self {
        Self { public, private }
    }

    /// The append-only source of truth (§15).
    pub fn events(&self) -> PathBuf {
        self.public.join(EVENT_LOG)
    }

    /// The frozen plan this run is executing (§5).
    pub fn plan_json(&self) -> PathBuf {
        self.public.join(PLAN)
    }

    /// A projection of the log for humans and tooling — derived, never read
    /// back as state.
    pub fn report_json(&self) -> PathBuf {
        self.public.join(REPORT)
    }

    /// Held for the lifetime of a run so two engines cannot drive one branch.
    pub fn lock_file(&self) -> PathBuf {
        lock_file(&self.public)
    }

    pub fn questions(&self) -> PathBuf {
        self.public.join(QUESTIONS_DIR)
    }

    /// Where `upstroke answer` drops an answer for the engine to ingest.
    pub fn answers(&self) -> PathBuf {
        self.public.join(ANSWERS_DIR)
    }

    pub fn artifacts(&self) -> PathBuf {
        self.public.join(ARTIFACTS_DIR)
    }

    pub fn transcripts(&self) -> PathBuf {
        self.private.join(TRANSCRIPTS_DIR)
    }

    pub fn reviews(&self) -> PathBuf {
        self.private.join(REVIEWS_DIR)
    }

    pub fn settings(&self) -> PathBuf {
        self.private.join(SETTINGS_DIR)
    }

    pub fn gates(&self) -> PathBuf {
        self.private.join(GATES_DIR)
    }

    /// Durable intents and disposable directories for exact gate/review
    /// worktrees. This lives outside the candidate workspace, so a hard-killed
    /// engine can reclaim Git registrations before a resumed worker runs.
    pub fn gate_worktrees(&self) -> PathBuf {
        self.private.join(GATE_WORKTREES_DIR)
    }
}

/// `~/.upstroke`, or a temp-dir equivalent when no home resolves.
///
/// The fallback is deliberately still outside the workspace. Falling back to
/// the repo would keep runs working on a machine with no `HOME` while silently
/// dropping the isolation this module exists for — a security property that
/// degrades quietly is worse than one that was never claimed.
/// Nothing in Upstroke writes in the fallback: a new run, `upstroke resume` and
/// the library's own defaults are refused when no absolute home folder is set.
pub fn default_private_root() -> PathBuf {
    util::user_upstroke_dir().unwrap_or_else(|| std::env::temp_dir().join("upstroke"))
}

/// `<repo>/.upstroke/runs/<run-id>` — §15's documented location.
pub fn public_dir(repo_root: &Path, run_id: &str) -> PathBuf {
    runs_root(repo_root).join(run_id)
}

pub fn runs_root(repo_root: &Path) -> PathBuf {
    repo_root.join(".upstroke").join("runs")
}

// ===========================================================================
// The funnel
// ===========================================================================

mod hooks;
pub use hooks::{HarnessHooks, NoHooks, RunDirHooks};
use hooks::{apply, funnel};

// ---------------------------------------------------------------------------
// The names on disk
// ---------------------------------------------------------------------------

mod names;
pub use names::{
    ANSWERS_DIR, ARTIFACTS_DIR, COMMIT_RECORD, COMMIT_RECORD_STAGED, EVENT_LOG, GATE_WORKTREES_DIR,
    GATES_DIR, MARKER, MARKER_STAGED, OWNER_RECORD, OWNER_RECORD_STAGED, PLAN, QUESTIONS_DIR,
    REPORT, REPORT_STAGING_PREFIX, REPORT_STAGING_RECORD, REPORT_STAGING_RECORD_STAGED,
    REVIEWS_DIR, SETTINGS_DIR, TRANSCRIPTS_DIR,
};

// ---------------------------------------------------------------------------
// The records
// ---------------------------------------------------------------------------

mod records;
pub use records::{
    CommitRecord, CommitRecordPresence, CreatingMarker, OwnerRecord, RepoKey,
    commit_record_after_error,
};

// ---------------------------------------------------------------------------
// Shared private atomic-publication and directory primitives
// ---------------------------------------------------------------------------

/// Write JSON to `path` and make the bytes durable.
///
/// The staging half of every atomic publication here: `run_creation` says
/// "write `<name>.tmp`, fsync, rename, fsync the directory", and this is the
/// first two steps. `preserve` is what the staged file keeps of the file the
/// publication replaces, when that file's mode is the operator's to keep (the
/// report, see [`write_report`]): on Unix the file is created at the
/// preserved mode **less its group bits**, given the file's group before its
/// first byte where the process may ([`keep_group`]), and widened to the
/// preserved mode after ([`settle_mode`]); `None` leaves the mode the create
/// gave it. Until PR10's round 5 the mode was applied by a `set_permissions`
/// after the write, which left the bytes readable at the umask's mode until
/// then — by whoever opened the file in between, and for good after a death
/// in between (the round-5 regression lens, P2). The ledger's
/// [`DurableStep::Staged`] entry is taken from the file's own metadata the
/// moment it exists — before the group, before [`settle_mode`] and before
/// the first byte — and carries the creation mode and the real length, zero,
/// so a test holds the mode from creation rather than reading the source
/// order (until PR10's round 6 it was taken after `settle_mode` could chmod,
/// with a literal zero for the length: the round-6 fix-check and regression
/// lenses); the [`DurableStep::GroupGiven`] entry is taken at the group
/// transition, bracketing it ([`give_group`]).
fn stage_json<T: Serialize>(
    path: &Path,
    value: &T,
    ledger: &DurabilityLedger,
    preserve: Option<Preserved>,
) -> Result<(), UpstrokeError> {
    let mut json = serde_json::to_string_pretty(value).map_err(|error| UpstrokeError::Parse {
        message: format!("serializing {}: {error}", path.display()),
    })?;
    json.push('\n');
    let io = |source| UpstrokeError::Io {
        path: path.to_path_buf(),
        source,
    };
    let mut file = create_staged(path, preserve.as_ref()).map_err(io)?;
    let created = file.metadata().map_err(io)?;
    ledger.record(DurableStep::Staged, path, created.len());
    let preserve = keep_group(&file, &created, preserve, path, ledger).map_err(io)?;
    let after_write = settle_mode(&file, preserve).map_err(io)?;
    file.write_all(json.as_bytes()).map_err(io)?;
    if let Some(permissions) = after_write {
        file.set_permissions(permissions).map_err(io)?;
    }
    sync_file_recorded(&file, path, ledger)
}

/// What a rewritten file keeps of the file it replaces.
///
/// `fs::write` kept the inode, and with it everything the operator had set
/// on the file; the staged publication makes a fresh inode, so what is kept
/// is what this carries: the mode, and on Unix the group. The owner is not
/// carried — `chown` to another user is the superuser's, and the writer is
/// the owner of what it wrote — and on Windows an access-control list is
/// not carried either: the staged file takes the entries its directory
/// hands a new file, and an entry the operator placed on the report itself
/// is not copied (a `Permissions` there is the read-only bit alone).
struct Preserved {
    permissions: fs::Permissions,
    /// The group the existing file belongs to, given to the staged file
    /// before its first byte where the process may ([`keep_group`]).
    #[cfg(unix)]
    gid: u32,
}

impl Preserved {
    fn of(existing: &fs::Metadata) -> Self {
        Self {
            permissions: existing.permissions(),
            #[cfg(unix)]
            gid: {
                use std::os::unix::fs::MetadataExt as _;
                existing.gid()
            },
        }
    }

    /// The mode the staged file is created at: the preserved mode without
    /// its group bits, since the group has yet to be given, so that no
    /// instant exists at which the empty file is open to the writer's own
    /// group — a reader admitted at that instant would keep its descriptor
    /// through the write that follows. [`keep_group`] gives the group and
    /// [`settle_mode`] then widens to the preserved mode. Unix only: the
    /// other platforms' `Permissions` is the read-only bit, set after the
    /// write, and [`create_staged`] does not consult this there.
    #[cfg(unix)]
    fn creation_permissions(&self) -> fs::Permissions {
        use std::os::unix::fs::PermissionsExt as _;
        fs::Permissions::from_mode(self.permissions.mode() & 0o7707)
    }
}

/// Give the empty staged file the group the file it replaces belongs to,
/// before any byte reaches it, and hand back the permissions the write
/// then settles to.
///
/// The schema-3 `fs::write` kept the group because it kept the inode, and
/// an operator who had given `report.json` a group and a group-readable
/// mode had it replaced, since PR10's round 3, by a file in the writer's
/// primary group (the round-7 regression lens, P2): the intended readers
/// lost access and the writer's own group gained it. `fchown` gives the
/// staged file the existing group where the process may — the owner of the
/// file, for a group it is a member of. Where it may not (`EPERM`: a group
/// the operator chose that this process is not in, which no writer outside
/// the group could ever create a file in) the publication proceeds at the
/// writer's own group **with the preserved mode's group bits withheld**: the
/// operator's readers cannot be kept, and the alternative — the mode's
/// group bits handed to a group the operator did not name — would admit
/// readers nobody chose, so the file is published readable by its owner and
/// by whoever the other bits admit, and by no group (`0600` for a `0640`
/// report). Every other error is the caller's. The transition itself is
/// [`give_group`], which reads the mode off the descriptor in the statement
/// before the `fchown` and in the statement after it, and records both.
#[cfg(unix)]
fn keep_group(
    file: &File,
    created: &fs::Metadata,
    preserve: Option<Preserved>,
    path: &Path,
    ledger: &DurabilityLedger,
) -> std::io::Result<Option<fs::Permissions>> {
    use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};
    let Some(kept) = preserve else {
        return Ok(None);
    };
    if created.gid() == kept.gid {
        return Ok(Some(kept.permissions));
    }
    match give_group(file, path, kept.gid, ledger) {
        Ok(()) => Ok(Some(kept.permissions)),
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => Ok(Some(
            fs::Permissions::from_mode(kept.permissions.mode() & 0o7707),
        )),
        Err(error) => Err(error),
    }
}

/// Give `file` the group `gid`, and record — as the ledger's
/// [`DurableStep::GroupGiven`] entry for `path` — the mode the file carried
/// at the instant before the `fchown` and the mode it carried at the instant
/// after it, each read by `fstat` on the descriptor itself, in the statement
/// immediately before the call and the statement immediately after it.
///
/// The property a test holds is that the group bits stay withheld until the
/// group is the operator's. Until PR10's round 8 the test read the creation
/// and the publication and nothing between; round 8 recorded the mode by a
/// `stat` of the path in the statement before the `fchown`, which a `chmod`
/// inserted *after* the record and before the syscall still slipped past
/// (the round-8 and round-9 fix-check lenses, P1). Two observations that
/// bracket the syscall leave that insertion nowhere to go: a widening before
/// the first `fstat` is in the first record, a widening between the two is
/// in the second, and the group bits the publication means to grant arrive
/// only afterwards, in [`settle_mode`]. What the record does not show is the
/// syscall's own duration — nothing a program observes can — and the test's
/// doc says so.
#[cfg(unix)]
fn give_group(
    file: &File,
    path: &Path,
    gid: u32,
    ledger: &DurabilityLedger,
) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt as _;
    let before = file.metadata()?.permissions().mode() & 0o7777;
    let given = std::os::unix::fs::fchown(file, None, Some(gid));
    let after = file.metadata()?.permissions().mode() & 0o7777;
    ledger.record_transition(DurableStep::GroupGiven, path, Some(before), Some(after));
    given
}

#[cfg(not(unix))]
fn keep_group(
    _file: &File,
    _created: &fs::Metadata,
    preserve: Option<Preserved>,
    _path: &Path,
    _ledger: &DurabilityLedger,
) -> std::io::Result<Option<fs::Permissions>> {
    Ok(preserve.map(|kept| kept.permissions))
}

/// Open the staged file, empty, at the mode it will carry its bytes at — a
/// file of this writer's own making.
///
/// `create_new`, and nothing at the name is ever cleared first: the report is
/// staged inside a directory this write has just made for itself, exclusively
/// ([`REPORT_STAGING_PREFIX`], [`write_report`]), the staging record is
/// staged into the run's own private half (`report::begin_report_staging`),
/// and the three run-creation records are staged into a directory the same
/// process created moments before, under the creation's lock, so a file
/// already at any of these names is not this writer's and `create_new`'s
/// `AlreadyExists` is the right answer — a name that is somebody else's (a
/// hard link to an operator's file, a symlink, a directory, an operator's
/// draft) is never truncated, written through or removed. Until PR10's round 6
/// the path was opened `create(true).truncate(true)`, which truncated an alias
/// and filled the operator's file with report bytes, on the schema-3 path too
/// (the round-6 regression lens, P2-1); until round 8 a single-link regular
/// file at the fixed name `report.json.tmp` was removed as the writer's own,
/// in round 8 a file wearing the shape `report.json.<ulid>.tmp` was, and in
/// round 9 a directory standing at the fixed `.report-staging` was, which
/// `standards/08` forbids each way (the round-8, round-9 and round-10
/// regression lenses, P2). On Unix the preserved mode — less its group bits,
/// until [`keep_group`] has given the file its group
/// ([`Preserved::creation_permissions`]) — is the `open`'s own creation
/// mode (`OpenOptions::mode`), so no instant exists at which the file is
/// wider than the file it replaces; the umask still narrows it, which
/// [`settle_mode`] corrects before the first byte. Elsewhere a `Permissions`
/// is the read-only bit, which is set after the write as it always was.
fn create_staged(path: &Path, preserve: Option<&Preserved>) -> std::io::Result<File> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    if let Some(kept) = preserve {
        use std::os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _};
        options.mode(kept.creation_permissions().mode() & 0o7777);
    }
    #[cfg(not(unix))]
    let _ = preserve;
    options.open(path)
}

/// Give the empty staged file its preserved mode before any byte reaches it,
/// and hand back what is left to apply after the write.
///
/// On Unix that is nothing: the creation mode, which the umask may have
/// narrowed and which withheld the group bits until [`keep_group`] gave the
/// file its group, is widened to the preserved mode here — before the first
/// byte, and after the ledger has recorded the creation mode — and the
/// answer is `None`. On the other platforms the read-only bit is the whole
/// `Permissions`, no umask reads it, and it is set after the write as before,
/// so `preserve` is handed back for [`stage_json`] to apply then.
fn settle_mode(
    file: &File,
    preserve: Option<fs::Permissions>,
) -> std::io::Result<Option<fs::Permissions>> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        if let Some(permissions) = preserve {
            let created = file.metadata()?.permissions().mode() & 0o7777;
            if created != permissions.mode() & 0o7777 {
                file.set_permissions(permissions)?;
            }
        }
        Ok(None)
    }
    #[cfg(not(unix))]
    {
        let _ = file;
        Ok(preserve)
    }
}

/// fsync `file` and record what was made durable, in one call.
///
/// Fused for the reason `events::log::sync_log_file` gives: with the sync and
/// its ledger entry written as two statements, a mutation can be placed between
/// them. It does not close the residual boundary — deleting the `sync_all` line
/// *inside here* leaves the record and is undetectable on a machine that does
/// not lose power — and nothing here claims it does. What it does close is the
/// mutation the catalogue actually names: removing the durability step from a
/// publication sequence, which now removes its evidence too.
fn sync_file_recorded(
    file: &File,
    path: &Path,
    ledger: &DurabilityLedger,
) -> Result<(), UpstrokeError> {
    let io = |source| UpstrokeError::Io {
        path: path.to_path_buf(),
        source,
    };
    let outcome = util::fsync_file_at(file, path);
    let len = file.metadata().map(|meta| meta.len()).unwrap_or(0);
    ledger.record(DurableStep::SyncedFile, path, len);
    outcome.map_err(io)
}

/// Rename the staged file onto its published name and make the directory entry
/// durable.
fn publish(
    staged: &Path,
    published: &Path,
    ledger: &DurabilityLedger,
) -> Result<(), UpstrokeError> {
    fs::rename(staged, published).map_err(|source| UpstrokeError::Io {
        path: published.to_path_buf(),
        source,
    })?;
    ledger.record(
        DurableStep::Renamed,
        published,
        fs::metadata(published).map(|meta| meta.len()).unwrap_or(0),
    );
    match published.parent() {
        Some(dir) => sync_dir(dir, ledger),
        None => Ok(()),
    }
}

/// fsync a directory, on every platform (`PR5-CONF-013`).
///
/// This was Unix-only, with a comment saying Windows had no directory handle a
/// program could `FlushFileBuffers` "without `FILE_FLAG_BACKUP_SEMANTICS` and a
/// raw handle". That is the *recipe*, not an obstacle, and `run_creation`'s
/// "fsync the directory" carries no platform exception — so
/// [`crate::util::fsync_dir`] performs it and this function stays what it always
/// was: the site's ledger entry beside the barrier.
fn sync_dir(dir: &Path, ledger: &DurabilityLedger) -> Result<(), UpstrokeError> {
    util::fsync_dir(dir).map_err(|source| UpstrokeError::Io {
        path: dir.to_path_buf(),
        source,
    })?;
    ledger.record(DurableStep::SyncedDirectory, dir, 0);
    Ok(())
}

/// Create a directory and everything above it.
fn create_dir(dir: &Path) -> Result<(), UpstrokeError> {
    fs::create_dir_all(dir).map_err(|source| UpstrokeError::Io {
        path: dir.to_path_buf(),
        source,
    })
}

fn remove_file_if_present(path: &Path) -> Result<(), UpstrokeError> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(source) if source.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(source) => Err(UpstrokeError::Io {
            path: path.to_path_buf(),
            source,
        }),
    }
}

/// `component` itself, when [`util::filename_component`] would return it
/// unchanged. A name accepted here is a single path component, so joining it
/// to a directory cannot leave that directory. A name `filename_component`
/// would change is refused rather than rewritten, because two different names
/// could otherwise become one file.
fn checked_component(component: &str) -> Result<&str, UpstrokeError> {
    if util::filename_component(component) == component {
        Ok(component)
    } else {
        Err(UpstrokeError::Refused {
            message: format!(
                "refusing the file name {component:?}: a name is 1 to 64 characters, each an \
                 ASCII letter, a digit, a dot, a hyphen or an underscore, and not only dots \
                 and hyphens"
            ),
        })
    }
}

// ---------------------------------------------------------------------------
// The run-directory, report, husk, and answer funnels
// ---------------------------------------------------------------------------

mod publication;
pub use publication::{
    create_private_dir, create_private_skeleton, create_public_dir, publish_commit_record,
    publish_marker, publish_owner_record, remove_marker, stage_commit_record, stage_marker,
    stage_owner_record, write_plan, write_question_payload,
};

mod report;
pub use report::{
    recorded_report_staging, report_staging_leftovers, report_staging_record, sync_report_dir,
    unrecorded_report_staging, write_report,
};

mod husks;
use husks::{read_dir_names, staged_marker_is_a_regular_file};
pub use husks::{remove_private_husk, remove_public_husk, remove_unbound_husk};

mod answers;
pub use answers::{StagedAnswer, ingest_answer, publish_answer, stage_answer};

// ===========================================================================
// Classification
// ===========================================================================

mod classify;
pub use classify::{RunDirClass, classify_run_dir, is_run_started_sha256, run_started_sha256};

// ===========================================================================
// The private half's ownership
// ===========================================================================

mod retention;
pub use retention::{OwnerField, PrivateHalfOwnership, RetainReason, UnboundShape};

mod ownership;
pub use ownership::{PrivateHalfProof, prove_private_half_ownership};

// ---------------------------------------------------------------------------
// Discovery
// ---------------------------------------------------------------------------

mod discovery;
pub use discovery::{
    FoundQuestion, HuskDisposition, HuskReport, Reclaimable, find_question, husk_report,
    latest_run, list_husks, list_runs, resolve_run_id, run_dir_names,
};

// ===========================================================================
// Locks and R28 cleanup leases
// ===========================================================================

mod locks;
pub(crate) use locks::worktree_lock_file;
pub use locks::{RunLock, WorktreeLock, is_running, lock_file, observe_cleanup_hold};

mod cleanup;
pub(crate) use cleanup::CleanupScope;
#[cfg(unix)]
use cleanup::cleanup_lock_file;
#[cfg(unix)]
pub(crate) use cleanup::enter_carried_cleanup_scope;

#[cfg(unix)]
pub(crate) fn active_cleanup_lease_paths() -> Vec<PathBuf> {
    cleanup::active_paths()
}

/// Make the child a `Command` will spawn hold the run's cleanup lease (R28) for
/// as long as it lives, and return the descriptor this process keeps until the
/// child has been spawned.
///
/// The lease is the shared `flock` every surviving Unix cleanup reaper holds,
/// and `RunLock::acquire` probes its exclusive side and refuses the run while
/// anyone holds it. A Git child that writes a ref holds it the same way, so a
/// coordinator killed mid-write leaves a child whose liveness the next resume
/// sees as a kernel fact -- not a guess from a clock or a process table -- and
/// a lock file that child leaves is reclaimable only once the kernel has
/// released the lease: `WorkspaceManager::reclaim_own_ref_lock`, fact 1.
///
/// **Shared, and blocking.** Shared because several holders may be alive at
/// once, reapers and this child, and a shared take never conflicts with
/// another shared hold. Blocking because the only exclusive takers are the two
/// momentary probes of this module, `cleanup::take` and `cleanup::is_held`,
/// each of which unlocks in the statement after it locks: a non-blocking take
/// racing one of them would refuse a ref write over a hold that is already
/// gone. `EINTR` is retried.
///
/// **Inherited by this child across its `exec`, and by every other fork of
/// this process until its own.** `File::open` sets `CLOEXEC`; the `pre_exec`
/// clears it in the child between `fork` and `exec`, so this child keeps the
/// descriptor past `exec` and nothing else does. A `fork` copies the whole
/// descriptor table, though, so every child any thread of this process forks
/// while the descriptor is open holds a copy, and the shared lease with it,
/// until that child's `exec` closes it or the child closes it itself: a
/// spawn's fork-to-exec window, or the Unix reaper's `close_inherited_fds`
/// (the reaper's own hold on the same file is shared already). Such a copy is
/// a hold the exclusive probes see for as long as it lasts, in the next
/// coordinator as in this process; the recovery tests, which resume in the
/// process that drove the run, wait for this process's own copies to be
/// released before a later resume (`engine::topology::recover::tests`).
///
/// # Errors
///
/// An I/O error naming the lease file. `RunLock::acquire` created it, in a run
/// directory that exists for every run a coordinator holds.
#[cfg(unix)]
pub(crate) fn hold_cleanup_lease_for_child(
    command: &mut std::process::Command,
    public: &Path,
) -> Result<Option<File>, UpstrokeError> {
    use std::os::fd::AsRawFd as _;
    use std::os::unix::process::CommandExt as _;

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
    loop {
        // SAFETY: `file` owns a live descriptor, and `flock` takes an integer
        // and a flag and reads nothing through a pointer.
        if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_SH) } == 0 {
            break;
        }
        let source = io::Error::last_os_error();
        if source.kind() != io::ErrorKind::Interrupted {
            return Err(UpstrokeError::Io { path, source });
        }
    }
    let fd = file.as_raw_fd();
    // SAFETY: the closure runs in the child between `fork` and `exec` and calls
    // only `fcntl`, which is async-signal-safe, on the descriptor the child
    // inherited from this process's open `file`; it allocates nothing and
    // touches no state of this process.
    unsafe {
        command.pre_exec(move || {
            if libc::fcntl(fd, libc::F_SETFD, 0) == -1 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    Ok(Some(file))
}

/// On Windows the coordinator's ambient kill-on-close Job Object ends every
/// child with the coordinator (INV-18), so a child cannot outlive the process
/// whose death a resume follows, and no lease is needed to say so.
#[cfg(not(unix))]
pub(crate) fn hold_cleanup_lease_for_child(
    _command: &mut std::process::Command,
    _public: &Path,
) -> Result<Option<File>, UpstrokeError> {
    Ok(None)
}

// ===========================================================================
// The test build's scratch trees
// ===========================================================================

#[cfg(test)]
pub(crate) mod scratch_tree;

/// The ownership proof's locator-observation fault, for the census and public
/// composition guards outside `rundir` (`PR12-INV9-UNREADABLE-PRIVATE-LOCATOR`).
/// Test builds only, after the census boundary above.
#[cfg(test)]
pub(crate) use ownership::locator_fault::LocatorMetadataFault;

/// What a report writer that died between its stage and its rename leaves,
/// planted through the writer's own record-then-create helper — never by
/// hand, since a directory planted by hand carries no record and is not the
/// protocol's. Test builds only, after the census boundary above.
#[cfg(test)]
pub(crate) use report::test_helpers::plant_report_staging_of_a_dead_writer;

#[cfg(test)]
use crate::topology::effects::{
    AnswerSite, EffectSiteId, HookHarness, HookPhase, Injection, LockSite, RunDirSite,
};
#[cfg(test)]
use crate::topology::events::RunnerPolicy;
#[cfg(test)]
use crate::workspace::Workspace;
#[cfg(test)]
use husks::{collect_entry_names, listing_fault};
#[cfg(test)]
use locks::Holder;
#[cfg(all(test, unix))]
use locks::{imp, release_claim_after_file};
#[cfg(test)]
use sha2::{Digest, Sha256};
#[cfg(test)]
use std::ffi::OsString;
#[cfg(test)]
use std::sync::{Arc, Mutex};

#[cfg(test)]
mod tests;
