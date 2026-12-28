mod case_policy;
mod checks;
mod drive;

use self::case_policy::hold_recorded_case_policy;
pub(super) use self::checks::frozen_inputs;
use self::checks::{
    ceiling_of, compare_recorded_gates, compare_recorded_limits, confirm_unchanged, gate_summary,
    hold_recorded_execution_root, mount_context, one_spelling, recorded_shell,
    refuse_recorded_mount_targets, refuse_unshareable_width, refuse_withheld_recorded_mounts,
    resumed_slot_limits,
};
use self::drive::{Driving, FreshRecord, finish, fresh_record};

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use crate::agent::antigravity;
use crate::config::{self, EngineLimits, OnTaskFailure};
use crate::engine::options::{Harness, ResumeOptions, RunOptions};
use crate::engine::preflight::normalized_plan_bytes;
use crate::engine::report::RunReport;
use crate::error::UpstrokeError;
use crate::events::{self, GateSummary};
use crate::gates::{self, ShellGate, ShellKind};
use crate::interaction::{self, InteractionMode, Notifier};
use crate::ir::QuestionId;
use crate::review::{self, ReviewPlan};
use crate::rundir::{self, RepoKey, RunPaths, WorktreeLock};
use crate::runner::Runner;
use crate::runner::container::env::ContainerEnvironment;
use crate::runner::container::exec::{ContainerRunner, RunIdentity};
use crate::runner::container::resolve::{InspectionRefusal, RepositoryGit};
use crate::runner::container::runtime::{
    ContainerRuntime, ContainerTrace, LockProbe, RuntimeError,
};
use crate::runner::container::view::RoleGitView;
use crate::runner::host::{HostEnvironment, HostRunner, ManagedRepository, ObjectGraph};
use crate::topology::events::{IncarnationId, RunStarted4, RunnerKind, RunnerPolicy};
use crate::topology::fold::FrozenInputs;
use crate::topology::schema::{
    MAX_READABLE_SCHEMA, ReaderSelection, probe_header, select_for_schema,
};
use crate::validate::{self, Analysis, CapturedInputs, ValidateOptions};
use crate::workspace::Workspace;
use crate::workspace_manager::WorkspaceManager;

use super::create::{ProbePair, Request, RunnerProbes, create_run};
use super::identity::{InvocationLedger, SlotLimits};
use super::preflight::{RunPreflight, refuse_unusable_profiles};
use super::prelock::{self, PreLock, PreLockChecked, RunnerResolved};
use super::profiled::profiled;
use super::recover::{
    RecordsVerified, ResumeSeams, RootDerived, recover_verified, verify_for_recovery,
};
use super::run::TopologyRun;
use super::seams::{IdSource, NoTopologyHooks, RealIds, SystemClock, TopologyHooks};
use super::select::Ceiling;
use super::start_check::start_checked;
use super::startup::{CensusInputs, WorktreeLocked, startup_census};

pub struct FreshPrepared {
    validate_opts: ValidateOptions,
    captured: CapturedInputs,
    analysis: Analysis,
    review_plan: ReviewPlan,
    agents: Vec<String>,
    gate_cmds: Vec<GateSummary>,
    mode: InteractionMode,
    notifiers: Vec<&'static dyn Notifier>,
    ceiling: Ceiling,
    slots: SlotLimits,
    authorization: Authorization,
    image_environment: Option<Vec<(String, String)>>,
    warnings: Vec<String>,
}

pub struct FreshLeased {
    prepared: FreshPrepared,
    workspace: Workspace,
    worktree_git_dir: PathBuf,
    worktree: WorktreeLock,
    hooks: NoTopologyHooks,
}

enum Authorization {
    Checked(PreLockChecked),
    Pending {
        resolved: RunnerResolved,
        ids: DrawnIds,
        root: PathBuf,
    },
}

struct DrawnIds {
    run_id: String,
    incarnation: IncarnationId,
    pid: u32,
}

impl DrawnIds {
    fn draw(ids: &dyn IdSource) -> Self {
        Self {
            run_id: ids.run_id(),
            incarnation: ids.incarnation(),
            pid: ids.pid(),
        }
    }
}

impl IdSource for DrawnIds {
    fn run_id(&self) -> String {
        self.run_id.clone()
    }

    fn incarnation(&self) -> IncarnationId {
        self.incarnation.clone()
    }

    fn pid(&self) -> u32 {
        self.pid
    }

    fn question_id(&self) -> QuestionId {
        RealIds.question_id()
    }
}

