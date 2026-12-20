#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

fn plant_stale_verification_of_a_test_candidate(
    fixture: &Fixture,
) -> (crate::topology::events::CandidateRef, CommitSha, CommitSha) {
    use crate::workspace_manager::fixture::{git, write_file};
    const SHARED_TEST: &str = "#[test]\nfn shared() {\n    assert!(true);\n}\n";
    let head = plant_published_beta_editing(fixture, "tests/shared.rs", SHARED_TEST);

    let repo = &fixture.repo_root;
    write_file(&repo.join("tests/shared.rs"), SHARED_TEST.as_bytes());
    write_file(&repo.join("support.rs"), b"pub fn helper() {}\n");
    git(repo, &["add", "--", "tests/shared.rs", "support.rs"]);
    let tree = CommitSha(git(repo, &["write-tree"]));
    let commit = CommitSha(git(
        repo,
        &[
            "commit-tree",
            tree.as_str(),
            "-p",
            fixture.base_sha.as_str(),
            "-m",
            "upstroke: alpha attempt 1",
        ],
    ));
    git(
        repo,
        &["rm", "-q", "-f", "--", "tests/shared.rs", "support.rs"],
    );
    let names = crate::engine::topology::candidate::CandidateNames::of(RUN_ID, ALPHA, GEN);
    for refname in [&names.prepared_ref, &names.candidate_ref] {
        git(repo, &["update-ref", refname.as_str(), commit.as_str()]);
    }
    let candidate = crate::topology::events::CandidateRef {
        key: ALPHA,
        generation: GEN,
        commit_sha: commit.clone(),
        candidate_ref: names.candidate_ref.clone(),
    };
    append_events(
        fixture,
        &[
            dispatched_at(&fixture.base_sha),
            attempt_started(1),
            candidate_prepared_for(fixture, ALPHA, &commit, &tree, &names, "support.rs"),
            TopologyEventBody::TaskCandidateCreated {
                data: crate::topology::events::TaskCandidateCreated {
                    candidate: candidate.clone(),
                },
            },
        ],
    );

    let proposal = commit_on(
        fixture,
        head.as_str(),
        "support.rs",
        "pub fn helper() {}\n",
        "upstroke: proposal s1",
    );
    let pin = crate::engine::topology::integrate::prepared_pin_ref(
        RUN_ID,
        crate::topology::events::SequenceId(1),
    );
    git(repo, &["update-ref", pin.as_str(), proposal.as_str()]);
    plant_staging_worktree(fixture, 1, proposal.as_str());
    append_events(
        fixture,
        &[TopologyEventBody::MergeVerificationStarted {
            data: crate::topology::events::MergeVerificationStarted {
                sequence: crate::topology::events::SequenceId(1),
                candidate: candidate.clone(),
                basis: crate::topology::events::VerificationBasis::StaleClean { prepared_ref: pin },
                expected_head: head.clone(),
                proposed_sha: proposal.clone(),
            },
        }],
    );
    (candidate, head, proposal)
}

pub(super) fn run_a_test_candidate_whose_test_was_already_published_is_verified_not_rejected_for_provenance()
 {
    let fixture = Fixture::build(
        "test-provenance",
        Damage {
            two_tasks: true,
            alpha_kind: Some(TaskKind::Test),
            ..Damage::default()
        },
    );
    let (candidate, head, proposal) = plant_stale_verification_of_a_test_candidate(&fixture);

    let manager = fixture.manager();
    let own_diff = manager
        .candidate_diff(
            &crate::engine::topology::integrate::staging_slot(crate::topology::events::SequenceId(
                1,
            )),
            fixture.base_sha.as_str(),
            candidate.commit_sha.as_str(),
        )
        .expect("the candidate's own diff");
    let integration_diff = manager
        .candidate_diff(
            &crate::engine::topology::integrate::staging_slot(crate::topology::events::SequenceId(
                1,
            )),
            head.as_str(),
            proposal.as_str(),
        )
        .expect("the integration diff");
    assert!(
        crate::engine::classify::diff_failure(&own_diff, TaskKind::Test, true).is_none(),
        "the candidate's own diff passes the Test-provenance rule"
    );
    assert!(
        crate::engine::classify::diff_failure(&integration_diff, TaskKind::Test, true)
            .is_some_and(|failure| failure.kind == crate::ladder::FailureKind::TestProvenance),
        "the integration diff, the candidate cherry-picked onto a head that already holds its \
         test, would fail that rule: the witness discriminates"
    );

    let driven = drive(&fixture, &DriveSeams::default(), 1);
    assert!(
        matches!(
            driven.progress.first(),
            Some(Ok(Progress::Integrated { key: ALPHA, .. }))
        ),
        "the integration judges size and opacity only, and the candidate publishes: {:?}",
        driven.progress
    );
    assert!(
        driven
            .log
            .iter()
            .all(|event| !matches!(event.body, TopologyEventBody::MergeRejected { .. })),
        "no repair was registered for a test the tree already contains"
    );
    assert_eq!(
        driven.reviewer_models.len(),
        1,
        "the reviewer judged the proposal"
    );
}

