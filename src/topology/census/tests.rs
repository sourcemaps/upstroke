use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;
use std::time::Duration;

use super::*;
use crate::events::{
    AttemptRecord, BindingSummary, BudgetKind, ChainSummary, GateSummary, ReviewPassOutcome,
    ReviewRecord, RunOutcome,
};
use crate::gates::ShellKind;
use crate::ir::{
    Artifact, ArtifactId, Effort, Plan, PlanSource, QuestionId, QuestionKind, ResolvedEffortPolicy,
    Task, TaskId, TaskKind, Tier,
};
use crate::review::{PassBinding, ReviewPlan};
use crate::topology::events::{
    AttemptFinished4, AttemptNumber, AttemptSettlement, AttemptStarted4, BudgetExceeded4,
    CandidateLeaseEffect, CandidatePrepared, CandidateRef, CommitSha, DeferWaitElapsed4,
    GenerationCloseReason, GenerationClosed, GenerationId, GitRef, ImageIdentity, IncarnationId,
    InfrastructureKind, LeaseDisposition, LeaseGrant, MergeLeaseRelease, MergePrepared,
    MergeVerificationStarted, MergeVerificationUnavailable, MountSourceIdentity, MountSourceKind,
    PreparedDisposition, RecordedMount, RunStarted4, RungBinding, RunnerContract, RunnerKind,
    RunnerPolicy, SequenceId, SettlementTransition, TaskCandidateCreated, TaskDispatched,
    TaskMerged, TopologyEvent, TopologyEventBody, TopologyLimits, UnavailableCause,
    UnavailableOutcome, VerificationBasis, VerificationRecord, VerificationSource,
    VerificationVerdict,
};
use crate::topology::fold::{
    AmendmentRefusal, FoldError, FrozenInputs, GenerationClass, PreparedCandidate, TaskState,
    TopologyFold, TransactionClass,
};
use crate::topology::paths::{GitPath, PathGrammar, PathPolicy, PathPolicyVersion, PathSet};
use crate::topology::registry::{TaskKey, TaskRegistry};
use crate::topology::schema::TOPOLOGY_SCHEMA;

#[cfg(test)]
mod amendments;
#[cfg(test)]
mod exploration;
#[cfg(test)]
mod invariants;
#[cfg(test)]
mod mutations;

const RUN_ID: &str = "01CENSUS000000000000000009";

const ALEPH: TaskKey = TaskKey(0);

const BET: TaskKey = TaskKey(1);

const GIMEL: TaskKey = TaskKey(2);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum PlanShape {
    Chain,
    FanOut,
    Join,
}

impl PlanShape {
    const ALL: [PlanShape; 3] = [Self::Chain, Self::FanOut, Self::Join];

    fn deps(self) -> [&'static [&'static str]; 3] {
        match self {
            Self::Chain => [&[], &["aleph"], &["bet"]],
            Self::FanOut => [&[], &["aleph"], &["aleph"]],
            Self::Join => [&[], &[], &["aleph", "bet"]],
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Chain => "chain",
            Self::FanOut => "fan-out",
            Self::Join => "join",
        }
    }
}

const MAIN_SHAPE: PlanShape = PlanShape::FanOut;

fn sha(label: &str) -> CommitSha {
    let mut value = format!("{label:-<40}");
    value.truncate(40);
    CommitSha(value)
}

