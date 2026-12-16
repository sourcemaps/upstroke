use super::*;

#[test]
fn the_last_task_key_is_reached_at_every_length() {
    assert_eq!(TaskKey::range(0).next(), None);
    assert_eq!(TaskKey::range(0).next_back(), None);
    assert!(TaskKey::range(1).eq([TaskKey(0)]));
    assert!(TaskKey::range(3).eq([TaskKey(0), TaskKey(1), TaskKey(2)]));
    for (len, last) in [
        (u64::from(u32::MAX), u32::MAX - 1),
        (u64::from(u32::MAX) + 1, u32::MAX),
        (u64::from(u32::MAX) + 2, u32::MAX),
    ] {
        if let Ok(len) = usize::try_from(len) {
            let mut keys = TaskKey::range(len);
            assert_eq!(keys.next(), Some(TaskKey(0)));
            assert_eq!(keys.next_back(), Some(TaskKey(last)));
            assert_eq!(keys.next_back(), Some(TaskKey(last - 1)));
        }
    }
    assert_eq!(
        TaskKey::range(usize::MAX).next_back(),
        Some(TaskKey(if usize::BITS > u32::BITS {
            u32::MAX
        } else {
            u32::MAX - 1
        }))
    );
}

#[test]
fn the_frozen_rung_binding_is_what_the_validator_accepts() {
    let mut fold = started();
    apply(&mut fold, &dispatch(ALPHA, 0, &sha("base")));

    let binding = fold
        .frozen_rung_binding(ALPHA, 0)
        .expect("the fixture task has rung 0");

    let accepted = ev(TopologyEventBody::AttemptStarted {
        data: AttemptStarted4 {
            key: ALPHA,
            generation: GenerationId(0),
            attempt: AttemptNumber(1),
            rung: 0,
            binding: binding.clone(),
            pool: None,
            resume_session: None,
            materialization_observed: None,
        },
    });
    fold.plan_transition(&accepted)
        .expect("the validator accepts the binding this reader produced");

    for (label, mutate) in [
        (
            "model",
            (|b: &mut RungBinding| b.model.push_str("-x")) as fn(&mut RungBinding),
        ),
        ("agent", |b: &mut RungBinding| b.agent.push_str("-x")),
        ("effort", |b: &mut RungBinding| {
            b.effort = if b.effort == Effort::High {
                Effort::Low
            } else {
                Effort::High
            }
        }),
        ("tier", |b: &mut RungBinding| {
            b.tier = if b.tier == Tier::Frontier {
                Tier::Small
            } else {
                Tier::Frontier
            }
        }),
        ("pinned", |b: &mut RungBinding| b.pinned = !b.pinned),
    ] {
        let mut wrong = binding.clone();
        assert_ne!(
            {
                let mut probe = binding.clone();
                mutate(&mut probe);
                probe
            },
            binding,
            "the `{label}` perturbation is not a perturbation"
        );
        mutate(&mut wrong);
        let refused = ev(TopologyEventBody::AttemptStarted {
            data: AttemptStarted4 {
                key: ALPHA,
                generation: GenerationId(0),
                attempt: AttemptNumber(1),
                rung: 0,
                binding: wrong,
                pool: None,
                resume_session: None,
                materialization_observed: None,
            },
        });
        assert!(
            matches!(
                fold.plan_transition(&refused),
                Err(FoldError::BindingMismatch { .. })
            ),
            "a binding differing only in `{label}` must be refused, or the \
                 positive half above is satisfied by a validator that is not \
                 looking"
        );
    }
}

#[test]
fn selection_accessors_report_an_unstarted_run_as_holding_and_offering_nothing() {
    let fold = TopologyFold::new(inputs());
    assert_eq!(fold.pipeline_held(), 0, "nothing is dispatched yet");
    assert!(!fold.pipeline_reservable(), "there is no max_parallel yet");
    assert!(!fold.structurally_admissible());
    assert!(!fold.integration_admissible());
    for key in [ZETA, ALPHA, MID] {
        assert!(!fold.ready(key), "no task of an unstarted run is ready");
        assert!(!fold.ready_retry(key));
    }
}

#[test]
fn ready_names_only_the_task_whose_dependencies_are_merged() {
    let fold = started();
    assert!(fold.ready(ALPHA), "`alpha` has no dependencies");
    assert!(!fold.ready(ZETA), "`zeta` depends on `alpha`");
    assert!(!fold.ready(MID), "`mid` depends on `alpha` and `zeta`");
    assert!(
        fold.structurally_admissible(),
        "one ready task makes the run admissible"
    );
    assert!(
        !fold.integration_admissible(),
        "nothing is queued for integration"
    );
}

