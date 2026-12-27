use std::path::Path;

use crate::config::RunnerSelection;
use crate::error::UpstrokeError;
use crate::events::RunOutcome;
use crate::rundir::{RepoKey, RunLock, WorktreeLock};
use crate::runner::container::GitView;
use crate::runner::container::resolve::RunnerPreflight;
use crate::runner::container::runtime::{ContainerRuntime, OwnerLiveness};
use crate::topology::events::{
    AttemptInterrupted4, AttemptNumber, GenerationCloseReason, GenerationClosed, GenerationId,
    IncarnationId, LeaseDisposition, RunResumed4, RunStarted4, TopologyEvent, TopologyEventBody,
};
use crate::topology::fold::{FrozenInputs, GenerationClass, TopologyFold};
use crate::topology::leases::GenerationLease;
use crate::topology::registry::TaskKey;
use crate::workspace_manager::WorkspaceManager;

use super::create::IntegrationRefs;
use super::dispatch::{OpenGeneration, Reuse, task_slot, verify_or_recreate};
use super::emit::{EmitState, RunIdentity};
use super::identity::{InvocationLedger, Reservations};
use super::run::dispatched_source;
use super::seams::{TimeSource, TopologyHooks};

pub use chain::{
    BarrierHeld, CensusSeams, LocksHeld, PreflightCertified, RecordsVerified, ResumeCensused,
    RootDerived, RunnerRebuilt,
};

pub mod chain;
mod residue;

use self::residue::reclaim_stale_residue;
pub use self::residue::{ensure_recorded_integration_ref, finish_integration, finish_promotions};

pub struct ResumeSeams<'a> {
    pub repo_root: &'a Path,
    pub worktree_git_dir: &'a Path,
    pub repo_key: &'a RepoKey,
    pub incarnation: &'a IncarnationId,
    pub inputs: FrozenInputs,
    pub today: &'a RunnerSelection,
    pub runtime: &'a dyn ContainerRuntime,
    pub liveness: &'a dyn OwnerLiveness,
    pub view: &'a dyn GitView,
    pub preflight: &'a dyn RunnerPreflight,
    pub refs: &'a dyn IntegrationRefs,
    pub manager: &'a WorkspaceManager,
    pub clock: &'a dyn TimeSource,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum RecoveryStep {
    A0,
    A,
    A1,
    B,
    C,
    D,
    E,
    F,
    G,
    H,
    I,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Performer {
    ThisOrder,
    CallerBefore,
    LoopAfter,
}