fn git_ref(name: &str) -> GitRef {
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

fn chain(task: &str) -> ChainSummary {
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

fn inputs_for(shape: PlanShape) -> FrozenInputs {
    FrozenInputs {
        plan: plan_for(shape),
        normalized_plan_digest: NORMALIZED_DIGEST.to_owned(),
    }
}

fn probed_agents() -> Vec<String> {
    vec![
        "  Codex-CLI  ".to_owned(),
        "aleph-Mid-agent".to_owned(),
        "bet-Small-agent".to_owned(),
        "aleph-Frontier-agent".to_owned(),
        "gimel-Small-agent".to_owned(),
        "gimel-Mid-agent".to_owned(),
    ]
}

fn run_started_unauthenticated() -> RunStarted4 {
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

fn run_started() -> RunStarted4 {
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

fn ev(body: TopologyEventBody) -> TopologyEvent {
    TopologyEvent {
        ts: "2026-08-17T19:04:11Z".to_owned(),
        body,
    }
}

fn started() -> TopologyFold {
    started_for(MAIN_SHAPE)
}

fn started_for(shape: PlanShape) -> TopologyFold {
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

fn region(key: TaskKey) -> PathSet {
    PathSet::Prefixes {
        paths: vec![GitPath::from(match key {
            ALEPH => "src/aleph",
            BET => "src/bet",
            GIMEL => "src/gimel",
            _ => "src/aleph",
        })],
    }
}

fn region_of(fold: &TopologyFold, key: TaskKey) -> PathSet {
    let root = fold
        .registry()
        .and_then(|registry| registry.get(key))
        .and_then(|entry| entry.lineage)
        .map_or(key, |lineage| lineage.root);
    region(root)
}

fn overlap_region() -> PathSet {
    PathSet::Prefixes {
        paths: vec![GitPath::from("src/aleph"), GitPath::from("src/bet")],
    }
}

fn label(key: TaskKey) -> &'static str {
    match key {
        ALEPH => "aleph",
        BET => "bet",
        GIMEL => "gimel",
        TaskKey(3) => "r3",
        TaskKey(4) => "r4",
        _ => "r5",
    }
}

fn binding(fold: &TopologyFold, key: TaskKey, rung: usize) -> RungBinding {
    binding_of(fold, key, rung).expect("the task's ladder has this rung")
}

fn binding_of(fold: &TopologyFold, key: TaskKey, rung: usize) -> Option<RungBinding> {
    let registry = fold.registry().expect("started");
    let entry = registry.get(key).expect("a registered task");
    let frozen = entry.ladder.rungs.get(rung)?;
    Some(RungBinding::from_frozen(
        frozen,
        entry.ladder.effort.implementation_for(frozen.tier),
    ))
}

fn attempt_record(attempt: u32) -> AttemptRecord {
    AttemptRecord {
        attempt,
        tier: "mid".to_owned(),
        model: "aleph-Mid-model".to_owned(),
        pool: None,
        resumed: false,
        duration: Duration::from_millis(4_321),
        cost_usd: Some(0.75),
        reviews: vec![ReviewRecord {
            pass: "review".to_owned(),
            agent: "claude-code".to_owned(),
            model: "claude-opus-5".to_owned(),
            adapter: Some("claude-code".to_owned()),
            preflight_cli_version: None,
            effort: None,
            pool: None,
            cost_usd: None,
            outcome: ReviewPassOutcome::Passed,
        }],
        session_id: None,
        usage: None,
        failure: None,
    }
}

fn dispatch(key: TaskKey, generation: u32) -> TopologyEvent {
    dispatch_over(key, generation, region(key))
}

fn dispatch_over(key: TaskKey, generation: u32, paths: PathSet) -> TopologyEvent {
    dispatch_at(key, generation, paths, sha("base"))
}

fn dispatch_at(key: TaskKey, generation: u32, paths: PathSet, base: CommitSha) -> TopologyEvent {
    ev(TopologyEventBody::TaskDispatched {
        data: TaskDispatched {
            key,
            generation: GenerationId(generation),
            base_sha: base,
            worktree_path: format!("/tmp/census/{}", label(key)),
            lease: LeaseGrant::Predicted { paths },
            source_candidate: None,
        },
    })
}

fn attempt_started(
    fold: &TopologyFold,
    key: TaskKey,
    generation: u32,
    attempt: u32,
) -> TopologyEvent {
    ev(TopologyEventBody::AttemptStarted {
        data: AttemptStarted4 {
            key,
            generation: GenerationId(generation),
            attempt: AttemptNumber(attempt),
            rung: 0,
            binding: binding(fold, key, 0),
            pool: None,
            resume_session: None,
            materialization_observed: is_repair(fold, key)
                .then_some(crate::topology::events::Materialization::Clean),
        },
    })
}

fn is_repair(fold: &TopologyFold, key: TaskKey) -> bool {
    fold.registry()
        .and_then(|registry| registry.get(key))
        .is_some_and(|entry| entry.lineage.is_some())
}

fn settle(
    key: TaskKey,
    generation: u32,
    attempt: u32,
    transition: SettlementTransition,
    lease: LeaseDisposition,
) -> TopologyEvent {
    ev(TopologyEventBody::AttemptFinished {
        data: Box::new(AttemptFinished4 {
            key,
            generation: GenerationId(generation),
            attempt: AttemptNumber(attempt),
            record: Box::new({
                let mut record = attempt_record(attempt);
                record.failure = Some(crate::events::FailureRecord {
                    kind: crate::ladder::FailureKind::GateFailed,
                    origin: crate::ladder::FailureOrigin::Worker,
                    reason: "the fixture's judged failure".to_owned(),
                    detail: None,
                });
                record
            }),
            settlement: AttemptSettlement::Closed { transition, lease },
        }),
    })
}

fn candidate_of(key: TaskKey, generation: u32) -> CandidateRef {
    CandidateRef {
        key,
        generation: GenerationId(generation),
        commit_sha: sha(&format!("commit-{}-{generation}", label(key))),
        candidate_ref: git_ref(&format!("candidates/{}/{generation}", label(key))),
    }
}

fn candidate_prepared(key: TaskKey, generation: u32, attempt: u32) -> TopologyEvent {
    candidate_prepared_over(key, generation, attempt, region(key))
}

fn candidate_prepared_over(
    key: TaskKey,
    generation: u32,
    attempt: u32,
    paths: PathSet,
) -> TopologyEvent {
    candidate_prepared_at(
        key,
        generation,
        attempt,
        paths,
        sha("base"),
        candidate_of(key, generation).commit_sha,
    )
}

fn candidate_prepared_for(
    fold: &TopologyFold,
    key: TaskKey,
    generation: u32,
    attempt: u32,
) -> TopologyEvent {
    let paths = region_of(fold, key);
    let root = fold
        .registry()
        .and_then(|registry| registry.get(key))
        .and_then(|entry| entry.lineage)
        .map(|lineage| lineage.root);
    let mut event = candidate_prepared_at(
        key,
        generation,
        attempt,
        paths.clone(),
        sha("base"),
        candidate_of(key, generation).commit_sha,
    );
    if let (Some(root), TopologyEventBody::CandidatePrepared { data }) = (root, &mut event.body) {
        data.lease_effect = CandidateLeaseEffect::WidensLineage { root, paths };
    }
    event
}

fn candidate_prepared_at(
    key: TaskKey,
    generation: u32,
    attempt: u32,
    paths: PathSet,
    base: CommitSha,
    commit: CommitSha,
) -> TopologyEvent {
    ev(TopologyEventBody::CandidatePrepared {
        data: Box::new(CandidatePrepared {
            key,
            generation: GenerationId(generation),
            attempt: Box::new(attempt_record(attempt)),
            base_sha: base.clone(),
            parent_sha: base,
            tree_sha: sha(&format!("tree-{}", label(key))),
            commit_sha: commit,
            message: format!("{}: census candidate", label(key)),
            prepared_ref: git_ref(&format!("prepared-candidate/{}", label(key))),
            candidate_ref: candidate_of(key, generation).candidate_ref,
            actual_paths: paths.clone(),
            lease_effect: CandidateLeaseEffect::ReplacesPredicted { paths },
        }),
    })
}

fn candidate_at(key: TaskKey, generation: u32, commit: CommitSha) -> CandidateRef {
    CandidateRef {
        commit_sha: commit,
        ..candidate_of(key, generation)
    }
}

fn candidate_created(key: TaskKey, generation: u32) -> TopologyEvent {
    candidate_created_of(candidate_of(key, generation))
}

fn candidate_created_of(candidate: CandidateRef) -> TopologyEvent {
    ev(TopologyEventBody::TaskCandidateCreated {
        data: TaskCandidateCreated { candidate },
    })
}

fn satisfies_for(fold: &TopologyFold, key: TaskKey) -> Vec<TaskKey> {
    fold.satisfies_closure(key).unwrap_or_else(|| vec![key])
}

fn lease_release_for(fold: &TopologyFold, key: TaskKey, generation: u32) -> MergeLeaseRelease {
    match fold
        .registry()
        .and_then(|registry| registry.get(key))
        .and_then(|entry| entry.lineage)
    {
        Some(lineage) => MergeLeaseRelease::Lineage { root: lineage.root },
        None => MergeLeaseRelease::Candidate {
            key,
            generation: GenerationId(generation),
        },
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "`merge_prepared_for`'s fields with the candidate named by key and generation, \
              and the fold its closure is read from"
)]
fn merge_prepared(
    fold: &TopologyFold,
    sequence: u32,
    key: TaskKey,
    generation: u32,
    disposition: PreparedDisposition,
    expected_head: CommitSha,
    proposed_sha: CommitSha,
    prepared_ref: Option<GitRef>,
    source: VerificationSource,
) -> TopologyEvent {
    merge_prepared_for(
        sequence,
        candidate_of(key, generation),
        disposition,
        expected_head,
        proposed_sha,
        prepared_ref,
        source,
        satisfies_for(fold, key),
    )
}

#[expect(
    clippy::too_many_arguments,
    reason = "each parameter is a field of `MergePrepared` some offer chooses; a struct of \
              them would restate the event"
)]
fn merge_prepared_for(
    sequence: u32,
    candidate: CandidateRef,
    disposition: PreparedDisposition,
    expected_head: CommitSha,
    proposed_sha: CommitSha,
    prepared_ref: Option<GitRef>,
    source: VerificationSource,
    satisfies: Vec<TaskKey>,
) -> TopologyEvent {
    let CandidateRef {
        key,
        generation,
        commit_sha,
        candidate_ref,
    } = candidate;
    ev(TopologyEventBody::MergePrepared {
        data: Box::new(MergePrepared {
            sequence: SequenceId(sequence),
            disposition,
            expected_head,
            proposed_sha,
            key,
            generation,
            candidate_sha: commit_sha,
            candidate_ref,
            prepared_ref,
            verification_source: source.clone(),
            verification: match &source {
                VerificationSource::CandidatePrepared { .. } => None,
                VerificationSource::Verification { .. } => Some(VerificationRecord {
                    verdict: VerificationVerdict::Passed,
                    gates_passed: true,
                    reviews: vec![crate::events::ReviewRecord {
                        pass: "primary".to_owned(),
                        agent: "aleph-Mid-agent".to_owned(),
                        model: "aleph-Mid-model".to_owned(),
                        adapter: None,
                        preflight_cli_version: None,
                        effort: None,
                        pool: None,
                        cost_usd: Some(0.1),
                        outcome: crate::events::ReviewPassOutcome::Passed,
                    }],
                    detail: "census verification".to_owned(),
                }),
            },
            satisfies,
        }),
    })
}

fn task_merged(fold: &TopologyFold, sequence: u32, key: TaskKey, generation: u32) -> TopologyEvent {
    let (merged_sha, satisfies) = match fold.transaction().map(|open| &open.class) {
        Some(TransactionClass::Prepared {
            proposed_sha,
            satisfies,
            ..
        }) => (proposed_sha.clone(), satisfies.clone()),
        _ => (candidate_of(key, generation).commit_sha, vec![key]),
    };
    ev(TopologyEventBody::TaskMerged {
        data: TaskMerged {
            sequence: SequenceId(sequence),
            merged_sha,
            satisfies,
            lease_release: lease_release_for(fold, key, generation),
        },
    })
}

fn run_finished(fold: &TopologyFold, outcome: RunOutcome) -> TopologyEvent {
    ev(TopologyEventBody::RunFinished {
        data: crate::topology::events::RunFinished4 {
            outcome,
            halted_at: fold.halted_at(),
            merged: 0,
            parked: 0,
        },
    })
}

fn rejection_of(
    fold: &TopologyFold,
    key: TaskKey,
    generation: u32,
    sequence: u32,
    code_rejected: bool,
) -> Option<TopologyEvent> {
    let disposition = if code_rejected {
        crate::topology::events::RejectionDisposition::CodeRejected {
            verification: VerificationRecord {
                verdict: VerificationVerdict::Rejected,
                gates_passed: true,
                reviews: Vec::new(),
                detail: "census code rejection".to_owned(),
            },
        }
    } else {
        crate::topology::events::RejectionDisposition::Conflict {
            paths: region_of(fold, key),
        }
    };
    let rejected = crate::engine::topology::repair::merge_rejected(
        fold,
        &CensusIds,
        &candidate_of(key, generation),
        sha("moved-head"),
        SequenceId(sequence),
        disposition,
        region_of(fold, key),
    )
    .ok()?;
    Some(ev(TopologyEventBody::MergeRejected {
        data: Box::new(rejected),
    }))
}

fn raised_question(key: TaskKey) -> TopologyEvent {
    ev(TopologyEventBody::QuestionRaised {
        data: crate::topology::events::QuestionRaised4 {
            question: crate::topology::events::FrozenQuestion {
                id: QuestionId::from(format!("q-raised-{}", label(key)).as_str()),
                key,
                kind: QuestionKind::Clarify,
                context: "  a question the task raised  ".to_owned(),
                options: vec!["go on".to_owned(), "stop".to_owned()],
            },
        },
    })
}

fn answer(
    key: TaskKey,
    question: &QuestionId,
    answer: crate::topology::events::Answer4,
) -> TopologyEvent {
    ev(TopologyEventBody::QuestionAnswered {
        data: crate::topology::events::QuestionAnswered4 {
            key,
            question: question.clone(),
            answer,
            via: "census".to_owned(),
            text: None,
        },
    })
}

fn run_resumed(runner: RunnerPolicy) -> TopologyEvent {
    ev(TopologyEventBody::RunResumed {
        data: Box::new(crate::topology::events::RunResumed4 {
            incarnation: IncarnationId("01J8ZQKB2M7NC5PQR0TVWXYZ99".to_owned()),
            runner,
            probed_agents: probed_agents(),
            upstroke_version: "0.2.0-census".to_owned(),
        }),
    })
}

fn classes(fold: &TopologyFold) -> Vec<Candidate> {
    let bounds = CensusBounds::default();
    let mut out = Vec::new();
    let sequence = fold.transaction().map_or_else(
        || fold.next_sequence().map_or(0, |next| next.0),
        |transaction| transaction.sequence.0,
    );
    let open_questions = fold.open_questions().map_or(0, BTreeMap::len);
    let may_ask = open_questions < usize::try_from(bounds.questions).unwrap_or(usize::MAX);
    let may_integrate = fold.transaction().is_some() || sequence < bounds.sequences;
    let epoch = fold.epoch().map_or(0, |epoch| epoch.0);
    let entries: Vec<crate::topology::registry::TaskEntry> = fold
        .registry()
        .map(|registry| registry.entries().to_vec())
        .unwrap_or_default();
    let repairs = entries
        .iter()
        .filter(|entry| entry.origin == crate::topology::registry::Origin::MergeRepair)
        .count();
    let may_repair = repairs < usize::try_from(bounds.repairs).unwrap_or(usize::MAX);

    out.push(Candidate::new("run_started", run_started_event()));

    for entry in &entries {
        let key = entry.key;
        let name = label(key);
        let has_rungs = binding_of(fold, key, 0).is_some();
        let released = if entry.lineage.is_some() {
            LeaseDisposition::LineageHeld
        } else {
            LeaseDisposition::PredictedReleased
        };
        let retained = if entry.lineage.is_some() {
            LeaseDisposition::LineageHeld
        } else {
            LeaseDisposition::PredictedRetained
        };
        for generation in 0..bounds.generations_per_task {
            let dispatchable = fold.ready(key) && fold.pipeline_reservable();
            let dispatch_event = match entry.lineage {
                Some(lineage) => ev(TopologyEventBody::TaskDispatched {
                    data: TaskDispatched {
                        key,
                        generation: GenerationId(generation),
                        base_sha: sha("base"),
                        worktree_path: format!("/tmp/census/{name}"),
                        lease: LeaseGrant::InheritedLineage { root: lineage.root },
                        source_candidate: Some(candidate_of(lineage.parent, 0)),
                    },
                }),
                None => dispatch(key, generation),
            };
            if dispatchable {
                out.push(Candidate::new(
                    format!("task_dispatched/{name}/g{generation}"),
                    dispatch_event,
                ));
            }
            for attempt in 1..=bounds.attempts_per_generation {
                if !has_rungs {
                    break;
                }
                out.push(Candidate::new(
                    format!("attempt_started/{name}/g{generation}/a{attempt}"),
                    attempt_started(fold, key, generation, attempt),
                ));
                out.push(Candidate::new(
                    format!("attempt_started/resumed/{name}/g{generation}/a{attempt}"),
                    resumed_attempt(fold, key, generation, attempt),
                ));
                let mut settlements = vec![
                    ("succeeded", SettlementTransition::Succeeded, retained),
                    ("retry", SettlementTransition::Retry, released),
                    (
                        "failed",
                        SettlementTransition::Failed {
                            halts_run: false,
                            reason: "census failure".to_owned(),
                        },
                        released,
                    ),
                    (
                        "halting",
                        SettlementTransition::Failed {
                            halts_run: true,
                            reason: "census halting failure".to_owned(),
                        },
                        released,
                    ),
                    (
                        "deferred",
                        SettlementTransition::Deferred {
                            defers: fold.task(key).map_or(1, |task| task.defers + 1),
                            reason: "census outage".to_owned(),
                        },
                        released,
                    ),
                ];
                if may_ask {
                    settlements.push((
                        "parked",
                        SettlementTransition::Parked {
                            question: crate::topology::events::FrozenQuestion {
                                id: QuestionId::from(format!("q-{name}-{generation}").as_str()),
                                key,
                                kind: QuestionKind::Unblock,
                                context: "  a question only a person settles  ".to_owned(),
                                options: vec!["yes".to_owned(), "no".to_owned()],
                            },
                        },
                        released,
                    ));
                }
                for (tag, transition, lease) in settlements {
                    out.push(Candidate::new(
                        format!("attempt_finished/{tag}/{name}/g{generation}/a{attempt}"),
                        settle(key, generation, attempt, transition, lease),
                    ));
                }
                out.push(Candidate::new(
                    format!("attempt_finished/retained/{name}/g{generation}/a{attempt}"),
                    retained_settlement(key, generation, attempt),
                ));
                out.push(Candidate::new(
                    format!("attempt_interrupted/{name}/g{generation}/a{attempt}"),
                    ev(TopologyEventBody::AttemptInterrupted {
                        data: crate::topology::events::AttemptInterrupted4 {
                            key,
                            generation: GenerationId(generation),
                            attempt: AttemptNumber(attempt),
                            lease: released,
                            detail: "the census killed the worker".to_owned(),
                        },
                    }),
                ));
                out.push(Candidate::new(
                    format!("candidate_prepared/{name}/g{generation}/a{attempt}"),
                    candidate_prepared_for(fold, key, generation, attempt),
                ));
            }
            out.push(Candidate::new(
                format!("task_candidate_created/{name}/g{generation}"),
                candidate_created(key, generation),
            ));
            let class = fold.task(key).and_then(|task| {
                task.generations
                    .iter()
                    .find(|held| held.id.0 == generation)
                    .map(|held| held.class.clone())
            });
            let mut reasons = Vec::new();
            if let Ok(outcome) = crate::engine::topology::closure::ending_outcome(fold) {
                reasons.push(("run-ending", GenerationCloseReason::RunEnding { outcome }));
            }
            if matches!(class, Some(GenerationClass::OpenNoAttempt)) {
                reasons.push(("worktree-missing", GenerationCloseReason::WorktreeMissing));
            }
            if matches!(class, Some(GenerationClass::RetainedIdle { .. })) {
                reasons.push((
                    "discards-retained-session",
                    GenerationCloseReason::ResumeDiscardsRetainedSession,
                ));
            }
            for (tag, reason) in reasons {
                out.push(Candidate::new(
                    format!("generation_closed/{tag}/{name}/g{generation}"),
                    ev(TopologyEventBody::GenerationClosed {
                        data: GenerationClosed {
                            key,
                            generation: GenerationId(generation),
                            reason,
                            lease: released,
                        },
                    }),
                ));
            }

            let candidate = candidate_of(key, generation);
            let source = VerificationSource::CandidatePrepared {
                key,
                generation: GenerationId(generation),
            };
            if !may_integrate {
                continue;
            }
            out.push(Candidate::new(
                format!("merge_prepared/fast/match/{name}/g{generation}"),
                merge_prepared(
                    fold,
                    sequence,
                    key,
                    generation,
                    PreparedDisposition::Fast,
                    sha("base"),
                    candidate.commit_sha.clone(),
                    None,
                    source.clone(),
                ),
            ));
            out.push(Candidate::new(
                format!("merge_prepared/fast/moved-head/{name}/g{generation}"),
                merge_prepared(
                    fold,
                    sequence,
                    key,
                    generation,
                    PreparedDisposition::Fast,
                    sha("moved-head"),
                    candidate.commit_sha.clone(),
                    None,
                    source.clone(),
                ),
            ));
            out.push(Candidate::new(
                format!("merge_prepared/fast/other-proposed/{name}/g{generation}"),
                merge_prepared(
                    fold,
                    sequence,
                    key,
                    generation,
                    PreparedDisposition::Fast,
                    sha("base"),
                    sha("not-the-candidate"),
                    None,
                    source.clone(),
                ),
            ));
            out.push(Candidate::new(
                format!("merge_prepared/fast/with-pin/{name}/g{generation}"),
                merge_prepared(
                    fold,
                    sequence,
                    key,
                    generation,
                    PreparedDisposition::Fast,
                    sha("base"),
                    candidate.commit_sha.clone(),
                    Some(git_ref(&format!("prepared/{sequence}"))),
                    source.clone(),
                ),
            ));
            out.push(Candidate::new(
                format!("merge_prepared/fast/with-verification/{name}/g{generation}"),
                ev(TopologyEventBody::MergePrepared {
                    data: Box::new(MergePrepared {
                        sequence: SequenceId(sequence),
                        disposition: PreparedDisposition::Fast,
                        expected_head: sha("base"),
                        proposed_sha: candidate.commit_sha.clone(),
                        key,
                        generation: GenerationId(generation),
                        candidate_sha: candidate.commit_sha.clone(),
                        candidate_ref: candidate.candidate_ref.clone(),
                        prepared_ref: None,
                        verification_source: source.clone(),
                        verification: Some(VerificationRecord {
                            verdict: VerificationVerdict::Passed,
                            gates_passed: true,
                            reviews: vec![crate::events::ReviewRecord {
                                pass: "primary".to_owned(),
                                agent: "aleph-Mid-agent".to_owned(),
                                model: "aleph-Mid-model".to_owned(),
                                adapter: None,
                                preflight_cli_version: None,
                                effort: None,
                                pool: None,
                                cost_usd: Some(0.1),
                                outcome: crate::events::ReviewPassOutcome::Passed,
                            }],
                            detail: "census verification".to_owned(),
                        }),
                        satisfies: satisfies_for(fold, key),
                    }),
                }),
            ));
            if entry.lineage.is_some() {
                out.push(Candidate::new(
                    format!("merge_prepared/fast/self-satisfies/{name}/g{generation}"),
                    merge_prepared_for(
                        sequence,
                        candidate.clone(),
                        PreparedDisposition::Fast,
                        sha("base"),
                        candidate.commit_sha.clone(),
                        None,
                        source.clone(),
                        vec![key],
                    ),
                ));
            }
            out.push(Candidate::new(
                format!("merge_verification_started/stale/{name}/g{generation}"),
                ev(TopologyEventBody::MergeVerificationStarted {
                    data: MergeVerificationStarted {
                        sequence: SequenceId(sequence),
                        candidate: candidate.clone(),
                        basis: VerificationBasis::StaleClean {
                            prepared_ref: git_ref(&format!("prepared/{sequence}")),
                        },
                        expected_head: sha("moved-head"),
                        proposed_sha: sha(&format!("proposal-{name}")),
                    },
                }),
            ));
            out.push(Candidate::new(
                format!("merge_verification_started/present/{name}/g{generation}"),
                ev(TopologyEventBody::MergeVerificationStarted {
                    data: MergeVerificationStarted {
                        sequence: SequenceId(sequence),
                        candidate: candidate.clone(),
                        basis: VerificationBasis::AlreadyPresent,
                        expected_head: candidate.commit_sha.clone(),
                        proposed_sha: candidate.commit_sha.clone(),
                    },
                }),
            ));
            let verified = VerificationSource::Verification {
                sequence: SequenceId(sequence),
            };
            out.push(Candidate::new(
                format!("merge_prepared/stale_clean/match/{name}/g{generation}"),
                merge_prepared(
                    fold,
                    sequence,
                    key,
                    generation,
                    PreparedDisposition::StaleClean,
                    sha("moved-head"),
                    sha(&format!("proposal-{name}")),
                    Some(git_ref(&format!("prepared/{sequence}"))),
                    verified.clone(),
                ),
            ));
            out.push(Candidate::new(
                format!("merge_prepared/stale_clean/mismatch/{name}/g{generation}"),
                merge_prepared(
                    fold,
                    sequence,
                    key,
                    generation,
                    PreparedDisposition::StaleClean,
                    sha("moved-head"),
                    sha("not-the-pinned-proposal"),
                    Some(git_ref(&format!("prepared/{sequence}"))),
                    verified.clone(),
                ),
            ));
            out.push(Candidate::new(
                format!("merge_prepared/already_present/match/{name}/g{generation}"),
                merge_prepared(
                    fold,
                    sequence,
                    key,
                    generation,
                    PreparedDisposition::AlreadyPresent,
                    candidate.commit_sha.clone(),
                    candidate.commit_sha.clone(),
                    None,
                    verified.clone(),
                ),
            ));
            out.push(Candidate::new(
                format!("merge_prepared/already_present/mismatch/{name}/g{generation}"),
                merge_prepared(
                    fold,
                    sequence,
                    key,
                    generation,
                    PreparedDisposition::AlreadyPresent,
                    candidate.commit_sha.clone(),
                    sha("not-the-head"),
                    None,
                    verified.clone(),
                ),
            ));
            out.push(Candidate::new(
                format!("task_merged/{name}/g{generation}"),
                task_merged(fold, sequence, key, generation),
            ));
            let rejectable = match fold.transaction() {
                None => fold.task_state(key) == Some(TaskState::AwaitingMerge),
                Some(transaction) => {
                    transaction.candidate.key == key
                        && transaction.candidate.generation.0 == generation
                }
            };
            for (tag, code_rejected) in [("conflict", false), ("code-rejected", true)] {
                if !may_repair || !rejectable {
                    break;
                }
                if let Some(rejection) =
                    rejection_of(fold, key, generation, sequence, code_rejected)
                {
                    out.push(Candidate::new(
                        format!("merge_rejected/{tag}/{name}/g{generation}"),
                        rejection,
                    ));
                }
            }
            let spawnable = may_repair
                && generation == 0
                && repairs == 0
                && fold.transaction().is_none()
                && fold.task_state(key) == Some(TaskState::Merged)
                && entries.iter().all(|other| {
                    other.key == key
                        || fold
                            .task(other.key)
                            .is_some_and(|task| task.generations.is_empty())
                });
            if spawnable {
                if let Some(TopologyEvent {
                    body: TopologyEventBody::MergeRejected { data },
                    ..
                }) = rejection_of(fold, key, generation, sequence, true)
                {
                    out.push(Candidate::new(
                        format!("task_spawned/{name}/g{generation}"),
                        ev(TopologyEventBody::TaskSpawned {
                            data: Box::new(crate::topology::events::TaskSpawned {
                                spawn: data.repair.clone(),
                            }),
                        }),
                    ));
                }
            }
        }
        let awaiting =
            fold.task_state(key) == Some(TaskState::AwaitingMerge) && fold.transaction().is_none();
        if may_ask && key == ALEPH && awaiting {
            out.push(Candidate::new(
                format!("question_raised/{name}"),
                raised_question(key),
            ));
        }
    }

    for defers in 1..=bounds.defers {
        out.push(Candidate::new(
            format!("merge_verification_unavailable/deferred/d{defers}"),
            verification_deferred_by_outage(sequence, defers),
        ));
    }
    if may_ask {
        out.push(Candidate::new(
            "merge_verification_unavailable/parked",
            verification_parked(sequence, ALEPH, "q-verification-park"),
        ));
    }
    out.push(Candidate::new(
        "merge_verification_interrupted",
        ev(TopologyEventBody::MergeVerificationInterrupted {
            data: crate::topology::events::MergeVerificationInterrupted {
                sequence: SequenceId(sequence),
                detail: "the census killed the verifier".to_owned(),
            },
        }),
    ));
    out.push(Candidate::new(
        "merge_verification_charged/one-pass",
        verification_charged(sequence, 1),
    ));
    out.push(Candidate::new(
        "merge_verification_charged/no-pass",
        verification_charged(sequence, 0),
    ));
    if fold.transaction().is_none() {
        if let Some(latest) = sequence.checked_sub(1) {
            out.push(Candidate::new(
                "merge_verification_charged/latest",
                verification_charged(latest, 1),
            ));
        }
    }
    if let Some(questions) = fold.open_questions() {
        for (id, open) in questions {
            let key = open.question.key;
            out.push(Candidate::new(
                format!("question_answered/answered/{id}"),
                answer(
                    key,
                    id,
                    crate::topology::events::Answer4::Answered {
                        option_index: 0,
                        binding_override: None,
                    },
                ),
            ));
            for halts in [false, true] {
                out.push(Candidate::new(
                    format!("question_answered/declined/halts-{halts}/{id}"),
                    answer(
                        key,
                        id,
                        crate::topology::events::Answer4::Declined {
                            decline_halts_run: halts,
                        },
                    ),
                ));
            }
        }
    }

    out.push(Candidate::new(
        "defer_wait_elapsed",
        ev(TopologyEventBody::DeferWaitElapsed {
            data: DeferWaitElapsed4 {
                waited_ms: 30_000,
                round: 1,
            },
        }),
    ));
    if fold.finished().is_none() {
        out.push(Candidate::new(
            "budget_exceeded",
            ev(TopologyEventBody::BudgetExceeded {
                data: BudgetExceeded4 {
                    epoch: fold.epoch().unwrap_or(crate::topology::events::Epoch(0)),
                    budget: BudgetKind::Run,
                    limit_usd: 12.5,
                    spent_usd: 12.75,
                    key: Some(ALEPH),
                },
            }),
        ));
    }
    for outcome in [
        RunOutcome::Complete,
        RunOutcome::Parked,
        RunOutcome::Halted,
        RunOutcome::BudgetExceeded,
    ] {
        out.push(Candidate::new(
            format!("run_finished/{outcome:?}"),
            run_finished(fold, outcome),
        ));
    }
    let resumes_here = matches!(
        fold.finished(),
        Some(RunOutcome::Parked | RunOutcome::BudgetExceeded)
    ) || entries.iter().any(|entry| {
        fold.task(entry.key).is_some_and(|task| {
            task.generations
                .iter()
                .any(|generation| matches!(generation.class, GenerationClass::RetainedIdle { .. }))
        })
    });
    if epoch < bounds.resumes && resumes_here {
        out.push(Candidate::new(
            "run_resumed/identical",
            run_resumed(run_started_unauthenticated().runner),
        ));
    }
    let mut moved = run_started_unauthenticated().runner;
    moved.kind = RunnerKind::Host;
    out.push(Candidate::new(
        "run_resumed/moved-runner",
        run_resumed(moved),
    ));
    out.push(Candidate::new(
        "capacity_snapshot",
        ev(TopologyEventBody::CapacitySnapshot {
            data: crate::events::CapacitySnapshot {
                strategy: "census".to_owned(),
                pools: Vec::new(),
            },
        }),
    ));
    out.push(Candidate::new(
        "pool_exhausted",
        ev(TopologyEventBody::PoolExhausted {
            data: crate::events::PoolExhausted {
                pool: "census-pool".to_owned(),
                agent: "aleph-Mid-agent".to_owned(),
                reset_at: None,
                detail: "the census pool is exhausted".to_owned(),
            },
        }),
    ));
    out.push(Candidate::new(
        "design_defect",
        ev(TopologyEventBody::DesignDefect {
            data: crate::events::DesignDefect::discovered(
                QuestionId::from("q-census-defect"),
                "a census defect".to_owned(),
                "noted".to_owned(),
            ),
        }),
    ));
    out.push(Candidate::new(
        "plan_amended/unregistered-key",
        plan_amended(
            REFUSED_AMENDMENT,
            vec![crate::topology::events::AmendOp::EditSpec {
                key: TaskKey(99),
                title: "  an unregistered task's title  ".to_owned(),
                body: "an unregistered task's body".to_owned(),
                acceptance: vec!["an unregistered task holds".to_owned()],
                path_hints: vec!["src/unregistered/".to_owned()],
            }],
        ),
    ));
    out.push(Candidate::new(
        "plan_amended/no-ops",
        plan_amended(REFUSED_AMENDMENT, Vec::new()),
    ));
    out
}

fn run_started_event() -> TopologyEvent {
    run_started_event_for(MAIN_SHAPE)
}

fn run_started_event_for(shape: PlanShape) -> TopologyEvent {
    ev(TopologyEventBody::RunStarted {
        data: Box::new(run_started_for(shape)),
    })
}

fn integration_path_classes(fold: &TopologyFold) -> Vec<Candidate> {
    classes(fold)
        .into_iter()
        .filter(|candidate| {
            [
                "task_dispatched/",
                "attempt_started/",
                "candidate_prepared/",
                "task_candidate_created/",
                "merge_prepared/fast/match/",
                "merge_prepared/fast/self-satisfies/",
                "task_merged/",
                "merge_rejected/conflict/",
                "run_finished/",
            ]
            .iter()
            .any(|prefix| candidate.label.starts_with(prefix))
                && !candidate.label.starts_with("attempt_started/resumed/")
        })
        .chain(amended_body_offer(fold))
        .collect()
}

const REFUSED_AMENDMENT: &str = "census-amendment-refused";

const BODY_AMENDMENT: &str = "census-amendment-body";

const AMENDED_BODY: &str = "  the census's amended body, Ünicode  ";

fn plan_amended(amendment: &str, ops: Vec<crate::topology::events::AmendOp>) -> TopologyEvent {
    ev(TopologyEventBody::PlanAmended {
        data: crate::topology::events::PlanAmended {
            amendment: crate::topology::events::AmendmentId(amendment.to_owned()),
            author: crate::topology::events::AmendmentAuthor::Human {
                via: "census".to_owned(),
            },
            basis: "the census amends a task's text".to_owned(),
            ops,
        },
    })
}

fn amended_body_offer(fold: &TopologyFold) -> Option<Candidate> {
    let offers: Vec<Candidate> = fold
        .registry()
        .map(|registry| registry.entries().to_vec())
        .unwrap_or_default()
        .into_iter()
        .map(|entry| {
            Candidate::new(
                format!("plan_amended/edit-body/{}", label(entry.key)),
                plan_amended(
                    BODY_AMENDMENT,
                    vec![crate::topology::events::AmendOp::EditSpec {
                        key: entry.key,
                        title: entry.spec.title,
                        body: AMENDED_BODY.to_owned(),
                        acceptance: entry.spec.acceptance,
                        path_hints: entry.spec.path_hints,
                    }],
                ),
            )
        })
        .collect();
    let lowest = offers.first().cloned();
    offers
        .into_iter()
        .find(|offer| fold.plan_transition(&offer.event).is_ok())
        .or(lowest)
}

fn apply_seed_event(fold: &mut TopologyFold, trace: &mut Vec<TopologyEvent>, event: TopologyEvent) {
    let delta = fold
        .plan_transition(&event)
        .unwrap_or_else(|error| panic!("the seed applies: {error}"));
    fold.apply_delta(delta);
    trace.push(event);
}

fn carry_to_queued_candidate(
    fold: &mut TopologyFold,
    trace: &mut Vec<TopologyEvent>,
    key: TaskKey,
) {
    for event in [
        dispatch(key, 0),
        attempt_started(fold, key, 0, 1),
        candidate_prepared(key, 0, 1),
        candidate_created(key, 0),
    ] {
        apply_seed_event(fold, trace, event);
    }
}

fn carry_ready_originals(fold: &mut TopologyFold, trace: &mut Vec<TopologyEvent>) -> Vec<TaskKey> {
    let mut carried = Vec::new();
    for key in [ALEPH, BET, GIMEL] {
        if fold.ready(key) {
            carry_to_queued_candidate(fold, trace, key);
            carried.push(key);
        }
    }
    carried
}

fn engaged_originals_prefix(shape: PlanShape) -> (TopologyFold, Vec<TopologyEvent>) {
    let mut fold = started_for(shape);
    let mut trace = vec![run_started_event_for(shape)];
    let carried = carry_ready_originals(&mut fold, &mut trace);
    if let &[alone] = carried.as_slice() {
        let prepared = merge_prepared(
            &fold,
            0,
            alone,
            0,
            PreparedDisposition::Fast,
            sha("base"),
            candidate_of(alone, 0).commit_sha,
            None,
            VerificationSource::CandidatePrepared {
                key: alone,
                generation: GenerationId(0),
            },
        );
        apply_seed_event(&mut fold, &mut trace, prepared);
        let merged = task_merged(&fold, 0, alone, 0);
        apply_seed_event(&mut fold, &mut trace, merged);
        carry_ready_originals(&mut fold, &mut trace);
    }
    (fold, trace)
}

fn seeded_census(shape: PlanShape) -> &'static Census {
    static CHAIN: OnceLock<Census> = OnceLock::new();
    static FAN_OUT: OnceLock<Census> = OnceLock::new();
    static JOIN: OnceLock<Census> = OnceLock::new();
    let cell = match shape {
        PlanShape::Chain => &CHAIN,
        PlanShape::FanOut => &FAN_OUT,
        PlanShape::Join => &JOIN,
    };
    cell.get_or_init(|| {
        let (fold, trace) = engaged_originals_prefix(shape);
        Census::explore(
            fold,
            trace,
            CensusBounds {
                max_states: 5_000,
                ..CensusBounds::default()
            },
            integration_path_classes,
        )
    })
}

fn reached_dimensions(censuses: &[&Census]) -> BTreeMap<&'static str, u32> {
    let mut reached: BTreeMap<&'static str, u32> = CensusBounds::default()
        .dimensions()
        .iter()
        .map(|(name, _)| (*name, 0))
        .collect();
    let mut note = |name: &'static str, value: u32| {
        let held = reached.entry(name).or_insert(0);
        *held = (*held).max(value);
    };
    for census in censuses {
        for state in census.states() {
            let fold = &state.fold;
            if let Some(registry) = fold.registry() {
                let originals = registry
                    .entries()
                    .iter()
                    .filter(|entry| entry.origin == crate::topology::registry::Origin::Original)
                    .count();
                let repairs = registry.entries().len() - originals;
                let lineages: BTreeSet<TaskKey> = registry
                    .entries()
                    .iter()
                    .filter_map(|entry| entry.lineage.map(|lineage| lineage.root))
                    .collect();
                note("originals", u32::try_from(originals).unwrap_or(u32::MAX));
                note("repairs", u32::try_from(repairs).unwrap_or(u32::MAX));
                note(
                    "lineages",
                    u32::try_from(lineages.len()).unwrap_or(u32::MAX),
                );
                for entry in registry.entries() {
                    if let Some(task) = fold.task(entry.key) {
                        note(
                            "generations_per_task",
                            u32::try_from(task.generations.len()).unwrap_or(u32::MAX),
                        );
                        for generation in &task.generations {
                            note("attempts_per_generation", generation.attempts);
                        }
                    }
                }
            }
            note(
                "sequences",
                fold.next_sequence().map_or(0, |sequence| sequence.0),
            );
            if let Some(queue) = fold.queue() {
                for entry in queue.entries() {
                    note("defers", entry.defers);
                }
            }
            note(
                "questions",
                u32::try_from(fold.open_questions().map_or(0, BTreeMap::len)).unwrap_or(u32::MAX),
            );
            note("resumes", fold.epoch().map_or(0, |epoch| epoch.0));
            for event in &state.trace {
                if let TopologyEventBody::MergePrepared { data } = &event.body {
                    if let Some(verification) = &data.verification {
                        note(
                            "review_passes",
                            u32::try_from(verification.reviews.len()).unwrap_or(u32::MAX),
                        );
                    }
                }
            }
        }
    }
    reached
}

