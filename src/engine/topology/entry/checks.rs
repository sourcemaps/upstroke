use std::path::{Path, PathBuf};

use crate::config::{self, Budgets};
use crate::engine::options::Harness;
use crate::engine::preflight::gates_differ;
use crate::engine::report::RunOutcome as ReportedOutcome;
use crate::error::UpstrokeError;
use crate::events::{self, GateSummary, RunOutcome};
use crate::gates::{self, ShellGate, ShellKind};
use crate::ir::Plan;
use crate::rundir::{self, RunPaths};
use crate::runner::container::resolve::{
    MountContext, MountExclusion, RepositoryGit, canonical, mount_label, refuse_excluded,
    refuse_recorded_targets,
};
use crate::topology::events::RunStarted4;
use crate::topology::fold::FrozenInputs;
use crate::validate::{CapturedInputs, ValidateOptions};
use crate::workspace::Workspace;
use crate::workspace_manager::WorkspaceManager;

use super::super::identity::SlotLimits;
use super::super::recover::RootDerived;
use super::super::select::Ceiling;

pub(super) fn reported_outcome(outcome: &RunOutcome) -> ReportedOutcome {
    match outcome {
        RunOutcome::Complete => ReportedOutcome::Complete,
        RunOutcome::Parked => ReportedOutcome::Parked,
        RunOutcome::Halted => ReportedOutcome::Halted,
        RunOutcome::BudgetExceeded => ReportedOutcome::BudgetExceeded,
    }
}

pub(super) fn one_spelling(
    include: &Path,
    manager: &WorkspaceManager,
) -> Result<(), UpstrokeError> {
    if include == manager.common_git_dir() {
        return Ok(());
    }
    Err(UpstrokeError::Refused {
        message: format!(
            "the recorded-objects include names the managed repository's common directory as \
             {}, and the workspace manager registers and verifies every slot against {}. A \
             role's `.git` file is spelled from the second and the include's conditions from the \
             first, so the two must be one spelling; that they differ is a defect, not a refusal \
             of this layout. No role was started",
            include.display(),
            manager.common_git_dir().display()
        ),
    })
}

pub(super) fn hold_recorded_execution_root(
    root: &RootDerived,
    manager: &WorkspaceManager,
) -> Result<(), UpstrokeError> {
    let recorded = &root.started().execution_root;
    if Path::new(recorded) == manager.execution_root() {
        return Ok(());
    }
    Err(UpstrokeError::Refused {
        message: format!(
            "run `{}` records its execution root as {recorded}, and the workspace manager derives \
             {} for it today, from the canonical private root {} and the repository's effective \
             common directory {}. Every slot, intent, snapshot and staging directory the run owns \
             is under the root it recorded, and recovery and finalization act only on what their \
             manager's root holds, so a resume never adopts another root: nothing was published, \
             recovered, reclaimed or created. Resume it under the Git environment it started \
             under, whose common directory derives the root it recorded",
            root.run_id(),
            manager.execution_root().display(),
            manager.private_root().display(),
            manager.common_git_dir().display()
        ),
    })
}

pub(super) fn gate_summary(gate: &ShellGate) -> GateSummary {
    GateSummary {
        name: gate.name.clone(),
        cmd: gate.cmd.clone(),
        timeout: gate.timeout,
        shell: gate.shell,
    }
}

pub(super) fn confirm_unchanged(
    validate_opts: &ValidateOptions,
    captured: &CapturedInputs,
    worktree_git_dir: &Path,
) -> Result<(), UpstrokeError> {
    let lease = crate::rundir::worktree_lock_file(worktree_git_dir);
    refuse_the_lease_among(&captured.paths(), &lease, found_by_opening)?;
    if CapturedInputs::capture(validate_opts) == *captured {
        return Ok(());
    }
    Err(UpstrokeError::Refused {
        message: format!(
            "{} changed between the checks this run passed before the worktree lock and the \
             lock itself; refusing to create a run from inputs other than the ones it checked",
            captured
                .paths()
                .iter()
                .map(|path| path.display().to_string())
                .collect::<Vec<_>>()
                .join(", ")
        ),
    })
}