#[test]
fn pipeline_held_tracks_the_generation_classes_that_hold_the_entitlement() {
    let mut fold = started();
    assert_eq!(fold.pipeline_held(), 0);

    apply(&mut fold, &dispatch(ALPHA, 0, &sha("base")));
    assert_eq!(
        fold.pipeline_held(),
        1,
        "`OpenNoAttempt` holds a pipeline entitlement"
    );
    assert!(matches!(
        fold.task(ALPHA).and_then(TaskFold::open).map(|g| &g.class),
        Some(GenerationClass::OpenNoAttempt)
    ));
    assert!(
        !fold.ready(ALPHA),
        "a task with an open generation is not ready for a fresh dispatch"
    );

    let start = attempt_started(&fold, ALPHA, 0, 1, 0);
    apply(&mut fold, &start);
    assert_eq!(fold.pipeline_held(), 1, "`InFlight` holds one, not two");

    assert!(fold.pipeline_reservable());
}

#[test]
fn a_retained_generation_holds_no_pipeline_entitlement_and_is_ready_to_retry() {
    let mut fold = started();
    apply(&mut fold, &dispatch(ALPHA, 0, &sha("base")));
    let start = attempt_started(&fold, ALPHA, 0, 1, 0);
    apply(&mut fold, &start);
    apply(
        &mut fold,
        &settle(
            ALPHA,
            0,
            1,
            AttemptSettlement::Retained {
                retained_session: SessionId("sess-ÜNI-0007".to_owned()),
                retained_incarnation: Epoch(0),
            },
        ),
    );

    assert_eq!(
        fold.pipeline_held(),
        0,
        "`RetainedIdle` releases the entitlement"
    );
    assert!(
        fold.task(ALPHA).and_then(TaskFold::open).is_some(),
        "and keeps the generation open"
    );
    assert!(
        fold.ready_retry(ALPHA),
        "the retaining incarnation may retry in place"
    );
    assert!(
        !fold.ready(ALPHA),
        "a retained generation is retried, never re-dispatched"
    );
    assert!(fold.structurally_admissible());
}

#[test]
fn an_exhausted_generation_attempt_counter_is_refused_without_panicking() {
    const SESSION: &str = "counter-boundary-session";
    let mut fold = started();
    apply(&mut fold, &dispatch(ALPHA, 0, &sha("base")));
    let first = attempt_started(&fold, ALPHA, 0, 1, 0);
    apply(&mut fold, &first);
    apply(&mut fold, &retain(ALPHA, 1, SESSION, Epoch(0)));
    let retry = attempt_started_resuming(&fold, ALPHA, 0, 2, 0, SESSION);
    accepts(&fold, &retry);

    let run = fold.run.as_mut().expect("the checked prefix started a run");
    run.open_generation_mut(ALPHA)
        .expect("the checked prefix retained this generation")
        .attempts = u32::MAX;
    let error = fold
        .plan_transition(&retry)
        .expect_err("an exhausted counter has no representable next attempt");
    let FoldError::InconsistentRecord { kind, detail } = error else {
        panic!("counter exhaustion must return a contextual record refusal");
    };
    assert_eq!(kind, "attempt_started");
    assert!(
        detail.contains(&format!("task {ALPHA} generation 0")),
        "{detail}"
    );
}