fn census() -> &'static Census {
    static CENSUS: OnceLock<Census> = OnceLock::new();
    CENSUS.get_or_init(|| {
        Census::explore(
            started(),
            vec![run_started_event()],
            CensusBounds::default(),
            classes,
        )
    })
}

struct FamilyMember {
    name: &'static str,
    shape: PlanShape,
    census: &'static Census,
    reaches: &'static [&'static str],
    restricted: bool,
    classes: fn(&TopologyFold) -> Vec<Candidate>,
}

fn family() -> [FamilyMember; 4] {
    [
        FamilyMember {
            name: "prefix",
            shape: MAIN_SHAPE,
            census: census(),
            reaches: &[
                "originals",
                "repairs",
                "generations_per_task",
                "attempts_per_generation",
                "sequences",
                "lineages",
                "defers",
                "questions",
                "review_passes",
                "resumes",
            ],
            restricted: false,
            classes,
        },
        FamilyMember {
            name: "seeded chain: sequences, repairs",
            shape: PlanShape::Chain,
            census: seeded_census(PlanShape::Chain),
            reaches: &["sequences", "repairs"],
            restricted: true,
            classes: integration_path_classes,
        },
        FamilyMember {
            name: "seeded fan-out: sequences, repairs, lineages",
            shape: PlanShape::FanOut,
            census: seeded_census(PlanShape::FanOut),
            reaches: &["sequences", "repairs", "lineages"],
            restricted: true,
            classes: integration_path_classes,
        },
        FamilyMember {
            name: "seeded join: sequences, repairs, lineages",
            shape: PlanShape::Join,
            census: seeded_census(PlanShape::Join),
            reaches: &["sequences", "repairs", "lineages"],
            restricted: true,
            classes: integration_path_classes,
        },
    ]
}