/// Compares each input with the worktree lease using `find`. Returns a lease lookup error, and
/// refuses a match or an input lookup error that [`permitted`] does not name.
pub(super) fn refuse_the_lease_among<T: PartialEq>(
    inputs: &[PathBuf],
    lease: &Path,
    find: impl Fn(&Path) -> std::io::Result<T>,
) -> Result<(), UpstrokeError> {
    let held = find(lease).map_err(|source| UpstrokeError::Io {
        path: lease.to_path_buf(),
        source,
    })?;
    for input in inputs {
        let message = match find(input) {
            Ok(found) if found == held => format!(
                "input `{}` matches the worktree lease at `{}` under this platform's comparison. \
                 On Unix, reading it can release the lock this command holds. The input and lease \
                 must compare as distinct on this platform. This command started no worker and \
                 made no run folder",
                input.display(),
                lease.display()
            ),
            Err(error) if !permitted(&error) => format!(
                "could not compare `{}` with the worktree lease at `{}` ({error})",
                input.display(),
                lease.display()
            ),
            Ok(_) | Err(_) => continue,
        };
        return Err(UpstrokeError::Refused { message });
    }
    Ok(())
}

/// Whether the input check permits this lookup error. Closing another descriptor for the same file can
/// release a POSIX process-owned lock.
#[cfg(unix)]
fn permitted(error: &std::io::Error) -> bool {
    use std::io::ErrorKind;
    let kind = error.kind();
    // Rust 1.85 has the last two kinds but doesn't let a program name them.
    matches!(
        kind,
        ErrorKind::NotFound | ErrorKind::PermissionDenied | ErrorKind::NotADirectory
    ) || error.raw_os_error() == Some(libc::EILSEQ)
        || ["FilesystemLoop", "InvalidFilename"].contains(&format!("{kind:?}").as_str())
}

/// Windows permits all input lookup errors.
#[cfg(not(unix))]
fn permitted(_: &std::io::Error) -> bool {
    true
}

/// Looks up the file's device and inode.
#[cfg(unix)]
fn found_by_opening(path: &Path) -> std::io::Result<(u64, u64)> {
    use std::os::unix::fs::MetadataExt as _;
    std::fs::metadata(path).map(|found| (found.dev(), found.ino()))
}

/// Looks up the canonical pathname.
#[cfg(not(unix))]
fn found_by_opening(path: &Path) -> std::io::Result<PathBuf> {
    std::fs::canonicalize(path)
}

pub(in crate::engine::topology) fn frozen_inputs(
    paths: &RunPaths,
    started: &RunStarted4,
) -> Result<FrozenInputs, UpstrokeError> {
    let plan_path = paths.plan_json();
    let bytes = crate::util::read_file_bounded(&plan_path).map_err(|source| UpstrokeError::Io {
        path: plan_path.clone(),
        source,
    })?;
    let digest = events::normalized_plan_digest(&bytes);
    if digest != started.normalized_plan_digest {
        return Err(UpstrokeError::Refused {
            message: format!(
                "the frozen plan {} digests to `{digest}`, and run `{}` recorded `{}`; a resume \
                 adopts only the plan its run was created with",
                plan_path.display(),
                started.run_id,
                started.normalized_plan_digest
            ),
        });
    }
    let plan: Plan = serde_json::from_slice(&bytes).map_err(|error| UpstrokeError::Parse {
        message: format!("{}: {error}", plan_path.display()),
    })?;
    Ok(FrozenInputs {
        plan,
        normalized_plan_digest: digest,
    })
}

pub(super) fn compare_recorded_limits(
    config: &config::Config,
    started: &RunStarted4,
    warnings: &mut Vec<String>,
) {
    let recorded = &started.limits;
    for (key, today, kept) in [
        ("max_parallel", config.max_parallel, recorded.max_parallel),
        (
            "max_merge_repairs",
            config.max_merge_repairs,
            recorded.max_merge_repairs,
        ),
    ] {
        if today != kept {
            warnings.push(format!(
                "[engine] `{key} = {today}` differs from the `{key} = {kept}` run `{}` recorded; \
                 a run keeps the limits it started with, so this resume continues at {kept}",
                started.run_id
            ));
        }
    }
}