impl Authorization {
    fn runner_policy(&self) -> &RunnerPolicy {
        match self {
            Self::Checked(checked) => checked.runner_policy(),
            Self::Pending { resolved, .. } => resolved.runner_policy(),
        }
    }
}

pub fn prepare_fresh(
    opts: &RunOptions,
    harness: &Harness<'_>,
) -> Result<FreshPrepared, UpstrokeError> {
    crate::workspace_manager::refuse_relative_repository_wide_names()?;
    let validate_opts = ValidateOptions {
        plan_path: opts.plan_path.clone(),
        config_path: opts.config_path.clone(),
        config_root: opts.repo_root.clone(),
        pools_path: opts.pools_path.clone(),
        engine_limits: EngineLimits::Topology,
    };
    let captured = CapturedInputs::capture(&validate_opts);
    let mut analysis = validate::analyze_captured(&captured, &validate_opts)?;
    let mut warnings = std::mem::take(&mut analysis.warnings);

    let runtime = container_runtime::for_inspection();
    let authorization = match &opts.private_root {
        Some(root) => {
            let mounts = mount_context(&analysis.config.runner, &opts.repo_root, root)?;
            Authorization::Checked(prelock::check(&PreLock {
                selection: &analysis.config.runner,
                runtime: Some(&*runtime),
                private_root: root,
                ids: &RealIds,
                mounts: &mounts,
            })?)
        }
        None => {
            let root = prelock::home_private_root()?;
            let mounts = mount_context(&analysis.config.runner, &opts.repo_root, &root)?;
            prelock::refuse_unspellable_default_root(&root)?;
            Authorization::Pending {
                resolved: prelock::resolve_runner(
                    &analysis.config.runner,
                    Some(&*runtime),
                    &mounts,
                )?,
                ids: DrawnIds::draw(&RealIds),
                root,
            }
        }
    };
    refuse_unusable_profiles(
        &analysis.config.pools,
        authorization.runner_policy(),
        opts.profile_environment(),
    )?;
    let kind = authorization.runner_policy().kind;
    let image_environment = match kind {
        RunnerKind::Host => None,
        RunnerKind::Container => Some(recorded_image_environment(
            &*runtime,
            authorization.runner_policy(),
        )?),
    };

    let review_plan = review::plan_for(
        &analysis.plan,
        &analysis.chains,
        &analysis.config,
        |id| harness.adapters.get(id).is_some(),
        &mut warnings,
    )?;
    events::validate_review_identity(&review_plan, analysis.plan.tasks.len(), &opts.plan_path)?;
    review_plan.pass_timeout()?;

    let mut agents: Vec<String> = analysis
        .chains
        .iter()
        .flat_map(|chain| chain.rungs.iter().map(|rung| rung.binding.agent.clone()))
        .chain(review_plan.agents().into_iter().map(str::to_owned))
        .collect();
    agents.sort_unstable();
    agents.dedup();

    let gate_cmds: Vec<GateSummary> = analysis.gates.iter().map(gate_summary).collect();
    if kind == RunnerKind::Host && !analysis.gates.is_empty() {
        let mut shells: Vec<ShellKind> = analysis.gates.iter().map(|gate| gate.shell).collect();
        shells.sort_unstable_by_key(|shell| shell.program());
        shells.dedup();
        for shell in shells {
            gates::shell_available(shell)?;
        }
        gates::resolve_programs(&analysis.gates, &opts.repo_root, &mut warnings)?;
    }

    refuse_unshareable_width(analysis.config.max_parallel, harness)?;
    let ceiling = ceiling_of(opts.budget_usd, &analysis.config.budgets)?;
    let slots = SlotLimits::new(analysis.config.max_per_agent, analysis.config.max_per_pool)?;
    let mode = opts.interaction.unwrap_or(analysis.config.interaction_mode);
    let notifiers = interaction::notifiers_for(&analysis.config.notify, &mut warnings);

    Ok(FreshPrepared {
        validate_opts,
        captured,
        analysis,
        review_plan,
        agents,
        gate_cmds,
        mode,
        notifiers,
        ceiling,
        slots,
        authorization,
        image_environment,
        warnings,
    })
}

impl FreshPrepared {
    #[must_use]
    pub fn private_root(&self) -> &Path {
        match &self.authorization {
            Authorization::Checked(checked) => checked.private_root(),
            Authorization::Pending { root, .. } => root,
        }
    }

