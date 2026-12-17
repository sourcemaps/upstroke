//! Run-creation record schemas (`CreatingMarker`, `OwnerRecord`, `CommitRecord`),
//! repository identity (`RepoKey`), and the read-only post-error commit-record
//! stat (`CommitRecordPresence`, `commit_record_after_error`).

// **This child states its own lint level and inherits nothing.** A Rust lint
// level is scoped by the module tree rather than by the file, so an out-of-line
// child of `src/rundir.rs` would otherwise inherit that file's inner
// `#![allow(clippy::disallowed_methods, clippy::disallowed_types)]` silently
// (`PR6-LANEF-004`). Every operation here is pure data, hashing, read-only
// path/metadata inspection (`fs::canonicalize`, `fs::symlink_metadata`), or a
// delegation to `Workspace::open` (which runs read-only `git rev-parse` in
// `src/workspace.rs`), so no governed primitive is reached directly here; all
// three governed lints are forbidden and this module takes no
// `effects/allowlist.toml` row.
#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::UpstrokeError;
use crate::topology::events::RunnerPolicy;
use crate::workspace::Workspace;

use super::COMMIT_RECORD;

/// `<public>/.creating` — what P1 publishes.
///
/// `workspace_candidates.run_creation`: "write `<public>/.creating.tmp` (JSON:
/// run_id, repo_key, private_dir = `<authorized private root>/runs/<run_id>` as
/// a canonical path, incarnation, pid, runner_policy_sha256)". Six fields, and
/// `deny_unknown_fields` because a marker is read back by a census that decides
/// whether a directory may be deleted: a field this build does not understand
/// is a marker this build must not act on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreatingMarker {
    pub run_id: String,
    pub repo_key: String,
    /// `<authorized private root>/runs/<run_id>`, canonical.
    pub private_dir: String,
    pub incarnation: String,
    pub pid: u32,
    pub runner_policy_sha256: String,
}

/// `<private>/owner.json` — what P3b publishes.
///
/// `run_creation`: "(JSON: run_id, repo_key, public_dir as the canonical path
/// of the public run directory, incarnation, runner: the full RunnerPolicy)".
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OwnerRecord {
    pub run_id: String,
    pub repo_key: String,
    /// The canonical path of the public run directory.
    pub public_dir: String,
    pub incarnation: String,
    /// The full policy, not its digest: the marker carries the digest and the
    /// proof compares the two, so a record carrying only the digest could not
    /// be checked against anything.
    pub runner: RunnerPolicy,
}

/// `<private>/committed.json` — what P5b publishes.
///
/// `run_creation`: "{run_id, repo_key, public_dir, incarnation,
/// run_started_sha256 = the digest of the exact run_started line bytes about to
/// be appended}". Its presence is the one deletion boundary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CommitRecord {
    pub run_id: String,
    pub repo_key: String,
    pub public_dir: String,
    pub incarnation: String,
    /// The digest of the exact `run_started` line bytes about to be appended,
    /// in the one spelling [`super::run_started_sha256`] writes and
    /// [`super::is_run_started_sha256`] recognises.
    pub run_started_sha256: String,
}

/// This repository's identity, as the marker and both private records carry it.
///
/// `workspace_candidates.execution_root`: "repo_key v1 = hex16(sha256(
/// 'upstroke-repo-key-v1' NUL canonical common git dir bytes))". `hex16` is read
/// as sixteen hex characters — the first eight bytes of the digest — because
/// the same passage uses the key as a path component of the execution root and
/// a 64-character component is not what "key" describes there.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RepoKey(String);

impl RepoKey {
    /// The v1 key over a canonical common git dir.
    ///
    /// The path's bytes, not its display form: a path is bytes on Unix and
    /// `to_string_lossy` would map two distinguishable repositories onto one
    /// key exactly where a non-UTF-8 path makes the difference matter.
    #[must_use]
    pub fn v1(canonical_common_git_dir: &Path) -> Self {
        let mut hasher = Sha256::new();
        hasher.update(b"upstroke-repo-key-v1");
        hasher.update([0u8]);
        hasher.update(canonical_common_git_dir.as_os_str().as_encoded_bytes());
        let digest = format!("{:x}", hasher.finalize());
        Self(digest[..16].to_owned())
    }

