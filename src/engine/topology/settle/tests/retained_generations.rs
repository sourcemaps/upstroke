use super::*;

#[test]
fn retained_generation_closed_before_run_resumed() {
    let mut fold = started();
    retained_generation(&mut fold, ALEPH, 0);

    assert!(
        fold.ready_retry(ALEPH),
        "the fold alone cannot tell a fresh process from the retaining one inside one epoch, \
         which is why recovery order rather than the predicate is the protection"
    );

    let closed = close_retained(&fold, &GenerationCloseReason::ResumeDiscardsRetainedSession)
        .expect("recovery step (e) closes it");
    assert_eq!(closed.len(), 1);
    assert_eq!(closed[0].key, ALEPH);
    assert_eq!(closed[0].generation, GenerationId(0));
    assert_eq!(closed[0].lease, LeaseDisposition::PredictedReleased);
    assert_eq!(
        closed[0].reason,
        GenerationCloseReason::ResumeDiscardsRetainedSession
    );

    apply(
        &mut fold,
        &ev(TopologyEventBody::GenerationClosed {
            data: closed[0].clone(),
        }),
    );
    assert!(!fold.ready_retry(ALEPH), "the closed generation is retried");

    apply(&mut fold, &resume_event());
    assert_eq!(fold.epoch(), Some(Epoch(1)));
    assert!(!fold.ready_retry(ALEPH));
    assert!(
        fold.ready(ALEPH),
        "T-RETAINED: the next dispatch creates a fresh generation"
    );
    let next = dispatch(ALEPH, 1);
    fold.plan_transition(&next).expect("a fresh generation");
    assert!(
        close_retained(&fold, &GenerationCloseReason::ResumeDiscardsRetainedSession)
            .expect("no retained generations")
            .is_empty()
    );
}

#[test]
fn retained_generation_closed_when_worktree_missing() {
    let mut fold = started();
    retained_generation(&mut fold, ALEPH, 0);
    let mut reservations = Reservations::new();
    let worktrees = FixedVerify::failing(VerifyFailure::Missing);
    let mut hooks = HarnessTopologyHooks::new(Arc::new(Mutex::new(HookHarness::new())));

    let outcome = retry(
        &fold,
        &mut reservations,
        &worktrees,
        hooks.effects(),
        &retry_request(ALEPH, 0),
    )
    .expect("a missing worktree is a decision, not an error");

    let RetryOutcome::Close { closed, failure } = outcome else {
        panic!("a missing worktree must not start an attempt");
    };
    assert_eq!(failure, VerifyFailure::Missing);
    assert_eq!(closed.reason, GenerationCloseReason::WorktreeMissing);
    assert_eq!(closed.key, ALEPH);
    assert_eq!(closed.generation, GenerationId(0));
    assert!(
        reservations.is_empty() && reservations.balances(),
        "a pre-append failure left the provisional reservation held"
    );

    apply(
        &mut fold,
        &ev(TopologyEventBody::GenerationClosed { data: closed }),
    );
    assert!(!fold.ready_retry(ALEPH));
    assert!(
        fold.ready(ALEPH),
        "the task returns to an ordinary dispatch"
    );
}

#[test]
fn retained_generation_closed_at_run_end() {
    let mut fold = started();
    retained_generation(&mut fold, ALEPH, 0);
    in_flight(&mut fold, BET, 0);
    let mut halting = finished(BET, 0, 1, Next::Fail);
    halting.halts_run = true;
    settle_into(&mut fold, &halting);

    assert_eq!(fold.halted_at(), Some(BET));
    assert_eq!(
        fold.derived_outcome(),
        DerivedOutcome::NotEnding,
        "the open retained generation is what a run-end closure has to close"
    );

    let closed = close_retained(&fold, &run_ending(RunOutcome::Halted)).expect("closes");
    assert_eq!(closed.len(), 1);
    assert_eq!(
        closed[0].reason,
        GenerationCloseReason::RunEnding {
            outcome: RunOutcome::Halted
        },
        "a run-end closure that reused the resume reason would claim a fresh process"
    );
    apply(
        &mut fold,
        &ev(TopologyEventBody::GenerationClosed {
            data: closed[0].clone(),
        }),
    );
    assert_eq!(
        fold.derived_outcome(),
        DerivedOutcome::Ending(RunOutcome::Halted)
    );
}

