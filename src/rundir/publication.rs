//! Run-directory creation, atomic record staging/publication, plan writing, and
//! question-payload funnels (`RunDir.{CreatePublicDir, CreatePrivateDir,
//! StageMarker, PublishMarker, RemoveMarker, StageOwnerRecord,
//! PublishOwnerRecord, StageCommitRecord, PublishCommitRecord, WritePlan,
//! WriteQuestionPayload}`).

// Allowlist placement: the funnel section of `effects/allowlist.toml`, which
// carries this module's review clause. `effect_site_inventory.mechanism` (2).
#![allow(clippy::disallowed_methods)]
#![forbid(clippy::disallowed_types, clippy::disallowed_macros)]

use std::fs;
use std::io;
use std::path::Path;

use serde::Serialize;

use crate::error::UpstrokeError;
use crate::topology::effects::{EffectSiteId, RunDirSite};
use crate::util;

use super::{
    COMMIT_RECORD, COMMIT_RECORD_STAGED, CommitRecord, CreatingMarker, MARKER, MARKER_STAGED,
    NoHooks, OWNER_RECORD, OWNER_RECORD_STAGED, OwnerRecord, PLAN, PRIVATE_DIRS, PUBLIC_DIRS,
    RunDirHooks, RunPaths, checked_component, create_dir, funnel, publish, remove_file_if_present,
    stage_json,
};

impl RunPaths {
    /// Create both trees. Callers do this once at run start; every `RunPaths`
    /// accessor in `src/rundir.rs` assumes it has happened.
    ///
    /// Behaviour-neutral relative to the `create_dir_all` loop this replaced —
    /// the same directories, in the same order — but now through the two sites
    /// that own them, so the effect is inventoried rather than ambient.
    pub fn create(&self) -> Result<(), UpstrokeError> {
        self.create_hooked(&mut NoHooks)
    }

    /// Reserve both roots for a new sequential run, then create their skeletons.
    ///
    /// Each root uses an exclusive create. The private root is reserved first
    /// because it is shared across repositories. Resume and schema-4 creation
    /// use their existing directory protocols instead.
    ///
    /// # Errors
    ///
    /// Refuses an occupied root without adopting its contents. If public
    /// reservation fails, removes only the empty private root just created;
    /// a failed removal reports both errors. Skeleton failures retain the
    /// partial directories for inspection, as [`Self::create`] does.
    pub fn create_fresh(&self) -> Result<(), UpstrokeError> {
        self.create_fresh_hooked(&mut NoHooks)
    }

    /// Fresh sequential creation's sites. This is separate from the existing
    /// idempotent skeleton API and the schema-4 marker protocol.
    fn create_fresh_hooked(&self, hooks: &mut dyn RunDirHooks) -> Result<(), UpstrokeError> {
        funnel(
            hooks,
            EffectSiteId::RunDir(RunDirSite::CreatePrivateDir),
            || create_fresh_root(&self.private, "reserve fresh private run directory"),
        )?;
        funnel(
            hooks,
            EffectSiteId::RunDir(RunDirSite::CreatePublicDir),
            || {
                if let Err(error) =
                    create_fresh_root(&self.public, "reserve fresh public run directory")
                {
                    return match fs::remove_dir(&self.private) {
                        Ok(()) => Err(error),
                        Err(cleanup) if cleanup.kind() == io::ErrorKind::NotFound => Err(error),
                        Err(cleanup) => Err(UpstrokeError::Refused {
                            message: format!(
                                "{error}; could not remove the empty private reservation {}: {cleanup}",
                                self.private.display()
                            ),
                        }),
                    };
                }
                Ok(())
            },
        )?;
        for name in PUBLIC_DIRS {
            create_fresh_skeleton(&self.public.join(name), RunDirSite::CreatePublicDir, hooks)?;
        }
        for name in PRIVATE_DIRS {
            create_fresh_skeleton(
                &self.private.join(name),
                RunDirSite::CreatePrivateDir,
                hooks,
            )?;
        }
        Ok(())
    }

