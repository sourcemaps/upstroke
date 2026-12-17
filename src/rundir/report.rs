//! Report publication funnels (`RunDir.WriteReport` / `Report.Write`:
//! `write_report`, `sync_report_dir`) and the recorded staging-directory
//! protocol (`report_staging_record`, `recorded_report_staging`,
//! `report_staging_leftovers`, `unrecorded_report_staging`).

// Allowlist placement: the funnel section of `effects/allowlist.toml`, which
// carries this module's review clause. `effect_site_inventory.mechanism` (2).
#![allow(clippy::disallowed_methods)]
#![forbid(clippy::disallowed_types, clippy::disallowed_macros)]

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::UpstrokeError;
use crate::topology::effects::{EffectSiteId, HookPhase, ReportSite, RunDirSite};
use crate::util::{self, DurabilityLedger, DurableStep};

use super::{
    Preserved, REPORT, REPORT_STAGING_PREFIX, REPORT_STAGING_RECORD, REPORT_STAGING_RECORD_STAGED,
    RunDirHooks, apply, publish, remove_file_if_present, stage_json, sync_dir,
};

/// [`publish`] for the report, whose staged file lives in a directory of the
/// write's own: the rename up onto the published name, then the staging
/// directory — empty now — removed, then the one directory barrier that makes
/// both public changes durable, and only then the record that named the
/// directory. The record outlives the deletion it names: a barrier refused
/// after the rename (the fresh-branch tests' shape: the report visible under
/// its name and not yet durable) leaves the record naming a directory that is
/// gone, which a loss may restore and which the next write reclaims by that
/// record ([`reclaim_report_staging`]); until the fix of
/// `PR10-RECLAIM-RECORD-DROPPED-BEFORE-DURABLE-DELETION` the record went before
/// the barrier, and a loss after a refused barrier restored a staging
/// directory no record named. The record's removal is not synced on its own: a
/// record the disk restores names a directory whose deletion is durable, which
/// the next write removes on its own.
fn publish_report(
    staged: &Path,
    published: &Path,
    staging: &Path,
    record: &Path,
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
    fs::remove_dir(staging).map_err(|source| UpstrokeError::Io {
        path: staging.to_path_buf(),
        source,
    })?;
    if let Some(dir) = published.parent() {
        sync_dir(dir, ledger)?;
    }
    fs::remove_file(record).map_err(|source| UpstrokeError::Io {
        path: record.to_path_buf(),
        source,
    })
}

/// [`sync_dir`] taken to make one entry's removal durable, with that entry
/// observed: whether `entry` is present is read by `symlink_metadata` in the
/// statement immediately before the barrier and carried on the ledger's
/// [`DurableStep::SyncedDirectory`] record as the entry observed
/// ([`util::EntryObserved`]), as `workspace_manager::sync_checkout_removed`
/// carries the checkout's. A record carrying the entry observed absent is the
/// proof that the barrier followed the removal; a record of the directory
/// alone is written just the same by a barrier taken before it (Gate 5's
/// review round 3, on the power-loss witness of
/// `PR10-RECLAIM-RECORD-DROPPED-BEFORE-DURABLE-DELETION`). As with
/// [`sync_dir`], the record is written once the barrier has returned, so a
/// record is a barrier that held.
///
/// # Errors
///
/// An I/O error reading `entry` other than its absence, or the barrier's I/O
/// error naming the directory.
fn sync_dir_observing(
    dir: &Path,
    entry: &Path,
    ledger: &DurabilityLedger,
) -> Result<(), UpstrokeError> {
    let present = match fs::symlink_metadata(entry) {
        Ok(_) => true,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
        Err(source) => {
            return Err(UpstrokeError::Io {
                path: entry.to_path_buf(),
                source,
            });
        }
    };
    util::fsync_dir(dir).map_err(|source| UpstrokeError::Io {
        path: dir.to_path_buf(),
        source,
    })?;
    ledger.record_entry(
        DurableStep::SyncedDirectory,
        dir,
        util::EntryObserved {
            path: entry.to_path_buf(),
            present,
        },
    );
    Ok(())
}

