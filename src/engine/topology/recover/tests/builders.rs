#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;
use crate::events::{AttemptRecord, BindingSummary, ChainSummary, GateSummary};
use crate::ir::{Artifact, ArtifactId, Plan, PlanSource, ResolvedEffortPolicy};
use crate::review::ReviewPlan;
use crate::topology::events::{ImageIdentity, RunStarted4, TopologyLimits};
use crate::topology::paths::{PathGrammar, PathPolicy, PathPolicyVersion};

pub(super) const ALPHA: TaskKey = TaskKey(0);

pub(super) const GEN: GenerationId = GenerationId(0);

pub(super) const BETA: TaskKey = TaskKey(1);

pub(super) const CODEX: &str = "codex";

/// The four models that `Damage::codex_bindings` binds. None is `gpt-6-astra`, which a one-off
/// binding for [`CODEX`] picks, so a list can lack any one of the five alone.
pub(super) const CODEX_RUNG: &str = "gpt-5.6-sol";

pub(super) const CODEX_PRIMARY: &str = "gpt-6.2-sol";

pub(super) const CODEX_ALTERNATIVE: &str = "gpt-6.2-astra";

pub(super) const CODEX_SECOND_OPINION: &str = "gpt-6.3-astra";

pub(super) fn plan_with(two_tasks: bool) -> Plan {
    let mut plan = plan();
    if two_tasks {
        let alpha = plan.tasks[0].clone();
        plan.tasks.push(Task {
            id: TaskId::from("beta"),
            title: "beta".to_owned(),
            body: "beta body".to_owned(),
            acceptance: vec!["beta passes".to_owned()],
            path_hints: vec!["src/beta/*.rs".to_owned()],
            artifacts_out: vec![ArtifactId::from("beta-out")],
            ..alpha
        });
        plan.artifacts.push(Artifact {
            id: ArtifactId::from("beta-out"),
            produced_by: Some(TaskId::from("beta")),
        });
    }
    plan
}

pub(super) fn plan() -> Plan {
    Plan {
        source: PlanSource {
            adapter: "markdown".to_owned(),
            hash: "frozen-plan-hash".to_owned(),
        },
        tasks: vec![Task {
            id: TaskId::from("alpha"),
            kind: TaskKind::Refactor,
            title: "alpha".to_owned(),
            body: "alpha body".to_owned(),
            depends_on: Vec::new(),
            acceptance: vec!["alpha passes".to_owned()],
            path_hints: vec!["src/alpha/*.rs".to_owned()],
            suggested_tier: None,
            min_tier: None,
            artifacts_in: Vec::new(),
            artifacts_out: vec![ArtifactId::from("alpha-out")],
        }],
        artifacts: vec![Artifact {
            id: ArtifactId::from("alpha-out"),
            produced_by: Some(TaskId::from("alpha")),
        }],
    }
}

pub(super) fn container_runner() -> RunnerPolicy {
    RunnerPolicy {
        kind: RunnerKind::Container,
        policy: RunnerContract::ContainerV1,
        image: Some(ImageIdentity {
            reference: IMAGE_REF.to_owned(),
            id: IMAGE_ID.to_owned(),
            digest: Some("sha256:2222".to_owned()),
        }),
        credential_volumes: Some(
            [(AGENT.to_owned(), VOLUME.to_owned())]
                .into_iter()
                .collect(),
        ),
        mounts: Vec::new(),
    }
}

pub(super) fn host_runner() -> RunnerPolicy {
    RunnerPolicy {
        kind: RunnerKind::Host,
        policy: RunnerContract::HostV1,
        image: None,
        credential_volumes: None,
        mounts: Vec::new(),
    }
}

pub(super) fn chain() -> ChainSummary {
    ChainSummary {
        task: "alpha".to_owned(),
        tiers: vec![Tier::Mid],
        attempts_per: 2,
        bindings: Some(vec![BindingSummary {
            tier: Tier::Mid,
            agent: AGENT.to_owned(),
            model: "claude-opus-5".to_owned(),
            pinned: false,
        }]),
    }
}

pub(super) fn escalating_chain() -> ChainSummary {
    ChainSummary {
        task: "alpha".to_owned(),
        tiers: vec![Tier::Mid, Tier::Frontier],
        attempts_per: 1,
        bindings: Some(vec![
            BindingSummary {
                tier: Tier::Mid,
                agent: AGENT.to_owned(),
                model: "claude-opus-5".to_owned(),
                pinned: false,
            },
            BindingSummary {
                tier: Tier::Frontier,
                agent: AGENT.to_owned(),
                model: "claude-fable-5".to_owned(),
                pinned: false,
            },
        ]),
    }
}