#[test]
fn a_retained_settlement_binds_its_envelope_to_its_record() {
    let base = sha("base");
    let session = "sess-ÜNI-retained";
    let mut fold = started();
    apply(&mut fold, &dispatch(ZETA, 0, &base));
    let start = attempt_started(&fold, ZETA, 0, 1, 0);
    apply(&mut fold, &start);

    accepts(&fold, &retain(ZETA, 1, session, Epoch(0)));

    let mut wrong_attempt = retain(ZETA, 1, session, Epoch(0));
    let data = attempt_finished_mut(&mut wrong_attempt);
    data.record.attempt = 2;
    assert!(
        matches!(
            refuse(&fold, &wrong_attempt),
            FoldError::WrongAttempt { attempt: 2, .. }
        ),
        "a retained settlement carried another attempt's ledger line"
    );

    let mut wrong_session = retain(ZETA, 1, session, Epoch(0));
    let data = attempt_finished_mut(&mut wrong_session);
    data.record.session_id = Some("sess-somebody-elses".to_owned());
    let error = refuse(&fold, &wrong_session);
    assert!(
        matches!(error, FoldError::InconsistentRecord { .. }),
        "a retained settlement kept a session its record does not report: {error:?}"
    );

    let mut sessionless = retain(ZETA, 1, session, Epoch(0));
    let data = attempt_finished_mut(&mut sessionless);
    data.record.session_id = None;
    let error = refuse(&fold, &sessionless);
    assert!(
        matches!(error, FoldError::InconsistentRecord { .. }),
        "a retained settlement reported no session to retain: {error:?}"
    );

    let mut wrong_generation = retain(ZETA, 1, session, Epoch(0));
    let data = attempt_finished_mut(&mut wrong_generation);
    data.generation = GenerationId(1);
    assert!(
        matches!(
            refuse(&fold, &wrong_generation),
            FoldError::NotTheOpenGeneration { .. }
        ),
        "a retained settlement named a generation this task does not hold open"
    );

    assert!(
        matches!(
            refuse(&fold, &retain(ZETA, 1, session, Epoch(7))),
            FoldError::StaleIncarnation { .. }
        ),
        "a retained settlement claimed an incarnation this run is not in"
    );

    let generation = fold
        .task(ZETA)
        .and_then(|task| task.generations.first())
        .expect("the generation is open");
    assert!(matches!(generation.class, GenerationClass::InFlight { .. }));
}

