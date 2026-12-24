use super::*;

#[test]
fn the_ceiling_arm_refuses_on_either_budget_alone() {
    let fold = started();
    assert!(fold.ready(ALEPH), "the dispatch alternative is not live");
    let mut spend = Spend::new();
    spend.record(ALEPH, &record(1, Some(0.6)));
    let only_task = Ceiling {
        run_usd: Some(10.0),
        task_usd: Some(0.5),
    };
    assert_eq!(
        only_task.run_breach(&spend),
        None,
        "the run budget must have headroom, or this case cannot tell a \
         dropped task comparison from a kept one"
    );
    match select(&fold, &only_task, &spend) {
        Step::BudgetExceeded(exceeded) => assert_eq!(
            exceeded.budget,
            BudgetKind::Task,
            "the arm named the wrong budget"
        ),
        other => panic!(
            "a task over its own ceiling was admitted because the run had \
             room: {other:?}"
        ),
    }

    let fold = started();
    let mut spend = Spend::new();
    spend.record(BET, &record(1, Some(2.0)));
    let only_run = Ceiling {
        run_usd: Some(1.0),
        task_usd: Some(10.0),
    };
    assert_eq!(
        only_run.task_breach(&spend, ALEPH),
        None,
        "the selected task must have headroom, or this case cannot tell a \
         dropped run comparison from a kept one"
    );
    match select(&fold, &only_run, &spend) {
        Step::BudgetExceeded(exceeded) => assert_eq!(
            exceeded.budget,
            BudgetKind::Run,
            "the arm named the wrong budget"
        ),
        other => panic!(
            "a run over its ceiling dispatched a task that had spent \
             nothing: {other:?}"
        ),
    }
}

#[test]
fn the_run_ceiling_is_checked_before_the_task_ceiling() {
    let ceiling = Ceiling {
        run_usd: Some(1.0),
        task_usd: Some(0.5),
    };
    let mut spend = Spend::new();
    spend.record(ALEPH, &record(1, Some(0.6)));

    assert_eq!(
        ceiling.breach(&spend, ALEPH).map(|breach| breach.budget),
        Some(BudgetKind::Task)
    );
    assert_eq!(ceiling.breach(&spend, BET), None);

    spend.record(BET, &record(1, Some(0.5)));
    let breach = ceiling.breach(&spend, ALEPH).expect("over the run ceiling");
    assert_eq!(breach.budget, BudgetKind::Run);
    assert!((breach.limit_usd - 1.0).abs() < f64::EPSILON);
    assert!((breach.spent_usd - 1.1).abs() < f64::EPSILON);

    let mut exact = Spend::new();
    exact.record(ALEPH, &record(1, Some(1.0)));
    assert_eq!(
        ceiling.breach(&exact, GIMEL).map(|breach| breach.budget),
        Some(BudgetKind::Run)
    );
    assert_eq!(Ceiling::unlimited().breach(&exact, ALEPH), None);

    let task_only = Ceiling {
        run_usd: None,
        task_usd: Some(0.5),
    };
    let mut at_task = Spend::new();
    at_task.record(BET, &record(1, Some(0.5)));
    let breach = task_only
        .breach(&at_task, BET)
        .expect("reaching the task ceiling is already a refusal");
    assert_eq!(breach.budget, BudgetKind::Task);
    assert!((breach.limit_usd - 0.5).abs() < f64::EPSILON);
    assert!((breach.spent_usd - 0.5).abs() < f64::EPSILON);
    assert_eq!(
        task_only.breach(&at_task, GIMEL),
        None,
        "one task's spend was charged to another"
    );
}

#[test]
fn a_run_with_no_admissible_work_never_asks_the_ceiling() {
    let fold = all_failed();
    assert!(!fold.structurally_admissible());
    let ceiling = Ceiling {
        run_usd: Some(0.0),
        task_usd: None,
    };
    assert_eq!(
        select(&fold, &ceiling, &no_spend()),
        Step::Closure(DerivedOutcome::Ending(RunOutcome::Complete)),
        "a breached ceiling turned an ended run into a budget stop"
    );
}