// Count the removal even if the log is unreadable, malformed or empty.
// The empty kind cannot match any of the expected terminals.
struct SnapshotRemovalObserver {
    log: PathBuf,
    last_event_at_removal: Vec<String>,
}

impl crate::workspace_manager::EffectHooks for SnapshotRemovalObserver {
    fn phase(&mut self, site: EffectSiteId, phase: HookPhase) -> Injection {
        if site == EffectSiteId::Snapshot(crate::topology::effects::SnapshotSite::Remove)
            && phase == HookPhase::Before
        {
            let last = std::fs::read(&self.log)
                .ok()
                .and_then(|bytes| TopologyFold::parse_log(&bytes).ok())
                .and_then(|events| events.last().map(|event| event.body.kind().to_owned()))
                .unwrap_or_default();
            self.last_event_at_removal.push(last);
        }
        Injection::Proceed
    }

    fn refusal_cause(&self) -> Option<String> {
        None
    }
}

struct SnapshotOrderHooks {
    rest: HarnessTopologyHooks,
    effects: SnapshotRemovalObserver,
}

impl TopologyHooks for SnapshotOrderHooks {
    fn effects(&mut self) -> &mut dyn crate::workspace_manager::EffectHooks {
        &mut self.effects
    }

    fn rundir(&mut self) -> &mut dyn rundir::RunDirHooks {
        self.rest.rundir()
    }

    fn events(&mut self) -> &mut dyn crate::events::log::EventHooks {
        self.rest.events()
    }

    fn container(&mut self) -> &mut dyn crate::runner::container::ContainerHooks {
        self.rest.container()
    }

    fn spawn(&mut self) -> &mut dyn crate::agent::proc::SpawnHooks {
        self.rest.spawn()
    }
}