type SettlementArm = (&'static str, fn() -> AttemptSettlement);

#[test]
fn no_attempt_finished_arm_accepts_a_record_that_claims_success() {
    let base = sha("base");

    let claims_success = |event: &mut TopologyEvent| {
        let data = attempt_finished_mut(event);
        data.record.failure = None;
        data.record.reviews = vec![review_pass("review", ReviewPassOutcome::Passed)];
        assert!(
            data.record.is_successful(),
            "the fixture is not the successful shape"
        );
    };

    let arms: Vec<SettlementArm> = vec![
        ("retained", || AttemptSettlement::Retained {
            retained_session: SessionId("sess-ÜNI-unsettled".to_owned()),
            retained_incarnation: Epoch(0),
        }),
        ("closed", || AttemptSettlement::Closed {
            transition: SettlementTransition::Retry,
            lease: LeaseDisposition::PredictedReleased,
        }),
    ];

    let variant_of = |settlement: &AttemptSettlement| match settlement {
        AttemptSettlement::Retained { .. } => "retained",
        AttemptSettlement::Closed { .. } => "closed",
    };
    let mut driven: Vec<&str> = arms.iter().map(|(_, build)| variant_of(&build())).collect();
    driven.sort_unstable();
    driven.dedup();
    assert_eq!(
        driven,
        ["closed", "retained"],
        "the table below drives fewer than every settlement, so `no arm` is a claim about \
         some of them"
    );

    for (label, settlement) in arms {
        let mut fold = started();
        apply(&mut fold, &dispatch(ZETA, 0, &base));
        let start = attempt_started(&fold, ZETA, 0, 1, 0);
        apply(&mut fold, &start);

        accepts(&fold, &settle(ZETA, 0, 1, settlement()));

        let mut lying = settle(ZETA, 0, 1, settlement());
        claims_success(&mut lying);
        let error = refuse(&fold, &lying);
        assert!(
            matches!(error, FoldError::InconsistentRecord { .. }),
            "{label}: a record claiming success settled an attempt: {error:?}"
        );

        let mut judged = settle(ZETA, 0, 1, settlement());
        let data = attempt_finished_mut(&mut judged);
        data.record.failure = None;
        data.record.reviews = vec![review_pass("review", ReviewPassOutcome::Failed)];
        assert!(
            !data.record.is_successful(),
            "{label}: the fixture claims success after all"
        );
        accepts(&fold, &judged);
    }

    let mut fold = started();
    apply(&mut fold, &dispatch(ZETA, 0, &base));
    let start = attempt_started(&fold, ZETA, 0, 1, 0);
    apply(&mut fold, &start);
    accepts(&fold, &candidate_prepared(ZETA, 0, &base));
}

#[test]
fn a_retained_settlement_releases_the_pipeline_and_nothing_else() {
    let base = sha("base");
    let session = "sess-ÜNI-held";
    let mut fold = started();
    apply(&mut fold, &dispatch(ZETA, 0, &base));
    let held = fold.predicted_region(ZETA).expect("the run has a registry");
    let start = attempt_started(&fold, ZETA, 0, 1, 0);
    apply(&mut fold, &start);
    assert_eq!(
        fold.pipeline_held(),
        1,
        "the in-flight generation holds the entitlement, or the release below is unobservable"
    );

    apply(&mut fold, &retain(ZETA, 1, session, Epoch(0)));

    assert_eq!(fold.pipeline_held(), 0, "the entitlement was not released");
    let owner = LeaseOwner::Generation {
        key: ZETA,
        generation: GenerationId(0),
    };
    let leases = fold.leases().expect("the run has started");
    assert!(
        leases.holds(owner),
        "a retained generation keeps its worktree, so it keeps its predicted lease"
    );
    assert!(
        leases.overlaps_another(
            LeaseOwner::Generation {
                key: ALPHA,
                generation: GenerationId(0)
            },
            &held,
            &path_policy(),
        ),
        "the retained region no longer blocks another owner, so the lease is held in name only"
    );
    assert_eq!(
        fold.task_state(ZETA),
        Some(TaskState::Pending),
        "a retained attempt is unsettled: the task is neither merged nor failed"
    );
    assert_eq!(
        fold.derived_outcome(),
        DerivedOutcome::NotEnding,
        "a retained generation leaves the run running"
    );

    assert!(matches!(
        refuse(&fold, &retain(ZETA, 1, session, Epoch(0))),
        FoldError::NotTheOpenGeneration { .. }
    ));
    assert!(matches!(
        refuse(
            &fold,
            &settle(
                ZETA,
                0,
                1,
                AttemptSettlement::Closed {
                    transition: SettlementTransition::Retry,
                    lease: LeaseDisposition::PredictedReleased,
                }
            )
        ),
        FoldError::NotTheOpenGeneration { .. }
    ));

    let retry = attempt_started_resuming(&fold, ZETA, 0, 2, 0, session);
    accepts(&fold, &retry);
    let mut resumed = fold.clone();
    let runner = fold.started().expect("the run has started").runner.clone();
    apply(&mut resumed, &resume(runner));
    assert!(matches!(
        refuse(
            &resumed,
            &attempt_started_resuming(&resumed, ZETA, 0, 2, 0, session)
        ),
        FoldError::StaleIncarnation { .. }
    ));
    assert!(matches!(
        refuse(
            &fold,
            &attempt_started_resuming(&fold, ZETA, 0, 2, 0, "sess-somebody-elses")
        ),
        FoldError::StaleIncarnation { .. }
    ));
}

#[test]
fn a_poisoned_fold_authorises_nothing_while_still_reporting_what_it_holds() {
    let mut fold = wide_started(3);
    queue_candidate(&mut fold, MID, 0);
    retained_generation(&mut fold, ZETA, 0);
    apply(&mut fold, &dispatch(BETA, 0, &sha("base")));

    assert!(
        fold.ready(ALPHA),
        "`alpha` waits on nothing and holds no generation"
    );
    assert!(
        fold.ready_retry(ZETA),
        "`zeta` retained a session in this incarnation"
    );
    assert!(
        fold.pipeline_reservable(),
        "one of three entitlements is held"
    );
    assert!(fold.structurally_admissible());
    assert!(
        fold.integration_admissible(),
        "`mid`'s candidate is queued and eligible"
    );
    assert_eq!(fold.pipeline_held(), 1, "`beta` holds one");

    fold.poison();

    assert!(fold.is_poisoned());
    assert!(!fold.ready(ALPHA), "a poisoned fold offered a dispatch");
    assert!(!fold.ready_retry(ZETA), "a poisoned fold offered a retry");
    assert!(
        !fold.pipeline_reservable(),
        "a poisoned fold offered an entitlement"
    );
    assert!(
        !fold.structurally_admissible(),
        "a poisoned fold called itself admissible"
    );
    assert!(
        !fold.integration_admissible(),
        "a poisoned fold offered an integration"
    );
    for key in [ZETA, ALPHA, MID, BETA] {
        assert!(!fold.ready(key), "a poisoned fold offered a dispatch");
        assert!(!fold.ready_retry(key), "a poisoned fold offered a retry");
    }

    assert_eq!(
        fold.pipeline_held(),
        1,
        "the entitlement is still held; only the authorisation is withdrawn"
    );
}

#[test]
fn an_integration_is_inadmissible_while_the_pipeline_entitlement_is_held() {
    let mut narrow = wide_started(1);
    queue_candidate(&mut narrow, MID, 0);
    assert_eq!(narrow.pipeline_held(), 0, "the generation closed");
    assert!(
        narrow.integration_admissible(),
        "an eligible candidate with the slot free is admissible"
    );

    apply(&mut narrow, &dispatch(ZETA, 0, &sha("base")));
    assert_eq!(narrow.pipeline_held(), 1);
    assert!(!narrow.pipeline_reservable(), "one of one");
    assert!(
        !narrow.ready(ALPHA),
        "a fresh dispatch is refused by the entitlement"
    );
    assert!(
        !narrow.integration_admissible(),
        "and so is an integration, which would hold one of its own"
    );
    assert!(
        !narrow.structurally_admissible(),
        "no branch is structurally admissible while the run's one slot is held"
    );

    let mut wider = wide_started(2);
    queue_candidate(&mut wider, MID, 0);
    apply(&mut wider, &dispatch(ZETA, 0, &sha("base")));
    assert_eq!(wider.pipeline_held(), 1);
    assert!(
        wider.integration_admissible(),
        "one of two entitlements held leaves room for the integration's"
    );
}

#[test]
fn a_ladder_position_is_derived_by_replay_and_not_assumed() {
    let base = sha("base");
    let mut live = started();
    let mut trace = vec![run_started_event()];

    for attempt in 1..=2u32 {
        for event in [
            dispatch(ZETA, attempt - 1, &base),
            attempt_started(&live, ZETA, attempt - 1, 1, 0),
        ] {
            apply(&mut live, &event);
            trace.push(event);
        }
        let last = attempt == 2;
        let settlement = settle(
            ZETA,
            attempt - 1,
            1,
            AttemptSettlement::Closed {
                transition: if last {
                    SettlementTransition::Escalated { rung: 1 }
                } else {
                    SettlementTransition::Retry
                },
                lease: LeaseDisposition::PredictedReleased,
            },
        );
        apply(&mut live, &settlement);
        trace.push(settlement);
    }

    let task = live.task(ZETA).expect("registered");
    assert_eq!(task.rung, 1, "the escalation did not move the task's rung");
    assert_eq!(
        task.attempts_on_rung, 0,
        "the allowance is per rung, so an escalation starts it again"
    );
    assert_eq!(
        task.state,
        TaskState::Pending,
        "an escalated task must be dispatchable again — this is what makes \
             the rung above load-bearing rather than decorative"
    );

    let parsed = TopologyFold::parse_log(&wire(&trace)).expect("the log parses");
    let replayed = TopologyFold::replay(inputs(), &parsed).expect("the log replays");
    let after = replayed.task(ZETA).expect("registered");
    assert_eq!(
        (after.rung, after.attempts_on_rung),
        (task.rung, task.attempts_on_rung),
        "the ladder position did not survive the process that wrote it, so \
             the next one would dispatch this task on a rung the log contradicts"
    );

    assert_ne!(0, after.rung, "a process-local rung tally reads zero here");
}

#[test]
fn an_attempt_runs_at_the_replay_derived_rung_and_an_escalation_climbs_exactly_one() {
    let base = sha("base");
    let mut live = started();
    let mut trace = vec![run_started_event()];

    for (generation, transition) in [
        (0, SettlementTransition::Retry),
        (1, SettlementTransition::Escalated { rung: 1 }),
    ] {
        for event in [
            dispatch(ZETA, generation, &base),
            attempt_started(&live, ZETA, generation, 1, 0),
            settle(
                ZETA,
                generation,
                1,
                AttemptSettlement::Closed {
                    transition,
                    lease: LeaseDisposition::PredictedReleased,
                },
            ),
        ] {
            apply(&mut live, &event);
            trace.push(event);
        }
    }
    let position = |fold: &TopologyFold| {
        let task = fold.task(ZETA).expect("registered");
        (task.rung, task.attempts_on_rung)
    };
    assert_eq!(position(&live), (1, 0), "the escalation put zeta on rung 1");

    let dispatched = dispatch(ZETA, 2, &base);
    apply(&mut live, &dispatched);
    trace.push(dispatched);

    for (label, rung) in [("below", 0), ("above", 2)] {
        let start = attempt_started(&live, ZETA, 2, 1, rung);
        let refused = refuse(&live, &start);
        assert!(
            matches!(
                refused,
                FoldError::WrongRung {
                    kind: "attempt_started",
                    key,
                    attempt: 1,
                    rung: refused_rung,
                    ..
                } if key == ZETA.0 && refused_rung == rung
            ),
            "a start {label} the task's rung, carrying rung {rung}'s own frozen binding, \
             was refused as `{refused}` rather than as the wrong rung"
        );
        assert_eq!(
            position(&live),
            (1, 0),
            "a refused start {label} the rung moved the ladder position"
        );
    }

    let at_position = attempt_started(&live, ZETA, 2, 1, 1);
    apply(&mut live, &at_position);
    trace.push(at_position);

    let escalate = |rung: u32| {
        settle(
            ZETA,
            2,
            1,
            AttemptSettlement::Closed {
                transition: SettlementTransition::Escalated { rung },
                lease: LeaseDisposition::PredictedReleased,
            },
        )
    };
    for (label, rung) in [("backward", 0), ("sideways", 1), ("skipping a rung", 3)] {
        let refused = refuse(&live, &escalate(rung));
        assert!(
            matches!(
                refused,
                FoldError::WrongRung {
                    kind: "attempt_finished",
                    key,
                    attempt: 1,
                    rung: refused_rung,
                    ..
                } if key == ZETA.0 && refused_rung == rung
            ),
            "an escalation {label} onto rung {rung} was refused as `{refused}` rather than \
             as the wrong rung"
        );
    }
    let one_up = escalate(2);
    apply(&mut live, &one_up);
    trace.push(one_up);
    assert_eq!(
        position(&live),
        (2, 0),
        "the escalation onto the next rung did not move the task there"
    );

    for event in [
        dispatch(ZETA, 3, &base),
        attempt_started(&live, ZETA, 3, 1, 2),
    ] {
        apply(&mut live, &event);
        trace.push(event);
    }
    let off_the_top = settle(
        ZETA,
        3,
        1,
        AttemptSettlement::Closed {
            transition: SettlementTransition::Escalated { rung: 3 },
            lease: LeaseDisposition::PredictedReleased,
        },
    );
    assert!(
        matches!(
            refuse(&live, &off_the_top),
            FoldError::WrongRung {
                kind: "attempt_finished",
                rung: 3,
                ..
            }
        ),
        "zeta's ladder has three rungs and the human is the top one, so nothing escalates \
         onto rung 3"
    );
    let retried = settle(
        ZETA,
        3,
        1,
        AttemptSettlement::Closed {
            transition: SettlementTransition::Retry,
            lease: LeaseDisposition::PredictedReleased,
        },
    );
    apply(&mut live, &retried);
    trace.push(retried);
    assert_eq!(
        position(&live),
        (2, 1),
        "the failure on rung 2 was not charged to rung 2's allowance"
    );

    let parsed = TopologyFold::parse_log(&wire(&trace)).expect("the log parses");
    let mut replayed = TopologyFold::replay(inputs(), &parsed).expect("the log replays");
    assert_eq!(
        position(&replayed),
        position(&live),
        "the ladder position did not survive the process that wrote it"
    );
    for fold in [&mut live, &mut replayed] {
        apply(fold, &dispatch(ZETA, 4, &base));
        for rung in [0, 1] {
            assert!(
                matches!(
                    refuse(fold, &attempt_started(fold, ZETA, 4, 1, rung)),
                    FoldError::WrongRung { rung: refused, .. } if refused == rung
                ),
                "a start on rung {rung} was accepted while the log holds rung 2"
            );
        }
        accepts(fold, &attempt_started(fold, ZETA, 4, 1, 2));
    }
}

const CHARGE_ALLOWANCE: fn(&mut RunState, TaskKey, &AttemptRecord) = RunState::charge_allowance;

#[test]
fn an_interrupted_attempt_refunds_the_rungs_allowance() {
    use crate::ladder::FailureKind;

    let base = sha("base");

    let mut spent = started();
    for event in [
        dispatch(ALPHA, 0, &base),
        attempt_started(&spent, ALPHA, 0, 1, 0),
        settle_failing(
            ALPHA,
            0,
            1,
            FailureKind::GateFailed,
            AttemptSettlement::Closed {
                transition: SettlementTransition::Retry,
                lease: LeaseDisposition::PredictedReleased,
            },
        ),
    ] {
        apply(&mut spent, &event);
    }
    assert_eq!(
        spent.task(ALPHA).expect("registered").attempts_on_rung,
        1,
        "a judged rejection is a spent attempt — the worker ran and its work \
             was judged, which is `spends_allowance`'s line"
    );

    let mut refunded = started();
    for event in [
        dispatch(ALPHA, 0, &base),
        attempt_started(&refunded, ALPHA, 0, 1, 0),
        settle_failing(
            ALPHA,
            0,
            1,
            FailureKind::Interrupted,
            AttemptSettlement::Closed {
                transition: SettlementTransition::Retry,
                lease: LeaseDisposition::PredictedReleased,
            },
        ),
    ] {
        apply(&mut refunded, &event);
    }
    assert_eq!(
        refunded.task(ALPHA).expect("registered").attempts_on_rung,
        0,
        "T-ATTEMPT refunds an interrupted attempt's allowance. A fold that \
             counted the START charged for a run that never got a verdict, and \
             an operator paid a pricier tier for the engine having died"
    );

    let label_of = |settlement: &AttemptSettlement| -> &'static str {
        match settlement {
            AttemptSettlement::Retained { .. } => "retained",
            AttemptSettlement::Closed { transition, .. } => match transition {
                SettlementTransition::Succeeded => "closed/succeeded",
                SettlementTransition::Retry => "closed/retry",
                SettlementTransition::Escalated { .. } => "closed/escalated",
                SettlementTransition::Deferred { .. } => "closed/deferred",
                SettlementTransition::Parked { .. } => "closed/parked",
                SettlementTransition::Failed { .. } => "closed/failed",
            },
        }
    };
    let arms: Vec<AttemptSettlement> = vec![
        AttemptSettlement::Retained {
            retained_session: SessionId("sess-ÜNI-allowance".to_owned()),
            retained_incarnation: Epoch(0),
        },
        AttemptSettlement::Closed {
            transition: SettlementTransition::Retry,
            lease: LeaseDisposition::PredictedReleased,
        },
        AttemptSettlement::Closed {
            transition: SettlementTransition::Deferred {
                defers: 1,
                reason: "  the fixture's backoff  ".to_owned(),
            },
            lease: LeaseDisposition::PredictedReleased,
        },
        AttemptSettlement::Closed {
            transition: SettlementTransition::Parked {
                question: question("q-allowance", ALPHA),
            },
            lease: LeaseDisposition::PredictedReleased,
        },
        AttemptSettlement::Closed {
            transition: SettlementTransition::Failed {
                halts_run: false,
                reason: "  the fixture's terminal failure  ".to_owned(),
            },
            lease: LeaseDisposition::PredictedReleased,
        },
    ];
    let mut driven: Vec<&str> = arms.iter().map(&label_of).collect();
    driven.sort_unstable();
    assert_eq!(
        driven,
        [
            "closed/deferred",
            "closed/failed",
            "closed/parked",
            "closed/retry",
            "retained"
        ],
        "the settlements driven below are not the vocabulary minus \
         `closed/succeeded` and `closed/escalated`, so an arm has left this \
         table and the pair is asserted about fewer settlements than the doc \
         above claims"
    );
    for settlement in arms {
        let label = label_of(&settlement);
        for (kind, spent) in [
            (FailureKind::GateFailed, 1_u32),
            (FailureKind::Interrupted, 0),
        ] {
            let mut fold = started();
            for event in [
                dispatch(ALPHA, 0, &base),
                attempt_started(&fold, ALPHA, 0, 1, 0),
            ] {
                apply(&mut fold, &event);
            }
            let mut event = settle_failing(ALPHA, 0, 1, kind, settlement.clone());
            if let TopologyEventBody::AttemptFinished { data } = &mut event.body {
                if let AttemptSettlement::Retained {
                    retained_session, ..
                } = &data.settlement
                {
                    data.record.session_id = Some(retained_session.0.clone());
                }
            }
            apply(&mut fold, &event);
            assert_eq!(
                fold.task(ALPHA).expect("registered").attempts_on_rung,
                spent,
                "{label} settling a {kind:?} attempt did not leave the rung's \
                 allowance where `ladder::spends_allowance` puts it. The charge \
                 is decided by the failure and by nothing about the \
                 settlement's shape, so an arm that skips it hands an operator \
                 retries on a rung already paid for"
            );
        }
    }

    let mut direct = started();
    apply(&mut direct, &dispatch(ALPHA, 0, &base));
    let mut run = direct.run.take().expect("the fixture's run has started");
    let mut judged = attempt_record(1);
    judged.failure = Some(crate::events::FailureRecord {
        kind: FailureKind::GateFailed,
        origin: crate::ladder::FailureOrigin::Worker,
        reason: "the fixture's judged failure".to_owned(),
        detail: None,
    });
    CHARGE_ALLOWANCE(&mut run, ALPHA, &judged);
    direct.run = Some(run);
    assert_eq!(
        direct.task(ALPHA).expect("registered").attempts_on_rung,
        1,
        "the path `RunState::charge_allowance` resolves to an item that does \
             not charge the rung, so the census's fixture names one thing and \
             the appliers call another"
    );
}

