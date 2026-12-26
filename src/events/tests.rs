#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;
use crate::ir::{Effort, Question, QuestionKind, TaskId, Tier};

#[cfg(test)]
mod attribution;
#[cfg(test)]
mod replay_and_state;
#[cfg(test)]
mod schema;
#[cfg(test)]
mod wire_and_snapshots;

pub(super) fn effort_policy() -> ResolvedEffortPolicy {
    ResolvedEffortPolicy {
        small: Effort::Low,
        mid: Effort::Medium,
        frontier: Effort::XHigh,
        review: Effort::Max,
    }
}

pub(super) fn started() -> EventBody {
    EventBody::RunStarted {
        data: Box::new(RunStarted {
            schema: SCHEMA_VERSION,
            upstroke_version: "0.0.1".to_owned(),
            run_id: "01RUN".to_owned(),
            branch: "upstroke/run-01RUN".to_owned(),
            base_sha: "abc123".to_owned(),
            plan_path: "plan.md".to_owned(),
            config_path: None,
            plan_hash: "deadbeef".to_owned(),
            normalized_plan_digest: Some(format!("sha256:{}", "0".repeat(64))),
            private_dir: "/home/x/.upstroke/runs/01RUN".to_owned(),
            gates: vec!["check".to_owned()],
            gates_from_config: true,
            reviews: Some(crate::review::ReviewPlan::default()),
            interaction_mode: "on_block".to_owned(),
            chains: vec![ChainSummary {
                task: "t1".to_owned(),
                tiers: vec![Tier::Small, Tier::Mid],
                attempts_per: 2,
                bindings: Some(vec![
                    BindingSummary {
                        tier: Tier::Small,
                        agent: "claude-code".to_owned(),
                        model: "claude-haiku-4-5".to_owned(),
                        pinned: false,
                    },
                    BindingSummary {
                        tier: Tier::Mid,
                        agent: "claude-code".to_owned(),
                        model: "claude-sonnet-5".to_owned(),
                        pinned: false,
                    },
                ]),
            }],
            effort_policy: Some(effort_policy()),
            gate_cmds: Some(vec![GateSummary {
                name: "check".to_owned(),
                cmd: "cargo check".to_owned(),
                timeout: Duration::from_secs(600),
                shell: crate::gates::ShellKind::Sh,
            }]),
        }),
    }
}

pub(super) fn legacy_started() -> EventBody {
    let mut body = started();
    let EventBody::RunStarted { data } = &mut body else {
        panic!("unexpected variant in test fixture");
    };
    data.schema = 2;
    data.normalized_plan_digest = None;
    body
}

pub(super) fn attempt_started(task: &str, attempt: u32, rung: u32, tier: &str) -> EventBody {
    EventBody::AttemptStarted {
        task: task.to_owned(),
        attempt,
        rung,
        profile: format!("{tier}-model"),
        data: AttemptStarted {
            adapter: None,
            preflight_cli_version: None,
            effort: None,
            selection_origin: None,
            tier: tier.to_owned(),
            agent: "claude-code".to_owned(),
            model: "model".to_owned(),
            pool: Some("claude-max".to_owned()),
            resume_session: None,
        },
    }
}

pub(super) fn attempt_finished(task: &str, attempt: u32, rung: u32, tier: &str) -> EventBody {
    EventBody::AttemptFinished {
        task: task.to_owned(),
        attempt,
        rung,
        profile: format!("{tier}-model"),
        parking: None,
        transition: None,
        prepared_commit: Some(Box::new(PreparedCommit {
            branch_ref: "refs/heads/upstroke/run-01RUN".to_owned(),
            parent_sha: "1".repeat(40),
            tree_sha: "2".repeat(40),
            commit_sha: "3".repeat(40),
            message: "[upstroke] t1: task".to_owned(),
            pin_ref: format!("refs/upstroke/prepared/01RUN/0-{attempt}"),
        })),
        data: Box::new(AttemptRecord {
            attempt,
            tier: tier.to_owned(),
            model: "model".to_owned(),
            pool: Some("claude-max".to_owned()),
            resumed: false,
            duration: Duration::from_millis(1500),
            cost_usd: Some(0.01),
            reviews: Vec::new(),
            session_id: Some("s0".to_owned()),
            usage: None,
            failure: None,
        }),
    }
}

pub(super) fn question(id: &str, task: &str) -> Question {
    Question {
        id: QuestionId::from(id),
        kind: QuestionKind::Unblock,
        affected_tasks: vec![TaskId::from(task)],
        context: "nothing else can move this".to_owned(),
        options: vec!["retry".to_owned()],
    }
}
