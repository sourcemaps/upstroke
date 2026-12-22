use super::*;

pub(super) fn run_the_pipeline_entitlement_is_what_the_fold_derives_it_to_be() {
    let base = sha("base");
    let mut fold = started();
    let run = |fold: &TopologyFold| fold.state().expect("started").pipeline_held();
    assert_eq!(run(&fold), 0);

    apply(&mut fold, &dispatch(ZETA, 0, &base));
    assert_eq!(run(&fold), 1, "open with no attempt holds one");
    let start = attempt_started(&fold, ZETA, 0, 1, 0);
    apply(&mut fold, &start);
    assert_eq!(run(&fold), 1, "in flight holds the same one");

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
    assert_eq!(run(&retained), 0, "a retained generation holds none");

    assert_eq!(run(&fold), 1, "promoting still holds it");
    apply(&mut fold, &candidate_prepared(ZETA, 0, &base));
    assert_eq!(run(&fold), 1);
    apply(&mut fold, &candidate_created(ZETA, 0));
    assert_eq!(
        run(&fold),
        0,
        "promotion releases it and a queued candidate holds none"
    );

    apply(&mut fold, &fast_publication(ZETA, 0, 0, &base, vec![ZETA]));
    assert_eq!(run(&fold), 1, "an unresolved transaction holds one");
    apply(&mut fold, &merged(ZETA, 0, 0, vec![ZETA]));
    assert_eq!(run(&fold), 0, "and the terminal releases it");
}

pub(super) fn run_a_run_reaches_complete_only_when_every_task_has_settled() {
    let mut fold = started();
    assert_eq!(fold.derived_outcome(), DerivedOutcome::NotEnding);
    merge_task(&mut fold, ALPHA, 0, 0);
    assert_eq!(fold.derived_outcome(), DerivedOutcome::NotEnding);
    merge_task(&mut fold, ZETA, 0, 1);
    assert_eq!(fold.derived_outcome(), DerivedOutcome::NotEnding);
    merge_task(&mut fold, MID, 0, 2);
    assert_eq!(
        fold.derived_outcome(),
        DerivedOutcome::Ending(RunOutcome::Complete)
    );
    assert!(fold.queue().expect("started").is_empty());
    assert!(!fold.leases().expect("started").any_candidate_or_lineage());
    apply(&mut fold, &run_finished(RunOutcome::Complete, None));
    assert_eq!(fold.finished(), Some(&RunOutcome::Complete));
}

pub(super) fn run_halt_and_budget_outrank_every_structural_source_that_can_coexist_with_them() {
    let base = sha("base");

    let ready_state = || started();
    assert_eq!(ready_state().derived_outcome(), DerivedOutcome::NotEnding);

    let integration_state = || {
        let mut fold = two_queued();
        let mut run = fold.run.take().expect("started");
        run.tasks[ALPHA.index()].state = TaskState::Failed;
        fold.run = Some(run);
        fold
    };
    let staged = integration_state();
    assert_eq!(staged.derived_outcome(), DerivedOutcome::NotEnding);
    assert!(
        !staged.queue().expect("started").is_empty(),
        "the integration source has to be a queued candidate"
    );

    for (label, build) in [
        (
            "a dispatchable task",
            &ready_state as &dyn Fn() -> TopologyFold,
        ),
        ("an eligible integration", &integration_state),
    ] {
        let mut halted = build();
        let mut run = halted.run.take().expect("started");
        let epoch = run.epoch;
        run.halted_at = Some(ALPHA);
        run.halted_epoch = Some(epoch);
        halted.run = Some(run);
        assert_eq!(
            halted.derived_outcome(),
            DerivedOutcome::Ending(RunOutcome::Halted),
            "{label} outranked a halting settlement"
        );

        let mut stopped = build();
        let mut run = stopped.run.take().expect("started");
        let epoch = run.epoch;
        run.budget_stop = Some(BudgetStop {
            epoch,
            budget: BudgetKind::Run,
        });
        stopped.run = Some(run);
        assert_eq!(
            stopped.derived_outcome(),
            DerivedOutcome::Ending(RunOutcome::BudgetExceeded),
            "{label} outranked the epoch's budget stop"
        );
    }

    let mut retained = started();
    apply(&mut retained, &dispatch(ZETA, 0, &base));
    let start = attempt_started(&retained, ZETA, 0, 1, 0);
    apply(&mut retained, &start);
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
    assert_eq!(retained.task_state(ZETA), Some(TaskState::Pending));
    assert!(matches!(
        retained
            .task(ZETA)
            .expect("zeta")
            .open()
            .map(|generation| &generation.class),
        Some(GenerationClass::RetainedIdle { .. })
    ));
    let mut run = retained.run.take().expect("started");
    let epoch = run.epoch;
    run.halted_at = Some(ALPHA);
    run.halted_epoch = Some(epoch);
    retained.run = Some(run);
    assert_eq!(
        retained.derived_outcome(),
        DerivedOutcome::NotEnding,
        "an open generation is not common, and not-common outranks the halt"
    );
}

