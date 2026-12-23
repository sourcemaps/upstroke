use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::agent::{Caps, antigravity};
use crate::capacity::Pool;
use crate::engine::assembly::{FrozenPlans, SharedPlans};
use crate::engine::attempt::{LegacyReviewInputPolicy, LegacyReviewPasses};
use crate::engine::options::{Harness, RunOptions};
use crate::engine::preflight::{chain_summaries, repo_relative};
use crate::engine::report::RunReport;
use crate::error::UpstrokeError;
use crate::events::{GateSummary, RunOutcome};
use crate::gates::ShellGate;
use crate::interaction::{self, AnswerSource, InteractionMode, RealSleeper, Sleeper};
use crate::ir::{Answer, Question};
use crate::review::ReviewPlan;
use crate::rundir::RunPaths;
use crate::runner::Runner;
use crate::topology::events::{CommitSha, GitRef, PlanAmended, RunStarted4, TopologyLimits};
use crate::topology::paths::{PathGrammar, PathPolicy, PathPolicyVersion};
use crate::topology::registry::{TaskEntry, TaskRegistry};
use crate::topology::schema::TOPOLOGY_SCHEMA;
use crate::validate::Analysis;
use crate::workspace_manager::{EffectHooks, WorkspaceManager};

use super::super::coordinator::PipelineSeams;
use super::super::identity::SlotLimits;
use super::super::prelock::PreLockChecked;
use super::super::run::{Progress, RunSeams, TopologyRun};
use super::super::seams::{NoTopologyHooks, RealIds, SystemClock, TopologyHooks};
use super::case_policy::{
    CaseObservation, observe_case_at, recorded_ignorecase, resolve_case_fold,
};
use super::checks::reported_outcome;

pub(super) struct FreshRecord<'a> {
    pub(super) opts: &'a RunOptions,
    pub(super) analysis: &'a Analysis,
    pub(super) checked: &'a PreLockChecked,
    pub(super) manager: &'a WorkspaceManager,
    pub(super) agents: &'a [String],
    pub(super) gate_cmds: &'a [GateSummary],
    pub(super) review_plan: &'a ReviewPlan,
    pub(super) mode: InteractionMode,
    pub(super) base_sha: String,
    pub(super) normalized_plan_digest: &'a str,
}

pub(super) fn fresh_record(fresh: &FreshRecord<'_>) -> Result<RunStarted4, UpstrokeError> {
    let run_id = fresh.checked.run_id();
    let mut record = RunStarted4 {
        schema: TOPOLOGY_SCHEMA,
        upstroke_version: env!("CARGO_PKG_VERSION").to_owned(),
        run_id: run_id.to_owned(),
        incarnation: fresh.checked.incarnation().clone(),
        runner: fresh.checked.runner_policy().clone(),
        probed_agents: fresh.agents.to_vec(),
        shell: fresh.analysis.config.shell,
        branch: format!("upstroke/run-{run_id}"),
        integration_ref: GitRef(format!("refs/heads/upstroke/run-{run_id}")),
        base_sha: CommitSha(fresh.base_sha.clone()),
        execution_root: recorded_path(fresh.manager.execution_root(), "execution root")?,
        private_dir: recorded_path(&fresh.checked.private_dir(), "private half")?,
        plan_path: repo_relative(&fresh.opts.repo_root, &fresh.opts.plan_path),
        config_path: fresh
            .opts
            .config_path
            .as_ref()
            .map(|path| repo_relative(&fresh.opts.repo_root, path)),
        plan_hash: fresh.analysis.plan.source.hash.clone(),
        normalized_plan_digest: fresh.normalized_plan_digest.to_owned(),
        registry_digest: String::new(),
        path_policy: PathPolicy {
            version: PathPolicyVersion::V2,
            case_fold: false,
            grammar: PathGrammar::Globset,
        },
        limits: TopologyLimits {
            max_parallel: fresh.analysis.config.max_parallel,
            max_defers: fresh.opts.max_defers,
            max_merge_repairs: fresh.analysis.config.max_merge_repairs,
        },
        gates: fresh
            .gate_cmds
            .iter()
            .map(|gate| gate.name.clone())
            .collect(),
        gates_from_config: fresh.analysis.gates_from_config,
        gate_cmds: fresh.gate_cmds.to_vec(),
        interaction_mode: fresh.mode.to_string(),
        chains: chain_summaries(fresh.analysis),
        effort_policy: fresh.analysis.config.resolved_effort_policy(),
        reviews: fresh.review_plan.clone(),
    };
    record.registry_digest = TaskRegistry::originals_with_agents(
        &fresh.analysis.plan,
        &record.registry_record(),
        &record.probed_agents,
    )
    .map_err(|error| UpstrokeError::Refused {
        message: format!("the run record does not derive a task registry: {error}"),
    })?
    .digest();
    Ok(record)
}

