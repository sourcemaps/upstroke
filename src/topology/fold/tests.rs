use std::time::Duration;

use super::*;
use crate::events::{
    AttemptRecord, BindingSummary, BudgetKind, CapacitySnapshot, ChainSummary, DesignDefect,
    GateSummary, PoolExhausted, PoolSnapshot, ReviewPassOutcome, ReviewRecord,
};
use crate::gates::ShellKind;
use crate::ir::{
    Artifact, ArtifactId, Effort, PlanSource, QuestionKind, ResolvedEffortPolicy, Task, TaskId,
    TaskKind, Usage,
};
use crate::review::{PassBinding, ReviewPlan};
use crate::topology::events::AmendmentAuthor;
use crate::topology::events::{
    DeferWaitElapsed4, GenerationCloseReason, ImageIdentity, InfrastructureKind, Materialization,
    QuestionRaised4, RungBinding, RunnerContract, RunnerKind, RunnerPolicy, TOPOLOGY_EVENT_KINDS,
    TaskSpawned, TopologyLimits, UnavailableCause, VerificationRecord,
    VerificationVerdict as Verdict,
};
use crate::topology::leases::regions_overlap;
use crate::topology::paths::{PathGrammar, PathPolicy, PathPolicyVersion};
use crate::topology::registry::{FrozenReviews, FrozenRung, FrozenTaskSpec, Lineage, Origin};
use crate::topology::schema::TOPOLOGY_SCHEMA;

#[cfg(test)]
mod amend;
#[cfg(test)]
mod attempts;
#[cfg(test)]
mod decisions;
#[cfg(test)]
mod integration;
#[cfg(test)]
mod lineages;
#[cfg(test)]
mod outcome;
#[cfg(test)]
mod predicates;
#[cfg(test)]
mod questions;
#[cfg(test)]
mod replay;
#[cfg(test)]
mod selection;
#[cfg(test)]
mod startup;

const RUN_ID: &str = "01FOLD0000000000000000000A";

type BreakRunner = fn(&mut RunnerPolicy);

type BreakLadder = fn(&mut FrozenLadder);

type BreakFrozenInputs = fn(&mut Plan, &mut ChainSummary);

type BreakSpawn = fn(&mut FrozenSpawn);

type BreakBinding = fn(&mut RungBinding);

type BreakPublication = fn(&mut MergePrepared);

type ForgeCandidate = fn(&mut MergePrepared);

type AddResidue = fn(&mut RunState);

type BreakRejection = fn(&mut MergeRejected);

const ZETA: TaskKey = TaskKey(0);

const ALPHA: TaskKey = TaskKey(1);

const MID: TaskKey = TaskKey(2);

const BETA: TaskKey = TaskKey(3);

fn sha(label: &str) -> CommitSha {
    let mut value: String = label
        .bytes()
        .map(|byte| char::from(b'a' + byte % 6))
        .collect();
    value.push_str(&"0".repeat(40));
    value.truncate(40);
    CommitSha(value)
}

fn git_ref(name: &str) -> GitRef {
    GitRef(format!("refs/upstroke/runs/{RUN_ID}/{name}"))
}

fn probed_agents() -> Vec<String> {
    vec![
        "  Codex-CLI  ".to_owned(),
        "ÜBER-agent-Ωmega".to_owned(),
        "claude-code".to_owned(),
        "z".repeat(200),
        "copilot".to_owned(),
    ]
}

fn task_of(id: &str, deps: &[&str], hints: &[&str], min_tier: Option<Tier>) -> Task {
    Task {
        id: TaskId::from(id),
        kind: match id {
            "zeta" => TaskKind::Fix,
            "alpha" => TaskKind::Refactor,
            _ => TaskKind::Test,
        },
        title: format!("  {id} — Ünicode title  "),
        body: format!("{id} body, {}", "long ".repeat(20)),
        depends_on: deps.iter().copied().map(TaskId::from).collect(),
        acceptance: vec![format!("{id} passes"), "and keeps passing".to_owned()],
        path_hints: hints.iter().copied().map(str::to_owned).collect(),
        suggested_tier: match id {
            "zeta" => Some(Tier::Frontier),
            "alpha" => None,
            _ => Some(Tier::Small),
        },
        min_tier,
        artifacts_in: vec![ArtifactId::from("contract")],
        artifacts_out: vec![ArtifactId::from(format!("{id}-out").as_str())],
    }
}

fn plan() -> Plan {
    Plan {
        source: PlanSource {
            adapter: "markdown".to_owned(),
            hash: "frozen-Ünicode-hash".to_owned(),
        },
        tasks: vec![
            task_of("zeta", &["alpha"], &["src/Zebra/"], Some(Tier::Small)),
            task_of("alpha", &[], &["src/alpha/*.rs"], None),
            task_of(
                "mid",
                &["alpha", "zeta"],
                &["src/mid/", "build.rs"],
                Some(Tier::Mid),
            ),
        ],
        artifacts: vec![Artifact {
            id: ArtifactId::from("contract"),
            produced_by: Some(TaskId::from("alpha")),
        }],
    }
}