    pub fn lease(self, opts: &RunOptions) -> Result<FreshLeased, UpstrokeError> {
        let mut hooks = NoTopologyHooks::new();
        let workspace = Workspace::open(&opts.repo_root)?;
        let worktree_git_dir = workspace.worktree_git_dir()?;
        let worktree =
            WorktreeLock::acquire_in_hooked(&opts.repo_root, &worktree_git_dir, hooks.rundir())?;
        Ok(FreshLeased {
            prepared: self,
            workspace,
            worktree_git_dir,
            worktree,
            hooks,
        })
    }
}

/// Refuses a run with Antigravity among its `agents`, reviewers included, if the commit `base`
/// records a repository of its own. The adapter refuses a checkout that holds a `.gitmodules`, but
/// where the checkout lacks that file Git reads it from `HEAD`, and what it says there can undo the
/// setting that keeps the Git the CLI runs out of submodules.
///
/// A resume asks again: the run may have begun before this check existed.
pub(in crate::engine) fn refuse_recorded_repositories<'a>(
    mut agents: impl Iterator<Item = &'a str>,
    workspace: &Workspace,
    base: &str,
) -> Result<(), UpstrokeError> {
    if !agents.any(|agent| agent == antigravity::ADAPTER_ID) {
        return Ok(());
    }
    match workspace.recorded_repository(base)? {
        None => Ok(()),
        Some(path) => Err(UpstrokeError::Refused {
            message: format!(
                "an Antigravity agent cannot work in this repository: its commit records `{path}` \
                 as a Git repository of its own (a submodule). The Antigravity CLI runs Git in a \
                 checkout, and Git can then start programs that a submodule's own configuration \
                 names, outside the limits upstroke sets. Upstroke cannot finish a task in such a \
                 repository with another agent either."
            ),
        }),
    }
}

impl FreshLeased {
    #[must_use]
    pub fn private_root(&self) -> &Path {
        self.prepared.private_root()
    }

    pub fn run(
        self,
        opts: &RunOptions,
        harness: &Harness<'_>,
        repository: ManagedRepository,
    ) -> Result<RunReport, UpstrokeError> {
        let Self {
            prepared:
                FreshPrepared {
                    validate_opts,
                    captured,
                    analysis,
                    review_plan,
                    agents,
                    gate_cmds,
                    mode,
                    notifiers,
                    ceiling,
                    slots,
                    authorization,
                    image_environment,
                    mut warnings,
                },
            workspace,
            worktree_git_dir,
            worktree,
            mut hooks,
        } = self;
        let checked = match authorization {
            Authorization::Checked(checked) => checked,
            Authorization::Pending {
                resolved,
                ids,
                root,
            } => resolved.authorize(&root, &ids)?,
        };
        let runtime = container_runtime::for_inspection();
        let view = RoleGitView::new(ContainerTrace::off());

        confirm_unchanged(&validate_opts, &captured)?;
        let repo_key = RepoKey::for_worktree_git_dir(&worktree_git_dir)?;
        let include_spelling = repository.common_dir().to_path_buf();
        let runner: Arc<dyn Runner> = match image_environment {
            None => Arc::new(host_runner(repository)),
            Some(base) => Arc::new(container_runner(
                checked.runner_policy(),
                RunIdentity {
                    private_root: checked.private_root().to_path_buf(),
                    run_id: checked.run_id().to_owned(),
                    run_dir: rundir::public_dir(&opts.repo_root, checked.run_id()),
                    incarnation: checked.incarnation().0.clone(),
                    repo_key: repo_key.as_str().to_owned(),
                },
                &opts.repo_root,
                RepositoryGit {
                    git_dir: &worktree_git_dir,
                    common_dir: repository.common_dir(),
                },
                base,
            )?),
        };
        let runner = start_checked(runner, harness.adapters.shared());
        let runner = profiled(runner, &analysis.config.pools);
        let census = startup_census(
            WorktreeLocked::from(worktree),
            &mut hooks,
            &CensusInputs {
                repo_root: &opts.repo_root,
                repo_key: &repo_key,
                authorized_root: checked.private_root(),
                incarnation: &checked.incarnation().0,
                runtime: &*runtime,
                liveness: &LockProbe,
                view: &view,
            },
        )?;
        let (locked, _census) = census.into_parts();

        let manager = WorkspaceManager::derive(
            &opts.repo_root,
            checked.private_root(),
            checked.run_id(),
            &checked.incarnation().0,
        )?;
        one_spelling(&include_spelling, &manager)?;
        let base_sha = workspace.head_sha_full()?;
        refuse_recorded_repositories(agents.iter().map(String::as_str), &workspace, &base_sha)?;

        let normalized_plan = normalized_plan_bytes(&analysis.plan, &opts.plan_path)?;
        let inputs = FrozenInputs {
            plan: analysis.plan.clone(),
            normalized_plan_digest: events::normalized_plan_digest(&normalized_plan),
        };
        let record = fresh_record(&FreshRecord {
            opts,
            analysis: &analysis,
            checked: &checked,
            manager: &manager,
            agents: &agents,
            gate_cmds: &gate_cmds,
            review_plan: &review_plan,
            mode,
            base_sha,
            normalized_plan_digest: &inputs.normalized_plan_digest,
        })?;

        let probes = RunnerProbes::new(
            analysis.config.shell,
            crate::agent::probe_workspace(),
            harness.adapters,
            checked.runner_policy_sha256().to_owned(),
        )
        .with_pools(&analysis.config.pools);
        let ledger = Mutex::new(InvocationLedger::new());
        let request = Request {
            repo_root: &opts.repo_root,
            repo_key,
            normalized_plan: &normalized_plan,
            inputs: inputs.clone(),
            record,
            root: &manager,
            agents: &agents,
            probes: &probes,
            refs: &manager,
            clock: &SystemClock,
            runner: &*runner,
            pair: ProbePair::grant(&ledger),
        };
        let started = create_run(checked, request, &mut hooks, &mut warnings)
            .map_err(super::create::Refused::into_error)?;

        let paths = started.paths().clone();
        let handle = started.into_handle(locked.into_lock());
        let driving = Driving {
            manager,
            runner,
            paths,
            gates: analysis.gates,
            pools: analysis.config.pools,
            caps: probes.probed_caps(),
            worker_timeout: opts.attempt_timeout,
            mode,
            wait_on_block: opts.wait_on_block.unwrap_or(analysis.config.wait_on_block),
            halts_run: analysis.config.on_task_failure == OnTaskFailure::Halt,
            slots,
        };
        let run = TopologyRun::resumed(handle, inputs, ceiling)
            .with_spend_approval(analysis.config.ask_before.frontier_escalation_over_usd)
            .with_notifiers(notifiers);
        finish(run, &driving, harness, warnings, None)
    }
}

