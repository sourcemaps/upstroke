use crate::agent::Caps;
use crate::agent::proc::ProcessOutput;
use crate::error::UpstrokeError;
use crate::events::ReviewRecord;
use crate::ir::{WorkerProfile, usable_price};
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

    /// What the run's probes reported, by agent.
    fn reported_caps(&self) -> Vec<(String, Caps)> {
        Vec::new()
    }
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

/// Where the review passes of a judgement are charged, in the order they run.
pub trait ReviewAccount {
    /// Charges a pass that returned.
    fn charge(&mut self, review: &ReviewRecord);

    /// Charges what the pass now running has cost so far. The next `charge` or `charge_so_far`
    /// takes its place.
    fn charge_so_far(&mut self, review: &ReviewRecord);
}

pub struct NoReviewAccount;

impl ReviewAccount for NoReviewAccount {
    fn charge(&mut self, _review: &ReviewRecord) {}

    fn charge_so_far(&mut self, _review: &ReviewRecord) {}
}

/// The review passes that were charged, in order, each with its price as unknown if it is no
/// amount. A pass that is still running is the last of them, at what it has cost so far.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SpendAccount {
    passes: Vec<ReviewRecord>,
    last_is_running: bool,
}

impl SpendAccount {
    #[must_use]
    pub fn passes(&self) -> &[ReviewRecord] {
        &self.passes
    }

    #[must_use]
    pub fn into_passes(self) -> Vec<ReviewRecord> {
        self.passes
    }

    /// Keeps a copy of `review` as the last pass, in place of one that was still running.
    fn keep(&mut self, review: &ReviewRecord, running: bool) {
        if self.last_is_running {
            self.passes.pop();
        }
        self.passes.push(ReviewRecord {
            cost_usd: usable_price(review.cost_usd),
            ..review.clone()
        });
        self.last_is_running = running;
    }
}

impl ReviewAccount for SpendAccount {
    fn charge(&mut self, review: &ReviewRecord) {
        self.keep(review, false);
    }

    fn charge_so_far(&mut self, review: &ReviewRecord) {
        self.keep(review, true);
    }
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

/// What an attempt has been charged so far: its worker's price and its review passes, in order. A
/// pass that is still running is among them, last, once one of its processes has returned.
/// [`attempt_body`](super::attempt_body) fills it for its caller, which still holds it when the
/// attempt ends in an error.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AttemptSpend {
    worker_usd: Option<f64>,
    reviews: SpendAccount,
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
        let reviews = self.reviews.passes();
        if self.worker_usd.is_none() && reviews.is_empty() {
            return None;
        }
        Some(AttemptCharged {
            key,
            generation,
            attempt,
            cost_usd: self.worker_usd,
            reviews: reviews.to_vec(),
        })
    }
}

impl ReviewAccount for AttemptSpend {
    fn charge(&mut self, review: &ReviewRecord) {
        self.reviews.charge(review);
    }

    fn charge_so_far(&mut self, review: &ReviewRecord) {
        self.reviews.charge_so_far(review);
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Capture {
    pub tree: String,
    pub parent: String,
    /// The conflicted paths the worker left undeclared: why the capture
    /// refused the conflict's resolution and staged nothing.
    pub unresolved: Vec<String>,
    /// Why the capture carries the base's tree though it is not a conflict's
    /// refusal: what it found in the worktree before its Git staged anything
    /// there, or after it staged only the declared resolutions and the
    /// changes under a directory the manifest displaced.
    pub refused: Option<String>,
}
