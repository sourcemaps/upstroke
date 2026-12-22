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
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use crate::agent::{AdapterSource, Caps};
use crate::capacity::Pool;
use crate::error::UpstrokeError;
use crate::gates::ShellKind;
use crate::runner::Runner;
use crate::runner::container::resolve::RunnerPreflight;
use crate::topology::events::RunnerPolicy;

use super::identity::{InvocationLedger, PreflightIdentities};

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
}

#[cfg(test)]
mod tests;
