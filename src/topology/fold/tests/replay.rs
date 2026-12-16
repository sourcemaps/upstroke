use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Blocker {
    Nothing,
    OpenNoAttempt,
    OpenGeneration,
    Promoting,
    RetainedIdle,
    Transaction,
    VerifyingTransaction,
}

const BLOCKERS: [Blocker; 7] = [
    Blocker::Nothing,
    Blocker::OpenNoAttempt,
    Blocker::OpenGeneration,
    Blocker::Promoting,
    Blocker::RetainedIdle,
    Blocker::Transaction,
    Blocker::VerifyingTransaction,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Budget {
    None,
    Older,
    Current,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Backoff {
    None,
    DeferredTask,
    DeferredCandidate,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shape {
    AllTerminal,
    BlockedByFailure,
    AdmissiblePending,
    Stuck,
}

impl Shape {
    fn admissible(self) -> bool {
        self == Self::AdmissiblePending
    }

    fn complete(self) -> bool {
        matches!(self, Self::AllTerminal | Self::BlockedByFailure)
    }
}

fn expected_outcome(
    blocker: Blocker,
    halting: bool,
    budget: Budget,
    backoff: Backoff,
    questions: bool,
    shape: Shape,
) -> DerivedOutcome {
    if blocker != Blocker::Nothing {
        return DerivedOutcome::NotEnding;
    }
    if halting {
        return DerivedOutcome::Ending(RunOutcome::Halted);
    }
    if budget == Budget::Current {
        return DerivedOutcome::Ending(RunOutcome::BudgetExceeded);
    }
    if shape.admissible() || backoff != Backoff::None {
        return DerivedOutcome::NotEnding;
    }
    if questions {
        return DerivedOutcome::Ending(RunOutcome::Parked);
    }
    if shape.complete() {
        return DerivedOutcome::Ending(RunOutcome::Complete);
    }
    DerivedOutcome::FoldError
}

fn grid_state(
    blocker: Blocker,
    halting: bool,
    budget: Budget,
    backoff: Backoff,
    questions: bool,
    shape: Shape,
) -> TopologyFold {
    let mut fold = started();
    fold.run = Some({
        let mut run = fold.run.take().expect("started");
        run.epoch = Epoch(1);
        match shape {
            Shape::AllTerminal => {
                for task in &mut run.tasks {
                    task.state = TaskState::Merged;
                }
            }
            Shape::BlockedByFailure => {
                run.tasks[ALPHA.index()].state = TaskState::Failed;
                run.tasks[ZETA.index()].state = TaskState::Pending;
                run.tasks[MID.index()].state = TaskState::Pending;
            }
            Shape::AdmissiblePending => {
                run.tasks[ALPHA.index()].state = TaskState::Merged;
                run.tasks[ZETA.index()].state = TaskState::Pending;
                run.tasks[MID.index()].state = TaskState::Merged;
            }
            Shape::Stuck => {
                run.tasks[ALPHA.index()].state = TaskState::Merged;
                run.tasks[ZETA.index()].state = TaskState::AwaitingRepair;
                run.tasks[MID.index()].state = TaskState::Merged;
            }
        }
        let open = |class: GenerationClass| GenerationFold {
            id: GenerationId(0),
            class,
            base_sha: sha("base"),
            lease: GenerationLease::Own,
            attempts: 1,
            candidate: None,
        };
        let generations = &mut run.tasks[MID.index()].generations;
        match blocker {
            Blocker::Nothing => {}
            Blocker::OpenNoAttempt => generations.push(open(GenerationClass::OpenNoAttempt)),
            Blocker::OpenGeneration => generations.push(open(GenerationClass::InFlight {
                attempt: AttemptNumber(1),
            })),
            Blocker::Promoting => generations.push(open(GenerationClass::Promoting)),
            Blocker::RetainedIdle => {
                let incarnation = run.epoch;
                run.tasks[MID.index()]
                    .generations
                    .push(open(GenerationClass::RetainedIdle {
                        session: SessionId("sess-ÜNI-0042".to_owned()),
                        incarnation,
                    }));
            }
            Blocker::Transaction => {
                run.transaction = Some(Transaction {
                    sequence: SequenceId(0),
                    candidate: candidate_of(MID, 0),
                    class: TransactionClass::Prepared {
                        expected_head: sha("base"),
                        proposed_sha: sha("commit-2-0"),
                        satisfies: vec![MID],
                        disposition: PreparedDisposition::Fast,
                        prepared_ref: None,
                    },
                });
            }
            Blocker::VerifyingTransaction => {
                run.transaction = Some(Transaction {
                    sequence: SequenceId(0),
                    candidate: candidate_of(MID, 0),
                    class: TransactionClass::VerificationStarted {
                        basis: VerificationBasis::AlreadyPresent,
                        expected_head: sha("head"),
                        proposed_sha: sha("head"),
                    },
                });
            }
        }
        if halting {
            run.halted_at = Some(ALPHA);
            run.halted_epoch = Some(run.epoch);
        }
        run.budget_stop = match budget {
            Budget::None => None,
            Budget::Older => Some(BudgetStop {
                epoch: Epoch(run.epoch.0 - 1),
                budget: BudgetKind::Task,
            }),
            Budget::Current => Some(BudgetStop {
                epoch: run.epoch,
                budget: BudgetKind::Run,
            }),
        };
        match backoff {
            Backoff::None => {}
            Backoff::DeferredTask => run.set_state(MID, TaskState::Deferred),
            Backoff::DeferredCandidate => run.queue.push(QueueEntry {
                candidate: candidate_of(MID, 0),
                paths: region(MID),
                lineage_root: None,
                verification_deferred: true,
                defers: 1,
                sequence: None,
            }),
        }
        if questions {
            run.open_question(
                &question("q-grid-Ünicode", MID),
                QuestionOrigin::Admission,
                None,
            );
        }
        run
    });
    fold
}

#[test]
fn the_derived_outcome_is_total_over_the_crossed_fold_state() {
    let mut cells = 0;
    let mut reached: BTreeSet<String> = BTreeSet::new();
    for blocker in BLOCKERS {
        for halting in [false, true] {
            for budget in [Budget::None, Budget::Older, Budget::Current] {
                for backoff in [
                    Backoff::None,
                    Backoff::DeferredTask,
                    Backoff::DeferredCandidate,
                ] {
                    for questions in [false, true] {
                        for shape in [
                            Shape::AllTerminal,
                            Shape::BlockedByFailure,
                            Shape::AdmissiblePending,
                            Shape::Stuck,
                        ] {
                            let fold =
                                grid_state(blocker, halting, budget, backoff, questions, shape);
                            let expected = expected_outcome(
                                blocker, halting, budget, backoff, questions, shape,
                            );
                            assert_eq!(
                                fold.derived_outcome(),
                                expected,
                                "blocker {blocker:?}, halting {halting}, budget {budget:?}, \
                                     backoff {backoff:?}, questions {questions}, shape {shape:?}"
                            );
                            reached.insert(format!("{expected:?}"));
                            cells += 1;
                        }
                    }
                }
            }
        }
    }
    assert_eq!(cells, 1008);
    assert_eq!(reached.len(), 6, "arms reached: {reached:?}");
}

#[test]
fn pending_backoff_blocks_parked_and_complete_and_never_blocks_halted_or_budget() {
    for blocker in BLOCKERS {
        for halting in [false, true] {
            for budget in [Budget::None, Budget::Current] {
                for questions in [false, true] {
                    for shape in [
                        Shape::AllTerminal,
                        Shape::BlockedByFailure,
                        Shape::AdmissiblePending,
                        Shape::Stuck,
                    ] {
                        let without =
                            grid_state(blocker, halting, budget, Backoff::None, questions, shape)
                                .derived_outcome();
                        for backoff in [Backoff::DeferredTask, Backoff::DeferredCandidate] {
                            let with =
                                grid_state(blocker, halting, budget, backoff, questions, shape)
                                    .derived_outcome();
                            let expected = match &without {
                                DerivedOutcome::Ending(RunOutcome::Parked)
                                | DerivedOutcome::Ending(RunOutcome::Complete)
                                | DerivedOutcome::FoldError => DerivedOutcome::NotEnding,
                                other => other.clone(),
                            };
                            assert_eq!(
                                with, expected,
                                "{backoff:?} against {without:?} (blocker {blocker:?}, \
                                     halting {halting}, budget {budget:?}, questions {questions}, \
                                     shape {shape:?})"
                            );
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn a_run_ends_at_the_outcome_its_state_implies_or_not_at_all() {
    let outcomes = [
        RunOutcome::Complete,
        RunOutcome::Parked,
        RunOutcome::Halted,
        RunOutcome::BudgetExceeded,
    ];

    let complete = grid_state(
        Blocker::Nothing,
        false,
        Budget::None,
        Backoff::None,
        false,
        Shape::AllTerminal,
    );
    assert_accepts_exactly(&complete, &outcomes, RunOutcome::Complete, None);

    let parked = grid_state(
        Blocker::Nothing,
        false,
        Budget::None,
        Backoff::None,
        true,
        Shape::AllTerminal,
    );
    assert_accepts_exactly(&parked, &outcomes, RunOutcome::Parked, None);

    let halted = grid_state(
        Blocker::Nothing,
        true,
        Budget::Current,
        Backoff::DeferredTask,
        true,
        Shape::Stuck,
    );
    assert_accepts_exactly(&halted, &outcomes, RunOutcome::Halted, Some(ALPHA));

    let budget = grid_state(
        Blocker::Nothing,
        false,
        Budget::Current,
        Backoff::DeferredCandidate,
        true,
        Shape::Stuck,
    );
    assert_accepts_exactly(&budget, &outcomes, RunOutcome::BudgetExceeded, None);

    let running = grid_state(
        Blocker::OpenGeneration,
        false,
        Budget::None,
        Backoff::None,
        false,
        Shape::AdmissiblePending,
    );
    for outcome in &outcomes {
        assert!(matches!(
            refuse(&running, &run_finished(outcome.clone(), None)),
            FoldError::OutcomeMismatch { .. }
        ));
    }

    assert!(matches!(
        refuse(&halted, &run_finished(RunOutcome::Halted, None)),
        FoldError::InconsistentRecord { .. }
    ));
    assert!(matches!(
        refuse(&halted, &run_finished(RunOutcome::Halted, Some(MID))),
        FoldError::InconsistentRecord { .. }
    ));
    assert!(matches!(
        refuse(&complete, &run_finished(RunOutcome::Complete, Some(ALPHA))),
        FoldError::InconsistentRecord { .. }
    ));
}

#[test]
fn a_finished_run_is_continued_only_by_the_resume_its_outcome_allows() {
    let base = sha("base");
    for (outcome, resumable) in [
        (RunOutcome::Complete, false),
        (RunOutcome::Halted, false),
        (RunOutcome::Parked, true),
        (RunOutcome::BudgetExceeded, true),
    ] {
        let (mut fold, halted_at) = match outcome {
            RunOutcome::Complete => (
                grid_state(
                    Blocker::Nothing,
                    false,
                    Budget::None,
                    Backoff::None,
                    false,
                    Shape::AllTerminal,
                ),
                None,
            ),
            RunOutcome::Parked => (
                grid_state(
                    Blocker::Nothing,
                    false,
                    Budget::None,
                    Backoff::None,
                    true,
                    Shape::AllTerminal,
                ),
                None,
            ),
            RunOutcome::Halted => (
                grid_state(
                    Blocker::Nothing,
                    true,
                    Budget::None,
                    Backoff::None,
                    false,
                    Shape::AllTerminal,
                ),
                Some(ALPHA),
            ),
            RunOutcome::BudgetExceeded => (
                grid_state(
                    Blocker::Nothing,
                    false,
                    Budget::Current,
                    Backoff::None,
                    false,
                    Shape::AllTerminal,
                ),
                None,
            ),
        };
        apply(&mut fold, &run_finished(outcome.clone(), halted_at));
        assert_eq!(fold.finished(), Some(&outcome));

        let continuation = dispatch(ZETA, 0, &base);
        assert!(
            matches!(
                refuse(&fold, &continuation),
                FoldError::RunIsOver {
                    kind: "task_dispatched",
                    ..
                }
            ),
            "a {outcome:?} run continued with ordinary work"
        );
        let resumption = resume(container_runner());
        if resumable {
            accepts(&fold, &resumption);
            apply(&mut fold, &resumption);
            assert_eq!(
                fold.finished(),
                None,
                "a resume reopens the run it continues"
            );
            assert!(
                !matches!(
                    fold.plan_transition(&continuation),
                    Err(FoldError::RunIsOver { .. })
                ),
                "a resumed run still refuses ordinary work as a finished one"
            );
        } else {
            assert!(
                matches!(refuse(&fold, &resumption), FoldError::RunIsOver { .. }),
                "a {outcome:?} run was resumed"
            );
        }
    }
}

#[test]
fn an_attributed_design_defect_folds_to_no_derived_state() {
    let mut fold = started();
    merge_task(&mut fold, ALPHA, 0, 0);
    let before = fold.state().cloned();
    let attributed = [
        DesignDefect::discovered(
            QuestionId::from("q-design"),
            "  the contract is ambiguous  ".to_owned(),
            "  ask the designer  ".to_owned(),
        ),
        DesignDefect::convicted(
            QuestionId::from("q-design"),
            "  the contract is ambiguous  ".to_owned(),
            "  ask the designer  ".to_owned(),
            "design checklist item 2".to_owned(),
        )
        .expect("a cited conviction"),
    ];
    for data in attributed {
        let event = ev(TopologyEventBody::DesignDefect { data });
        let delta = fold
            .plan_transition(&event)
            .unwrap_or_else(|error| panic!("an attributed design_defect must apply: {error}"));
        assert!(
            matches!(delta.derived, Derived::None),
            "the fold derives nothing from the record, attributed or not"
        );
        fold.apply_delta(delta);
        assert_eq!(
            fold.state().cloned(),
            before,
            "the record changes no state, whatever it carries"
        );
    }
}

#[test]
fn a_poisoned_fold_refuses_every_transition() {
    let mut fold = started();
    merge_task(&mut fold, ALPHA, 0, 0);
    fold.poison();
    assert!(fold.is_poisoned());
    for event in every_kind() {
        assert_eq!(
            refuse(&fold, &event),
            FoldError::Poisoned,
            "`{}` was folded into a poisoned state",
            event.body.kind()
        );
    }
    let mut clean = started();
    merge_task(&mut clean, ALPHA, 0, 0);
    assert!(
        clean
            .plan_transition(&raised("q-park-Ünicode", ZETA))
            .is_ok(),
        "the same event applies to the same state when it is not poisoned"
    );
}

#[test]
fn a_committed_line_that_is_not_an_event_is_a_rewritten_log() {
    let first = serde_json::to_string(&run_started_event()).expect("serialize");
    let second = serde_json::to_string(&raised("q-park-Ünicode", ZETA)).expect("serialize");

    let whole = format!("{first}\n{second}\n");
    assert_eq!(
        TopologyFold::parse_log(whole.as_bytes())
            .expect("a whole log parses")
            .len(),
        2
    );

    let torn = format!("{first}\n{second}");
    let parsed = TopologyFold::parse_log(torn.as_bytes()).expect("a torn tail is not an error");
    assert_eq!(parsed.len(), 1, "an uncommitted line is not an event");

    for position in 0..3 {
        let mut lines = [first.clone(), second.clone(), second.clone()];
        lines[position] = "{\"event\":\"not_a_kind\"}".to_owned();
        let log = lines.join("\n") + "\n";
        let error = TopologyFold::parse_log(log.as_bytes())
            .expect_err("a committed invalid line is refused");
        let FoldError::RewrittenLog { line, .. } = error else {
            panic!("a rewritten log must be refused as one");
        };
        assert_eq!(line, position + 1, "the refusal names the line it refused");
    }

    let mut bytes = format!("{first}\n").into_bytes();
    bytes.extend_from_slice(&[0xff, 0xfe, b'\n']);
    assert!(matches!(
        TopologyFold::parse_log(&bytes),
        Err(FoldError::RewrittenLog { line: 2, .. })
    ));

    for (label, blank) in [
        ("empty", ""),
        ("spaces", "   "),
        ("tab", "\t"),
        ("unicode space", "\u{00a0}"),
    ] {
        for position in 0..3 {
            let mut lines = [first.clone(), second.clone(), second.clone()];
            lines[position] = blank.to_owned();
            let log = lines.join("\n") + "\n";
            let Err(error) = TopologyFold::parse_log(log.as_bytes()) else {
                panic!("a committed {label} line at {position} was skipped");
            };
            let FoldError::RewrittenLog { line, .. } = error else {
                panic!("a committed {label} line at {position} was not a rewritten log");
            };
            assert_eq!(
                line,
                position + 1,
                "the refusal names the {label} line it refused"
            );
        }
    }
}

fn long_trace() -> Vec<TopologyEvent> {
    let base = sha("base");
    let head = sha("head");
    let proposal = sha("proposal");
    let mut live = started();
    let mut trace = vec![run_started_event()];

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
    let resumed = ev(TopologyEventBody::AttemptStarted {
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
    push(&mut live, &mut trace, resumed);
    push(
        &mut live,
        &mut trace,
        candidate_prepared_at(ALPHA, 0, 2, &base),
    );
    push(&mut live, &mut trace, candidate_created(ALPHA, 0));
    push(
        &mut live,
        &mut trace,
        fast_publication(ALPHA, 0, 0, &base, vec![ALPHA]),
    );
    push(&mut live, &mut trace, merged(ALPHA, 0, 0, vec![ALPHA]));

    push(&mut live, &mut trace, dispatch(ZETA, 0, &base));
    let start = attempt_started(&live, ZETA, 0, 1, 0);
    push(&mut live, &mut trace, start);
    push(&mut live, &mut trace, candidate_prepared(ZETA, 0, &base));
    push(&mut live, &mut trace, candidate_created(ZETA, 0));
    push(
        &mut live,
        &mut trace,
        verification_started(ZETA, 0, 1, &head, &proposal),
    );
    push(
        &mut live,
        &mut trace,
        unavailable_event(1, outage(), UnavailableOutcome::Deferred { defers: 1 }),
    );
    push(
        &mut live,
        &mut trace,
        ev(TopologyEventBody::DeferWaitElapsed {
            data: DeferWaitElapsed4 {
                waited_ms: 30_000,
                round: 1,
            },
        }),
    );
    push(
        &mut live,
        &mut trace,
        verification_started(ZETA, 0, 2, &head, &proposal),
    );
    let mut repair = repair_spawn(TaskKey(3), ZETA, ZETA);
    repair.entry.deps = vec![ALPHA];
    repair.entry.display_deps = vec![TaskId::from("alpha")];
    push(
        &mut live,
        &mut trace,
        ev(TopologyEventBody::MergeRejected {
            data: Box::new(MergeRejected {
                sequence: SequenceId(2),
                candidate: candidate_of(ZETA, 0),
                rejecting_head: head.clone(),
                disposition: RejectionDisposition::CodeRejected {
                    verification: verification_record(Verdict::Rejected),
                },
                repair,
                lease_effect: RejectionLeaseEffect::CreatesLineage {
                    root: ZETA,
                    paths: region(MID),
                },
            }),
        }),
    );
    push(&mut live, &mut trace, budget_exceeded(0, Some(MID)));
    push(&mut live, &mut trace, resume(container_runner()));

    assert!(
        trace.len() >= 20,
        "the trace has to exercise more than a path"
    );
    trace
}

fn settled_trace() -> Vec<TopologyEvent> {
    let base = sha("base");
    let head = sha("head");
    let proposal = sha("proposal");
    let mut live = started();
    let mut trace = vec![run_started_event()];

    push(&mut live, &mut trace, dispatch(ZETA, 0, &base));
    let start = attempt_started(&live, ZETA, 0, 1, 0);
    push(&mut live, &mut trace, start);
    push(
        &mut live,
        &mut trace,
        ev(TopologyEventBody::AttemptInterrupted {
            data: AttemptInterrupted4 {
                key: ZETA,
                generation: GenerationId(0),
                attempt: AttemptNumber(1),
                lease: LeaseDisposition::PredictedReleased,
                detail: "  the coordinator died  ".to_owned(),
            },
        }),
    );
    push(&mut live, &mut trace, dispatch(ZETA, 1, &base));
    push(
        &mut live,
        &mut trace,
        ev(TopologyEventBody::GenerationClosed {
            data: GenerationClosed {
                key: ZETA,
                generation: GenerationId(1),
                reason: GenerationCloseReason::WorktreeMissing,
                lease: LeaseDisposition::PredictedReleased,
            },
        }),
    );

    push(&mut live, &mut trace, dispatch(ALPHA, 0, &base));
    let start = attempt_started(&live, ALPHA, 0, 1, 0);
    push(&mut live, &mut trace, start);
    push(&mut live, &mut trace, candidate_prepared(ALPHA, 0, &base));
    push(&mut live, &mut trace, candidate_created(ALPHA, 0));
    push(
        &mut live,
        &mut trace,
        fast_publication(ALPHA, 0, 0, &base, vec![ALPHA]),
    );
    push(&mut live, &mut trace, merged(ALPHA, 0, 0, vec![ALPHA]));
    push(
        &mut live,
        &mut trace,
        spawn_event(repair_spawn(TaskKey(3), ALPHA, ALPHA)),
    );

    push(&mut live, &mut trace, dispatch(ZETA, 2, &base));
    let start = attempt_started(&live, ZETA, 2, 1, 0);
    push(&mut live, &mut trace, start);
    push(&mut live, &mut trace, candidate_prepared(ZETA, 2, &base));
    push(&mut live, &mut trace, candidate_created(ZETA, 2));
    push(
        &mut live,
        &mut trace,
        verification_started(ZETA, 2, 1, &head, &proposal),
    );
    push(
        &mut live,
        &mut trace,
        ev(TopologyEventBody::MergeVerificationCharged {
            data: MergeVerificationCharged {
                sequence: SequenceId(1),
                reviews: vec![review_pass("integration", ReviewPassOutcome::Passed)],
            },
        }),
    );
    push(
        &mut live,
        &mut trace,
        ev(TopologyEventBody::MergeVerificationInterrupted {
            data: MergeVerificationInterrupted {
                sequence: SequenceId(1),
                detail: "  the coordinator died  ".to_owned(),
            },
        }),
    );

    push(&mut live, &mut trace, raised("q-park-Ünicode", MID));
    push(
        &mut live,
        &mut trace,
        answered(
            MID,
            "q-park-Ünicode",
            Answer4::Answered {
                option_index: 2,
                binding_override: None,
            },
        ),
    );
    trace
}

fn finished_trace() -> Vec<TopologyEvent> {
    let mut live = started();
    let mut trace = vec![run_started_event()];
    let base = sha("base");
    let spec = live
        .registry()
        .and_then(|registry| registry.get(MID))
        .map(|entry| entry.spec.clone())
        .expect("MID is registered");
    push(
        &mut live,
        &mut trace,
        ev(TopologyEventBody::PlanAmended {
            data: PlanAmended {
                amendment: AmendmentId("amend-mid-body".to_owned()),
                author: AmendmentAuthor::Human {
                    via: "  upstroke amend  ".to_owned(),
                },
                basis: "  MID's body named the wrong Ünicode module  ".to_owned(),
                ops: vec![AmendOp::EditSpec {
                    key: MID,
                    title: spec.title,
                    body: format!("{}\nAmended: the module is the Ünicode one.", spec.body),
                    acceptance: spec.acceptance,
                    path_hints: spec.path_hints,
                }],
            },
        }),
    );
    for (key, sequence) in [(ALPHA, 0), (ZETA, 1), (MID, 2)] {
        push(&mut live, &mut trace, dispatch(key, 0, &base));
        let start = attempt_started(&live, key, 0, 1, 0);
        push(&mut live, &mut trace, start);
        push(&mut live, &mut trace, candidate_prepared(key, 0, &base));
        push(&mut live, &mut trace, candidate_created(key, 0));
        push(
            &mut live,
            &mut trace,
            fast_publication(key, 0, sequence, &base, vec![key]),
        );
        push(&mut live, &mut trace, merged(key, 0, sequence, vec![key]));
    }
    push(
        &mut live,
        &mut trace,
        run_finished(RunOutcome::Complete, None),
    );
    trace
}

#[test]
fn live_and_replay_reach_the_same_state_over_a_long_trace() {
    for trace in [long_trace(), settled_trace(), finished_trace()] {
        let mut live = TopologyFold::new(inputs());
        for event in &trace {
            apply(&mut live, event);
        }
        let parsed = TopologyFold::parse_log(&wire(&trace)).expect("the log parses");
        assert_eq!(parsed, trace, "every event survives the round trip");
        let replayed = TopologyFold::replay(inputs(), &parsed).expect("the log replays");

        assert_eq!(
            live.state(),
            replayed.state(),
            "a live fold and a replay of what it appended have to be one state"
        );
        assert_eq!(live.derived_outcome(), replayed.derived_outcome());
    }
}

#[allow(clippy::too_many_lines)]
fn one_field_invalid(event: &TopologyEvent) -> Vec<(String, TopologyEvent)> {
    let mut out = Vec::new();
    let mut case = |label: &str, body: TopologyEventBody| {
        out.push((format!("{}/{label}", event.body.kind()), ev(body)));
    };
    match &event.body {
        TopologyEventBody::RunStarted { data } => {
            let mut moved = data.clone();
            moved.registry_digest = format!(
                "{}0",
                &data.registry_digest[..data.registry_digest.len() - 1]
            );
            case(
                "registry_digest",
                TopologyEventBody::RunStarted { data: moved },
            );
            let mut moved = data.clone();
            moved.normalized_plan_digest =
                "sha256:8888888888888888888888888888888888888888888888888888888888888888"
                    .to_owned();
            case(
                "normalized_plan_digest",
                TopologyEventBody::RunStarted { data: moved },
            );
        }
        TopologyEventBody::RunResumed { data } => {
            let mut moved = data.clone();
            if let Some(image) = moved.runner.image.as_mut() {
                image.reference = "ghcr.io/example/Another-Runner:2.1".to_owned();
            }
            case(
                "runner.image.reference",
                TopologyEventBody::RunResumed { data: moved },
            );
            let mut moved = data.clone();
            if let Some(volumes) = moved.runner.credential_volumes.as_mut() {
                volumes.insert("claude-code".to_owned(), "upstroke-creds-codex".to_owned());
            }
            case(
                "runner.credential_volumes",
                TopologyEventBody::RunResumed { data: moved },
            );
        }
        TopologyEventBody::TaskSpawned { data } => {
            let mut moved = data.clone();
            moved.spawn.key = TaskKey(moved.spawn.key.0 + 1);
            moved.spawn.entry.key = moved.spawn.key;
            case("key", TopologyEventBody::TaskSpawned { data: moved });
            let mut moved = data.clone();
            moved
                .spawn
                .entry
                .allowed_agents
                .push("an-unprobed-agent".to_owned());
            case(
                "allowed_agents",
                TopologyEventBody::TaskSpawned { data: moved },
            );
        }
        TopologyEventBody::TaskDispatched { data } => {
            let mut moved = data.clone();
            moved.generation = GenerationId(moved.generation.0 + 1);
            case(
                "generation",
                TopologyEventBody::TaskDispatched { data: moved },
            );
            let mut moved = data.clone();
            if let LeaseGrant::Predicted { paths } = &mut moved.lease {
                *paths = PathSet::Prefixes {
                    paths: vec![GitPath::from("src/somewhere-nobody-predicted")],
                };
                case(
                    "lease.paths",
                    TopologyEventBody::TaskDispatched { data: moved },
                );
            }
        }
        TopologyEventBody::AttemptStarted { data } => {
            let mut moved = data.clone();
            moved.attempt = AttemptNumber(moved.attempt.0 + 1);
            case("attempt", TopologyEventBody::AttemptStarted { data: moved });
            let mut moved = data.clone();
            moved.binding.agent = "an-agent-nobody-froze".to_owned();
            case(
                "binding.agent",
                TopologyEventBody::AttemptStarted { data: moved },
            );
        }
        TopologyEventBody::AttemptFinished { data } => {
            let mut moved = data.clone();
            moved.attempt = AttemptNumber(moved.attempt.0 + 1);
            case(
                "attempt",
                TopologyEventBody::AttemptFinished { data: moved },
            );
            let mut moved = data.clone();
            if let AttemptSettlement::Closed { lease, .. } = &mut moved.settlement {
                *lease = LeaseDisposition::LineageHeld;
                case(
                    "settlement.lease",
                    TopologyEventBody::AttemptFinished { data: moved },
                );
            }
            let mut moved = data.clone();
            if matches!(moved.settlement, AttemptSettlement::Retained { .. }) {
                moved.record.attempt = moved.record.attempt.saturating_add(1);
                case(
                    "record.attempt",
                    TopologyEventBody::AttemptFinished { data: moved },
                );
            }
            let mut moved = data.clone();
            if matches!(moved.settlement, AttemptSettlement::Retained { .. }) {
                moved.record.session_id = Some("sess-somebody-elses".to_owned());
                case(
                    "record.session_id",
                    TopologyEventBody::AttemptFinished { data: moved },
                );
            }
            let mut moved = data.clone();
            if matches!(moved.settlement, AttemptSettlement::Retained { .. }) {
                moved.record.failure = None;
                moved.record.reviews = vec![review_pass("review", ReviewPassOutcome::Passed)];
                case(
                    "record.claims-success",
                    TopologyEventBody::AttemptFinished { data: moved },
                );
            }
        }
        TopologyEventBody::AttemptInterrupted { data } => {
            let mut moved = data.clone();
            moved.generation = GenerationId(moved.generation.0 + 1);
            case(
                "generation",
                TopologyEventBody::AttemptInterrupted { data: moved },
            );
            let mut moved = data.clone();
            moved.lease = LeaseDisposition::PredictedRetained;
            case(
                "lease",
                TopologyEventBody::AttemptInterrupted { data: moved },
            );
        }
        TopologyEventBody::GenerationClosed { data } => {
            let mut moved = data.clone();
            moved.generation = GenerationId(moved.generation.0 + 1);
            case(
                "generation",
                TopologyEventBody::GenerationClosed { data: moved },
            );
        }
        TopologyEventBody::DeferWaitElapsed { .. } => {}
        TopologyEventBody::CandidatePrepared { data } => {
            let mut moved = data.clone();
            moved.attempt = Box::new(attempt_record(moved.attempt.attempt + 1));
            case(
                "attempt",
                TopologyEventBody::CandidatePrepared { data: moved },
            );
            let mut moved = data.clone();
            moved.parent_sha = sha("somewhere-else");
            case(
                "parent_sha",
                TopologyEventBody::CandidatePrepared { data: moved },
            );
            let mut moved = data.clone();
            moved.attempt.reviews.clear();
            case(
                "attempt.reviews",
                TopologyEventBody::CandidatePrepared { data: moved },
            );
        }
        TopologyEventBody::TaskCandidateCreated { data } => {
            let mut moved = data.clone();
            moved.candidate.commit_sha = sha("a-commit-nobody-prepared");
            case(
                "candidate.commit_sha",
                TopologyEventBody::TaskCandidateCreated { data: moved },
            );
        }
        TopologyEventBody::MergeVerificationStarted { data } => {
            let mut moved = data.clone();
            moved.sequence = SequenceId(moved.sequence.0 + 1);
            case(
                "sequence",
                TopologyEventBody::MergeVerificationStarted { data: moved },
            );
            let mut moved = data.clone();
            moved.candidate.commit_sha = sha("a-commit-nobody-prepared");
            case(
                "candidate.commit_sha",
                TopologyEventBody::MergeVerificationStarted { data: moved },
            );
        }
        TopologyEventBody::MergeVerificationUnavailable { data } => {
            let mut moved = data.clone();
            if let UnavailableOutcome::Deferred { defers } = &mut moved.outcome {
                *defers += 1;
                case(
                    "outcome.defers",
                    TopologyEventBody::MergeVerificationUnavailable { data: moved },
                );
            }
            let mut moved = data.clone();
            moved.sequence = SequenceId(moved.sequence.0 + 1);
            case(
                "sequence",
                TopologyEventBody::MergeVerificationUnavailable { data: moved },
            );
        }
        TopologyEventBody::MergeVerificationInterrupted { data } => {
            let mut moved = data.clone();
            moved.sequence = SequenceId(moved.sequence.0 + 1);
            case(
                "sequence",
                TopologyEventBody::MergeVerificationInterrupted { data: moved },
            );
        }
        TopologyEventBody::MergePrepared { data } => {
            let mut moved = data.clone();
            moved.expected_head = sha("a-head-nobody-read");
            case(
                "expected_head",
                TopologyEventBody::MergePrepared { data: moved },
            );
            let mut moved = data.clone();
            moved.candidate_ref = git_ref("candidates/decoy");
            case(
                "candidate_ref",
                TopologyEventBody::MergePrepared { data: moved },
            );
        }
        TopologyEventBody::MergeRejected { data } => {
            let mut moved = data.clone();
            moved.sequence = SequenceId(moved.sequence.0 + 1);
            case("sequence", TopologyEventBody::MergeRejected { data: moved });
            let mut moved = data.clone();
            moved.candidate.commit_sha = sha("a-commit-nobody-prepared");
            case(
                "candidate.commit_sha",
                TopologyEventBody::MergeRejected { data: moved },
            );
        }
        TopologyEventBody::TaskMerged { data } => {
            let mut moved = data.clone();
            moved.merged_sha = sha("a-sha-nobody-authorized");
            case("merged_sha", TopologyEventBody::TaskMerged { data: moved });
            let mut moved = data.clone();
            moved.sequence = SequenceId(moved.sequence.0 + 1);
            case("sequence", TopologyEventBody::TaskMerged { data: moved });
        }
        TopologyEventBody::QuestionRaised { data } => {
            let mut moved = data.clone();
            moved.question.key = TaskKey(9);
            case(
                "question.key",
                TopologyEventBody::QuestionRaised { data: moved },
            );
            let mut moved = data.clone();
            moved.question.options.clear();
            case(
                "question.options",
                TopologyEventBody::QuestionRaised { data: moved },
            );
        }
        TopologyEventBody::QuestionAnswered { data } => {
            let mut moved = data.clone();
            moved.question = QuestionId::from("q-this-log-never-asked");
            if let Answer4::Answered {
                binding_override, ..
            } = &mut moved.answer
            {
                if let Some(binding) = binding_override.as_mut() {
                    binding.question = QuestionId::from("q-this-log-never-asked");
                }
            }
            case(
                "question",
                TopologyEventBody::QuestionAnswered { data: moved },
            );
        }
        TopologyEventBody::BudgetExceeded { data } => {
            let mut moved = data.clone();
            moved.epoch = Epoch(moved.epoch.0 + 1);
            case("epoch", TopologyEventBody::BudgetExceeded { data: moved });
        }
        TopologyEventBody::RunFinished { data } => {
            let mut moved = data.clone();
            moved.outcome = match moved.outcome {
                RunOutcome::Complete => RunOutcome::Halted,
                _ => RunOutcome::Complete,
            };
            case("outcome", TopologyEventBody::RunFinished { data: moved });
        }
        TopologyEventBody::MergeVerificationCharged { data } => {
            let mut moved = data.clone();
            moved.sequence = SequenceId(moved.sequence.0 + 1);
            case(
                "sequence",
                TopologyEventBody::MergeVerificationCharged { data: moved },
            );
            let mut moved = data.clone();
            moved.reviews.clear();
            case(
                "reviews",
                TopologyEventBody::MergeVerificationCharged { data: moved },
            );
        }
        TopologyEventBody::PlanAmended { data } => {
            let mut moved = data.clone();
            moved.amendment = AmendmentId(String::new());
            case("amendment", TopologyEventBody::PlanAmended { data: moved });
            let mut moved = data.clone();
            moved.ops.clear();
            case("ops", TopologyEventBody::PlanAmended { data: moved });
            let mut moved = data.clone();
            for op in &mut moved.ops {
                let AmendOp::EditSpec { key, .. } = op;
                *key = TaskKey(9);
            }
            case("ops.key", TopologyEventBody::PlanAmended { data: moved });
        }
        TopologyEventBody::CapacitySnapshot { .. }
        | TopologyEventBody::PoolExhausted { .. }
        | TopologyEventBody::DesignDefect { .. } => {}
    }
    out
}

#[test]
fn every_guarded_event_is_refused_the_same_way_live_and_on_a_hostile_replay() {
    let mut covered: BTreeSet<&'static str> = BTreeSet::new();
    let mut cases = 0_u32;
    for trace in [long_trace(), settled_trace(), finished_trace()] {
        for index in 0..trace.len() {
            let kind = trace[index].body.kind();
            let variants = one_field_invalid(&trace[index]);
            if variants.is_empty() {
                continue;
            }
            let prefix = TopologyFold::replay(inputs(), &trace[..index])
                .unwrap_or_else(|error| panic!("the prefix before {kind} replays: {error}"));
            for (label, invalid) in variants {
                let live_error = prefix
                    .plan_transition(&invalid)
                    .err()
                    .unwrap_or_else(|| panic!("{label} is not an invalid transition"));

                let mut hostile = trace[..index].to_vec();
                hostile.push(invalid);
                hostile.extend_from_slice(&trace[index + 1..]);
                assert!(
                    hostile.len() == trace.len()
                        && hostile
                            .iter()
                            .zip(&trace)
                            .filter(|(written, original)| written != original)
                            .count()
                            == 1,
                    "{label}: the hostile log is not the trace with exactly one line replaced, \
                     so the perturbation is not a perturbation"
                );
                let parsed =
                    TopologyFold::parse_log(&wire(&hostile)).expect("the hostile log parses");
                let replay_error = TopologyFold::replay(inputs(), &parsed)
                    .err()
                    .unwrap_or_else(|| {
                        panic!("{label}: a hostile log replayed to a state instead of refusing")
                    });
                assert_eq!(
                    replay_error, live_error,
                    "{label}: replay and live disagree about the same event over the same \
                         prefix"
                );
            }
            covered.insert(kind);
            cases += 1;
        }
    }

    let unguarded: BTreeSet<&'static str> = [
        "defer_wait_elapsed",
        "capacity_snapshot",
        "pool_exhausted",
        "design_defect",
    ]
    .into_iter()
    .collect();
    let expected: BTreeSet<&'static str> = TOPOLOGY_EVENT_KINDS
        .iter()
        .copied()
        .filter(|kind| !unguarded.contains(kind))
        .collect();
    assert_eq!(
        covered, expected,
        "a guarded kind was never swept for a hostile replay"
    );
    assert!(cases > 20, "the sweep was not vacuous: {cases}");

    let mut live = started();
    let mut trace = vec![run_started_event()];
    push(&mut live, &mut trace, budget_exceeded(0, Some(ZETA)));
    let elapsed = ev(TopologyEventBody::DeferWaitElapsed {
        data: DeferWaitElapsed4 {
            waited_ms: 30_000,
            round: 1,
        },
    });
    let live_error = refuse(&live, &elapsed);
    let mut hostile = trace.clone();
    hostile.push(elapsed);
    hostile.push(resume(container_runner()));
    let parsed = TopologyFold::parse_log(&wire(&hostile)).expect("the hostile log parses");
    assert_eq!(
        TopologyFold::replay(inputs(), &parsed)
            .expect_err("a wait that elapsed under a budget stop is refused on replay"),
        live_error
    );
}

#[test]
fn a_delta_carries_the_exact_event_it_was_checked_against() {
    let base = sha("base");
    let mut fold = TopologyFold::new(inputs());
    for event in [
        run_started_event(),
        dispatch(ZETA, 0, &base),
        raised("q-park-Ünicode", ALPHA),
        ev(TopologyEventBody::CapacitySnapshot {
            data: CapacitySnapshot {
                strategy: "  Least-Loaded  ".to_owned(),
                pools: Vec::new(),
            },
        }),
    ] {
        let delta = fold
            .plan_transition(&event)
            .unwrap_or_else(|error| panic!("`{}` must apply: {error}", event.body.kind()));
        assert_eq!(
            delta.event(),
            &event,
            "`{}` was checked against a copy of itself",
            event.body.kind()
        );
        assert_eq!(
            serde_json::to_string(delta.event()).expect("serialize"),
            serde_json::to_string(&event).expect("serialize"),
            "`{}` would be appended as different bytes from the ones checked",
            event.body.kind()
        );
        fold.apply_delta(delta);
    }
}

const ASK: fn(&TopologyFold, &TopologyEvent) -> Result<TopologyDelta, FoldError> =
    TopologyFold::plan_transition;

#[test]
fn a_refused_transition_changes_nothing() {
    let mut fold = started();
    merge_task(&mut fold, ALPHA, 0, 0);
    let before = fold.state().cloned();
    let mut refused = 0_usize;
    for event in every_kind() {
        if ASK(&fold, &event).is_err() {
            refused += 1;
        }
    }
    assert!(
        refused > 1,
        "this state has to refuse more than one kind, or the sweep asked nothing: {refused}"
    );
    assert_eq!(
        fold.state().cloned(),
        before,
        "asking whether an event applies must not apply it"
    );

    let question = raised("q-park-Ünicode", ZETA);
    let delta = ASK(&fold, &question).expect("a question on a pending task applies");
    assert_eq!(
        fold.state().cloned(),
        before,
        "and asking about an event that does apply must not apply it either"
    );
    fold.apply_delta(delta);
    assert_ne!(
        fold.state().cloned(),
        before,
        "applying the delta left the state where asking did, so the two assertions above are \
         satisfied by a comparison that cannot see a change rather than by a reader that does \
         not make one"
    );
}

#[test]
fn the_registry_digest_does_not_widen_when_a_repair_is_registered() {
    let mut fold = started();
    merge_task(&mut fold, ALPHA, 0, 0);
    let before = fold.registry().expect("started").digest();
    let before_bytes = fold.registry().expect("started").canonical_bytes();
    assert_eq!(before, run_started().registry_digest);

    let spawn = repair_spawn(TaskKey(3), ALPHA, ALPHA);
    let registered = spawn.entry.clone();
    apply(&mut fold, &spawn_event(spawn));
    let registry = fold.registry().expect("started");
    assert_eq!(registry.len(), 4, "the repair joined the registry");
    assert_eq!(registry.originals_len(), 3);
    assert_eq!(
        registry.digest(),
        before,
        "registering a repair moved the value that authenticates the frozen plan"
    );

    let bytes = registry.canonical_bytes();
    assert_ne!(
        bytes, before_bytes,
        "a registered repair left the canonical serialization unchanged"
    );
    assert!(
        bytes.len() > before_bytes.len(),
        "the encoding did not grow by an entry"
    );
    let text = String::from_utf8_lossy(&bytes).into_owned();
    assert!(text.contains(registered.display_id.as_str()));
    assert!(text.contains("Repair the alpha rejection"));
    for agent in &registered.allowed_agents {
        assert!(
            text.contains(agent.as_str()),
            "the stored allow-list entry `{agent}` is not in the canonical encoding"
        );
    }

    assert_eq!(
        registry.get(TaskKey(3)),
        Some(&registered),
        "the registry stored something other than what the event carried"
    );
    assert_eq!(
        registry.get(TaskKey(3)).expect("the repair").allowed_agents,
        run_started().probed_agents,
        "the stored allow-list is the run's probe list"
    );
    let rung_agents: Vec<String> = registered
        .ladder
        .rungs
        .iter()
        .map(|rung| rung.agent.clone())
        .collect();
    assert_ne!(
        registry.get(TaskKey(3)).expect("the repair").allowed_agents,
        rung_agents,
        "the fixture's rung agents must differ from the probe list, or this proves nothing"
    );
    assert_eq!(
        registry.key_of(
            registry
                .get(TaskKey(3))
                .expect("the repair")
                .display_id
                .as_str()
        ),
        Some(TaskKey(3))
    );
}
