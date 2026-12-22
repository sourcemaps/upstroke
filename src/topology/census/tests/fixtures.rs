#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

pub(super) const RUN_ID: &str = "01CENSUS000000000000000009";

pub(super) const ALEPH: TaskKey = TaskKey(0);

pub(super) const BET: TaskKey = TaskKey(1);

pub(super) const GIMEL: TaskKey = TaskKey(2);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum PlanShape {
    Chain,
    FanOut,
    Join,
}

impl PlanShape {
    pub(super) const ALL: [PlanShape; 3] = [Self::Chain, Self::FanOut, Self::Join];

    fn deps(self) -> [&'static [&'static str]; 3] {
        match self {
            Self::Chain => [&[], &["aleph"], &["bet"]],
            Self::FanOut => [&[], &["aleph"], &["aleph"]],
            Self::Join => [&[], &[], &["aleph", "bet"]],
        }
    }

    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Chain => "chain",
            Self::FanOut => "fan-out",
            Self::Join => "join",
        }
    }
}

pub(super) const MAIN_SHAPE: PlanShape = PlanShape::FanOut;

pub(super) fn sha(label: &str) -> CommitSha {
    let mut value = format!("{label:-<40}");
    value.truncate(40);
    CommitSha(value)
}

pub(super) fn git_ref(name: &str) -> GitRef {
    GitRef(format!("refs/upstroke/census/{RUN_ID}/{name}"))
}

fn task_of(id: &str, deps: &[&str], hint: &str) -> Task {
    Task {
        id: TaskId::from(id),
        kind: match id {
            "aleph" => TaskKind::Refactor,
            "gimel" => TaskKind::Docs,
            _ => TaskKind::Test,
        },
        title: format!("  {id} — Ünicode title  "),
        body: format!("{id} body"),
        depends_on: deps.iter().copied().map(TaskId::from).collect(),
        acceptance: vec![format!("{id} holds")],
        path_hints: vec![hint.to_owned()],
        suggested_tier: if id == "aleph" {
            Some(Tier::Mid)
        } else {
            Some(Tier::Small)
        },
        min_tier: None,
        artifacts_in: Vec::new(),
        artifacts_out: vec![ArtifactId::from(format!("{id}-out").as_str())],
    }
}

fn plan_for(shape: PlanShape) -> Plan {
    let [aleph, bet, gimel] = shape.deps();
    Plan {
        source: PlanSource {
            adapter: "markdown".to_owned(),
            hash: "census-frozen-hash".to_owned(),
        },
        tasks: vec![
            task_of("aleph", aleph, "src/aleph/"),
            task_of("bet", bet, "src/bet/"),
            task_of("gimel", gimel, "src/gimel/"),
        ],
        artifacts: vec![Artifact {
            id: ArtifactId::from("aleph-out"),
            produced_by: Some(TaskId::from("aleph")),
        }],
    }
}

