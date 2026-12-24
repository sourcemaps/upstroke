use std::collections::BTreeMap;
use std::fmt;
use std::time::Duration;

use crate::events::EffectiveAttribution;

use super::*;
use crate::events::{
    AttemptRecord, BudgetKind, ChainSummary, DesignDefect, FailureRecord, GateSummary,
    PoolSnapshot, ReviewPassOutcome, ReviewRecord, RunOutcome,
};
use crate::gates::ShellKind;
use crate::ir::{
    Artifact, ArtifactId, Effort, Plan, PlanSource, QuestionId, QuestionKind, ResolvedEffortPolicy,
    Task, TaskId, TaskKind, Tier, Usage,
};
use crate::ladder::{FailureKind, FailureOrigin};
use crate::review::{PassBinding, ReviewPlan};
use crate::topology::paths::{PathPolicy, PathSet};
use crate::topology::registry::{
    Admission, FrozenLadder, FrozenReviews, FrozenRung, FrozenTaskSpec, Lineage, Origin, TaskEntry,
    TaskRegistry,
};
use crate::topology::schema::TOPOLOGY_SCHEMA;

#[cfg(test)]
mod compatibility;
#[cfg(test)]
mod round_trip;
#[cfg(test)]
mod validation;

const RUN_ID: &str = "01J8ZQK9WQ4RXN7VYB3TMEF6GD";

const SHA_CANDIDATE: &str = "0f1e2d3c4b5a69788796a5b4c3d2e1f00f1e2d3c";

const SHA_HEAD: &str = "9a8b7c6d5e4f30211302f4e5d6c7b8a99a8b7c6d";

const SHA_THIRD: &str = "cafebabe0123456789abcdefdeadbeefcafebabe";

const SHA_BASE: &str = "5150413f2b1c0d9e8f7a6b5c4d3e2f105150413f";

const SHA_TREE: &str = "7e6d5c4b3a29180fe1d2c3b4a59687787e6d5c4b";

const SHA_FOURTH: &str = "3b4c5d6e7f8091a2b3c4d5e6f708192a3b4c5d6e";

const SHA_FIFTH: &str = "d1d3d5d7e2e4e6e8f1f3f5f7a2a4a6a8b1b3b5b7";

const SHA_CANDIDATE_ONE_BYTE_OFF: &str = "0f1e2d3c4b5a6978879fa5b4c3d2e1f00f1e2d3c";

fn task_key(index: u32) -> TaskKey {
    TaskKey(index)
}

fn hostile_paths() -> PathSet {
    PathSet::Prefixes {
        paths: vec![
            crate::topology::paths::GitPath::from("src/Zebra/ÜBER.rs"),
            crate::topology::paths::GitPath::from("  padded/entry  "),
            crate::topology::paths::GitPath::from("Docs/adr/0001.md"),
        ],
    }
}

fn other_paths() -> PathSet {
    PathSet::Prefixes {
        paths: vec![crate::topology::paths::GitPath::from("build.rs")],
    }
}

fn path_policy() -> PathPolicy {
    PathPolicy {
        version: crate::topology::paths::PathPolicyVersion::V2,
        case_fold: true,
        grammar: crate::topology::paths::PathGrammar::Globset,
    }
}

fn volumes(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(agent, volume)| ((*agent).to_owned(), (*volume).to_owned()))
        .collect()
}

fn container_runner() -> RunnerPolicy {
    RunnerPolicy {
        kind: RunnerKind::Container,
        policy: RunnerContract::ContainerV1,
        image: Some(ImageIdentity {
            reference: "ghcr.io/Example-Org/upstroke-Runner:v2.1-Ünicode".to_owned(),
            id: "sha256:11223344556677889900aabbccddeeff11223344556677889900aabbccddeeff"
                .to_owned(),
            digest: Some(
                "sha256:ffeeddccbbaa00998877665544332211ffeeddccbbaa00998877665544332211"
                    .to_owned(),
            ),
        }),
        credential_volumes: Some(volumes(&[
            ("zeta-agent", "upstroke-creds-Zeta"),
            ("alpha-agent", "upstroke-creds-ALPHA  "),
        ])),
        mounts: Vec::new(),
    }
}

fn host_runner() -> RunnerPolicy {
    RunnerPolicy {
        kind: RunnerKind::Host,
        policy: RunnerContract::HostV1,
        image: None,
        credential_volumes: None,
        mounts: Vec::new(),
    }
}

fn chain(task: &str) -> ChainSummary {
    ChainSummary {
        task: task.to_owned(),
        tiers: vec![Tier::Small, Tier::Mid],
        attempts_per: 3,
        bindings: Some(vec![
            crate::events::BindingSummary {
                tier: Tier::Small,
                agent: "claude-code".to_owned(),
                model: "claude-haiku-4-5".to_owned(),
                pinned: false,
            },
            crate::events::BindingSummary {
                tier: Tier::Mid,
                agent: "codex".to_owned(),
                model: "gpt-5.6-sol".to_owned(),
                pinned: true,
            },
        ]),
    }
}

fn effort_policy() -> ResolvedEffortPolicy {
    ResolvedEffortPolicy {
        small: Effort::Low,
        mid: Effort::High,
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
            .map(|index| (index % 2 == 1).then(|| PassBinding::new("copilot", "gpt-5.6")))
            .collect(),
    }
}

fn gate_summaries() -> Vec<GateSummary> {
    vec![
        GateSummary {
            name: "  Fmt Check  ".to_owned(),
            cmd: "cargo fmt --check".to_owned(),
            timeout: Duration::from_millis(91_000),
            shell: ShellKind::Pwsh,
        },
        GateSummary {
            name: "clippy".to_owned(),
            cmd: "cargo clippy --all-targets -- -D warnings".to_owned(),
            timeout: Duration::from_millis(7_000),
            shell: ShellKind::Bash,
        },
    ]
}

