#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::path::PathBuf;
use std::time::Duration;

use crate::agent::AdapterSource;
use crate::error::UpstrokeError;
use crate::interaction::{self, AnswerSource, InteractionMode, Sleeper};
use crate::rundir::{self, RunPaths};
#[cfg(test)]
use crate::workspace::Workspace;

pub const DEFAULT_ATTEMPT_TIMEOUT: Duration = Duration::from_secs(30 * 60);

pub const DEFAULT_MAX_DEFERS: u32 = 3;

#[cfg(test)]
pub(super) type AfterCandidateCapture =
    fn(&Workspace, &crate::workspace::CapturedCandidate) -> Result<(), UpstrokeError>;

#[derive(Debug, Clone)]
pub struct RunOptions {
    pub plan_path: PathBuf,
    pub config_path: Option<PathBuf>,
    pub pools_path: Option<PathBuf>,
    pub repo_root: PathBuf,
    pub attempt_timeout: Duration,
    pub interaction: Option<InteractionMode>,
    pub defer_backoff: Duration,
    pub max_defers: u32,
    pub private_root: Option<PathBuf>,
    pub wait_on_block: Option<Duration>,
    pub budget_usd: Option<f64>,
    #[cfg(test)]
    pub(super) after_candidate_capture: Option<AfterCandidateCapture>,
    #[cfg(test)]
    pub(super) log_hooks: Option<fn() -> Box<dyn crate::events::log::EventHooks>>,
    #[cfg(test)]
    pub(crate) legacy_writer: bool,
    #[cfg(test)]
    pub(super) coordinator_environment: Option<fn(&str) -> Option<std::ffi::OsString>>,
}

impl RunOptions {
    pub fn new(plan_path: PathBuf, repo_root: PathBuf) -> Self {
        Self {
            plan_path,
            config_path: None,
            pools_path: None,
            repo_root,
            attempt_timeout: DEFAULT_ATTEMPT_TIMEOUT,
            interaction: None,
            defer_backoff: interaction::DEFAULT_DEFER_BACKOFF,
            max_defers: DEFAULT_MAX_DEFERS,
            private_root: None,
            wait_on_block: None,
            budget_usd: None,
            #[cfg(test)]
            after_candidate_capture: None,
            #[cfg(test)]
            log_hooks: None,
            #[cfg(test)]
            legacy_writer: false,
            #[cfg(test)]
            coordinator_environment: None,
        }
    }

    pub(super) fn writes_topology(&self) -> bool {
        #[cfg(test)]
        if self.legacy_writer {
            return false;
        }
        crate::topology::schema::fresh_writer_schema(
            crate::topology::schema::WriterSelector::Production,
        ) == crate::topology::schema::TOPOLOGY_SCHEMA
    }

    pub(super) fn profile_environment(&self) -> fn(&str) -> Option<std::ffi::OsString> {
        #[cfg(test)]
        if let Some(environment) = self.coordinator_environment {
            return environment;
        }
        super::topology::preflight::coordinator_environment
    }

    pub(super) fn paths(&self, run_id: &str) -> Result<RunPaths, UpstrokeError> {
        match &self.private_root {
            Some(root) => Ok(RunPaths::with_private_root(&self.repo_root, run_id, root)),
            None => RunPaths::new(&self.repo_root, run_id),
        }
    }
}

pub struct Harness<'a> {
    pub adapters: &'a dyn AdapterSource,
    pub answers: Option<&'a dyn AnswerSource>,
    pub sleeper: Option<&'a dyn Sleeper>,
}

impl<'a> Harness<'a> {
    pub fn new(adapters: &'a dyn AdapterSource) -> Self {
        Self {
            adapters,
            answers: None,
            sleeper: None,
        }
    }
}

#[derive(Clone)]
pub struct ResumeOptions {
    pub run_id: String,
    pub repo_root: PathBuf,
    pub config_path: Option<PathBuf>,
    pub pools_path: Option<PathBuf>,
    pub interaction: Option<InteractionMode>,
    pub attempt_timeout: Duration,
    pub defer_backoff: Duration,
    pub max_defers: u32,
    pub private_root: Option<PathBuf>,
    pub wait_on_block: Option<Duration>,
    pub budget_usd: Option<f64>,
    /// The opening record of a run of schema 1 to 3, from the reading that accepted its folder.
    /// The resume compares it with what the log holds under its locks.
    pub(crate) accepted_opening: Option<crate::events::RunStarted>,
    pub(crate) amendment: Option<crate::topology::events::PlanAmended>,
    pub(crate) composed_from: Option<crate::topology::events::RunStarted4>,
    pub(crate) composed_over: Option<Vec<crate::topology::registry::TaskEntry>>,
    #[cfg(test)]
    pub(crate) legacy_resume: bool,
}

impl ResumeOptions {
    pub fn new(run_id: String, repo_root: PathBuf) -> Self {
        Self {
            run_id,
            repo_root,
            config_path: None,
            pools_path: None,
            interaction: None,
            attempt_timeout: DEFAULT_ATTEMPT_TIMEOUT,
            defer_backoff: interaction::DEFAULT_DEFER_BACKOFF,
            max_defers: DEFAULT_MAX_DEFERS,
            private_root: None,
            wait_on_block: None,
            budget_usd: None,
            accepted_opening: None,
            amendment: None,
            composed_from: None,
            composed_over: None,
            #[cfg(test)]
            legacy_resume: false,
        }
    }

    /// Whether a run with a schema 1 to 3 log may go on. Only the tests of the engine that drove
    /// those runs ask for it, and this goes with that engine.
    pub(super) fn resumes_a_legacy_run(&self) -> bool {
        #[cfg(test)]
        {
            self.legacy_resume
        }
        #[cfg(not(test))]
        {
            false
        }
    }

    /// A copy with the run's full id, or `None` when these options hold it already.
    pub(super) fn with_full_id(&self) -> Result<Option<Self>, UpstrokeError> {
        // GUARD amended_resume_borrows_unchanged_options:
        // an amendment already carries the full id; only ordinary resume owns a copy
        // in which the resolved id is substituted.
        if self.composed_from.is_some() {
            return Ok(None);
        }
        let mut looked_up = self.clone();
        looked_up.run_id = rundir::resolve_run_id(&self.repo_root, &self.run_id)?;
        Ok(Some(looked_up))
    }
}

impl std::fmt::Debug for ResumeOptions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ResumeOptions")
            .field("run_id", &self.run_id)
            .field("repo_root", &self.repo_root)
            .field("config_path", &self.config_path)
            .field("pools_path", &self.pools_path)
            .field("interaction", &self.interaction)
            .field("attempt_timeout", &self.attempt_timeout)
            .field("defer_backoff", &self.defer_backoff)
            .field("max_defers", &self.max_defers)
            .field("private_root", &self.private_root)
            .field("wait_on_block", &self.wait_on_block)
            .field("budget_usd", &self.budget_usd)
            .field("accepted_opening", &self.accepted_opening)
            .field("amendment", &self.amendment)
            .field("composed_from", &self.composed_from)
            .field(
                "composed_over",
                &self
                    .composed_over
                    .as_ref()
                    .map(|read| read.iter().map(|entry| entry.key).collect::<Vec<_>>()),
            )
            .finish()
    }
}