#[test]
fn only_an_idle_generation_is_closed() {
    let mut fold = started();
    in_flight(&mut fold, ALEPH, 0);
    let error = close_generation(&fold, ALEPH, GenerationCloseReason::WorktreeMissing)
        .expect_err("an in-flight generation is settled, not closed");
    assert!(format!("{error}").contains("in flight"), "{error}");

    let error = close_generation(&fold, GIMEL, GenerationCloseReason::WorktreeMissing)
        .expect_err("no open generation");
    assert!(format!("{error}").contains("no open generation"), "{error}");

    let mut fold = started();
    apply(&mut fold, &dispatch(BET, 0));
    let closed = close_generation(&fold, BET, run_ending(RunOutcome::Complete))
        .expect("an open generation with no attempt closes");
    assert_eq!(closed.generation, GenerationId(0));
}

#[test]
fn same_generation_retry_regates_cumulative_tree() {
    let mut fold = started();
    let session = retained_generation(&mut fold, ALEPH, 0);
    let mut reservations = Reservations::new();
    let worktrees = FixedVerify::passing();
    let mut hooks = HarnessTopologyHooks::new(Arc::new(Mutex::new(HookHarness::new())));
    let request = retry_request(ALEPH, 0);

    let outcome = retry(
        &fold,
        &mut reservations,
        &worktrees,
        hooks.effects(),
        &request,
    )
    .expect("the retaining incarnation retries in place");

    assert_eq!(
        worktrees.asked(),
        vec![(
            Slot::Task {
                key: "0".to_owned(),
                generation: 0
            },
            Quiescence::HoldsTree(sha("cumulative-tree").0)
        )]
    );

    let RetryOutcome::Start(started_event) = outcome else {
        panic!("a verified worktree starts the attempt");
    };
    assert_eq!(started_event.key, ALEPH);
    assert_eq!(
        started_event.generation,
        GenerationId(0),
        "a retry runs in the generation that retained the session"
    );
    assert_eq!(started_event.attempt, AttemptNumber(2));
    assert_eq!(started_event.resume_session, Some(session));

    assert!(!reservations.is_empty(), "the retry took no reservation");
    reservations
        .convert(ALEPH, ReservationKind::Retry)
        .expect("converted at the append");
    assert!(reservations.balances());

    apply(
        &mut fold,
        &ev(TopologyEventBody::AttemptStarted {
            data: *started_event,
        }),
    );
    assert!(matches!(
        fold.task(ALEPH).and_then(|task| task.generations.first()),
        Some(held) if held.class == GenerationClass::InFlight { attempt: AttemptNumber(2) }
    ));
}

#[test]
fn retry_refused_after_resume() {
    let mut fold = started();
    retained_generation(&mut fold, ALEPH, 0);
    apply(&mut fold, &resume_event());
    assert_eq!(fold.epoch(), Some(Epoch(1)));
    assert!(
        !fold.ready_retry(ALEPH),
        "a resumed run offered the retained session to the new incarnation"
    );

    let mut reservations = Reservations::new();
    let worktrees = FixedVerify::passing();
    let mut hooks = HarnessTopologyHooks::new(Arc::new(Mutex::new(HookHarness::new())));
    let error = retry(
        &fold,
        &mut reservations,
        &worktrees,
        hooks.effects(),
        &retry_request(ALEPH, 0),
    )
    .expect_err("a resumed run may not retry a session it did not retain");
    assert!(
        format!("{error}").contains("retained by incarnation 0")
            && format!("{error}").contains("resumed 1 time(s)"),
        "{error}"
    );
    assert!(
        worktrees.asked().is_empty(),
        "the refusal came after the worktree was already verified"
    );
    assert!(
        reservations.is_empty() && reservations.balances(),
        "the refusal left a provisional reservation held"
    );
}