#[test]
fn a_deferral_count_is_derived_by_replay_and_not_by_a_process_local_tally() {
    let base = sha("base");
    let mut live = started();
    let mut trace = vec![run_started_event()];

    for round in 1..=3u32 {
        for event in [
            dispatch(ALPHA, round - 1, &base),
            attempt_started(&live, ALPHA, round - 1, 1, 0),
        ] {
            apply(&mut live, &event);
            trace.push(event);
        }
        let settlement = settle(
            ALPHA,
            round - 1,
            1,
            AttemptSettlement::Closed {
                transition: SettlementTransition::Deferred {
                    defers: round,
                    reason: "the pool is down".to_owned(),
                },
                lease: LeaseDisposition::PredictedReleased,
            },
        );
        apply(&mut live, &settlement);
        trace.push(settlement);

        let woken = ev(TopologyEventBody::DeferWaitElapsed {
            data: DeferWaitElapsed4 {
                waited_ms: 30_000,
                round,
            },
        });
        apply(&mut live, &woken);
        trace.push(woken);
    }

    let live_defers = live.task(ALPHA).expect("the task is registered").defers;
    assert_eq!(live_defers, 3, "the writing process counted three");

    let parsed = TopologyFold::parse_log(&wire(&trace)).expect("the log parses");
    let replayed = TopologyFold::replay(inputs(), &parsed).expect("the log replays");
    let replayed_defers = replayed.task(ALPHA).expect("registered").defers;

    assert_eq!(
        replayed_defers, live_defers,
        "the count did not survive the process that wrote it, so the next \
             one would decide the outage branch from a number the log \
             contradicts"
    );

    let process_local_tally: u32 = 0;
    assert_ne!(
        process_local_tally, replayed_defers,
        "a process-local tally is only wrong across a resume, which is \
             exactly when nothing is watching it"
    );
}