pub(super) fn run_complete_refuses_each_residue_it_leaves_behind_one_at_a_time() {
    let terminal = || {
        let mut fold = started();
        let mut run = fold.run.take().expect("started");
        for task in &mut run.tasks {
            task.state = TaskState::Merged;
        }
        fold.run = Some(run);
        fold
    };
    assert_eq!(
        terminal().derived_outcome(),
        DerivedOutcome::Ending(RunOutcome::Complete),
        "the fixture has to be Complete before a residue is added, or nothing is isolated"
    );

    let residues: [(&str, AddResidue); 3] = [
        ("a queue position", |run| {
            run.queue.push(QueueEntry {
                candidate: candidate_of(MID, 0),
                paths: region(MID),
                lineage_root: None,
                verification_deferred: false,
                defers: 0,
                sequence: None,
            });
        }),
        ("a candidate lease", |run| {
            run.leases.grant(
                LeaseOwner::Candidate {
                    key: MID,
                    generation: GenerationId(0),
                },
                region(MID),
            );
        }),
        ("a lineage lease", |run| {
            run.leases
                .grant(LeaseOwner::Lineage { root: ALPHA }, region(ALPHA));
        }),
    ];
    for (label, add) in residues {
        let mut fold = terminal();
        let mut run = fold.run.take().expect("started");
        add(&mut run);
        fold.run = Some(run);
        assert_ne!(
            fold.derived_outcome(),
            DerivedOutcome::Ending(RunOutcome::Complete),
            "a run that still holds {label} was Complete"
        );
        assert!(
            matches!(
                refuse(&fold, &run_finished(RunOutcome::Complete, None)),
                FoldError::OutcomeMismatch { .. }
            ),
            "a run that still holds {label} said it was Complete"
        );
    }

    let mut generation_only = terminal();
    let mut run = generation_only.run.take().expect("started");
    run.leases.grant(
        LeaseOwner::Generation {
            key: MID,
            generation: GenerationId(0),
        },
        region(MID),
    );
    generation_only.run = Some(run);
    assert_eq!(
        generation_only.derived_outcome(),
        DerivedOutcome::Ending(RunOutcome::Complete)
    );
}

pub(super) fn run_backoff_is_what_is_waiting_now_and_not_what_once_waited() {
    let head = sha("head");
    let proposal = sha("proposal");
    let mut fold = two_queued();
    apply(
        &mut fold,
        &verification_started(MID, 0, 0, &head, &proposal),
    );
    apply(
        &mut fold,
        &unavailable_event(0, outage(), UnavailableOutcome::Deferred { defers: 1 }),
    );
    assert_eq!(fold.derived_outcome(), DerivedOutcome::NotEnding);
    apply(
        &mut fold,
        &ev(TopologyEventBody::DeferWaitElapsed {
            data: DeferWaitElapsed4 {
                waited_ms: 30_000,
                round: 1,
            },
        }),
    );

    let entry = &fold.queue().expect("started").entries()[0];
    assert!(!entry.verification_deferred, "the wake cleared the flag");
    assert_eq!(entry.defers, 1, "and kept the count it is measured against");

    let woken = fold.clone();
    let mut run = fold.run.take().expect("started");
    run.queue = CandidateQueue::new();
    run.leases = LeaseTable::new();
    for task in &mut run.tasks {
        task.state = TaskState::Merged;
    }
    let carried = QueueEntry {
        candidate: candidate_of(MID, 0),
        paths: region(MID),
        lineage_root: None,
        verification_deferred: false,
        defers: 1,
        sequence: None,
    };
    fold.run = Some(run);
    assert_eq!(
        fold.derived_outcome(),
        DerivedOutcome::Ending(RunOutcome::Complete)
    );
    let mut with_entry = fold.clone();
    let mut run = with_entry.run.take().expect("started");
    run.queue.push(carried);
    with_entry.run = Some(run);
    assert_eq!(with_entry.derived_outcome(), DerivedOutcome::NotEnding);
    assert!(
        !with_entry.queue().expect("started").entries()[0].verification_deferred,
        "the entry that blocks Complete is queued, not backing off"
    );

    let mut parked = woken;
    apply(
        &mut parked,
        &verification_started(MID, 0, 1, &head, &proposal),
    );
    apply(
        &mut parked,
        &unavailable_event(
            1,
            outage(),
            UnavailableOutcome::Parked {
                question: question("q-outage-Ünicode", MID),
            },
        ),
    );
    let mut run = parked.run.take().expect("started");
    run.tasks[ALPHA.index()].state = TaskState::Failed;
    run.queue.remove(ZETA, GenerationId(0));
    run.leases.release(LeaseOwner::Candidate {
        key: ZETA,
        generation: GenerationId(0),
    });
    parked.run = Some(run);

    let entry = &parked.queue().expect("started").entries()[0];
    assert_eq!(entry.candidate.key, MID);
    assert_eq!(entry.defers, 1, "the history the mutation would read");
    assert!(
        !entry.verification_deferred,
        "and the flag, which is what backoff_pending is about"
    );
    assert_eq!(parked.task_state(MID), Some(TaskState::AwaitingInput));
    assert_eq!(
        parked.derived_outcome(),
        DerivedOutcome::Ending(RunOutcome::Parked),
        "a candidate that has deferred before and is now parked is parked, not backing off"
    );
    accepts(&parked, &run_finished(RunOutcome::Parked, None));
}

