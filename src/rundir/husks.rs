//! Husk-removal funnels (`RunDir.RemovePublicHusk`, `RunDir.RemovePrivateHusk`)
//! and directory-listing primitives shared with the ownership proof
//! (`staged_marker_is_a_regular_file`, `read_dir_names`).

// Allowlist placement: the funnel section of `effects/allowlist.toml`, which
// carries this module's review clause. `effect_site_inventory.mechanism` (2).
#![allow(clippy::disallowed_methods)]
#![forbid(clippy::disallowed_types, clippy::disallowed_macros)]

use std::ffi::{OsStr, OsString};
use std::fs;
use std::io;
use std::path::Path;

use crate::error::UpstrokeError;
use crate::topology::effects::{EffectSiteId, RunDirSite};

use super::{
    MARKER, MARKER_STAGED, PrivateHalfProof, RunDirHooks, UnboundShape, funnel,
    remove_file_if_present,
};

/// `RunDir.RemovePublicHusk` — the public half, with the marker last.
///
/// `startup_census`: "then the public directory is removed with the marker
/// last … so a kill mid-census leaves a husk the next census completes".
/// Removing the marker first would leave a marker-less husk carrying content,
/// which the next census retains rather than finishes.
///
/// **It sweeps the directory whole**: it lists the directory and removes what
/// the listing finds. So the census uses it only for a husk that carries a
/// marker, which is removed on that marker's authority. That is the public
/// half after the private half went through the proof token, and, through
/// [`remove_unbound_husk`], a husk whose marker names a private half that is
/// gone ([`UnboundShape::TargetAbsent`]). An unbound husk with no marker is
/// not swept. The census removes it by the shape it planned
/// ([`remove_unbound_husk`]), because a listing taken when the removal runs
/// can find an entry the plan never saw.
///
/// **A listing that fails removes nothing.** Its error is returned as
/// [`UpstrokeError::Io`] for `public` before the first removal: what the
/// directory holds is exactly what the failure leaves unknown, and an empty
/// list in its place would go straight on to the marker
/// (`SWEEP-CLASSIFY-009`).
///
/// # Errors
///
/// The listing's error, or the first removal's.
pub fn remove_public_husk(public: &Path, hooks: &mut dyn RunDirHooks) -> Result<(), UpstrokeError> {
    funnel(
        hooks,
        EffectSiteId::RunDir(RunDirSite::RemovePublicHusk),
        || remove_listed_husk_marker_last(public),
    )
}