#[test]
fn the_statement_accessors_report_the_run_rather_than_authorising_anything() {
    let unstarted = TopologyFold::new(inputs());
    assert!(
        !unstarted.run_is_ending(),
        "a run that has recorded nothing has not ended"
    );
    assert!(!unstarted.backoff_pending());
    assert!(!unstarted.questions_open());

    let mut fold = started();
    assert!(!fold.run_is_ending());
    assert!(!fold.backoff_pending());
    assert!(!fold.questions_open());

    apply(&mut fold, &dispatch(ALPHA, 0, &sha("base")));
    let start = attempt_started(&fold, ALPHA, 0, 1, 0);
    apply(&mut fold, &start);
    apply(
        &mut fold,
        &settle(
            ALPHA,
            0,
            1,
            AttemptSettlement::Closed {
                transition: SettlementTransition::Deferred {
                    defers: 1,
                    reason: "  the pool is down  ".to_owned(),
                },
                lease: LeaseDisposition::PredictedReleased,
            },
        ),
    );
    assert!(
        fold.backoff_pending(),
        "a deferred task is waiting on a wait"
    );
    assert!(!fold.questions_open(), "and a wait is not a question");
    assert!(!fold.run_is_ending(), "neither ends the run");

    apply(&mut fold, &raised("q-ÜNI-statement", ZETA));
    assert!(fold.questions_open());
    assert!(fold.backoff_pending(), "a question is not a wait either");
    assert!(!fold.run_is_ending());

    let mut poisoned = fold.clone();
    poisoned.poison();
    assert!(
        poisoned.backoff_pending(),
        "poisoning unsaid a deferred task"
    );
    assert!(
        poisoned.questions_open(),
        "poisoning unsaid an open question"
    );
    assert!(
        !poisoned.structurally_admissible(),
        "and it did withdraw the authorisation"
    );

    let mut stopped = started();
    apply(&mut stopped, &budget_exceeded(0, Some(MID)));
    assert!(stopped.run_is_ending(), "a stop of this epoch ends the run");
    apply(&mut stopped, &resume(container_runner()));
    assert!(
        !stopped.run_is_ending(),
        "the resume raised the ceiling the stop was against"
    );
    stopped.poison();
    assert!(
        !stopped.run_is_ending(),
        "poisoning invented an ending the log does not record"
    );

    let mut halted = started();
    apply(&mut halted, &dispatch(ZETA, 0, &sha("base")));
    let start = attempt_started(&halted, ZETA, 0, 1, 0);
    apply(&mut halted, &start);
    apply(
        &mut halted,
        &settle(
            ZETA,
            0,
            1,
            AttemptSettlement::Closed {
                transition: SettlementTransition::Failed {
                    halts_run: true,
                    reason: "  the halt policy fired  ".to_owned(),
                },
                lease: LeaseDisposition::PredictedReleased,
            },
        ),
    );
    assert_eq!(halted.halted_at(), Some(ZETA));
    assert!(halted.run_is_ending());
    halted.poison();
    assert!(halted.run_is_ending(), "poisoning unsaid a halt");
}