pub struct ResumePrepared {
    root: RootDerived,
    settled: ResumeSettled,
}

pub struct ResumeVerified {
    records: RecordsVerified,
    settled: ResumeSettled,
    worktree_git_dir: PathBuf,
    repo_key: RepoKey,
    incarnation: IncarnationId,
    manager: WorkspaceManager,
    hooks: NoTopologyHooks,
}

struct ResumeSettled {
    started: RunStarted4,
    inputs: FrozenInputs,
    config: config::Config,
    shell: ShellKind,
    mode: InteractionMode,
    notifiers: Vec<&'static dyn Notifier>,
    ceiling: Ceiling,
    slots: SlotLimits,
    image_environment: Option<Vec<(String, String)>>,
    warnings: Vec<String>,
}

pub fn route_resume(opts: &ResumeOptions) -> Result<Option<RootDerived>, UpstrokeError> {
    // The full id. `resume_harness` looked it up once; a second look could lead to another run.
    let run_id = opts.run_id.as_str();
    let log = rundir::public_dir(&opts.repo_root, run_id).join(rundir::EVENT_LOG);
    let bytes = read_initial_log(&log)?;
    let Ok(header) = probe_header(&bytes) else {
        if opts.amendment.is_some() {
            return Err(UpstrokeError::Refused {
                message: format!(
                    "an amendment is a record of a schema-4 run's log, and {} is not one. \
                     No lock is held, and nothing was appended or dispatched",
                    log.display()
                ),
            });
        }
        return Ok(None);
    };
    match select_for_schema(header.schema, MAX_READABLE_SCHEMA) {
        Ok(ReaderSelection::Topology) => {}
        Ok(ReaderSelection::Legacy { .. }) => {
            if opts.amendment.is_some() {
                return Err(UpstrokeError::Refused {
                    message: format!(
                        "an amendment is a record of a schema-4 run's log, and {} is not one. \
                         No lock is held, and nothing was appended or dispatched",
                        log.display()
                    ),
                });
            }
            return Ok(None);
        }
        Err(refusal) => {
            return Err(UpstrokeError::Refused {
                message: format!("{refusal} ({})", log.display()),
            });
        }
    }

    RootDerived::derive(&opts.repo_root, run_id, opts.private_root.as_deref()).map(Some)
}