    /// The same creation, observed: `RunDir.CreatePublicDir` (P0) then
    /// `RunDir.CreatePrivateDir` (P2/P3), each followed by its skeleton.
    pub fn create_hooked(&self, hooks: &mut dyn RunDirHooks) -> Result<(), UpstrokeError> {
        create_public_dir(&self.public, hooks)?;
        for name in PUBLIC_DIRS {
            create_dir(&self.public.join(name))?;
        }
        create_private_dir(&self.private, hooks)?;
        for name in PRIVATE_DIRS {
            create_dir(&self.private.join(name))?;
        }
        Ok(())
    }
}

/// Reserve a fresh run root without accepting an existing directory or link.
/// Only the parents are created recursively. The final component is exclusive.
fn create_fresh_root(path: &Path, operation: &'static str) -> Result<(), UpstrokeError> {
    let Some(parent) = path.parent() else {
        return Err(UpstrokeError::Refused {
            message: format!("cannot {operation} {} without a parent", path.display()),
        });
    };
    fs::create_dir_all(parent).map_err(|source| UpstrokeError::Filesystem {
        operation: "create fresh run directory parents",
        path: parent.to_path_buf(),
        source,
    })?;
    fs::create_dir(path).map_err(|source| UpstrokeError::Filesystem {
        operation,
        path: path.to_path_buf(),
        source,
    })
}

fn create_fresh_skeleton(
    path: &Path,
    site: RunDirSite,
    hooks: &mut dyn RunDirHooks,
) -> Result<(), UpstrokeError> {
    funnel(hooks, EffectSiteId::RunDir(site), || {
        fs::create_dir_all(path).map_err(|source| UpstrokeError::Filesystem {
            operation: "create fresh run skeleton directory",
            path: path.to_path_buf(),
            source,
        })
    })
}

/// P0 — `RunDir.CreatePublicDir`.
pub fn create_public_dir(public: &Path, hooks: &mut dyn RunDirHooks) -> Result<(), UpstrokeError> {
    funnel(
        hooks,
        EffectSiteId::RunDir(RunDirSite::CreatePublicDir),
        || create_dir(public),
    )
}

/// P1a — `RunDir.StageMarker`. Writes `<public>/.creating.tmp` and syncs it.
pub fn stage_marker(
    public: &Path,
    marker: &CreatingMarker,
    hooks: &mut dyn RunDirHooks,
) -> Result<(), UpstrokeError> {
    let ledger = hooks.durability_ledger();
    funnel(hooks, EffectSiteId::RunDir(RunDirSite::StageMarker), || {
        stage_json(&public.join(MARKER_STAGED), marker, &ledger, None)
    })
}

/// P1b — `RunDir.PublishMarker`. The atomic rename onto `<public>/.creating`.
pub fn publish_marker(public: &Path, hooks: &mut dyn RunDirHooks) -> Result<(), UpstrokeError> {
    let ledger = hooks.durability_ledger();
    funnel(
        hooks,
        EffectSiteId::RunDir(RunDirSite::PublishMarker),
        || publish(&public.join(MARKER_STAGED), &public.join(MARKER), &ledger),
    )
}

/// P7 — `RunDir.RemoveMarker`, once `run_started` is durable.
///
/// Idempotent: a census and the owning resume both remove a stale marker, and
/// `resource_accounting` has a stale marker removed "by a census with the lock
/// free **or** by its owner on resume".
pub fn remove_marker(public: &Path, hooks: &mut dyn RunDirHooks) -> Result<(), UpstrokeError> {
    funnel(
        hooks,
        EffectSiteId::RunDir(RunDirSite::RemoveMarker),
        || {
            remove_file_if_present(&public.join(MARKER))?;
            remove_file_if_present(&public.join(MARKER_STAGED))
        },
    )
}

/// P2/P3 — `RunDir.CreatePrivateDir`.
pub fn create_private_dir(
    private: &Path,
    hooks: &mut dyn RunDirHooks,
) -> Result<(), UpstrokeError> {
    funnel(
        hooks,
        EffectSiteId::RunDir(RunDirSite::CreatePrivateDir),
        || create_dir(private),
    )
}

