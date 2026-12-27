mod register;
mod sign_in;

pub use self::register::{Carried, Registrar};
pub(super) use self::register::{Registering, Slots};
#[cfg_attr(
    not(test),
    expect(
        unused_imports,
        reason = "re-exported at `engine::topology::preflight::MAX_ACCOUNTS_PER_AGENT`"
    )
)]
pub(super) use self::sign_in::MAX_ACCOUNTS_PER_AGENT;
pub(in crate::engine) use self::sign_in::coordinator_environment;
use self::sign_in::refused;
pub(super) use self::sign_in::{Account, SignIn, refuse_signed_out, refuse_unusable_profiles};

use std::ffi::OsString;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use crate::agent::{AdapterSource, Caps, check_binding};
use crate::capacity::Pool;
use crate::capacity::usage::unix_from_rfc3339;
use crate::error::UpstrokeError;
use crate::gates::ShellKind;
use crate::ir::{Effort, Plan, Tier};
use crate::review::{PassBinding, ReviewBindings};
use crate::runner::Runner;
use crate::runner::container::resolve::RunnerPreflight;
use crate::topology::events::{BindingOverride, RunStarted4, RunnerPolicy};
use crate::topology::registry::{TaskKey, TaskRegistry};

use super::identity::{InvocationLedger, PreflightIdentities};
use super::seams::TimeSource;

/// What a run binds a model for, in the words a refusal uses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum BindingRole {
    Implementer { task: String, tier: Tier },
    PrimaryReviewer,
    AlternativeReviewer,
    SecondOpinion { task: String },
    Chosen { task: String },
}

impl fmt::Display for BindingRole {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Implementer { task, tier } => {
                write!(f, "the implementer of task `{task}` at tier `{tier}`")
            }
            Self::PrimaryReviewer => f.write_str("the primary reviewer"),
            Self::AlternativeReviewer => f.write_str("the alternative reviewer"),
            Self::SecondOpinion { task } => write!(f, "the second opinion of task `{task}`"),
            Self::Chosen { task } => write!(f, "the binding chosen for task `{task}`"),
        }
    }
}

/// An agent and model that a run binds, with the role and the effort it runs at there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct RunBinding {
    pub(super) role: BindingRole,
    pub(super) binding: PassBinding,
    pub(super) effort: Effort,
}

impl RunBinding {
    /// The one-off binding that an answer chose for `task`.
    pub(super) fn chosen(task: &str, one_off: &BindingOverride) -> Self {
        Self {
            role: BindingRole::Chosen {
                task: task.to_owned(),
            },
            binding: PassBinding::new(one_off.agent.as_str(), one_off.model.as_str()),
            effort: one_off.effort,
        }
    }
}

impl fmt::Display for RunBinding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self {
            role,
            binding,
            effort,
        } = self;
        write!(f, "{role} is `{}` at effort `{effort}`", binding.describe())
    }
}

/// Every binding in the record of a new run: each rung of each chain and, unless reviews are off,
/// the reviewers of each task of `plan`, whose order the recorded second opinions follow.
///
/// A reviewer that several tasks share is listed once for each of them.
pub(super) fn record_bindings(record: &RunStarted4, plan: &Plan) -> Vec<RunBinding> {
    let efforts = record.effort_policy;
    let mut found = Vec::new();
    for chain in &record.chains {
        for rung in chain.bindings.iter().flatten() {
            found.push(RunBinding {
                role: BindingRole::Implementer {
                    task: chain.task.clone(),
                    tier: rung.tier,
                },
                binding: PassBinding::new(rung.agent.as_str(), rung.model.as_str()),
                effort: efforts.implementation_for(rung.tier),
            });
        }
    }
    if record.reviews.enabled != Some(false) {
        for (index, task) in plan.tasks.iter().enumerate() {
            let reviews = ReviewBindings::of_plan(&record.reviews, index);
            found.extend(reviewers(task.id.as_str(), reviews, efforts.review));
        }
    }
    found
}

/// Every binding in the registry of a saved run, repairs included: each rung of each entry, the
/// one-off binding that `chosen` holds for it, and its reviewers unless reviews are off.
///
/// Finished tasks and passed rungs count. An agent that a question offers and nobody chose does
/// not. A reviewer that several entries share is listed once for each of them.
pub(super) fn registry_bindings<'a>(
    registry: &TaskRegistry,
    chosen: impl Fn(TaskKey) -> Option<&'a BindingOverride>,
) -> Vec<RunBinding> {
    let mut found = Vec::new();
    for entry in registry.entries() {
        let task = entry.display_id.as_str();
        let efforts = entry.ladder.effort;
        for rung in &entry.ladder.rungs {
            found.push(RunBinding {
                role: BindingRole::Implementer {
                    task: task.to_owned(),
                    tier: rung.tier,
                },
                binding: PassBinding::new(rung.agent.as_str(), rung.model.as_str()),
                effort: efforts.implementation_for(rung.tier),
            });
        }
        if let Some(one_off) = chosen(entry.key) {
            found.push(RunBinding::chosen(task, one_off));
        }
        if let Some(reviews) = entry.reviews.bindings() {
            found.extend(reviewers(task, reviews, efforts.review));
        }
    }
    found
}

/// The reviewers `reviews` names for `task`. The alternative counts even if the task never asks it.
fn reviewers(
    task: &str,
    reviews: ReviewBindings<'_>,
    effort: Effort,
) -> impl Iterator<Item = RunBinding> {
    let second_opinion = BindingRole::SecondOpinion {
        task: task.to_owned(),
    };
    [
        (BindingRole::PrimaryReviewer, reviews.primary),
        (BindingRole::AlternativeReviewer, reviews.alternative),
        (second_opinion, reviews.second_opinion),
    ]
    .into_iter()
    .filter_map(move |(role, binding)| {
        binding.cloned().map(|binding| RunBinding {
            role,
            binding,
            effort,
        })
    })
}