fn declared_bound(name: &str) -> u32 {
    CensusBounds::default()
        .dimensions()
        .iter()
        .find(|(held, _)| *held == name)
        .map(|(_, bound)| *bound)
        .unwrap_or_else(|| panic!("`{name}` is not a declared dimension"))
}

fn every_key(fold: &TopologyFold) -> Vec<TaskKey> {
    fold.registry()
        .map(|registry| registry.entries().iter().map(|entry| entry.key).collect())
        .unwrap_or_default()
}

fn common(fold: &TopologyFold) -> bool {
    let no_open_generation = every_key(fold).iter().all(|key| {
        fold.task(*key).is_none_or(|task| {
            task.generations
                .iter()
                .all(|generation| generation.class == GenerationClass::Closed)
        })
    });
    no_open_generation && fold.transaction().is_none()
}

fn backoff_pending(fold: &TopologyFold) -> bool {
    let deferred_task = every_key(fold)
        .iter()
        .any(|key| fold.task_state(*key) == Some(TaskState::Deferred));
    let deferred_candidate = fold.queue().is_some_and(|queue| {
        queue
            .entries()
            .iter()
            .any(|entry| entry.verification_deferred)
    });
    deferred_task || deferred_candidate
}

fn questions_open(fold: &TopologyFold) -> bool {
    fold.open_questions()
        .is_some_and(|questions| !questions.is_empty())
}