/// A run keeps the gates it recorded, and its resume says how today's config differs, as the
/// sequential resume does (`preflight::gates_differ`, DESIGN §17). Today's gates are the ones a
/// fresh run would take: the config's `[[gates]]` under its shell, or, with none, the gates
/// derived from the repository's shape (`validate::analyze_captured`).
pub(super) fn compare_recorded_gates(
    config: &config::Config,
    repo_root: &Path,
    started: &RunStarted4,
    warnings: &mut Vec<String>,
) {
    let today: Vec<GateSummary> = match &config.gates {
        Some(configured) => configured
            .iter()
            .map(|gate| GateSummary {
                name: gate.name.clone(),
                cmd: gate.cmd.clone(),
                timeout: gate.timeout,
                shell: config.shell,
            })
            .collect(),
        None => gates::derive(repo_root, config.shell)
            .iter()
            .map(gate_summary)
            .collect(),
    };
    if let Some(difference) = gates_differ(&started.gate_cmds, &today) {
        warnings.push(difference);
    }
}

pub(super) fn recorded_shell(
    run_id: &str,
    recorded: ShellKind,
    today: ShellKind,
    warnings: &mut Vec<String>,
) -> ShellKind {
    if today != recorded {
        warnings.push(format!(
            "[engine] `shell = {today}` differs from the `shell = {kept}` run `{run_id}` \
             recorded; a run keeps the shell it started with, so this resume's pre-flight \
             probes `{kept}`",
            today = today.program(),
            kept = recorded.program(),
        ));
    }
    recorded
}

pub(super) fn resumed_slot_limits(
    config: &config::Config,
    recorded_width: u32,
) -> Result<SlotLimits, UpstrokeError> {
    SlotLimits::new(
        config.explicit_max_per_agent.unwrap_or(recorded_width),
        config.explicit_max_per_pool.unwrap_or(recorded_width),
    )
}

pub(super) fn mount_context(
    selection: &config::RunnerSelection,
    repo_root: &Path,
    private_root: &Path,
) -> Result<MountContext, UpstrokeError> {
    if selection.mounts.is_empty() {
        return Ok(MountContext::unbound());
    }
    checkout_mount_context(repo_root, private_root)
}

pub(super) fn refuse_recorded_mount_targets(started: &RunStarted4) -> Result<(), UpstrokeError> {
    refuse_recorded_targets(&started.runner.mounts).map_err(|(mount, reason)| {
        UpstrokeError::Refused {
            message: format!(
                "run `{}` records the mount {}, which no container of this resume may receive: \
                 {reason}. A fresh run refuses that target, and so does every use of the \
                 record; nothing was published, locked or written",
                started.run_id,
                mount_label(&mount.source, &mount.target)
            ),
        }
    })
}

pub(super) fn refuse_withheld_recorded_mounts(
    started: &RunStarted4,
    repo_root: &Path,
    private_root: &Path,
) -> Result<(), UpstrokeError> {
    if started.runner.mounts.is_empty() {
        return Ok(());
    }
    let context = checkout_mount_context(repo_root, private_root)?;
    for mount in &started.runner.mounts {
        if let Err(reason) = refuse_excluded(Path::new(&mount.source), context.excluded()) {
            return Err(UpstrokeError::Refused {
                message: format!(
                    "run `{}` records the mount {}, which no container of this resume may \
                     receive: {reason}. A run keeps the mounts it started with, so it cannot \
                     continue while that holds; nothing was published, locked or written",
                    started.run_id,
                    mount_label(&mount.source, &mount.target)
                ),
            });
        }
    }
    Ok(())
}