pub(super) fn run_the_production_verifier_judges_the_recorded_proposal_and_removes_its_snapshots_after_the_terminal()
 {
    for (label, seams, terminal) in [
        ("prepared", DriveSeams::default(), "merge_prepared"),
        (
            "rejected",
            DriveSeams {
                gate_exit_code: Some(1),
                ..DriveSeams::default()
            },
            "merge_rejected",
        ),
        (
            "parked",
            DriveSeams {
                review_needs_human: true,
                ..DriveSeams::default()
            },
            "merge_verification_unavailable",
        ),
    ] {
        let fixture = Fixture::two_tasks(&format!("verifier-oracle-{label}"));
        let (candidate, _, _) = plant_stale_verification(&fixture);
        let mut hooks = SnapshotOrderHooks {
            rest: HarnessTopologyHooks::new(harness()),
            effects: SnapshotRemovalObserver {
                log: fixture.log(),
                last_event_at_removal: Vec::new(),
            },
        };
        let driven = drive_hooked(&fixture, &seams, 1, &mut hooks);
        assert!(
            driven.progress.first().is_some_and(Result::is_ok),
            "{label}: the sequence reached its terminal: {:?}",
            driven.progress
        );

        let proposed = driven
            .log
            .iter()
            .filter_map(|event| match &event.body {
                TopologyEventBody::MergeVerificationStarted { data }
                    if data.sequence == crate::topology::events::SequenceId(2) =>
                {
                    Some(data.proposed_sha.clone())
                }
                _ => None,
            })
            .next()
            .expect("the re-verification under sequence 2 recorded its proposal");
        assert_ne!(
            proposed, candidate.commit_sha,
            "{label}: a stale proposal is a new commit"
        );
        let gates: Vec<&(crate::runner::InvocationId, Option<String>)> = driven
            .gate_heads
            .iter()
            .filter(|(invocation, _)| {
                matches!(invocation, crate::runner::InvocationId::Sequence { .. })
            })
            .collect();
        assert_eq!(
            gates.len(),
            1,
            "{label}: one gate ran: {:?}",
            driven.gate_heads
        );
        assert!(
            gates
                .iter()
                .all(|(_, head)| head.as_deref() == Some(proposed.as_str())),
            "{label}: the gate judged a checkout whose HEAD is the recorded proposal {proposed}, \
             never the candidate commit {}: {gates:?}",
            candidate.commit_sha
        );

        let reviews: Vec<&DrivenRun> = driven
            .runs
            .iter()
            .filter(|run| run.role == crate::runner::ExecutionRole::Review)
            .collect();
        let gate_workspace = driven
            .runs
            .iter()
            .find(|run| run.role == crate::runner::ExecutionRole::Gate)
            .map(|run| run.workspace.clone())
            .expect("the gate ran");
        let staging =
            fixture
                .manager()
                .slot_path(&crate::engine::topology::integrate::staging_slot(
                    crate::topology::events::SequenceId(2),
                ));
        if label == "rejected" {
            assert!(
                reviews.is_empty(),
                "{label}: no reviewer runs after a failed gate"
            );
        } else {
            assert_eq!(
                reviews.len(),
                1,
                "{label}: one reviewer ran: {:?}",
                driven.runs
            );
            let review = reviews[0];
            assert_eq!(
                review.head.as_deref(),
                Some(proposed.as_str()),
                "{label}: the reviewer judged a checkout whose HEAD is the recorded proposal"
            );
            assert_ne!(
                review.workspace, staging,
                "{label}: the reviewer ran in the staging worktree"
            );
            assert_ne!(
                review.workspace, gate_workspace,
                "{label}: the reviewer shared the gate's snapshot"
            );
            assert_eq!(
                review.workspace,
                fixture
                    .manager()
                    .slot_path(&crate::workspace_manager::Slot::Snapshot {
                        name: crate::workspace_manager::SnapshotName::integration_review(2, 0),
                    }),
                "{label}: the reviewer's checkout is its own exact snapshot of the proposal"
            );
        }
        assert!(
            driven.runs.iter().all(|run| run.workspace != staging),
            "{label}: a process ran in the staging worktree: {:?}",
            driven.runs
        );

        let removals = &hooks.effects.last_event_at_removal;
        assert_eq!(
            removals.len(),
            if label == "rejected" { 1 } else { 2 },
            "{label}: every snapshot of the sequence was removed once: {removals:?}"
        );

        assert!(
            removals.iter().all(|last| last == terminal),
            "{label}: a snapshot removal began while the log ended in {removals:?} rather than \
             the terminal `{terminal}`"
        );
    }
}

pub(super) fn run_an_unjudgeable_proposal_parks_the_candidate_for_a_person() {
    let fixture = Fixture::two_tasks("input-rejected");
    plant_stale_verification(&fixture);
    let driven = drive(
        &fixture,
        &DriveSeams {
            input_rejected: true,
            ..DriveSeams::default()
        },
        1,
    );
    assert!(
        matches!(
            driven.progress.first(),
            Some(Ok(Progress::Unavailable { parked: true, .. }))
        ),
        "the policy's refusal parks the candidate: {:?}",
        driven.progress
    );
    let terminals = unavailable_terminals(&driven.log);
    let crate::topology::events::UnavailableCause::HumanRequired { verdict } = &terminals[0].cause
    else {
        panic!("a person is required: {:?}", terminals[0].cause);
    };
    assert!(
        verdict.contains("opaque review inputs"),
        "the terminal carries the policy's problem: {verdict}"
    );
    assert!(
        driven.reviewer_models.is_empty(),
        "no reviewer was invoked on an input the policy refused"
    );
    assert_eq!(merged_sequences(&fixture), vec![0], "only BETA merged");
}
