use super::*;

#[test]
fn a_gate_whose_runner_lost_it_after_start_and_reclaimed_it_defers_as_an_outage() {
    let fixture = Fixture::two_tasks("gate-gone");
    plant_stale_verification(&fixture);
    let driven = drive(
        &fixture,
        &DriveSeams {
            gate_fails: Some(crate::error::ProcessFate::Gone),
            ..DriveSeams::default()
        },
        1,
    );
    assert!(
        matches!(
            driven.progress.first(),
            Some(Ok(Progress::Unavailable { parked: false, .. }))
        ),
        "a process the Runner established gone is an observed outage: {:?}",
        driven.progress
    );
    let terminals = unavailable_terminals(&driven.log);
    let crate::topology::events::UnavailableCause::Infrastructure {
        kind: crate::topology::events::InfrastructureKind::Other { detail },
    } = &terminals[0].cause
    else {
        panic!(
            "not a spawn failure, an outage of its own: {:?}",
            terminals[0].cause
        );
    };
    assert!(
        detail.contains("gone") && detail.contains("gate"),
        "the terminal says the Runner lost a started gate: {detail}"
    );
    assert!(
        fixture.manager().intents().expect("intents").is_empty(),
        "with no process alive the snapshot and staging were reclaimed at the terminal"
    );
}

#[test]
fn an_unresolved_verification_leaves_its_entitlements_with_the_open_transaction() {
    let fixture = Fixture::two_tasks("unresolved-entitlements");
    plant_stale_verification(&fixture);
    let fake = runtime_holding_the_record();
    for op in RUNTIME_LOST_MID_GATE {
        fake.set_unreachable(op);
    }
    let runner = production_container_runner(&fixture, &fake);
    let driven = drive_with(
        &fixture,
        &DriveSeams::default(),
        2,
        &runner,
        &mut HarnessTopologyHooks::new(harness()),
    );
    assert!(
        driven.progress.first().is_some_and(Result::is_err),
        "the first step ends the command resumably: {:?}",
        driven.progress
    );
    assert_eq!(fake.container_names().len(), 1, "the running gate survives");
    assert!(
        unavailable_terminals(&driven.log).is_empty(),
        "no terminal was appended over the running gate"
    );
    assert!(
        driven.transaction_open,
        "the verification transaction is still open in the fold"
    );
    assert_eq!(
        driven.pipeline_held, 1,
        "the open transaction is what holds the pipeline entitlement now"
    );
    assert_eq!(
        (driven.entitlements_held, driven.reservations_cancelled),
        (0, 0),
        "the provisional reservation converted at merge_verification_started, before any \
         process ran, exactly as C.side_effect_vs_event_ordering has it, and nothing cancelled \
         it; it is not what holds the entitlements after the append, so a count of it says \
         nothing about a release"
    );
    assert_eq!(
        driven.log.len(),
        TopologyFold::parse_log(&fixture.log_bytes())
            .expect("the log parses")
            .len(),
        "the second step in the same incarnation appended nothing"
    );
    assert!(
        !matches!(
            driven.progress.get(1),
            Some(Ok(Progress::Integrated { .. }
                | Progress::Rejected { .. }
                | Progress::Unavailable { .. }))
        ),
        "the second step admitted no sequence beside the open transaction: {:?}",
        driven.progress
    );
    assert_eq!(
        fake.container_names().len(),
        1,
        "and started no second gate beside the surviving one"
    );
    assert_eq!(
        last_event_kind(&fixture),
        "merge_verification_started",
        "the transaction is the next resume's to settle"
    );
}

#[test]
fn a_git_error_observed_by_the_verification_settles_an_infrastructure_outage() {
    let fixture = Fixture::two_tasks("git-state");
    plant_stale_verification(&fixture);
    let driven = drive(
        &fixture,
        &DriveSeams {
            input_git_error: true,
            ..DriveSeams::default()
        },
        1,
    );
    assert!(
        matches!(
            driven.progress.first(),
            Some(Ok(Progress::Unavailable { parked: false, .. }))
        ),
        "foreign Git state under the review-input reader is an outage of the sequence, \
         not an interruption: {:?}",
        driven.progress
    );
    let terminals = unavailable_terminals(&driven.log);
    let crate::topology::events::UnavailableCause::Infrastructure {
        kind: crate::topology::events::InfrastructureKind::Other { detail },
    } = &terminals[0].cause
    else {
        panic!(
            "an infrastructure outage of its own kind: {:?}",
            terminals[0].cause
        );
    };
    assert!(
        detail.contains("foreign Git state") && detail.contains("index"),
        "the terminal carries what Git reported: {detail}"
    );
    assert!(
        matches!(
            terminals[0].outcome,
            crate::topology::events::UnavailableOutcome::Deferred { defers: 1 }
        ),
        "deferred inside the allowance: {:?}",
        terminals[0].outcome
    );
    assert!(
        driven.reviewer_models.is_empty(),
        "no reviewer ran on a tree the verification could not read"
    );
    assert!(
        fixture.manager().intents().expect("intents").is_empty(),
        "the staging worktree with the corrupt index was reclaimed with force at the terminal"
    );
}

#[test]
fn a_gate_that_times_out_during_integration_verification_defers_instead_of_registering_a_repair() {
    let fixture = Fixture::two_tasks("gate-timeout");
    plant_stale_verification(&fixture);
    let driven = drive(
        &fixture,
        &DriveSeams {
            gate_times_out: true,
            ..DriveSeams::default()
        },
        1,
    );
    assert!(
        matches!(
            driven.progress.first(),
            Some(Ok(Progress::Unavailable { parked: false, .. }))
        ),
        "a timeout is not a repair (decisions.repairs.not_repairs): {:?}",
        driven.progress
    );
    assert!(
        driven
            .log
            .iter()
            .all(|event| !matches!(event.body, TopologyEventBody::MergeRejected { .. })),
        "no repair was registered for a gate that produced no verdict"
    );
    let terminals = unavailable_terminals(&driven.log);
    let crate::topology::events::UnavailableCause::Infrastructure {
        kind: crate::topology::events::InfrastructureKind::Other { detail },
    } = &terminals[0].cause
    else {
        panic!("an outage of its own kind: {:?}", terminals[0].cause);
    };
    assert!(
        detail.contains("timed out") && detail.contains("gate"),
        "the terminal names the timed-out gate: {detail}"
    );
    assert!(
        driven.reviewer_models.is_empty(),
        "no reviewer ran after a gate that produced no verdict"
    );
}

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