fn blocked(fold: &TopologyFold, key: TaskKey) -> bool {
    fold.registry()
        .and_then(|registry| registry.get(key))
        .is_some_and(|entry| {
            entry
                .deps
                .iter()
                .any(|dep| fold.task_state(*dep) == Some(TaskState::Failed) || blocked(fold, *dep))
        })
}

fn complete_shape(fold: &TopologyFold) -> bool {
    let every_task_terminal = every_key(fold).iter().all(|key| {
        matches!(
            fold.task_state(*key),
            Some(TaskState::Merged | TaskState::Failed)
        ) || (fold.task_state(*key) == Some(TaskState::Pending) && blocked(fold, *key))
    });
    let queue_empty = fold.queue().is_none_or(|queue| queue.is_empty());
    let no_lease = fold
        .leases()
        .is_none_or(|leases| !leases.any_candidate_or_lineage());
    every_task_terminal && queue_empty && no_lease && !questions_open(fold)
}

fn verification_started(
    sequence: u32,
    key: TaskKey,
    generation: u32,
    pin: &str,
    expected_head: CommitSha,
    proposed_sha: CommitSha,
) -> TopologyEvent {
    ev(TopologyEventBody::MergeVerificationStarted {
        data: MergeVerificationStarted {
            sequence: SequenceId(sequence),
            candidate: candidate_of(key, generation),
            basis: VerificationBasis::StaleClean {
                prepared_ref: git_ref(pin),
            },
            expected_head,
            proposed_sha,
        },
    })
}