/// `RunDir.RemovePublicHusk` for a husk the ownership proof found unbound,
/// removing only what its planned [`UnboundShape`] says is there.
///
/// The shape is what [`super::prove_private_half_ownership`] answered when the
/// census planned this removal. The directory can change after that answer,
/// so the two shapes defined by what the directory holds are removed without
/// listing it again:
///
/// - [`UnboundShape::Bare`]: `fs::remove_dir(public)` and nothing else.
/// - [`UnboundShape::StagedMarkerOnly`]: the staged marker
///   ([`MARKER_STAGED`]) is unlinked only while it is still a regular file,
///   asked again here with `fs::symlink_metadata` and never followed; then
///   `fs::remove_dir(public)` either way.
/// - [`UnboundShape::TargetAbsent`]: exactly [`remove_public_husk`] — the
///   directory is listed and emptied with the published marker last. That
///   shape is decided by the marker's private target, not by what the public
///   directory holds, so there is no list of contents to keep to.
///
/// **Content that arrived after the plan is not removed under the first two
/// shapes, within the two limits below.** `remove_dir` refuses a directory
/// that is not empty, so an entry written after the proof answered (a
/// creator's marker, an event log) turns the removal into an error, and the
/// entry and the directory are left for the next census to classify again.
/// That includes an entry put in the staged marker's place under its name: a
/// directory, a link or anything else that is not a regular file is not
/// unlinked, so it keeps the directory non-empty and both stay
/// (`PR369-STAGED-REPLACEMENT-DELETED`). A regular file put there is
/// indistinguishable from the staged marker and is unlinked as it. Under
/// `StagedMarkerOnly` a staged marker that is still a regular file is already
/// gone when `remove_dir` fails. A staged marker binds nothing, because no
/// private half is created before the marker is published, so the next census
/// classifies the directory by what it holds.
///
/// The two limits:
///
/// - **The type is asked, then the name is unlinked: two calls.** An entry
///   that replaces the regular file between them is unlinked, and nothing
///   here closes that window.
/// - **On Windows a reparse point can answer as a regular file**
///   (`PR369-WINDOWS-REPARSE-AS-STAGED` at `c1931863`). `FileType` counts a reparse
///   point as a link only when its tag is a name surrogate, so one that is
///   not and is not a directory answers `is_file()`, and is unlinked as the
///   staged marker.
///
/// The hook is consulted once per call, `Before` and `After` around the one
/// primitive for the shape, as in [`remove_public_husk`]; the site inventory
/// is frozen, so the shapes share `RunDir.RemovePublicHusk` and add no site.
///
/// # Errors
///
/// [`UpstrokeError::Io`] for `public` when `remove_dir` fails, which
/// includes a directory that is no longer empty; for the staged marker's
/// path when its removal fails for any reason other than `NotFound`; and,
/// under `TargetAbsent`, the errors [`remove_public_husk`] returns. A hook
/// that answers with an error returns that error.
pub fn remove_unbound_husk(
    public: &Path,
    shape: UnboundShape,
    hooks: &mut dyn RunDirHooks,
) -> Result<(), UpstrokeError> {
    funnel(
        hooks,
        EffectSiteId::RunDir(RunDirSite::RemovePublicHusk),
        || match shape {
            UnboundShape::Bare => remove_empty_public_dir(public),
            UnboundShape::StagedMarkerOnly => {
                if staged_marker_is_a_regular_file(public) {
                    remove_file_if_present(&public.join(MARKER_STAGED))?;
                }
                remove_empty_public_dir(public)
            }
            UnboundShape::TargetAbsent => remove_listed_husk_marker_last(public),
        },
    )
}

/// The body of [`remove_public_husk`]: list `public`, remove every entry but
/// the marker, then the marker, then the directory.
fn remove_listed_husk_marker_last(public: &Path) -> Result<(), UpstrokeError> {
    let entries = read_dir_names(public)?;
    for entry in entries {
        if entry == OsStr::new(MARKER) {
            continue;
        }
        let path = public.join(&entry);
        let removed = if path.is_dir() {
            fs::remove_dir_all(&path)
        } else {
            fs::remove_file(&path)
        };
        removed.map_err(|source| UpstrokeError::Io { path, source })?;
    }
    remove_file_if_present(&public.join(MARKER))?;
    remove_empty_public_dir(public)
}

/// Whether `public`'s staged marker ([`MARKER_STAGED`]) is a regular file
/// now: `fs::symlink_metadata` of it succeeds and answers
/// `file_type().is_file()`.
///
/// The name is asked and never followed, so a link of that name (a POSIX
/// symlink, a Windows junction or symbolic link) answers false whatever it
/// reaches, and so do a directory, any other kind of entry, and a stat that
/// fails, `NotFound` included. It is the one question both readers of the
/// staged name ask: the ownership proof's `unbound_shape` plans
/// [`UnboundShape::StagedMarkerOnly`] only when it answers true, and
/// [`remove_unbound_husk`] unlinks the name under that plan only when it
/// answers true again (`PR369-STAGED-REPLACEMENT-DELETED`). It answers for the
/// moment it is asked, and nothing holds the entry still afterwards.
///
/// **Windows is not closed** (`PR369-WINDOWS-REPARSE-AS-STAGED` at `c1931863`).
/// `FileType` counts a reparse point as a link only when its tag is a name
/// surrogate, so a reparse point that is not one and is not a directory answers
/// `is_file()` there, and is taken for the staged marker.
pub(super) fn staged_marker_is_a_regular_file(public: &Path) -> bool {
    fs::symlink_metadata(public.join(MARKER_STAGED)).is_ok_and(|stat| stat.file_type().is_file())
}