/// `RunDir.WriteReport` — the derived projection, never read back as state.
///
/// Published the way every other record of the run directory is: staged as
/// `report.json` inside a directory this write makes for itself under a name
/// unique to the write (`<public>/.report-staging-<ulid>/`,
/// [`REPORT_STAGING_PREFIX`], created exclusively), synced, renamed up onto
/// `report.json`, the emptied staging directory removed, the run directory
/// synced ([`publish_report`]). DESIGN.md §26 lets the refs a finalization
/// prunes go only "after the report is durable", and a resume that finds the
/// report current prunes without writing it again — so a report present under
/// its name has to hold durable bytes by construction, which the rename after
/// the sync gives it: a rename that survives a power loss was made after its
/// file's bytes were, and one that does not survive leaves no report, which
/// the next finalization regenerates. The *name* is durable only once the
/// directory's barrier has completed, which is why a finalization that finds
/// the report current still takes [`sync_report_dir`] before it prunes.
/// Written with a plain `std::fs::write` until PR10's round 3, which synced
/// nothing (the crash lens, P2).
///
/// The v0.1 coordinator publishes through here too (`drain_and_report`,
/// schema 3): the bytes are the ones `fs::write` wrote; the mode is the
/// existing report's, and so is its group where the process may give it —
/// the staged file is created at the preserved mode less its group bits,
/// given the group before its first byte, and widened to the preserved mode
/// then ([`Preserved`], [`super::keep_group`]); where the process is not in
/// that group (`EPERM`) the report is published at the writer's group with the
/// group bits withheld, `0600` for a `0640` report — since `fs::write`
/// truncated in place and kept mode, group and every other property of the
/// inode, while a fresh file takes the umask's mode and the writer's group
/// (the round-4 regression lens, P2-1, and the round-7 one, P2;
/// `the_payload_writers_keep_their_exact_legacy_bytes` holds the bytes and
/// the mode, `rewriting_report_preserves_its_group` the group and the
/// creation without group bits). What the inode carried beyond mode and
/// group — a POSIX ACL — is not carried (`PR10-LEGACY-REPORT-REWRITE-DROPS-ITS-POSIX-ACL`).
///
/// **Which staging directory is this run's is proven by a record, never read
/// off a name** (`standards/08`; the round-10 lenses, P2, after rounds 8 and 9
/// had removed by the shape of a name and then by a fixed name's type). Before
/// the directory is made, the write records its name durably in the run's
/// private half — `<private>/report-staging.json`
/// ([`REPORT_STAGING_RECORD`]; staged, synced, renamed, the private directory
/// synced, [`begin_report_staging`]) — and the ledger's entry for the
/// directory's creation carries, read in the statement immediately before
/// `create_dir`, whether that record stood. What a writer that died between
/// its stage and its rename leaves is the record and the directory it names,
/// with the staged file inside, and the next write — here, and on the fresh
/// branch of a terminal finalization ([`sync_report_dir`]) — removes the
/// directory the record names as the run's own tree, by the record, and, once
/// the public directory's barrier has made that removal durable, the record
/// ([`reclaim_report_staging`]); a record naming a directory that is gone is
/// itself removed, after the same barrier. `remove_dir_all` on that directory is a
/// deletion the record authorises, the way the private half's token
/// authorises the private half's: the record is the run's own writing in the
/// run's own tree, made before the name existed. A directory of the staging
/// shape that no record names — an operator's, or a writer's from before the
/// record existed — is not the protocol's: it is left as found, named in
/// what this function returns so the caller can say so, never removed and
/// never adopted, and the write proceeds under its own fresh name. Nothing at
/// any other name under the run directory is opened, removed or reasoned
/// about: an operator's draft at `report.json.tmp`, at
/// `report.json.ZZZZZZZZZZZZZZZZZZZZZZZZZZ.tmp`, at a name the ULID producer
/// could have emitted, or a whole `.report-staging/` of the operator's,
/// survives the write byte for byte.
///
/// # Errors
///
/// An injected error at either phase of either site; the record's or the
/// staged file's I/O errors; a record in the private half that does not parse
/// or names something that is not a staging directory's name (the run's own
/// record, corrupted: the write refuses rather than guess).
///
/// # Returns
///
/// The staging-shaped entries under `public` that no record of this run's
/// names, passed over and left as found — empty in the ordinary case.
pub fn write_report<T: Serialize>(
    public: &Path,
    private: &Path,
    report: &T,
    hooks: &mut dyn RunDirHooks,
) -> Result<Vec<PathBuf>, UpstrokeError> {
    let run_dir = EffectSiteId::RunDir(RunDirSite::WriteReport);
    let report_site = EffectSiteId::Report(ReportSite::Write);
    let ledger = hooks.durability_ledger();
    apply(
        hooks.hook(run_dir, HookPhase::Before),
        run_dir,
        HookPhase::Before,
    )?;
    apply(
        hooks.hook(report_site, HookPhase::Before),
        report_site,
        HookPhase::Before,
    )?;
    let published = public.join(REPORT);
    let preserved = match fs::metadata(&published) {
        Ok(existing) => Some(Preserved::of(&existing)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(source) => {
            return Err(UpstrokeError::Io {
                path: published,
                source,
            });
        }
    };
    let passed_over = reclaim_report_staging(public, private, &ledger)?;
    let staging = begin_report_staging(public, private, &ledger)?;
    let staged = staging.join(REPORT);
    stage_json(&staged, report, &ledger, preserved)?;
    publish_report(
        &staged,
        &published,
        &staging,
        &report_staging_record(private),
        &ledger,
    )?;
    apply(
        hooks.hook(report_site, HookPhase::After),
        report_site,
        HookPhase::After,
    )?;
    apply(
        hooks.hook(run_dir, HookPhase::After),
        run_dir,
        HookPhase::After,
    )?;
    Ok(passed_over)
}

/// The directory barrier of `Report.Write`, on its own.
///
/// For the finalization that finds `report.json` current and writes nothing:
/// the rename that put the report under its name was made after its bytes
/// were synced, so the bytes are durable, but the *name* is durable only once
/// the directory's barrier completed — and a resume that finds the report
/// runs after a first finalization that may have died, or failed, between the
/// rename and that barrier. DESIGN.md §26 prunes only after a durable report,
/// so the fresh branch takes this before its first pruning effect (the
/// round-4 crash lens, P2). Through the report's own two sites, exactly as
/// [`write_report`] is — `RunDir.WriteReport` and then `Report.Write` around
/// the barrier, which is the funnel's whole primitive on this branch — so a
/// fault matrix can select the coordinate on a restart and the typed
/// inventory accounts for every external effect a finalization makes; until
/// PR10's round 5 it took the hooks for their ledger alone and reached no
/// site (the round-5 contract lens, F1). The hooks' [`DurabilityLedger`]
/// records the directory synced, as before.
///
/// What a dead report writer left is reclaimed here as in [`write_report`]
/// ([`reclaim_report_staging`]): the directory the record in `private` names,
/// the public directory's barrier that makes its removal durable, and only
/// then the record — all before this branch's own barrier. A staging-shaped
/// directory no record names is left as found and returned, as there.
///
/// # Errors
///
/// An injected error at either phase of either site, the reclaim's error, or
/// the barrier's I/O error naming the directory.
///
/// # Returns
///
/// The staging-shaped entries under `public` that no record of this run's
/// names, passed over and left as found.
pub fn sync_report_dir(
    public: &Path,
    private: &Path,
    hooks: &mut dyn RunDirHooks,
) -> Result<Vec<PathBuf>, UpstrokeError> {
    let run_dir = EffectSiteId::RunDir(RunDirSite::WriteReport);
    let report_site = EffectSiteId::Report(ReportSite::Write);
    let ledger = hooks.durability_ledger();
    apply(
        hooks.hook(run_dir, HookPhase::Before),
        run_dir,
        HookPhase::Before,
    )?;
    apply(
        hooks.hook(report_site, HookPhase::Before),
        report_site,
        HookPhase::Before,
    )?;
    let passed_over = reclaim_report_staging(public, private, &ledger)?;
    sync_dir(public, &ledger)?;
    apply(
        hooks.hook(report_site, HookPhase::After),
        report_site,
        HookPhase::After,
    )?;
    apply(
        hooks.hook(run_dir, HookPhase::After),
        run_dir,
        HookPhase::After,
    )?;
    Ok(passed_over)
}

/// The record of the staging directory a report write makes for itself:
/// `<private>/report-staging.json` ([`REPORT_STAGING_RECORD`]).
#[must_use]
pub fn report_staging_record(private: &Path) -> PathBuf {
    private.join(REPORT_STAGING_RECORD)
}

/// What the record in the private half says: the name, under `public`, of
/// the staging directory the write that wrote it made or was about to make.
#[derive(Debug, Serialize, Deserialize)]
struct ReportStagingRecord {
    directory: String,
}

/// The staging directory the record in `private` names, when a record stands:
/// `<public>/<name>`, the name checked to be one this protocol produces
/// ([`REPORT_STAGING_PREFIX`] and a ULID, one path component) — the run's own
/// record, and a record that says anything else is refused rather than
/// followed. `None` when no record stands.
///
/// # Errors
///
/// An I/O error reading the record, a record that does not parse, or a
/// record whose name is not a staging directory's.
pub fn recorded_report_staging(
    public: &Path,
    private: &Path,
) -> Result<Option<PathBuf>, UpstrokeError> {
    let record = report_staging_record(private);
    let bytes = match fs::read(&record) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(source) => {
            return Err(UpstrokeError::Io {
                path: record,
                source,
            });
        }
    };
    let parsed: ReportStagingRecord =
        serde_json::from_slice(&bytes).map_err(|error| UpstrokeError::Parse {
            message: format!(
                "{} is the run's record of its report staging directory and does not parse: \
                 {error}",
                record.display()
            ),
        })?;
    let name = parsed.directory;
    let ulid = name.strip_prefix(REPORT_STAGING_PREFIX).unwrap_or("");
    if ulid.len() != 26 || !ulid.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
        return Err(UpstrokeError::Refused {
            message: format!(
                "{} is the run's record of its report staging directory and names `{name}`, \
                 which is not a name this protocol produces; nothing is removed",
                record.display()
            ),
        });
    }
    Ok(Some(public.join(name)))
}

