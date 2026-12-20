use super::*;

pub(super) fn run_an_interruption_closes_its_generation_and_returns_its_task_to_pending() {
    let base = sha("base");
    let mut fold = started();
    apply(&mut fold, &dispatch(ZETA, 0, &base));
    let start = attempt_started(&fold, ZETA, 0, 1, 0);
    apply(&mut fold, &start);
    assert!(
        fold.leases()
            .expect("started")
            .holds(LeaseOwner::Generation {
                key: ZETA,
                generation: GenerationId(0),
            })
    );

    let interrupt = |lease| {
        ev(TopologyEventBody::AttemptInterrupted {
            data: AttemptInterrupted4 {
                key: ZETA,
                generation: GenerationId(0),
                attempt: AttemptNumber(1),
                lease,
                detail: "  the coordinator died  ".to_owned(),
            },
        })
    };
    assert!(matches!(
        refuse(&fold, &interrupt(LeaseDisposition::PredictedRetained)),
        FoldError::InvalidLeaseDisposition { .. }
    ));
    assert!(matches!(
        refuse(&fold, &interrupt(LeaseDisposition::LineageHeld)),
        FoldError::InvalidLeaseDisposition { .. }
    ));
    apply(&mut fold, &interrupt(LeaseDisposition::PredictedReleased));

    assert_eq!(fold.task_state(ZETA), Some(TaskState::Pending));
    assert!(
        !fold
            .leases()
            .expect("started")
            .holds(LeaseOwner::Generation {
                key: ZETA,
                generation: GenerationId(0),
            }),
        "the ordinary lease survived a generation that closed"
    );
    let task = fold.task(ZETA).expect("zeta");
    assert!(
        task.open().is_none(),
        "the interrupted generation is still open"
    );
    assert_eq!(task.generations.len(), 1);

    assert!(matches!(
        refuse(
            &fold,
            &ev(TopologyEventBody::GenerationClosed {
                data: GenerationClosed {
                    key: ZETA,
                    generation: GenerationId(0),
                    reason: GenerationCloseReason::WorktreeMissing,
                    lease: LeaseDisposition::PredictedReleased,
                },
            })
        ),
        FoldError::NotTheOpenGeneration { .. }
    ));
    assert!(matches!(
        refuse(&fold, &attempt_started(&fold, ZETA, 0, 2, 0)),
        FoldError::NotTheOpenGeneration { .. }
    ));
    assert!(matches!(
        refuse(&fold, &dispatch(ZETA, 0, &base)),
        FoldError::NonDenseKey { .. }
    ));
    accepts(&fold, &dispatch(ZETA, 1, &base));

    apply(&mut fold, &dispatch(ZETA, 1, &base));
    let close = |generation: u32| {
        ev(TopologyEventBody::GenerationClosed {
            data: GenerationClosed {
                key: ZETA,
                generation: GenerationId(generation),
                reason: GenerationCloseReason::WorktreeMissing,
                lease: LeaseDisposition::PredictedReleased,
            },
        })
    };
    for stale in [0_u32, 2, 9] {
        assert!(
            matches!(
                refuse(&fold, &close(stale)),
                FoldError::NotTheOpenGeneration { .. }
            ),
            "a close naming generation {stale} was applied while 1 was the open one"
        );
    }
    accepts(&fold, &close(1));

    let mut lineage = started();
    merge_task(&mut lineage, ALPHA, 0, 0);
    apply(
        &mut lineage,
        &spawn_event(repair_spawn(TaskKey(3), ALPHA, ALPHA)),
    );
    apply(
        &mut lineage,
        &ev(TopologyEventBody::TaskDispatched {
            data: TaskDispatched {
                key: TaskKey(3),
                generation: GenerationId(0),
                base_sha: base.clone(),
                worktree_path: "/private/workspaces/tasks/k3-g0".to_owned(),
                lease: LeaseGrant::InheritedLineage { root: ALPHA },
                source_candidate: Some(candidate_of(ALPHA, 0)),
            },
        }),
    );
    let repair_start = ev(TopologyEventBody::AttemptStarted {
        data: AttemptStarted4 {
            key: TaskKey(3),
            generation: GenerationId(0),
            attempt: AttemptNumber(1),
            rung: 0,
            binding: frozen_binding(&lineage, TaskKey(3), 0),
            pool: None,
            resume_session: None,
            materialization_observed: Some(Materialization::Clean),
        },
    });
    apply(&mut lineage, &repair_start);
    let held = lineage.leases().cloned();
    apply(
        &mut lineage,
        &ev(TopologyEventBody::AttemptInterrupted {
            data: AttemptInterrupted4 {
                key: TaskKey(3),
                generation: GenerationId(0),
                attempt: AttemptNumber(1),
                lease: LeaseDisposition::LineageHeld,
                detail: "  the coordinator died  ".to_owned(),
            },
        }),
    );
    assert_eq!(lineage.task_state(TaskKey(3)), Some(TaskState::Pending));
    assert!(lineage.task(TaskKey(3)).expect("repair").open().is_none());
    assert_eq!(
        lineage.leases().cloned(),
        held,
        "an interrupted repair changed a holding, and a lineage member holds none of its own"
    );
}