pub(super) fn read_initial_log(log: &Path) -> Result<Vec<u8>, UpstrokeError> {
    initial_log_read_fault::refuse(log)?;
    let metadata = std::fs::symlink_metadata(log).map_err(|source| UpstrokeError::Io {
        path: log.to_path_buf(),
        source,
    })?;
    if !metadata.file_type().is_file() {
        return Err(UpstrokeError::Refused {
            message: format!(
                "{} is not a regular file, so it cannot be used as an event log",
                log.display()
            ),
        });
    }
    crate::util::read_file_bounded(log).map_err(|source| UpstrokeError::Io {
        path: log.to_path_buf(),
        source,
    })
}

#[cfg(not(test))]
mod initial_log_read_fault {
    use std::path::Path;

    use crate::error::UpstrokeError;

    #[inline]
    pub(super) fn refuse(_log: &Path) -> Result<(), UpstrokeError> {
        Ok(())
    }
}

pub fn prepare_resume(
    opts: &ResumeOptions,
    harness: &Harness<'_>,
    root: RootDerived,
) -> Result<ResumePrepared, UpstrokeError> {
    crate::workspace_manager::refuse_relative_repository_wide_names()?;
    let run_id = root.run_id();
    // `root` goes on into the recovery, which uses it up, and this record is read after that.
    let started = root.started().clone();
    match std::fs::symlink_metadata(root.private_dir()) {
        Ok(metadata) if metadata.is_dir() => {}
        Err(source) if source.kind() != std::io::ErrorKind::NotFound => {
            return Err(UpstrokeError::Io {
                path: root.private_dir().to_path_buf(),
                source,
            });
        }
        // Something else stands there, or nothing does.
        looked => {
            if looked.is_err() {
                prelock::nothing_stands_at(root.private_dir())?;
            }
            return Err(UpstrokeError::Refused {
                message: format!(
                    "run `{run_id}` records its private half at {}, which is not a directory \
                     here. A resume never creates a missing private half, so nothing was \
                     published, locked or written",
                    root.private_dir().display()
                ),
            });
        }
    }

    let paths = RunPaths::from_parts(
        root.public_dir().to_path_buf(),
        root.private_dir().to_path_buf(),
    );
    let inputs = frozen_inputs(&paths, &started)?;

    let config_path = opts.config_path.clone().or_else(|| {
        started
            .config_path
            .as_ref()
            .map(|path| opts.repo_root.join(path))
    });
    let mut warnings = Vec::new();
    let config = config::load_limits(
        config_path.as_deref(),
        &opts.repo_root,
        opts.pools_path.as_deref(),
        EngineLimits::TopologyResume,
        &mut warnings,
    )?;
    compare_recorded_limits(&config, &started, &mut warnings);
    compare_recorded_gates(&config, &opts.repo_root, &started, &mut warnings);

    refuse_unshareable_width(started.limits.max_parallel, harness)?;
    refuse_recorded_mount_targets(&started)?;
    refuse_withheld_recorded_mounts(&started, &opts.repo_root, root.private_root())?;
    let image_environment = match started.runner.kind {
        RunnerKind::Host => None,
        RunnerKind::Container => Some(recorded_image_environment(
            &*container_runtime::for_inspection(),
            &started.runner,
        )?),
    };
    let ceiling = ceiling_of(opts.budget_usd, &config.budgets)?;
    let slots = resumed_slot_limits(&config, started.limits.max_parallel)?;
    let shell = recorded_shell(&started.run_id, started.shell, config.shell, &mut warnings);
    let mode = opts.interaction.unwrap_or(config.interaction_mode);
    let notifiers = interaction::notifiers_for(&config.notify, &mut warnings);

    Ok(ResumePrepared {
        root,
        settled: ResumeSettled {
            started,
            inputs,
            config,
            shell,
            mode,
            notifiers,
            ceiling,
            slots,
            image_environment,
            warnings,
        },
    })
}

impl ResumePrepared {
    pub fn verify(self, opts: &ResumeOptions) -> Result<ResumeVerified, UpstrokeError> {
        let Self { root, mut settled } = self;
        let mut hooks = NoTopologyHooks::new();

        let workspace = Workspace::open(&opts.repo_root)?;
        let worktree_git_dir = workspace.worktree_git_dir()?;
        let repo_key = RepoKey::for_worktree_git_dir(&worktree_git_dir)?;
        let incarnation = RealIds.incarnation();
        let manager = WorkspaceManager::derive(
            &opts.repo_root,
            root.private_root(),
            root.run_id(),
            &incarnation.0,
        )?;
        let records = verify_for_recovery(
            root,
            &opts.repo_root,
            &worktree_git_dir,
            &repo_key,
            &mut hooks,
        )?;
        hold_recorded_execution_root(records.locks().root(), &manager)?;
        // This looks into the recorded execution root, so it stands here: only now is that path
        // known to be the workspace manager's own. The log that names it lies in the checkout,
        // where others can have written it.
        hold_recorded_case_policy(&settled.started, &mut settled.warnings)?;
        Ok(ResumeVerified {
            records,
            settled,
            worktree_git_dir,
            repo_key,
            incarnation,
            manager,
            hooks,
        })
    }
}