/// A path the run record spells as text, spelled exactly.
///
/// `prelock` refuses a private root that is not valid UTF-8 before any lock, and both recorded
/// paths hang from that root by ASCII names, so this refuses nothing a fresh run can reach. It
/// replaces `to_string_lossy`, which recorded a different path than the run used.
pub(super) fn recorded_path(path: &Path, what: &str) -> Result<String, UpstrokeError> {
    match path.to_str() {
        Some(text) => Ok(text.to_owned()),
        None => Err(UpstrokeError::Refused {
            message: format!(
                "the run's {what} {} is not valid UTF-8, so its record cannot spell it exactly",
                path.display()
            ),
        }),
    }
}

impl super::super::create::RootCreation for WorkspaceManager {
    fn create(
        &self,
        hooks: &mut dyn EffectHooks,
    ) -> Result<(), crate::workspace_manager::FreshRootFailure> {
        crate::workspace_manager::FreshExecutionRoot(self).create_execution_root(hooks)
    }

    fn case_fold(&self, warnings: &mut Vec<String>) -> bool {
        resolve_case_fold(
            self.execution_root(),
            &observe_case_at(self.execution_root(), "tasks"),
            &recorded_ignorecase(self),
            warnings,
        )
    }
}

pub(super) struct Driving {
    pub(super) manager: WorkspaceManager,
    pub(super) runner: Arc<dyn Runner>,
    pub(super) paths: RunPaths,
    pub(super) gates: Vec<ShellGate>,
    pub(super) pools: Vec<Pool>,
    pub(super) caps: Vec<(String, Caps)>,
    pub(super) worker_timeout: Duration,
    pub(super) mode: InteractionMode,
    pub(super) wait_on_block: Duration,
    pub(super) halts_run: bool,
    pub(super) slots: SlotLimits,
}

pub(super) type HandedAmendment<'a> = (
    Option<&'a RunStarted4>,
    Option<&'a [TaskEntry]>,
    PlanAmended,
);

/// Refuses a run that could give an Antigravity worker a task where another spelling can name a
/// folder its settings deny: where the execution root folds case, and anywhere on Windows. The
/// adapter refuses such an attempt too, but other agents may have been paid by then.
pub(super) fn refuse_antigravity_workers(
    entries: &[TaskEntry],
    observed: &CaseObservation,
    windows: bool,
) -> Result<(), UpstrokeError> {
    if !windows && *observed != CaseObservation::Folds {
        return Ok(());
    }
    for entry in entries {
        let mut rungs = entry.ladder.rungs.iter();
        if let Some(rung) = rungs.find(|rung| rung.agent == antigravity::ADAPTER_ID) {
            return Err(UpstrokeError::Refused {
                message: format!(
                    "task `{}` cannot run at tier `{}`: {}",
                    entry.display_id,
                    rung.tier,
                    antigravity::EDIT_REFUSAL
                ),
            });
        }
    }
    Ok(())
}

pub(super) fn finish(
    mut run: TopologyRun,
    driving: &Driving,
    harness: &Harness<'_>,
    mut warnings: Vec<String>,
    amendment: Option<HandedAmendment<'_>>,
) -> Result<RunReport, UpstrokeError> {
    refuse_antigravity_workers(
        run.fold().registry().map_or(&[], TaskRegistry::entries),
        &observe_case_at(driving.manager.execution_root(), "tasks"),
        cfg!(windows),
    )?;
    for (agent, caps) in &driving.caps {
        let adapter = harness.adapters.get(agent);
        warnings.extend(adapter.and_then(|adapter| adapter.version_warning(caps)));
    }
    let outcome = drive(&mut run, driving, harness, amendment)?;
    warnings.extend(run.warnings().iter().cloned());
    let mut report = RunReport::from_topology(run.fold(), run.events(), warnings);
    let reported = reported_outcome(&outcome);
    if report.outcome() != reported {
        report.warnings.push(format!(
            "the run finished {reported:?}, and this report's own reading of the log says {:?}; \
             the run's `report.json` is the authority",
            report.outcome()
        ));
    }
    Ok(report)
}