pub(super) fn run_a_settlement_records_the_disposition_its_holding_admits() {
    let base = sha("base");
    let mut ordinary = started();
    apply(&mut ordinary, &dispatch(ZETA, 0, &base));
    let start = attempt_started(&ordinary, ZETA, 0, 1, 0);
    apply(&mut ordinary, &start);

    let mut lineage = started();
    merge_task(&mut lineage, ALPHA, 0, 0);
    apply(
        &mut lineage,
        &spawn_event(repair_spawn(TaskKey(3), ALPHA, ALPHA)),
    );
    apply(
        &mut lineage,
        &ev(TopologyEventBody::TaskDispatched {
            data: TaskDispatched {
                key: TaskKey(3),
                generation: GenerationId(0),
                base_sha: base.clone(),
                worktree_path: "/private/workspaces/tasks/k3-g0".to_owned(),
                lease: LeaseGrant::InheritedLineage { root: ALPHA },
                source_candidate: Some(candidate_of(ALPHA, 0)),
            },
        }),
    );
    let repair_start = ev(TopologyEventBody::AttemptStarted {
        data: AttemptStarted4 {
            key: TaskKey(3),
            generation: GenerationId(0),
            attempt: AttemptNumber(1),
            rung: 0,
            binding: frozen_binding(&lineage, TaskKey(3), 0),
            pool: None,
            resume_session: None,
            materialization_observed: Some(Materialization::Clean),
        },
    });
    apply(&mut lineage, &repair_start);

    let dispositions = [
        LeaseDisposition::PredictedReleased,
        LeaseDisposition::PredictedRetained,
        LeaseDisposition::LineageHeld,
    ];
    for (holding, fold, key) in [
        ("ordinary", &ordinary, ZETA),
        ("lineage", &lineage, TaskKey(3)),
    ] {
        for disposition in dispositions {
            let closing = settle(
                key,
                0,
                1,
                AttemptSettlement::Closed {
                    transition: SettlementTransition::Failed {
                        halts_run: false,
                        reason: "  the ladder ran out  ".to_owned(),
                    },
                    lease: disposition,
                },
            );
            let closing_ok = disposition
                == if holding == "ordinary" {
                    LeaseDisposition::PredictedReleased
                } else {
                    LeaseDisposition::LineageHeld
                };
            assert_eq!(
                fold.plan_transition(&closing).is_ok(),
                closing_ok,
                "a {holding} generation that closes and records {disposition:?}"
            );

            let interrupted = ev(TopologyEventBody::AttemptInterrupted {
                data: AttemptInterrupted4 {
                    key,
                    generation: GenerationId(0),
                    attempt: AttemptNumber(1),
                    lease: disposition,
                    detail: "  the coordinator died  ".to_owned(),
                },
            });
            assert_eq!(
                fold.plan_transition(&interrupted).is_ok(),
                closing_ok,
                "a {holding} generation that is interrupted and records {disposition:?}"
            );

            for recorded in [
                LeaseDisposition::PredictedRetained,
                LeaseDisposition::PredictedReleased,
                LeaseDisposition::LineageHeld,
            ] {
                let succeeded = settle(
                    key,
                    0,
                    1,
                    AttemptSettlement::Closed {
                        transition: SettlementTransition::Succeeded,
                        lease: recorded,
                    },
                );
                assert!(
                    fold.plan_transition(&succeeded).is_err(),
                    "a {holding} generation accepted a `succeeded` settlement recording \
                         {recorded:?}; `candidate_prepared` is the sole successful settlement"
                );
            }
        }
    }
}