#[test]
fn a_breach_appends_budget_exceeded_and_integration_and_run_end_cross_the_checkpoint() {
    let fold = started();
    assert!(
        fold.structurally_admissible() && fold.ready(ALEPH),
        "there is no spawn for the ceiling to refuse"
    );
    let ceiling = Ceiling {
        run_usd: Some(2.0),
        task_usd: None,
    };
    let mut spend = Spend::new();
    spend.record(BET, &record(1, Some(2.5)));

    let step = select(&fold, &ceiling, &spend);
    let Step::BudgetExceeded(exceeded) = step.clone() else {
        panic!("a breached ceiling admitted the dispatch: {step:?}");
    };
    assert_eq!(exceeded.epoch, Epoch(0));
    assert_eq!(exceeded.budget, BudgetKind::Run);
    assert!((exceeded.limit_usd - 2.0).abs() < f64::EPSILON);
    assert!((exceeded.spent_usd - 2.5).abs() < f64::EPSILON);
    assert_eq!(
        exceeded.key,
        Some(ALEPH),
        "the record must name the task whose next attempt was refused"
    );

    assert_eq!(
        checkpoint(step).expect("a budget stop is not a start"),
        Admitted::BudgetExceeded(exceeded.clone())
    );
    let mut fold = fold;
    apply(
        &mut fold,
        &ev(TopologyEventBody::BudgetExceeded {
            data: *exceeded.clone(),
        }),
    );
    assert_eq!(
        fold.derived_outcome(),
        DerivedOutcome::Ending(RunOutcome::BudgetExceeded)
    );

    let mut fold = started();
    let candidate = queue_candidate(&mut fold, GIMEL, 0);
    let step = select(&fold, &Ceiling::unlimited(), &no_spend());
    assert_eq!(
        step,
        Step::Integrate {
            candidate: Box::new(candidate.clone())
        }
    );
    assert_eq!(
        checkpoint(step).expect("this build integrates"),
        Admitted::Integrate {
            candidate: Box::new(candidate.clone())
        },
        "an eligible integration crosses the checkpoint carrying the candidate the queue chose"
    );

    let mut spend = Spend::new();
    spend.record(GIMEL, &record(1, Some(9.0)));
    let step = select(
        &fold,
        &Ceiling {
            run_usd: Some(1.0),
            task_usd: None,
        },
        &spend,
    );
    let Step::BudgetExceeded(exceeded) = step.clone() else {
        panic!("the ceiling was checked after the integration decision: {step:?}");
    };
    assert_eq!(exceeded.budget, BudgetKind::Run);
    assert!((exceeded.limit_usd - 1.0).abs() < f64::EPSILON);
    assert!((exceeded.spent_usd - 9.0).abs() < f64::EPSILON);
    assert_eq!(
        exceeded.key, None,
        "no task's next attempt was refused by an integration's stop"
    );
    assert!(checkpoint(step).is_ok());

    let fold = all_failed();
    let step = select(&fold, &Ceiling::unlimited(), &no_spend());
    assert_eq!(
        step,
        Step::Closure(DerivedOutcome::Ending(RunOutcome::Complete))
    );
    assert_eq!(
        checkpoint(step).expect("run-end closure crosses the checkpoint since PR10"),
        Admitted::Closure(DerivedOutcome::Ending(RunOutcome::Complete)),
        "the closure carries the outcome the fold derived across to the acting half, which \
         re-derives it after closing whatever is open (`closure::confirm_derived`)"
    );
}

#[test]
fn the_checkpoint_admits_every_branch_this_build_implements() {
    let candidate = queue_candidate(&mut started(), GIMEL, 0);
    let admitted = [
        (
            Step::Integrate {
                candidate: Box::new(candidate.clone()),
            },
            Admitted::Integrate {
                candidate: Box::new(candidate),
            },
        ),
        (
            Step::Retry {
                key: BET,
                generation: GenerationId(3),
                attempt: AttemptNumber(4),
            },
            Admitted::Retry {
                key: BET,
                generation: GenerationId(3),
                attempt: AttemptNumber(4),
            },
        ),
        (
            Step::Dispatch {
                key: GIMEL,
                generation: GenerationId(2),
                continuing: false,
            },
            Admitted::Dispatch {
                key: GIMEL,
                generation: GenerationId(2),
                continuing: false,
            },
        ),
        (Step::Backoff, Admitted::Backoff),
        (
            Step::HardBlock {
                questions: vec![question_for(ALEPH).id],
            },
            Admitted::HardBlock {
                questions: vec![question_for(ALEPH).id],
            },
        ),
    ];
    for (step, expected) in admitted {
        assert_eq!(checkpoint(step.clone()).expect("admitted"), expected);
    }
}

