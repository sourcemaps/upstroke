use std::fmt;

use serde::{Deserialize, Serialize};

use crate::events::{BudgetKind, ChainSummary, GateSummary, RunOutcome, RunStarted};
use crate::gates::ShellKind;
use crate::ir::{Effort, QuestionId, QuestionKind, ResolvedEffortPolicy};
use crate::review::ReviewPlan;
use crate::topology::paths::PathPolicy;
use crate::topology::registry::TaskKey;
use crate::topology::schema::TOPOLOGY_SCHEMA;

use super::ids::{CommitSha, Epoch, GitRef, IncarnationId};
use super::runner::RunnerPolicy;
use super::strict;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TopologyLimits {
    pub max_parallel: u32,
    pub max_defers: u32,
    pub max_merge_repairs: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunStarted4 {
    pub schema: u32,
    pub upstroke_version: String,
    pub run_id: String,
    pub incarnation: IncarnationId,
    pub runner: RunnerPolicy,
    pub probed_agents: Vec<String>,
    pub shell: ShellKind,
    pub branch: String,
    pub integration_ref: GitRef,
    pub base_sha: CommitSha,
    pub execution_root: String,
    pub private_dir: String,
    pub plan_path: String,
    #[serde(deserialize_with = "strict::required")]
    pub config_path: Option<String>,
    pub plan_hash: String,
    pub normalized_plan_digest: String,
    pub registry_digest: String,
    pub path_policy: PathPolicy,
    pub limits: TopologyLimits,
    pub gates: Vec<String>,
    pub gates_from_config: bool,
    #[serde(deserialize_with = "strict::list")]
    pub gate_cmds: Vec<GateSummary>,
    pub interaction_mode: String,
    #[serde(deserialize_with = "strict::list")]
    pub chains: Vec<ChainSummary>,
    #[serde(deserialize_with = "strict::field")]
    pub effort_policy: ResolvedEffortPolicy,
    #[serde(deserialize_with = "strict::field")]
    pub reviews: ReviewPlan,
}

impl RunStarted4 {
    pub fn registry_record(&self) -> RunStarted {
        RunStarted {
            schema: self.schema,
            upstroke_version: self.upstroke_version.clone(),
            run_id: self.run_id.clone(),
            branch: self.branch.clone(),
            base_sha: self.base_sha.0.clone(),
            plan_path: self.plan_path.clone(),
            config_path: self.config_path.clone(),
            plan_hash: self.plan_hash.clone(),
            normalized_plan_digest: Some(self.normalized_plan_digest.clone()),
            private_dir: self.private_dir.clone(),
            gates: self.gates.clone(),
            gates_from_config: self.gates_from_config,
            interaction_mode: self.interaction_mode.clone(),
            chains: self.chains.clone(),
            effort_policy: Some(self.effort_policy),
            gate_cmds: Some(self.gate_cmds.clone()),
            reviews: Some(self.reviews.clone()),
        }
    }

    pub fn is_topology_schema(&self) -> bool {
        self.schema == TOPOLOGY_SCHEMA
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunResumed4 {
    pub incarnation: IncarnationId,
    pub runner: RunnerPolicy,
    pub probed_agents: Vec<String>,
    pub upstroke_version: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunFinished4 {
    pub outcome: RunOutcome,
    #[serde(deserialize_with = "strict::required")]
    pub halted_at: Option<TaskKey>,
    pub merged: u32,
    pub parked: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DerivedOutcome {
    NotEnding,
    Ending(RunOutcome),
    FoldError,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BudgetStop {
    pub epoch: Epoch,
    pub budget: BudgetKind,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BudgetExceeded4 {
    pub epoch: Epoch,
    pub budget: BudgetKind,
    pub limit_usd: f64,
    pub spent_usd: f64,
    #[serde(deserialize_with = "strict::required")]
    pub key: Option<TaskKey>,
}

impl BudgetExceeded4 {
    pub fn stop(&self) -> BudgetStop {
        BudgetStop {
            epoch: self.epoch,
            budget: self.budget,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FrozenQuestion {
    pub id: QuestionId,
    pub key: TaskKey,
    pub kind: QuestionKind,
    pub context: String,
    pub options: Vec<String>,
}

impl FrozenQuestion {
    pub fn is_complete(&self) -> bool {
        !self.id.as_str().trim().is_empty()
            && !self.context.trim().is_empty()
            && !self.options.is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QuestionRaised4 {
    pub question: FrozenQuestion,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BindingOverride {
    pub key: TaskKey,
    pub question: QuestionId,
    pub option_index: u32,
    pub agent: String,
    pub model: String,
    pub effort: Effort,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "answer", rename_all = "snake_case", deny_unknown_fields)]
pub enum Answer4 {
    Answered {
        option_index: u32,
        #[serde(deserialize_with = "strict::required")]
        binding_override: Option<BindingOverride>,
    },
    Declined {
        decline_halts_run: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QuestionAnswered4 {
    pub key: TaskKey,
    pub question: QuestionId,
    pub answer: Answer4,
    pub via: String,
    /// The person's words, on every `answered` answer this build records (J2,
    /// `PR249-ANSWER-TEXT-NOT-CARRIED`): the text the answer source read, which may be an
    /// option's own text. Absent on a decline. Absent too on a schema-4 record written before
    /// answers kept their words, which reads as words not recorded and is never filled in.
    /// Present, it must be a string (`strict::present`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[serde(deserialize_with = "strict::present")]
    pub text: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AnswerDefect {
    OverrideNamesAnotherQuestion,
    OverrideNamesAnotherTask,
    OverrideNamesAnotherOption,
    DeclineWithOverride,
    DeclineWithText,
}

impl fmt::Display for AnswerDefect {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::OverrideNamesAnotherQuestion => {
                "the binding override names a different question from the one being answered"
            }
            Self::OverrideNamesAnotherTask => {
                "the binding override names a different task from the one being answered"
            }
            Self::OverrideNamesAnotherOption => {
                "the binding override records a different option from the one chosen"
            }
            Self::DeclineWithOverride => "a declined answer carries a binding override",
            Self::DeclineWithText => "a declined answer carries an answer's words",
        })
    }
}

impl QuestionAnswered4 {
    pub fn self_consistency(&self) -> Result<(), AnswerDefect> {
        if matches!(self.answer, Answer4::Declined { .. }) && self.text.is_some() {
            return Err(AnswerDefect::DeclineWithText);
        }
        let Answer4::Answered {
            option_index,
            binding_override: Some(binding),
        } = &self.answer
        else {
            return Ok(());
        };
        if binding.question != self.question {
            return Err(AnswerDefect::OverrideNamesAnotherQuestion);
        }
        if binding.key != self.key {
            return Err(AnswerDefect::OverrideNamesAnotherTask);
        }
        if binding.option_index != *option_index {
            return Err(AnswerDefect::OverrideNamesAnotherOption);
        }
        Ok(())
    }

    pub fn halts_run(&self) -> bool {
        matches!(
            self.answer,
            Answer4::Declined {
                decline_halts_run: true
            }
        )
    }
}
