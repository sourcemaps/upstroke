#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

fn schema_4_plan() -> crate::ir::Plan {
    use crate::ir::{Artifact, ArtifactId, Plan, PlanSource, Task, TaskId, TaskKind};
    let task = |id: &str| Task {
        id: TaskId::from(id),
        kind: TaskKind::Refactor,
        title: format!("{id} title"),
        body: format!("{id} body"),
        depends_on: Vec::new(),
        acceptance: vec![format!("{id} passes")],
        path_hints: vec![format!("src/{id}/")],
        suggested_tier: None,
        min_tier: None,
        artifacts_in: Vec::new(),
        artifacts_out: vec![ArtifactId::from(format!("{id}-out").as_str())],
    };
    Plan {
        source: PlanSource {
            adapter: "markdown".to_owned(),
            hash: "capacity-plan-hash".to_owned(),
        },
        tasks: vec![task("alpha"), task("beta")],
        artifacts: vec![Artifact {
            id: ArtifactId::from("alpha-out"),
            produced_by: Some(TaskId::from("alpha")),
        }],
    }
}

fn schema_4_run_started(
    run_id: &str,
    plan: &crate::ir::Plan,
    normalized_plan_digest: &str,
) -> crate::topology::events::RunStarted4 {
    use crate::events::{BindingSummary, ChainSummary, GateSummary};
    use crate::gates::ShellKind;
    use crate::ir::{Effort, ResolvedEffortPolicy, Tier};
    use crate::review::{PassBinding, ReviewPlan};
    use crate::topology::events::{
        CommitSha, GitRef, IncarnationId, RunStarted4, RunnerContract, RunnerKind, RunnerPolicy,
        TopologyLimits,
    };
    use crate::topology::paths::{PathGrammar, PathPolicy, PathPolicyVersion};

    let chain = |task: &str| ChainSummary {
        task: task.to_owned(),
        tiers: vec![Tier::Mid, Tier::Frontier],
        attempts_per: 2,
        bindings: Some(vec![
            BindingSummary {
                tier: Tier::Mid,
                agent: crate::agent::claude::ADAPTER_ID.to_owned(),
                model: format!("{task}-mid-model"),
                pinned: false,
            },
            BindingSummary {
                tier: Tier::Frontier,
                agent: crate::agent::claude::ADAPTER_ID.to_owned(),
                model: format!("{task}-frontier-model"),
                pinned: true,
            },
        ]),
    };
    let unauthenticated = RunStarted4 {
        schema: crate::topology::schema::TOPOLOGY_SCHEMA,
        upstroke_version: "0.2.0-capacity".to_owned(),
        run_id: run_id.to_owned(),
        incarnation: IncarnationId("01CAPACITYINC0000000000000".to_owned()),
        runner: RunnerPolicy {
            kind: RunnerKind::Host,
            policy: RunnerContract::HostV1,
            image: None,
            credential_volumes: None,
            mounts: Vec::new(),
        },
        probed_agents: vec![
            crate::agent::claude::ADAPTER_ID.to_owned(),
            "copilot".to_owned(),
        ],
        shell: ShellKind::Bash,
        branch: format!("upstroke/run-{run_id}"),
        integration_ref: GitRef(format!("refs/heads/upstroke/run-{run_id}")),
        base_sha: CommitSha("a".repeat(40)),
        execution_root: "/var/lib/upstroke/execution".to_owned(),
        private_dir: format!("/var/lib/upstroke/runs/{run_id}"),
        plan_path: "docs/plan.md".to_owned(),
        config_path: Some("upstroke.toml".to_owned()),
        plan_hash: plan.source.hash.clone(),
        normalized_plan_digest: normalized_plan_digest.to_owned(),
        registry_digest: String::new(),
        path_policy: PathPolicy {
            version: PathPolicyVersion::V2,
            case_fold: true,
            grammar: PathGrammar::Globset,
        },
        limits: TopologyLimits {
            max_parallel: 1,
            max_defers: 2,
            max_merge_repairs: 3,
        },
        gates: vec!["fmt".to_owned()],
        gates_from_config: true,
        gate_cmds: vec![GateSummary {
            name: "fmt".to_owned(),
            cmd: "cargo fmt --check".to_owned(),
            timeout: Duration::from_secs(60),
            shell: ShellKind::Bash,
        }],
        interaction_mode: "never".to_owned(),
        chains: plan.tasks.iter().map(|t| chain(t.id.as_str())).collect(),
        effort_policy: ResolvedEffortPolicy {
            small: Effort::Low,
            mid: Effort::High,
            frontier: Effort::Max,
            review: Effort::Medium,
        },
        reviews: ReviewPlan {
            enabled: Some(true),
            alternative_available: Some(true),
            pass_timeout_secs: Some(900),
            primary: Some(PassBinding::new(crate::agent::claude::ADAPTER_ID, "opus")),
            alternative: Some(PassBinding::new("copilot", "gpt")),
            second_opinion: vec![None; plan.tasks.len()],
        },
    };
    let registry_digest = crate::topology::registry::TaskRegistry::originals_with_agents(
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

pub(crate) struct Schema4Run {
    log: crate::events::EventLog,
    path: std::path::PathBuf,
    pub(super) fold: crate::topology::fold::TopologyFold,
}

impl Schema4Run {
    pub(super) fn started(repo: &std::path::Path, run_id: &str) -> Self {
        let plan = schema_4_plan();
        let mut plan_bytes = serde_json::to_vec_pretty(&plan).expect("the plan serializes");
        plan_bytes.push(b'\n');
        let normalized_plan_digest = crate::events::normalized_plan_digest(&plan_bytes);
        let public = crate::rundir::public_dir(repo, run_id);
        let hooks = &mut crate::rundir::NoHooks;
        crate::rundir::create_public_dir(&public, hooks).expect("the run's public directory");
        crate::rundir::write_plan(&public, &plan_bytes, hooks).expect("the frozen plan");
        let path = public.join(crate::rundir::EVENT_LOG);
        let log = crate::events::EventLog::open(
            crate::topology::effects::EventSite::OpenLog,
            &path,
            &mut Vec::new(),
        )
        .expect("open the run's log");
        let started = schema_4_run_started(run_id, &plan, &normalized_plan_digest);
        let mut run = Self {
            log,
            path,
            fold: crate::topology::fold::TopologyFold::new(crate::topology::fold::FrozenInputs {
                plan,
                normalized_plan_digest,
            }),
        };
        run.push(topology(TopologyEventBody::RunStarted {
            data: Box::new(started),
        }));
        run
    }

    #[track_caller]
    pub(super) fn push(&mut self, event: TopologyEvent) {
        let (line, checked) = crate::events::log::TopologyLine::round_trip(&event)
            .expect("the event survives its own wire format");
        let delta = self.fold.plan_transition(&checked).unwrap_or_else(|error| {
            panic!(
                "the fold refuses this fixture's `{}`: {error}",
                checked.body.kind()
            )
        });
        self.log
            .append_topology(line.site(), &line)
            .expect("append the committed line");
        self.fold.apply_delta(delta);
    }

    #[track_caller]
    pub(super) fn begin_attempt(&mut self, key: crate::topology::registry::TaskKey, pool: &str) {
        self.begin_attempt_at(STAMPED_AT, key, pool);
    }

    #[track_caller]
    pub(super) fn begin_attempt_at(
        &mut self,
        ts: &str,
        key: crate::topology::registry::TaskKey,
        pool: &str,
    ) {
        use crate::topology::events::{
            AttemptNumber, AttemptStarted4, CommitSha, GenerationId, LeaseGrant, TaskDispatched,
        };
        let paths = self
            .fold
            .predicted_region(key)
            .expect("the run has started and registers this task");
        let dispatched = topology(TopologyEventBody::TaskDispatched {
            data: TaskDispatched {
                key,
                generation: GenerationId(0),
                base_sha: CommitSha("a".repeat(40)),
                worktree_path: format!("/var/lib/upstroke/tasks/k{}-g0", key.0),
                lease: LeaseGrant::Predicted { paths },
                source_candidate: None,
            },
        });
        self.push(stamped(ts, dispatched));
        let binding = self
            .fold
            .frozen_rung_binding(key, 0)
            .expect("the task's ladder has a first rung");
        let started = topology(TopologyEventBody::AttemptStarted {
            data: AttemptStarted4 {
                key,
                generation: GenerationId(0),
                attempt: AttemptNumber(1),
                rung: 0,
                binding,
                pool: Some(pool.to_owned()),
                resume_session: None,
                materialization_observed: None,
            },
        });
        self.push(stamped(ts, started));
    }

    pub(super) fn obliged_passes(
        &self,
        key: crate::topology::registry::TaskKey,
    ) -> Vec<&'static str> {
        self.fold
            .registry()
            .and_then(|registry| registry.get(key))
            .expect("the run has started and registers this task")
            .reviews
            .obliged_lenses()
            .into_iter()
            .map(crate::review::Lens::name)
            .collect()
    }

    pub(super) fn rewritten_with(self, line: &[u8]) {
        let Self { log, path, .. } = self;
        drop(log);
        let mut bytes = crate::events::log::read_bytes(&path).expect("the log it wrote");
        bytes.extend_from_slice(line);
        crate::workspace_manager::fixture::write_file(&path, &bytes);
    }
}

pub(crate) fn schema_4_run_signalling(
    repo: &std::path::Path,
    run_id: &str,
    pool: &str,
    reset_at: &str,
) -> Schema4Run {
    let mut run = Schema4Run::started(repo, run_id);
    run.begin_attempt(ALPHA, pool);
    run.push(signalled(pool, Some(reset_at)));
    run.push(finished(failed(
        settled(Some(pool), Vec::new()),
        FailureKind::RateLimited,
        FailureOrigin::Worker,
    )));
    run
}

pub(crate) fn schema_4_run_limited_then_drawing(
    repo: &std::path::Path,
    run_id: &str,
    limited: (&str, &str),
    drawn: (&str, f64),
) -> Schema4Run {
    let (limited, reset_at) = limited;
    let (pool, usd) = drawn;
    let mut run = schema_4_run_signalling(repo, run_id, limited, reset_at);
    run.begin_attempt(BETA, pool);
    let passed = crate::events::ReviewRecord {
        outcome: ReviewPassOutcome::Passed,
        ..review_on("copilot", None)
    };
    run.push(prepared(priced(settled(Some(pool), vec![passed]), usd)));
    run
}

pub(crate) fn legacy_run_with_a_line_that_is_not_json(repo: &std::path::Path, run_id: &str) {
    let mut bytes = legacy_line(&legacy_run_started(run_id));
    bytes.extend_from_slice(NOT_AN_EVENT);
    let path = crate::rundir::public_dir(repo, run_id).join(crate::rundir::EVENT_LOG);
    crate::workspace_manager::fixture::write_file(&path, &bytes);
}

pub(super) fn legacy_run_started(run_id: &str) -> Event {
    Event::now(EventBody::RunStarted {
        data: Box::new(crate::events::RunStarted {
            schema: crate::events::SCHEMA_VERSION,
            upstroke_version: "0.1.0-capacity".to_owned(),
            run_id: run_id.to_owned(),
            branch: format!("upstroke/run-{run_id}"),
            base_sha: "a".repeat(40),
            plan_path: "docs/plan.md".to_owned(),
            config_path: None,
            plan_hash: "capacity-plan-hash".to_owned(),
            normalized_plan_digest: None,
            private_dir: format!("/var/lib/upstroke/runs/{run_id}"),
            gates: Vec::new(),
            gates_from_config: false,
            interaction_mode: "never".to_owned(),
            chains: Vec::new(),
            effort_policy: None,
            gate_cmds: None,
            reviews: None,
        }),
    })
}

pub(super) fn legacy_line(event: &Event) -> Vec<u8> {
    let mut line = serde_json::to_vec(event).expect("the event serializes");
    line.push(b'\n');
    line
}