/// What the report's protocol has left staged: the record's own staging file
/// if a dead writer left one, the record, the directory the record names when
/// a directory stands there, and its entries in name order — what a writer
/// that died between its stage and its rename leaves, and what the next write
/// removes before it stages ([`reclaim_report_staging`]). Empty when no
/// record stands. A staging-shaped directory no record names is not the
/// protocol's and is not listed here ([`unrecorded_report_staging`]).
///
/// # Errors
///
/// An I/O error reading the record or the directory; only an actual not-found
/// is an empty answer (§7).
pub fn report_staging_leftovers(
    public: &Path,
    private: &Path,
) -> Result<Vec<PathBuf>, UpstrokeError> {
    let mut found = Vec::new();
    let staged_record = private.join(REPORT_STAGING_RECORD_STAGED);
    if fs::symlink_metadata(&staged_record).is_ok() {
        found.push(staged_record);
    }
    let Some(recorded) = recorded_report_staging(public, private)? else {
        return Ok(found);
    };
    found.push(report_staging_record(private));
    let metadata = match fs::symlink_metadata(&recorded) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(found),
        Err(source) => {
            return Err(UpstrokeError::Io {
                path: recorded,
                source,
            });
        }
    };
    if !metadata.file_type().is_dir() {
        return Ok(found);
    }
    let entries = fs::read_dir(&recorded).map_err(|source| UpstrokeError::Io {
        path: recorded.clone(),
        source,
    })?;
    let mut inside = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|source| UpstrokeError::Io {
            path: recorded.clone(),
            source,
        })?;
        inside.push(entry.path());
    }
    inside.sort();
    found.push(recorded);
    found.extend(inside);
    Ok(found)
}