impl ResumeVerified {
    #[must_use]
    pub fn private_root(&self) -> &Path {
        self.records.locks().root().private_root()
    }

    pub fn run(
        self,
        opts: &ResumeOptions,
        harness: &Harness<'_>,
        repository: ManagedRepository,
    ) -> Result<RunReport, UpstrokeError> {
        let Self {
            records,
            settled:
                ResumeSettled {
                    started,
                    inputs,
                    config,
                    shell,
                    mode,
                    notifiers,
                    ceiling,
                    slots,
                    image_environment,
                    mut warnings,
                },
            worktree_git_dir,
            repo_key,
            incarnation,
            manager,
            mut hooks,
        } = self;
        let runtime = container_runtime::for_inspection();
        let view = RoleGitView::new(ContainerTrace::off());

        let root = records.locks().root();
        let include_spelling = repository.common_dir().to_path_buf();
        let runner: Arc<dyn Runner> = match image_environment {
            None => Arc::new(host_runner(repository)),
            Some(base) => Arc::new(container_runner(
                &started.runner,
                RunIdentity {
                    private_root: root.private_root().to_path_buf(),
                    run_id: root.run_id().to_owned(),
                    run_dir: root.public_dir().to_path_buf(),
                    incarnation: incarnation.0.clone(),
                    repo_key: repo_key.as_str().to_owned(),
                },
                &opts.repo_root,
                RepositoryGit {
                    git_dir: &worktree_git_dir,
                    common_dir: repository.common_dir(),
                },
                base,
            )?),
        };
        let runner = start_checked(runner, harness.adapters.shared());
        let runner = profiled(runner, &config.pools);
        one_spelling(&include_spelling, &manager)?;
        let workspace = Workspace::open(&opts.repo_root)?;
        refuse_recorded_repositories(
            started.probed_agents.iter().map(String::as_str),
            &workspace,
            started.base_sha.as_str(),
        )?;
        let paths = RunPaths::from_parts(
            root.public_dir().to_path_buf(),
            root.private_dir().to_path_buf(),
        );
        let preflight = RunPreflight::new(
            &*runner,
            harness.adapters,
            shell,
            &crate::agent::probe_workspace(),
            started.probed_agents,
        )
        .with_pools(&config.pools);
        let (_recovered, handle) = recover_verified(
            records,
            &ResumeSeams {
                repo_root: &opts.repo_root,
                worktree_git_dir: &worktree_git_dir,
                repo_key: &repo_key,
                incarnation: &incarnation,
                inputs: inputs.clone(),
                today: &config.runner,
                runtime: &*runtime,
                liveness: &LockProbe,
                view: &view,
                preflight: &preflight,
                refs: &manager,
                manager: &manager,
                clock: &SystemClock,
            },
            &mut hooks,
            &mut warnings,
        )?;
        let caps = preflight
            .probed()
            .map(|probed| probed.caps)
            .unwrap_or_default();
        drop(preflight);

        let driving = Driving {
            manager,
            runner,
            paths,
            gates: started
                .gate_cmds
                .iter()
                .map(ShellGate::from_record)
                .collect(),
            pools: config.pools,
            caps,
            worker_timeout: opts.attempt_timeout,
            mode,
            wait_on_block: opts.wait_on_block.unwrap_or(config.wait_on_block),
            halts_run: config.on_task_failure == OnTaskFailure::Halt,
            slots,
        };
        let run = TopologyRun::resumed(handle, inputs, ceiling)
            .with_spend_approval(config.ask_before.frontier_escalation_over_usd)
            .with_notifiers(notifiers);
        finish(
            run,
            &driving,
            harness,
            warnings,
            opts.amendment.clone().map(|record| {
                (
                    opts.composed_from.as_ref(),
                    opts.composed_over.as_deref(),
                    record,
                )
            }),
        )
    }
}

fn host_runner(repository: ManagedRepository) -> HostRunner {
    HostRunner::new().with_environment(
        HostEnvironment::from_process().reading(ObjectGraph::RecordedIn(repository)),
    )
}