/// The private skeleton directories, after the owner record.
///
/// `run_creation`: the owner record is published "before any other private
/// content (`RunDir.StageOwnerRecord`, `RunDir.PublishOwnerRecord`), **then the
/// private skeleton directories**" — which is why this is a separate call and
/// not part of [`create_private_dir`]. [`RunPaths::create_hooked`] creates them
/// *before* the record, which is the ordering O08 refuses and the reason the
/// schema-4 creator does not use it.
///
/// Each directory goes through [`create_private_dir`], because each one **is** a
/// private directory creation and `RunDir.CreatePrivateDir` is the site that
/// owns that effect. The pre-move loop used the bare helper and so created five
/// directories under no site at all.
///
/// # Errors
///
/// Whatever the funnel returns for the first directory that fails.
pub fn create_private_skeleton(
    private: &Path,
    hooks: &mut dyn RunDirHooks,
) -> Result<(), UpstrokeError> {
    for name in PRIVATE_DIRS {
        create_private_dir(&private.join(name), hooks)?;
    }
    Ok(())
}

/// P3a — `RunDir.StageOwnerRecord`.
pub fn stage_owner_record(
    private: &Path,
    owner: &OwnerRecord,
    hooks: &mut dyn RunDirHooks,
) -> Result<(), UpstrokeError> {
    let ledger = hooks.durability_ledger();
    funnel(
        hooks,
        EffectSiteId::RunDir(RunDirSite::StageOwnerRecord),
        || stage_json(&private.join(OWNER_RECORD_STAGED), owner, &ledger, None),
    )
}

/// P3b — `RunDir.PublishOwnerRecord`, before any other private content.
pub fn publish_owner_record(
    private: &Path,
    hooks: &mut dyn RunDirHooks,
) -> Result<(), UpstrokeError> {
    let ledger = hooks.durability_ledger();
    funnel(
        hooks,
        EffectSiteId::RunDir(RunDirSite::PublishOwnerRecord),
        || {
            publish(
                &private.join(OWNER_RECORD_STAGED),
                &private.join(OWNER_RECORD),
                &ledger,
            )
        },
    )
}

/// P5a — `RunDir.StageCommitRecord`.
pub fn stage_commit_record(
    private: &Path,
    record: &CommitRecord,
    hooks: &mut dyn RunDirHooks,
) -> Result<(), UpstrokeError> {
    let ledger = hooks.durability_ledger();
    funnel(
        hooks,
        EffectSiteId::RunDir(RunDirSite::StageCommitRecord),
        || stage_json(&private.join(COMMIT_RECORD_STAGED), record, &ledger, None),
    )
}

/// P5b — `RunDir.PublishCommitRecord`, the one deletion boundary.
///
/// `effect_site_inventory.identity`: "after this site returns, or when a
/// read-only stat after its error shows the record present, no path — creator
/// or census — deletes the private half". The stat is
/// [`super::commit_record_after_error`], and it is a separate call precisely
/// because an error here does not say which side of the boundary the run is on.
pub fn publish_commit_record(
    private: &Path,
    hooks: &mut dyn RunDirHooks,
) -> Result<(), UpstrokeError> {
    let ledger = hooks.durability_ledger();
    funnel(
        hooks,
        EffectSiteId::RunDir(RunDirSite::PublishCommitRecord),
        || {
            publish(
                &private.join(COMMIT_RECORD_STAGED),
                &private.join(COMMIT_RECORD),
                &ledger,
            )
        },
    )
}

/// P5 — `RunDir.WritePlan`.
pub fn write_plan(
    public: &Path,
    normalized: &[u8],
    hooks: &mut dyn RunDirHooks,
) -> Result<(), UpstrokeError> {
    funnel(hooks, EffectSiteId::RunDir(RunDirSite::WritePlan), || {
        let path = public.join(PLAN);
        fs::write(&path, normalized).map_err(|source| UpstrokeError::Io { path, source })
    })
}

/// `RunDir.WriteQuestionPayload` — written before the question is announced.
///
/// # Errors
///
/// [`UpstrokeError::Refused`] when `component` is not a name
/// [`util::filename_component`] would return unchanged, before the site is
/// reached and before anything is written. Otherwise whatever the funnel
/// returns.
pub fn write_question_payload<T: Serialize>(
    questions: &Path,
    component: &str,
    payload: &T,
    hooks: &mut dyn RunDirHooks,
) -> Result<(), UpstrokeError> {
    let component = checked_component(component)?;
    funnel(
        hooks,
        EffectSiteId::RunDir(RunDirSite::WriteQuestionPayload),
        || util::write_json(&questions.join(format!("{component}.json")), payload),
    )
}
