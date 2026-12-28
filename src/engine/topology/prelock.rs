use std::path::{Path, PathBuf};

use crate::config::RunnerSelection;
use crate::engine::options::ResumeOptions;
use crate::error::UpstrokeError;
use crate::events::{self, RunStarted};
use crate::rundir;
use crate::runner::container::resolve::{MountContext, resolve_container};
use crate::runner::container::runtime::ContainerRuntime;
use crate::runner::policy::{resolve_host, runner_policy_sha256};
use crate::topology::events::{IncarnationId, RunnerKind, RunnerPolicy};

use super::entry::route_resume;
use super::recover::RootDerived;
use super::seams::IdSource;

pub use checked::PreLockChecked;

mod checked {
    use super::{IncarnationId, Path, PathBuf, RunnerPolicy};

    #[derive(Debug)]
    pub struct PreLockChecked {
        run_id: String,
        incarnation: IncarnationId,
        pid: u32,
        policy: RunnerPolicy,
        policy_sha256: String,
        private_root: PathBuf,
    }

    impl PreLockChecked {
        pub(super) fn new(
            run_id: String,
            incarnation: IncarnationId,
            pid: u32,
            policy: RunnerPolicy,
            policy_sha256: String,
            private_root: PathBuf,
        ) -> Self {
            Self {
                run_id,
                incarnation,
                pid,
                policy,
                policy_sha256,
                private_root,
            }
        }

        #[must_use]
        pub fn run_id(&self) -> &str {
            &self.run_id
        }

        #[must_use]
        pub fn incarnation(&self) -> &IncarnationId {
            &self.incarnation
        }

        #[must_use]
        pub const fn pid(&self) -> u32 {
            self.pid
        }

        #[must_use]
        pub const fn runner_policy(&self) -> &RunnerPolicy {
            &self.policy
        }

        #[must_use]
        pub fn runner_policy_sha256(&self) -> &str {
            &self.policy_sha256
        }

        #[must_use]
        pub fn private_root(&self) -> &Path {
            &self.private_root
        }

        #[must_use]
        pub fn private_dir(&self) -> PathBuf {
            self.private_root.join("runs").join(&self.run_id)
        }
    }
}

pub struct PreLock<'a> {
    pub selection: &'a RunnerSelection,
    pub runtime: Option<&'a dyn ContainerRuntime>,
    pub private_root: &'a Path,
    pub ids: &'a dyn IdSource,
    pub mounts: &'a MountContext,
}

pub fn check(inputs: &PreLock<'_>) -> Result<PreLockChecked, UpstrokeError> {
    crate::workspace_manager::refuse_relative_repository_wide_names()?;
    let private_root = authorized_private_root(inputs.private_root)?;
    let resolved = resolve_policy(inputs.selection, inputs.runtime, inputs.mounts)?;
    Ok(resolved.checked(private_root, inputs.ids))
}

pub fn resolve_runner(
    selection: &RunnerSelection,
    runtime: Option<&dyn ContainerRuntime>,
    mounts: &MountContext,
) -> Result<RunnerResolved, UpstrokeError> {
    crate::workspace_manager::refuse_relative_repository_wide_names()?;
    resolve_policy(selection, runtime, mounts)
}

#[derive(Debug)]
pub struct RunnerResolved {
    policy: RunnerPolicy,
    policy_sha256: String,
}

impl RunnerResolved {
    #[must_use]
    pub const fn runner_policy(&self) -> &RunnerPolicy {
        &self.policy
    }

    pub fn authorize(
        self,
        private_root: &Path,
        ids: &dyn IdSource,
    ) -> Result<PreLockChecked, UpstrokeError> {
        let private_root = authorized_private_root(private_root)?;
        Ok(self.checked(private_root, ids))
    }

    fn checked(self, private_root: PathBuf, ids: &dyn IdSource) -> PreLockChecked {
        let run_id = ids.run_id();
        let incarnation = ids.incarnation();
        let pid = ids.pid();

        PreLockChecked::new(
            run_id,
            incarnation,
            pid,
            self.policy,
            self.policy_sha256,
            private_root,
        )
    }
}