pub(super) fn small_chain() -> ChainSummary {
    ChainSummary {
        task: "alpha".to_owned(),
        tiers: vec![Tier::Small],
        attempts_per: 2,
        bindings: Some(vec![BindingSummary {
            tier: Tier::Small,
            agent: AGENT.to_owned(),
            model: "claude-haiku-4-5".to_owned(),
            pinned: false,
        }]),
    }
}

pub(super) fn deep_chain() -> ChainSummary {
    ChainSummary {
        attempts_per: 2,
        ..escalating_chain()
    }
}

pub(super) fn review_plan() -> ReviewPlan {
    ReviewPlan {
        enabled: Some(true),
        alternative_available: Some(false),
        pass_timeout_secs: Some(600),
        primary: Some(PassBinding::new(AGENT, "claude-opus-5")),
        alternative: None,
        second_opinion: vec![None],
    }
}

pub(super) fn run_started(
    plan: &Plan,
    private_dir: &str,
    runner: RunnerPolicy,
    base: &CommitSha,
    damage: &Damage,
) -> RunStarted4 {
    let unauthenticated = RunStarted4 {
        schema: TOPOLOGY_SCHEMA,
        upstroke_version: env!("CARGO_PKG_VERSION").to_owned(),
        run_id: RUN_ID.to_owned(),
        incarnation: IncarnationId(CREATOR.to_owned()),
        runner,
        probed_agents: {
            let mut agents = vec![AGENT.to_owned()];
            if damage.integration_second_opinion {
                agents.push(crate::engine::topology::scaffold::REVIEW_AGENT.to_owned());
            }
            if damage.codex_bindings || damage.codex_probed {
                agents.push(CODEX.to_owned());
            }
            agents
        },
        shell: if damage.host_gate.is_some() {
            ShellKind::Sh
        } else {
            ShellKind::Bash
        },
        branch: "upstroke/run".to_owned(),
        integration_ref: GitRef(format!("refs/upstroke/runs/{RUN_ID}/integration")),
        base_sha: base.clone(),
        execution_root: "/does/not/matter".to_owned(),
        private_dir: private_dir.to_owned(),
        plan_path: "PLAN.md".to_owned(),
        config_path: Some("upstroke.toml".to_owned()),
        plan_hash: "frozen-plan-hash".to_owned(),
        normalized_plan_digest: "sha256:aaaa".to_owned(),
        registry_digest: String::new(),
        path_policy: PathPolicy {
            version: PathPolicyVersion::V2,
            case_fold: false,
            grammar: PathGrammar::Globset,
        },
        limits: TopologyLimits {
            max_parallel: 1,
            max_defers: 3,
            max_merge_repairs: u32::from(!damage.no_automatic_repairs),
        },
        gates: vec!["clippy".to_owned()],
        gates_from_config: true,
        gate_cmds: vec![damage.host_gate.map_or_else(
            || GateSummary {
                name: "clippy".to_owned(),
                cmd: "cargo clippy".to_owned(),
                timeout: Duration::from_secs(600),
                shell: ShellKind::Bash,
            },
            |cmd| GateSummary {
                name: "clippy".to_owned(),
                cmd: cmd.to_owned(),
                timeout: Duration::from_secs(60),
                shell: ShellKind::Sh,
            },
        )],

        interaction_mode: "attached".to_owned(),
        chains: {
            let mut first = if damage.small_only {
                small_chain()
            } else if damage.deep_ladder {
                deep_chain()
            } else if damage.two_tier {
                escalating_chain()
            } else {
                chain()
            };
            if damage.codex_bindings {
                if let Some(rung) = first.bindings.iter_mut().flatten().next() {
                    rung.agent = CODEX.to_owned();
                    rung.model = CODEX_RUNG.to_owned();
                }
            }
            let mut chains = vec![first.clone()];
            if damage.two_tasks {
                chains.push(ChainSummary {
                    task: "beta".to_owned(),
                    ..first
                });
            }
            chains
        },
        effort_policy: ResolvedEffortPolicy {
            small: Effort::Low,
            mid: Effort::High,
            frontier: Effort::Max,
            review: Effort::Medium,
        },
        reviews: {
            let mut reviews = review_plan();
            if damage.two_tasks {
                reviews.second_opinion.push(None);
            }
            if damage.integration_second_opinion {
                if let Some(first) = reviews.second_opinion.first_mut() {
                    *first = Some(PassBinding::new(
                        crate::engine::topology::scaffold::REVIEW_AGENT,
                        "gpt-5.6",
                    ));
                }
            }
            if damage.alternative_reviewer {
                reviews.alternative = Some(PassBinding::new(AGENT, "claude-fable-5"));
                reviews.alternative_available = Some(true);
            }
            if damage.codex_bindings {
                reviews.primary = Some(PassBinding::new(CODEX, CODEX_PRIMARY));
                reviews.alternative = Some(PassBinding::new(CODEX, CODEX_ALTERNATIVE));
                reviews.alternative_available = Some(true);
                if let Some(first) = reviews.second_opinion.first_mut() {
                    *first = Some(PassBinding::new(CODEX, CODEX_SECOND_OPINION));
                }
            }
            reviews
        },
    };
    let registry_digest = TaskRegistry::originals_with_agents(
        plan,
        &unauthenticated.registry_record(),
        &unauthenticated.probed_agents,
    )
    .expect("the fixture record derives a registry")
    .digest();
    RunStarted4 {
        registry_digest,
        ..unauthenticated
    }
}

