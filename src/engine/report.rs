#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

mod build;
mod render;
mod topology;

use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::events::{self, AttemptRecord, RunState};
use crate::interaction::QuestionRecord;
use crate::ir::Plan;
use crate::ladder::FailureKind;

#[cfg_attr(
    not(test),
    expect(
        unused_imports,
        reason = "task_report is pub(super) in engine::report; preserve engine::report::task_report across test and non-test builds"
    )
)]
pub(super) use self::build::task_report;
pub use self::build::topo_order;
pub(super) use self::build::{ReportHeader, build_report, last_reason, sum_opt, total_of};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum TaskRunStatus {
    Committed {
        sha: String,
    },
    Failed {
        kind: FailureKind,
        reason: String,
    },
    Parked {
        question: String,
        reason: String,
    },
    Blocked {
        by: String,
    },
    Skipped,
    Running {
        attempt: u32,
        tier: String,
        model: String,
    },
    Queued,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaskReport {
    pub id: String,
    pub title: String,
    pub model: String,
    pub status: TaskRunStatus,
    pub duration: Duration,
    pub cost_usd: Option<f64>,
    pub review_models: Vec<String>,
    pub review_cost_usd: Option<f64>,
    pub review_cost_incomplete: bool,
    pub session_id: Option<String>,
    pub attempts: Vec<AttemptRecord>,
}

impl TaskReport {
    pub fn total_cost_usd(&self) -> Option<f64> {
        match (self.cost_usd, self.review_cost_usd) {
            (None, None) => None,
            (worker, review) => Some(worker.unwrap_or(0.0) + review.unwrap_or(0.0)),
        }
    }

    pub fn cost_incomplete(&self) -> bool {
        self.attempts.iter().any(|record| {
            record.cost_usd.is_none()
                || record
                    .failure
                    .as_ref()
                    .is_some_and(|failure| failure.kind == FailureKind::Interrupted)
        })
    }

    pub fn trail(&self) -> String {
        let mut parts: Vec<(String, u32, bool)> = Vec::new();
        for record in &self.attempts {
            let failed = record.failure.is_some();
            match parts.last_mut() {
                Some((tier, count, last_failed)) if *tier == record.tier => {
                    *count += 1;
                    *last_failed = failed;
                }
                _ => parts.push((record.tier.clone(), 1, failed)),
            }
        }
        parts
            .into_iter()
            .map(|(tier, count, failed)| {
                let count = if count > 1 {
                    format!("×{count}")
                } else {
                    String::new()
                };
                let verdict = if failed { "failed" } else { "ok" };
                format!("{tier}{count} {verdict}")
            })
            .collect::<Vec<_>>()
            .join(" → ")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunOutcome {
    Complete,
    Halted,
    BudgetExceeded,
    Parked,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunReport {
    pub run_id: String,
    pub branch: String,
    pub gates: Vec<String>,
    pub gates_from_config: bool,
    pub warnings: Vec<String>,
    pub tasks: Vec<TaskReport>,
    pub halted_at: Option<String>,
    pub questions: Vec<QuestionRecord>,
    #[serde(default)]
    pub budget_stop: Option<events::BudgetExceeded>,
    pub total_cost_usd: f64,
    #[serde(default)]
    pub pool_drain: Vec<PoolDrainRow>,
    #[serde(default)]
    pub running: bool,
    #[serde(default)]
    pub interrupted: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub questions_in_log: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unattributed_cost_incomplete: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub amendments: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PoolDrainRow {
    pub pool: String,
    pub attempts: u32,
    pub cost_usd: Option<f64>,
    pub unpriced: u32,
}

impl RunReport {
    pub fn parked_tasks(&self) -> Vec<&str> {
        self.tasks
            .iter()
            .filter(|t| matches!(t.status, TaskRunStatus::Parked { .. }))
            .map(|t| t.id.as_str())
            .collect()
    }

    pub fn total_is_floor(&self) -> bool {
        self.unattributed_cost_incomplete
            || self
                .tasks
                .iter()
                .any(|task| task.cost_incomplete() || task.review_cost_incomplete)
    }

    fn committed_count(&self) -> usize {
        self.tasks
            .iter()
            .filter(|t| matches!(t.status, TaskRunStatus::Committed { .. }))
            .count()
    }

    pub fn outcome(&self) -> RunOutcome {
        if self.halted_at.is_some() {
            RunOutcome::Halted
        } else if self.budget_stop.is_some() {
            RunOutcome::BudgetExceeded
        } else if self.parked_tasks().is_empty() {
            RunOutcome::Complete
        } else {
            RunOutcome::Parked
        }
    }
}

impl RunReport {
    pub fn from_state(
        started: &events::RunStarted,
        plan: &Plan,
        state: &RunState,
        warnings: Vec<String>,
        running: bool,
        interrupted: bool,
    ) -> Self {
        build_report(
            ReportHeader {
                run_id: &started.run_id,
                branch: &started.branch,
                gates: started.gates.clone(),
                gates_from_config: started.gates_from_config,
                warnings,
                running,
                interrupted,
            },
            plan,
            state,
        )
    }
}

#[cfg(test)]
mod tests;