#[test]
fn retry_refused_with_stale_incarnation() {
    let mut fold = started();
    apply(&mut fold, &resume_event());
    let session = retained_generation(&mut fold, ALEPH, 0);
    assert!(
        matches!(
            fold.task(ALEPH).and_then(|task| task.generations.first()),
            Some(held)
                if held.class == GenerationClass::RetainedIdle {
                    session: session.clone(),
                    incarnation: Epoch(1),
                }
        ),
        "the settlement wired `retained_incarnation` from something other than the epoch"
    );

    let stale = ev(TopologyEventBody::AttemptStarted {
        data: AttemptStarted4 {
            key: ALEPH,
            generation: GenerationId(0),
            attempt: AttemptNumber(2),
            rung: 0,
            binding: binding(&fold, ALEPH, 0),
            pool: None,
            resume_session: Some(SessionId("sess-from-a-dead-incarnation".to_owned())),
            materialization_observed: None,
        },
    });
    let error = fold
        .plan_transition(&stale)
        .expect_err("the fold refuses a stale-incarnation retry");
    assert!(format!("{error}").contains("retained"), "{error}");

    let mut other = started();
    in_flight(&mut other, BET, 0);
    let forged = ev(TopologyEventBody::AttemptFinished {
        data: Box::new(AttemptFinished4 {
            key: BET,
            generation: GenerationId(0),
            attempt: AttemptNumber(1),
            record: Box::new(record(1, Some(0.1))),
            settlement: AttemptSettlement::Retained {
                retained_session: SessionId("sess-bet".to_owned()),
                retained_incarnation: Epoch(9),
            },
        }),
    });
    let error = other
        .plan_transition(&forged)
        .expect_err("a settlement cannot retain for an epoch this run is not in");
    assert!(format!("{error}").contains("resumed 0 time(s)"), "{error}");
}

#[test]
fn retained_worktree_with_residue_closed_not_retried() {
    for element in [
        crate::topology::effects::ResidueElement::IndexLock,
        crate::topology::effects::ResidueElement::CherryPickHead,
        crate::topology::effects::ResidueElement::SequencerState,
        crate::topology::effects::ResidueElement::RegisteredUnpopulatedWorktree,
    ] {
        let mut fold = started();
        retained_generation(&mut fold, ALEPH, 0);
        let mut reservations = Reservations::new();
        let worktrees = FixedVerify::failing(VerifyFailure::Residue(element));
        let mut hooks = HarnessTopologyHooks::new(Arc::new(Mutex::new(HookHarness::new())));

        let outcome = retry(
            &fold,
            &mut reservations,
            &worktrees,
            hooks.effects(),
            &retry_request(ALEPH, 0),
        )
        .expect("residue is a decision, not an error");

        let RetryOutcome::Close { closed, failure } = outcome else {
            panic!("{element:?}: administrative residue must not be retried into");
        };
        assert_eq!(failure, VerifyFailure::Residue(element));
        assert_eq!(closed.reason, GenerationCloseReason::WorktreeMissing);
        assert!(reservations.balances());

        apply(
            &mut fold,
            &ev(TopologyEventBody::GenerationClosed { data: closed }),
        );
        assert!(!fold.ready_retry(ALEPH));
    }
}

#[test]
fn only_a_retained_generation_is_retried_in_place() {
    let mut fold = started();
    in_flight(&mut fold, ALEPH, 0);
    let mut reservations = Reservations::new();
    let worktrees = FixedVerify::passing();
    let mut hooks = HarnessTopologyHooks::new(Arc::new(Mutex::new(HookHarness::new())));
    let error = retry(
        &fold,
        &mut reservations,
        &worktrees,
        hooks.effects(),
        &retry_request(ALEPH, 0),
    )
    .expect_err("an in-flight generation is not retried");
    assert!(format!("{error}").contains("in flight"), "{error}");
    assert!(worktrees.asked().is_empty());
    assert!(reservations.balances());
}