#[test]
fn a_test_candidate_whose_test_was_already_published_is_verified_not_rejected_for_provenance() {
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

#[test]
fn the_production_verifier_judges_the_recorded_proposal_and_removes_its_snapshots_after_the_terminal()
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

#[test]
fn a_paid_review_that_parks_is_charged_live_and_its_cost_replays() {
    let options =
        crate::engine::coordinator::topology_question_options(crate::ir::QuestionKind::Clarify);
    let fixture = Fixture::two_tasks("paid-park");
    plant_stale_verification(&fixture);
    let driven = drive(
        &fixture,
        &DriveSeams {
            review_needs_human: true,
            review_cost_usd: Some(2.5),
            run_ceiling_usd: Some(2.2),
            answer: Some(crate::ir::Answer::Answered {
                text: options[0].clone(),
            }),
            ..DriveSeams::default()
        },
        3,
    );
    let shapes: Vec<String> = driven
        .progress
        .iter()
        .map(|step| match step {
            Ok(Progress::Unavailable { parked, .. }) => format!("unavailable(parked={parked})"),
            Ok(Progress::Answered { declined, .. }) => format!("answered(declined={declined})"),
            Ok(Progress::BudgetExceeded) => "budget_exceeded".to_owned(),
            other => format!("{other:?}"),
        })
        .collect();
    assert_eq!(
        shapes,
        vec![
            "unavailable(parked=true)",
            "answered(declined=false)",
            "budget_exceeded"
        ],
        "the paid review parks, the answer returns the candidate, and the live total refuses \
         the next integration under the ceiling"
    );
    assert!(
        (driven.spend_after - (driven.spend_before + 2.5)).abs() < 1e-9,
        "the parked review was charged live: {} -> {}",
        driven.spend_before,
        driven.spend_after
    );
    assert!(
        driven.spend_before < 2.2 && driven.spend_after > 2.2,
        "the ceiling sits between the replayed and the live total: {} < 2.2 < {}",
        driven.spend_before,
        driven.spend_after
    );

    assert_eq!(
        unavailable_terminals(&driven.log)
            .iter()
            .map(|terminal| terminal
                .reviews
                .iter()
                .map(|review| review.cost_usd)
                .collect::<Vec<_>>())
            .collect::<Vec<_>>(),
        vec![vec![Some(2.5)]],
        "the parked terminal carries the review pass its verification charged"
    );
    let replayed = crate::engine::topology::select::Spend::replay(&driven.log).run_total();
    assert!(
        (replayed - driven.spend_after).abs() < 1e-9,
        "PR8-R2-SPEND-REPLAY: a replay restores {replayed} where the incarnation that parked the \
         candidate reached {}; `merge_verification_unavailable` now carries the review records \
         the verification charged, so replay and the live charge agree",
        driven.spend_after
    );
}

#[test]
fn an_unjudgeable_proposal_parks_the_candidate_for_a_person() {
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

#[test]
fn an_integration_reviews_cost_reaches_the_run_spend() {
    let fixture = Fixture::two_tasks("integration-spend");
    plant_stale_verification(&fixture);
    let driven = drive(
        &fixture,
        &DriveSeams {
            review_cost_usd: Some(2.5),
            ..DriveSeams::default()
        },
        1,
    );
    driven
        .progress
        .first()
        .expect("one step")
        .as_ref()
        .expect("the re-verification publishes");
    assert!(
        (driven.spend_after - (driven.spend_before + 2.5)).abs() < 1e-9,
        "the integration review charged 2.5 and spend went {} -> {}",
        driven.spend_before,
        driven.spend_after
    );
    let replayed = crate::engine::topology::select::Spend::replay(&driven.log).run_total();
    assert!(
        (replayed - driven.spend_after).abs() < 1e-9,
        "a replay of the log charges what the live run charged: {replayed} vs {}",
        driven.spend_after
    );
}

#[test]
fn a_verification_park_answer_is_ingested_and_the_candidate_re_verifies() {
    let options =
        crate::engine::coordinator::topology_question_options(crate::ir::QuestionKind::Clarify);
    let fixture = Fixture::two_tasks("park-answered");
    plant_stale_verification(&fixture);
    append_events(
        &fixture,
        &[TopologyEventBody::MergeVerificationUnavailable {
            data: crate::topology::events::MergeVerificationUnavailable {
                sequence: crate::topology::events::SequenceId(1),
                cause: crate::topology::events::UnavailableCause::HumanRequired {
                    verdict: "a person must decide this integration".to_owned(),
                },
                outcome: crate::topology::events::UnavailableOutcome::Parked {
                    question: crate::topology::events::FrozenQuestion {
                        id: crate::ir::QuestionId("q-park-planted".to_owned()),
                        key: ALPHA,
                        kind: crate::ir::QuestionKind::Clarify,
                        context: "integration verification needs a person".to_owned(),
                        options: options.clone(),
                    },
                },
                reviews: Vec::new(),
            },
        }],
    );
    let driven = drive(
        &fixture,
        &DriveSeams {
            answer: Some(crate::ir::Answer::Answered {
                text: options[0].clone(),
            }),
            ..DriveSeams::default()
        },
        2,
    );
    assert!(
        matches!(
            driven.progress.first(),
            Some(Ok(Progress::Answered {
                key: ALPHA,
                declined: false,
                ..
            }))
        ),
        "the verification-park answer was ingested: {:?}",
        driven.progress
    );
    assert!(
        matches!(
            driven.progress.get(1),
            Some(Ok(Progress::Integrated {
                key: ALPHA,
                sequence: crate::topology::events::SequenceId(2),
                ..
            }))
        ),
        "an answered park returns the candidate to the queue and it re-verifies: {:?}",
        driven.progress
    );
}

#[test]
fn an_over_limit_repair_spends_nothing_until_its_answer_activates_it() {
    let fixture = Fixture::build(
        "over-limit-waits",
        Damage {
            two_tasks: true,
            no_automatic_repairs: true,
            ..Damage::default()
        },
    );
    let (_rejection, repair) = plant_over_limit_repair(&fixture);
    let kinds_before = durable_kinds(&fixture);

    let driven = drive(&fixture, &DriveSeams::default(), 2);
    assert!(
        matches!(
            driven.progress.first(),
            Some(Ok(Progress::Finished {
                outcome: RunOutcome::Parked,
                closed: 0,
                ..
            }))
        ),
        "an over-limit repair is `AwaitingInput`; the hard block asks its one question, nobody \
         answers, and the loop falls through to run-end closure, which ends the run parked with \
         nothing to spend on: {:?}",
        driven.progress
    );
    assert!(
        matches!(driven.progress.get(1), Some(Err(error)) if error.to_string().contains("already finished as `parked`")),
        "a step after the end is refused at the checkpoint, before any append: {:?}",
        driven.progress
    );
    assert_eq!(
        durable_kinds(&fixture),
        {
            let mut expected = kinds_before;
            expected.push("run_resumed".to_owned());
            expected.push("run_finished".to_owned());
            expected
        },
        "beyond the resume's own `run_resumed` and the parked end, nothing was appended while \
         the question stood: no dispatch, no attempt, no spend"
    );
    assert!(
        driven.runs.is_empty(),
        "no process ran for a repair a person has not approved: {:?}",
        driven.runs
    );
    assert!(
        (driven.spend_after - driven.spend_before).abs() < 1e-9,
        "and no spend was recorded"
    );
    let fold = replayed(&fixture);
    assert_eq!(fold.task_state(repair), Some(TaskState::AwaitingInput));
    assert_eq!(fold.task_state(ALPHA), Some(TaskState::AwaitingRepair));
}

#[test]
fn a_repair_admission_answer_activates_the_repair_which_materializes_and_merges_through_the_queue()
{
    for delivery in [AnswerDelivery::Polled, AnswerDelivery::Blocking] {
        admission_answer_activates_the_repair(delivery);
    }
}

/// The whole of a repair's life at the loop, with the admission answer
/// arriving by one path only: polled before the step, or resolved at the
/// hard block. Each path activates on its own, so neither can hide the
/// other's absence.
fn admission_answer_activates_the_repair(delivery: AnswerDelivery) {
    let fixture = Fixture::build(
        &format!("repair-admission-answer-{delivery:?}"),
        Damage {
            two_tasks: true,
            no_automatic_repairs: true,
            ..Damage::default()
        },
    );
    let (rejection, repair) = plant_over_limit_repair(&fixture);
    let candidate = rejection.candidate.clone();
    let question_options = rejection
        .repair
        .admission
        .question()
        .expect("a human admission carries its question")
        .options
        .clone();
    let head_before =
        ref_target(&fixture, fixture.started.integration_ref.as_str()).expect("the ref exists");

    let driven = drive(
        &fixture,
        &DriveSeams {
            answer: Some(crate::ir::Answer::Answered {
                text: question_options[0].clone(),
            }),
            answer_delivery: delivery,
            ..DriveSeams::default()
        },
        3,
    );
    assert!(
        matches!(
            driven.progress.first(),
            Some(Ok(Progress::Answered {
                key,
                declined: false,
                ..
            })) if *key == repair
        ),
        "step 1 ingests the over-limit activation: {:?}",
        driven.progress
    );
    assert!(
        matches!(
            driven.progress.get(1),
            Some(Ok(Progress::Settled {
                key,
                accepted: true,
                ..
            })) if *key == repair
        ),
        "step 2 dispatches the activated repair, materializes its source candidate and runs its \
         first attempt through to a candidate: {:?}",
        driven.progress
    );
    assert!(
        matches!(
            driven.progress.get(2),
            Some(Ok(Progress::Integrated {
                key,
                sequence: crate::topology::events::SequenceId(2),
                ..
            })) if *key == repair
        ),
        "step 3 integrates the lineage candidate through the same queue: {:?}",
        driven.progress
    );

    let kinds: Vec<&str> = driven.log.iter().map(|event| event.body.kind()).collect();
    let position = |kind: &str| {
        kinds
            .iter()
            .rposition(|seen| *seen == kind)
            .unwrap_or_else(|| panic!("`{kind}` is not in the log: {kinds:?}"))
    };
    assert!(
        position("question_answered") < position("task_dispatched"),
        "`question_answered` before dispatch of an activated repair \
         (`side_effect_vs_event_ordering`): {kinds:?}"
    );

    let dispatched = driven
        .log
        .iter()
        .find_map(|event| match &event.body {
            TopologyEventBody::TaskDispatched { data } if data.key == repair => Some(data),
            _ => None,
        })
        .expect("the repair was dispatched");
    assert_eq!(
        dispatched.lease,
        LeaseGrant::InheritedLineage { root: ALPHA },
        "a repair executes inside its root's lineage lease"
    );
    assert_eq!(
        dispatched.source_candidate.as_ref(),
        Some(&candidate),
        "and records the rejected candidate as the source it was materialized from"
    );
    assert_eq!(
        dispatched.base_sha.0, head_before,
        "at the integration head current at its actual dispatch"
    );

    let started = driven
        .log
        .iter()
        .find_map(|event| match &event.body {
            TopologyEventBody::AttemptStarted { data } if data.key == repair => Some(data),
            _ => None,
        })
        .expect("the repair's attempt started");
    assert_eq!(
        started.materialization_observed,
        Some(crate::topology::events::Materialization::Clean),
        "the candidate's change applied cleanly onto the moved head, and the observation is \
         recorded before the spawn"
    );
    assert_eq!(started.resume_session, None, "a first attempt, not a retry");

    let prepared = driven
        .log
        .iter()
        .find_map(|event| match &event.body {
            TopologyEventBody::CandidatePrepared { data } if data.key == repair => Some(data),
            _ => None,
        })
        .expect("the repair's candidate was prepared");
    assert!(
        matches!(
            &prepared.lease_effect,
            crate::topology::events::CandidateLeaseEffect::WidensLineage { root, .. } if *root == ALPHA
        ),
        "a lineage member's candidate widens its lineage and takes no lease of its own: {:?}",
        prepared.lease_effect
    );

    let merged = driven
        .log
        .iter()
        .find_map(|event| match &event.body {
            TopologyEventBody::MergePrepared { data } if data.key == repair => Some(data),
            _ => None,
        })
        .expect("the lineage candidate was published");
    assert_eq!(
        merged.disposition,
        crate::topology::events::PreparedDisposition::Fast,
        "the repair's base is the head it merges onto, so the publication is exact-base"
    );
    assert_eq!(
        merged.satisfies,
        vec![ALPHA, repair],
        "`satisfies` is the canonical ordered closure: the root and its repair"
    );
    let task_merged = driven
        .log
        .iter()
        .find_map(|event| match &event.body {
            TopologyEventBody::TaskMerged { data }
                if data.sequence == crate::topology::events::SequenceId(2) =>
            {
                Some(data)
            }
            _ => None,
        })
        .expect("task_merged");
    assert_eq!(
        task_merged.lease_release,
        crate::topology::events::MergeLeaseRelease::Lineage { root: ALPHA },
        "the publication that settles the root releases the lineage lease"
    );

    let fold = replayed(&fixture);
    assert_eq!(fold.task_state(ALPHA), Some(TaskState::Merged));
    assert_eq!(fold.task_state(repair), Some(TaskState::Merged));
    assert!(
        !fold.leases().expect("started").any_candidate_or_lineage(),
        "no lineage lease survives the publication"
    );
    assert!(fold.queue().expect("started").is_empty());
    assert!(!driven.transaction_open);
    assert_eq!(driven.pipeline_held, 0);
    assert_eq!(driven.entitlements_held, 0);
    assert!(driven.invocations_balance);
    assert!(
        ref_target(&fixture, candidate.candidate_ref.as_str()).is_some(),
        "R11: the rejected candidate's candidates ref is never pruned while the run can resume"
    );
    assert_eq!(
        ref_target(&fixture, fixture.started.integration_ref.as_str()).as_deref(),
        Some(merged.proposed_sha.as_str()),
        "the integration ref is at the lineage candidate the publication named"
    );

    // What the worker saw and what was published, as bytes against the
    // commits, never as SHAs against each other: PR #249's refusals review
    // (M6) kept the index right and overwrote the checkout, and every SHA
    // oracle stayed green while the corruption was published.
    let blob = |commit: &str, path: &str| {
        String::from_utf8(
            crate::workspace_manager::fixture::git_out(
                &fixture.repo_root,
                &["show", &format!("{commit}:{path}")],
            )
            .stdout,
        )
        .expect("a text fixture file")
    };
    let source_bytes = blob(candidate.commit_sha.as_str(), "candidate.txt");
    let merged_before = blob(&head_before, "other.txt");
    assert_eq!(source_bytes, "the candidate edit\n");
    let worker = driven
        .runs
        .iter()
        .find(|run| run.role == crate::runner::ExecutionRole::Implement)
        .expect("the repair worker was invoked");
    assert_eq!(
        worker.checkout.get("candidate.txt"),
        Some(&source_bytes),
        "the clean materialization hands the worker the protected source's bytes: {:?}",
        worker.checkout
    );
    assert_eq!(
        worker.checkout.get("other.txt"),
        Some(&merged_before),
        "and the content already merged at its base, untouched: {:?}",
        worker.checkout
    );
    assert_eq!(
        blob(merged.proposed_sha.as_str(), "candidate.txt"),
        source_bytes,
        "with this fixture's no-edit worker, publishing the repair preserves the source's bytes"
    );
    assert_eq!(
        blob(merged.proposed_sha.as_str(), "other.txt"),
        merged_before,
        "and the already merged content"
    );
}

/// DESIGN §4 (6): "Questions never stop the runnable frontier", and the
/// loop's first branch: a delivered answer is ingested before any other work
/// is admitted. Beta is genuinely runnable and a halting decline is already
/// delivered — the decline is ingested first, beta never dispatches, and no
/// process runs. PR #249's refusals review showed the admission fixtures
/// could not tell: with nothing else runnable, ingestion removed (M4) or the
/// non-blocking poll replaced by the blocking resolve (M5) both passed,
/// because the hard block delivered the same answer a step later. Here the
/// poll is the only source that answers, and beta is what the step spends
/// on if the poll is skipped.
#[test]
fn a_delivered_answer_is_ingested_before_unrelated_runnable_work_dispatches() {
    let fixture = Fixture::build(
        "answer-before-frontier",
        Damage {
            two_tasks: true,
            no_automatic_repairs: true,
            ..Damage::default()
        },
    );
    let alpha = plant_queued_candidate(&fixture);
    let events = TopologyFold::parse_log(&fixture.log_bytes()).expect("events parse");
    let fold = TopologyFold::replay(fixture.inputs(), &events).expect("events replay");
    let paths = PathSet::Prefixes {
        paths: vec![GitPath("candidate.txt".to_owned())],
    };
    let rejection = crate::engine::topology::repair::merge_rejected(
        &fold,
        &FixedIds,
        &alpha.candidate,
        fixture.base_sha.clone(),
        crate::topology::events::SequenceId(0),
        crate::topology::events::RejectionDisposition::Conflict {
            paths: paths.clone(),
        },
        paths,
    )
    .expect("alpha's rejection registers an over-limit repair");
    let repair = rejection.repair.key;
    append_events(
        &fixture,
        &[TopologyEventBody::MergeRejected {
            data: Box::new(rejection),
        }],
    );
    let fold = replayed(&fixture);
    assert!(
        fold.ready(BETA),
        "the unrelated task must really be runnable, or this test proves nothing"
    );
    assert_eq!(fold.task_state(repair), Some(TaskState::AwaitingInput));

    let driven = drive(
        &fixture,
        &DriveSeams {
            answer: Some(crate::ir::Answer::Declined),
            halts_run: true,
            ..DriveSeams::default()
        },
        1,
    );
    assert!(
        matches!(
            driven.progress.first(),
            Some(Ok(Progress::Answered {
                key,
                declined: true,
                ..
            })) if *key == repair
        ),
        "an already delivered halting decline is ingested before unrelated work: {:?}",
        driven.progress
    );
    assert!(
        !driven.log.iter().any(|event| matches!(
            &event.body,
            TopologyEventBody::TaskDispatched { data } if data.key == BETA
        )),
        "beta must not dispatch after a delivered halting decline"
    );
    assert!(driven.runs.is_empty(), "no process ran: {:?}", driven.runs);
    assert!(replayed(&fixture).run_is_ending());
}

#[test]
fn synthetic_cherry_pick_residue_unreferenced_objects_and_cherry_pick_head_then_forced_reclaim_converges()
 {
    let fixture = Fixture::build(
        "synthetic-residue",
        Damage {
            two_tasks: true,
            ..Damage::default()
        },
    );
    let (planted, head) = plant_stale_queued_candidate(&fixture);
    let staging = plant_staging_worktree(&fixture, 1, head.as_str());
    let git_dir = worktree_git_dir(&staging);

    let orphan_file = fixture.root.join("orphan-bytes");
    crate::workspace_manager::fixture::write_file(&orphan_file, b"orphaned by a killed pick\n");
    let blob = crate::workspace_manager::fixture::git(
        &staging,
        &[
            "hash-object",
            "-w",
            orphan_file.to_str().expect("utf-8 scratch path"),
        ],
    );
    let tree = crate::workspace_manager::fixture::git(&staging, &["rev-parse", "HEAD^{tree}"]);
    let dangling = crate::workspace_manager::fixture::git(
        &staging,
        &[
            "commit-tree",
            &tree,
            "-p",
            head.as_str(),
            "-m",
            "upstroke: a proposal the pick never published",
        ],
    );
    for (name, content) in [
        ("CHERRY_PICK_HEAD", format!("{}\n", planted.commit)),
        ("MERGE_MSG", "upstroke: alpha attempt 1\n".to_owned()),
        ("index.lock", String::new()),
        ("sequencer/todo", format!("pick {} alpha\n", planted.commit)),
    ] {
        crate::workspace_manager::fixture::write_file(&git_dir.join(name), content.as_bytes());
    }

    let site = EffectSiteId::Object(ObjectSite::ProposalCherryPick);
    let target = crate::workspace_manager::ResidueTarget::new(&fixture.repo_root)
        .at(&staging)
        .from_base(head.as_str());
    assert_eq!(
        crate::workspace_manager::classify_object_residue(site, &target).expect("classified"),
        crate::topology::effects::ObjectResidue::Internal
    );
    let elements = crate::workspace_manager::observed_residue_elements(site, &target)
        .expect("the elements are observable");
    for element in [
        crate::topology::effects::ResidueElement::CherryPickHead,
        crate::topology::effects::ResidueElement::MergeMsg,
        crate::topology::effects::ResidueElement::IndexLock,
        crate::topology::effects::ResidueElement::SequencerState,
    ] {
        assert!(
            elements.contains(&element),
            "{element:?} was planted and not observed: {elements:?}"
        );
    }

    let (_, handle) = resume_with_real_refs(&fixture, &harness())
        .expect("the resume reclaims the residue rather than refusing");
    assert_staging_residue_reclaimed(&fixture, &staging, &handle);
    drop(handle);
    for object in [&blob, &dangling] {
        assert!(
            crate::workspace_manager::fixture::git_out(
                &fixture.repo_root,
                &["cat-file", "-e", object]
            )
            .status
            .success(),
            "an object the pick wrote is Git's once unreferenced, never deleted by recovery"
        );
    }

    let driven = drive(&fixture, &DriveSeams::default(), 1);
    assert!(
        matches!(
            driven.progress.first(),
            Some(Ok(Progress::Integrated {
                key: ALPHA,
                sequence: crate::topology::events::SequenceId(1),
                ..
            }))
        ),
        "the candidate integrates under the sequence the residue held: {:?}",
        driven.progress
    );
    let published =
        ref_target(&fixture, fixture.started.integration_ref.as_str()).expect("the ref moved");
    assert_eq!(
        crate::workspace_manager::fixture::git(
            &fixture.repo_root,
            &["rev-parse", &format!("{published}^")]
        ),
        head.0,
        "the fresh pick's proposal sits on the moved head, not on the residue"
    );
}

fn plant_integration_lock(fixture: &Fixture, content: &[u8]) -> PathBuf {
    let lock = fixture
        .git_dir
        .join(format!("{}.lock", fixture.started.integration_ref.as_str()));
    crate::workspace_manager::fixture::write_file(&lock, content);
    lock
}

fn assert_publication_completed(fixture: &Fixture, planted: &PlantedTransaction, lock: &Path) {
    assert!(
        !lock.exists(),
        "the reclaimed lock is gone: {}",
        lock.display()
    );
    assert_eq!(
        ref_target(fixture, fixture.started.integration_ref.as_str()).as_deref(),
        Some(planted.commit.as_str()),
        "the compare-and-swap moved the integration ref to the proposal"
    );
    assert_eq!(
        merged_sequences(fixture),
        vec![0],
        "and task_merged was appended once"
    );
}

#[test]
fn an_empty_ref_lock_left_by_a_killed_compare_and_swap_is_reclaimed_and_the_publication_completes()
{
    let fixture = Fixture::healthy("cas-lock-empty");
    let planted = plant_prepared_fast(&fixture);
    let lock = plant_integration_lock(&fixture, b"");

    let harness = harness();
    resume_with_real_refs(&fixture, &harness).expect(
        "the resume reclaims the lock its own killed write left and completes the publication",
    );
    assert_eq!(
        cas_integration_entries(&harness),
        1,
        "one compare-and-swap, at its site"
    );
    assert_publication_completed(&fixture, &planted, &lock);
}

#[test]
fn a_ref_lock_naming_the_authorized_proposal_is_reclaimed_with_or_without_its_newline() {
    for (tag, newline) in [("cas-lock-named", "\n"), ("cas-lock-named-cut", "")] {
        let fixture = Fixture::healthy(tag);
        let planted = plant_prepared_fast(&fixture);
        let lock = plant_integration_lock(
            &fixture,
            format!("{}{newline}", planted.commit.as_str()).as_bytes(),
        );
        resume_with_real_refs(&fixture, &harness())
            .unwrap_or_else(|error| panic!("{tag}: the resume did not complete: {error}"));
        assert_publication_completed(&fixture, &planted, &lock);
    }
}

#[test]
fn a_ref_lock_naming_another_object_is_left_and_refuses_resumably_until_removed() {
    let fixture = Fixture::healthy("cas-lock-foreign");
    let planted = plant_prepared_fast(&fixture);
    let lock = plant_integration_lock(
        &fixture,
        format!("{}\n", fixture.base_sha.as_str()).as_bytes(),
    );
    let before = fixture.log_bytes();

    let locked = harness();
    let text = message(
        &resume_with_real_refs(&fixture, &locked)
            .expect_err("a lock naming a value this swap would not write is not the engine's"),
    );
    assert!(
        text.contains("names a value this write would not produce"),
        "the refusal says why the lock was left: {text}"
    );
    assert!(
        text.contains("integration.lock"),
        "and names the lock: {text}"
    );
    assert_eq!(
        cas_integration_entries(&locked),
        1,
        "the swap was attempted once, as T-FAST's resume action asks"
    );
    assert_eq!(
        ref_target(&fixture, fixture.started.integration_ref.as_str()).as_deref(),
        Some(fixture.base_sha.as_str()),
        "the ref is unchanged"
    );
    assert_eq!(
        fixture.log_bytes(),
        before,
        "nothing was appended: resumable"
    );
    assert!(lock.exists(), "the lock was left in place for an operator");

    crate::workspace_manager::fixture::remove_file(&lock);
    resume_with_real_refs(&fixture, &harness())
        .expect("with the lock gone the authorized publication completes");
    assert_publication_completed(&fixture, &planted, &lock);
}

#[test]
fn a_ref_lock_on_a_packed_integration_ref_is_left_and_refuses_resumably_until_removed() {
    let fixture = Fixture::healthy("cas-lock-packed");
    let planted = plant_prepared_fast(&fixture);
    crate::workspace_manager::fixture::git(&fixture.repo_root, &["pack-refs", "--all"]);
    assert!(
        !fixture
            .git_dir
            .join(fixture.started.integration_ref.as_str())
            .exists(),
        "pack-refs packed the integration ref and pruned its loose file"
    );
    let lock = plant_integration_lock(&fixture, b"");
    let before = fixture.log_bytes();

    let text = message(
        &resume_with_real_refs(&fixture, &harness())
            .expect_err("a lock on a packed ref may be a prune's, and the repository cannot say"),
    );
    assert!(
        text.contains("the ref is in packed-refs"),
        "the refusal says why the lock was left: {text}"
    );
    assert_eq!(
        ref_target(&fixture, fixture.started.integration_ref.as_str()).as_deref(),
        Some(fixture.base_sha.as_str()),
        "the ref is unchanged, read from the packed file"
    );
    assert_eq!(
        fixture.log_bytes(),
        before,
        "nothing was appended: resumable"
    );
    assert!(lock.exists(), "the lock was left in place");

    crate::workspace_manager::fixture::remove_file(&lock);
    resume_with_real_refs(&fixture, &harness())
        .expect("with the lock gone the swap writes the loose ref over the packed copy");
    assert_publication_completed(&fixture, &planted, &lock);
}

#[cfg(unix)]
#[test]
fn a_surviving_ref_writer_of_the_dead_coordinator_refuses_the_resume_until_it_exits() {
    let fixture = Fixture::healthy("cas-lock-live-writer");
    let planted = plant_prepared_fast(&fixture);
    let lock = plant_integration_lock(&fixture, b"");
    let mut writer = crate::workspace_manager::fixture::spawn_ready_helper(
        "rundir::tests::cleanup_hold_child",
        &[("UPSTROKE_TEST_CLEANUP_DIR", fixture.public().as_os_str())],
    );
    writer
        .await_line("held", Duration::from_secs(30))
        .or_fail("the writer never took its hold");
    let before = fixture.log_bytes();

    let text = message(
        &resume_with_real_refs(&fixture, &harness())
            .expect_err("the resume is refused while a writer of the run is alive"),
    );
    assert!(
        text.contains("still has a process of its own alive"),
        "the refusal is the worktree lease's observation of the run's cleanup lease: {text}"
    );
    assert!(
        lock.exists(),
        "nothing reclaimed a lock its writer may still be about to rename"
    );
    assert_eq!(
        fixture.log_bytes(),
        before,
        "nothing was appended: resumable"
    );

    drop(writer);
    let (_, handle) = resume_with_real_refs(&fixture, &harness())
        .expect("once the writer is gone the lock is stale and the publication completes");
    assert_publication_completed(&fixture, &planted, &lock);
    assert_log_replays_twice_equal(&fixture, Some(&handle.fold), "after the resume");
}

#[cfg(target_os = "linux")]
pub(super) fn assert_a_later_resume_whose_every_rest_is_refused_reaches_production(trunk: &str) {
    let status = crate::workspace_manager::fixture::run_kill_child_within(
        "engine::topology::recover::tests::a_later_resume_whose_every_rest_is_refused_child",
        &[(
            "UPSTROKE_TEST_REST_REFUSED_TRUNK",
            std::ffi::OsStr::new(trunk),
        )],
        Duration::from_secs(60),
    );
    assert!(
        status.is_some_and(|status| status.success()),
        "the later resume through `{trunk}`, every rest of its thread refused, came back to its \
         100 ms bound and reached production in a process of its own: {status:?} -- `None` is a \
         wait that never came back, its process killed at the end of the bound"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn a_later_resume_through_resume_as_certified_by_whose_every_rest_is_refused_reaches_production_at_its_bound()
 {
    assert_a_later_resume_whose_every_rest_is_refused_reaches_production("resume_as_certified_by");
}

#[cfg(target_os = "linux")]
#[test]
fn a_later_resume_through_resume_holding_manager_whose_every_rest_is_refused_reaches_production_at_its_bound()
 {
    assert_a_later_resume_whose_every_rest_is_refused_reaches_production("resume_holding_manager");
}

#[test]
fn every_packet_named_recovery_action_has_a_production_caller() {
    const CLAUSES: &[(&str, crate::effects::census_domain::Call, &str)] = &[
        (
            "prune_orphan_pin",
            crate::effects::census_domain::Call::Free,
            "transaction_fault_matrix[T-CAND-OBJ].resume_action (b): delete the exact orphan pin \
             expected-old",
        ),
        (
            "refuse_unexpected_refs",
            crate::effects::census_domain::Call::Method,
            "transaction_fault_matrix[T-CAND-OBJ].refusal_condition: an unexpected ref under the \
             run namespace",
        ),
        (
            "expected_refs",
            crate::effects::census_domain::Call::Free,
            "the entitlement `refuse_unexpected_refs` refuses against, derived from the fold",
        ),
        (
            "finish_promotions",
            crate::effects::census_domain::Call::Free,
            "transaction_fault_matrix[T-CAND-REF].resume_action: verify, create the ref, append \
             task_candidate_created, prune the pin",
        ),
        (
            "recreate_open_no_attempt",
            crate::effects::census_domain::Call::Free,
            "transaction_fault_matrix[T-DISPATCH].resume_action: verify the worktree or recreate it",
        ),
        (
            "settle_interrupted",
            crate::effects::census_domain::Call::Free,
            "transaction_fault_matrix[T-ATTEMPT].resume_action: append attempt_interrupted",
        ),
        (
            "close_retained_idle",
            crate::effects::census_domain::Call::Free,
            "transaction_fault_matrix[T-RETAINED].resume_action: a fresh process closes it in \
             recovery",
        ),
        (
            "ensure_recorded_integration_ref",
            crate::effects::census_domain::Call::Free,
            "transaction_fault_matrix[T-RUNSTART].resume_action: P7/P8 create the ref zero-old at \
             the recorded base",
        ),
        (
            "finish_integration",
            crate::effects::census_domain::Call::Free,
            "transaction_fault_matrix[T-FAST/T-PREPARED/T-VERIFY].resume_action: complete an \
             authorized publication after the barrier, or settle a verification interrupted",
        ),
        (
            "resume_open_no_attempt",
            crate::effects::census_domain::Call::Free,
            "transaction_fault_matrix[T-DISPATCH].resume_action: continue attempt (no spend \
             repeats)",
        ),
    ];

    let mut skipped_rel: std::collections::BTreeSet<PathBuf> = std::collections::BTreeSet::new();
    let sources: Vec<(PathBuf, String)> = {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut all = Vec::new();
        let mut stack = vec![root.clone()];
        while let Some(dir) = stack.pop() {
            for entry in std::fs::read_dir(&dir).expect("src is readable") {
                let path = entry.expect("a directory entry").path();
                if path.is_dir() {
                    stack.push(path);
                } else if path.extension().is_some_and(|ext| ext == "rs") {
                    all.push(path);
                }
            }
        }
        let test_modules = crate::effects::census_domain::whole_file_test_modules(&root, &all, 13);
        let mut out = Vec::new();
        {
            for path in all {
                let relative = path.strip_prefix(&root).unwrap_or(&path).to_path_buf();
                if test_modules.contains(&path) {
                    skipped_rel.insert(relative);
                    continue;
                }
                let source = std::fs::read_to_string(&path).expect("a source file");
                out.push((relative, crate::effects::production_code(&source)));
            }
        }
        out
    };
    assert!(
        sources.len() > 20,
        "the walk found {} sources, so its zero counts would prove nothing",
        sources.len()
    );
    let expected_skipped: std::collections::BTreeSet<PathBuf> =
        crate::effects::tests::cfg::WHOLE_FILE_TEST_MODULES
            .iter()
            .map(|p| p.components().collect::<PathBuf>())
            .collect();
    assert_eq!(
        skipped_rel, expected_skipped,
        "the skipped out-of-line test modules must match `WHOLE_FILE_TEST_MODULES` by exact \
         relative `PathBuf`, so no registered whole-file test module can enter the production \
         scan and no registered path can be silently substituted"
    );
    let test_only_suffixes: [&[u8]; 7] = [
        b"tests.rs",
        b"scaffold.rs",
        b"premove.rs",
        b"fake.rs",
        b"fixture.rs",
        b"scratch_tree.rs",
        b"readiness.rs",
    ];
    let recover_tests_dir = Path::new("engine")
        .join("topology")
        .join("recover")
        .join("tests");
    assert!(
        sources.iter().all(|(rel, _)| {
            !expected_skipped.contains(rel)
                && !rel.starts_with(&recover_tests_dir)
                && rel.file_name().is_none_or(|name| {
                    let bytes = name.as_encoded_bytes();
                    !test_only_suffixes
                        .iter()
                        .any(|suffix| bytes.ends_with(suffix))
                })
        }),
        "a registered `WHOLE_FILE_TEST_MODULES` file, an `engine/topology/recover/tests/*` \
         submodule, or a file matching the seven test-only filename suffixes entered the \
         production scan"
    );

    let mut uncalled: Vec<String> = Vec::new();
    let mut undefined: Vec<String> = Vec::new();
    for (name, form, clause) in CLAUSES {
        let defined: usize = sources
            .iter()
            .map(|(_, code)| code.matches(&format!("fn {name}(")).count())
            .sum();
        if defined == 0 {
            undefined.push((*name).to_owned());
        }
        let calls: usize = sources
            .iter()
            .map(|(_, code)| crate::effects::census_domain::production_calls(code, name, *form))
            .sum();
        if calls == 0 {
            uncalled.push(format!("`{name}` performs `{clause}`"));
        }
    }

    assert!(
        undefined.is_empty(),
        "these are named as performing a packet clause and no production item of that name \
         exists, so the row below cannot fail for the right reason and has been passing on \
         somebody else's call sites: {undefined:?}"
    );

    assert!(
        uncalled.is_empty(),
        "these implement a packet clause and nothing in production calls them, so the clause is \
         not performed by any run — which is how this slice shipped a converged promotion that \
         stalled forever and a resumed run that forgot its spend:\n  {}",
        uncalled.join("\n  ")
    );
}

struct BlockNthSnapshotAdd {
    rest: HarnessTopologyHooks,
    blocked: PathBuf,
    at: usize,
    adds: usize,
}

impl crate::workspace_manager::EffectHooks for BlockNthSnapshotAdd {
    fn phase(&mut self, site: EffectSiteId, phase: HookPhase) -> Injection {
        if site == EffectSiteId::Snapshot(crate::topology::effects::SnapshotSite::Add)
            && phase == HookPhase::Before
        {
            self.adds += 1;
            if self.adds == self.at {
                crate::workspace_manager::fixture::write_file(
                    &self.blocked.join("occupied"),
                    b"a foreign non-empty directory",
                );
            }
        }
        Injection::Proceed
    }

    fn refusal_cause(&self) -> Option<String> {
        None
    }
}

impl TopologyHooks for BlockNthSnapshotAdd {
    fn effects(&mut self) -> &mut dyn crate::workspace_manager::EffectHooks {
        self
    }

    fn rundir(&mut self) -> &mut dyn crate::rundir::RunDirHooks {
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

#[test]
fn a_completed_integration_review_is_charged_when_the_next_reviewers_snapshot_fails() {
    let fixture = Fixture::build(
        "paid-review-then-failed-snapshot",
        Damage {
            two_tasks: true,
            integration_second_opinion: true,
            ..Damage::default()
        },
    );
    plant_stale_verification(&fixture);
    let blocked = fixture
        .manager()
        .slot_path(&crate::workspace_manager::Slot::Snapshot {
            name: crate::workspace_manager::SnapshotName::integration_review(2, 1),
        });
    let mut hooks = BlockNthSnapshotAdd {
        rest: HarnessTopologyHooks::new(harness()),
        blocked,
        at: 3,
        adds: 0,
    };
    let driven = drive_hooked(
        &fixture,
        &DriveSeams {
            review_cost_usd: Some(2.5),
            run_ceiling_usd: Some(2.2),
            ..DriveSeams::default()
        },
        3,
        &mut hooks,
    );

    let unavailable = unavailable_terminals(&driven.log);
    assert_eq!(
        unavailable.len(),
        1,
        "the failed snapshot settles one unavailable terminal: {unavailable:?}"
    );
    assert!(
        matches!(
            driven.progress.first(),
            Some(Ok(crate::engine::topology::run::Progress::Unavailable {
                parked: false,
                ..
            }))
        ),
        "the second snapshot's Git error is an infrastructure deferral, not a park and not the \
         end of the command: {:?}",
        driven.progress
    );
    assert!(
        (driven.spend_after - driven.spend_before - 2.5).abs() < 1e-9,
        "the review that returned is charged live even though the judgement it belonged to \
         failed afterwards: {} -> {}",
        driven.spend_before,
        driven.spend_after
    );
    assert!(
        driven.spend_before < 2.2 && driven.spend_after > 2.2,
        "the ceiling sits between the replayed and the live total: {} < 2.2 < {}",
        driven.spend_before,
        driven.spend_after
    );
    assert_eq!(
        driven.reviewer_models.len(),
        1,
        "one review crossed the ceiling, so this incarnation admits no further review: {:?}",
        driven.reviewer_models
    );
    assert_eq!(
        unavailable
            .iter()
            .map(|terminal| terminal
                .reviews
                .iter()
                .map(|review| review.cost_usd)
                .collect::<Vec<_>>())
            .collect::<Vec<_>>(),
        vec![vec![Some(2.5)]],
        "the deferred terminal carries the pass that returned, which is the whole of the spend \
         this verification made: {unavailable:?}"
    );
    let replayed = crate::engine::topology::select::Spend::replay(&driven.log).run_total();
    assert!(
        (replayed - driven.spend_after).abs() < 1e-9,
        "and a replay charges it again, so a restart is refused where this incarnation was: \
         {replayed} vs {}",
        driven.spend_after
    );
}

#[test]
fn a_reviewer_whose_process_never_started_is_a_runner_spawn_failure() {
    use crate::error::ProcessFate;
    use crate::topology::events::{InfrastructureKind, UnavailableCause, UnavailableOutcome};

    let cause = |tag: &str, fate: ProcessFate| {
        let fixture = Fixture::build(
            tag,
            Damage {
                two_tasks: true,
                ..Damage::default()
            },
        );
        plant_stale_verification(&fixture);
        let driven = drive(
            &fixture,
            &DriveSeams {
                review_fails: Some(fate),
                ..DriveSeams::default()
            },
            1,
        );
        let terminals = unavailable_terminals(&driven.log);
        assert_eq!(
            terminals.len(),
            1,
            "the reviewer's runner failure settles exactly one terminal: {terminals:?}"
        );
        let terminal = terminals
            .first()
            .expect("the terminal just counted")
            .clone();
        assert!(
            matches!(terminal.outcome, UnavailableOutcome::Deferred { .. }),
            "containment and deferral are unchanged by the attribution: {:?}",
            terminal.outcome
        );
        terminal.cause
    };

    assert_eq!(
        cause("reviewer-never-started", ProcessFate::NeverStarted),
        UnavailableCause::Infrastructure {
            kind: InfrastructureKind::RunnerSpawnFailure
        },
        "a reviewer's process that was never started is the runner's failure, not the \
         reviewer's answer"
    );
    assert_eq!(
        cause("reviewer-gone", ProcessFate::Gone),
        UnavailableCause::Infrastructure {
            kind: InfrastructureKind::ReviewUnavailable
        },
        "and a reviewer whose process started and is now gone is still an unavailable review: \
         INV-23 names the never-started fate and no other"
    );
}