impl RecoveryStep {
    pub const ALL: [Self; 11] = [
        Self::A0,
        Self::A,
        Self::A1,
        Self::B,
        Self::C,
        Self::D,
        Self::E,
        Self::F,
        Self::G,
        Self::H,
        Self::I,
    ];

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::A0 => "a0",
            Self::A => "a",
            Self::A1 => "a1",
            Self::B => "b",
            Self::C => "c",
            Self::D => "d",
            Self::E => "e",
            Self::F => "f",
            Self::G => "g",
            Self::H => "h",
            Self::I => "i",
        }
    }

    #[must_use]
    pub const fn position_override(self) -> Option<&'static str> {
        match self {
            Self::F => Some("decisions.sequential_substrate.checkpoint_refusals"),
            _ => None,
        }
    }

    #[must_use]
    pub const fn performer(self) -> Performer {
        match self {
            Self::A0 => Performer::CallerBefore,
            Self::A
            | Self::A1
            | Self::B
            | Self::C
            | Self::D
            | Self::E
            | Self::F
            | Self::G
            | Self::H => Performer::ThisOrder,
            Self::I => Performer::LoopAfter,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recovered {
    pub interrupted: usize,
    pub retained_closed: usize,
    pub finished: Vec<TaskKey>,
    pub recreated: Vec<(TaskKey, GenerationId, Reuse)>,
    pub steps: Vec<RecoveryStep>,
    pub resumed: Resumed,
    pub warnings: Vec<String>,
}

pub fn run_recovery_order(
    root: RootDerived,
    seams: &ResumeSeams<'_>,
    hooks: &mut dyn TopologyHooks,
    warnings: &mut Vec<String>,
) -> Result<(Recovered, RunHandle), UpstrokeError> {
    let records = verify_for_recovery(
        root,
        seams.repo_root,
        seams.worktree_git_dir,
        seams.repo_key,
        hooks,
    )?;
    recover_verified(records, seams, hooks, warnings)
}

pub fn verify_for_recovery(
    root: RootDerived,
    repo_root: &Path,
    worktree_git_dir: &Path,
    repo_key: &RepoKey,
    hooks: &mut dyn TopologyHooks,
) -> Result<RecordsVerified, UpstrokeError> {
    let locks = LocksHeld::take(root, repo_root, worktree_git_dir, hooks.rundir())?;
    let _cleanup_scope = locks.cleanup_scope();
    let records = RecordsVerified::verify(locks, repo_key)?;
    // DESIGN §26: a missing or rebound recorded mount source refuses before any recovery. The
    // check reads the records just verified and stats each source, changing nothing, so it
    // precedes the stable-prefix barrier and the census, which would otherwise truncate a torn
    // tail and reclaim a stale marker of a run that cannot continue. The rebuild checks again.
    crate::runner::container::resolve::recheck_recorded_mounts(
        &records.locks().root().started().runner,
    )?;
    Ok(records)
}

pub fn recover_verified(
    records: RecordsVerified,
    seams: &ResumeSeams<'_>,
    hooks: &mut dyn TopologyHooks,
    warnings: &mut Vec<String>,
) -> Result<(Recovered, RunHandle), UpstrokeError> {
    let _cleanup_scope = records.locks().cleanup_scope();
    let mut steps = vec![RecoveryStep::A];

    let log_path = records.locks().root().log_path();
    let committed = records.commit().run_started_sha256.clone();
    let prefix = crate::events::log::establish_stable_prefix(
        &log_path,
        seams.inputs.clone(),
        Some(&committed),
        warnings,
        hooks.events(),
    )?;
    let barrier = BarrierHeld::from(records, prefix)?;
    steps.push(RecoveryStep::A1);

    let censused = ResumeCensused::census(
        barrier,
        &CensusSeams {
            incarnation: seams.incarnation,
            repo_root: seams.repo_root,
            repo_key: seams.repo_key,
            runtime: seams.runtime,
            liveness: seams.liveness,
            view: seams.view,
        },
        hooks,
    )?;

    let censused = finalize_if_finished(censused, seams.manager, hooks)?;
    steps.push(RecoveryStep::B);

    let rebuilt = RunnerRebuilt::rebuild(censused, seams.today, Some(seams.runtime))?;
    let drift: Vec<String> = rebuilt.warnings().to_vec();
    warnings.extend(drift.iter().cloned());
    let mut certified = PreflightCertified::certify(rebuilt, seams.preflight, seams.clock)?;
    steps.push(RecoveryStep::C);

    let publication_pending = matches!(
        fold_of(&certified)
            .transaction()
            .map(|transaction| &transaction.class),
        Some(crate::topology::fold::TransactionClass::Prepared { .. })
    );

    let mut reservations = Reservations::new();
    let mut invocations = InvocationLedger::new();
    let mut context = EmitContext {
        clock: seams.clock,
        hooks,
        inputs: seams.inputs.clone(),
        reservations: &mut reservations,
        invocations: &mut invocations,
        warnings,
    };

    if !execution_root_present(seams.manager)? {
        seams
            .manager
            .create_execution_root(context.hooks.effects())?;
        context.warnings.push(
            "the execution root was pruned when the run last ended and has been recreated for \
             this resume"
                .to_owned(),
        );
    }

    let live_pin = reclaim_stale_residue(&certified, seams.manager, &mut context)?;

    {
        let fold = fold_of(&certified);
        let run_id = fold
            .started()
            .ok_or_else(|| UpstrokeError::Refused {
                message: "the proven prefix has no run".to_owned(),
            })?
            .run_id
            .clone();
        let namespace = crate::engine::topology::candidate::run_namespace(&run_id);
        let mut expected = crate::engine::topology::candidate::expected_refs(&run_id, fold);
        expected.push(fold.started().map_or_else(String::new, |started| {
            started.integration_ref.as_str().to_owned()
        }));
        if let Some(pin) = &live_pin {
            expected.push(pin.0.clone());
        }
        seams
            .manager
            .refuse_unexpected_refs(&namespace, &expected)?;
    }

    if !publication_pending {
        ensure_recorded_integration_ref(&certified, seams.refs, context.hooks)?;
    }

    let interrupted = settle_interrupted(&mut certified, &mut context)?;
    steps.push(RecoveryStep::D);
    let retained_closed = close_retained_idle(&mut certified, &mut context)?;
    reclaim_closed_generations(&certified, seams.manager, context.hooks)?;
    steps.push(RecoveryStep::E);

    finish_integration(&mut certified, seams.manager, &mut context)?;
    let finished = finish_promotions(&mut certified, seams.manager, &mut context)?;

    steps.push(RecoveryStep::F);
    let recreated = recreate_open_no_attempt(&certified, seams.manager, context.hooks)?;
    steps.push(RecoveryStep::G);

    let (resumed, handle) = run_resumed(certified, &mut context, seams.incarnation)?;
    steps.push(RecoveryStep::H);
    Ok((
        Recovered {
            interrupted,
            retained_closed,
            finished,
            recreated,
            steps,
            resumed,
            warnings: drift,
        },
        handle,
    ))
}

pub fn finalize_if_finished(
    censused: ResumeCensused,
    manager: &WorkspaceManager,
    hooks: &mut dyn TopologyHooks,
) -> Result<ResumeCensused, UpstrokeError> {
    let Some(outcome) = censused.barrier().fold().finished().cloned() else {
        return Ok(censused);
    };
    match outcome {
        RunOutcome::Complete | RunOutcome::Halted => {
            let finalized = {
                let barrier = censused.barrier();
                let root = barrier.records().locks().root();
                super::finalize::finalize(
                    &super::finalize::Finalize {
                        manager,
                        public: root.public_dir(),
                        private: root.private_dir(),
                        run_id: root.run_id(),
                        fold: barrier.fold(),
                        events: barrier.events(),
                    },
                    hooks,
                )?
            };
            let (_log, _fold, records) = censused.into_barrier().into_log_fold_and_records();
            let (run_lock, _worktree_lock, root) = records.into_locks().into_guards();
            run_lock.release(hooks.rundir());
            Err(super::finalize::refuse_continuation(
                root.run_id(),
                &finalized,
            ))
        }
        RunOutcome::Parked | RunOutcome::BudgetExceeded => Ok(censused),
    }
}

fn execution_root_present(manager: &WorkspaceManager) -> Result<bool, UpstrokeError> {
    match std::fs::symlink_metadata(manager.execution_root()) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(source) => Err(UpstrokeError::Io {
            path: manager.execution_root().to_path_buf(),
            source,
        }),
    }
}

pub struct EmitContext<'a> {
    pub clock: &'a dyn TimeSource,
    pub hooks: &'a mut dyn TopologyHooks,
    pub inputs: FrozenInputs,
    pub reservations: &'a mut Reservations,
    pub invocations: &'a mut InvocationLedger,
    pub warnings: &'a mut Vec<String>,
}

