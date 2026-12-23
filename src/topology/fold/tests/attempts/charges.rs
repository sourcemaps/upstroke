use super::*;

const KIND: &str = "attempt_charged";

fn charge(
    key: TaskKey,
    generation: u32,
    attempt: u32,
    cost_usd: Option<f64>,
    reviews: Vec<ReviewRecord>,
) -> TopologyEvent {
    ev(TopologyEventBody::AttemptCharged {
        data: AttemptCharged {
            key,
            generation: GenerationId(generation),
            attempt: AttemptNumber(attempt),
            cost_usd,
            reviews,
        },
    })
}

fn priced(cost_usd: f64) -> ReviewRecord {
    let mut pass = review_pass("primary", ReviewPassOutcome::Failed);
    pass.cost_usd = Some(cost_usd);
    pass
}

fn worker_charge(attempt: u32) -> TopologyEvent {
    charge(
        ZETA,
        0,
        attempt,
        Some(0.875),
        vec![
            priced(0.125),
            review_pass("alternative", ReviewPassOutcome::Failed),
        ],
    )
}

fn interrupted(key: TaskKey, generation: u32, attempt: u32) -> TopologyEvent {
    ev(TopologyEventBody::AttemptInterrupted {
        data: AttemptInterrupted4 {
            key,
            generation: GenerationId(generation),
            attempt: AttemptNumber(attempt),
            lease: LeaseDisposition::PredictedReleased,
            detail: "  the judgement could not be completed  ".to_owned(),
        },
    })
}

fn retry(key: TaskKey, generation: u32, attempt: u32) -> TopologyEvent {
    settle(
        key,
        generation,
        attempt,
        AttemptSettlement::Closed {
            transition: SettlementTransition::Retry,
            lease: LeaseDisposition::PredictedReleased,
        },
    )
}

/// A run with attempt 1 of `ZETA` generation 0 in flight, and the log that reaches it.
fn zeta_in_flight() -> (TopologyFold, Vec<TopologyEvent>) {
    let base = sha("base");
    let mut fold = started();
    let mut log = vec![run_started_event()];
    push(&mut fold, &mut log, dispatch(ZETA, 0, &base));
    let start = attempt_started(&fold, ZETA, 0, 1, 0);
    push(&mut fold, &mut log, start);
    (fold, log)
}

/// Applies `event` live and asks a replay of the log that now ends with it for the same state.
#[track_caller]
fn taken_live_and_on_replay(
    fold: &mut TopologyFold,
    log: &mut Vec<TopologyEvent>,
    event: TopologyEvent,
) {
    push(fold, log, event);
    let replayed = TopologyFold::replay(inputs(), log)
        .unwrap_or_else(|error| panic!("the log the live fold took must replay: {error}"));
    assert_eq!(
        replayed.run, fold.run,
        "the live fold and a replay of its log reach different states"
    );
}

/// Asks the live fold and a replay for the same refusal, and wants it to name `kind`.
#[track_caller]
fn refused_naming(
    fold: &TopologyFold,
    log: &[TopologyEvent],
    event: &TopologyEvent,
    kind: &str,
) -> FoldError {
    let error = refused_live_and_on_replay(fold, log, event);
    let message = error.to_string();
    assert!(
        message.contains(&format!("`{kind}`")),
        "the refusal does not name `{kind}`: {message}"
    );
    error
}

#[track_caller]
fn refused_as_counted_twice(
    fold: &TopologyFold,
    log: &[TopologyEvent],
    event: &TopologyEvent,
    kind: &str,
) {
    let error = refused_naming(fold, log, event, kind);
    let FoldError::InconsistentRecord { detail, .. } = &error else {
        panic!("`{kind}` after a charge is refused as a second count, not as {error}");
    };
    assert!(
        detail.contains("`attempt_charged` already records") && detail.contains("twice"),
        "the refusal does not say the spend would be counted twice: {detail}"
    );
}

