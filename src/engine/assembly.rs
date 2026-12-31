#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use crate::agent::{AdapterSource, AgentAdapter, TaskRun};
use crate::capacity::{Pool, PoolKind};
use crate::error::UpstrokeError;
use crate::ir::{Effort, PermissionMode, Task, Tier, WorkerProfile};
use crate::rundir::RunPaths;
use crate::runner::{AgentId, CommandSpec};

use super::attempt::{RetryBrief, artifact_path, materialize_prompt, pool_option};
use super::topology::attempt::{
    AttemptPlan, AttemptPlans, GatePlan, InputsRequest, PlanRequest, ReviewInputs, ReviewerPlan,
};

#[derive(Debug, Clone, Copy)]
pub(crate) struct WorkerSubject<'a> {
    pub(crate) title: &'a str,
    pub(crate) body: &'a str,
    pub(crate) acceptance: &'a [String],
    pub(crate) artifacts_in: &'a [crate::ir::ArtifactId],
    pub(crate) artifacts_out: &'a [crate::ir::ArtifactId],
}

impl<'a> WorkerSubject<'a> {
    #[must_use]
    pub(crate) fn of(task: &'a Task) -> Self {
        Self {
            title: &task.title,
            body: &task.body,
            acceptance: &task.acceptance,
            artifacts_in: &task.artifacts_in,
            artifacts_out: &task.artifacts_out,
        }
    }

    pub(crate) fn of_frozen(spec: &'a crate::topology::registry::FrozenTaskSpec) -> Self {
        Self {
            title: &spec.title,
            body: &spec.body,
            acceptance: &spec.acceptance,
            artifacts_in: &spec.artifacts_in,
            artifacts_out: &spec.artifacts_out,
        }
    }
}

pub(crate) struct WorkerAssembly<'a> {
    pub(crate) adapter: &'a dyn AgentAdapter,
    pub(crate) profile: &'a WorkerProfile,
    pub(crate) task: WorkerSubject<'a>,
    pub(crate) gate_cmds: &'a [String],
    pub paths: &'a RunPaths,
    pub(crate) stem: &'a str,
    pub(crate) attempt: u32,
    pub(super) retry: Option<&'a RetryBrief>,
    pub(crate) workspace: &'a Path,
    pub(crate) resume_session: Option<String>,
}

impl WorkerAssembly<'_> {
    pub(crate) fn command(&self) -> Result<CommandSpec, UpstrokeError> {
        let settings_path = self.adapter.materialize_permissions(
            self.profile,
            self.gate_cmds,
            &self.paths.settings(),
            &format!("{}-{}", self.stem, self.attempt),
        )?;

        let task_run = TaskRun {
            prompt: materialize_prompt(
                self.task,
                self.gate_cmds,
                &self.paths.artifacts(),
                self.retry,
            ),
            profile: self.profile.clone(),
            workspace: self.workspace.to_path_buf(),
            gate_cmds: self.gate_cmds.to_vec(),
            resume_session: self.resume_session.clone(),
            settings_path,
            ordered_artifacts: self
                .task
                .artifacts_out
                .iter()
                .map(|id| artifact_path(&self.paths.artifacts(), id.as_str()))
                .collect(),
        };

        Ok(self
            .adapter
            .build(&task_run)?
            .stdin(self.adapter.stdin_payload(&task_run).as_bytes().to_vec())
            .settings_file(task_run.settings_path.clone()))
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct ImplementerBinding<'a> {
    pub(crate) tier: Tier,
    pub(crate) agent: &'a str,
    pub(crate) model: &'a str,
    pub(crate) effort: Effort,
}

impl<'a> ImplementerBinding<'a> {
    pub(crate) fn of_rung(rung: &'a crate::route::Rung, effort: Effort) -> Self {
        Self {
            tier: rung.tier,
            agent: &rung.binding.agent,
            model: &rung.binding.model,
            effort,
        }
    }

    pub(crate) fn of_frozen(binding: &'a crate::topology::events::RungBinding) -> Self {
        Self {
            tier: binding.tier,
            agent: &binding.agent,
            model: &binding.model,
            effort: binding.effort,
        }
    }
}