pub(super) fn checkout_mount_context(
    repo_root: &Path,
    private_root: &Path,
) -> Result<MountContext, UpstrokeError> {
    let workspace = Workspace::open(repo_root)?;
    let git_dir = workspace.worktree_git_dir()?;
    let common_dir = effective_common_dir(
        workspace.root(),
        &git_dir,
        std::env::var_os(crate::workspace_manager::COMMON_DIR).as_deref(),
    )?;
    // From the folder Git gave its answer for.
    let spelled_git = spelled_git_paths(
        workspace.root(),
        &git_dir,
        std::env::var_os("GIT_DIR").as_deref(),
    )?;
    // The program follows a link in `runs`, so what it leads to is a run's private half that lies
    // outside every entry the context has.
    let linked_runs = linked_entries(&private_root.join("runs"))?;
    let mut context = MountContext::bind(
        repo_root,
        RepositoryGit {
            git_dir: &git_dir,
            common_dir: &common_dir,
        },
        private_root,
    )?
    // Git's answer has every link resolved, so it names none of those on the way to it.
    .withholding(MountExclusion::AuthoritativeGit, &spelled_git)?
    .withholding(LINKED_RUN, &linked_runs)?;
    // A resumed run gives its private root resolved, as its record holds it, while the program
    // reads the operator's settings by today's spelling, which may go through links.
    let todays_root = rundir::default_private_root();
    if todays_root != private_root {
        let linked_runs = linked_entries(&todays_root.join("runs"))?;
        context = context
            .withholding_private_root(&todays_root)?
            .withholding(LINKED_RUN, &linked_runs)?;
    }
    // The program reads a run's event log through a link in the checkout's own `runs` too.
    let linked_logs = linked_entries(&rundir::runs_root(repo_root))?;
    context.withholding(LINKED_EVENT_LOG, &linked_logs)
}

const LINKED_RUN: MountExclusion = MountExclusion::PrivateEntry(
    "a run's private half, which a link in the private root's `runs` names",
);

const LINKED_EVENT_LOG: MountExclusion = MountExclusion::PrivateEntry(
    "a run's event log, which a link in the checkout's `.upstroke/runs` names",
);

/// The paths of the direct entries of `directory` that are links, by the listing's own file type,
/// which follows nothing and counts a Windows junction as a link.
///
/// A directory that does not exist has no entries, and an entry that vanishes during the listing
/// counts as none.
///
/// # Errors
///
/// [`UpstrokeError::Io`] for `directory` when it cannot be listed to its end, or for an entry
/// whose type cannot be read, so that a partial listing never reads as a complete one.
fn linked_entries(directory: &Path) -> Result<Vec<PathBuf>, UpstrokeError> {
    let unlisted = |source| UpstrokeError::Io {
        path: directory.to_path_buf(),
        source,
    };
    let entries = match std::fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(unlisted(error)),
    };
    let mut links = Vec::new();
    for entry in entries {
        let entry = entry.map_err(unlisted)?;
        match entry.file_type() {
            Ok(kind) if kind.is_symlink() => links.push(entry.path()),
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(source) => {
                return Err(UpstrokeError::Io {
                    path: entry.path(),
                    source,
                });
            }
        }
    }
    Ok(links)
}

pub(super) fn effective_common_dir(
    checkout: &Path,
    git_dir: &Path,
    inherited: Option<&std::ffi::OsStr>,
) -> Result<PathBuf, UpstrokeError> {
    if let Some(value) = inherited {
        return Ok(checkout.join(value));
    }
    let record = git_dir.join("commondir");
    match std::fs::read_to_string(&record) {
        Ok(text) => Ok(git_dir.join(text.trim_end_matches(['\n', '\r']))),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(git_dir.to_path_buf()),
        Err(source) => Err(UpstrokeError::Io {
            path: record,
            source,
        }),
    }
}

/// The way from `start` to Git's directory as the checkout spells it: the pointer Git follows and
/// the path that pointer gives. `git_dir` is Git's own answer, which names no link on the way, and
/// `inherited` is the value of `GIT_DIR`, which Git takes instead of looking for a `.git`.
///
/// # Errors
///
/// [`UpstrokeError::Io`] for a path that cannot be resolved, examined or read.
/// [`UpstrokeError::Refused`] for a pointer whose text gives no path, and when no pointer leads to
/// Git's answer, so that a way that was not found never reads as one without links.
pub(super) fn spelled_git_paths(
    start: &Path,
    git_dir: &Path,
    inherited: Option<&std::ffi::OsStr>,
) -> Result<[PathBuf; 2], UpstrokeError> {
    let resolve = |path: &Path| {
        canonical(path).map_err(|source| UpstrokeError::Io {
            path: path.to_path_buf(),
            source,
        })
    };
    let start = resolve(start)?;
    let answer = resolve(git_dir)?;
    let pointers: Vec<PathBuf> = match inherited {
        Some(value) => vec![start.join(value)],
        None => start
            .ancestors()
            .map(|folder| folder.join(".git"))
            .collect(),
    };
    for pointer in pointers {
        let Some(path) = pointed_path(&pointer)? else {
            continue;
        };
        // A path that does not resolve is not Git's answer, which does.
        if canonical(&path).is_ok_and(|resolved| resolved == answer) {
            return Ok([pointer, path]);
        }
    }
    let missed = if inherited.is_some() {
        "the inherited `GIT_DIR` does not lead to it"
    } else {
        "no `.git` in that folder or one above it leads to it"
    };
    Err(UpstrokeError::Refused {
        message: format!(
            "from {} Git answers with the directory {}, and {missed}, so the links on the way \
             there are not known and whether a mount holds one cannot be decided",
            start.display(),
            answer.display()
        ),
    })
}

