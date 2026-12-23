use std::path::{Path, PathBuf};

use crate::config::RunnerSelection;
use crate::error::UpstrokeError;
use crate::rundir::FALLBACK_ROOT_NAME;
use crate::runner::container::resolve::{MountContext, resolve_container};
use crate::runner::container::runtime::ContainerRuntime;
use crate::runner::policy::{resolve_host, runner_policy_sha256};
use crate::topology::events::{IncarnationId, RunnerKind, RunnerPolicy};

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
/// in the home folder that HOME or USERPROFILE names. A new run never uses the
/// fallback of [`crate::rundir::default_private_root`] instead, because other
/// local users can write in the temporary folder it names and so make that
/// folder first. A resume given no private root does not go on in it either,
/// unless today's home itself leads there: [`refuse_unsafe_recorded_root`]
/// refuses a run whose log records it.
///
/// # Errors
///
/// [`UpstrokeError::Refused`] when neither HOME nor USERPROFILE is set.
pub fn home_private_root() -> Result<PathBuf, UpstrokeError> {
    crate::util::user_upstroke_dir().ok_or_else(|| UpstrokeError::Refused {
        message: "neither HOME nor USERPROFILE is set, so this run has no private folder for \
                  its worktrees and logs. Set HOME and run it again. Nothing was locked or \
                  created."
            .to_owned(),
    })
}

/// Refuse to go on with a run in the folder its log records, when that is not
/// a folder the user can trust. `private_dir` is the private half the log
/// records, `<root>/runs/<run_id>`, and the root is what is judged. Refused are
/// the fallback of [`crate::rundir::default_private_root`], because other local
/// users can make that folder first; a folder that is gone, because it would be
/// made again where the user did not choose it today; and on Unix a folder that
/// another user owns, or can replace as the owner of the link to it or of a
/// folder above it. The superuser may own that link and those folders, but not
/// the root itself.
///
/// Today's home comes first and is never refused, because it is the caller's
/// own choice, wherever its links lead. The recorded root is compared with it
/// as the log spells it, without resolving it: another user's link can lead to
/// the user's own home folder now and be turned elsewhere later.
///
/// On Windows no owner is read, because the temporary folder there is the
/// user's own. This function only reads.
///
/// # Errors
///
/// [`UpstrokeError::Refused`] when the recorded root is one of the three, and
/// [`UpstrokeError::Io`] when a read fails for another reason than a missing
/// file.
pub fn refuse_unsafe_recorded_root(run_id: &str, private_dir: &Path) -> Result<(), UpstrokeError> {
    refuse_recorded_root(
        run_id,
        private_dir,
        &Today {
            home_root: crate::util::user_upstroke_dir(),
            temporary: std::env::temp_dir(),
            #[cfg(unix)]
            user: process_user(),
        },
    )
}

/// What a recorded root is judged against: the private root today's home gives,
/// the system's temporary folder and the user this process runs as.
struct Today {
    home_root: Option<PathBuf>,
    temporary: PathBuf,
    #[cfg(unix)]
    user: u32,
}

/// Why a run is not continued in the root its log records.
#[derive(Debug, PartialEq, Eq)]
enum UnsafeRoot {
    Shared,
    Gone,
    #[cfg(unix)]
    Foreign {
        entry: PathBuf,
        owner: u32,
        user: u32,
    },
}

impl UnsafeRoot {
    fn refusal(&self, run_id: &str, recorded: &Path) -> UpstrokeError {
        let why = match self {
            Self::Shared => "It is the folder that upstroke used when neither HOME nor \
                             USERPROFILE was set, and other local users can make that folder first"
                .to_owned(),
            Self::Gone => "That folder does not exist, and it is not made again, because it is \
                           not the one today's home gives"
                .to_owned(),
            #[cfg(unix)]
            Self::Foreign { entry, owner, user } => format!(
                "{} belongs to another user: its owner is user number {owner}, and this process \
                 runs as user number {user}",
                entry.display()
            ),
        };
        UpstrokeError::Refused {
            message: format!(
                "the log of run `{run_id}` records {} as the folder for its worktrees and logs. \
                 {why}. The run is not continued there and nothing was written there. Start a new \
                 run with HOME set, or, if this run was started with another HOME set, set that \
                 HOME and resume it again.",
                recorded.display()
            ),
        }
    }
}

fn refuse_recorded_root(
    run_id: &str,
    private_dir: &Path,
    today: &Today,
) -> Result<(), UpstrokeError> {
    let recorded = recorded_root(run_id, private_dir)?;
    match judge_recorded_root(&recorded, today)? {
        None => Ok(()),
        Some(found) => Err(found.refusal(run_id, &recorded)),
    }
}