pub(crate) fn implementer_profile(
    binding: ImplementerBinding<'_>,
    pool: Option<String>,
) -> WorkerProfile {
    WorkerProfile {
        name: format!("{}-{}", binding.tier, binding.model),
        agent: binding.agent.to_owned(),
        model: binding.model.to_owned(),
        pool: pool.unwrap_or_default(),
        permissions: PermissionMode::Edit,
        effort: Some(binding.effort),
        max_turns: None,
        extra_args: Vec::new(),
    }
}

fn included(kind: PoolKind) -> bool {
    match kind {
        PoolKind::SubscriptionWindow | PoolKind::RequestPool | PoolKind::Unmetered => true,
        PoolKind::Credits | PoolKind::ApiKey => false,
    }
}

/// `agent`'s pools in file order, less every `Credits` and `ApiKey` pool, budgeted or not,
/// while it lists a `SubscriptionWindow`, `RequestPool` or `Unmetered` one.
pub(crate) fn candidate_pools<'a>(agent: &str, pools: &'a [Pool]) -> Vec<&'a Pool> {
    let mut listed: Vec<&Pool> = pools.iter().filter(|pool| pool.agent == agent).collect();
    if listed.iter().any(|pool| included(pool.kind)) {
        listed.retain(|pool| included(pool.kind));
    }
    listed
}

pub(crate) fn pool_for<'a>(agent: &str, pools: &'a [Pool]) -> Option<&'a Pool> {
    candidate_pools(agent, pools).into_iter().next()
}

pub struct FrozenPlans<'a> {
    pub adapters: &'a dyn AdapterSource,
    pub paths: &'a RunPaths,
    pub gates: &'a [crate::gates::ShellGate],
    pub pools: &'a [Pool],
    pub caps: &'a [(String, crate::agent::Caps)],
    pub worker_timeout: Duration,
    pub decisions: &'a [String],
}

impl FrozenPlans<'_> {
    fn cli_version(&self, agent: &str) -> Option<String> {
        self.caps
            .iter()
            .find(|(name, _)| name == agent)
            .map(|(_, caps)| caps.version.clone())
    }

    /// Every recorded gate, as the plan a snapshot runs it from.
    fn gate_plans(&self) -> Vec<GatePlan> {
        self.gates
            .iter()
            .map(|gate| {
                let (command, timeout) = gate.command();
                GatePlan {
                    name: gate.name.clone(),
                    command,
                    timeout,
                }
            })
            .collect()
    }

    /// The review passes `entry` obliges against `implementer`, each at the
    /// run's frozen review effort and in its own pool.
    fn reviewer_plans(
        &self,
        entry: &crate::topology::registry::TaskEntry,
        implementer: &crate::review::PassBinding,
    ) -> Vec<ReviewerPlan> {
        let pass_timeout = Duration::from_secs(entry.reviews.pass_timeout_secs);
        let Some(bindings) = entry.reviews.bindings() else {
            return Vec::new();
        };
        crate::review::passes_for(bindings, implementer)
            .into_iter()
            .map(|pass| ReviewerPlan {
                agent: AgentId::new(&pass.binding.agent),
                preflight_cli_version: self.cli_version(&pass.binding.agent),
                profile: {
                    let mut profile = pass.profile(entry.ladder.effort.review);
                    profile.pool = self.pool_for(&pass.binding.agent).unwrap_or_default();
                    profile
                },
                lens: pass.lens,
                timeout: pass_timeout,
            })
            .collect()
    }
}