/// The staging-shaped entries under `public` that no record of this run's
/// names — every entry whose name begins with [`REPORT_STAGING_PREFIX`],
/// whatever its type, other than the one the record in `private` names — in
/// name order. Not the protocol's: the write passes them over, left as found,
/// and names them.
///
/// # Errors
///
/// An I/O error listing `public` or reading the record.
pub fn unrecorded_report_staging(
    public: &Path,
    private: &Path,
) -> Result<Vec<PathBuf>, UpstrokeError> {
    let recorded = recorded_report_staging(public, private)?;
    let entries = fs::read_dir(public).map_err(|source| UpstrokeError::Io {
        path: public.to_path_buf(),
        source,
    })?;
    let mut found = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|source| UpstrokeError::Io {
            path: public.to_path_buf(),
            source,
        })?;
        let path = entry.path();
        let shaped = entry
            .file_name()
            .to_str()
            .is_some_and(|name| name.starts_with(REPORT_STAGING_PREFIX));
        if shaped && recorded.as_deref() != Some(path.as_path()) {
            found.push(path);
        }
    }
    found.sort();
    Ok(found)
}

/// Remove what a dead report writer left, by its record and by nothing else:
/// the directory the record in `private` names, when a directory stands
/// there, as the run's own tree — the record is the run's own writing, made
/// before the name existed — then the public directory's barrier, which makes
/// that deletion durable, and only then the record; a record whose directory is
/// gone is removed on its own, after the same barrier, since an absent name is
/// not proof its deletion reached one; something that is not a directory
/// standing at the recorded name is not what this writer made and is left as
/// found, the record removed after the same barrier. Then the staging-shaped
/// entries no record names are listed, for the caller to name: passed over,
/// never removed, never adopted. The barrier goes between the two removals
/// because the two halves need not share a filesystem: a record removed ahead
/// of it is lost to a power loss that restores the directory it named — and the
/// write that follows publishes its own record over the name — leaving a
/// directory of the run's own making that no record names and every later
/// write passes over (`PR10-RECLAIM-RECORD-DROPPED-BEFORE-DURABLE-DELETION`).
/// The barrier carries the recorded name as it found it
/// ([`sync_dir_observing`]), so its ledger record shows whether it followed
/// the removal.
///
/// # Errors
///
/// An I/O error reading the record, removing the tree or the record, taking
/// the public directory's barrier, or listing `public`.
fn reclaim_report_staging(
    public: &Path,
    private: &Path,
    ledger: &DurabilityLedger,
) -> Result<Vec<PathBuf>, UpstrokeError> {
    if let Some(recorded) = recorded_report_staging(public, private)? {
        match fs::symlink_metadata(&recorded) {
            Ok(metadata) if metadata.file_type().is_dir() => {
                fs::remove_dir_all(&recorded).map_err(|source| UpstrokeError::Io {
                    path: recorded.clone(),
                    source,
                })?;
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(source) => {
                return Err(UpstrokeError::Io {
                    path: recorded,
                    source,
                });
            }
        }
        sync_dir_observing(public, &recorded, ledger)?;
        remove_file_if_present(&report_staging_record(private))?;
    }
    unrecorded_report_staging(public, private)
}

/// Record the name of the staging directory this write is about to make,
/// durably, in the run's private half, and then make the directory —
/// exclusively — under `public`; the answer is the directory's path.
///
/// The record goes first: staged at [`REPORT_STAGING_RECORD_STAGED`] (a
/// staged record a dead writer left is removed first — the private half's
/// own), synced, renamed onto [`REPORT_STAGING_RECORD`], the private
/// directory synced; then, in the statement immediately before `create_dir`,
/// whether the record stands is read, and the ledger's
/// [`DurableStep::DirectoryCreated`] entry for the directory carries it as
/// the entry observed ([`util::EntryObserved`]), so a creation ahead of its
/// record shows on the record as `present: false`
/// (`a_report_staging_directory_is_recorded_before_it_is_made`; the recipe
/// `staging-created-before-its-record`).
///
/// # Errors
///
/// The record's I/O errors, or `create_dir`'s.
fn begin_report_staging(
    public: &Path,
    private: &Path,
    ledger: &DurabilityLedger,
) -> Result<PathBuf, UpstrokeError> {
    let name = format!("{REPORT_STAGING_PREFIX}{}", crate::ulid::ulid());
    let staging = public.join(&name);
    let record = report_staging_record(private);
    let staged_record = private.join(REPORT_STAGING_RECORD_STAGED);
    remove_file_if_present(&staged_record)?;
    stage_json(
        &staged_record,
        &ReportStagingRecord { directory: name },
        ledger,
        None,
    )?;
    publish(&staged_record, &record, ledger)?;
    let recorded = match fs::symlink_metadata(&record) {
        Ok(metadata) => metadata.file_type().is_file(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
        Err(source) => {
            return Err(UpstrokeError::Io {
                path: record,
                source,
            });
        }
    };
    let made = fs::create_dir(&staging);
    ledger.record_entry(
        DurableStep::DirectoryCreated,
        &staging,
        util::EntryObserved {
            path: record,
            present: recorded,
        },
    );
    made.map_err(|source| UpstrokeError::Io {
        path: staging.clone(),
        source,
    })?;
    Ok(staging)
}

#[cfg(test)]
pub(super) mod test_helpers {
    use super::{DurabilityLedger, Path, PathBuf, REPORT, begin_report_staging, fs};

    /// What a report writer that died between its stage and its rename leaves,
    /// planted through the writer's own record-then-create helper — never by
    /// hand, since a directory planted by hand carries no record and is not the
    /// protocol's: the record in `private` naming the directory, the directory
    /// under `public`, and inside it `report.json` half-written; the answer is
    /// that file. Test builds only, after the census boundary above.
    pub(crate) fn plant_report_staging_of_a_dead_writer(public: &Path, private: &Path) -> PathBuf {
        let staging = begin_report_staging(public, private, &DurabilityLedger::off()).expect(
            "the writer's own record-then-create helper plants the dead writer's directory",
        );
        let leftover = staging.join(REPORT);
        fs::write(&leftover, b"{\"half\":").expect("a dead writer's staged report");
        leftover
    }
}
