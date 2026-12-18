#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

pub(super) fn run_closure_refuses_an_in_flight_generation_and_an_unresolved_transaction_before_any_append()
 {
    use crate::engine::topology::closure;

    let in_flight = Fixture::build(
        "closure-in-flight",
        Damage {
            extra: vec![dispatched(), attempt_started(1)],
            ..Damage::default()
        },
    );
    let fold = replayed(&in_flight);
    let shapes = closure::unclosable(&fold);
    assert!(
        shapes.len() == 1 && shapes[0].contains("is in flight"),
        "an attempt started and never settled is the in-flight shape: {shapes:?}"
    );
    let text = closure::refuse_unclosable(&fold)
        .expect_err("closure refuses a log with an attempt in flight")
        .to_string();
    assert!(
        text.contains("is in flight")
            && text.contains("PR11")
            && text.contains("nothing was appended"),
        "{text}"
    );

    let mut trace = crate::topology::census::tests::deferred_verification_trace();
    let outage = trace
        .pop()
        .expect("the trace ends in the outage that deferred the candidate");
    assert!(
        matches!(
            outage.body,
            TopologyEventBody::MergeVerificationUnavailable { .. }
        ),
        "{:?}",
        outage.body.kind()
    );
    let unresolved = TopologyFold::replay(crate::topology::census::tests::inputs(), &trace)
        .expect("a verification started and never settled replays");
    assert!(unresolved.transaction().is_some());
    let shapes = closure::unclosable(&unresolved);
    assert!(
        shapes.len() == 1 && shapes[0].contains("is unresolved"),
        "a verification started and never settled is the unresolved-transaction shape: {shapes:?}"
    );
    let text = closure::refuse_unclosable(&unresolved)
        .expect_err("closure refuses a log with an integration sequence open")
        .to_string();
    assert!(
        text.contains("is unresolved")
            && text.contains("PR11")
            && text.contains("nothing was appended"),
        "{text}"
    );
}

pub(super) fn run_over_budget_prefix_without_budget_exceeded_is_not_ending() {
    use crate::topology::events::DerivedOutcome;

    let fixture = Fixture::build(
        "closure-over-budget",
        Damage {
            extra: vec![
                dispatched(),
                attempt_started(1),
                attempt_finished(
                    1,
                    AttemptSettlement::Closed {
                        transition: SettlementTransition::Retry,
                        lease: LeaseDisposition::PredictedReleased,
                    },
                ),
            ],
            ..Damage::default()
        },
    );
    let before = replayed(&fixture);
    assert!(before.ready(ALPHA) && before.structurally_admissible());
    assert!(before.budget_stop().is_none());
    assert_eq!(
        before.derived_outcome(),
        DerivedOutcome::NotEnding,
        "whatever the (unmodeled) spend, a state with admissible work and no \
         `budget_exceeded` is not ending"
    );
    let text = refuses_end(&before, RunOutcome::BudgetExceeded, None);
    assert!(text.contains("not ending"), "{text}");

    let driven = drive(
        &fixture,
        &DriveSeams {
            run_ceiling_usd: Some(0.000_001),
            ..DriveSeams::default()
        },
        3,
    );
    assert!(
        matches!(driven.progress.first(), Some(Ok(Progress::BudgetExceeded))),
        "the ceiling refuses alpha's next spawn and records it before any effect: {:?}",
        driven.progress
    );
    assert!(
        matches!(
            driven.progress.get(1),
            Some(Ok(Progress::Finished {
                outcome: RunOutcome::BudgetExceeded,
                closed: 0,
                ..
            }))
        ),
        "with the record durable, closure ends the run for budget: {:?}",
        driven.progress
    );
    assert!(
        matches!(driven.progress.get(2), Some(Err(error)) if error.to_string().contains("already finished as `budget exceeded`")),
        "{:?}",
        driven.progress
    );
    let kinds = durable_kinds(&fixture);
    assert_eq!(
        &kinds[kinds.len() - 2..],
        ["budget_exceeded", "run_finished"],
        "`budget_exceeded` precedes the budget-driven end: {kinds:?}"
    );
    assert!(driven.runs.is_empty(), "nothing spawned after the stop");
    assert_eq!(driven.entitlements_held, 0);
}

