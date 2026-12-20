use super::*;

pub(super) fn run_a_candidate_is_prepared_by_the_generation_whose_attempt_is_in_flight() {
    let base = sha("base");
    let mut fold = started();
    apply(&mut fold, &dispatch(ZETA, 0, &base));
    let start = attempt_started(&fold, ZETA, 0, 1, 0);
    apply(&mut fold, &start);

    accepts(&fold, &candidate_prepared(ZETA, 0, &base));

    assert!(matches!(
        refuse(&fold, &candidate_prepared(ZETA, 1, &base)),
        FoldError::NotTheOpenGeneration {
            key: 0,
            generation: 1,
            ..
        }
    ));
    assert!(matches!(
        refuse(&fold, &candidate_prepared(ALPHA, 0, &base)),
        FoldError::NotTheOpenGeneration { key: 1, .. }
    ));

    let mut reparented = candidate_prepared(ZETA, 0, &base);
    if let TopologyEventBody::CandidatePrepared { data } = &mut reparented.body {
        data.parent_sha = sha("elsewhere");
    }
    assert!(matches!(
        refuse(&fold, &reparented),
        FoldError::InconsistentRecord { .. }
    ));
    let moved_base = candidate_prepared(ZETA, 0, &sha("another-base"));
    assert!(matches!(
        refuse(&fold, &moved_base),
        FoldError::InconsistentRecord { .. }
    ));

    let mut inconsistent_region = candidate_prepared(ZETA, 0, &base);
    if let TopologyEventBody::CandidatePrepared { data } = &mut inconsistent_region.body {
        data.lease_effect = CandidateLeaseEffect::ReplacesPredicted { paths: region(MID) };
    }
    assert!(matches!(
        refuse(&fold, &inconsistent_region),
        FoldError::InconsistentRecord { .. }
    ));

    let mut widening = candidate_prepared(ZETA, 0, &base);
    if let TopologyEventBody::CandidatePrepared { data } = &mut widening.body {
        data.lease_effect = CandidateLeaseEffect::WidensLineage {
            root: ALPHA,
            paths: region(ZETA),
        };
    }
    assert!(matches!(
        refuse(&fold, &widening),
        FoldError::InconsistentRecord { .. }
    ));

    for wrong in [0, 2, 9] {
        let mut misattributed = candidate_prepared(ZETA, 0, &base);
        if let TopologyEventBody::CandidatePrepared { data } = &mut misattributed.body {
            *data.attempt = attempt_record(wrong);
        }
        assert!(
            matches!(
                refuse(&fold, &misattributed),
                FoldError::WrongAttempt {
                    kind: "candidate_prepared",
                    key: 0,
                    ..
                }
            ),
            "a candidate attributed to attempt {wrong} of a generation that ran 1 was folded"
        );
    }

    apply(&mut fold, &candidate_prepared(ZETA, 0, &base));
    let leases = fold.leases().expect("started");
    assert!(leases.holds(LeaseOwner::Candidate {
        key: ZETA,
        generation: GenerationId(0)
    }));
    assert!(!leases.holds(LeaseOwner::Generation {
        key: ZETA,
        generation: GenerationId(0)
    }));
    assert_eq!(fold.task_state(ZETA), Some(TaskState::AwaitingMerge));

    assert!(matches!(
        refuse(&fold, &candidate_prepared(ZETA, 0, &base)),
        FoldError::NotTheOpenGeneration { key: 0, .. }
    ));
    let mut second = candidate_prepared(ZETA, 0, &base);
    if let TopologyEventBody::CandidatePrepared { data } = &mut second.body {
        data.commit_sha = sha("a-second-commit");
        data.candidate_ref = git_ref("candidates/0/0-again");
    }
    assert!(
        matches!(
            refuse(&fold, &second),
            FoldError::NotTheOpenGeneration { key: 0, .. }
        ),
        "a second candidate replaced the first and left it abandoned"
    );
    let mut promotes_second = candidate_created(ZETA, 0);
    if let TopologyEventBody::TaskCandidateCreated { data } = &mut promotes_second.body {
        data.candidate.commit_sha = sha("a-second-commit");
        data.candidate.candidate_ref = git_ref("candidates/0/0-again");
    }
    assert!(matches!(
        refuse(&fold, &promotes_second),
        FoldError::InconsistentRecord { .. }
    ));
    accepts(&fold, &candidate_created(ZETA, 0));
}