pub fn settle_interrupted(
    certified: &mut PreflightCertified,
    context: &mut EmitContext<'_>,
) -> Result<usize, UpstrokeError> {
    let mut settled = 0;
    for (key, generation, attempt, lease) in in_flight(fold_of(certified)) {
        let body = TopologyEventBody::AttemptInterrupted {
            data: AttemptInterrupted4 {
                key,
                generation,
                attempt,
                lease,
                detail: "the coordinator that started this attempt did not survive it; recovery \
                         step (d) settles every in-flight identity interrupted before any \
                         resume"
                    .to_owned(),
            },
        };
        emit(certified, context, body)?;
        settled += 1;
    }
    Ok(settled)
}

pub fn close_retained_idle(
    certified: &mut PreflightCertified,
    context: &mut EmitContext<'_>,
) -> Result<usize, UpstrokeError> {
    let mut closed = 0;
    for (key, generation, lease) in retained_idle(fold_of(certified)) {
        let body = TopologyEventBody::GenerationClosed {
            data: GenerationClosed {
                key,
                generation,
                reason: GenerationCloseReason::ResumeDiscardsRetainedSession,
                lease,
            },
        };
        emit(certified, context, body)?;
        closed += 1;
    }
    Ok(closed)
}

fn reclaim_closed_generations(
    certified: &PreflightCertified,
    manager: &WorkspaceManager,
    hooks: &mut dyn TopologyHooks,
) -> Result<usize, UpstrokeError> {
    let fold = fold_of(certified);
    let intents = manager.intents()?;
    let mut reclaimed = 0;
    for key in task_keys(fold) {
        let Some(task) = fold.task(key) else { continue };
        for generation in &task.generations {
            if generation.class != GenerationClass::Closed {
                continue;
            }
            let slot = task_slot(key, generation.id);
            if intents.contains(&slot) {
                crate::engine::topology::dispatch::refuse_kept_slot(
                    manager,
                    &slot,
                    &generation.base_sha,
                )?;
                crate::engine::topology::dispatch::scrub(manager, hooks, &slot)?;
                reclaimed += 1;
            }
        }
    }
    Ok(reclaimed)
}