fn resolve_policy(
    selection: &RunnerSelection,
    runtime: Option<&dyn ContainerRuntime>,
    mounts: &MountContext,
) -> Result<RunnerResolved, UpstrokeError> {
    let policy = match selection.kind {
        RunnerKind::Host => resolve_host()?,
        RunnerKind::Container => {
            let runtime = runtime.ok_or_else(|| UpstrokeError::Refused {
                message: format!(
                    "`[runner] kind = \"container\"` selects the container boundary, and this \
                     command was given no container runtime to inspect. INV-23 resolves the \
                     policy by read-only inspection before any lock — the runtime must be \
                     reachable, the image reference `{}` must already be present in it, and each \
                     credential volume must exist — so a missing runtime refuses here rather \
                     than being assumed available later",
                    selection.image.as_deref().unwrap_or("<unset>")
                ),
            })?;
            resolve_container(runtime, selection, mounts)?
        }
    };
    let policy_sha256 = runner_policy_sha256(&policy);
    Ok(RunnerResolved {
        policy,
        policy_sha256,
    })
}

/// The private root a run takes when it is given none: the `.upstroke` folder
/// in the home folder, as [`crate::util::user_upstroke_dir`] finds it. It is
/// refused when the variable that decides, HOME or on Windows USERPROFILE,
/// holds no absolute path, or when neither of the two is set.
///
/// The temporary folder that [`crate::rundir::default_private_root`] falls back
/// to is not used instead, because other local users can write in it and so
/// make the run's folder first.
///
/// # Errors
///
/// [`UpstrokeError::Refused`] when there is no home folder by that rule.
pub fn home_private_root() -> Result<PathBuf, UpstrokeError> {
    crate::util::user_upstroke_dir().ok_or_else(|| UpstrokeError::Refused {
        message: "HOME (on Windows USERPROFILE) holds no absolute path, so this run has no \
                  private folder for its worktrees and logs. Set it to your home folder and run \
                  the command again. No lock is held, and nothing was created"
            .to_owned(),
    })
}

/// The options of a resume that was given no private root, with the root its
/// run recorded as the one given (`opts` holds its full id), and with them
/// what [`route_resume`] answered. That root is answered only when it is the
/// one today's home gives. This function only reads.
///
/// `None` in the second place means a run of the sequential engine, whose log
/// was read the older way. Its opening record is in the options, and the resume
/// compares that record under its locks. The caller goes on from what is
/// answered here and does not route the log again: it lies in the checkout and
/// can have changed since.
///
/// # Errors
///
/// First what [`route_resume`] refuses, or what the log of an older run is
/// refused for, then what [`home_private_root`] refuses. An older run is
/// refused in words of its own there. After those,
/// [`UpstrokeError::Refused`] when the run recorded another folder than today's
/// home gives, and [`UpstrokeError::Io`] when the links of today's folder cannot
/// be resolved for another reason than that it does not exist, or when its drive
/// or network share is away.
pub fn under_todays_home(
    opts: &ResumeOptions,
) -> Result<(ResumeOptions, Option<RootDerived>), UpstrokeError> {
    under_home_root(opts, home_private_root)
}