pub(super) fn run_a_candidate_names_the_attempt_that_produced_it_live_and_on_replay() {
    let base = sha("base");
    let mut live = started();
    let mut trace = vec![run_started_event()];
    let push = |live: &mut TopologyFold, trace: &mut Vec<TopologyEvent>, event: TopologyEvent| {
        apply(live, &event);
        trace.push(event);
    };
    push(&mut live, &mut trace, dispatch(ALPHA, 0, &base));
    let start = attempt_started(&live, ALPHA, 0, 1, 0);
    push(&mut live, &mut trace, start);
    push(
        &mut live,
        &mut trace,
        settle(
            ALPHA,
            0,
            1,
            AttemptSettlement::Retained {
                retained_session: SessionId("sess-ÜNI-0042".to_owned()),
                retained_incarnation: Epoch(0),
            },
        ),
    );
    let retry = ev(TopologyEventBody::AttemptStarted {
        data: AttemptStarted4 {
            key: ALPHA,
            generation: GenerationId(0),
            attempt: AttemptNumber(2),
            rung: 0,
            binding: frozen_binding(&live, ALPHA, 0),
            pool: None,
            resume_session: Some(SessionId("sess-ÜNI-0042".to_owned())),
            materialization_observed: None,
        },
    });
    push(&mut live, &mut trace, retry);

    assert!(matches!(
        refuse(&live, &candidate_prepared_at(ALPHA, 0, 1, &base)),
        FoldError::WrongAttempt { .. }
    ));
    accepts(&live, &candidate_prepared_at(ALPHA, 0, 2, &base));

    let bytes = |trace: &[TopologyEvent]| -> Vec<u8> {
        let mut log = Vec::new();
        for event in trace {
            log.extend_from_slice(serde_json::to_string(event).expect("serialize").as_bytes());
            log.push(b'\n');
        }
        log
    };
    let mut hostile = trace.clone();
    hostile.push(candidate_prepared_at(ALPHA, 0, 1, &base));
    let parsed = TopologyFold::parse_log(&bytes(&hostile)).expect("the log parses");
    assert!(matches!(
        TopologyFold::replay(inputs(), &parsed)
            .expect_err("a misattributed candidate is refused on replay"),
        FoldError::WrongAttempt { .. }
    ));

    push(
        &mut live,
        &mut trace,
        candidate_prepared_at(ALPHA, 0, 2, &base),
    );
    let parsed = TopologyFold::parse_log(&bytes(&trace)).expect("the log parses");
    let replayed = TopologyFold::replay(inputs(), &parsed).expect("the authoritative log replays");
    assert_eq!(live.state(), replayed.state());
}

pub(super) fn run_a_promotion_names_the_candidate_that_was_prepared() {
    let base = sha("base");
    let mut fold = started();
    apply(&mut fold, &dispatch(ZETA, 0, &base));
    let start = attempt_started(&fold, ZETA, 0, 1, 0);
    apply(&mut fold, &start);

    assert!(matches!(
        refuse(&fold, &candidate_created(ZETA, 0)),
        FoldError::NotTheOpenGeneration { key: 0, .. }
    ));
    apply(&mut fold, &candidate_prepared(ZETA, 0, &base));
    accepts(&fold, &candidate_created(ZETA, 0));

    let mismatched = |mutate: fn(&mut CandidateRef)| {
        let mut candidate = candidate_of(ZETA, 0);
        mutate(&mut candidate);
        ev(TopologyEventBody::TaskCandidateCreated {
            data: TaskCandidateCreated { candidate },
        })
    };
    assert!(matches!(
        refuse(
            &fold,
            &mismatched(|candidate| candidate.commit_sha = sha("smuggled"))
        ),
        FoldError::InconsistentRecord { .. }
    ));
    assert!(matches!(
        refuse(
            &fold,
            &mismatched(|candidate| candidate.candidate_ref = git_ref("candidates/9/9"))
        ),
        FoldError::InconsistentRecord { .. }
    ));
    assert!(matches!(
        refuse(
            &fold,
            &mismatched(|candidate| candidate.generation = GenerationId(1))
        ),
        FoldError::NotTheOpenGeneration { .. }
    ));
    assert!(matches!(
        refuse(&fold, &mismatched(|candidate| candidate.key = ALPHA)),
        FoldError::NotTheOpenGeneration { key: 1, .. }
    ));

    apply(&mut fold, &candidate_created(ZETA, 0));
    assert_eq!(fold.queue().expect("started").len(), 1);
    assert_eq!(
        fold.task(ZETA).expect("zeta").generations[0].class,
        GenerationClass::Closed
    );
}