/// `fs::remove_dir(public)`, which fails if anything is inside.
fn remove_empty_public_dir(public: &Path) -> Result<(), UpstrokeError> {
    fs::remove_dir(public).map_err(|source| UpstrokeError::Io {
        path: public.to_path_buf(),
        source,
    })
}

/// `RunDir.RemovePrivateHusk` — and the only way to reach it is a token.
///
/// `resource_accounting.completeness_rule`: "a private-half deletion outside
/// the proof-token funnel fails to compile". The token is taken **by value**,
/// so it is spent here and cannot authorise a second deletion, and
/// [`PrivateHalfProof`] has no other constructor, no `Clone`, no `Copy` and no
/// `Default` — see [`super::ownership`].
pub fn remove_private_husk(
    proof: PrivateHalfProof,
    hooks: &mut dyn RunDirHooks,
) -> Result<(), UpstrokeError> {
    funnel(
        hooks,
        EffectSiteId::RunDir(RunDirSite::RemovePrivateHusk),
        || {
            let target = proof.target();
            fs::remove_dir_all(target).map_err(|source| UpstrokeError::Io {
                path: target.to_path_buf(),
                source,
            })
        },
    )
}

/// The names of `dir`'s entries, sorted, each exactly as the directory holds
/// it; a directory that does not exist has none.
///
/// `OsString`s, never lossy strings, because the names are identity:
/// [`remove_public_husk`] joins each one onto the husk to remove it, and both
/// that function and the ownership proof's `unbound_shape` compare them with a
/// marker's name as an `OsStr`. A name that is not valid UTF-8 did not survive
/// the `to_string_lossy` this used to apply: the husk's removal joined a path
/// that does not exist, stopped on its `NotFound`, and left the husk for every
/// later census to report again (`SWEEP-NAMES-005`).
///
/// **A listing that failed is an error, never an empty list**
/// (`SWEEP-CLASSIFY-009`). The ownership proof's `unbound_shape` reads an
/// empty list as a bare directory, and a bare husk is one the census
/// reclaims; [`remove_public_husk`] reads it as nothing to remove before the
/// marker. This used to answer empty when `read_dir` itself failed, and its
/// `.flatten()` dropped every entry whose read failed, so a transient failure
/// (`EMFILE`, say) turned a committed run's public directory -- `events.jsonl`
/// and no marker -- into a bare husk, and the removal of that time, listing it
/// again once the failure had passed, deleted the event log. Only `NotFound`
/// on opening `dir` is the empty answer, because absence is a fact: a
/// directory that is not there holds nothing.
///
/// The removal no longer lists an unbound husk again. The census removes it
/// by the shape it planned ([`remove_unbound_husk`]): a bare husk by one
/// `remove_dir`, which refuses a directory that is not empty, so an entry the
/// plan never saw stays where it is. Only a husk that carries a marker is
/// still listed here and swept whole, on its marker's authority: by
/// [`remove_public_husk`] for both halves under the proof, and by
/// [`remove_unbound_husk`] for [`UnboundShape::TargetAbsent`].
///
/// # Errors
///
/// [`UpstrokeError::Io`] for `dir`, carrying `read_dir`'s error for anything
/// but `NotFound`, or the first error reading an entry.
pub(super) fn read_dir_names(dir: &Path) -> Result<Vec<OsString>, UpstrokeError> {
    let io_error = |source| UpstrokeError::Io {
        path: dir.to_path_buf(),
        source,
    };
    let read = match fs::read_dir(dir) {
        Ok(read) => read,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(io_error(error)),
    };
    collect_entry_names(
        listing_fault::entries(dir, read).map(|entry| entry.map(|entry| entry.file_name())),
    )
    .map_err(io_error)
}