pub(super) fn dispatched_at(base: &CommitSha) -> TopologyEventBody {
    let TopologyEventBody::TaskDispatched { mut data } = dispatched() else {
        unreachable!("`dispatched` builds a `TaskDispatched`")
    };
    data.base_sha = base.clone();
    TopologyEventBody::TaskDispatched { data }
}

pub(super) fn dispatched() -> TopologyEventBody {
    TopologyEventBody::TaskDispatched {
        data: TaskDispatched {
            key: ALPHA,
            generation: GEN,
            base_sha: CommitSha("a".repeat(40)),
            worktree_path: "wt/g0".to_owned(),
            lease: LeaseGrant::Predicted {
                paths: PathSet::Prefixes {
                    paths: vec![GitPath("src/alpha".to_owned())],
                },
            },
            source_candidate: None,
        },
    }
}

pub(super) fn for_task(key: TaskKey, prefix: &str, body: TopologyEventBody) -> TopologyEventBody {
    match body {
        TopologyEventBody::TaskDispatched { mut data } => {
            data.key = key;
            data.worktree_path = format!("wt/{prefix}-g0");
            data.lease = LeaseGrant::Predicted {
                paths: PathSet::Prefixes {
                    paths: vec![GitPath(format!("src/{prefix}"))],
                },
            };
            TopologyEventBody::TaskDispatched { data }
        }
        TopologyEventBody::AttemptStarted { mut data } => {
            data.key = key;
            TopologyEventBody::AttemptStarted { data }
        }
        TopologyEventBody::AttemptFinished { mut data } => {
            data.key = key;
            TopologyEventBody::AttemptFinished { data }
        }
        other => other,
    }
}

pub(super) fn in_generation(
    generation: GenerationId,
    body: TopologyEventBody,
) -> TopologyEventBody {
    match body {
        TopologyEventBody::TaskDispatched { mut data } => {
            data.generation = generation;
            data.worktree_path = format!("wt/g{}", generation.0);
            TopologyEventBody::TaskDispatched { data }
        }
        TopologyEventBody::AttemptStarted { mut data } => {
            data.generation = generation;
            TopologyEventBody::AttemptStarted { data }
        }
        TopologyEventBody::AttemptFinished { mut data } => {
            data.generation = generation;
            TopologyEventBody::AttemptFinished { data }
        }
        other => other,
    }
}

pub(super) fn attempt_started(attempt: u32) -> TopologyEventBody {
    TopologyEventBody::AttemptStarted {
        data: AttemptStarted4 {
            key: ALPHA,
            generation: GEN,
            attempt: AttemptNumber(attempt),
            rung: 0,
            binding: RungBinding {
                tier: Tier::Mid,
                agent: AGENT.to_owned(),
                model: "claude-opus-5".to_owned(),
                pinned: false,
                effort: Effort::High,
            },
            pool: None,
            resume_session: None,
            materialization_observed: None,
        },
    }
}

/// The binding the fixture's own chain freezes for rung 0, so a planted
/// attempt agrees with whatever chain `Damage` selected.
pub(super) fn planted_binding(fixture: &Fixture) -> RungBinding {
    let binding = fixture
        .started
        .chains
        .first()
        .and_then(|chain| chain.bindings.as_ref())
        .and_then(|bindings| bindings.first())
        .expect("the fixture's chain records a binding");
    RungBinding {
        tier: binding.tier,
        agent: binding.agent.clone(),
        model: binding.model.clone(),
        pinned: binding.pinned,
        effort: fixture
            .started
            .effort_policy
            .implementation_for(binding.tier),
    }
}

pub(super) fn attempt_started_in(fixture: &Fixture, attempt: u32) -> TopologyEventBody {
    let TopologyEventBody::AttemptStarted { mut data } = attempt_started(attempt) else {
        panic!("attempt_started builds an attempt_started")
    };
    data.binding = planted_binding(fixture);
    TopologyEventBody::AttemptStarted { data }
}