#[test]
fn every_step_variant_is_admitted_or_refused_and_the_split_is_eight_three() {
    let every: Vec<Step> = vec![
        Step::Poisoned,
        budget_exceeded(
            Epoch(0),
            Breach {
                budget: BudgetKind::Run,
                limit_usd: 1.0,
                spent_usd: 2.0,
            },
            Some(ALEPH),
        ),
        Step::Integrate {
            candidate: Box::new(queue_candidate(&mut started(), GIMEL, 0)),
        },
        Step::Retry {
            key: BET,
            generation: GenerationId(3),
            attempt: AttemptNumber(4),
        },
        Step::Dispatch {
            key: GIMEL,
            generation: GenerationId(2),
            continuing: false,
        },
        Step::RepairDispatch {
            key: TaskKey(3),
            generation: GenerationId(0),
            continuing: false,
        },
        Step::Backoff,
        Step::HardBlock {
            questions: vec![question_for(ALEPH).id],
        },
        Step::Closure(DerivedOutcome::Ending(RunOutcome::Complete)),
        Step::NotStarted,
        Step::Finished(RunOutcome::Complete),
    ];

    let mut names = Vec::new();
    for step in &every {
        names.push(match step {
            Step::Poisoned => "Poisoned",
            Step::BudgetExceeded(_) => "BudgetExceeded",
            Step::Integrate { .. } => "Integrate",
            Step::Retry { .. } => "Retry",
            Step::Dispatch { .. } => "Dispatch",
            Step::RepairDispatch { .. } => "RepairDispatch",
            Step::Backoff => "Backoff",
            Step::HardBlock { .. } => "HardBlock",
            Step::Closure(_) => "Closure",
            Step::NotStarted => "NotStarted",
            Step::Finished(_) => "Finished",
        });
    }
    let mut distinct = names.clone();
    distinct.sort_unstable();
    distinct.dedup();
    assert_eq!(
        distinct.len(),
        every.len(),
        "the list repeats a variant, so some variant is untested: {distinct:?}"
    );

    let (crossed, refused): (Vec<_>, Vec<_>) = every
        .into_iter()
        .zip(names)
        .partition(|(step, _)| checkpoint(step.clone()).is_ok());
    let refused: Vec<&str> = refused.into_iter().map(|(_, name)| name).collect();

    assert_eq!(
        crossed.len(),
        8,
        "the admitted count moved: {:?}",
        crossed.iter().map(|(_, n)| *n).collect::<Vec<_>>()
    );
    assert_eq!(
        refused,
        vec!["Poisoned", "NotStarted", "Finished"],
        "the set that does not cross the checkpoint changed: run-end closure crosses since \
         PR10 (`checkpoint_refusals` names no terminal this build does not implement), \
         `Poisoned` is the absence of a branch, an unstarted fold admits nothing, and a \
         finished run is refused continuation after its finalization"
    );
}