pub(super) fn run_a_failure_blocks_the_whole_dependency_closure_and_not_only_its_neighbours() {
    let base = sha("base");
    let started_event = chain_run_started_event();
    let mut live = TopologyFold::new(chain_inputs());
    apply(&mut live, &started_event);
    let mut trace = vec![started_event];
    let push = |live: &mut TopologyFold, trace: &mut Vec<TopologyEvent>, event: TopologyEvent| {
        apply(live, &event);
        trace.push(event);
    };

    let registry = live.registry().expect("started");
    assert_eq!(registry.get(AAY).expect("aay").deps, vec![BEE]);
    assert_eq!(registry.get(BEE).expect("bee").deps, vec![CEE]);
    assert!(registry.get(CEE).expect("cee").deps.is_empty());
    assert!(
        !registry.get(AAY).expect("aay").deps.contains(&CEE),
        "the first task must not depend on the failure directly, or this proves nothing"
    );

    let cee_dispatch = dispatch_in(&live, CEE, 0, &base);
    push(&mut live, &mut trace, cee_dispatch);
    let start = attempt_started(&live, CEE, 0, 1, 0);
    push(&mut live, &mut trace, start);
    assert_eq!(live.derived_outcome(), DerivedOutcome::NotEnding);
    push(
        &mut live,
        &mut trace,
        settle(
            CEE,
            0,
            1,
            AttemptSettlement::Closed {
                transition: SettlementTransition::Failed {
                    halts_run: false,
                    reason: "  the ladder ran out  ".to_owned(),
                },
                lease: LeaseDisposition::PredictedReleased,
            },
        ),
    );

    assert_eq!(live.task_state(CEE), Some(TaskState::Failed));
    assert_eq!(live.task_state(BEE), Some(TaskState::Pending));
    assert_eq!(live.task_state(AAY), Some(TaskState::Pending));
    assert!(live.queue().expect("started").is_empty());
    assert!(!live.leases().expect("started").any_candidate_or_lineage());
    assert!(live.open_questions().expect("started").is_empty());
    assert_eq!(live.halted_at(), None);
    assert_eq!(
        live.derived_outcome(),
        DerivedOutcome::Ending(RunOutcome::Complete),
        "a transitively blocked task is Blocked, and a run of Merged, Failed and Blocked \
             tasks is Complete"
    );

    push(
        &mut live,
        &mut trace,
        run_finished(RunOutcome::Complete, None),
    );
    assert_eq!(live.finished(), Some(&RunOutcome::Complete));

    let mut log = Vec::new();
    for event in &trace {
        log.extend_from_slice(serde_json::to_string(event).expect("serialize").as_bytes());
        log.push(b'\n');
    }
    let parsed = TopologyFold::parse_log(&log).expect("the log parses");
    assert_eq!(parsed, trace);
    let replayed =
        TopologyFold::replay(chain_inputs(), &parsed).expect("a blocked-closure log replays");
    assert_eq!(live.state(), replayed.state());
    assert_eq!(
        replayed.derived_outcome(),
        DerivedOutcome::Ending(RunOutcome::Complete)
    );

    let prefix = TopologyFold::replay(chain_inputs(), &trace[..1]).expect("the prefix replays");
    assert_eq!(prefix.task_state(CEE), Some(TaskState::Pending));
    assert_eq!(prefix.derived_outcome(), DerivedOutcome::NotEnding);
}