/// [`under_todays_home`], with the private root today's home gives taken from
/// `home_root`, which is asked only after the log was read.
fn under_home_root(
    opts: &ResumeOptions,
    home_root: impl FnOnce() -> Result<PathBuf, UpstrokeError>,
) -> Result<(ResumeOptions, Option<RootDerived>), UpstrokeError> {
    let (run_id, private_dir, opening, routed) = match route_resume(opts)? {
        Some(root) => (
            root.run_id().to_owned(),
            root.private_dir().to_path_buf(),
            None,
            Some(root),
        ),
        None => {
            let (run_id, opening) = older_opening_record(opts)?;
            let private_dir = PathBuf::from(&opening.private_dir);
            (run_id, private_dir, Some(opening), None)
        }
    };
    let home_root = match home_root() {
        Ok(root) => root,
        // Setting it would only lead to the next refusal: no older run is resumed.
        Err(UpstrokeError::Refused { .. }) if opening.is_some() => {
            return Err(UpstrokeError::Refused {
                message: "this run is from an older build (event schema 1 to 3), and this version \
                          doesn't resume such a run. Start a new run. That needs HOME (on Windows \
                          USERPROFILE) set to your home folder, and it holds no absolute path now. \
                          Nothing was locked or created."
                    .to_owned(),
            });
        }
        Err(refusal) => return Err(refusal),
    };
    let root = recorded_root_in_home(&run_id, &private_dir, &home_root)?;
    let mut accepted = opts.clone();
    accepted.accepted_opening = opening;
    accepted.run_id = run_id;
    accepted.private_root = Some(root);
    Ok((accepted, routed))
}

/// The options of a resume of a run of the sequential engine that was given the
/// private root `given` (`opts` holds its full id): with the root its log
/// recorded, in the recorded spelling, as the private root, and with the opening
/// record that was read, which the resume compares under its locks. Every other
/// option stays as it was. That root is answered only when it is `given`, as
/// that is spelled or with its links resolved. This function only reads.
///
/// # Errors
///
/// First what the log of an older run is refused for. After that,
/// [`UpstrokeError::Refused`] when the run recorded another folder than `given`,
/// and [`UpstrokeError::Io`] when the links of `given` cannot be resolved for
/// another reason than that it does not exist, or when its drive or network share
/// is away.
pub fn older_run_under_given_root(
    opts: &ResumeOptions,
    given: &Path,
) -> Result<ResumeOptions, UpstrokeError> {
    let (run_id, opening) = older_opening_record(opts)?;
    let root = accepted_root(
        &run_id,
        Path::new(&opening.private_dir),
        given,
        |recorded| RootDerived::refuse_another_root(&run_id, recorded, given),
    )?;
    let mut accepted = opts.clone();
    accepted.accepted_opening = Some(opening);
    accepted.run_id = run_id;
    accepted.private_root = Some(root);
    Ok(accepted)
}

/// The full id of a run of the sequential engine, and the opening record of its
/// log, which has to name that run.
fn older_opening_record(opts: &ResumeOptions) -> Result<(String, RunStarted), UpstrokeError> {
    // The full id. `resume_harness` looked it up once; a second look could lead to another run.
    let run_id = opts.run_id.clone();
    let log = rundir::public_dir(&opts.repo_root, &run_id).join(rundir::EVENT_LOG);
    // The resume reads this log again under its locks and gives the warnings then.
    let mut warnings = Vec::new();
    let recorded = events::read_all(&log, &mut warnings)?;
    let started = events::started_of(&recorded, &log)?;
    events::ensure_supported_schema(started, &recorded, &log)?;
    if started.run_id != run_id {
        return Err(UpstrokeError::EventLog {
            path: log,
            message: format!(
                "run_started id `{}` does not match directory `{run_id}`",
                started.run_id
            ),
        });
    }
    // The rest of the log is dropped here, and the resume compares this record under its locks.
    Ok((run_id, started.clone()))
}

/// The root of the private half a run recorded, when it is the one today's home
/// gives, by the comparison of [`accepted_root`].
///
/// A home folder that other users can write in is not detected. They can
/// replace the folder in it that is accepted here.
///
/// # Errors
///
/// [`UpstrokeError::Refused`] for every other recorded path, and
/// [`UpstrokeError::Io`] when resolving `home_root` fails for another reason
/// than that it does not exist, or when its drive or network share is away.
fn recorded_root_in_home(
    run_id: &str,
    private_dir: &Path,
    home_root: &Path,
) -> Result<PathBuf, UpstrokeError> {
    accepted_root(run_id, private_dir, home_root, |recorded| {
        UpstrokeError::Refused {
            message: format!(
                "run `{run_id}` recorded `{}` as the folder for its worktrees and logs, and \
                 today's home folder gives `{}`. A resume goes on only in the folder today's home \
                 folder gives. No lock is held, and nothing was created or changed. If this run \
                 has event schema 4 and you started it under another home folder, set HOME (on \
                 Windows USERPROFILE) to that one and resume it again. Otherwise start a new run",
                recorded.display(),
                home_root.display()
            ),
        }
    })
}