pub(super) fn chain(task: &str) -> ChainSummary {
    let tiers = match task {
        "aleph" => vec![Tier::Mid, Tier::Frontier],
        "gimel" => vec![Tier::Small, Tier::Mid],
        _ => vec![Tier::Small],
    };
    ChainSummary {
        task: task.to_owned(),
        attempts_per: if task == "aleph" { 2 } else { 1 },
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

const NORMALIZED_DIGEST: &str =
    "sha256:5555555555555555555555555555555555555555555555555555555555555555";

fn path_policy() -> PathPolicy {
    PathPolicy {
        version: PathPolicyVersion::V2,
        case_fold: true,
        grammar: PathGrammar::Globset,
    }
}

pub(crate) fn inputs() -> FrozenInputs {
    inputs_for(MAIN_SHAPE)
}

pub(super) fn inputs_for(shape: PlanShape) -> FrozenInputs {
    FrozenInputs {
        plan: plan_for(shape),
        normalized_plan_digest: NORMALIZED_DIGEST.to_owned(),
    }
}

pub(super) fn probed_agents() -> Vec<String> {
    vec![
        "  Codex-CLI  ".to_owned(),
        "aleph-Mid-agent".to_owned(),
        "bet-Small-agent".to_owned(),
        "aleph-Frontier-agent".to_owned(),
        "gimel-Small-agent".to_owned(),
        "gimel-Mid-agent".to_owned(),
    ]
}

pub(super) fn run_started_unauthenticated() -> RunStarted4 {
    RunStarted4 {
        schema: TOPOLOGY_SCHEMA,
        upstroke_version: "0.2.0-census".to_owned(),
        run_id: RUN_ID.to_owned(),
        incarnation: IncarnationId("01J8ZQKB2M7NC5PQR0TVWXYZ77".to_owned()),
        runner: RunnerPolicy {
            kind: RunnerKind::Container,
            policy: RunnerContract::ContainerV1,
            image: Some(ImageIdentity {
                reference: "ghcr.io/example/census-runner:3.4".to_owned(),
                id: "sha256:3333333333333333333333333333333333333333333333333333333333333333"
                    .to_owned(),
                digest: Some(
                    "sha256:4444444444444444444444444444444444444444444444444444444444444444"
                        .to_owned(),
                ),
            }),
            credential_volumes: Some(
                [
                    (
                        "aleph-Mid-agent".to_owned(),
                        "upstroke-creds-Ünicode".to_owned(),
                    ),
                    (
                        "  Codex-CLI  ".to_owned(),
                        "upstroke-creds-codex".to_owned(),
                    ),
                ]
                .into_iter()
                .collect(),
            ),
            mounts: Vec::new(),
        },
        probed_agents: probed_agents(),
        shell: ShellKind::Bash,
        branch: format!("upstroke/run-{RUN_ID}"),
        integration_ref: git_ref("integration"),
        base_sha: sha("base"),
        execution_root: "/var/lib/Upstroke/census execution roots".to_owned(),
        private_dir: "/var/lib/Upstroke/census private".to_owned(),
        plan_path: "docs/Census Plan.md".to_owned(),
        config_path: None,
        plan_hash: "census-frozen-hash".to_owned(),
        normalized_plan_digest: NORMALIZED_DIGEST.to_owned(),
        registry_digest: String::new(),
        path_policy: path_policy(),
        limits: TopologyLimits {
            max_parallel: 1,
            max_defers: 2,
            max_merge_repairs: 3,
        },
        gates: vec!["fmt".to_owned()],
        gates_from_config: false,
        gate_cmds: vec![GateSummary {
            name: "fmt".to_owned(),
            cmd: "cargo fmt --check".to_owned(),
            timeout: Duration::from_secs(451),
            shell: ShellKind::Bash,
        }],
        interaction_mode: "never".to_owned(),
        chains: vec![chain("aleph"), chain("bet"), chain("gimel")],
        effort_policy: ResolvedEffortPolicy {
            small: Effort::Low,
            mid: Effort::High,
            frontier: Effort::Max,
            review: Effort::Medium,
        },
        reviews: ReviewPlan {
            enabled: Some(true),
            alternative_available: Some(false),
            pass_timeout_secs: Some(97),
            primary: Some(PassBinding::new("aleph-Mid-agent", "aleph-Mid-model")),
            alternative: None,
            second_opinion: vec![None, None, None],
        },
    }
}

pub(super) fn run_started() -> RunStarted4 {
    run_started_for(MAIN_SHAPE)
}

fn run_started_for(shape: PlanShape) -> RunStarted4 {
    let started = run_started_unauthenticated();
    let digest = TaskRegistry::originals_with_agents(
        &plan_for(shape),
        &started.registry_record(),
        &started.probed_agents,
    )
    .expect("the fixture derives a registry")
    .digest();
    RunStarted4 {
        registry_digest: digest,
        ..started
    }
}

pub(super) fn ev(body: TopologyEventBody) -> TopologyEvent {
    TopologyEvent {
        ts: "2026-08-17T19:04:11Z".to_owned(),
        body,
    }
}

pub(super) fn started() -> TopologyFold {
    started_for(MAIN_SHAPE)
}

pub(super) fn started_for(shape: PlanShape) -> TopologyFold {
    let mut fold = TopologyFold::new(inputs_for(shape));
    let event = ev(TopologyEventBody::RunStarted {
        data: Box::new(run_started_for(shape)),
    });
    let delta = fold
        .plan_transition(&event)
        .expect("the fixture's run_started applies");
    fold.apply_delta(delta);
    fold
}

pub(super) fn region(key: TaskKey) -> PathSet {
    PathSet::Prefixes {
        paths: vec![GitPath::from(match key {
            ALEPH => "src/aleph",
            BET => "src/bet",
            GIMEL => "src/gimel",
            _ => "src/aleph",
        })],
    }
}

pub(super) fn region_of(fold: &TopologyFold, key: TaskKey) -> PathSet {
    let root = fold
        .registry()
        .and_then(|registry| registry.get(key))
        .and_then(|entry| entry.lineage)
        .map_or(key, |lineage| lineage.root);
    region(root)
}

pub(super) fn overlap_region() -> PathSet {
    PathSet::Prefixes {
        paths: vec![GitPath::from("src/aleph"), GitPath::from("src/bet")],
    }
}

pub(super) fn label(key: TaskKey) -> &'static str {
    match key {
        ALEPH => "aleph",
        BET => "bet",
        GIMEL => "gimel",
        TaskKey(3) => "r3",
        TaskKey(4) => "r4",
        _ => "r5",
    }
}

pub(super) fn binding(fold: &TopologyFold, key: TaskKey, rung: usize) -> RungBinding {
    binding_of(fold, key, rung).expect("the task's ladder has this rung")
}

pub(super) fn binding_of(fold: &TopologyFold, key: TaskKey, rung: usize) -> Option<RungBinding> {
    let registry = fold.registry().expect("started");
    let entry = registry.get(key).expect("a registered task");
    let frozen = entry.ladder.rungs.get(rung)?;
    Some(RungBinding::from_frozen(
        frozen,
        entry.ladder.effort.implementation_for(frozen.tier),
    ))
}

pub(super) fn run_started_event() -> TopologyEvent {
    run_started_event_for(MAIN_SHAPE)
}

pub(super) fn run_started_event_for(shape: PlanShape) -> TopologyEvent {
    ev(TopologyEventBody::RunStarted {
        data: Box::new(run_started_for(shape)),
    })
}

pub(super) struct CensusIds;

impl crate::engine::topology::seams::IdSource for CensusIds {
    fn run_id(&self) -> String {
        RUN_ID.to_owned()
    }

    fn incarnation(&self) -> IncarnationId {
        IncarnationId("01J8ZQKB2M7NC5PQR0TVWXYZ88".to_owned())
    }

    fn pid(&self) -> u32 {
        4242
    }

    fn question_id(&self) -> QuestionId {
        QuestionId::from("q-census-repair")
    }
}
