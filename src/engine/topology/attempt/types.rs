use crate::agent::proc::ProcessOutput;
use crate::error::UpstrokeError;
use crate::events::ReviewRecord;
use crate::ir::WorkerProfile;
use crate::review;
use crate::runner::{AgentId, CommandSpec, Runner};
use crate::topology::events::{
    AttemptCharged, AttemptNumber, GenerationId, Materialization, RungBinding, SessionId,
};
use crate::topology::registry::TaskKey;
use crate::workspace_manager::ComposedCommonDir;

use super::super::identity::AttemptIdentities;

#[derive(Debug, Clone)]
pub struct ReviewerPlan {
    pub agent: AgentId,
    pub profile: WorkerProfile,
    pub lens: review::Lens,
    pub preflight_cli_version: Option<String>,
    pub timeout: std::time::Duration,
}

pub struct ReviewInputs {
    pub title: String,
    pub body: String,
    pub acceptance: Vec<String>,
    pub diff: String,
    pub artifacts: Vec<(String, String)>,
    pub decisions: Vec<String>,
    pub stem: String,
}

pub struct PlanRequest<'a> {
    #[allow(dead_code)]
    pub key: crate::topology::registry::TaskKey,
    pub entry: &'a crate::topology::registry::TaskEntry,
    pub attempt: AttemptNumber,
    pub rung: u32,
    pub binding: RungBinding,
    pub pool: Option<String>,
    pub workspace: &'a std::path::Path,
    pub resume_session: Option<SessionId>,
    pub feedback: Vec<crate::events::Feedback>,
    pub materialization_observed: Option<Materialization>,
}

pub struct InputsRequest<'a> {
    pub entry: &'a crate::topology::registry::TaskEntry,
    pub diff: String,
    /// The person's decisions about this task its review is given: what the operator answered
    /// in words (`run::Brief::decisions`, J2).
    pub decisions: &'a [String],
}

pub struct VerificationRequest<'a> {
    pub entry: &'a crate::topology::registry::TaskEntry,
    pub implementer: review::PassBinding,
}

#[derive(Debug, Clone)]
pub struct VerificationPlan {
    pub gates: Vec<GatePlan>,
    pub reviewers: Vec<ReviewerPlan>,
}

pub trait AttemptPlans {
    fn inputs(&self, request: &InputsRequest<'_>) -> Result<ReviewInputs, UpstrokeError>;

    fn pool_for(&self, agent: &str) -> Option<String>;

    fn pools_for(&self, agent: &str) -> Vec<String> {
        self.pool_for(agent).into_iter().collect()
    }

    fn plan(&self, request: &PlanRequest<'_>) -> Result<AttemptPlan, UpstrokeError>;

    fn verification(
        &self,
        request: &VerificationRequest<'_>,
    ) -> Result<VerificationPlan, UpstrokeError>;
}

pub trait ReviewInputPolicy {
    fn problem(
        &self,
        worktree: &std::path::Path,
        tree: &str,
    ) -> Result<Option<String>, UpstrokeError>;

    fn problem_in_work_tree(
        &self,
        worktree: &std::path::Path,
        _checkout: &std::path::Path,
        tree: &str,
    ) -> Result<Option<String>, UpstrokeError> {
        self.problem(worktree, tree)
    }
}

pub trait ReviewPasses {
    fn run(
        &self,
        cx: &review::ReviewCx<'_>,
        runner: &dyn Runner,
        invocations: &review::ReviewInvocations,
    ) -> Result<review::ReviewOutcome, UpstrokeError>;
}

pub trait ReviewAccount {
    fn charge(&mut self, review: &ReviewRecord);
}

pub struct NoReviewAccount;

impl ReviewAccount for NoReviewAccount {
    fn charge(&mut self, _review: &ReviewRecord) {}
}

#[derive(Debug, Clone)]
pub struct AttemptPlan {
    pub attempt: AttemptNumber,
    pub rung: u32,
    pub binding: RungBinding,
    pub pool: Option<String>,
    pub credential_profile: Option<std::path::PathBuf>,
    pub resume_session: Option<SessionId>,
    pub materialization_observed: Option<Materialization>,
    pub agent: AgentId,
    pub session_resume: bool,
    pub worker: CommandSpec,
    pub worker_timeout: std::time::Duration,
    pub gates: Vec<GatePlan>,
    pub reviewers: Vec<ReviewerPlan>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GatePlan {
    pub name: String,
    pub command: CommandSpec,
    pub timeout: std::time::Duration,
}

#[derive(Debug, Clone)]
pub struct AttemptRun {
    pub identities: AttemptIdentities,
    pub worker: ProcessOutput,
    pub worker_common_dir: ComposedCommonDir,
}

/// What an attempt has been charged so far: its worker's price and the review passes that
/// returned, in order. [`attempt_body`](super::attempt_body) fills it for its caller, which still
/// holds it when the attempt ends in an error.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AttemptSpend {
    worker_usd: Option<f64>,
    reviews: Vec<ReviewRecord>,
}

/// A reported price, or unknown where it is not finite or is below zero: that is no amount, and
/// the fold refuses a charge that holds it.
fn usable_price(reported: Option<f64>) -> Option<f64> {
    reported.filter(|price| price.is_finite() && *price >= 0.0)
}

impl AttemptSpend {
    /// Keeps the price the worker reported, as unknown if it is no amount.
    pub fn worker_reported(&mut self, cost_usd: Option<f64>) {
        self.worker_usd = usable_price(cost_usd);
    }

    /// The record of this spend for one attempt; `None` when there is neither a price nor a
    /// review pass to record.
    #[must_use]
    pub fn charge(
        &self,
        key: TaskKey,
        generation: GenerationId,
        attempt: AttemptNumber,
    ) -> Option<AttemptCharged> {
        if self.worker_usd.is_none() && self.reviews.is_empty() {
            return None;
        }
        Some(AttemptCharged {
            key,
            generation,
            attempt,
            cost_usd: self.worker_usd,
            reviews: self.reviews.clone(),
        })
    }
}

impl ReviewAccount for AttemptSpend {
    /// Keeps a copy of a pass that returned, with its price as unknown if it is no amount.
    fn charge(&mut self, review: &ReviewRecord) {
        self.reviews.push(ReviewRecord {
            cost_usd: usable_price(review.cost_usd),
            ..review.clone()
        });
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Capture {
    pub tree: String,
    pub parent: String,
    pub unresolved: Vec<String>,
}