fn recorded_image_environment(
    runtime: &dyn ContainerRuntime,
    policy: &RunnerPolicy,
) -> Result<Vec<(String, String)>, UpstrokeError> {
    let image = policy
        .image
        .as_ref()
        .ok_or_else(|| UpstrokeError::Refused {
            message: "the container runner policy records no image identity, so there is no image \
                  environment to read"
                .to_owned(),
        })?;
    let environment = runtime
        .image_environment(&image.id)
        .map_err(|error| match error {
            RuntimeError::Unreachable { operation, detail } => {
                InspectionRefusal::RuntimeUnavailable { operation, detail }
            }
            RuntimeError::Failed { operation, detail }
            | RuntimeError::Unresolved { operation, detail } => {
                InspectionRefusal::RuntimeFailed { operation, detail }
            }
        })?
        .ok_or_else(|| InspectionRefusal::ImageIdAbsent {
            id: image.id.clone(),
        })?;
    ContainerEnvironment::from_image(environment.clone()).certify_path(&environment)?;
    Ok(environment)
}

fn container_runner(
    policy: &RunnerPolicy,
    identity: RunIdentity,
    repo_root: &Path,
    git: RepositoryGit<'_>,
    base: Vec<(String, String)>,
) -> Result<ContainerRunner, UpstrokeError> {
    let runtime = container_runtime::for_runner(&identity);
    ContainerRunner::new(
        policy.clone(),
        identity,
        repo_root,
        git,
        ContainerEnvironment::from_image(base),
        runtime,
    )
}

#[cfg(not(test))]
mod container_runtime {
    use crate::runner::container::DockerCli;
    use crate::runner::container::exec::RunIdentity;
    use crate::runner::container::runtime::ContainerRuntime;

    #[inline]
    pub(super) fn for_inspection() -> Box<dyn ContainerRuntime> {
        Box::new(DockerCli::default())
    }

    #[inline]
    pub(super) fn for_runner(_identity: &RunIdentity) -> Box<dyn ContainerRuntime> {
        Box::new(DockerCli::default())
    }
}

#[cfg(test)]
pub(crate) mod initial_log_read_fault {
    use std::cell::RefCell;
    use std::path::{Path, PathBuf};

    use crate::error::UpstrokeError;

    pub(crate) const INJECTED: &str = "injected failure of the initial complete log read";

    struct Watched {
        log: PathBuf,
        hits: usize,
        fails: bool,
        change: Option<Box<dyn FnOnce()>>,
    }

    thread_local! {
        static ARMED: RefCell<Option<Watched>> = const { RefCell::new(None) };
    }

    #[must_use]
    pub(crate) struct Armed(());

    /// Every reading of `log` on this thread fails, and is counted.
    pub(crate) fn arm(log: &Path) -> Armed {
        watch(log, true, None)
    }

    /// Every reading of `log` on this thread is counted and goes through. Only
    /// a Unix test asks for this.
    #[cfg(unix)]
    pub(crate) fn arm_to_count(log: &Path) -> Armed {
        watch(log, false, None)
    }

    /// `change` runs right before the first reading of `log` on this thread, when the id of its run
    /// was looked up already. A test changes the checkout with it.
    pub(crate) fn arm_to_change(log: &Path, change: impl FnOnce() + 'static) -> Armed {
        watch(log, false, Some(Box::new(change)))
    }

    fn watch(log: &Path, fails: bool, change: Option<Box<dyn FnOnce()>>) -> Armed {
        let watched = Watched {
            log: log.to_path_buf(),
            hits: 0,
            fails,
            change,
        };
        ARMED.with(|armed| *armed.borrow_mut() = Some(watched));
        Armed(())
    }

    impl Armed {
        pub(crate) fn hits(&self) -> usize {
            ARMED.with(|armed| armed.borrow().as_ref().map_or(0, |watched| watched.hits))
        }
    }

    impl Drop for Armed {
        fn drop(&mut self) {
            ARMED.with(|armed| *armed.borrow_mut() = None);
        }
    }

    pub(super) fn refuse(log: &Path) -> Result<(), UpstrokeError> {
        ARMED.with(|armed| match armed.borrow_mut().as_mut() {
            Some(watched) if watched.log == log => {
                watched.hits += 1;
                if let Some(change) = watched.change.take() {
                    change();
                }
                if !watched.fails {
                    return Ok(());
                }
                Err(UpstrokeError::Io {
                    path: log.to_path_buf(),
                    source: std::io::Error::other(INJECTED),
                })
            }
            _ => Ok(()),
        })
    }
}