#[test]
fn the_retry_branch_checks_the_ceiling_and_names_the_retained_task() {
    let mut fold = started();
    retained_generation(&mut fold, BET, 0);
    assert!(fold.ready_retry(BET), "the retry branch is not live");
    assert!(fold.ready(ALEPH), "the branch below it is live");

    let ceiling = Ceiling {
        run_usd: None,
        task_usd: Some(1.5),
    };
    let mut spend = Spend::new();
    spend.record(BET, &record(1, Some(3.0)));

    let step = select(&fold, &ceiling, &spend);
    let Step::BudgetExceeded(exceeded) = step.clone() else {
        panic!("a breached ceiling admitted the retry: {step:?}");
    };
    assert_eq!(exceeded.epoch, Epoch(0));
    assert_eq!(exceeded.budget, BudgetKind::Task);
    assert!((exceeded.limit_usd - 1.5).abs() < f64::EPSILON);
    assert!((exceeded.spent_usd - 3.0).abs() < f64::EPSILON);
    assert_eq!(
        exceeded.key,
        Some(BET),
        "the stop must name the retained task whose next attempt was refused, not the \
         dispatch that would have run instead"
    );
    assert!(checkpoint(step).is_ok(), "a budget stop is not a start");

    assert_eq!(
        select(
            &fold,
            &Ceiling {
                run_usd: None,
                task_usd: Some(4.0),
            },
            &spend
        ),
        Step::Retry {
            key: BET,
            generation: GenerationId(0),
            attempt: AttemptNumber(2),
        }
    );
}

#[test]
fn a_ready_dispatch_precedes_the_backoff_when_both_are_live() {
    let mut fold = started();
    in_flight(&mut fold, ALEPH, 0);
    settle_into(&mut fold, &finished(ALEPH, 0, 1, Next::Defer));

    assert!(
        fold.backoff_pending(),
        "no task is deferred, so this asserts nothing about the branch order"
    );
    assert!(
        fold.ready(BET),
        "no task is ready, so the branch above the backoff is not live"
    );

    assert_eq!(
        select(&fold, &Ceiling::unlimited(), &no_spend()),
        Step::Dispatch {
            key: BET,
            generation: GenerationId(0),
            continuing: false,
        },
        "a run with runnable work slept on another task's defer wait. `loop`'s order is not \
         a scheduling preference: the deferred task is waiting on a wait that elapses by \
         itself, and the ready one is waiting on nothing"
    );
}

#[test]
fn the_backoff_branch_precedes_the_hard_block_when_both_are_live() {
    let mut fold = started();
    in_flight(&mut fold, ALEPH, 0);
    settle_into(&mut fold, &finished(ALEPH, 0, 1, Next::Defer));
    assert_eq!(fold.task_state(ALEPH), Some(TaskState::Deferred));

    in_flight(&mut fold, BET, 0);
    let mut parking = finished(BET, 0, 1, Next::AskHuman(crate::ir::QuestionKind::Unblock));
    parking.question = Some(question_for(BET));
    settle_into(&mut fold, &parking);

    in_flight(&mut fold, GIMEL, 0);
    settle_into(&mut fold, &finished(GIMEL, 0, 1, Next::Fail));

    assert!(fold.backoff_pending(), "the backoff branch is not live");
    assert!(fold.questions_open(), "the hard-block branch is not live");
    assert!(
        !fold.structurally_admissible(),
        "a branch above both is live, and this asserts nothing about their order"
    );
    assert_eq!(
        select(&fold, &Ceiling::unlimited(), &no_spend()),
        Step::Backoff,
        "the hard-block rules were applied to a run that was about to wake"
    );

    apply(&mut fold, &resume_event());
    assert!(!fold.backoff_pending(), "the resume woke the deferred task");
    in_flight(&mut fold, ALEPH, 1);
    settle_into(&mut fold, &finished(ALEPH, 1, 1, Next::Fail));
    assert_eq!(
        select(&fold, &Ceiling::unlimited(), &no_spend()),
        Step::HardBlock {
            questions: vec![question_for(BET).id]
        }
    );
}

#[test]
fn an_integration_is_charged_to_the_run_and_never_to_the_candidates_task() {
    let mut fold = started();
    let candidate = queue_candidate(&mut fold, GIMEL, 0);

    let mut spend = Spend::new();
    spend.record(GIMEL, &record(1, Some(9.0)));
    let task_only = Ceiling {
        run_usd: None,
        task_usd: Some(1.0),
    };
    assert_eq!(
        select(&fold, &task_only, &spend),
        Step::Integrate {
            candidate: Box::new(candidate)
        },
        "a task ceiling refused the merge of work it had already paid for"
    );
    assert_eq!(
        task_only.breach(&spend, GIMEL).map(|breach| breach.budget),
        Some(BudgetKind::Task)
    );
}

