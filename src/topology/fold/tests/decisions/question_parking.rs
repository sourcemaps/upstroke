use super::*;

pub(super) fn run_a_bare_question_is_refused_while_its_task_holds_an_open_generation() {
    for (class, events) in alpha_open_in_every_class() {
        let (fold, log) = folded(&events);
        let error = refused_live_and_on_replay(&fold, &log, &raised("q-park-Ünicode", ALPHA));
        assert_eq!(
            error,
            FoldError::InconsistentRecord {
                kind: "question_raised",
                detail: format!(
                    "lineage 1 has task 1 generation 0 still {class}; settle it before parking its tasks"
                ),
            },
            "a generation that is {class} is an open generation"
        );

        let mut parked = fold.clone();
        apply(&mut parked, &raised("q-park-Ünicode", MID));
        assert_eq!(parked.task_state(MID), Some(TaskState::AwaitingInput));
    }
}

pub(super) fn run_the_question_an_attempt_raises_rides_on_its_settlement_and_a_decline_then_ends_the_run()
 {
    let base = sha("base");
    let mut fold = started();
    apply(&mut fold, &dispatch(ALPHA, 0, &base));
    let start = attempt_started(&fold, ALPHA, 0, 1, 0);
    apply(&mut fold, &start);
    let lease = LeaseOwner::Generation {
        key: ALPHA,
        generation: GenerationId(0),
    };
    assert!(fold.leases().is_some_and(|leases| leases.holds(lease)));
    assert!(matches!(
        refuse(&fold, &raised("q-park-Ünicode", ALPHA)),
        FoldError::InconsistentRecord {
            kind: "question_raised",
            ..
        }
    ));

    apply(
        &mut fold,
        &settle(
            ALPHA,
            0,
            1,
            AttemptSettlement::Closed {
                transition: SettlementTransition::Parked {
                    question: question("q-park-Ünicode", ALPHA),
                },
                lease: LeaseDisposition::PredictedReleased,
            },
        ),
    );
    assert_eq!(fold.task_state(ALPHA), Some(TaskState::AwaitingInput));
    assert!(fold.task(ALPHA).is_some_and(|task| task.open().is_none()));
    assert!(fold.leases().is_some_and(|leases| !leases.holds(lease)));

    apply(
        &mut fold,
        &answered(
            ALPHA,
            "q-park-Ünicode",
            Answer4::Declined {
                decline_halts_run: true,
            },
        ),
    );

    assert_eq!(fold.task_state(ALPHA), Some(TaskState::Failed));
    assert_eq!(fold.halted_at(), Some(ALPHA));
    assert!(fold.task(ALPHA).is_some_and(|task| task.open().is_none()));
    assert!(fold.leases().is_some_and(|leases| !leases.holds(lease)));

    assert_eq!(
        fold.derived_outcome(),
        DerivedOutcome::Ending(RunOutcome::Halted)
    );
    accepts(&fold, &run_finished(RunOutcome::Halted, Some(ALPHA)));
}

pub(super) fn run_bare_questions_refuse_terminal_tasks_and_allow_quiet_parked_lineages() {
    let base = sha("base");
    let mut merged_log = Vec::new();
    {
        let mut fold = started();
        let start = attempt_started(&fold, ALPHA, 0, 1, 0);
        for event in [
            dispatch(ALPHA, 0, &base),
            start,
            candidate_prepared(ALPHA, 0, &base),
            candidate_created(ALPHA, 0),
            fast_publication(ALPHA, 0, 0, &base, vec![ALPHA]),
            merged(ALPHA, 0, 0, vec![ALPHA]),
        ] {
            apply(&mut fold, &event);
            merged_log.push(event);
        }
    }
    let mut failed_log = Vec::new();
    {
        let mut fold = started();
        let start = attempt_started(&fold, ALPHA, 0, 1, 0);
        for event in [
            dispatch(ALPHA, 0, &base),
            start,
            settle(
                ALPHA,
                0,
                1,
                AttemptSettlement::Closed {
                    transition: SettlementTransition::Failed {
                        halts_run: false,
                        reason: "  the fixture's terminal failure  ".to_owned(),
                    },
                    lease: LeaseDisposition::PredictedReleased,
                },
            ),
        ] {
            apply(&mut fold, &event);
            failed_log.push(event);
        }
    }

    let parked_log = vec![raised("q-first-Ünicode", ALPHA)];

    let head = sha("head");
    let proposal = sha("proposal");
    let mut repair_log = Vec::new();
    {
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
            repair_log.push(event);
        }
    }
    for (state, events) in [("merged", merged_log), ("failed", failed_log)] {
        let (fold, log) = folded(&events);
        assert_eq!(fold.task_state(ALPHA).map(TaskState::name), Some(state));
        let error = refused_live_and_on_replay(&fold, &log, &raised("q-second-Ünicode", ALPHA));
        assert_eq!(
            error,
            FoldError::WrongTaskState {
                kind: "question_raised",
                key: 1,
                state,
                expected: "nonterminal",
            }
        );
    }
    for (state, events) in [
        (TaskState::AwaitingInput, parked_log),
        (TaskState::AwaitingRepair, repair_log),
    ] {
        let (mut fold, mut log) = folded(&events);
        for event in [
            raised("q-second-Ünicode", ALPHA),
            answered(
                ALPHA,
                "q-second-Ünicode",
                Answer4::Answered {
                    option_index: 0,
                    binding_override: None,
                },
            ),
        ] {
            apply(&mut fold, &event);
            log.push(event);
        }
        assert_eq!(fold.task_state(ALPHA), Some(state));
        let replayed = TopologyFold::replay(inputs(), &log).expect("accepted questions replay");
        assert_eq!(fold.state(), replayed.state());
    }
}

pub(super) fn run_a_bare_question_is_refused_on_the_candidate_under_integration() {
    let base = sha("base");
    let head = sha("head");
    let proposal = sha("proposal");
    let mut events = Vec::new();
    {
        let mut fold = started();
        let start = attempt_started(&fold, ALPHA, 0, 1, 0);
        for event in [
            dispatch(ALPHA, 0, &base),
            start,
            candidate_prepared(ALPHA, 0, &base),
            candidate_created(ALPHA, 0),
            verification_started(ALPHA, 0, 0, &head, &proposal),
        ] {
            apply(&mut fold, &event);
            events.push(event);
        }
    }
    let (fold, log) = folded(&events);
    assert_eq!(fold.task_state(ALPHA), Some(TaskState::AwaitingMerge));
    let error = refused_live_and_on_replay(&fold, &log, &raised("q-park-Ünicode", ALPHA));
    let FoldError::InconsistentRecord { kind, detail } = error else {
        panic!("a question on the candidate under integration is refused as one: {error}");
    };
    assert_eq!(kind, "question_raised");
    assert!(detail.contains("sequence 0"), "{detail}");

    let mut released = fold.clone();
    apply(
        &mut released,
        &ev(TopologyEventBody::MergeVerificationInterrupted {
            data: MergeVerificationInterrupted {
                sequence: SequenceId(0),
                detail: "  the coordinator died  ".to_owned(),
            },
        }),
    );
    apply(&mut released, &raised("q-park-Ünicode", ALPHA));
    assert_eq!(released.task_state(ALPHA), Some(TaskState::AwaitingInput));
}