pub fn run_resumed(
    mut certified: PreflightCertified,
    context: &mut EmitContext<'_>,
    incarnation: &IncarnationId,
) -> Result<(Resumed, RunHandle), UpstrokeError> {
    let body = TopologyEventBody::RunResumed {
        data: Box::new(RunResumed4 {
            incarnation: incarnation.clone(),
            runner: certified.rebuilt().policy().clone(),
            probed_agents: certified.probed_agents().to_vec(),
            upstroke_version: env!("CARGO_PKG_VERSION").to_owned(),
        }),
    };
    emit(&mut certified, context, body)?;
    let fold = fold_of(&certified);
    let resumed = Resumed {
        epoch: fold.epoch().map_or(0, |epoch| epoch.0),
        budget_stop_cleared: fold.budget_stop().is_none(),
    };

    let events = certified.rebuilt().censused().barrier().events().to_vec();

    let (log, fold, records) = certified
        .into_rebuilt()
        .into_censused()
        .into_barrier()
        .into_log_fold_and_records();
    let committed_first_line_sha256 = records.commit().run_started_sha256.clone();
    let (run_lock, worktree_lock, root) = records.into_locks().into_guards();
    Ok((
        resumed,
        RunHandle {
            started: root.started().clone(),
            committed_first_line_sha256,
            log,
            fold,
            events,
            _run: run_lock,
            _worktree: worktree_lock,
        },
    ))
}

// Owns the run's writer state and both live guards through the driver, with no
// unlock/reacquire gap at the recovery handoff. Dropping the handle on completion
// or error releases both; `_run` must precede `_worktree` so declaration-order drop
// releases the run lock before the worktree lease. Process death releases OS holds.
pub struct RunHandle {
    pub committed_first_line_sha256: String,
    pub log: crate::events::log::EventLog,
    pub fold: TopologyFold,
    pub started: RunStarted4,
    pub events: Vec<TopologyEvent>,
    _run: RunLock,
    _worktree: WorktreeLock,
}

impl RunHandle {
    #[must_use]
    pub(crate) fn cleanup_scope(&self) -> crate::rundir::CleanupScope {
        self._run.enter_cleanup_scope()
    }

    #[must_use]
    pub fn created(
        started: RunStarted4,
        committed_first_line_sha256: String,
        log: crate::events::log::EventLog,
        fold: TopologyFold,
        run: RunLock,
        worktree: WorktreeLock,
    ) -> Self {
        Self {
            started,
            committed_first_line_sha256,
            log,
            fold,
            events: Vec::new(),
            _run: run,
            _worktree: worktree,
        }
    }
}

impl std::fmt::Debug for RunHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RunHandle")
            .field("run_id", &self.started.run_id)
            .field("poisoned", &self.fold.is_poisoned())
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Resumed {
    pub epoch: u32,
    pub budget_stop_cleared: bool,
}