#[test]
fn an_interrupted_attempts_charge_reaches_the_run_and_task_totals_once() {
    use crate::topology::events::{
        AttemptCharged, AttemptInterrupted4, AttemptNumber, LeaseDisposition,
    };

    let mut fold = started();
    let mut events = Vec::new();
    for (key, cost_usd, reviews) in [
        (
            ALEPH,
            Some(0.5),
            vec![review_costing(Some(0.25)), review_costing(None)],
        ),
        (BET, None, vec![review_costing(Some(1.25))]),
    ] {
        in_flight(&mut fold, key, 0);
        for event in [
            ev(TopologyEventBody::AttemptCharged {
                data: AttemptCharged {
                    key,
                    generation: GenerationId(0),
                    attempt: AttemptNumber(1),
                    cost_usd,
                    reviews,
                },
            }),
            ev(TopologyEventBody::AttemptInterrupted {
                data: AttemptInterrupted4 {
                    key,
                    generation: GenerationId(0),
                    attempt: AttemptNumber(1),
                    lease: LeaseDisposition::PredictedReleased,
                    detail: "its judgement failed".to_owned(),
                },
            }),
        ] {
            apply(&mut fold, &event);
            events.push(event);
        }
    }

    let spend = Spend::replay(&events);
    for (total, expected, whose) in [
        (spend.run_usd(), 2.0, "the run"),
        (spend.task_usd(ALEPH), 0.75, "aleph"),
        (spend.task_usd(BET), 1.25, "bet"),
        (spend.task_usd(GIMEL), 0.0, "gimel"),
    ] {
        assert!(
            (total - expected).abs() < f64::EPSILON,
            "{whose} is charged each known price once, and nothing for a missing one: {total}"
        );
    }
    let ceiling = Ceiling {
        run_usd: Some(2.0),
        task_usd: None,
    };
    assert_eq!(
        ceiling.breach(&spend, GIMEL).map(|breach| breach.budget),
        Some(BudgetKind::Run),
        "a resumed run does not start under its ceiling again"
    );
}

#[test]
fn a_ceiling_decides_the_same_live_and_after_a_replay() {
    use crate::events::log::TopologyLine;
    use crate::topology::events::{
        AttemptCharged, MergeVerificationCharged, MergeVerificationStarted, SequenceId,
        VerificationBasis,
    };

    let worker = Some(0.06);
    let pass = Some(0.07 + 0.04);

    let charged = AttemptCharged {
        key: ALEPH,
        generation: GenerationId(0),
        attempt: AttemptNumber(1),
        cost_usd: worker,
        reviews: vec![review_costing(pass)],
    };
    let mut live_charged = Spend::new();
    live_charged.record_charge(ALEPH, charged.cost_usd, &charged.reviews);

    let mut fold = started();
    in_flight(&mut fold, ALEPH, 0);
    let mut attempt = finished(ALEPH, 0, 1, Next::Fail);
    attempt.record.cost_usd = worker;
    attempt.record.reviews = vec![review_costing(pass)];
    let settled = settle_into(&mut fold, &attempt);
    let mut live_settled = Spend::new();
    live_settled.record(ALEPH, &settled.record);

    let passes = vec![review_costing(worker), review_costing(pass)];
    let mut live_verified = Spend::new();
    live_verified.record_reviews(ALEPH, &passes);
    let verified = vec![
        ev(TopologyEventBody::MergeVerificationStarted {
            data: MergeVerificationStarted {
                sequence: SequenceId(1),
                candidate: candidate_of(ALEPH, 0),
                basis: VerificationBasis::AlreadyPresent,
                expected_head: sha("head"),
                proposed_sha: sha("head"),
            },
        }),
        ev(TopologyEventBody::MergeVerificationCharged {
            data: MergeVerificationCharged {
                sequence: SequenceId(1),
                reviews: passes,
            },
        }),
    ];

    for (what, live, events) in [
        (
            "attempt_charged",
            live_charged,
            vec![ev(TopologyEventBody::AttemptCharged { data: charged })],
        ),
        (
            "attempt_finished",
            live_settled,
            vec![ev(TopologyEventBody::AttemptFinished {
                data: Box::new(settled),
            })],
        ),
        ("a verification's passes", live_verified, verified),
    ] {
        let logged: Vec<TopologyEvent> = events
            .iter()
            .map(|event| {
                let (_, read) = TopologyLine::round_trip(event).expect("the event has a log line");
                read
            })
            .collect();
        let replayed = Spend::replay(&logged);
        assert_ne!(
            Spend::replay(&events).run_usd().to_bits(),
            replayed.run_usd().to_bits(),
            "{what}: the log gives every price back unchanged, so this case tells nothing"
        );
        for (whose, live, replayed) in [
            ("run", live.run_usd(), replayed.run_usd()),
            ("task", live.task_usd(ALEPH), replayed.task_usd(ALEPH)),
        ] {
            assert_eq!(
                live.to_bits(),
                replayed.to_bits(),
                "{what}: the {whose}'s live total {live} is the replayed one, {replayed}"
            );
        }
        for (run_usd, task_usd) in [(Some(0.17), None), (None, Some(0.17))] {
            let ceiling = Ceiling { run_usd, task_usd };
            assert_eq!(
                ceiling.breach(&live, ALEPH),
                ceiling.breach(&replayed, ALEPH),
                "{what}: {ceiling:?} decides the same live and after a replay"
            );
        }
    }
}