/// The path that `pointer` gives for Git's directory, as it is spelled: the pointer itself where it
/// is a folder, and what its text names where it is a file. `None` where nothing is there, or
/// something that is neither, which Git passes over as well.
fn pointed_path(pointer: &Path) -> Result<Option<PathBuf>, UpstrokeError> {
    let unread = |source| UpstrokeError::Io {
        path: pointer.to_path_buf(),
        source,
    };
    let kind = match std::fs::metadata(pointer) {
        Ok(metadata) => metadata.file_type(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(unread(error)),
    };
    if kind.is_dir() {
        return Ok(Some(pointer.to_path_buf()));
    }
    if !kind.is_file() {
        return Ok(None);
    }
    let bytes = crate::util::read_file_bounded(pointer).map_err(unread)?;
    let Some(mut text) = bytes.strip_prefix(b"gitdir: ") else {
        return Err(UpstrokeError::Refused {
            message: format!(
                "{} is to name Git's directory, and it does not begin with `gitdir: `",
                pointer.display()
            ),
        });
    };
    while let [rest @ .., b'\n' | b'\r'] = text {
        text = rest;
    }
    let named = path_of_bytes(text).map_err(|error| UpstrokeError::Refused {
        message: format!(
            "{} is to name Git's directory, and its text is not valid UTF-8: {error}",
            pointer.display()
        ),
    })?;
    // Git reads a relative text from the folder the pointer stands in, also where the pointer is a
    // link to a file elsewhere.
    Ok(Some(match pointer.parent() {
        Some(folder) => folder.join(named),
        None => named,
    }))
}

/// The path these bytes spell. On Unix that is any bytes. Elsewhere it has to be UTF-8, because a
/// lossy reading would name another path.
#[cfg(unix)]
fn path_of_bytes(bytes: &[u8]) -> Result<PathBuf, std::str::Utf8Error> {
    use std::os::unix::ffi::OsStrExt as _;

    Ok(PathBuf::from(std::ffi::OsStr::from_bytes(bytes)))
}

/// See the Unix half.
#[cfg(not(unix))]
fn path_of_bytes(bytes: &[u8]) -> Result<PathBuf, std::str::Utf8Error> {
    std::str::from_utf8(bytes).map(PathBuf::from)
}

pub(super) fn refuse_unshareable_width(
    width: u32,
    harness: &Harness<'_>,
) -> Result<(), UpstrokeError> {
    if width <= 1 || harness.adapters.shared().is_some() {
        return Ok(());
    }
    Err(UpstrokeError::Refused {
        message: format!(
            "`max_parallel = {width}` runs pipelines on threads of their own, and the adapter \
             source this command was given cannot be shared across threads; nothing was \
             locked or created. Run at `max_parallel = 1`, or pass a source whose \
             `AdapterSource::shared` answers"
        ),
    })
}

pub(super) fn ceiling_of(
    flag: Option<f64>,
    configured: &Budgets,
) -> Result<Ceiling, UpstrokeError> {
    if let Some(limit) = flag {
        config::check_budget("--budget", limit)
            .map_err(|message| UpstrokeError::Refused { message })?;
    }
    Ok(Ceiling {
        run_usd: flag.or(configured.run_usd),
        task_usd: configured.task_usd,
    })
}