pub(super) fn run_run_finished_complete_refused_with_queued_candidate() {
    use crate::topology::events::DerivedOutcome;

    let fixture = Fixture::healthy("closure-queued-candidate");
    let planted = plant_queued_candidate(&fixture);
    let fold = replayed(&fixture);
    assert!(
        fold.integration_admissible(),
        "the queued candidate is eligible"
    );
    assert_eq!(fold.derived_outcome(), DerivedOutcome::NotEnding);
    let text = refuses_end(&fold, RunOutcome::Complete, None);
    assert!(
        text.contains("complete") && text.contains("not ending"),
        "{text}"
    );
    refuses_end(&fold, RunOutcome::Parked, None);

    let driven = drive(&fixture, &DriveSeams::default(), 3);
    assert!(
        matches!(
            driven.progress.first(),
            Some(Ok(Progress::Integrated { key: ALPHA, .. }))
        ),
        "the loop integrates the queued candidate rather than ending: {:?}",
        driven.progress
    );
    assert!(
        matches!(
            driven.progress.get(1),
            Some(Ok(Progress::Finished {
                outcome: RunOutcome::Complete,
                closed: 0,
                ..
            }))
        ),
        "and ends Complete once the queue is empty and every task terminal: {:?}",
        driven.progress
    );
    assert_eq!(
        ref_target(&fixture, planted.candidate.candidate_ref.as_str()),
        None,
        "Complete finalization prunes the candidates ref (R11)"
    );
    assert!(report_of(&fixture).retained_candidates.is_empty());
    assert_eq!(finished_events(&driven.log).len(), 1);
}

pub(super) fn run_run_finished_parked_refused_with_admissible_work() {
    use crate::topology::events::DerivedOutcome;

    let fixture = Fixture::two_tasks("closure-parked-admissible");
    append_events(
        &fixture,
        &[
            dispatched(),
            attempt_started_in(&fixture, 1),
            parked_settlement(1, "q-alpha-parked"),
        ],
    );
    let fold = replayed(&fixture);
    assert_eq!(fold.task_state(ALPHA), Some(TaskState::AwaitingInput));
    assert!(fold.questions_open() && fold.ready(BETA));
    assert_eq!(fold.derived_outcome(), DerivedOutcome::NotEnding);
    let text = refuses_end(&fold, RunOutcome::Parked, None);
    assert!(
        text.contains("parked") && text.contains("not ending"),
        "{text}"
    );
    refuses_end(&fold, RunOutcome::Complete, None);

    let driven = drive(&fixture, &DriveSeams::default(), 1);
    assert!(
        matches!(
            driven.progress.first(),
            Some(Ok(Progress::Settled { key: BETA, .. }))
        ),
        "the open question parks alpha alone; beta runs: {:?}",
        driven.progress
    );
    assert!(
        finished_events(&driven.log).is_empty(),
        "nothing ended the run while work was admissible"
    );
}

pub(super) fn run_run_finished_budget_exceeded_refused_after_halting_drain_settlement() {
    use crate::topology::events::DerivedOutcome;

    let fixture = Fixture::healthy("closure-halting-drain");
    let mut hooks = HarnessTopologyHooks::new(harness());
    let (_, mut handle) = resume_as(&fixture, RESUMER, &runtime_holding_the_record(), &mut hooks)
        .expect("the started run resumes");
    let epoch = handle.fold.epoch().expect("the resume opened an epoch").0;
    plant_live(
        &fixture,
        &mut handle,
        vec![
            dispatched(),
            attempt_started(1),
            budget_exceeded(epoch),
            attempt_finished(
                1,
                AttemptSettlement::Closed {
                    transition: SettlementTransition::Failed {
                        halts_run: true,
                        reason: "the drained settlement halts".to_owned(),
                    },
                    lease: LeaseDisposition::PredictedReleased,
                },
            ),
        ],
        &mut hooks,
    );
    let fold = handle.fold.clone();
    assert!(fold.budget_stop().is_some() && fold.halted_at() == Some(ALPHA));
    assert_eq!(
        fold.derived_outcome(),
        DerivedOutcome::Ending(RunOutcome::Halted),
        "halt outranks budget"
    );
    let text = refuses_end(&fold, RunOutcome::BudgetExceeded, None);
    assert!(text.contains("budget") && text.contains("halted"), "{text}");
    accepts_end(&fold, RunOutcome::Halted, Some(ALPHA));

    let seams = DriveSeams::default();
    let runner = driven_runner(&seams);
    let driven = drive_handle(&fixture, handle, &seams, 1, &runner, &mut hooks);
    assert!(
        matches!(
            driven.progress.first(),
            Some(Ok(Progress::Finished {
                outcome: RunOutcome::Halted,
                closed: 0,
                ..
            }))
        ),
        "{:?}",
        driven.progress
    );
    let ends = finished_events(&driven.log);
    assert_eq!(ends.len(), 1);
    assert_eq!(
        (ends[0].outcome.clone(), ends[0].halted_at),
        (RunOutcome::Halted, Some(ALPHA))
    );
    assert!(
        ref_target(&fixture, fixture.started.integration_ref.as_str()).is_some(),
        "the integration ref is not finalization's to touch"
    );
}