    /// The v1 key for a repository, from the git dir of one of its worktrees.
    ///
    /// A linked worktree's git dir is `<common>/worktrees/<name>` (Git's own
    /// layout), and every worktree of one repository must produce one key —
    /// otherwise a run created in the main checkout and a census run from a
    /// linked one would each call the other foreign. A main worktree's git dir
    /// is already the common one.
    pub fn for_worktree_git_dir(worktree_git_dir: &Path) -> Result<Self, UpstrokeError> {
        Ok(Self::v1(&canonical(common_git_dir(worktree_git_dir))?))
    }

    /// The v1 key for the repository `repo_root` is a worktree of.
    pub fn for_repo(repo_root: &Path) -> Result<Self, UpstrokeError> {
        let workspace = Workspace::open(repo_root)?;
        Self::for_worktree_git_dir(&workspace.worktree_git_dir()?)
    }

    /// The key as it is written into a marker or a record.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Read a key back off disk. No validation: a marker carrying a key this
    /// repository does not have is a mismatch to report, never a parse error.
    #[must_use]
    pub fn from_recorded(recorded: &str) -> Self {
        Self(recorded.to_owned())
    }
}

impl std::fmt::Display for RepoKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// The common git dir behind a worktree git dir.
fn common_git_dir(worktree_git_dir: &Path) -> PathBuf {
    let mut parts = worktree_git_dir.iter().rev();
    let last = parts.next();
    let penultimate = parts.next();
    match (last, penultimate) {
        // `<common>/worktrees/<name>` — two levels up is the common dir.
        (Some(_), Some(dir)) if dir == std::ffi::OsStr::new("worktrees") => worktree_git_dir
            .parent()
            .and_then(Path::parent)
            .map_or_else(|| worktree_git_dir.to_path_buf(), Path::to_path_buf),
        _ => worktree_git_dir.to_path_buf(),
    }
}

fn canonical(path: PathBuf) -> Result<PathBuf, UpstrokeError> {
    fs::canonicalize(&path).map_err(|source| UpstrokeError::Io { path, source })
}

/// Which side of the deletion boundary an errored publication left the run on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommitRecordPresence {
    /// The record is on disk. Nothing deletes either half from here on.
    Present,
    /// It is not. The creator, which holds both locks and knows the run never
    /// committed, may remove both halves.
    Absent,
    /// The filesystem would not say. Not an answer, and treated as `Present`
    /// by every caller, because the cost of being wrong is asymmetric: a
    /// retained husk is reported until an operator prunes it, and a deleted
    /// committed run is gone.
    Unknown(String),
}

impl CommitRecordPresence {
    /// Whether deletion is still permitted. `Unknown` is not.
    #[must_use]
    pub const fn permits_deletion(&self) -> bool {
        matches!(self, Self::Absent)
    }
}

/// The read-only stat after a staging or publication error.
///
/// It **stats**. It does not read the error: `run_creation` distinguishes "a
/// P5b error after which the record is absent" from "a P5b error after which
/// the record is present", and the error is the same value in both cases —
/// the funnel's error-return mode returns `Err` *after* performing the rename.
/// Inferring absence from an error would delete a private half that had
/// already crossed the boundary.
#[must_use]
pub fn commit_record_after_error(private: &Path) -> CommitRecordPresence {
    let path = private.join(COMMIT_RECORD);
    match fs::symlink_metadata(&path) {
        Ok(_) => CommitRecordPresence::Present,
        Err(error) if error.kind() == io::ErrorKind::NotFound => CommitRecordPresence::Absent,
        Err(error) => CommitRecordPresence::Unknown(format!("{}: {error}", path.display())),
    }
}