#[cfg(test)]
pub(crate) mod container_runtime {
    use std::cell::RefCell;
    use std::marker::PhantomData;
    use std::panic::Location;
    use std::sync::MutexGuard;

    use crate::runner::container::exec::RunIdentity;
    use crate::runner::container::observed::Journal;
    use crate::runner::container::runtime::{
        ContainerExecution, ContainerRuntime, CreatedContainer, DiscoveredContainer,
        ImageInspection, Liveness, QuestionBound, RuntimeError, RuntimeOp, Settled, StopMode,
    };
    use crate::runner::container::{CoveredCreate, CoveredStart, DockerCli};

    pub(crate) const UNARMED: &str = "the unarmed test-mode seam \
                                      `engine::topology::entry::container_runtime` asks no \
                                      container runtime";

    thread_local! {
        static ARMED: RefCell<Option<Journal>> = const { RefCell::new(None) };
    }

    #[must_use]
    pub(crate) struct Armed(PhantomData<MutexGuard<'static, ()>>);

    pub(crate) fn arm(journal: &Journal) -> Armed {
        ARMED.with(|armed| *armed.borrow_mut() = Some(journal.clone()));
        Armed(PhantomData)
    }

    impl Drop for Armed {
        fn drop(&mut self) {
            ARMED.with(|armed| *armed.borrow_mut() = None);
        }
    }

    #[track_caller]
    pub(crate) fn for_inspection() -> Box<dyn ContainerRuntime> {
        match observed(Location::caller(), None) {
            Some(observed) => observed,
            None => Box::new(AbsentRuntime),
        }
    }

    #[track_caller]
    pub(crate) fn for_runner(identity: &RunIdentity) -> Box<dyn ContainerRuntime> {
        match observed(Location::caller(), Some(identity)) {
            Some(observed) => observed,
            None => Box::new(DockerCli::default()),
        }
    }

    fn observed(
        site: &Location<'_>,
        identity: Option<&RunIdentity>,
    ) -> Option<Box<dyn ContainerRuntime>> {
        let journal = ARMED.with(|armed| armed.borrow().clone())?;
        Some(Box::new(journal.observe(
            &format!("{}:{}", site.file().replace('\\', "/"), site.line()),
            identity,
        )))
    }

    struct AbsentRuntime;

    fn absent(operation: RuntimeOp) -> RuntimeError {
        RuntimeError::Unreachable {
            operation,
            detail: UNARMED.to_owned(),
        }
    }

    impl ContainerRuntime for AbsentRuntime {
        fn probe(&self) -> Result<(), RuntimeError> {
            Err(absent(RuntimeOp::Probe))
        }

        fn image_by_reference(&self, _: &str) -> Result<Option<ImageInspection>, RuntimeError> {
            Err(absent(RuntimeOp::InspectImageByReference))
        }

        fn image_by_id(&self, _: &str) -> Result<Option<ImageInspection>, RuntimeError> {
            Err(absent(RuntimeOp::InspectImageById))
        }

        fn image_environment(
            &self,
            _: &str,
        ) -> Result<Option<Vec<(String, String)>>, RuntimeError> {
            Err(absent(RuntimeOp::InspectImageById))
        }

        fn volume_present(&self, _: &str) -> Result<bool, RuntimeError> {
            Err(absent(RuntimeOp::InspectVolume))
        }

        fn containers_with_label(
            &self,
            _: &str,
            _: &str,
        ) -> Result<Vec<DiscoveredContainer>, RuntimeError> {
            Err(absent(RuntimeOp::ListByLabel))
        }

        fn observe(&self, _: &str, _: QuestionBound<'_>) -> Result<Liveness, RuntimeError> {
            Err(absent(RuntimeOp::Observe))
        }

        fn collect(&self, _: &str) -> Result<ContainerExecution, RuntimeError> {
            Err(absent(RuntimeOp::Collect))
        }

        fn create(&self, _: CoveredCreate<'_>) -> Result<CreatedContainer, RuntimeError> {
            Err(absent(RuntimeOp::Create))
        }

        fn start(&self, _: CoveredStart<'_>) -> Result<(), RuntimeError> {
            Err(absent(RuntimeOp::Start))
        }

        fn stop(&self, _: &str, _: StopMode) -> Result<Settled, RuntimeError> {
            Err(absent(RuntimeOp::Stop))
        }

        fn remove(&self, _: &str) -> Result<Settled, RuntimeError> {
            Err(absent(RuntimeOp::Remove))
        }
    }
}

#[cfg(test)]
mod tests;