pub(super) fn run_run_finished_halted_accepted_after_declined_verification_park() {
    let options =
        crate::engine::coordinator::topology_question_options(crate::ir::QuestionKind::Clarify);
    let fixture = Fixture::two_tasks("closure-declined-park");
    let (candidate, _, _) = plant_stale_verification(&fixture);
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
                        id: crate::ir::QuestionId("q-park-declined".to_owned()),
                        key: ALPHA,
                        kind: crate::ir::QuestionKind::Clarify,
                        context: "integration verification needs a person".to_owned(),
                        options,
                    },
                },
                reviews: Vec::new(),
            },
        }],
    );
    let driven = drive(
        &fixture,
        &DriveSeams {
            answer: Some(crate::ir::Answer::Declined),
            answer_delivery: AnswerDelivery::Blocking,
            halts_run: true,
            ..DriveSeams::default()
        },
        3,
    );
    assert!(
        matches!(
            driven.progress.first(),
            Some(Ok(Progress::Answered {
                key: ALPHA,
                declined: true,
                ..
            }))
        ),
        "the hard block ingests the decline: {:?}",
        driven.progress
    );
    assert!(
        matches!(
            driven.progress.get(1),
            Some(Ok(Progress::Finished {
                outcome: RunOutcome::Halted,
                closed: 0,
                ..
            }))
        ),
        "and the closure ends the run Halted: {:?}",
        driven.progress
    );
    let fold = replayed(&fixture);
    assert_eq!(fold.halted_at(), Some(ALPHA));
    assert_eq!(fold.task_state(ALPHA), Some(TaskState::Failed));
    assert_eq!(fold.finished(), Some(&RunOutcome::Halted));
    assert!(
        fold.queue().expect("started").is_empty(),
        "a declined verification park consumes the queue position (R6)"
    );
    assert_eq!(
        ref_target(&fixture, candidate.candidate_ref.as_str()).as_deref(),
        Some(candidate.commit_sha.as_str()),
        "Halted retains the candidates ref (R11, forensic)"
    );
    let report = report_of(&fixture);
    assert_eq!(report.outcome, Some(RunOutcome::Halted));
    assert_eq!(report.halted_at, Some(ALPHA.0));
    assert!(
        report
            .retained_candidates
            .iter()
            .any(|retained| retained.candidates_ref == candidate.candidate_ref.as_str()),
        "and the report lists it: {:?}",
        report.retained_candidates
    );
}

pub(super) fn run_replayed_conflicting_outcome_refused() {
    let fixture = Fixture::build(
        "closure-conflicting-outcome",
        Damage {
            extra: vec![
                dispatched(),
                attempt_started(1),
                parked_settlement(1, "q-alpha-parked"),
                run_finished(RunOutcome::Complete, None),
            ],
            ..Damage::default()
        },
    );
    let events = TopologyFold::parse_log(&fixture.log_bytes()).expect("the forged log parses");
    let error = TopologyFold::replay(fixture.inputs(), &events)
        .expect_err("the checked replay refuses the conflicting outcome");
    assert!(
        matches!(
            error,
            crate::topology::fold::FoldError::OutcomeMismatch { .. }
        ),
        "{error}"
    );
    let text = error.to_string();
    assert!(
        text.contains("complete") && text.contains("parked"),
        "the refusal names both outcomes: {text}"
    );

    let harness = harness();
    let runtime = runtime_holding_the_record();
    let certifies = AlwaysCertifies;
    let given = Given::healthy(&fixture, &runtime, &certifies);
    let before = fixture.log_bytes();
    let (result, _) = resume(&fixture, &harness, &given);
    let refused = message(&result.expect_err("a resume refuses at the barrier"));
    assert!(
        refused.contains("parked") && refused.contains("complete"),
        "the barrier's checked replay carries the same refusal: {refused}"
    );
    assert_eq!(
        fixture.log_bytes(),
        before,
        "nothing appended; the run stays resumable"
    );
    assert!(
        !fixture.public().join("report.json").exists(),
        "no report is derived from a log the fold refuses"
    );
}