impl AttemptPlans for FrozenPlans<'_> {
    fn pool_for(&self, agent: &str) -> Option<String> {
        pool_for(agent, self.pools).map(|pool| pool.name.clone())
    }

    fn pools_for(&self, agent: &str) -> Vec<String> {
        candidate_pools(agent, self.pools)
            .into_iter()
            .map(|pool| pool.name.clone())
            .collect()
    }

    fn inputs(&self, request: &InputsRequest<'_>) -> Result<ReviewInputs, UpstrokeError> {
        let entry = request.entry;
        Ok(ReviewInputs {
            title: entry.spec.title.clone(),
            body: entry.spec.body.clone(),
            acceptance: entry.spec.acceptance.clone(),
            diff: request.diff.clone(),
            artifacts: super::attempt::load_artifacts(
                &self.paths.artifacts(),
                WorkerSubject::of_frozen(&entry.spec),
            ),
            decisions: self
                .decisions
                .iter()
                .chain(request.decisions)
                .cloned()
                .collect(),
            stem: crate::util::filename_component(entry.display_id.as_str()),
        })
    }

    fn verification(
        &self,
        request: &super::topology::attempt::VerificationRequest<'_>,
    ) -> Result<super::topology::attempt::VerificationPlan, UpstrokeError> {
        Ok(super::topology::attempt::VerificationPlan {
            gates: self.gate_plans(),
            reviewers: self.reviewer_plans(request.entry, &request.implementer),
        })
    }

    fn reported_caps(&self) -> Vec<(String, crate::agent::Caps)> {
        self.caps.to_vec()
    }

    fn plan(&self, request: &PlanRequest<'_>) -> Result<AttemptPlan, UpstrokeError> {
        let entry = request.entry;
        let profile = implementer_profile(
            ImplementerBinding::of_frozen(&request.binding),
            request.pool.clone(),
        );
        let pool = pool_option(&profile.pool);
        let credential_profile = pool
            .as_deref()
            .and_then(|name| self.pools.iter().find(|listed| listed.name == name))
            .and_then(|listed| listed.profile.as_ref())
            .map(PathBuf::from);
        let adapter = self
            .adapters
            .get(&profile.agent)
            .ok_or_else(|| UpstrokeError::Agent {
                message: format!("no adapter registered for agent `{}`", profile.agent),
            })?;

        let gate_cmds: Vec<String> = self.gates.iter().map(|gate| gate.cmd.clone()).collect();

        let brief = (!request.feedback.is_empty()).then(|| RetryBrief {
            resumed: request.resume_session.is_some(),
            feedback: request.feedback.clone(),
        });
        let worker = WorkerAssembly {
            adapter,
            profile: &profile,
            task: WorkerSubject::of_frozen(&entry.spec),
            gate_cmds: &gate_cmds,
            paths: self.paths,
            stem: &crate::util::filename_component(entry.display_id.as_str()),
            attempt: request.attempt.0,
            retry: brief.as_ref(),
            workspace: request.workspace,
            resume_session: request.resume_session.as_ref().map(|id| id.0.clone()),
        }
        .command()?;

        let gates = self.gate_plans();

        let implementer =
            crate::review::PassBinding::new(&request.binding.agent, &request.binding.model);
        let reviewers = self.reviewer_plans(entry, &implementer);

        Ok(AttemptPlan {
            attempt: request.attempt,
            rung: request.rung,
            binding: request.binding.clone(),
            pool,
            credential_profile,
            resume_session: request.resume_session.clone(),
            materialization_observed: request.materialization_observed,
            agent: AgentId::new(&profile.agent),
            session_resume: self
                .caps
                .iter()
                .find(|(name, _)| name == &profile.agent)
                .is_some_and(|(_, caps)| caps.session_resume),
            worker,
            worker_timeout: self.worker_timeout,
            gates,
            reviewers,
        })
    }
}

pub struct SharedPlans {
    pub adapters: Arc<dyn AdapterSource + Send + Sync>,
    pub paths: RunPaths,
    pub gates: Vec<crate::gates::ShellGate>,
    pub pools: Vec<crate::capacity::Pool>,
    pub caps: Vec<(String, crate::agent::Caps)>,
    pub worker_timeout: Duration,
    pub decisions: Vec<String>,
}

impl SharedPlans {
    fn frozen(&self) -> FrozenPlans<'_> {
        FrozenPlans {
            adapters: &*self.adapters,
            paths: &self.paths,
            gates: &self.gates,
            pools: &self.pools,
            caps: &self.caps,
            worker_timeout: self.worker_timeout,
            decisions: &self.decisions,
        }
    }
}

impl AttemptPlans for SharedPlans {
    fn pool_for(&self, agent: &str) -> Option<String> {
        self.frozen().pool_for(agent)
    }

    fn pools_for(&self, agent: &str) -> Vec<String> {
        self.frozen().pools_for(agent)
    }

    fn inputs(&self, request: &InputsRequest<'_>) -> Result<ReviewInputs, UpstrokeError> {
        self.frozen().inputs(request)
    }

    fn verification(
        &self,
        request: &super::topology::attempt::VerificationRequest<'_>,
    ) -> Result<super::topology::attempt::VerificationPlan, UpstrokeError> {
        self.frozen().verification(request)
    }

    fn reported_caps(&self) -> Vec<(String, crate::agent::Caps)> {
        self.frozen().reported_caps()
    }

    fn plan(&self, request: &PlanRequest<'_>) -> Result<AttemptPlan, UpstrokeError> {
        self.frozen().plan(request)
    }
}
