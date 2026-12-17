use super::*;

#[test]
fn each_ladder_decision_maps_to_its_own_settlement() {
    let mut fold = started();
    in_flight(&mut fold, ALEPH, 0);

    let cases: Vec<(
        Next,
        (FailureKind, FailureOrigin),
        SettlementTransition,
        bool,
    )> = vec![
        (
            Next::RetrySameRung { resume: false },
            (FailureKind::GateFailed, FailureOrigin::Worker),
            SettlementTransition::Retry,
            true,
        ),
        (
            Next::Escalate,
            (FailureKind::GateFailed, FailureOrigin::Worker),
            SettlementTransition::Escalated { rung: 1 },
            true,
        ),
        (
            Next::Defer,
            (FailureKind::RateLimited, FailureOrigin::Worker),
            SettlementTransition::Deferred {
                defers: 5,
                reason: "aleph failed its gates".to_owned(),
            },
            false,
        ),
        (
            Next::AskHuman(QuestionKind::Unblock),
            (FailureKind::NeedsHuman, FailureOrigin::Worker),
            SettlementTransition::Parked {
                question: question_for(ALEPH),
            },
            false,
        ),
        (
            Next::Fail,
            (FailureKind::GateFailed, FailureOrigin::Worker),
            SettlementTransition::Failed {
                halts_run: false,
                reason: "aleph failed its gates".to_owned(),
            },
            true,
        ),
    ];

    for (next, failure, expected, spends) in cases {
        let mut request = finished(ALEPH, 0, 1, next);
        request.record = record_failing(1, Some(0.5), Some(failure));
        request.question = Some(question_for(ALEPH));
        let settled = settle_failed(&fold, &request).expect("settles");
        assert_eq!(
            settled.event.settlement,
            AttemptSettlement::Closed {
                transition: expected.clone(),
                lease: LeaseDisposition::PredictedReleased,
            },
            "{next:?} settled wrongly"
        );
        assert_eq!(
            settled.spent_attempt, spends,
            "{next:?} from {failure:?} decided the allowance wrongly. The rule is \
             `ladder::spends_allowance`'s and not this module's: an attempt spends iff \
             the worker ran and produced work to judge"
        );
    }

    let mut request = finished(ALEPH, 0, 1, Next::RetrySameRung { resume: true });
    resuming(&mut request, &SessionId("sess-aleph".to_owned()));
    let settled = settle_failed(&fold, &request).expect("settles");
    assert_eq!(
        settled.event.settlement,
        AttemptSettlement::Retained {
            retained_session: SessionId("sess-aleph".to_owned()),
            retained_incarnation: Epoch(0),
        }
    );

    let sessionless = finished(ALEPH, 0, 1, Next::RetrySameRung { resume: true });
    let settled = settle_failed(&fold, &sessionless).expect("settles");
    assert!(matches!(
        settled.event.settlement,
        AttemptSettlement::Closed {
            transition: SettlementTransition::Retry,
            ..
        }
    ));
}

#[test]
fn the_lease_disposition_is_the_generations_own() {
    let mut fold = started();
    in_flight(&mut fold, BET, 0);
    let settled = settle_failed(&fold, &finished(BET, 0, 1, Next::Fail)).expect("settles");
    let AttemptSettlement::Closed { lease, .. } = settled.event.settlement else {
        panic!("a failure closes");
    };
    assert_eq!(lease, LeaseDisposition::PredictedReleased);
    apply(
        &mut fold,
        &ev(TopologyEventBody::AttemptFinished {
            data: Box::new(settled.event),
        }),
    );
    assert_eq!(fold.task_state(BET), Some(TaskState::Failed));
}