#[test]
fn a_price_the_log_writes_as_null_adds_nothing_to_the_live_totals() {
    let mut live = Spend::new();
    live.record_charge(ALEPH, Some(f64::NAN), &[review_costing(Some(0.25))]);
    live.record_review_cost(ALEPH, Some(f64::INFINITY));
    for (whose, total) in [("run", live.run_usd()), ("task", live.task_usd(ALEPH))] {
        assert_eq!(
            total.to_bits(),
            0.25_f64.to_bits(),
            "the {whose}'s total holds the one price JSON has a number for: {total}"
        );
    }
}

#[test]
fn the_backoff_branch_is_entered_only_while_the_run_is_not_ending() {
    let mut fold = started();
    in_flight(&mut fold, ALEPH, 0);
    settle_into(&mut fold, &finished(ALEPH, 0, 1, Next::Defer));
    in_flight(&mut fold, BET, 0);
    settle_into(&mut fold, &finished(BET, 0, 1, Next::Fail));
    in_flight(&mut fold, GIMEL, 0);
    settle_into(&mut fold, &finished(GIMEL, 0, 1, Next::Fail));
    assert_eq!(
        select(&fold, &Ceiling::unlimited(), &no_spend()),
        Step::Backoff
    );

    let mut woken = fold.clone();
    apply(&mut woken, &resume_event());
    assert_eq!(
        select(&woken, &Ceiling::unlimited(), &no_spend()),
        Step::Dispatch {
            key: ALEPH,
            generation: GenerationId(1),
            continuing: false,
        }
    );

    let mut halted = started();
    in_flight(&mut halted, ALEPH, 0);
    settle_into(&mut halted, &finished(ALEPH, 0, 1, Next::Defer));
    in_flight(&mut halted, BET, 0);
    let mut halting = finished(BET, 0, 1, Next::Fail);
    halting.halts_run = true;
    settle_into(&mut halted, &halting);
    assert_eq!(
        select(&halted, &Ceiling::unlimited(), &no_spend()),
        Step::Closure(DerivedOutcome::Ending(RunOutcome::Halted))
    );

    let mut stopped = started();
    in_flight(&mut stopped, ALEPH, 0);
    settle_into(&mut stopped, &finished(ALEPH, 0, 1, Next::Defer));
    apply(
        &mut stopped,
        &super::super::super::settle::tests::budget_exceeded(Epoch(0), BET),
    );
    assert_eq!(
        select(&stopped, &Ceiling::unlimited(), &no_spend()),
        Step::Closure(DerivedOutcome::Ending(RunOutcome::BudgetExceeded))
    );
}