fn verification_parked(sequence: u32, key: TaskKey, id: &str) -> TopologyEvent {
    ev(TopologyEventBody::MergeVerificationUnavailable {
        data: MergeVerificationUnavailable {
            sequence: SequenceId(sequence),
            cause: UnavailableCause::HumanRequired {
                verdict: "  a reviewer found something only a person decides  ".to_owned(),
            },
            outcome: UnavailableOutcome::Parked {
                question: crate::topology::events::FrozenQuestion {
                    id: QuestionId::from(id),
                    key,
                    kind: QuestionKind::Unblock,
                    context: "  the verification could not run  ".to_owned(),
                    options: vec!["retry".to_owned(), "abandon".to_owned()],
                },
            },
            reviews: Vec::new(),
        },
    })
}

pub(crate) fn deferred_verification_trace() -> Vec<TopologyEvent> {
    let mut trace = queued_candidate_trace(region(ALEPH));
    trace.push(verification_started(
        0,
        ALEPH,
        0,
        "prepared/0",
        sha("moved-head"),
        sha("proposal-aleph"),
    ));
    trace.push(verification_deferred_by_outage(0, 1));
    trace
}

pub(crate) fn deferred_verification_fold() -> TopologyFold {
    replayed(&deferred_verification_trace())
}

fn verification_charged(sequence: u32, passes: usize) -> TopologyEvent {
    ev(TopologyEventBody::MergeVerificationCharged {
        data: crate::topology::events::MergeVerificationCharged {
            sequence: SequenceId(sequence),
            reviews: (0..passes)
                .map(|_| ReviewRecord {
                    pass: "integration".to_owned(),
                    agent: "aleph-Mid-agent".to_owned(),
                    model: "aleph-Mid-model".to_owned(),
                    adapter: None,
                    preflight_cli_version: None,
                    effort: None,
                    pool: None,
                    cost_usd: Some(0.1),
                    outcome: ReviewPassOutcome::Passed,
                })
                .collect(),
        },
    })
}

