use std::path::{Path, PathBuf};

use crate::config::{self, Budgets};
use crate::engine::options::Harness;
use crate::engine::preflight::gates_differ;
use crate::engine::report::RunOutcome as ReportedOutcome;
use crate::error::UpstrokeError;
use crate::events::{self, GateSummary, RunOutcome};
use crate::gates::{self, ShellGate, ShellKind};
use crate::ir::Plan;
use crate::rundir::RunPaths;
use crate::runner::container::resolve::{
    MountContext, MountExclusion, RepositoryGit, canonical_spelling, mount_label, refuse_excluded,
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
) -> Result<(), UpstrokeError> {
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

fn checkout_mount_context(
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
    let context = MountContext::bind(
        repo_root,
        RepositoryGit {
            git_dir: &git_dir,
            common_dir: &common_dir,
        },
        private_root,
    )?;
    // The program follows a link in `runs`, so what it leads to is a run's private half that lies
    // outside every entry the context has.
    let linked_runs = linked_entries(&private_root.join("runs"))?
        .iter()
        .map(|link| canonical_spelling(link))
        .collect();
    Ok(context.withholding(LINKED_RUN, linked_runs))
}

const LINKED_RUN: MountExclusion = MountExclusion::PrivateEntry(
    "a run's private half, which a link in the private root's `runs` names",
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