/// The first of `bindings` that its agent cannot run by what the probes reported in `caps`, with
/// the reason [`check_binding`] gives.
///
/// Retirements are judged at the time of `clock`, or of the system where `clock` shows no time.
pub(super) fn first_unsupported<'a>(
    bindings: &'a [RunBinding],
    caps: &[(String, Caps)],
    clock: &dyn TimeSource,
) -> Option<(&'a RunBinding, String)> {
    let now_unix =
        unix_from_rfc3339(&clock.now_rfc3339()).unwrap_or_else(crate::util::unix_seconds_now);
    bindings.iter().find_map(|bound| {
        let PassBinding { agent, model } = &bound.binding;
        let reported = caps
            .iter()
            .find_map(|(probed, caps)| (probed == agent).then_some(caps));
        check_binding(agent, reported, model, bound.effort, now_unix)
            .err()
            .map(|reason| (bound, reason))
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Probed {
    pub agents: Vec<String>,
    pub caps: Vec<(String, Caps)>,
}

impl Probed {
    #[must_use]
    pub fn agents(&self) -> &[String] {
        &self.agents
    }
}

pub struct RunPreflight<'a> {
    runner: &'a dyn Runner,
    adapters: &'a dyn AdapterSource,
    shell: ShellKind,
    workspace: PathBuf,
    agents: Vec<String>,
    pools: Vec<Pool>,
    environment: fn(&str) -> Option<OsString>,
    ledger: Mutex<InvocationLedger>,
    probed: Mutex<Option<Probed>>,
}

impl std::fmt::Debug for RunPreflight<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("RunPreflight")
            .field("shell", &self.shell)
            .field("workspace", &self.workspace)
            .field("agents", &self.agents)
            .finish_non_exhaustive()
    }
}

impl<'a> RunPreflight<'a> {
    #[must_use]
    pub fn new(
        runner: &'a dyn Runner,
        adapters: &'a dyn AdapterSource,
        shell: ShellKind,
        workspace: &Path,
        agents: Vec<String>,
    ) -> Self {
        Self {
            runner,
            adapters,
            shell,
            workspace: workspace.to_path_buf(),
            agents,
            pools: Vec::new(),
            environment: coordinator_environment,
            ledger: Mutex::new(InvocationLedger::new()),
            probed: Mutex::new(None),
        }
    }

    #[must_use]
    pub fn with_pools(mut self, pools: &[Pool]) -> Self {
        self.pools = pools.to_vec();
        self
    }

    #[must_use]
    fn reading_environment(mut self, environment: fn(&str) -> Option<OsString>) -> Self {
        self.environment = environment;
        self
    }

    #[must_use]
    pub fn probed(&self) -> Option<Probed> {
        self.probed
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    #[must_use]
    pub fn ledgers_balance(&self) -> bool {
        self.ledger
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .balances()
    }

    #[must_use]
    pub fn settlements(&self) -> (usize, usize) {
        let ledger = self.ledger.lock().unwrap_or_else(PoisonError::into_inner);
        (ledger.completed(), ledger.cancelled())
    }

    #[must_use]
    pub fn running(&self) -> Vec<String> {
        self.ledger
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .running()
            .into_iter()
            .map(str::to_owned)
            .collect()
    }

    fn registering(&self) -> Registering<'_, Mutex<InvocationLedger>> {
        Registering::new(self.runner, &self.ledger, Slots::Probe)
    }
}

impl RunnerPreflight for RunPreflight<'_> {
    /// Run pre-flight certification before resuming a run: reject unusable pool
    /// profiles, probe the recorded shell, and probe each recorded agent CLI
    /// and its sign-in.
    ///
    /// Every invocation registered before a refusal is settled with one
    /// exception: a probe whose process the Runner could not establish as ended
    /// (`ProcessFate::Unresolved`) is not settled; its registration stays
    /// running and keeps its pair until this process exits, so the ledger does
    /// not balance.
    fn certify(&self, policy: &RunnerPolicy) -> Result<(), UpstrokeError> {
        refuse_unusable_profiles(&self.pools, policy, self.environment)?;
        let registering = self.registering();
        let shell_id = PreflightIdentities::shell(0)?;
        crate::runner::host::run_shell_probe(
            &registering,
            self.shell,
            self.workspace.clone(),
            shell_id,
        )
        .map_err(|error| refused(policy, &format!("the recorded shell: {error}")))?;

        let mut caps = Vec::with_capacity(self.agents.len());
        for agent in &self.agents {
            let adapter = self.adapters.get(agent).ok_or_else(|| {
                refused(policy, &format!("no adapter is registered for `{agent}`"))
            })?;
            let probed = adapter
                .probe(&registering)
                .map_err(|error| refused(policy, &format!("the `{agent}` CLI: {error}")))?;
            let accounts = Account::of_agent(&self.pools, agent)?;
            refuse_signed_out(agent, adapter, &probed, &registering, &accounts).map_err(
                |failure| match failure {
                    SignIn::SignedOut(refusal) => refusal,
                    SignIn::Undiscovered(error) => refused(
                        policy,
                        &format!("the `{agent}` CLI's sign-in discovery: {error}"),
                    ),
                },
            )?;
            caps.push((agent.clone(), probed));
        }

        let probed = Probed {
            agents: self.agents.clone(),
            caps,
        };
        *self.probed.lock().unwrap_or_else(PoisonError::into_inner) = Some(probed);
        Ok(())
    }

    fn reported_caps(&self) -> Vec<(String, Caps)> {
        self.probed().map(|probed| probed.caps).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests;