fn spend_recorded(fold: &TopologyFold, key: TaskKey, generation: u32) -> Option<AttemptNumber> {
    fold.run
        .as_ref()
        .and_then(|run| run.tasks.get(key.index()))
        .and_then(|task| {
            task.generations
                .iter()
                .find(|kept| kept.id == GenerationId(generation))
        })
        .and_then(|generation| generation.spend_recorded)
}

#[test]
fn a_charge_is_taken_once_for_the_attempt_in_flight_and_moves_nothing_else() {
    let (mut fold, mut log) = zeta_in_flight();
    assert_eq!(
        spend_recorded(&fold, ZETA, 0),
        None,
        "a new generation records no spend"
    );
    let before = fold.run.clone().expect("the run has started");

    taken_live_and_on_replay(&mut fold, &mut log, worker_charge(1));
    assert_eq!(spend_recorded(&fold, ZETA, 0), Some(AttemptNumber(1)));

    let mut after = fold.run.clone().expect("the run has started");
    let generation = after.tasks[ZETA.index()]
        .open_mut()
        .expect("the charged generation is still open");
    assert_eq!(
        generation.class,
        GenerationClass::InFlight {
            attempt: AttemptNumber(1)
        },
        "a charge settles nothing: the attempt is still running"
    );
    generation.spend_recorded = None;
    assert_eq!(
        after, before,
        "a charge moved something other than the record of the spend: the class, the lease, the \
         ladder position, the allowance or a question"
    );

    for second in [
        worker_charge(1),
        charge(ZETA, 0, 1, Some(0.0), Vec::new()),
        charge(ZETA, 0, 1, None, vec![priced(0.5)]),
    ] {
        refused_as_counted_twice(&fold, &log, &second, KIND);
    }
}

#[test]
fn a_charge_for_any_other_attempt_generation_or_task_is_refused() {
    let (fold, log) = zeta_in_flight();
    let cases = [
        ("a later attempt", charge(ZETA, 0, 2, Some(0.5), Vec::new())),
        ("attempt zero", charge(ZETA, 0, 0, Some(0.5), Vec::new())),
        (
            "another generation",
            charge(ZETA, 1, 1, Some(0.5), Vec::new()),
        ),
        (
            "a task with no generation",
            charge(ALPHA, 0, 1, Some(0.5), Vec::new()),
        ),
        (
            "an unregistered task",
            charge(TaskKey(9), 0, 1, Some(0.5), Vec::new()),
        ),
    ];
    for (what, event) in &cases {
        let error = refused_naming(&fold, &log, event, KIND);
        assert!(
            matches!(
                error,
                FoldError::WrongAttempt { .. }
                    | FoldError::NotTheOpenGeneration { .. }
                    | FoldError::UnknownKey { .. }
            ),
            "{what}: the charge is refused for its identity, not as {error}"
        );
    }

    let base = sha("base");
    let mut fold = started();
    let mut log = vec![run_started_event()];
    push(&mut fold, &mut log, dispatch(ZETA, 0, &base));
    refused_naming(&fold, &log, &worker_charge(1), KIND);

    let start = attempt_started(&fold, ZETA, 0, 1, 0);
    push(&mut fold, &mut log, start);
    push(
        &mut fold,
        &mut log,
        retain(ZETA, 1, "sess-ÜNI-charged", Epoch(0)),
    );
    assert!(
        matches!(
            refused_naming(&fold, &log, &worker_charge(1), KIND),
            FoldError::NotTheOpenGeneration { .. }
        ),
        "a retained-idle generation has no attempt running to charge"
    );

    let resumed = attempt_started_resuming(&fold, ZETA, 0, 2, 0, "sess-ÜNI-charged");
    push(&mut fold, &mut log, resumed);
    assert!(
        matches!(
            refused_naming(&fold, &log, &worker_charge(1), KIND),
            FoldError::WrongAttempt { .. }
        ),
        "an attempt that has settled is not the one in flight"
    );
    taken_live_and_on_replay(&mut fold, &mut log, worker_charge(2));
    assert_eq!(spend_recorded(&fold, ZETA, 0), Some(AttemptNumber(2)));
}