fn emit(
    certified: &mut PreflightCertified,
    context: &mut EmitContext<'_>,
    body: TopologyEventBody,
) -> Result<(), UpstrokeError> {
    let records = certified.rebuilt().censused().barrier().records();
    let identity = RunIdentity {
        run_id: records.locks().root().run_id().to_owned(),
        inputs: context.inputs.clone(),
        committed_first_line_sha256: Some(records.commit().run_started_sha256.clone()),
    };

    let (log, fold, events) = certified
        .rebuilt_mut()
        .censused_mut()
        .barrier_mut()
        .writer();
    let mut state = EmitState {
        fold,
        log,
        events,
        reservations: context.reservations,
        warnings: context.warnings,
    };
    super::emit::emit(&identity, &mut state, context.clock, body, context.hooks)
        .map(|_| ())
        .map_err(|error| super::emit::EmitFailure::from(error).discharging(context.invocations))
}

fn events_of(certified: &PreflightCertified) -> &[TopologyEvent] {
    certified.rebuilt().censused().barrier().events()
}

fn fold_of(certified: &PreflightCertified) -> &TopologyFold {
    certified.rebuilt().censused().barrier().fold()
}

fn started_of(certified: &PreflightCertified) -> &RunStarted4 {
    certified
        .rebuilt()
        .censused()
        .barrier()
        .records()
        .locks()
        .root()
        .started()
}

pub fn recreate_open_no_attempt(
    certified: &PreflightCertified,
    manager: &WorkspaceManager,
    hooks: &mut dyn TopologyHooks,
) -> Result<Vec<(TaskKey, GenerationId, Reuse)>, UpstrokeError> {
    let mut rebuilt = Vec::new();
    for open in open_no_attempt(fold_of(certified), events_of(certified))? {
        let reuse = verify_or_recreate(manager, hooks, &open, &open.quiescence())?;
        rebuilt.push((open.key, open.generation, reuse));
    }
    Ok(rebuilt)
}

fn open_no_attempt(
    fold: &TopologyFold,
    events: &[TopologyEvent],
) -> Result<Vec<OpenGeneration>, UpstrokeError> {
    let mut found = Vec::new();
    for key in task_keys(fold) {
        let Some(task) = fold.task(key) else { continue };
        let Some(open) = fold.open_no_attempt(key) else {
            continue;
        };
        for generation in task.generations.iter().filter(|held| held.id == open) {
            let source = match generation.lease {
                GenerationLease::Own => None,
                GenerationLease::InheritedLineage { .. } => {
                    Some(dispatched_source(events, key, generation.id)?)
                }
            };
            found.push(OpenGeneration {
                key,
                generation: generation.id,
                base: generation.base_sha.clone(),
                slot: task_slot(key, generation.id),
                source,
            });
        }
    }
    Ok(found)
}

fn task_keys(fold: &TopologyFold) -> Vec<TaskKey> {
    fold.registry()
        .map(|registry| {
            (0..registry.len())
                .map(|index| TaskKey(index as u32))
                .collect()
        })
        .unwrap_or_default()
}

fn in_flight(fold: &TopologyFold) -> Vec<(TaskKey, GenerationId, AttemptNumber, LeaseDisposition)> {
    let mut found = Vec::new();
    for key in task_keys(fold) {
        let Some(task) = fold.task(key) else { continue };
        for generation in &task.generations {
            if let GenerationClass::InFlight { attempt } = generation.class {
                found.push((
                    key,
                    generation.id,
                    attempt,
                    generation.lease.expected(false),
                ));
            }
        }
    }
    found
}

fn retained_idle(fold: &TopologyFold) -> Vec<(TaskKey, GenerationId, LeaseDisposition)> {
    let mut found = Vec::new();
    for key in task_keys(fold) {
        let Some(task) = fold.task(key) else { continue };
        for generation in &task.generations {
            if matches!(generation.class, GenerationClass::RetainedIdle { .. }) {
                found.push((key, generation.id, generation.lease.expected(false)));
            }
        }
    }
    found
}

#[cfg(test)]
mod tests;
#[cfg(test)]
use self::residue::reclaim_snapshot_residue;
#[cfg(test)]
use super::create::ensure_integration_ref;
