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
            spend_recorded: None,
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

pub(super) fn run_the_derived_outcome_is_total_over_the_crossed_fold_state() {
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

pub(super) fn run_pending_backoff_blocks_parked_and_complete_and_never_blocks_halted_or_budget() {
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

pub(super) fn run_a_run_ends_at_the_outcome_its_state_implies_or_not_at_all() {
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

pub(super) fn run_a_finished_run_is_continued_only_by_the_resume_its_outcome_allows() {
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
