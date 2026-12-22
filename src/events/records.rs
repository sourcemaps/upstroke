#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::ir::{Answer, Effort, Question, QuestionId, ResolvedEffortPolicy, Tier};
use crate::ladder::{FailureKind, FailureOrigin};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Event {
    pub ts: String,
    #[serde(flatten)]
    pub body: EventBody,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum EventBody {
    RunStarted {
        data: Box<RunStarted>,
    },
    RunResumed {
        data: RunResumed,
    },
    RunSchemaUpgraded {
        data: RunSchemaUpgraded,
    },
    AttemptStarted {
        task: String,
        attempt: u32,
        rung: u32,
        profile: String,
        data: AttemptStarted,
    },
    AttemptFinished {
        task: String,
        attempt: u32,
        rung: u32,
        profile: String,
        data: Box<AttemptRecord>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        parking: Option<Box<AttemptParking>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        transition: Option<Box<AttemptTransition>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        prepared_commit: Option<Box<PreparedCommit>>,
    },
    AttemptInterrupted {
        task: String,
        attempt: u32,
        rung: u32,
        profile: String,
        data: Box<AttemptRecord>,
    },
    LadderRetry {
        task: String,
        attempt: u32,
        rung: u32,
        data: LadderRetry,
    },
    LadderEscalated {
        task: String,
        attempt: u32,
        rung: u32,
        data: LadderEscalated,
    },
    TaskDeferred {
        task: String,
        data: TaskDeferred,
    },
    DeferWaitElapsed {
        data: DeferWaitElapsed,
    },
    TaskParked {
        task: String,
        data: TaskParked,
    },
    TaskCommitted {
        task: String,
        data: TaskCommitted,
    },
    TaskFailed {
        task: String,
        data: TaskFailed,
    },
    QuestionRaised {
        task: String,
        data: Box<QuestionRaised>,
    },
    QuestionAnswered {
        data: QuestionAnswered,
    },
    DesignDefect {
        data: DesignDefect,
    },
    CapacitySnapshot {
        data: CapacitySnapshot,
    },
    PoolExhausted {
        task: String,
        data: PoolExhausted,
    },
    BudgetExceeded {
        data: BudgetExceeded,
    },
    RunFinished {
        data: RunFinished,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RunStarted {
    pub schema: u32,
    pub upstroke_version: String,
    pub run_id: String,
    pub branch: String,
    pub base_sha: String,
    pub plan_path: String,
    pub config_path: Option<String>,
    pub plan_hash: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub normalized_plan_digest: Option<String>,
    pub private_dir: String,
    pub gates: Vec<String>,
    pub gates_from_config: bool,
    pub interaction_mode: String,
    pub chains: Vec<ChainSummary>,
    #[serde(default)]
    pub effort_policy: Option<ResolvedEffortPolicy>,
    #[serde(default)]
    pub gate_cmds: Option<Vec<GateSummary>>,
    #[serde(default)]
    pub reviews: Option<crate::review::ReviewPlan>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChainSummary {
    pub task: String,
    pub tiers: Vec<Tier>,
    pub attempts_per: u32,
    #[serde(default)]
    pub bindings: Option<Vec<BindingSummary>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BindingSummary {
    pub tier: Tier,
    pub agent: String,
    pub model: String,
    pub pinned: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GateSummary {
    pub name: String,
    pub cmd: String,
    #[serde(rename = "timeout_ms", with = "crate::util::duration_millis")]
    pub timeout: Duration,
    pub shell: crate::gates::ShellKind,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunResumed {
    pub head_sha: String,
    pub interrupted_attempts: u32,
    #[serde(default)]
    pub discarded: Vec<String>,
    #[serde(default)]
    pub gates: Option<Vec<GateSummary>>,
    #[serde(default)]
    pub effort_policy: Option<ResolvedEffortPolicy>,
    #[serde(default)]
    pub reviews: Option<crate::review::ReviewPlan>,
    #[serde(default)]
    pub chains: Option<Vec<ChainSummary>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub normalized_plan_digest: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunSchemaUpgraded {
    pub from: u32,
    pub to: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttemptStarted {
    pub tier: String,
    pub agent: String,
    pub model: String,
    #[serde(default)]
    pub adapter: Option<String>,
    #[serde(default)]
    pub preflight_cli_version: Option<String>,
    #[serde(default)]
    pub effort: Option<Effort>,
    #[serde(default)]
    pub selection_origin: Option<SelectionOrigin>,
    #[serde(default)]
    pub pool: Option<String>,
    pub resume_session: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AttemptRecord {
    pub attempt: u32,
    pub tier: String,
    pub model: String,
    #[serde(default)]
    pub pool: Option<String>,
    pub resumed: bool,
    #[serde(rename = "duration_ms", with = "crate::util::duration_millis")]
    pub duration: Duration,
    pub cost_usd: Option<f64>,
    #[serde(default)]
    pub reviews: Vec<ReviewRecord>,
    pub session_id: Option<String>,
    #[serde(default)]
    pub usage: Option<crate::ir::Usage>,
    pub failure: Option<FailureRecord>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreparedCommit {
    pub branch_ref: String,
    pub parent_sha: String,
    pub tree_sha: String,
    pub commit_sha: String,
    pub message: String,
    pub pin_ref: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttemptParking {
    pub question: Question,
    pub refund_attempt: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", content = "data", rename_all = "snake_case")]
pub enum AttemptTransition {
    Retry(LadderRetry),
    Escalate(LadderEscalated),
    Defer(TaskDeferred),
    Fail(TaskFailed),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReviewRecord {
    pub pass: String,
    pub agent: String,
    pub model: String,
    #[serde(default)]
    pub adapter: Option<String>,
    #[serde(default)]
    pub preflight_cli_version: Option<String>,
    #[serde(default)]
    pub effort: Option<Effort>,
    #[serde(default)]
    pub pool: Option<String>,
    pub cost_usd: Option<f64>,
    pub outcome: ReviewPassOutcome,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SelectionOrigin {
    Auto,
    Pin,
    UserOverride,
    Exploration,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewPassOutcome {
    Passed,
    Failed,
    Unavailable,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FailureRecord {
    pub kind: FailureKind,
    pub origin: FailureOrigin,
    pub reason: String,
    #[serde(default)]
    pub detail: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LadderRetry {
    pub resume: bool,
    pub tier: String,
    pub summary: String,
    pub detail: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LadderEscalated {
    pub to_rung: u32,
    pub tier: String,
    pub summary: String,
    pub detail: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskDeferred {
    pub reason: String,
    pub defers: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeferWaitElapsed {
    #[serde(rename = "waited_ms", with = "crate::util::duration_millis")]
    pub waited: Duration,
    pub round: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskParked {
    pub question: String,
    pub refund_attempt: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskCommitted {
    pub sha: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskFailed {
    pub kind: FailureKind,
    pub reason: String,
    pub halts_run: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuestionRaised {
    pub question: Question,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuestionAnswered {
    pub question: QuestionId,
    pub answer: Answer,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decline_halts_run: Option<bool>,
    pub via: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QuestionAttribution {
    DiscoveredHole,
    DesignDefect,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EffectiveAttribution<'a> {
    Unclassified,
    Discovered,
    Convicted { citation: &'a str },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error(
    "a design_defect conviction cites the design-phase checklist item or precedent that was \
     available and unapplied; no citation, no conviction"
)]
pub struct UncitedConviction;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DesignDefect {
    pub question: QuestionId,
    pub context: String,
    pub answer: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attribution: Option<QuestionAttribution>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub citation: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapacitySnapshot {
    pub strategy: String,
    pub pools: Vec<PoolSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PoolSnapshot {
    pub pool: String,
    pub agent: String,
    pub kind: String,
    pub remaining: String,
    pub confidence: String,
    pub reset_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PoolExhausted {
    pub pool: String,
    pub agent: String,
    pub reset_at: Option<String>,
    pub detail: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BudgetKind {
    Run,
    Task,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BudgetExceeded {
    pub budget: BudgetKind,
    pub limit_usd: f64,
    pub spent_usd: f64,
    pub task: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunOutcome {
    Complete,
    Parked,
    Halted,
    BudgetExceeded,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunFinished {
    pub outcome: RunOutcome,
    pub halted_at: Option<String>,
    pub committed: u32,
    pub parked: u32,
}
