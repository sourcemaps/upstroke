#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;
use crate::events::BindingSummary;
use crate::ir::{Artifact, Effort, PlanSource};
use crate::review::ReviewPlan;

const RUN_ID: &str = "01REGISTRY0000000000000000";

fn task(id: &str, deps: &[&str]) -> Task {
    Task {
        id: TaskId::from(id),
        kind: TaskKind::Fix,
        title: format!("{id} title"),
        body: format!("{id} body"),
        depends_on: deps.iter().copied().map(TaskId::from).collect(),
        acceptance: vec![format!("{id} passes"), "and keeps passing".to_owned()],
        path_hints: vec![format!("src/{id}.rs"), "src/shared.rs".to_owned()],
        suggested_tier: Some(Tier::Mid),
        min_tier: Some(Tier::Small),
        artifacts_in: vec![ArtifactId::from("contract")],
        artifacts_out: vec![ArtifactId::from(format!("{id}-out").as_str())],
    }
}

fn plan_of(tasks: Vec<Task>) -> Plan {
    Plan {
        source: PlanSource {
            adapter: "markdown".to_owned(),
            hash: "frozen-hash".to_owned(),
        },
        tasks,
        artifacts: vec![Artifact {
            id: ArtifactId::from("contract"),
            produced_by: Some(TaskId::from("alpha")),
        }],
    }
}

fn sample_plan() -> Plan {
    plan_of(vec![
        task("zeta", &["alpha"]),
        task("alpha", &[]),
        task("mid", &["alpha", "zeta"]),
    ])
}

fn chain(task: &str) -> ChainSummary {
    ChainSummary {
        task: task.to_owned(),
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
                agent: "codex".to_owned(),
                model: "gpt-5.6-sol".to_owned(),
                pinned: true,
            },
        ]),
    }
}

fn sample_effort() -> ResolvedEffortPolicy {
    ResolvedEffortPolicy {
        small: Effort::Low,
        mid: Effort::Medium,
        frontier: Effort::High,
        review: Effort::High,
    }
}

fn review_plan(tasks: usize) -> ReviewPlan {
    ReviewPlan {
        enabled: Some(true),
        alternative_available: Some(true),
        pass_timeout_secs: Some(900),
        primary: Some(PassBinding::new("claude-code", "claude-opus-5")),
        alternative: Some(PassBinding::new("copilot", "gpt-5.6")),
        second_opinion: (0..tasks)
            .map(|index| (index % 2 == 1).then(|| PassBinding::new("copilot", "gpt-5.6")))
            .collect(),
    }
}

fn started_for(plan: &Plan) -> RunStarted {
    RunStarted {
        schema: 2,
        upstroke_version: "0.1.0".to_owned(),
        run_id: RUN_ID.to_owned(),
        branch: format!("upstroke/run-{RUN_ID}"),
        base_sha: "a".repeat(40),
        plan_path: "plan.md".to_owned(),
        config_path: Some("upstroke.toml".to_owned()),
        plan_hash: plan.source.hash.clone(),
        normalized_plan_digest: None,
        private_dir: "/private/runs".to_owned(),
        gates: vec!["check".to_owned()],
        gates_from_config: true,
        interaction_mode: "never".to_owned(),
        chains: plan.tasks.iter().map(|t| chain(t.id.as_str())).collect(),
        effort_policy: Some(sample_effort()),
        gate_cmds: None,
        reviews: Some(review_plan(plan.tasks.len())),
    }
}

fn varied_chain(task: &str) -> ChainSummary {
    let tiers = match task {
        "zeta" => vec![Tier::Small, Tier::Mid, Tier::Frontier],
        "alpha" => vec![Tier::Mid],
        _ => vec![Tier::Small, Tier::Frontier],
    };
    let attempts_per = match task {
        "zeta" => 1,
        "alpha" => 3,
        _ => 5,
    };
    ChainSummary {
        task: task.to_owned(),
        attempts_per,
        bindings: Some(
            tiers
                .iter()
                .map(|tier| BindingSummary {
                    tier: *tier,
                    agent: format!("{task}-{tier}-agent"),
                    model: format!("{task}-{tier}-model"),
                    pinned: *tier == Tier::Frontier,
                })
                .collect(),
        ),
        tiers,
    }
}

fn varied_plan() -> Plan {
    let mut plan = sample_plan();
    plan.tasks[0].min_tier = Some(Tier::Small);
    plan.tasks[1].min_tier = None;
    plan.tasks[2].min_tier = Some(Tier::Mid);
    plan
}

fn varied_started_for(plan: &Plan) -> RunStarted {
    let mut started = started_for(plan);
    started.chains = ["alpha", "mid", "zeta"]
        .into_iter()
        .map(varied_chain)
        .collect();
    started.reviews = Some(ReviewPlan {
        second_opinion: vec![
            Some(PassBinding::new("zeta-second-agent", "second-for-zeta")),
            None,
            Some(PassBinding::new("mid-second-agent", "second-for-mid")),
        ],
        ..review_plan(plan.tasks.len())
    });
    started
}

fn dependency_order_plan() -> Plan {
    plan_of(vec![
        task("zeta", &[]),
        task("echo", &[]),
        task("alpha", &[]),
        task("beta", &[]),
        task("omega", &["zeta", "alpha", "echo", "beta"]),
    ])
}

fn sample_agents() -> Vec<String> {
    vec![
        "ÜBER-agent-Ωmega".to_owned(),
        "claude-code".to_owned(),
        "  Codex-CLI  ".to_owned(),
        "a".repeat(300),
        "copilot".to_owned(),
    ]
}

fn originals_of(plan: &Plan, started: &RunStarted) -> Result<TaskRegistry, RegistryError> {
    TaskRegistry::originals_with_agents(plan, started, &sample_agents())
}

fn registry_of(plan: &Plan) -> TaskRegistry {
    originals_of(plan, &started_for(plan)).expect("the sample record is complete")
}

fn round_tripped(plan: &Plan) -> Plan {
    Plan {
        source: plan.source.clone(),
        tasks: registry_of(plan).legacy_tasks(),
        artifacts: plan.artifacts.clone(),
    }
}

fn normalized_bytes(plan: &Plan) -> Vec<u8> {
    let mut bytes = serde_json::to_vec_pretty(plan).expect("serialize plan");
    bytes.push(b'\n');
    bytes
}

#[cfg(test)]
mod construction;
#[cfg(test)]
mod digest;
#[cfg(test)]
mod projections;
#[cfg(test)]
mod refusals;
#[cfg(test)]
mod reviews;