pub(super) fn run_a_settlement_applies_only_to_the_attempt_that_is_running() {
    let base = sha("base");
    let mut fold = started();
    apply(&mut fold, &dispatch(ZETA, 0, &base));
    let closed = || AttemptSettlement::Closed {
        transition: SettlementTransition::Retry,
        lease: LeaseDisposition::PredictedReleased,
    };
    assert!(matches!(
        refuse(&fold, &settle(ZETA, 0, 1, closed())),
        FoldError::NotTheOpenGeneration { key: 0, .. }
    ));
    let start = attempt_started(&fold, ZETA, 0, 1, 0);
    apply(&mut fold, &start);
    accepts(&fold, &settle(ZETA, 0, 1, closed()));
    assert!(matches!(
        refuse(&fold, &settle(ALPHA, 0, 1, closed())),
        FoldError::NotTheOpenGeneration { key: 1, .. }
    ));
    assert!(matches!(
        refuse(&fold, &settle(ZETA, 1, 1, closed())),
        FoldError::NotTheOpenGeneration {
            key: 0,
            generation: 1,
            ..
        }
    ));
    assert_eq!(
        refuse(&fold, &settle(ZETA, 0, 2, closed())),
        FoldError::WrongAttempt {
            kind: "attempt_finished",
            key: 0,
            generation: 0,
            attempt: 2,
            expected: "1".to_owned(),
        }
    );
    let interrupt = |key: TaskKey, generation: u32, attempt: u32| {
        ev(TopologyEventBody::AttemptInterrupted {
            data: AttemptInterrupted4 {
                key,
                generation: GenerationId(generation),
                attempt: AttemptNumber(attempt),
                lease: LeaseDisposition::PredictedReleased,
                detail: "  the coordinator died  ".to_owned(),
            },
        })
    };
    accepts(&fold, &interrupt(ZETA, 0, 1));
    assert!(fold.plan_transition(&interrupt(ALPHA, 0, 1)).is_err());
    assert!(fold.plan_transition(&interrupt(ZETA, 1, 1)).is_err());
    assert!(fold.plan_transition(&interrupt(ZETA, 0, 2)).is_err());
}

pub(super) fn run_a_generation_is_closed_only_from_an_open_class_with_no_attempt() {
    let base = sha("base");
    let closed_event = |key: TaskKey, generation: u32, lease: LeaseDisposition| {
        ev(TopologyEventBody::GenerationClosed {
            data: GenerationClosed {
                key,
                generation: GenerationId(generation),
                reason: GenerationCloseReason::RunEnding {
                    outcome: RunOutcome::Parked,
                },
                lease,
            },
        })
    };

    let mut fold = started();
    apply(&mut fold, &dispatch(ZETA, 0, &base));
    accepts(
        &fold,
        &closed_event(ZETA, 0, LeaseDisposition::PredictedReleased),
    );

    let start = attempt_started(&fold, ZETA, 0, 1, 0);
    apply(&mut fold, &start);
    assert!(matches!(
        refuse(
            &fold,
            &closed_event(ZETA, 0, LeaseDisposition::PredictedReleased)
        ),
        FoldError::NotTheOpenGeneration { key: 0, .. }
    ));

    let mut retained = fold.clone();
    apply(
        &mut retained,
        &settle(
            ZETA,
            0,
            1,
            AttemptSettlement::Retained {
                retained_session: SessionId("sess-ÜNI-0042".to_owned()),
                retained_incarnation: Epoch(0),
            },
        ),
    );
    accepts(
        &retained,
        &closed_event(ZETA, 0, LeaseDisposition::PredictedReleased),
    );

    let mut promoting = fold.clone();
    apply(&mut promoting, &candidate_prepared(ZETA, 0, &base));
    assert!(matches!(
        refuse(
            &promoting,
            &closed_event(ZETA, 0, LeaseDisposition::PredictedReleased)
        ),
        FoldError::NotTheOpenGeneration { key: 0, .. }
    ));

    let mut over = promoting.clone();
    apply(&mut over, &candidate_created(ZETA, 0));
    assert!(matches!(
        refuse(
            &over,
            &closed_event(ZETA, 0, LeaseDisposition::PredictedReleased)
        ),
        FoldError::NotTheOpenGeneration { key: 0, .. }
    ));
}