pub(super) fn attempt_record(attempt: u32) -> AttemptRecord {
    AttemptRecord {
        attempt,
        tier: "mid".to_owned(),
        model: "claude-opus-5".to_owned(),
        pool: None,
        resumed: false,
        duration: Duration::from_millis(5),
        cost_usd: Some(0.5),
        reviews: Vec::new(),
        session_id: None,
        usage: None,
        failure: None,
    }
}

pub(super) fn attempt_finished(attempt: u32, settlement: AttemptSettlement) -> TopologyEventBody {
    let mut record = attempt_record(attempt);
    record.failure = Some(crate::events::FailureRecord {
        kind: crate::ladder::FailureKind::GateFailed,
        origin: crate::ladder::FailureOrigin::Worker,
        reason: "the fixture's judged failure".to_owned(),
        detail: None,
    });
    if let AttemptSettlement::Retained {
        retained_session, ..
    } = &settlement
    {
        record.session_id = Some(retained_session.0.clone());
    }
    TopologyEventBody::AttemptFinished {
        data: Box::new(AttemptFinished4 {
            key: ALPHA,
            generation: GEN,
            attempt: AttemptNumber(attempt),
            record: Box::new(record),
            settlement,
        }),
    }
}

pub(super) fn attempt_finished_failing(
    attempt: u32,
    kind: crate::ladder::FailureKind,
    reason: &str,
    detail: &str,
    settlement: AttemptSettlement,
) -> TopologyEventBody {
    let TopologyEventBody::AttemptFinished { mut data } = attempt_finished(attempt, settlement)
    else {
        unreachable!("attempt_finished builds an attempt_finished")
    };
    data.record.failure = Some(crate::events::FailureRecord {
        kind,
        origin: crate::ladder::FailureOrigin::Worker,
        reason: reason.to_owned(),
        detail: Some(detail.to_owned()),
    });
    TopologyEventBody::AttemptFinished { data }
}

/// The repair's dispatch as the creator would have appended it: at the head
/// that rejected the candidate, inside its root's lineage lease, naming the
/// rejected candidate as its source.
pub(super) fn repair_dispatched(
    rejection: &crate::topology::events::MergeRejected,
    key: TaskKey,
    generation: GenerationId,
) -> TopologyEventBody {
    repair_dispatched_in(rejection, key, generation, ALPHA)
}

pub(super) fn repair_dispatched_in(
    rejection: &crate::topology::events::MergeRejected,
    key: TaskKey,
    generation: GenerationId,
    root: TaskKey,
) -> TopologyEventBody {
    TopologyEventBody::TaskDispatched {
        data: TaskDispatched {
            key,
            generation,
            base_sha: rejection.rejecting_head.clone(),
            worktree_path: format!("wt/repair-g{}", generation.0),
            lease: LeaseGrant::InheritedLineage { root },
            source_candidate: Some(rejection.candidate.clone()),
        },
    }
}

/// A repair's first attempt at generation 0: the root's one rung, and the
/// observation a lineage member's attempt must record.
pub(super) fn repair_attempt_started(key: TaskKey, attempt: u32) -> TopologyEventBody {
    TopologyEventBody::AttemptStarted {
        data: AttemptStarted4 {
            key,
            generation: GEN,
            attempt: AttemptNumber(attempt),
            rung: 0,
            binding: RungBinding {
                tier: Tier::Mid,
                agent: AGENT.to_owned(),
                model: "claude-opus-5".to_owned(),
                pinned: false,
                effort: Effort::High,
            },
            pool: None,
            resume_session: None,
            materialization_observed: Some(crate::topology::events::Materialization::Clean),
        },
    }
}

pub(super) fn retained_by_the_creator(session: &str) -> AttemptSettlement {
    AttemptSettlement::Retained {
        retained_session: SessionId(session.to_owned()),
        retained_incarnation: Epoch(0),
    }
}

pub(super) fn budget_exceeded(epoch: u32) -> TopologyEventBody {
    TopologyEventBody::BudgetExceeded {
        data: BudgetExceeded4 {
            epoch: Epoch(epoch),
            budget: BudgetKind::Run,
            limit_usd: 1.0,
            spent_usd: 2.0,
            key: Some(ALPHA),
        },
    }
}

pub(super) fn run_finished(outcome: RunOutcome, halted_at: Option<TaskKey>) -> TopologyEventBody {
    TopologyEventBody::RunFinished {
        data: RunFinished4 {
            outcome,
            halted_at,
            merged: 0,
            parked: 0,
        },
    }
}