fn drive(
    run: &mut TopologyRun,
    driving: &Driving,
    harness: &Harness<'_>,
    amendment: Option<HandedAmendment<'_>>,
) -> Result<RunOutcome, UpstrokeError> {
    let sleeper: &dyn Sleeper = harness.sleeper.unwrap_or(&RealSleeper);
    let default_answers = DeliveredFirst::new(
        driving.paths.answers(),
        interaction::answers_for(
            driving.mode,
            driving.paths.answers(),
            driving.wait_on_block,
            sleeper,
        ),
        sleeper,
    );
    let answers: &dyn AnswerSource = harness.answers.unwrap_or(&default_answers);
    let plans = FrozenPlans {
        adapters: harness.adapters,
        paths: &driving.paths,
        gates: &driving.gates,
        pools: &driving.pools,
        caps: &driving.caps,
        worker_timeout: driving.worker_timeout,
        decisions: &[],
    };
    let seams = RunSeams {
        manager: &driving.manager,
        clock: &SystemClock,
        sleeper,
        runner: &*driving.runner,
        adapters: harness.adapters,
        paths: &driving.paths,
        plans: &plans,
        reviews: &LegacyReviewPasses,
        input_policy: &LegacyReviewInputPolicy,
        answers,
        ids: &RealIds,
        halts_run: driving.halts_run,
    };
    let mut hooks = NoTopologyHooks::new();
    if let Some((composed_from, composed_over, record)) = amendment {
        run.offer_amendment(composed_from, composed_over, record, &seams, &mut hooks)?;
    }
    let mut progress = match harness.adapters.shared() {
        Some(adapters) => {
            let pipelines = PipelineSeams {
                manager: driving.manager.clone(),
                runner: Arc::clone(&driving.runner),
                adapters: Arc::clone(&adapters),
                paths: driving.paths.clone(),
                plans: Arc::new(SharedPlans {
                    adapters,
                    paths: driving.paths.clone(),
                    gates: driving.gates.clone(),
                    pools: driving.pools.clone(),
                    caps: driving.caps.clone(),
                    worker_timeout: driving.worker_timeout,
                    decisions: Vec::new(),
                }),
                reviews: Arc::new(LegacyReviewPasses),
                input_policy: Arc::new(LegacyReviewInputPolicy),
                hooks: Arc::new(|| {
                    Box::new(NoTopologyHooks::new()) as Box<dyn TopologyHooks + Send>
                }),
                slots: driving.slots,
            };
            run.run_concurrently(&seams, &pipelines, &mut hooks, None)?
        }
        None => run.step(&seams, &mut hooks)?,
    };
    loop {
        if let Progress::Finished { outcome, .. } = progress {
            return Ok(outcome);
        }
        progress = run.step(&seams, &mut hooks)?;
    }
}

pub(super) struct DeliveredFirst<'a> {
    delivered: interaction::EventLogAnswers<'a>,
    attended: Box<dyn AnswerSource + 'a>,
    answered_by: Mutex<&'static str>,
}

impl<'a> DeliveredFirst<'a> {
    fn new(
        answers: PathBuf,
        attended: Box<dyn AnswerSource + 'a>,
        sleeper: &'a dyn Sleeper,
    ) -> Self {
        let answered_by = Mutex::new(attended.id());
        Self {
            delivered: interaction::EventLogAnswers::new(answers, Duration::ZERO, sleeper),
            attended,
            answered_by,
        }
    }

    fn answered(&self, by: &'static str, answer: Answer) -> Answer {
        if let Ok(mut answered_by) = self.answered_by.lock() {
            *answered_by = by;
        }
        answer
    }
}

impl AnswerSource for DeliveredFirst<'_> {
    fn id(&self) -> &'static str {
        self.answered_by
            .lock()
            .map_or_else(|_| self.attended.id(), |answered_by| *answered_by)
    }

    fn poll(&self, question: &Question) -> Result<Answer, UpstrokeError> {
        let delivered = self.delivered.poll(question)?;
        if delivered != Answer::Unanswered {
            return Ok(self.answered(self.delivered.id(), delivered));
        }
        let attended = self.attended.poll(question)?;
        Ok(self.answered(self.attended.id(), attended))
    }

    fn resolve(&self, question: &Question) -> Result<Answer, UpstrokeError> {
        let delivered = self.delivered.poll(question)?;
        if delivered != Answer::Unanswered {
            return Ok(self.answered(self.delivered.id(), delivered));
        }
        let attended = self.attended.resolve(question)?;
        Ok(self.answered(self.attended.id(), attended))
    }
}