fn verification_deferred_by_outage(sequence: u32, defers: u32) -> TopologyEvent {
    ev(TopologyEventBody::MergeVerificationUnavailable {
        data: MergeVerificationUnavailable {
            sequence: SequenceId(sequence),
            cause: UnavailableCause::Infrastructure {
                kind: InfrastructureKind::RateLimited,
            },
            outcome: UnavailableOutcome::Deferred { defers },
            reviews: Vec::new(),
        },
    })
}

fn queued_candidate_trace(paths: PathSet) -> Vec<TopologyEvent> {
    let mut fold = started();
    let mut trace = vec![run_started_event()];
    for event in [
        dispatch(ALEPH, 0),
        attempt_started(&fold, ALEPH, 0, 1),
        candidate_prepared_over(ALEPH, 0, 1, paths.clone()),
        candidate_created(ALEPH, 0),
    ] {
        let delta = fold
            .plan_transition(&event)
            .unwrap_or_else(|error| panic!("the shared prefix applies: {error}"));
        fold.apply_delta(delta);
        trace.push(event);
    }
    trace
}

fn replayed(trace: &[TopologyEvent]) -> TopologyFold {
    replayed_for(MAIN_SHAPE, trace)
}

fn replayed_for(shape: PlanShape, trace: &[TopologyEvent]) -> TopologyFold {
    TopologyFold::replay(inputs_for(shape), trace)
        .unwrap_or_else(|error| panic!("a witness trace does not replay: {error}"))
}

