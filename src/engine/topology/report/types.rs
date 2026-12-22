use serde::{Deserialize, Serialize};

use crate::events::RunOutcome;
use crate::topology::events::{
    BindingOverride, BudgetStop, CandidateRef, FrozenQuestion, PreparedDisposition, RunnerPolicy,
    VerificationRecord,
};
use crate::topology::paths::PathSet;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TopologyReport {
    pub schema: u32,
    pub run_id: String,
    pub outcome: Option<RunOutcome>,
    pub halted_at: Option<u32>,
    pub epoch: u32,
    pub incarnation: String,
    pub runner: RunnerPolicy,
    pub budget_stop: Option<BudgetStop>,
    pub tasks: Vec<TaskProjection>,
    pub queue: Vec<QueueProjection>,
    pub lineages: Vec<LineageProjection>,
    pub open_questions: Vec<QuestionProjection>,
    pub transaction: Option<TransactionProjection>,
    pub retained_candidates: Vec<RetainedCandidate>,
    pub integration_ledger: Vec<LedgerRow>,
    pub digest: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskProjection {
    pub key: u32,
    pub display_id: String,
    pub origin: String,
    pub lineage: Option<TaskLineage>,
    pub lineage_root: Option<u32>,
    pub state: String,
    pub rung: u32,
    pub attempts_on_rung: u32,
    pub defers: u32,
    pub binding_override: Option<BindingOverride>,
    pub generations: Vec<GenerationProjection>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskLineage {
    pub root: u32,
    pub parent: u32,
    pub index: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GenerationProjection {
    pub id: u32,
    pub class: String,
    pub retained_session: Option<String>,
    pub retained_incarnation: Option<u32>,
    pub base_sha: String,
    pub attempts: u32,
    pub candidate: Option<CandidateRef>,
    pub holds_generation_lease: bool,
    pub holds_candidate_lease: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QueueProjection {
    pub candidate: CandidateRef,
    pub paths: PathSet,
    pub lineage_root: Option<u32>,
    pub verification_deferred: bool,
    pub defers: u32,
    pub sequence: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LineageProjection {
    pub root: u32,
    pub paths: PathSet,
    pub age: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QuestionProjection {
    pub question: FrozenQuestion,
    pub origin: String,
    pub binding: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TransactionProjection {
    pub sequence: u32,
    pub candidate: CandidateRef,
    pub class: String,
    pub expected_head: String,
    pub proposed_sha: String,
    pub disposition: Option<PreparedDisposition>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RetainedCandidate {
    pub key: u32,
    pub generation: u32,
    pub candidates_ref: String,
    pub commit_sha: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LedgerRow {
    pub sequence: u32,
    pub candidate: CandidateRef,
    pub basis: String,
    pub expected_head: Option<String>,
    pub proposed_sha: Option<String>,
    pub terminal: String,
    pub detail: String,
    pub verification: Option<VerificationRecord>,
    pub reviews: u32,
    pub review_cost_usd: Option<f64>,
    pub review_cost_incomplete: bool,
}