/// The root of the private half a run recorded, in the recorded spelling, when
/// it is `other`: as that is spelled, or with its links resolved. Paths are
/// compared by their components. An `other` that does not exist is also compared
/// with the links above it resolved.
///
/// `private_dir` is only compared and never followed, so the file system is not
/// asked about it. The log lies in the checkout, where others can have chosen
/// the path, and another user's link can lead to `other` now and be turned
/// elsewhere later.
///
/// # Errors
///
/// What `refusal` answers for every other recorded path. It is given the
/// recorded root, or the whole `private_dir` when that does not end in `runs`
/// and the run's id. [`UpstrokeError::Io`] when resolving `other` fails for
/// another reason than that it does not exist, or when its drive or network share
/// is away.
fn accepted_root(
    run_id: &str,
    private_dir: &Path,
    other: &Path,
    refusal: impl FnOnce(&Path) -> UpstrokeError,
) -> Result<PathBuf, UpstrokeError> {
    let recorded = root_before_the_run(run_id, private_dir);
    if let Some(root) = recorded {
        if root == other || is_resolved_form_of(root, other)? {
            return Ok(root.to_path_buf());
        }
    }
    Err(refusal(recorded.unwrap_or(private_dir)))
}

/// What stands before `runs/<run_id>` in a recorded private half, or `None`
/// when the path does not end in those two or has nothing before them.
fn root_before_the_run<'a>(run_id: &str, private_dir: &'a Path) -> Option<&'a Path> {
    let mut components = private_dir.components();
    let mut ends_in = |name: &str| {
        components
            .next_back()
            .is_some_and(|component| component.as_os_str() == name)
    };
    if !(ends_in(run_id) && ends_in("runs")) {
        return None;
    }
    let root = components.as_path();
    (!root.as_os_str().is_empty()).then_some(root)
}

/// Whether `recorded` spells `other` with its links resolved. Only `other` is
/// resolved.
///
/// On Windows two spellings count, because the resolved path carries the
/// verbatim prefix `\\?\` there. A run of schema 4 recorded its folder with that
/// prefix, and a run of the sequential engine without it. Elsewhere the two are
/// the same.
pub(super) fn is_resolved_form_of(recorded: &Path, other: &Path) -> Result<bool, UpstrokeError> {
    let resolved = match std::fs::canonicalize(other) {
        Ok(resolved) => resolved,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => nothing_stands_at(other)?,
        Err(source) => {
            return Err(UpstrokeError::Io {
                path: other.to_path_buf(),
                source,
            });
        }
    };
    Ok(resolved == recorded || crate::workspace_manager::strip_verbatim(resolved) == recorded)
}

