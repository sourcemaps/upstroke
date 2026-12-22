use super::*;

pub(super) fn run_a_budget_stop_belongs_to_the_epoch_that_hit_the_ceiling() {
    let mut fold = started();
    assert!(matches!(
        refuse(&fold, &budget_exceeded(3, None)),
        FoldError::InconsistentRecord { .. }
    ));
    assert!(matches!(
        refuse(&fold, &budget_exceeded(0, Some(TaskKey(9)))),
        FoldError::UnknownKey { key: 9, .. }
    ));
    apply(&mut fold, &budget_exceeded(0, Some(ZETA)));
    assert_eq!(
        fold.budget_stop(),
        Some(BudgetStop {
            epoch: Epoch(0),
            budget: BudgetKind::Run,
        })
    );
    apply(&mut fold, &resume(container_runner()));
    assert_eq!(fold.budget_stop(), None);
    assert!(matches!(
        refuse(&fold, &budget_exceeded(0, None)),
        FoldError::InconsistentRecord { .. }
    ));
    accepts(&fold, &budget_exceeded(1, None));
}

pub(super) fn run_a_budget_stop_records_a_ceiling_its_own_recorded_spend_reached() {
    let fold = started();
    let breach = |limit_usd: f64, spent_usd: f64| {
        ev(TopologyEventBody::BudgetExceeded {
            data: BudgetExceeded4 {
                epoch: Epoch(0),
                budget: BudgetKind::Run,
                limit_usd,
                spent_usd,
                key: Some(ZETA),
            },
        })
    };

    accepts(&fold, &breach(12.5, 13.75));
    accepts(&fold, &breach(12.5, 12.5));

    let FoldError::InconsistentRecord { kind, detail } = refuse(&fold, &breach(12.5, 12.49)) else {
        panic!("a stop for a ceiling its own spend has not reached is refused as one");
    };
    assert_eq!(kind, "budget_exceeded");
    assert_eq!(
        detail,
        "it stops the run for a `run_usd` ceiling of 12.5 that its own recorded spend of 12.49 \
         has not reached"
    );

    for (label, limit_usd, spent_usd) in [
        ("an unordered spend", 12.5_f64, f64::NAN),
        ("an unordered ceiling", f64::NAN, 13.75),
        ("an unbounded ceiling", f64::INFINITY, 13.75),
        ("an unbounded spend", 12.5, f64::INFINITY),
    ] {
        let FoldError::InconsistentRecord { kind, detail } =
            refuse(&fold, &breach(limit_usd, spent_usd))
        else {
            panic!("{label} is refused as an inconsistent record");
        };
        assert_eq!(kind, "budget_exceeded");
        assert!(
            detail.contains("a budget is a finite number of dollars"),
            "{label}: {detail}"
        );
    }
}

pub(super) fn run_a_budget_exceeded_with_a_zero_or_negative_ceiling_is_refused() {
    let fold = started();
    let breach = |budget: BudgetKind, limit_usd: f64, spent_usd: f64| {
        ev(TopologyEventBody::BudgetExceeded {
            data: BudgetExceeded4 {
                epoch: Epoch(0),
                budget,
                limit_usd,
                spent_usd,
                key: Some(ZETA),
            },
        })
    };

    for (budget, label, limit_usd, spent_usd) in [
        (BudgetKind::Run, "zero run ceiling", 0.0, 0.0),
        (
            BudgetKind::Run,
            "zero run ceiling with positive spend",
            0.0,
            0.75,
        ),
        (BudgetKind::Run, "negative zero run ceiling", -0.0, 0.0),
        (
            BudgetKind::Run,
            "negative run ceiling with zero spend",
            -1.0,
            0.0,
        ),
        (
            BudgetKind::Run,
            "negative run ceiling with equal spend",
            -1.0,
            -1.0,
        ),
        (
            BudgetKind::Run,
            "negative run ceiling with lower spend",
            -1.0,
            -2.0,
        ),
        (BudgetKind::Task, "zero task ceiling", 0.0, 0.0),
        (
            BudgetKind::Task,
            "zero task ceiling with positive spend",
            0.0,
            1.25,
        ),
        (BudgetKind::Task, "negative task ceiling", -0.5, 0.0),
        (
            BudgetKind::Task,
            "negative task ceiling with positive spend",
            -0.5,
            2.0,
        ),
        (
            BudgetKind::Task,
            "negative task ceiling with lower spend",
            -0.5,
            -1.0,
        ),
    ] {
        let FoldError::InconsistentRecord { kind, detail } =
            refuse(&fold, &breach(budget, limit_usd, spent_usd))
        else {
            panic!("{label} is refused as an inconsistent record");
        };
        assert_eq!(kind, "budget_exceeded");
        assert_eq!(
            detail,
            format!(
                "it records a `{budget}` ceiling of {limit_usd}, and a budget ceiling is a \
                 positive finite number of dollars"
            ),
            "{label}"
        );
    }

    accepts(
        &fold,
        &breach(BudgetKind::Run, f64::MIN_POSITIVE, f64::MIN_POSITIVE),
    );
    accepts(&fold, &breach(BudgetKind::Run, 1.0, 1.0));
    accepts(&fold, &breach(BudgetKind::Task, 1.0, 1.0));
}