#[test]
fn candidate_prepared_is_the_sole_successful_settlement() {
    use crate::topology::events::CandidatePrepared;

    let prepared_for = |key: TaskKey, generation: u32| CandidatePrepared {
        key,
        generation: GenerationId(generation),
        attempt: Box::new(record(1, Some(0.25))),
        base_sha: sha("base"),
        parent_sha: sha("base"),
        tree_sha: sha("tree"),
        commit_sha: sha("commit"),
        message: "aleph: the judged tree".to_owned(),
        prepared_ref: GitRef("refs/upstroke/prepared/x".to_owned()),
        candidate_ref: GitRef("refs/upstroke/candidates/x".to_owned()),
        actual_paths: PathSet::Prefixes {
            paths: vec![GitPath("src/aleph".to_owned())],
        },
        lease_effect: crate::topology::events::CandidateLeaseEffect::ReplacesPredicted {
            paths: PathSet::Prefixes {
                paths: vec![GitPath("src/aleph".to_owned())],
            },
        },
    };

    let mut fold = started();
    in_flight(&mut fold, ALEPH, 0);
    apply(
        &mut fold,
        &ev(TopologyEventBody::CandidatePrepared {
            data: Box::new(prepared_for(ALEPH, 0)),
        }),
    );
    let promoted = fold
        .task(ALEPH)
        .and_then(|task| task.generations.first())
        .expect("the generation is open");
    assert_eq!(
        promoted.class,
        GenerationClass::Promoting,
        "`candidate_prepared` did not settle the attempt, so nothing did"
    );
    assert!(
        promoted.candidate.is_some(),
        "the settlement recorded no candidate"
    );

    let mut fold = started();
    in_flight(&mut fold, ALEPH, 0);
    let refused = fold
        .plan_transition(&ev(TopologyEventBody::AttemptFinished {
            data: Box::new(AttemptFinished4 {
                key: ALEPH,
                generation: GenerationId(0),
                attempt: AttemptNumber(1),
                record: Box::new(record(1, Some(0.25))),
                settlement: AttemptSettlement::Closed {
                    transition: SettlementTransition::Succeeded,
                    lease: LeaseDisposition::PredictedRetained,
                },
            }),
        }))
        .expect_err("a succeeded attempt_finished is not a settlement this fold accepts");
    assert!(
        format!("{refused}").contains("sole successful settlement"),
        "the refusal must say why, so a reader is not left guessing: {refused}"
    );

    let mut fold = started();
    in_flight(&mut fold, ALEPH, 0);
    apply(
        &mut fold,
        &ev(TopologyEventBody::CandidatePrepared {
            data: Box::new(prepared_for(ALEPH, 0)),
        }),
    );
    let refused = fold
        .plan_transition(&ev(TopologyEventBody::CandidatePrepared {
            data: Box::new(prepared_for(ALEPH, 0)),
        }))
        .expect_err("a promoted generation prepares no second candidate");
    assert!(
        format!("{refused}").contains("still in flight"),
        "the refusal must name the class it required: {refused}"
    );
}

#[test]
fn a_question_is_read_back_from_the_event_and_not_re_decided() {
    let mut fold = started();
    in_flight(&mut fold, GIMEL, 0);
    let mut request = finished(GIMEL, 0, 1, Next::AskHuman(QuestionKind::Clarify));
    request.question = Some(question_for(GIMEL));
    let event = settle_into(&mut fold, &request);

    assert_eq!(rematerialize_question(&event), Some(&question_for(GIMEL)));
    let open = fold.open_questions().expect("started");
    assert_eq!(open.len(), 1);
    assert_eq!(
        open.get(&question_for(GIMEL).id).map(|held| &held.question),
        Some(&question_for(GIMEL))
    );
    assert_eq!(fold.task_state(GIMEL), Some(TaskState::AwaitingInput));

    let mut other = started();
    in_flight(&mut other, ALEPH, 0);
    let closed = settle_failed(&other, &finished(ALEPH, 0, 1, Next::Fail)).expect("settles");
    assert_eq!(rematerialize_question(&closed.event), None);
    let mut retaining = finished(ALEPH, 0, 1, Next::RetrySameRung { resume: true });
    resuming(&mut retaining, &SessionId("sess".to_owned()));
    let retained = settle_failed(&other, &retaining).expect("settles");
    assert_eq!(rematerialize_question(&retained.event), None);
}

#[test]
fn a_park_without_a_question_is_refused() {
    let mut fold = started();
    in_flight(&mut fold, ALEPH, 0);
    let request = finished(ALEPH, 0, 1, Next::AskHuman(QuestionKind::Unblock));
    let error = settle_failed(&fold, &request).expect_err("a park records its question");
    assert!(
        format!("{error}").contains("records the question it raised"),
        "{error}"
    );
}

#[test]
fn a_settlement_naming_the_wrong_generation_is_refused() {
    let mut fold = started();
    in_flight(&mut fold, ALEPH, 0);
    let error =
        settle_failed(&fold, &finished(ALEPH, 7, 1, Next::Fail)).expect_err("wrong generation");
    assert!(
        format!("{error}").contains("generation 0 is the open one"),
        "{error}"
    );

    let error = settle_failed(&fold, &finished(BET, 0, 1, Next::Fail)).expect_err("no generation");
    assert!(format!("{error}").contains("no open generation"), "{error}");
}