pub(super) fn run_an_attempt_finished_whose_record_says_success_is_refused() {
    let base = sha("base");
    let mut fold = started();
    apply(&mut fold, &dispatch(ZETA, 0, &base));
    let start = attempt_started(&fold, ZETA, 0, 1, 0);
    apply(&mut fold, &start);

    let closed = || AttemptSettlement::Closed {
        transition: SettlementTransition::Failed {
            halts_run: false,
            reason: "gate `clippy` failed".to_owned(),
        },
        lease: LeaseDisposition::PredictedReleased,
    };

    accepts(&fold, &settle(ZETA, 0, 1, closed()));

    let mut lying = settle(ZETA, 0, 1, closed());
    let data = attempt_finished_mut(&mut lying);
    *data.record = attempt_record(1);
    assert!(data.record.is_successful());

    let error = refuse(&fold, &lying);
    assert!(
        matches!(error, FoldError::InconsistentRecord { .. }),
        "a failure settled while its record reported success: {error:?}"
    );
    assert!(
        format!("{error}").contains("says the attempt succeeded"),
        "the refusal must say why: {error}"
    );
}

pub(super) fn run_an_attempt_finished_whose_record_names_another_attempt_is_refused() {
    let base = sha("base");
    let mut fold = started();
    apply(&mut fold, &dispatch(ZETA, 0, &base));
    let start = attempt_started(&fold, ZETA, 0, 1, 0);
    apply(&mut fold, &start);

    let closed = || AttemptSettlement::Closed {
        transition: SettlementTransition::Failed {
            halts_run: false,
            reason: "gate `clippy` failed".to_owned(),
        },
        lease: LeaseDisposition::PredictedReleased,
    };
    accepts(&fold, &settle(ZETA, 0, 1, closed()));

    for named in [0, 2, 9] {
        let mut misattributed = settle(ZETA, 0, 1, closed());
        let data = attempt_finished_mut(&mut misattributed);
        data.record.attempt = named;

        let error = refuse(&fold, &misattributed);
        assert!(
            matches!(
                error,
                FoldError::WrongAttempt {
                    attempt, ref expected, ..
                } if attempt == named && expected == "1"
            ),
            "a settlement carried attempt {named}'s record on attempt 1's line: {error:?}"
        );
    }
}

pub(super) fn run_a_successful_attempt_charges_its_rung_live_and_on_replay() {
    let base = sha("base");

    for (label, failures_first) in [("first-attempt success", 0), ("second-attempt success", 1)] {
        let mut live = started();
        let mut trace = vec![run_started_event()];

        let mut generation = 0;
        for _ in 0..failures_first {
            push(&mut live, &mut trace, dispatch(ZETA, generation, &base));
            let start = attempt_started(&live, ZETA, generation, 1, 0);
            push(&mut live, &mut trace, start);
            push(
                &mut live,
                &mut trace,
                settle(
                    ZETA,
                    generation,
                    1,
                    AttemptSettlement::Closed {
                        transition: SettlementTransition::Retry,
                        lease: LeaseDisposition::PredictedReleased,
                    },
                ),
            );
            generation += 1;
        }

        push(&mut live, &mut trace, dispatch(ZETA, generation, &base));
        let start = attempt_started(&live, ZETA, generation, 1, 0);
        push(&mut live, &mut trace, start);
        push(
            &mut live,
            &mut trace,
            candidate_prepared(ZETA, generation, &base),
        );

        let expected = failures_first + 1;
        let counted = live
            .task(ZETA)
            .map(|task| task.attempts_on_rung)
            .expect("the task is registered");
        assert_eq!(
            counted, expected,
            "{label}: the rung counts {counted} attempt(s) and {expected} were spent. \
                 `candidate_prepared` is the successful settlement, and a settlement that \
                 does not charge leaves an operator a free attempt on a rung already paid \
                 for"
        );

        let replayed = TopologyFold::replay(inputs(), &trace).expect("the trace replays");
        assert_eq!(
            replayed.task(ZETA).map(|task| task.attempts_on_rung),
            Some(expected),
            "{label}: the live fold counted {expected} and a replay of its own log did \
                 not — one fold, not two"
        );
    }
}