pub(super) fn run_a_wait_never_elapses_under_a_halt_or_a_budget_stop() {
    let base = sha("base");
    let elapsed = ev(TopologyEventBody::DeferWaitElapsed {
        data: DeferWaitElapsed4 {
            waited_ms: 30_000,
            round: 1,
        },
    });

    let mut deferred = started();
    apply(&mut deferred, &dispatch(ZETA, 0, &base));
    let start = attempt_started(&deferred, ZETA, 0, 1, 0);
    apply(&mut deferred, &start);
    apply(
        &mut deferred,
        &settle(
            ZETA,
            0,
            1,
            AttemptSettlement::Closed {
                transition: SettlementTransition::Deferred {
                    defers: 1,
                    reason: "  the pool was down  ".to_owned(),
                },
                lease: LeaseDisposition::PredictedReleased,
            },
        ),
    );
    assert_eq!(deferred.task_state(ZETA), Some(TaskState::Deferred));
    accepts(&deferred, &elapsed);

    let mut budget = deferred.clone();
    apply(&mut budget, &budget_exceeded(0, None));
    assert_eq!(
        refuse(&budget, &elapsed),
        FoldError::RunEnding {
            kind: "defer_wait_elapsed",
            what: "the budget stop",
        }
    );
    apply(&mut budget, &resume(container_runner()));
    assert_eq!(
        budget.task_state(ZETA),
        Some(TaskState::Pending),
        "a resume wakes what the wait would have"
    );

    let mut halted = deferred.clone();
    apply(&mut halted, &dispatch(ALPHA, 0, &base));
    let start = attempt_started(&halted, ALPHA, 0, 1, 0);
    apply(&mut halted, &start);
    apply(
        &mut halted,
        &settle(
            ALPHA,
            0,
            1,
            AttemptSettlement::Closed {
                transition: SettlementTransition::Failed {
                    halts_run: true,
                    reason: "  the ladder ran out  ".to_owned(),
                },
                lease: LeaseDisposition::PredictedReleased,
            },
        ),
    );
    assert_eq!(
        refuse(&halted, &elapsed),
        FoldError::RunEnding {
            kind: "defer_wait_elapsed",
            what: "a halting settlement",
        }
    );
    apply(&mut halted, &resume(container_runner()));
    assert_eq!(halted.epoch(), Some(Epoch(1)));
    assert_eq!(
        refuse(&halted, &elapsed),
        FoldError::RunEnding {
            kind: "defer_wait_elapsed",
            what: "a halting settlement",
        },
        "a resume raised the ceiling a budget stop was against and it did the same to a halt"
    );

    let head = sha("head");
    let proposal = sha("proposal");
    let mut both = two_queued();
    apply(
        &mut both,
        &verification_started(MID, 0, 0, &head, &proposal),
    );
    apply(
        &mut both,
        &unavailable_event(0, outage(), UnavailableOutcome::Deferred { defers: 1 }),
    );
    assert!(both.queue().expect("started").entries()[0].verification_deferred);
    apply(&mut both, &elapsed);
    assert!(
        both.queue()
            .expect("started")
            .entries()
            .iter()
            .all(|entry| !entry.verification_deferred),
        "one wait wakes every waiter, so the order they deferred in cannot become an order \
             they retry in"
    );
}