/// The root a recorded private half hangs from: what is before `runs/<run_id>`,
/// or the recorded path itself when it does not end in those two.
fn recorded_root(run_id: &str, private_dir: &Path) -> Result<PathBuf, UpstrokeError> {
    let absolute = absolute(private_dir)?;
    let mut components = absolute.components();
    let mut ends_in = |name: &str| {
        components
            .next_back()
            .is_some_and(|component| component.as_os_str() == name)
    };
    if ends_in(run_id) && ends_in("runs") {
        return Ok(components.as_path().to_path_buf());
    }
    Ok(absolute)
}

fn judge_recorded_root(
    recorded: &Path,
    today: &Today,
) -> Result<Option<UnsafeRoot>, UpstrokeError> {
    if let Some(home_root) = &today.home_root {
        if is_todays_home(recorded, &absolute(home_root)?)? {
            return Ok(None);
        }
    }
    if recorded
        .file_name()
        .is_some_and(|name| name.eq_ignore_ascii_case(FALLBACK_ROOT_NAME))
    {
        return Ok(Some(UnsafeRoot::Shared));
    }
    let Some(resolved) = unless_missing(recorded, std::fs::canonicalize(recorded))? else {
        return Ok(Some(UnsafeRoot::Gone));
    };
    // Any error means another folder here. Another user can make the fallback a link that cannot
    // be resolved, and that must not stop the resume of a run that was never in it.
    let fallback = std::fs::canonicalize(today.temporary.join(FALLBACK_ROOT_NAME));
    if fallback.is_ok_and(|fallback| fallback == resolved) {
        return Ok(Some(UnsafeRoot::Shared));
    }
    #[cfg(unix)]
    let found = foreign_entry(recorded, &resolved, today.user, owner_of)?;
    #[cfg(not(unix))]
    let found = None;
    Ok(found)
}

/// Whether the recorded root is the one today's home gives, as it is spelled or
/// with its links resolved. The recorded root is not resolved, for the reason
/// [`refuse_unsafe_recorded_root`] gives.
fn is_todays_home(recorded: &Path, home_root: &Path) -> Result<bool, UpstrokeError> {
    if recorded == home_root {
        return Ok(true);
    }
    let resolved = unless_missing(home_root, std::fs::canonicalize(home_root))?;
    Ok(resolved.is_some_and(|resolved| resolved == recorded))
}

fn absolute(path: &Path) -> Result<PathBuf, UpstrokeError> {
    std::path::absolute(path).map_err(|source| UpstrokeError::Io {
        path: path.to_path_buf(),
        source,
    })
}

/// What a read of `path` found, or `None` when nothing is there.
fn unless_missing<T>(path: &Path, read: std::io::Result<T>) -> Result<Option<T>, UpstrokeError> {
    match read {
        Ok(found) => Ok(Some(found)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(source) => Err(UpstrokeError::Io {
            path: path.to_path_buf(),
            source,
        }),
    }
}

/// The first entry another user could use to choose what the run writes to: the
/// resolved root itself, the recorded root as it is spelled, or a folder above
/// either. An entry that goes missing while it is read makes the root gone.
#[cfg(unix)]
fn foreign_entry(
    recorded: &Path,
    resolved: &Path,
    user: u32,
    owner_of: impl Fn(&Path) -> std::io::Result<u32>,
) -> Result<Option<UnsafeRoot>, UpstrokeError> {
    let judge = |entry: &Path,
                 may_own: fn(u32, u32) -> bool|
     -> Result<Option<UnsafeRoot>, UpstrokeError> {
        let Some(owner) = unless_missing(entry, owner_of(entry))? else {
            return Ok(Some(UnsafeRoot::Gone));
        };
        Ok((!may_own(owner, user)).then(|| UnsafeRoot::Foreign {
            entry: entry.to_path_buf(),
            owner,
            user,
        }))
    };
    if let Some(found) = judge(resolved, may_own_the_root)? {
        return Ok(Some(found));
    }
    for entry in recorded.ancestors().chain(resolved.ancestors().skip(1)) {
        if let Some(found) = judge(entry, may_own_the_way)? {
            return Ok(Some(found));
        }
    }
    Ok(None)
}

/// The superuser's number on every Unix.
#[cfg(unix)]
const SUPERUSER: u32 = 0;

/// The root holds what the run writes, so it must be the user's own.
#[cfg(unix)]
fn may_own_the_root(owner: u32, user: u32) -> bool {
    owner == user
}

/// An entry on the way to the root may also be the superuser's, as `/` and
/// `/home` are.
#[cfg(unix)]
fn may_own_the_way(owner: u32, user: u32) -> bool {
    owner == user || owner == SUPERUSER
}

/// The owner of `entry` itself, read without following a link.
#[cfg(unix)]
fn owner_of(entry: &Path) -> std::io::Result<u32> {
    use std::os::unix::fs::MetadataExt as _;
    std::fs::symlink_metadata(entry).map(|metadata| metadata.uid())
}

#[cfg(unix)]
fn process_user() -> u32 {
    // SAFETY: `geteuid` takes no arguments, reads no memory of this process's, and always succeeds
    // (POSIX.1-2008); it only reports the calling process's effective user id.
    unsafe { libc::geteuid() }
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