#[test]
fn an_empty_charge_and_an_unusable_price_are_refused() {
    let (fold, log) = zeta_in_flight();
    let cases = [
        ("no price and no pass", charge(ZETA, 0, 1, None, Vec::new())),
        (
            "a negative worker price",
            charge(ZETA, 0, 1, Some(-0.25), Vec::new()),
        ),
        (
            "a NaN worker price",
            charge(ZETA, 0, 1, Some(f64::NAN), Vec::new()),
        ),
        (
            "an infinite worker price",
            charge(ZETA, 0, 1, Some(f64::INFINITY), vec![priced(0.5)]),
        ),
        (
            "a negative price of a pass",
            charge(ZETA, 0, 1, Some(0.5), vec![priced(0.5), priced(-1.0)]),
        ),
        (
            "a non-finite price of a pass",
            charge(ZETA, 0, 1, None, vec![priced(f64::NEG_INFINITY)]),
        ),
        (
            "a NaN price of a pass",
            charge(ZETA, 0, 1, None, vec![priced(f64::NAN)]),
        ),
    ];
    for (what, event) in &cases {
        let error = refused_naming(&fold, &log, event, KIND);
        assert!(
            matches!(error, FoldError::InconsistentRecord { .. }),
            "{what}: refused for its content, not as {error}"
        );
    }

    for free in [
        charge(ZETA, 0, 1, Some(0.0), Vec::new()),
        charge(ZETA, 0, 1, None, vec![priced(0.0)]),
        charge(
            ZETA,
            0,
            1,
            None,
            vec![review_pass("primary", ReviewPassOutcome::Unavailable)],
        ),
    ] {
        let (mut fold, mut log) = zeta_in_flight();
        taken_live_and_on_replay(&mut fold, &mut log, free);
        assert_eq!(spend_recorded(&fold, ZETA, 0), Some(AttemptNumber(1)));
    }
}

#[test]
fn after_a_charge_only_the_interruption_settles_the_attempt() {
    let base = sha("base");
    let (unchanged, unchanged_log) = zeta_in_flight();
    for settlement in [
        retry(ZETA, 0, 1),
        retain(ZETA, 1, "sess-ÜNI-charged", Epoch(0)),
        candidate_prepared(ZETA, 0, &base),
    ] {
        let mut fold = unchanged.clone();
        let mut log = unchanged_log.clone();
        taken_live_and_on_replay(&mut fold, &mut log, settlement);
    }

    let (mut fold, mut log) = zeta_in_flight();
    taken_live_and_on_replay(&mut fold, &mut log, worker_charge(1));
    refused_as_counted_twice(&fold, &log, &retry(ZETA, 0, 1), "attempt_finished");
    refused_as_counted_twice(
        &fold,
        &log,
        &retain(ZETA, 1, "sess-ÜNI-charged", Epoch(0)),
        "attempt_finished",
    );
    refused_as_counted_twice(
        &fold,
        &log,
        &candidate_prepared(ZETA, 0, &base),
        "candidate_prepared",
    );

    let mut retained = interrupted(ZETA, 0, 1);
    if let TopologyEventBody::AttemptInterrupted { data } = &mut retained.body {
        data.lease = LeaseDisposition::PredictedRetained;
    }
    assert!(
        matches!(
            refused_naming(&fold, &log, &retained, "attempt_interrupted"),
            FoldError::InvalidLeaseDisposition { .. }
        ),
        "the interruption keeps its lease rules after a charge"
    );
    taken_live_and_on_replay(&mut fold, &mut log, interrupted(ZETA, 0, 1));
    assert_eq!(fold.task_state(ZETA), Some(TaskState::Pending));
    assert!(
        fold.task(ZETA).expect("zeta").open().is_none(),
        "the interruption closed the charged generation"
    );
    assert_eq!(
        spend_recorded(&fold, ZETA, 0),
        Some(AttemptNumber(1)),
        "the closed generation still records its charge"
    );

    push(&mut fold, &mut log, dispatch(ZETA, 1, &base));
    let start = attempt_started(&fold, ZETA, 1, 1, 0);
    push(&mut fold, &mut log, start);
    assert_eq!(
        spend_recorded(&fold, ZETA, 1),
        None,
        "a charge belongs to its generation"
    );
    taken_live_and_on_replay(&mut fold, &mut log, retry(ZETA, 1, 1));
}