fn overlap_classes(fold: &TopologyFold) -> Vec<Candidate> {
    vec![
        Candidate::new("task_dispatched/aleph/g0", dispatch(ALEPH, 0)),
        Candidate::new(
            "attempt_started/aleph/g0/a1",
            attempt_started(fold, ALEPH, 0, 1),
        ),
        Candidate::new(
            "attempt_finished/succeeded/aleph/g0/a1",
            settle(
                ALEPH,
                0,
                1,
                SettlementTransition::Succeeded,
                LeaseDisposition::PredictedRetained,
            ),
        ),
        Candidate::new(
            "candidate_prepared/region-a/aleph/g0/a1",
            candidate_prepared_over(ALEPH, 0, 1, region(ALEPH)),
        ),
        Candidate::new(
            "candidate_prepared/region-ab/aleph/g0/a1",
            candidate_prepared_over(ALEPH, 0, 1, overlap_region()),
        ),
        Candidate::new(
            "task_candidate_created/aleph/g0",
            candidate_created(ALEPH, 0),
        ),
        Candidate::new(
            "merge_verification_started/aleph/g0",
            verification_started(
                0,
                ALEPH,
                0,
                "prepared/0",
                sha("moved-head"),
                sha("proposal-aleph"),
            ),
        ),
        Candidate::new(
            "merge_verification_unavailable/parked",
            verification_parked(0, ALEPH, "q-overlap-park"),
        ),
        Candidate::new(
            "run_finished/Parked",
            run_finished(fold, RunOutcome::Parked),
        ),
    ]
}

fn production_arms() -> BTreeSet<&'static str> {
    let start = include_str!("../fold/start.rs");
    let body = start
        .split("fn check_started_run(")
        .nth(1)
        .expect("the production dispatch is defined there");
    let dispatch = body
        .split("let derived = match &event.body {")
        .nth(1)
        .expect("the dispatch matches on the event body");
    let arms: BTreeSet<&str> = dispatch
        .split("TopologyEventBody::")
        .skip(1)
        .map(|rest| {
            rest.split(|ch: char| !ch.is_ascii_alphanumeric())
                .next()
                .expect("a variant name")
        })
        .collect();
    let events = include_str!("../events.rs");
    let table = events
        .split("pub fn kind(&self) -> &'static str {")
        .nth(1)
        .and_then(|rest| {
            rest.split_once("\n    }\n")
                .or_else(|| rest.split_once("\r\n    }\r\n"))
        })
        .map(|(body, _)| body)
        .expect("the kind table");
    let kinds: BTreeMap<&str, &str> = table
        .split("Self::")
        .skip(1)
        .filter_map(|rest| {
            let variant = rest.split(|ch: char| !ch.is_ascii_alphanumeric()).next()?;
            let kind = rest.split('"').nth(1)?;
            Some((variant, kind))
        })
        .collect();
    arms.iter()
        .map(|variant| {
            *kinds
                .get(variant)
                .unwrap_or_else(|| panic!("`{variant}` has no kind in the wire table"))
        })
        .collect()
}

use crate::engine::topology::reachability::{
    self, ResumeAction, classify, matches_row, rows_reached,
};
use crate::topology::effects::FaultRow;

struct CensusIds;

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

const RETAINED_SESSION: &str = "census-retained-session";

fn retained_settlement(key: TaskKey, generation: u32, attempt: u32) -> TopologyEvent {
    ev(TopologyEventBody::AttemptFinished {
        data: Box::new(AttemptFinished4 {
            key,
            generation: GenerationId(generation),
            attempt: AttemptNumber(attempt),
            record: Box::new({
                let mut record = attempt_record(attempt);
                record.session_id = Some(RETAINED_SESSION.to_owned());
                record.failure = Some(crate::events::FailureRecord {
                    kind: crate::ladder::FailureKind::GateFailed,
                    origin: crate::ladder::FailureOrigin::Worker,
                    reason: "the fixture's retained failure".to_owned(),
                    detail: None,
                });
                record
            }),
            settlement: AttemptSettlement::Retained {
                retained_session: crate::topology::events::SessionId(RETAINED_SESSION.to_owned()),
                retained_incarnation: crate::topology::events::Epoch(0),
            },
        }),
    })
}

fn resumed_attempt(
    fold: &TopologyFold,
    key: TaskKey,
    generation: u32,
    attempt: u32,
) -> TopologyEvent {
    let started = attempt_started(fold, key, generation, attempt);
    let TopologyEventBody::AttemptStarted { mut data } = started.body else {
        panic!("`attempt_started` builds an attempt_started: {started:?}");
    };
    data.resume_session = Some(crate::topology::events::SessionId(
        RETAINED_SESSION.to_owned(),
    ));
    if data.materialization_observed.is_some() {
        data.materialization_observed = Some(crate::topology::events::Materialization::Retained);
    }
    ev(TopologyEventBody::AttemptStarted { data })
}