/// The names `entries` yields, sorted, or the first error it yields.
///
/// Split from [`read_dir_names`] so a failure on an entry *after* the
/// directory opened can be witnessed: dropping that entry instead would make
/// a committed run's public directory read as bare (`SWEEP-CLASSIFY-009`).
pub(super) fn collect_entry_names(
    entries: impl IntoIterator<Item = io::Result<OsString>>,
) -> io::Result<Vec<OsString>> {
    let mut names = entries.into_iter().collect::<io::Result<Vec<OsString>>>()?;
    names.sort();
    Ok(names)
}

/// Each entry an opened listing yields, or the error reading it, in the
/// directory's order: [`read_dir_names`]'s one observation of a listing after
/// it opened. Production hands the listing back unchanged.
///
/// A module of its own, twinned by configuration exactly as the ownership
/// proof's `locator_fault` is, so that a test can fail a real directory's
/// listing after it opened, for one path (`SWEEP-CLASSIFY-009`): the test
/// build's twin is this file's last item, so no production item stands below
/// the census boundary. The seam carries the raw entries, not their names, so
/// that [`read_dir_names`] maps entries to names itself and that mapping -- the
/// line a dropping `.flatten()` once stood on -- is compiled, and witnessed,
/// in both builds.
#[cfg(not(test))]
mod listing_fault {
    use super::{Path, fs, io};

    #[inline]
    pub(super) fn entries(
        _dir: &Path,
        read: fs::ReadDir,
    ) -> impl Iterator<Item = io::Result<fs::DirEntry>> {
        read
    }
}

// ===========================================================================
// The test build's listing fault: the test-only tail
// ===========================================================================

/// The test build's twin of the production `listing_fault` above: the same
/// entries, except for exactly the directory an armed [`listing_fault::ListingFault`]
/// names, where the read after the first entry fails with the armed kind in
/// place of whatever the directory holds next, as a `readdir` that fails
/// mid-listing does, and the listing ends there. The last item of this file.
#[cfg(test)]
pub(super) mod listing_fault {
    use std::path::PathBuf;

    use super::{Path, fs, io};

    /// The armed failure's text: what a retained answer's `detail` carries
    /// when it is the filesystem's own error and nothing added to it.
    pub(in crate::rundir) const FAILURE: &str =
        "the listing failed after the directory opened (an armed test fault)";

    /// An armed [`ListingFault`] for exactly `dir` yields its error kind after
    /// the first entry; every other directory lists as production lists it.
    pub(super) fn entries(
        dir: &Path,
        read: fs::ReadDir,
    ) -> impl Iterator<Item = io::Result<fs::DirEntry>> {
        let armed = FAULTS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .find(|(path, _)| path == dir)
            .map(|(_, kind)| *kind);
        let before = if armed.is_some() { 1 } else { usize::MAX };
        read.take(before)
            .chain(armed.map(|kind| Err(io::Error::new(kind, FAILURE))))
    }

    /// The armed faults, keyed by the exact directory path a test's husk
    /// lists, so a fault one test arms reaches no other test's directory.
    static FAULTS: std::sync::Mutex<Vec<(PathBuf, io::ErrorKind)>> =
        std::sync::Mutex::new(Vec::new());

    /// While this guard lives, every listing of `dir` fails after its first
    /// entry with the armed kind; the fault is removed when the guard drops,
    /// on a panicking assertion as on a normal return.
    pub(in crate::rundir) struct ListingFault {
        dir: PathBuf,
    }

    impl ListingFault {
        pub(in crate::rundir) fn arm(dir: &Path, kind: io::ErrorKind) -> Self {
            FAULTS
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push((dir.to_path_buf(), kind));
            Self {
                dir: dir.to_path_buf(),
            }
        }
    }

    impl Drop for ListingFault {
        fn drop(&mut self) {
            FAULTS
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .retain(|(path, _)| path != &self.dir);
        }
    }
}