#[test]
fn a_halted_and_a_budget_stopped_run_still_take_the_charge() {
    let base = sha("base");
    let (mut fold, mut log) = zeta_in_flight();
    push(&mut fold, &mut log, dispatch(ALPHA, 0, &base));
    let start = attempt_started(&fold, ALPHA, 0, 1, 0);
    push(&mut fold, &mut log, start);
    push(
        &mut fold,
        &mut log,
        settle(
            ALPHA,
            0,
            1,
            AttemptSettlement::Closed {
                transition: SettlementTransition::Failed {
                    halts_run: true,
                    reason: "  the fixture's halting failure  ".to_owned(),
                },
                lease: LeaseDisposition::PredictedReleased,
            },
        ),
    );
    assert_eq!(
        fold.run.as_ref().and_then(|run| run.halted_at),
        Some(ALPHA),
        "the run is halted"
    );
    taken_live_and_on_replay(&mut fold, &mut log, worker_charge(1));
    assert_eq!(spend_recorded(&fold, ZETA, 0), Some(AttemptNumber(1)));
    refused_as_counted_twice(&fold, &log, &worker_charge(1), KIND);
    taken_live_and_on_replay(&mut fold, &mut log, interrupted(ZETA, 0, 1));

    let (mut fold, mut log) = zeta_in_flight();
    push(&mut fold, &mut log, budget_exceeded(0, Some(ZETA)));
    assert!(
        fold.run
            .as_ref()
            .is_some_and(RunState::budget_stop_is_current),
        "the run is stopped by its budget"
    );
    taken_live_and_on_replay(&mut fold, &mut log, worker_charge(1));
    assert_eq!(spend_recorded(&fold, ZETA, 0), Some(AttemptNumber(1)));
    refused_as_counted_twice(&fold, &log, &worker_charge(1), KIND);
    taken_live_and_on_replay(&mut fold, &mut log, interrupted(ZETA, 0, 1));
}

#[test]
fn a_charge_survives_a_resume_and_is_still_refused_twice() {
    let base = sha("base");
    let (mut fold, mut log) = zeta_in_flight();
    taken_live_and_on_replay(&mut fold, &mut log, worker_charge(1));
    taken_live_and_on_replay(&mut fold, &mut log, resume(container_runner()));
    assert_eq!(
        spend_recorded(&fold, ZETA, 0),
        Some(AttemptNumber(1)),
        "a resume forgets no charge"
    );
    refused_as_counted_twice(&fold, &log, &worker_charge(1), KIND);
    refused_as_counted_twice(&fold, &log, &retry(ZETA, 0, 1), "attempt_finished");
    refused_as_counted_twice(
        &fold,
        &log,
        &candidate_prepared(ZETA, 0, &base),
        "candidate_prepared",
    );

    let parsed = TopologyFold::parse_log(&wire(&log)).expect("the log parses");
    assert_eq!(parsed, log, "the charge reads back as it was written");
    let reopened = TopologyFold::replay(inputs(), &parsed).expect("the written log replays");
    assert_eq!(reopened.run, fold.run);
    refused_as_counted_twice(&reopened, &parsed, &worker_charge(1), KIND);

    taken_live_and_on_replay(&mut fold, &mut log, interrupted(ZETA, 0, 1));
}