/// For a `path` that was not found: the path with the links above it resolved, when nothing stands
/// there. A link that leads nowhere, at `path` or above it, answers "not found" as well, and its
/// target may be away for the moment only. So may the drive or network share that `path` lies on.
///
/// An ending such as `/` or `/.` is dropped first. With it the look would follow a link at `path`,
/// and the walk upwards would pass that link by. A path with neither a root nor a drive starts at
/// the current folder. An empty path is answered as it is.
///
/// # Errors
///
/// [`UpstrokeError::Io`] with the path of such a link, drive or share, of a file that `path` lies
/// below, or of a place that cannot be looked at.
pub(super) fn nothing_stands_at(path: &Path) -> Result<PathBuf, UpstrokeError> {
    let failed = |at: &Path, source| UpstrokeError::Io {
        path: at.to_path_buf(),
        source,
    };
    let start = if path.as_os_str().is_empty() { "" } else { "." };
    let path: PathBuf = Path::new(start).join(path).components().collect();
    for place in path.ancestors() {
        // The root, drive or share of the path. When it isn't found either, it is away.
        let top = place.parent().is_none() && !place.as_os_str().is_empty();
        match std::fs::symlink_metadata(place) {
            Ok(_) => {
                let standing =
                    std::fs::canonicalize(place).map_err(|source| failed(place, source))?;
                let missing: PathBuf = path.components().skip(place.components().count()).collect();
                must_carry(&standing, &missing)?;
                return Ok(standing.join(missing));
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound && !top => {}
            Err(source) => return Err(failed(place, source)),
        }
    }
    Ok(path)
}

/// Windows answers "not found" for a path below a file too, so the walk upwards can end at one.
fn must_carry(standing: &Path, missing: &Path) -> Result<(), UpstrokeError> {
    let failed = |source| UpstrokeError::Io {
        path: standing.to_path_buf(),
        source,
    };
    // An existing file cannot carry reconstructed missing components.
    if missing.as_os_str().is_empty() || std::fs::metadata(standing).map_err(failed)?.is_dir() {
        return Ok(());
    }
    Err(failed(std::io::ErrorKind::NotADirectory.into()))
}

pub fn refuse_unspellable_default_root(root: &Path) -> Result<(), UpstrokeError> {
    let absolute = std::path::absolute(root).map_err(|source| UpstrokeError::Io {
        path: root.to_path_buf(),
        source,
    })?;
    let mut existing = None;
    for ancestor in absolute.ancestors() {
        match std::fs::symlink_metadata(ancestor) {
            Ok(_) => {
                existing = Some(ancestor);
                break;
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(source) => {
                return Err(UpstrokeError::Io {
                    path: ancestor.to_path_buf(),
                    source,
                });
            }
        }
    }
    let resolved = match existing {
        Some(existing) => {
            let canonical =
                std::fs::canonicalize(existing).map_err(|source| UpstrokeError::Io {
                    path: existing.to_path_buf(),
                    source,
                })?;
            let missing: PathBuf = absolute
                .components()
                .skip(existing.components().count())
                .collect();
            canonical.join(missing)
        }
        None => absolute,
    };
    if resolved.to_str().is_some() {
        return Ok(());
    }
    Err(UpstrokeError::Refused {
        message: format!(
            "the default private root {} is not valid UTF-8 once resolved ({}); a schema-4 run \
             records its private half and execution root as text, so it would record another \
             path than this one. Nothing was locked or created: run upstroke with a home \
             directory whose path is valid UTF-8",
            root.display(),
            resolved.display()
        ),
    })
}

fn authorized_private_root(configured: &Path) -> Result<PathBuf, UpstrokeError> {
    let metadata = match std::fs::symlink_metadata(configured) {
        Ok(metadata) => metadata,
        Err(source) => {
            return Err(UpstrokeError::Io {
                path: configured.to_path_buf(),
                source,
            });
        }
    };
    let canonical = std::fs::canonicalize(configured).map_err(|source| UpstrokeError::Io {
        path: configured.to_path_buf(),
        source,
    })?;
    if !metadata.is_dir() && !canonical.is_dir() {
        return Err(UpstrokeError::Refused {
            message: format!(
                "the authorized private root {} is not a directory; every run's private half \
                 lives at <root>/runs/<run_id> and the root is checked read-only before any lock",
                configured.display()
            ),
        });
    }
    // A schema-4 run records its private half and its execution root, both of which hang from
    // this root by ASCII names, as text in its owner record and `run_started`. A root no string
    // spells exactly would be recorded as some other path and leave a run no resume can find,
    // so it is refused here, before any lock and before anything of the run exists
    // (CODING_STANDARDS §8: a lossy display string is never identity).
    if canonical.to_str().is_none() {
        return Err(UpstrokeError::Refused {
            message: format!(
                "the authorized private root {} is not valid UTF-8 once resolved; a schema-4 run \
                 records its private half and execution root as text, so it would record another \
                 path than this one. Nothing was locked or created: choose a private root whose \
                 path is valid UTF-8",
                canonical.display()
            ),
        });
    }
    Ok(canonical)
}

#[cfg(test)]
mod tests;