fn task_of(id: &str, deps: &[&str]) -> Task {
    Task {
        id: TaskId::from(id),
        kind: TaskKind::Fix,
        title: format!("{id} title"),
        body: format!("{id} body"),
        depends_on: deps.iter().copied().map(TaskId::from).collect(),
        acceptance: vec![format!("{id} passes")],
        path_hints: vec![format!("src/{id}.rs")],
        suggested_tier: Some(Tier::Mid),
        min_tier: Some(Tier::Small),
        artifacts_in: vec![ArtifactId::from("contract")],
        artifacts_out: vec![ArtifactId::from(format!("{id}-out").as_str())],
    }
}

fn sample_plan() -> Plan {
    Plan {
        source: PlanSource {
            adapter: "markdown".to_owned(),
            hash: "frozen-Ünicode-hash".to_owned(),
        },
        tasks: vec![
            task_of("zeta", &["alpha"]),
            task_of("alpha", &[]),
            task_of("mid", &["alpha", "zeta"]),
        ],
        artifacts: vec![Artifact {
            id: ArtifactId::from("contract"),
            produced_by: Some(TaskId::from("alpha")),
        }],
    }
}

fn run_started(plan: &Plan) -> RunStarted4 {
    RunStarted4 {
        schema: TOPOLOGY_SCHEMA,
        upstroke_version: "0.2.0-Ünicode".to_owned(),
        run_id: RUN_ID.to_owned(),
        incarnation: IncarnationId("01J8ZQKB2M7NC5PQR0TVWXYZ12".to_owned()),
        runner: container_runner(),
        probed_agents: vec![
            "codex".to_owned(),
            "claude-code".to_owned(),
            "copilot".to_owned(),
        ],
        shell: ShellKind::Pwsh,
        branch: format!("upstroke/run-{RUN_ID}"),
        integration_ref: GitRef::from("refs/heads/Ünïcode/Integration Target"),
        base_sha: CommitSha::from(SHA_BASE),
        execution_root: "  D:\\Upstroke Roots\\exec ünïcode  ".to_owned(),
        private_dir: "/var/lib/Upstroke/private runs".to_owned(),
        plan_path: "docs/Plan Ünicode.md".to_owned(),
        config_path: Some("upstroke.toml".to_owned()),
        plan_hash: plan.source.hash.clone(),
        normalized_plan_digest:
            "sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef".to_owned(),
        registry_digest: "sha256:fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210"
            .to_owned(),
        path_policy: path_policy(),
        limits: TopologyLimits {
            max_parallel: 7,
            max_defers: 3,
            max_merge_repairs: 5,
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

fn attempt_record() -> AttemptRecord {
    AttemptRecord {
        attempt: 2,
        tier: "mid".to_owned(),
        model: "gpt-5.6-sol".to_owned(),
        pool: Some("codex-plus".to_owned()),
        resumed: true,
        duration: Duration::from_millis(123_456),
        cost_usd: Some(1.25),
        reviews: vec![ReviewRecord {
            pass: "second-opinion".to_owned(),
            agent: "copilot".to_owned(),
            model: "gpt-5.6".to_owned(),
            adapter: Some("copilot".to_owned()),
            preflight_cli_version: Some("0.9.3".to_owned()),
            effort: Some(Effort::Medium),
            pool: Some("copilot-business".to_owned()),
            cost_usd: None,
            outcome: ReviewPassOutcome::Passed,
        }],
        session_id: Some("sess-ÜNI-0042".to_owned()),
        usage: Some(Usage {
            input_tokens: Some(9_001),
            output_tokens: Some(313),
            cache_creation_input_tokens: Some(17),
            cache_read_input_tokens: Some(4_096),
            num_turns: Some(6),
            reasoning_output_tokens: Some(101),
        }),
        failure: Some(FailureRecord {
            kind: FailureKind::GateFailed,
            origin: FailureOrigin::Reviewer,
            reason: "  clippy: 3 warnings, one of them Ünicode  ".to_owned(),
            detail: None,
        }),
    }
}

fn frozen_question(id: &str, key: TaskKey) -> FrozenQuestion {
    FrozenQuestion {
        id: QuestionId::from(id),
        key,
        kind: QuestionKind::Unblock,
        context: "  The reviewer found a licence question only a person may settle.  ".to_owned(),
        options: vec![
            "escalate to frontier".to_owned(),
            "accept as-is".to_owned(),
            "  rescope  ".to_owned(),
        ],
    }
}

fn frozen_ladder() -> FrozenLadder {
    FrozenLadder {
        tiers: vec![Tier::Mid, Tier::Frontier],
        attempts_per: 3,
        rungs: vec![
            FrozenRung {
                tier: Tier::Mid,
                agent: "codex".to_owned(),
                model: "gpt-5.6-sol".to_owned(),
                pinned: true,
            },
            FrozenRung {
                tier: Tier::Frontier,
                agent: "claude-code".to_owned(),
                model: "claude-opus-5".to_owned(),
                pinned: false,
            },
        ],
        floor: Some(Tier::Mid),
        ceiling: Some(Tier::Frontier),
        effort: effort_policy(),
        admission: Admission::Runnable,
    }
}

fn spawned_entry() -> TaskEntry {
    TaskEntry {
        key: task_key(9),
        display_id: TaskId::from("merge-fix-0003-zeta"),
        origin: Origin::MergeRepair,
        spec: FrozenTaskSpec {
            kind: TaskKind::Fix,
            title: "  Repair the Zeta rejection  ".to_owned(),
            body: "Conflict against `src/Zebra/ÜBER.rs`; preserve merged behaviour.".to_owned(),
            acceptance: vec!["the conflict is resolved".to_owned()],
            path_hints: vec!["src/Zebra/ÜBER.rs".to_owned(), "build.rs".to_owned()],
            suggested_tier: Some(Tier::Frontier),
            min_tier: Some(Tier::Mid),
            artifacts_in: vec![ArtifactId::from("contract")],
            artifacts_out: vec![ArtifactId::from("zeta-out")],
        },
        deps: vec![task_key(1)],
        display_deps: vec![TaskId::from("alpha")],
        ladder: frozen_ladder(),
        reviews: FrozenReviews {
            enabled: true,
            alternative_available: true,
            pass_timeout_secs: 1_337,
            primary: Some(PassBinding::new("claude-code", "claude-opus-5")),
            alternative: Some(PassBinding::new("copilot", "gpt-5.6")),
            second_opinion: None,
        },
        allowed_agents: vec![
            "  Codex-CLI  ".to_owned(),
            "ÜBER-agent-Ωmega".to_owned(),
            "claude-code".to_owned(),
        ],
        lineage: Some(Lineage {
            root: task_key(0),
            parent: task_key(4),
            index: 3,
        }),
    }
}

fn frozen_spawn() -> FrozenSpawn {
    FrozenSpawn {
        key: task_key(9),
        entry: spawned_entry(),
        admission: SpawnAdmission::HumanBinding {
            options: vec!["codex".to_owned(), "claude-code".to_owned()],
            question: frozen_question("q-binding-Ünicode", task_key(9)),
        },
    }
}

fn candidate_ref() -> CandidateRef {
    CandidateRef {
        key: task_key(2),
        generation: GenerationId(4),
        commit_sha: CommitSha::from(SHA_CANDIDATE),
        candidate_ref: GitRef::from(&format!("refs/upstroke/runs/{RUN_ID}/candidates/2/4")[..]),
    }
}

fn verification(verdict: VerificationVerdict) -> VerificationRecord {
    VerificationRecord {
        verdict,
        gates_passed: verdict != VerificationVerdict::GatesFailed,
        reviews: vec![ReviewRecord {
            pass: "review".to_owned(),
            agent: "claude-code".to_owned(),
            model: "claude-opus-5".to_owned(),
            adapter: Some("claude-code".to_owned()),
            preflight_cli_version: Some("2.4.1".to_owned()),
            effort: Some(Effort::Max),
            pool: Some("claude-max".to_owned()),
            cost_usd: Some(0.75),
            outcome: if verdict == VerificationVerdict::Passed {
                ReviewPassOutcome::Passed
            } else {
                ReviewPassOutcome::Failed
            },
        }],
        detail: "  integration verification, run 7  ".to_owned(),
    }
}

fn unavailable_reviews() -> Vec<ReviewRecord> {
    vec![ReviewRecord {
        pass: "integration".to_owned(),
        agent: "codex".to_owned(),
        model: "gpt-5.6-sol".to_owned(),
        adapter: Some("codex".to_owned()),
        preflight_cli_version: Some("1.7.2".to_owned()),
        effort: Some(Effort::Max),
        pool: Some("codex-plus".to_owned()),
        cost_usd: Some(2.5),
        outcome: ReviewPassOutcome::Unavailable,
    }]
}

fn merge_prepared_fast() -> MergePrepared {
    let candidate = candidate_ref();
    MergePrepared {
        sequence: SequenceId(6),
        disposition: PreparedDisposition::Fast,
        expected_head: CommitSha::from(SHA_BASE),
        proposed_sha: CommitSha::from(SHA_CANDIDATE),
        key: candidate.key,
        generation: candidate.generation,
        candidate_sha: candidate.commit_sha,
        candidate_ref: candidate.candidate_ref,
        prepared_ref: None,
        verification_source: VerificationSource::CandidatePrepared {
            key: task_key(2),
            generation: GenerationId(4),
        },
        verification: None,
        satisfies: vec![task_key(2), task_key(0)],
    }
}

fn candidate_prepared() -> CandidatePrepared {
    CandidatePrepared {
        key: task_key(2),
        generation: GenerationId(4),
        attempt: Box::new(attempt_record()),
        base_sha: CommitSha::from(SHA_BASE),
        parent_sha: CommitSha::from(SHA_BASE),
        tree_sha: CommitSha::from(SHA_TREE),
        commit_sha: CommitSha::from(SHA_CANDIDATE),
        message: "  zeta: repair the Ünicode path  ".to_owned(),
        prepared_ref: GitRef::from(
            &format!("refs/upstroke/runs/{RUN_ID}/candidate-prepared/2/4")[..],
        ),
        candidate_ref: GitRef::from(&format!("refs/upstroke/runs/{RUN_ID}/candidates/2/4")[..]),
        actual_paths: hostile_paths(),
        lease_effect: CandidateLeaseEffect::WidensLineage {
            root: task_key(0),
            paths: other_paths(),
        },
    }
}

fn every_kind() -> Vec<TopologyEventBody> {
    let plan = sample_plan();
    vec![
        TopologyEventBody::RunStarted {
            data: Box::new(run_started(&plan)),
        },
        TopologyEventBody::RunResumed {
            data: Box::new(RunResumed4 {
                incarnation: IncarnationId("01J8ZQKC3N8PD6QRS1UVWXYZ34".to_owned()),
                runner: container_runner(),
                probed_agents: vec!["codex".to_owned(), "claude-code".to_owned()],
                upstroke_version: "0.2.1-Ünicode".to_owned(),
            }),
        },
        TopologyEventBody::TaskSpawned {
            data: Box::new(TaskSpawned {
                spawn: frozen_spawn(),
            }),
        },
        TopologyEventBody::TaskDispatched {
            data: TaskDispatched {
                key: task_key(5),
                generation: GenerationId(2),
                base_sha: CommitSha::from(SHA_HEAD),
                worktree_path: "/var/lib/Upstroke/work trees/zeta-2".to_owned(),
                lease: LeaseGrant::Predicted {
                    paths: hostile_paths(),
                },
                source_candidate: Some(candidate_ref()),
            },
        },
        TopologyEventBody::AttemptStarted {
            data: AttemptStarted4 {
                key: task_key(5),
                generation: GenerationId(2),
                attempt: AttemptNumber(3),
                rung: 1,
                binding: RungBinding {
                    tier: Tier::Frontier,
                    agent: "claude-code".to_owned(),
                    model: "claude-opus-5".to_owned(),
                    pinned: false,
                    effort: Effort::Max,
                },
                pool: Some("claude-max".to_owned()),
                resume_session: Some(SessionId("sess-ÜNI-0042".to_owned())),
                materialization_observed: Some(Materialization::Conflict),
            },
        },
        TopologyEventBody::AttemptFinished {
            data: Box::new(AttemptFinished4 {
                key: task_key(5),
                generation: GenerationId(2),
                attempt: AttemptNumber(3),
                record: Box::new(attempt_record()),
                settlement: AttemptSettlement::Retained {
                    retained_session: SessionId("sess-ÜNI-0042".to_owned()),
                    retained_incarnation: Epoch(5),
                },
            }),
        },
        TopologyEventBody::AttemptInterrupted {
            data: AttemptInterrupted4 {
                key: task_key(7),
                generation: GenerationId(1),
                attempt: AttemptNumber(2),
                lease: LeaseDisposition::LineageHeld,
                detail: "  coordinator died holding the attempt  ".to_owned(),
            },
        },
        TopologyEventBody::GenerationClosed {
            data: GenerationClosed {
                key: task_key(6),
                generation: GenerationId(3),
                reason: GenerationCloseReason::WorktreeMissing,
                lease: LeaseDisposition::PredictedReleased,
            },
        },
        TopologyEventBody::DeferWaitElapsed {
            data: DeferWaitElapsed4 {
                waited_ms: 61_000,
                round: 4,
            },
        },
        TopologyEventBody::CandidatePrepared {
            data: Box::new(candidate_prepared()),
        },
        TopologyEventBody::TaskCandidateCreated {
            data: TaskCandidateCreated {
                candidate: candidate_ref(),
            },
        },
        TopologyEventBody::MergeVerificationStarted {
            data: MergeVerificationStarted {
                sequence: SequenceId(6),
                candidate: candidate_ref(),
                basis: VerificationBasis::StaleClean {
                    prepared_ref: GitRef::from(
                        &format!("refs/upstroke/runs/{RUN_ID}/prepared/6")[..],
                    ),
                },
                expected_head: CommitSha::from(SHA_HEAD),
                proposed_sha: CommitSha::from(SHA_THIRD),
            },
        },
        TopologyEventBody::MergeVerificationUnavailable {
            data: MergeVerificationUnavailable {
                sequence: SequenceId(6),
                cause: UnavailableCause::Infrastructure {
                    kind: InfrastructureKind::ReviewerTimeout,
                },
                outcome: UnavailableOutcome::Deferred { defers: 2 },
                reviews: unavailable_reviews(),
            },
        },
        TopologyEventBody::MergeVerificationInterrupted {
            data: MergeVerificationInterrupted {
                sequence: SequenceId(6),
                detail: "  process died mid-verification  ".to_owned(),
            },
        },
        TopologyEventBody::MergePrepared {
            data: Box::new(merge_prepared_fast()),
        },
        TopologyEventBody::MergeRejected {
            data: Box::new(MergeRejected {
                sequence: SequenceId(8),
                candidate: candidate_ref(),
                rejecting_head: CommitSha::from(SHA_HEAD),
                disposition: RejectionDisposition::Conflict {
                    paths: hostile_paths(),
                },
                repair: frozen_spawn(),
                lease_effect: RejectionLeaseEffect::CreatesLineage {
                    root: task_key(2),
                    paths: other_paths(),
                },
            }),
        },
        TopologyEventBody::TaskMerged {
            data: TaskMerged {
                sequence: SequenceId(6),
                merged_sha: CommitSha::from(SHA_CANDIDATE),
                satisfies: vec![task_key(2), task_key(0)],
                lease_release: MergeLeaseRelease::Lineage { root: task_key(0) },
            },
        },
        TopologyEventBody::QuestionRaised {
            data: QuestionRaised4 {
                question: frozen_question("q-park-0007", task_key(3)),
            },
        },
        TopologyEventBody::QuestionAnswered {
            data: QuestionAnswered4 {
                key: task_key(3),
                question: QuestionId::from("q-park-0007"),
                answer: Answer4::Answered {
                    option_index: 2,
                    binding_override: Some(BindingOverride {
                        key: task_key(3),
                        question: QuestionId::from("q-park-0007"),
                        option_index: 2,
                        agent: "codex".to_owned(),
                        model: "gpt-5.6-sol".to_owned(),
                        effort: Effort::XHigh,
                    }),
                },
                via: "  upstroke answer  ".to_owned(),
                text: None,
            },
        },
        TopologyEventBody::BudgetExceeded {
            data: BudgetExceeded4 {
                epoch: Epoch(2),
                budget: BudgetKind::Task,
                limit_usd: 12.5,
                spent_usd: 13.75,
                key: Some(task_key(4)),
            },
        },
        TopologyEventBody::RunFinished {
            data: RunFinished4 {
                outcome: RunOutcome::Parked,
                halted_at: None,
                merged: 3,
                parked: 2,
            },
        },
        TopologyEventBody::CapacitySnapshot {
            data: CapacitySnapshot {
                strategy: "  Conservative  ".to_owned(),
                pools: vec![PoolSnapshot {
                    pool: "codex-plus".to_owned(),
                    agent: "codex".to_owned(),
                    kind: "subscription".to_owned(),
                    remaining: "42%".to_owned(),
                    confidence: "reported".to_owned(),
                    reset_at: Some("2026-08-17T21:00:00Z".to_owned()),
                }],
            },
        },
        TopologyEventBody::PoolExhausted {
            data: PoolExhausted {
                pool: "claude-max".to_owned(),
                agent: "claude-code".to_owned(),
                reset_at: Some("2026-08-18T04:00:00Z".to_owned()),
                detail: "  5-hour limit reached  ".to_owned(),
            },
        },
        TopologyEventBody::DesignDefect {
            data: DesignDefect {
                question: QuestionId::from("q-design-0001"),
                context: "  the plan contradicts itself about Ünicode paths  ".to_owned(),
                answer: "rescope".to_owned(),
                attribution: None,
                citation: None,
            },
        },
        TopologyEventBody::MergeVerificationCharged {
            data: MergeVerificationCharged {
                sequence: SequenceId(6),
                reviews: unavailable_reviews(),
            },
        },
        TopologyEventBody::PlanAmended {
            data: PlanAmended {
                amendment: AmendmentId("amend-Ünicode-0001".to_owned()),
                author: AmendmentAuthor::Human {
                    via: "  upstroke amend  ".to_owned(),
                },
                basis: "  the task named the wrong Ünicode module  ".to_owned(),
                ops: vec![AmendOp::EditSpec {
                    key: task_key(3),
                    title: "  Parse the Ünicode payload  ".to_owned(),
                    body: "Add the payload types\nand their parse test.".to_owned(),
                    acceptance: vec!["every field is required".to_owned()],
                    path_hints: vec!["src/topology/Ünicode events.rs".to_owned()],
                }],
            },
        },
        TopologyEventBody::AttemptCharged {
            data: attempt_charged(),
        },
    ]
}

fn attempt_charged() -> AttemptCharged {
    AttemptCharged {
        key: task_key(5),
        generation: GenerationId(2),
        attempt: AttemptNumber(3),
        cost_usd: Some(1.25),
        reviews: attempt_record().reviews,
    }
}

fn payload_of(body: &TopologyEventBody) -> serde_json::Value {
    let event = TopologyEvent {
        ts: "2026-08-17T03:04:05.678Z".to_owned(),
        body: body.clone(),
    };
    serde_json::to_value(&event).expect("serialize")
}

/// J2, `PR249-ANSWER-TEXT-NOT-CARRIED`: `question_answered` keeps the person's words in
/// `text`. A record written before the field existed (the canonical corpus's own
/// `question_answered` is one) decodes with no words and serializes back without the key, so
/// none are made up. A present `text` must be a string, and a decline carries none.
#[test]
fn a_question_answered_keeps_its_words_and_an_older_record_reads_without_them() {
    let words = "  Use UNIQUE_ZEBRA_FORMAT_739, Ünicode and all  ";
    let with_words = QuestionAnswered4 {
        key: task_key(3),
        question: QuestionId::from("q-park-0007"),
        answer: Answer4::Answered {
            option_index: 0,
            binding_override: None,
        },
        via: "event-log".to_owned(),
        text: Some(words.to_owned()),
    };
    let json = serde_json::to_value(&with_words).expect("serialize");
    assert_eq!(json["text"], words);
    let back: QuestionAnswered4 = serde_json::from_value(json.clone()).expect("decode");
    assert_eq!(back, with_words, "the words survive the round trip");

    let mut older = json.clone();
    older
        .as_object_mut()
        .expect("an object")
        .remove("text")
        .expect("a text key");
    let read: QuestionAnswered4 =
        serde_json::from_value(older.clone()).expect("an older record decodes");
    assert_eq!(read.text, None, "an older record's words are not made up");
    assert_eq!(
        serde_json::to_value(&read).expect("serialize"),
        older,
        "and it serializes back without a text key"
    );

    for malformed in [serde_json::Value::Null, serde_json::Value::from(7)] {
        let mut value = json.clone();
        value["text"] = malformed;
        assert!(
            serde_json::from_value::<QuestionAnswered4>(value.clone()).is_err(),
            "a present text is a string: {value}"
        );
    }

    let declined = QuestionAnswered4 {
        answer: Answer4::Declined {
            decline_halts_run: true,
        },
        ..with_words
    };
    assert_eq!(
        declined.self_consistency(),
        Err(AnswerDefect::DeclineWithText)
    );
    let declined = QuestionAnswered4 {
        text: None,
        ..declined
    };
    assert_eq!(declined.self_consistency(), Ok(()));
}

type MoveRunner = fn(&mut RunnerPolicy);

type NamedBindingMove = (&'static str, fn(&mut RungBinding));

fn no_digest_runner() -> RunnerPolicy {
    let mut policy = container_runner();
    if let Some(image) = policy.image.as_mut() {
        image.digest = None;
    }
    policy
}

fn empty_credentials_runner() -> RunnerPolicy {
    let mut policy = container_runner();
    policy.credential_volumes = Some(BTreeMap::new());
    policy
}

fn unix_identity(kind: MountSourceKind, device: u64, inode: u64) -> MountSourceIdentity {
    MountSourceIdentity::Unix {
        kind,
        device,
        inode,
    }
}

fn recorded_mount(
    source: &str,
    target: &str,
    read_only: bool,
    source_identity: MountSourceIdentity,
) -> RecordedMount {
    RecordedMount {
        source: source.to_owned(),
        target: target.to_owned(),
        read_only,
        source_identity,
    }
}

fn mounted_runner() -> RunnerPolicy {
    let mut policy = container_runner();
    policy.mounts = vec![
        recorded_mount(
            "/srv/Shared Cache/Ünicode",
            "/cache",
            true,
            unix_identity(MountSourceKind::Directory, 2049, 1_311_768_467_294_899_695),
        ),
        recorded_mount(
            "/opt/toolchain/bin/cc",
            "/opt/cc",
            false,
            unix_identity(MountSourceKind::File, u64::MAX, 7),
        ),
    ];
    policy
}

#[test]
fn an_empty_mount_list_is_omitted_and_an_absent_one_reads_as_empty() {
    for policy in [
        host_runner(),
        container_runner(),
        no_digest_runner(),
        empty_credentials_runner(),
    ] {
        let value = serde_json::to_value(&policy).expect("serialize");
        let object = value.as_object().expect("a record is an object");
        assert!(
            !object.contains_key("mounts"),
            "an empty mount list was written: {value}"
        );
        assert_eq!(
            object.keys().map(String::as_str).collect::<Vec<_>>(),
            vec!["credential_volumes", "image", "kind", "policy"],
            "a record without mounts carries exactly the four fields it always did"
        );
        let absent: RunnerPolicy =
            serde_json::from_value(value.clone()).expect("an absent list reads");
        assert_eq!(absent, policy);
        assert!(absent.mounts.is_empty(), "absence did not read as empty");

        let mut explicit = value.clone();
        explicit
            .as_object_mut()
            .expect("object")
            .insert("mounts".to_owned(), serde_json::json!([]));
        let explicit: RunnerPolicy =
            serde_json::from_value(explicit).expect("an explicit empty list reads");
        assert_eq!(explicit, absent, "an empty list and an absent one differ");
        assert_eq!(
            serde_json::to_value(&explicit).expect("serialize"),
            value,
            "an explicit empty list was written back with its key"
        );
    }
}

fn pinned<T>(value: &T, canonical: serde_json::Value)
where
    T: Serialize + serde::de::DeserializeOwned + PartialEq + fmt::Debug,
{
    assert_eq!(
        serde_json::to_value(value).expect("serialize"),
        canonical,
        "{value:?} does not serialize to its frozen payload"
    );
    assert_eq!(
        &serde_json::from_value::<T>(canonical.clone()).expect("deserialize"),
        value,
        "the frozen payload {canonical} does not decode to {value:?}"
    );
}

fn canonical_runner() -> serde_json::Value {
    serde_json::json!({
        "kind": "container",
        "policy": "container-v1",
        "image": {
            "reference": "ghcr.io/Example-Org/upstroke-Runner:v2.1-Ünicode",
            "id": "sha256:11223344556677889900aabbccddeeff11223344556677889900aabbccddeeff",
            "digest":
                "sha256:ffeeddccbbaa00998877665544332211ffeeddccbbaa00998877665544332211",
        },
        "credential_volumes": {
            "alpha-agent": "upstroke-creds-ALPHA  ",
            "zeta-agent": "upstroke-creds-Zeta",
        },
    })
}

fn canonical_candidate() -> serde_json::Value {
    serde_json::json!({
        "key": 2,
        "generation": 4,
        "commit_sha": SHA_CANDIDATE,
        "candidate_ref": format!("refs/upstroke/runs/{RUN_ID}/candidates/2/4"),
    })
}

fn canonical_question(id: &str, key: u32) -> serde_json::Value {
    serde_json::json!({
        "id": id,
        "key": key,
        "kind": "unblock",
        "context": "  The reviewer found a licence question only a person may settle.  ",
        "options": ["escalate to frontier", "accept as-is", "  rescope  "],
    })
}

fn canonical_hostile_paths() -> serde_json::Value {
    serde_json::json!({
        "region": "prefixes",
        "paths": ["src/Zebra/ÜBER.rs", "  padded/entry  ", "Docs/adr/0001.md"],
    })
}

fn canonical_other_paths() -> serde_json::Value {
    serde_json::json!({"region": "prefixes", "paths": ["build.rs"]})
}

fn canonical_entry() -> serde_json::Value {
    serde_json::json!({
        "key": 9,
        "display_id": "merge-fix-0003-zeta",
        "origin": "merge_repair",
        "spec": {
            "kind": "fix",
            "title": "  Repair the Zeta rejection  ",
            "body": "Conflict against `src/Zebra/ÜBER.rs`; preserve merged behaviour.",
            "acceptance": ["the conflict is resolved"],
            "path_hints": ["src/Zebra/ÜBER.rs", "build.rs"],
            "suggested_tier": "frontier",
            "min_tier": "mid",
            "artifacts_in": ["contract"],
            "artifacts_out": ["zeta-out"],
        },
        "deps": [1],
        "display_deps": ["alpha"],
        "ladder": {
            "tiers": ["mid", "frontier"],
            "attempts_per": 3,
            "rungs": [
                {"tier": "mid", "agent": "codex", "model": "gpt-5.6-sol", "pinned": true},
                {
                    "tier": "frontier",
                    "agent": "claude-code",
                    "model": "claude-opus-5",
                    "pinned": false,
                },
            ],
            "floor": "mid",
            "ceiling": "frontier",
            "effort": {
                "small": "low",
                "mid": "high",
                "frontier": "max",
                "review": "medium",
            },
            "admission": "runnable",
        },
        "reviews": {
            "enabled": true,
            "alternative_available": true,
            "pass_timeout_secs": 1_337,
            "primary": {"agent": "claude-code", "model": "claude-opus-5"},
            "alternative": {"agent": "copilot", "model": "gpt-5.6"},
            "second_opinion": null,
        },
        "allowed_agents": ["  Codex-CLI  ", "ÜBER-agent-Ωmega", "claude-code"],
        "lineage": {"root": 0, "parent": 4, "index": 3},
    })
}

fn canonical_spawn() -> serde_json::Value {
    serde_json::json!({
        "key": 9,
        "entry": canonical_entry(),
        "admission": {
            "admission": "human_binding",
            "options": ["codex", "claude-code"],
            "question": canonical_question("q-binding-Ünicode", 9),
        },
    })
}

fn canonical_events() -> Vec<serde_json::Value> {
    let plan = sample_plan();
    let started = run_started(&plan);
    let legacy = |value: serde_json::Value| value;
    let ts = "2026-08-17T03:04:05.678Z";
    let record = serde_json::to_value(attempt_record()).expect("legacy attempt record");
    let envelope = |event: &str, data: serde_json::Value| serde_json::json!({"ts": ts, "event": event, "data": data});
    vec![
        envelope(
            "run_started",
            serde_json::json!({
                "schema": 4,
                "upstroke_version": "0.2.0-Ünicode",
                "run_id": RUN_ID,
                "incarnation": "01J8ZQKB2M7NC5PQR0TVWXYZ12",
                "runner": canonical_runner(),
                "probed_agents": ["codex", "claude-code", "copilot"],
                "shell": "pwsh",
                "branch": format!("upstroke/run-{RUN_ID}"),
                "integration_ref": "refs/heads/Ünïcode/Integration Target",
                "base_sha": SHA_BASE,
                "execution_root": "  D:\\Upstroke Roots\\exec ünïcode  ",
                "private_dir": "/var/lib/Upstroke/private runs",
                "plan_path": "docs/Plan Ünicode.md",
                "config_path": "upstroke.toml",
                "plan_hash": "frozen-Ünicode-hash",
                "normalized_plan_digest":
                    "sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
                "registry_digest":
                    "sha256:fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210",
                "path_policy": {"version": "v2", "case_fold": true, "grammar": "globset"},
                "limits": {"max_parallel": 7, "max_defers": 3, "max_merge_repairs": 5},
                "gates": ["fmt", "clippy"],
                "gates_from_config": true,
                "gate_cmds": legacy(
                    serde_json::to_value(&started.gate_cmds).expect("legacy gate summaries"),
                ),
                "interaction_mode": "never",
                "chains": legacy(
                    serde_json::to_value(&started.chains).expect("legacy chain summaries"),
                ),
                "effort_policy": legacy(
                    serde_json::to_value(started.effort_policy).expect("legacy effort policy"),
                ),
                "reviews": legacy(
                    serde_json::to_value(&started.reviews).expect("legacy review plan"),
                ),
            }),
        ),
        envelope(
            "run_resumed",
            serde_json::json!({
                "incarnation": "01J8ZQKC3N8PD6QRS1UVWXYZ34",
                "runner": canonical_runner(),
                "probed_agents": ["codex", "claude-code"],
                "upstroke_version": "0.2.1-Ünicode",
            }),
        ),
        envelope(
            "task_spawned",
            serde_json::json!({"spawn": canonical_spawn()}),
        ),
        envelope(
            "task_dispatched",
            serde_json::json!({
                "key": 5,
                "generation": 2,
                "base_sha": SHA_HEAD,
                "worktree_path": "/var/lib/Upstroke/work trees/zeta-2",
                "lease": {"lease": "predicted", "paths": canonical_hostile_paths()},
                "source_candidate": canonical_candidate(),
            }),
        ),
        envelope(
            "attempt_started",
            serde_json::json!({
                "key": 5,
                "generation": 2,
                "attempt": 3,
                "rung": 1,
                "binding": {
                    "tier": "frontier",
                    "agent": "claude-code",
                    "model": "claude-opus-5",
                    "pinned": false,
                    "effort": "max",
                },
                "pool": "claude-max",
                "resume_session": "sess-ÜNI-0042",
                "materialization_observed": "conflict",
            }),
        ),
        envelope(
            "attempt_finished",
            serde_json::json!({
                "key": 5,
                "generation": 2,
                "attempt": 3,
                "record": record.clone(),
                "settlement": {
                    "settlement": "retained",
                    "retained_session": "sess-ÜNI-0042",
                    "retained_incarnation": 5,
                },
            }),
        ),
        envelope(
            "attempt_interrupted",
            serde_json::json!({
                "key": 7,
                "generation": 1,
                "attempt": 2,
                "lease": "lineage_held",
                "detail": "  coordinator died holding the attempt  ",
            }),
        ),
        envelope(
            "generation_closed",
            serde_json::json!({
                "key": 6,
                "generation": 3,
                "reason": {"reason": "worktree_missing"},
                "lease": "predicted_released",
            }),
        ),
        envelope(
            "defer_wait_elapsed",
            serde_json::json!({"waited_ms": 61_000, "round": 4}),
        ),
        envelope(
            "candidate_prepared",
            serde_json::json!({
                "key": 2,
                "generation": 4,
                "attempt": record.clone(),
                "base_sha": SHA_BASE,
                "parent_sha": SHA_BASE,
                "tree_sha": SHA_TREE,
                "commit_sha": SHA_CANDIDATE,
                "message": "  zeta: repair the Ünicode path  ",
                "prepared_ref": format!("refs/upstroke/runs/{RUN_ID}/candidate-prepared/2/4"),
                "candidate_ref": format!("refs/upstroke/runs/{RUN_ID}/candidates/2/4"),
                "actual_paths": canonical_hostile_paths(),
                "lease_effect": {
                    "lease_effect": "widens_lineage",
                    "root": 0,
                    "paths": canonical_other_paths(),
                },
            }),
        ),
        envelope(
            "task_candidate_created",
            serde_json::json!({"candidate": canonical_candidate()}),
        ),
        envelope(
            "merge_verification_started",
            serde_json::json!({
                "sequence": 6,
                "candidate": canonical_candidate(),
                "basis": {
                    "basis": "stale_clean",
                    "prepared_ref": format!("refs/upstroke/runs/{RUN_ID}/prepared/6"),
                },
                "expected_head": SHA_HEAD,
                "proposed_sha": SHA_THIRD,
            }),
        ),
        envelope(
            "merge_verification_unavailable",
            serde_json::json!({
                "sequence": 6,
                "cause": {"cause": "infrastructure", "kind": {"kind": "reviewer_timeout"}},
                "outcome": {"outcome": "deferred", "defers": 2},
                "reviews": legacy(
                    serde_json::to_value(unavailable_reviews())
                        .expect("legacy review records"),
                ),
            }),
        ),
        envelope(
            "merge_verification_interrupted",
            serde_json::json!({
                "sequence": 6,
                "detail": "  process died mid-verification  ",
            }),
        ),
        envelope(
            "merge_prepared",
            serde_json::json!({
                "sequence": 6,
                "disposition": "fast",
                "expected_head": SHA_BASE,
                "proposed_sha": SHA_CANDIDATE,
                "key": 2,
                "generation": 4,
                "candidate_sha": SHA_CANDIDATE,
                "candidate_ref": format!("refs/upstroke/runs/{RUN_ID}/candidates/2/4"),
                "prepared_ref": null,
                "verification_source": {
                    "source": "candidate_prepared",
                    "key": 2,
                    "generation": 4,
                },
                "verification": null,
                "satisfies": [2, 0],
            }),
        ),
        envelope(
            "merge_rejected",
            serde_json::json!({
                "sequence": 8,
                "candidate": canonical_candidate(),
                "rejecting_head": SHA_HEAD,
                "disposition": {"disposition": "conflict", "paths": canonical_hostile_paths()},
                "repair": canonical_spawn(),
                "lease_effect": {
                    "lease_effect": "creates_lineage",
                    "root": 2,
                    "paths": canonical_other_paths(),
                },
            }),
        ),
        envelope(
            "task_merged",
            serde_json::json!({
                "sequence": 6,
                "merged_sha": SHA_CANDIDATE,
                "satisfies": [2, 0],
                "lease_release": {"release": "lineage", "root": 0},
            }),
        ),
        envelope(
            "question_raised",
            serde_json::json!({"question": canonical_question("q-park-0007", 3)}),
        ),
        envelope(
            "question_answered",
            serde_json::json!({
                "key": 3,
                "question": "q-park-0007",
                "answer": {
                    "answer": "answered",
                    "option_index": 2,
                    "binding_override": {
                        "key": 3,
                        "question": "q-park-0007",
                        "option_index": 2,
                        "agent": "codex",
                        "model": "gpt-5.6-sol",
                        "effort": "xhigh",
                    },
                },
                "via": "  upstroke answer  ",
            }),
        ),
        envelope(
            "budget_exceeded",
            serde_json::json!({
                "epoch": 2,
                "budget": "task",
                "limit_usd": 12.5,
                "spent_usd": 13.75,
                "key": 4,
            }),
        ),
        envelope(
            "run_finished",
            serde_json::json!({
                "outcome": "parked",
                "halted_at": null,
                "merged": 3,
                "parked": 2,
            }),
        ),
        envelope(
            "capacity_snapshot",
            legacy(
                serde_json::to_value(CapacitySnapshot {
                    strategy: "  Conservative  ".to_owned(),
                    pools: vec![PoolSnapshot {
                        pool: "codex-plus".to_owned(),
                        agent: "codex".to_owned(),
                        kind: "subscription".to_owned(),
                        remaining: "42%".to_owned(),
                        confidence: "reported".to_owned(),
                        reset_at: Some("2026-08-17T21:00:00Z".to_owned()),
                    }],
                })
                .expect("legacy capacity snapshot"),
            ),
        ),
        envelope(
            "pool_exhausted",
            legacy(
                serde_json::to_value(PoolExhausted {
                    pool: "claude-max".to_owned(),
                    agent: "claude-code".to_owned(),
                    reset_at: Some("2026-08-18T04:00:00Z".to_owned()),
                    detail: "  5-hour limit reached  ".to_owned(),
                })
                .expect("legacy pool exhausted"),
            ),
        ),
        envelope(
            "design_defect",
            legacy(
                serde_json::to_value(DesignDefect {
                    question: QuestionId::from("q-design-0001"),
                    context: "  the plan contradicts itself about Ünicode paths  ".to_owned(),
                    answer: "rescope".to_owned(),
                    attribution: None,
                    citation: None,
                })
                .expect("legacy design defect"),
            ),
        ),
        envelope(
            "merge_verification_charged",
            serde_json::json!({
                "sequence": 6,
                "reviews": legacy(
                    serde_json::to_value(unavailable_reviews())
                        .expect("legacy review records"),
                ),
            }),
        ),
        envelope(
            "plan_amended",
            serde_json::json!({
                "amendment": "amend-Ünicode-0001",
                "author": {"author": "human", "via": "  upstroke amend  "},
                "basis": "  the task named the wrong Ünicode module  ",
                "ops": [{
                    "op": "edit_spec",
                    "key": 3,
                    "title": "  Parse the Ünicode payload  ",
                    "body": "Add the payload types\nand their parse test.",
                    "acceptance": ["every field is required"],
                    "path_hints": ["src/topology/Ünicode events.rs"],
                }],
            }),
        ),
        envelope(
            "attempt_charged",
            serde_json::json!({
                "key": 5,
                "generation": 2,
                "attempt": 3,
                "cost_usd": 1.25,
                "reviews": [{
                    "pass": "second-opinion",
                    "agent": "copilot",
                    "model": "gpt-5.6",
                    "adapter": "copilot",
                    "preflight_cli_version": "0.9.3",
                    "effort": "medium",
                    "pool": "copilot-business",
                    "cost_usd": null,
                    "outcome": "passed",
                }],
            }),
        ),
    ]
}