fn chain(task: &str) -> ChainSummary {
    // A chain starts at or above its task's `min_tier`: `src/route.rs`'s
    // `raise_start` retains only the tiers at or above the floor, so `mid`,
    // whose plan entry records `min_tier = Some(Tier::Mid)`, cannot carry a
    // `Small` rung. `check_ladder` refuses a recorded ladder that does.
    let tiers = match task {
        "zeta" => vec![Tier::Small, Tier::Mid, Tier::Frontier],
        "alpha" => vec![Tier::Mid],
        "mid" => vec![Tier::Mid, Tier::Frontier],
        _ => vec![Tier::Small, Tier::Frontier],
    };
    ChainSummary {
        task: task.to_owned(),
        attempts_per: match task {
            "zeta" => 2,
            "alpha" => 3,
            _ => 1,
        },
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

fn effort_policy() -> ResolvedEffortPolicy {
    ResolvedEffortPolicy {
        small: Effort::Low,
        mid: Effort::XHigh,
        frontier: Effort::Max,
        review: Effort::Medium,
    }
}

fn review_plan(tasks: usize) -> ReviewPlan {
    ReviewPlan {
        enabled: Some(true),
        alternative_available: Some(true),
        pass_timeout_secs: Some(1_337),
        primary: Some(PassBinding::new("claude-code", "claude-opus-5")),
        alternative: Some(PassBinding::new("copilot", "gpt-5.6")),
        second_opinion: (0..tasks)
            .map(|index| (index == 2).then(|| PassBinding::new("second-agent", "second-model")))
            .collect(),
    }
}

fn gate_summaries() -> Vec<GateSummary> {
    vec![GateSummary {
        name: "  Clippy Ünicode  ".to_owned(),
        cmd: "cargo clippy -- -D warnings".to_owned(),
        timeout: Duration::from_secs(909),
        shell: ShellKind::Bash,
    }]
}

fn path_policy() -> PathPolicy {
    PathPolicy {
        version: PathPolicyVersion::V2,
        case_fold: true,
        grammar: PathGrammar::Globset,
    }
}

fn container_runner() -> RunnerPolicy {
    RunnerPolicy {
        kind: RunnerKind::Container,
        policy: RunnerContract::ContainerV1,
        image: Some(ImageIdentity {
            reference: "ghcr.io/example/Upstroke-Runner:2.1".to_owned(),
            id: "sha256:1111111111111111111111111111111111111111111111111111111111111111"
                .to_owned(),
            digest: Some(
                "sha256:2222222222222222222222222222222222222222222222222222222222222222"
                    .to_owned(),
            ),
        }),
        credential_volumes: Some(
            [
                (
                    "claude-code".to_owned(),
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
    }
}

const NORMALIZED_DIGEST: &str =
    "sha256:9999999999999999999999999999999999999999999999999999999999999999";

fn inputs() -> FrozenInputs {
    FrozenInputs {
        plan: plan(),
        normalized_plan_digest: NORMALIZED_DIGEST.to_owned(),
    }
}

fn chain_plan() -> Plan {
    Plan {
        source: PlanSource {
            adapter: "markdown".to_owned(),
            hash: "frozen-chain-Ünicode-hash".to_owned(),
        },
        tasks: vec![
            task_of("aay", &["bee"], &["src/aay/"], None),
            task_of("bee", &["cee"], &["src/bee/"], None),
            task_of("cee", &[], &["src/cee/"], None),
        ],
        artifacts: vec![Artifact {
            id: ArtifactId::from("contract"),
            produced_by: Some(TaskId::from("cee")),
        }],
    }
}

const AAY: TaskKey = TaskKey(0);

const BEE: TaskKey = TaskKey(1);

const CEE: TaskKey = TaskKey(2);

fn chain_inputs() -> FrozenInputs {
    FrozenInputs {
        plan: chain_plan(),
        normalized_plan_digest: NORMALIZED_DIGEST.to_owned(),
    }
}

fn chain_run_started_event() -> TopologyEvent {
    let plan = chain_plan();
    let unauthenticated = RunStarted4 {
        plan_hash: plan.source.hash.clone(),
        chains: plan.tasks.iter().map(|t| chain(t.id.as_str())).collect(),
        reviews: review_plan(plan.tasks.len()),
        registry_digest: String::new(),
        ..run_started_unauthenticated()
    };
    let digest = TaskRegistry::originals_with_agents(
        &plan,
        &unauthenticated.registry_record(),
        &unauthenticated.probed_agents,
    )
    .expect("the chain record derives a registry")
    .digest();
    ev(TopologyEventBody::RunStarted {
        data: Box::new(RunStarted4 {
            registry_digest: digest,
            ..unauthenticated
        }),
    })
}

fn wide_plan() -> Plan {
    Plan {
        source: PlanSource {
            adapter: "markdown".to_owned(),
            hash: "frozen-wide-Ünicode-hash".to_owned(),
        },
        tasks: vec![
            task_of("zeta", &[], &["src/Zebra/"], Some(Tier::Small)),
            task_of("alpha", &[], &["src/alpha/*.rs"], None),
            task_of("mid", &[], &["src/mid/", "build.rs"], Some(Tier::Mid)),
            task_of("beta", &[], &["src/repairs/"], None),
        ],
        artifacts: vec![Artifact {
            id: ArtifactId::from("contract"),
            produced_by: Some(TaskId::from("alpha")),
        }],
    }
}

fn wide_inputs() -> FrozenInputs {
    FrozenInputs {
        plan: wide_plan(),
        normalized_plan_digest: NORMALIZED_DIGEST.to_owned(),
    }
}

fn wide_run_started_event(max_parallel: u32) -> TopologyEvent {
    let plan = wide_plan();
    let base = run_started_unauthenticated();
    let limits = TopologyLimits {
        max_parallel,
        ..base.limits
    };
    let unauthenticated = RunStarted4 {
        plan_hash: plan.source.hash.clone(),
        chains: plan.tasks.iter().map(|t| chain(t.id.as_str())).collect(),
        reviews: review_plan(plan.tasks.len()),
        limits,
        ..base
    };
    let digest = TaskRegistry::originals_with_agents(
        &plan,
        &unauthenticated.registry_record(),
        &unauthenticated.probed_agents,
    )
    .expect("the wide record derives a registry")
    .digest();
    ev(TopologyEventBody::RunStarted {
        data: Box::new(RunStarted4 {
            registry_digest: digest,
            ..unauthenticated
        }),
    })
}

fn wide_started(max_parallel: u32) -> TopologyFold {
    let mut fold = TopologyFold::new(wide_inputs());
    apply(&mut fold, &wide_run_started_event(max_parallel));
    fold
}

fn registry_digest() -> String {
    let plan = plan();
    let started = run_started_unauthenticated();
    TaskRegistry::originals_with_agents(&plan, &started.registry_record(), &started.probed_agents)
        .expect("the fixture record derives a registry")
        .digest()
}

fn run_started_unauthenticated() -> RunStarted4 {
    let plan = plan();
    RunStarted4 {
        schema: TOPOLOGY_SCHEMA,
        upstroke_version: "0.2.0-Ünicode".to_owned(),
        run_id: RUN_ID.to_owned(),
        incarnation: IncarnationId("01J8ZQKB2M7NC5PQR0TVWXYZ12".to_owned()),
        runner: container_runner(),
        probed_agents: probed_agents(),
        shell: ShellKind::Bash,
        branch: format!("upstroke/run-{RUN_ID}"),
        integration_ref: git_ref("integration"),
        base_sha: sha("base"),
        execution_root: "/var/lib/Upstroke/execution roots".to_owned(),
        private_dir: "/var/lib/Upstroke/private runs".to_owned(),
        plan_path: "docs/Plan Ünicode.md".to_owned(),
        config_path: Some("upstroke.toml".to_owned()),
        plan_hash: plan.source.hash.clone(),
        normalized_plan_digest: NORMALIZED_DIGEST.to_owned(),
        registry_digest: String::new(),
        path_policy: path_policy(),
        limits: TopologyLimits {
            max_parallel: 3,
            max_defers: 2,
            max_merge_repairs: 1,
        },
        gates: vec!["fmt".to_owned(), "clippy".to_owned()],
        gates_from_config: true,
        gate_cmds: gate_summaries(),
        interaction_mode: "never".to_owned(),
        chains: plan.tasks.iter().map(|t| chain(t.id.as_str())).collect(),
        effort_policy: effort_policy(),
        reviews: review_plan(plan.tasks.len()),
    }
}

fn run_started() -> RunStarted4 {
    RunStarted4 {
        registry_digest: registry_digest(),
        ..run_started_unauthenticated()
    }
}

fn ev(body: TopologyEventBody) -> TopologyEvent {
    TopologyEvent {
        ts: "2026-08-17T09:41:02Z".to_owned(),
        body,
    }
}

fn run_started_event() -> TopologyEvent {
    ev(TopologyEventBody::RunStarted {
        data: Box::new(run_started()),
    })
}

fn started() -> TopologyFold {
    let mut fold = TopologyFold::new(inputs());
    apply(&mut fold, &run_started_event());
    fold
}

#[track_caller]
fn apply(fold: &mut TopologyFold, event: &TopologyEvent) {
    let delta = fold
        .plan_transition(event)
        .unwrap_or_else(|error| panic!("`{}` must apply: {error}", event.body.kind()));
    fold.apply_delta(delta);
}

#[track_caller]
fn refuse(fold: &TopologyFold, event: &TopologyEvent) -> FoldError {
    fold.plan_transition(event).expect_err(&format!(
        "`{}` must be refused by this state",
        event.body.kind()
    ))
}

#[track_caller]
fn accepts(fold: &TopologyFold, event: &TopologyEvent) {
    if let Err(error) = fold.plan_transition(event) {
        panic!("`{}` must apply: {error}", event.body.kind());
    }
}

#[track_caller]
fn attempt_finished_mut(event: &mut TopologyEvent) -> &mut AttemptFinished4 {
    match &mut event.body {
        TopologyEventBody::AttemptFinished { data } => data,
        other => panic!(
            "the fixture builds an `attempt_finished`, and this is a `{}`",
            other.kind()
        ),
    }
}

#[track_caller]
fn candidate_prepared_mut(event: &mut TopologyEvent) -> &mut CandidatePrepared {
    match &mut event.body {
        TopologyEventBody::CandidatePrepared { data } => data,
        other => panic!(
            "the fixture builds a `candidate_prepared`, and this is a `{}`",
            other.kind()
        ),
    }
}

fn review_pass(pass: &str, outcome: ReviewPassOutcome) -> ReviewRecord {
    ReviewRecord {
        pass: pass.to_owned(),
        agent: "copilot".to_owned(),
        model: "gpt-5.6".to_owned(),
        adapter: Some("copilot".to_owned()),
        preflight_cli_version: Some("0.9.3".to_owned()),
        effort: Some(Effort::Medium),
        pool: Some("copilot-business".to_owned()),
        cost_usd: None,
        outcome,
    }
}

fn attempt_record_for(key: TaskKey, attempt: u32) -> AttemptRecord {
    let mut record = attempt_record(attempt);
    let plan = review_plan(key.0 as usize + 1);
    if plan
        .second_opinion
        .get(key.0 as usize)
        .is_some_and(Option::is_some)
    {
        record
            .reviews
            .push(review_pass("second-opinion", ReviewPassOutcome::Passed));
    }
    record
}

fn attempt_record(attempt: u32) -> AttemptRecord {
    AttemptRecord {
        attempt,
        tier: "mid".to_owned(),
        model: "zeta-mid-model".to_owned(),
        pool: Some("codex-plus".to_owned()),
        resumed: false,
        duration: Duration::from_millis(123_456),
        cost_usd: Some(1.25),
        reviews: vec![review_pass("review", ReviewPassOutcome::Passed)],
        session_id: Some("sess-ÜNI-0042".to_owned()),
        usage: Some(Usage {
            input_tokens: Some(9_001),
            output_tokens: Some(313),
            cache_creation_input_tokens: Some(17),
            cache_read_input_tokens: Some(4_096),
            num_turns: Some(6),
            reasoning_output_tokens: Some(101),
        }),
        failure: None,
    }
}

fn question(id: &str, key: TaskKey) -> FrozenQuestion {
    FrozenQuestion {
        id: QuestionId::from(id),
        key,
        kind: QuestionKind::Unblock,
        context: "  A licence question only a person may settle.  ".to_owned(),
        options: vec![
            "  Codex-CLI  ".to_owned(),
            "ÜBER-agent-Ωmega".to_owned(),
            "claude-code".to_owned(),
        ],
    }
}

fn region(key: TaskKey) -> PathSet {
    let paths = match key {
        ZETA => vec!["src/Zebra"],
        ALPHA => vec!["src/alpha"],
        MID => vec!["src/mid", "build.rs"],
        _ => vec!["src/repairs"],
    };
    PathSet::Prefixes {
        paths: paths.into_iter().map(GitPath::from).collect(),
    }
}

fn dispatch(key: TaskKey, generation: u32, base: &CommitSha) -> TopologyEvent {
    ev(TopologyEventBody::TaskDispatched {
        data: TaskDispatched {
            key,
            generation: GenerationId(generation),
            base_sha: base.clone(),
            worktree_path: format!("/private/workspaces/tasks/k{}-g{generation}", key.0),
            lease: LeaseGrant::Predicted { paths: region(key) },
            source_candidate: None,
        },
    })
}

fn dispatch_in(
    fold: &TopologyFold,
    key: TaskKey,
    generation: u32,
    base: &CommitSha,
) -> TopologyEvent {
    let mut event = dispatch(key, generation, base);
    if let TopologyEventBody::TaskDispatched { data } = &mut event.body {
        data.lease = LeaseGrant::Predicted {
            paths: fold
                .predicted_region(key)
                .expect("the fixture's run has started"),
        };
    }
    event
}

fn frozen_binding(fold: &TopologyFold, key: TaskKey, rung: usize) -> RungBinding {
    fold.frozen_rung_binding(key, u32::try_from(rung).expect("a small fixture rung"))
        .expect("the run has started and the fixture task has this rung")
}

fn attempt_started(
    fold: &TopologyFold,
    key: TaskKey,
    generation: u32,
    attempt: u32,
    rung: u32,
) -> TopologyEvent {
    ev(TopologyEventBody::AttemptStarted {
        data: AttemptStarted4 {
            key,
            generation: GenerationId(generation),
            attempt: AttemptNumber(attempt),
            rung,
            binding: frozen_binding(fold, key, rung as usize),
            pool: Some("codex-plus".to_owned()),
            resume_session: None,
            materialization_observed: None,
        },
    })
}

fn attempt_started_resuming(
    fold: &TopologyFold,
    key: TaskKey,
    generation: u32,
    attempt: u32,
    rung: u32,
    session: &str,
) -> TopologyEvent {
    let mut event = attempt_started(fold, key, generation, attempt, rung);
    if let TopologyEventBody::AttemptStarted { data } = &mut event.body {
        data.resume_session = Some(SessionId(session.to_owned()));
    }
    event
}

fn settle(
    key: TaskKey,
    generation: u32,
    attempt: u32,
    settlement: AttemptSettlement,
) -> TopologyEvent {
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
    ev(TopologyEventBody::AttemptFinished {
        data: Box::new(AttemptFinished4 {
            key,
            generation: GenerationId(generation),
            attempt: AttemptNumber(attempt),
            record: Box::new(record),
            settlement,
        }),
    })
}

fn settle_failing(
    key: TaskKey,
    generation: u32,
    attempt: u32,
    kind: crate::ladder::FailureKind,
    settlement: AttemptSettlement,
) -> TopologyEvent {
    let mut record = attempt_record(attempt);
    record.failure = Some(crate::events::FailureRecord {
        kind,
        origin: crate::ladder::FailureOrigin::Worker,
        reason: "the fixture's failure".to_owned(),
        detail: None,
    });
    ev(TopologyEventBody::AttemptFinished {
        data: Box::new(AttemptFinished4 {
            key,
            generation: GenerationId(generation),
            attempt: AttemptNumber(attempt),
            record: Box::new(record),
            settlement,
        }),
    })
}

fn candidate_of(key: TaskKey, generation: u32) -> CandidateRef {
    CandidateRef {
        key,
        generation: GenerationId(generation),
        commit_sha: sha(&format!("commit-{}-{generation}", key.0)),
        candidate_ref: git_ref(&format!("candidates/{}/{generation}", key.0)),
    }
}

fn candidate_prepared(key: TaskKey, generation: u32, base: &CommitSha) -> TopologyEvent {
    candidate_prepared_at(key, generation, 1, base)
}

fn candidate_prepared_at(
    key: TaskKey,
    generation: u32,
    attempt: u32,
    base: &CommitSha,
) -> TopologyEvent {
    ev(TopologyEventBody::CandidatePrepared {
        data: Box::new(CandidatePrepared {
            key,
            generation: GenerationId(generation),
            attempt: Box::new(attempt_record_for(key, attempt)),
            base_sha: base.clone(),
            parent_sha: base.clone(),
            tree_sha: sha(&format!("tree-{}-{generation}", key.0)),
            commit_sha: sha(&format!("commit-{}-{generation}", key.0)),
            message: format!("  {} candidate  ", key.0),
            prepared_ref: git_ref(&format!("candidate-prepared/{}/{generation}", key.0)),
            candidate_ref: git_ref(&format!("candidates/{}/{generation}", key.0)),
            actual_paths: region(key),
            lease_effect: CandidateLeaseEffect::ReplacesPredicted { paths: region(key) },
        }),
    })
}

fn candidate_created(key: TaskKey, generation: u32) -> TopologyEvent {
    ev(TopologyEventBody::TaskCandidateCreated {
        data: TaskCandidateCreated {
            candidate: candidate_of(key, generation),
        },
    })
}

fn fast_publication(
    key: TaskKey,
    generation: u32,
    sequence: u32,
    head: &CommitSha,
    satisfies: Vec<TaskKey>,
) -> TopologyEvent {
    let candidate = candidate_of(key, generation);
    ev(TopologyEventBody::MergePrepared {
        data: Box::new(MergePrepared {
            sequence: SequenceId(sequence),
            disposition: PreparedDisposition::Fast,
            expected_head: head.clone(),
            proposed_sha: sha(&format!("commit-{}-{generation}", key.0)),
            key: candidate.key,
            generation: candidate.generation,
            candidate_sha: candidate.commit_sha,
            candidate_ref: candidate.candidate_ref,
            prepared_ref: None,
            verification_source: VerificationSource::CandidatePrepared {
                key,
                generation: GenerationId(generation),
            },
            verification: None,
            satisfies,
        }),
    })
}

fn merged(key: TaskKey, generation: u32, sequence: u32, satisfies: Vec<TaskKey>) -> TopologyEvent {
    ev(TopologyEventBody::TaskMerged {
        data: TaskMerged {
            sequence: SequenceId(sequence),
            merged_sha: sha(&format!("commit-{}-{generation}", key.0)),
            satisfies,
            lease_release: MergeLeaseRelease::Candidate {
                key,
                generation: GenerationId(generation),
            },
        },
    })
}

fn retain(key: TaskKey, attempt: u32, session: &str, incarnation: Epoch) -> TopologyEvent {
    settle(
        key,
        0,
        attempt,
        AttemptSettlement::Retained {
            retained_session: SessionId(session.to_owned()),
            retained_incarnation: incarnation,
        },
    )
}

fn queue_candidate(fold: &mut TopologyFold, key: TaskKey, generation: u32) {
    let base = sha("base");
    apply(fold, &dispatch(key, generation, &base));
    let start = attempt_started(fold, key, generation, 1, 0);
    apply(fold, &start);
    apply(fold, &candidate_prepared(key, generation, &base));
    apply(fold, &candidate_created(key, generation));
}

fn retained_generation(fold: &mut TopologyFold, key: TaskKey, generation: u32) {
    let epoch = fold.epoch().expect("the run has started");
    apply(fold, &dispatch(key, generation, &sha("base")));
    let start = attempt_started(fold, key, generation, 1, 0);
    apply(fold, &start);
    apply(
        fold,
        &settle(
            key,
            generation,
            1,
            AttemptSettlement::Retained {
                retained_session: SessionId(format!("sess-ÜNI-{}-{generation}", key.0)),
                retained_incarnation: epoch,
            },
        ),
    );
}

fn merge_task(fold: &mut TopologyFold, key: TaskKey, generation: u32, sequence: u32) {
    let base = sha("base");
    apply(fold, &dispatch(key, generation, &base));
    let start = attempt_started(fold, key, generation, 1, 0);
    apply(fold, &start);
    apply(fold, &candidate_prepared(key, generation, &base));
    apply(fold, &candidate_created(key, generation));
    apply(
        fold,
        &fast_publication(key, generation, sequence, &base, vec![key]),
    );
    apply(fold, &merged(key, generation, sequence, vec![key]));
}

fn resume(runner: RunnerPolicy) -> TopologyEvent {
    ev(TopologyEventBody::RunResumed {
        data: Box::new(RunResumed4 {
            incarnation: IncarnationId("01J9AAAAAAAAAAAAAAAAAAAAAA".to_owned()),
            runner,
            probed_agents: probed_agents(),
            upstroke_version: "0.2.1-Ünicode".to_owned(),
        }),
    })
}

fn bindings_for(tiers: &[Tier]) -> Vec<BindingSummary> {
    tiers
        .iter()
        .map(|tier| BindingSummary {
            tier: *tier,
            agent: format!("zeta-{tier}-agent"),
            model: format!("zeta-{tier}-model"),
            pinned: *tier == Tier::Frontier,
        })
        .collect()
}

fn rungs_for(tiers: &[Tier]) -> Vec<FrozenRung> {
    tiers
        .iter()
        .map(|tier| FrozenRung {
            tier: *tier,
            agent: format!("repair-{tier}-agent"),
            model: format!("repair-{tier}-model"),
            pinned: *tier == Tier::Frontier,
        })
        .collect()
}

fn run_started_with_ladder(break_it: BreakFrozenInputs) -> (FrozenInputs, TopologyEvent) {
    let started = run_started();
    let mut plan = plan();
    let mut chains = started.chains.clone();
    let index = chains
        .iter()
        .position(|chain| chain.task == "zeta")
        .expect("zeta's chain");
    break_it(&mut plan, &mut chains[index]);
    let record = RunStarted4 { chains, ..started };
    let digest = TaskRegistry::originals_with_agents(
        &plan,
        &record.registry_record(),
        &record.probed_agents,
    )
    .expect("the derivation accepts every ladder in this table")
    .digest();
    (
        FrozenInputs {
            plan,
            normalized_plan_digest: NORMALIZED_DIGEST.to_owned(),
        },
        ev(TopologyEventBody::RunStarted {
            data: Box::new(RunStarted4 {
                registry_digest: digest,
                ..record
            }),
        }),
    )
}

fn repair_spawn(key: TaskKey, root: TaskKey, parent: TaskKey) -> FrozenSpawn {
    FrozenSpawn {
        key,
        entry: TaskEntry {
            key,
            display_id: TaskId::from(
                crate::topology::registry::repair_display_id(0, &TaskId::from("alpha")).as_str(),
            ),
            origin: Origin::MergeRepair,
            spec: FrozenTaskSpec {
                kind: TaskKind::Fix,
                title: "  Repair the alpha rejection — Ünicode  ".to_owned(),
                body: "Conflict against `src/Zebra/ÜBER.rs`; preserve merged behaviour.".to_owned(),
                acceptance: vec!["the conflict is resolved".to_owned()],
                path_hints: vec!["src/repairs/".to_owned()],
                suggested_tier: Some(Tier::Frontier),
                min_tier: Some(Tier::Mid),
                artifacts_in: vec![ArtifactId::from("contract")],
                artifacts_out: vec![ArtifactId::from("repair-out")],
            },
            deps: vec![parent],
            display_deps: vec![TaskId::from("alpha")],
            ladder: FrozenLadder {
                tiers: vec![Tier::Mid, Tier::Frontier],
                attempts_per: 4,
                rungs: rungs_for(&[Tier::Mid, Tier::Frontier]),
                floor: Some(Tier::Mid),
                ceiling: Some(Tier::Frontier),
                effort: effort_policy(),
                admission: Admission::Runnable,
            },
            reviews: FrozenReviews {
                enabled: true,
                alternative_available: true,
                pass_timeout_secs: 1_337,
                primary: Some(PassBinding::new("claude-code", "claude-opus-5")),
                alternative: Some(PassBinding::new("copilot", "gpt-5.6")),
                second_opinion: None,
            },
            allowed_agents: probed_agents(),
            lineage: Some(Lineage {
                root,
                parent,
                index: 0,
            }),
        },
        admission: SpawnAdmission::Runnable,
    }
}

fn spawn_event(spawn: FrozenSpawn) -> TopologyEvent {
    ev(TopologyEventBody::TaskSpawned {
        data: Box::new(TaskSpawned { spawn }),
    })
}

fn clip_to_human_binding(spawn: &mut FrozenSpawn, options: Vec<String>) {
    spawn.entry.ladder.rungs.clear();
    spawn.entry.ladder.admission = Admission::HumanBinding {
        options: options.clone(),
    };
    spawn.admission = SpawnAdmission::HumanBinding {
        options,
        question: question("q-binding-Ünicode", spawn.key),
    };
}

fn two_queued() -> TopologyFold {
    let base = sha("base");
    let mut fold = started();
    for (key, generation) in [(MID, 0), (ZETA, 0)] {
        apply(&mut fold, &dispatch(key, generation, &base));
        let start = attempt_started(&fold, key, generation, 1, 0);
        apply(&mut fold, &start);
        apply(&mut fold, &candidate_prepared(key, generation, &base));
        apply(&mut fold, &candidate_created(key, generation));
    }
    fold
}

fn verification_started(
    key: TaskKey,
    generation: u32,
    sequence: u32,
    head: &CommitSha,
    proposal: &CommitSha,
) -> TopologyEvent {
    ev(TopologyEventBody::MergeVerificationStarted {
        data: MergeVerificationStarted {
            sequence: SequenceId(sequence),
            candidate: candidate_of(key, generation),
            basis: VerificationBasis::StaleClean {
                prepared_ref: git_ref(&format!("prepared/{sequence}")),
            },
            expected_head: head.clone(),
            proposed_sha: proposal.clone(),
        },
    })
}

fn verification_record(verdict: Verdict) -> VerificationRecord {
    VerificationRecord {
        verdict,
        gates_passed: verdict != Verdict::GatesFailed,
        reviews: Vec::new(),
        detail: "  the integration verification  ".to_owned(),
    }
}

fn unavailable_event(
    sequence: u32,
    cause: UnavailableCause,
    outcome: UnavailableOutcome,
) -> TopologyEvent {
    ev(TopologyEventBody::MergeVerificationUnavailable {
        data: MergeVerificationUnavailable {
            sequence: SequenceId(sequence),
            cause,
            outcome,
            reviews: Vec::new(),
        },
    })
}

fn outage() -> UnavailableCause {
    UnavailableCause::Infrastructure {
        kind: InfrastructureKind::ReviewerTimeout,
    }
}

fn answered(key: TaskKey, id: &str, answer: Answer4) -> TopologyEvent {
    ev(TopologyEventBody::QuestionAnswered {
        data: QuestionAnswered4 {
            key,
            question: QuestionId::from(id),
            answer,
            via: "  upstroke answer  ".to_owned(),
            text: None,
        },
    })
}

fn raised(id: &str, key: TaskKey) -> TopologyEvent {
    ev(TopologyEventBody::QuestionRaised {
        data: QuestionRaised4 {
            question: question(id, key),
        },
    })
}

fn alpha_open_in_every_class() -> Vec<(&'static str, Vec<TopologyEvent>)> {
    let base = sha("base");
    let mut fold = started();
    let dispatched = dispatch(ALPHA, 0, &base);
    apply(&mut fold, &dispatched);
    let start = attempt_started(&fold, ALPHA, 0, 1, 0);

    vec![
        ("open with no attempt", vec![dispatched.clone()]),
        ("in flight", vec![dispatched.clone(), start.clone()]),
        (
            "retained idle",
            vec![
                dispatched.clone(),
                start.clone(),
                settle(
                    ALPHA,
                    0,
                    1,
                    AttemptSettlement::Retained {
                        retained_session: SessionId("sess-ÜNI-0042".to_owned()),
                        retained_incarnation: Epoch(0),
                    },
                ),
            ],
        ),
        (
            "promoting",
            vec![dispatched, start, candidate_prepared(ALPHA, 0, &base)],
        ),
    ]
}

fn folded(events: &[TopologyEvent]) -> (TopologyFold, Vec<TopologyEvent>) {
    let mut fold = started();
    let mut log = vec![run_started_event()];
    for event in events {
        apply(&mut fold, event);
        log.push(event.clone());
    }
    (fold, log)
}

#[track_caller]
fn refused_live_and_on_replay(
    fold: &TopologyFold,
    log: &[TopologyEvent],
    event: &TopologyEvent,
) -> FoldError {
    let live = refuse(fold, event);
    let mut replayed = log.to_vec();
    replayed.push(event.clone());
    let on_replay = TopologyFold::replay(inputs(), &replayed)
        .err()
        .unwrap_or_else(|| {
            panic!(
                "a replay of the log plus `{}` must refuse",
                event.body.kind()
            )
        });
    assert_eq!(
        live, on_replay,
        "the live path and the replay refuse differently"
    );
    live
}

fn lineage_with_a_dispatched_repair(ask_about: Option<TaskKey>) -> TopologyFold {
    let base = sha("base");
    let head = sha("head");
    let proposal = sha("proposal");
    let mut fold = started();
    let start = attempt_started(&fold, ALPHA, 0, 1, 0);
    let mut rejected = MergeRejected {
        sequence: SequenceId(0),
        candidate: candidate_of(ALPHA, 0),
        rejecting_head: head.clone(),
        disposition: RejectionDisposition::CodeRejected {
            verification: verification_record(Verdict::Rejected),
        },
        repair: repair_spawn(TaskKey(3), ALPHA, ALPHA),
        lease_effect: RejectionLeaseEffect::CreatesLineage {
            root: ALPHA,
            paths: region(ALPHA),
        },
    };
    rejected.repair.entry.deps = Vec::new();
    rejected.repair.entry.display_deps = Vec::new();
    for event in [
        dispatch(ALPHA, 0, &base),
        start,
        candidate_prepared(ALPHA, 0, &base),
        candidate_created(ALPHA, 0),
        verification_started(ALPHA, 0, 0, &head, &proposal),
        ev(TopologyEventBody::MergeRejected {
            data: Box::new(rejected),
        }),
    ] {
        apply(&mut fold, &event);
    }
    apply(
        &mut fold,
        &ev(TopologyEventBody::TaskDispatched {
            data: TaskDispatched {
                key: TaskKey(3),
                generation: GenerationId(0),
                base_sha: base,
                worktree_path: "/private/workspaces/tasks/k3-g0".to_owned(),
                lease: LeaseGrant::InheritedLineage { root: ALPHA },
                source_candidate: Some(candidate_of(ALPHA, 0)),
            },
        }),
    );
    if let Some(key) = ask_about {
        assert!(
            matches!(
                refuse(&fold, &raised("q-lineage-Ünicode", key)),
                FoldError::InconsistentRecord { .. }
            ),
            "no log reaches this state, which is why it is built by hand below"
        );
        let mut run = fold.run.take().expect("the fixture's run has started");
        run.open_question(
            &question("q-lineage-Ünicode", key),
            QuestionOrigin::Admission,
            None,
        );
        fold.run = Some(run);
    }
    fold
}

fn budget_exceeded(epoch: u32, key: Option<TaskKey>) -> TopologyEvent {
    ev(TopologyEventBody::BudgetExceeded {
        data: BudgetExceeded4 {
            epoch: Epoch(epoch),
            budget: BudgetKind::Run,
            limit_usd: 12.5,
            spent_usd: 13.75,
            key,
        },
    })
}

fn run_finished(outcome: RunOutcome, halted_at: Option<TaskKey>) -> TopologyEvent {
    ev(TopologyEventBody::RunFinished {
        data: RunFinished4 {
            outcome,
            halted_at,
            merged: 1,
            parked: 0,
        },
    })
}

#[track_caller]
fn assert_accepts_exactly(
    fold: &TopologyFold,
    outcomes: &[RunOutcome; 4],
    accepted: RunOutcome,
    halted_at: Option<TaskKey>,
) {
    for outcome in outcomes {
        let event = run_finished(outcome.clone(), halted_at);
        if *outcome == accepted {
            accepts(fold, &event);
        } else {
            assert!(
                matches!(
                    fold.plan_transition(&event),
                    Err(FoldError::OutcomeMismatch { .. })
                ),
                "`{outcome:?}` was accepted where the state implies `{accepted:?}`"
            );
        }
    }
}

fn push(live: &mut TopologyFold, trace: &mut Vec<TopologyEvent>, event: TopologyEvent) {
    apply(live, &event);
    trace.push(event);
}

fn wire(trace: &[TopologyEvent]) -> Vec<u8> {
    let mut log = Vec::new();
    for event in trace {
        log.extend_from_slice(serde_json::to_string(event).expect("serialize").as_bytes());
        log.push(b'\n');
    }
    log
}

fn every_kind() -> Vec<TopologyEvent> {
    let base = sha("base");
    let events = vec![
        run_started_event(),
        resume(container_runner()),
        spawn_event(repair_spawn(TaskKey(3), ALPHA, ALPHA)),
        dispatch(ZETA, 0, &base),
        ev(TopologyEventBody::AttemptStarted {
            data: AttemptStarted4 {
                key: ZETA,
                generation: GenerationId(0),
                attempt: AttemptNumber(1),
                rung: 0,
                binding: RungBinding {
                    tier: Tier::Small,
                    agent: "zeta-small-agent".to_owned(),
                    model: "zeta-small-model".to_owned(),
                    pinned: false,
                    effort: Effort::Low,
                },
                pool: None,
                resume_session: None,
                materialization_observed: None,
            },
        }),
        settle(
            ZETA,
            0,
            1,
            AttemptSettlement::Closed {
                transition: SettlementTransition::Retry,
                lease: LeaseDisposition::PredictedReleased,
            },
        ),
        ev(TopologyEventBody::AttemptInterrupted {
            data: AttemptInterrupted4 {
                key: ZETA,
                generation: GenerationId(0),
                attempt: AttemptNumber(1),
                lease: LeaseDisposition::PredictedReleased,
                detail: "  the coordinator died  ".to_owned(),
            },
        }),
        ev(TopologyEventBody::GenerationClosed {
            data: GenerationClosed {
                key: ZETA,
                generation: GenerationId(0),
                reason: GenerationCloseReason::WorktreeMissing,
                lease: LeaseDisposition::PredictedReleased,
            },
        }),
        ev(TopologyEventBody::DeferWaitElapsed {
            data: DeferWaitElapsed4 {
                waited_ms: 30_000,
                round: 1,
            },
        }),
        candidate_prepared(ZETA, 0, &base),
        candidate_created(ZETA, 0),
        verification_started(ZETA, 0, 0, &sha("head"), &sha("proposal")),
        unavailable_event(0, outage(), UnavailableOutcome::Deferred { defers: 1 }),
        ev(TopologyEventBody::MergeVerificationInterrupted {
            data: MergeVerificationInterrupted {
                sequence: SequenceId(0),
                detail: "  the coordinator died  ".to_owned(),
            },
        }),
        fast_publication(ZETA, 0, 0, &base, vec![ZETA]),
        ev(TopologyEventBody::MergeRejected {
            data: Box::new(MergeRejected {
                sequence: SequenceId(0),
                candidate: candidate_of(ZETA, 0),
                rejecting_head: sha("head"),
                disposition: RejectionDisposition::Conflict { paths: region(MID) },
                repair: repair_spawn(TaskKey(3), ZETA, ZETA),
                lease_effect: RejectionLeaseEffect::CreatesLineage {
                    root: ZETA,
                    paths: region(MID),
                },
            }),
        }),
        merged(ZETA, 0, 0, vec![ZETA]),
        raised("q-park-Ünicode", ZETA),
        answered(
            ZETA,
            "q-park-Ünicode",
            Answer4::Declined {
                decline_halts_run: true,
            },
        ),
        budget_exceeded(0, Some(ZETA)),
        run_finished(RunOutcome::Complete, None),
        ev(TopologyEventBody::CapacitySnapshot {
            data: CapacitySnapshot {
                strategy: "  Least-Loaded  ".to_owned(),
                pools: vec![PoolSnapshot {
                    pool: "codex-plus".to_owned(),
                    agent: "  Codex-CLI  ".to_owned(),
                    kind: "session".to_owned(),
                    remaining: "3".to_owned(),
                    confidence: "reported".to_owned(),
                    reset_at: Some("2026-08-17T10:00:00Z".to_owned()),
                }],
            },
        }),
        ev(TopologyEventBody::PoolExhausted {
            data: PoolExhausted {
                pool: "codex-plus".to_owned(),
                agent: "  Codex-CLI  ".to_owned(),
                reset_at: Some("2026-08-17T10:00:00Z".to_owned()),
                detail: "  rate limited  ".to_owned(),
            },
        }),
        ev(TopologyEventBody::DesignDefect {
            data: DesignDefect::discovered(
                QuestionId::from("q-design"),
                "  the contract is ambiguous  ".to_owned(),
                "  ask the designer  ".to_owned(),
            ),
        }),
        ev(TopologyEventBody::MergeVerificationCharged {
            data: MergeVerificationCharged {
                sequence: SequenceId(0),
                reviews: vec![review_pass("integration", ReviewPassOutcome::Passed)],
            },
        }),
        ev(TopologyEventBody::PlanAmended {
            data: PlanAmended {
                amendment: AmendmentId("amend-Ünicode".to_owned()),
                author: AmendmentAuthor::Human {
                    via: "  upstroke amend  ".to_owned(),
                },
                basis: "  the task named the wrong Ünicode module  ".to_owned(),
                ops: vec![AmendOp::EditSpec {
                    key: MID,
                    title: "  mid, amended  ".to_owned(),
                    body: "  the amended Ünicode body  ".to_owned(),
                    acceptance: vec!["  the amended check passes  ".to_owned()],
                    path_hints: vec!["src/amended".to_owned()],
                }],
            },
        }),
    ];
    assert_eq!(
        events.len(),
        TOPOLOGY_EVENT_KINDS.len(),
        "the table has to hold one of every kind"
    );
    for (event, kind) in events.iter().zip(TOPOLOGY_EVENT_KINDS) {
        assert_eq!(event.body.kind(), kind, "the table is in vocabulary order");
    }
    events
}

fn prefixes(paths: &[&str]) -> PathSet {
    PathSet::Prefixes {
        paths: paths.iter().copied().map(GitPath::from).collect(),
    }
}
