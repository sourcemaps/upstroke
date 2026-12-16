use super::*;

#[test]
fn deferred_task_woken_by_defer_wait_elapsed_or_resume() {
    for wake in ["elapsed", "resume"] {
        let mut fold = started();
        in_flight(&mut fold, ALEPH, 0);
        settle_into(&mut fold, &finished(ALEPH, 0, 1, Next::Defer));
        assert_eq!(fold.task_state(ALEPH), Some(TaskState::Deferred));
        assert!(
            !fold.ready(ALEPH),
            "a deferred task is not dispatched while it waits"
        );

        let event = match wake {
            "elapsed" => {
                let mut deferral = Deferral::new(Duration::from_millis(40));
                let sleeper = Recorded::default();
                let elapsed = deferral.wait(&sleeper);
                assert_eq!(
                    sleeper.waits(),
                    vec![Duration::from_millis(40)],
                    "the wait is slept before it is recorded as elapsed"
                );
                assert_eq!(elapsed.round, 1);
                assert_eq!(elapsed.waited_ms, 40);
                ev(TopologyEventBody::DeferWaitElapsed { data: elapsed })
            }
            _ => resume_event(),
        };
        apply(&mut fold, &event);

        assert_eq!(
            fold.task_state(ALEPH),
            Some(TaskState::Pending),
            "{wake} did not wake the deferred task"
        );
        assert!(fold.ready(ALEPH), "{wake} left it unready");
    }
}

#[test]
fn the_defer_backoff_doubles_caps_and_resets() {
    let sleeper = Recorded::default();
    let mut deferral = Deferral::new(Duration::from_secs(60));
    let mut recorded: Vec<u32> = Vec::new();
    for _ in 0..12 {
        recorded.push(deferral.wait(&sleeper).round);
    }
    let waits = sleeper.waits();
    assert_eq!(waits[0], Duration::from_secs(60));
    assert_eq!(waits[1], Duration::from_secs(120));
    assert_eq!(
        *waits.last().expect("twelve waits"),
        crate::interaction::MAX_DEFER_BACKOFF,
        "an uncapped backoff waits longer than asking a human is worth"
    );
    assert_eq!(deferral.round(), 12);

    assert_eq!(
        recorded,
        (1..=12).collect::<Vec<u32>>(),
        "`wait` increments before it records, so the recorded round is one-based"
    );

    deferral.progressed();
    assert_eq!(deferral.round(), 0);
    let sleeper = Recorded::default();
    let after_progress = deferral.wait(&sleeper).round;
    assert_eq!(
        sleeper.waits(),
        vec![Duration::from_secs(60)],
        "progress did not reset the doubling"
    );
    assert_eq!(
        after_progress, 1,
        "the recorded sequence over one run is 1, 2, … 12, **1** — not a count across the \
         run. A reader taking `DeferWaitElapsed4.round` as \"which sleep this was\" reads \
         this thirteenth sleep as the first"
    );
    assert_eq!(
        Deferral::default_backoff().round(),
        0,
        "a fresh backoff has waited nothing"
    );
}

const RESET_NOW: u64 = 1_790_000_000;

fn slices(seconds: &[u64]) -> Vec<Duration> {
    seconds.iter().copied().map(Duration::from_secs).collect()
}

#[test]
fn a_wait_toward_a_target_sleeps_in_slices_and_elapses_once() {
    let sleeper = Recorded::default();
    let mut deferral = Deferral::default_backoff();
    let until = RESET_NOW + 9_120;

    let mut answers = Vec::new();
    for _ in 0..16 {
        answers.push(deferral.wait_toward(&sleeper, RESET_NOW, until));
    }

    let mut expected = vec![600; 15];
    expected.push(120);
    assert_eq!(
        sleeper.waits(),
        slices(&expected),
        "a clock that does not move still finishes, because the sleeps count"
    );
    let (last, slept) = answers.split_last().expect("sixteen answers");
    for (index, answer) in slept.iter().enumerate() {
        assert_eq!(
            *answer,
            ResetWaited::Slept {
                slept: crate::interaction::MAX_DEFER_BACKOFF
            },
            "slice {index} is one sleep toward the target, not the end of the wait"
        );
    }
    assert_eq!(
        *last,
        ResetWaited::Elapsed(DeferWaitElapsed4 {
            waited_ms: 9_120_000,
            round: 1,
        }),
        "sixteen slices are one deferral, recorded once with the whole wait"
    );
    assert_eq!(deferral.round(), 1);

    assert_eq!(
        deferral.wait_toward(&sleeper, RESET_NOW, until),
        ResetWaited::Slept {
            slept: crate::interaction::MAX_DEFER_BACKOFF
        },
        "an elapsed wait is no longer held, so the same target is waited toward afresh"
    );
}

#[test]
fn a_wait_toward_a_target_ends_when_the_clock_reaches_it() {
    let sleeper = Recorded::default();
    let mut deferral = Deferral::default_backoff();
    let until = RESET_NOW + 1_000;

    assert_eq!(
        deferral.wait_toward(&sleeper, RESET_NOW, until),
        ResetWaited::Slept {
            slept: Duration::from_secs(600)
        }
    );
    assert_eq!(
        deferral.wait_toward(&sleeper, RESET_NOW + 850, until),
        ResetWaited::Elapsed(DeferWaitElapsed4 {
            waited_ms: 750_000,
            round: 1,
        })
    );
    assert_eq!(
        sleeper.waits(),
        slices(&[600, 150]),
        "the clock stood at 850 s of a 1 000 s wait, so 150 s remained and not 400"
    );

    let sleeper = Recorded::default();
    let until = RESET_NOW + 3_000;
    assert_eq!(
        deferral.wait_toward(&sleeper, RESET_NOW, until),
        ResetWaited::Slept {
            slept: Duration::from_secs(600)
        }
    );
    assert_eq!(
        deferral.wait_toward(&sleeper, until, until),
        ResetWaited::Elapsed(DeferWaitElapsed4 {
            waited_ms: 600_000,
            round: 2,
        }),
        "a target the clock has already reached is elapsed, and what it records is the sleep"
    );
    assert_eq!(
        sleeper.waits(),
        slices(&[600]),
        "a target already reached sleeps nothing more"
    );

    let sleeper = Recorded::default();
    assert_eq!(
        deferral.wait_toward(&sleeper, RESET_NOW, RESET_NOW - 1),
        ResetWaited::Elapsed(DeferWaitElapsed4 {
            waited_ms: 0,
            round: 3,
        }),
        "a target in the past is a wait that has already elapsed"
    );
    assert!(sleeper.waits().is_empty(), "{:?}", sleeper.waits());
}

#[test]
fn a_changed_target_restarts_the_wait() {
    let sleeper = Recorded::default();
    let mut deferral = Deferral::default_backoff();

    assert_eq!(
        deferral.wait_toward(&sleeper, RESET_NOW, RESET_NOW + 9_120),
        ResetWaited::Slept {
            slept: Duration::from_secs(600)
        }
    );
    let moved = RESET_NOW + 1_000;
    assert_eq!(
        deferral.wait_toward(&sleeper, RESET_NOW, moved),
        ResetWaited::Slept {
            slept: Duration::from_secs(600)
        },
        "the 600 s slept toward the first target counted toward the second"
    );
    assert_eq!(
        deferral.wait_toward(&sleeper, RESET_NOW, moved),
        ResetWaited::Elapsed(DeferWaitElapsed4 {
            waited_ms: 1_000_000,
            round: 1,
        }),
        "the wait records only what was slept toward the target it ended at"
    );
    assert_eq!(sleeper.waits(), slices(&[600, 600, 400]));
}

#[test]
fn progress_drops_a_held_wait_and_resets_the_round() {
    let sleeper = Recorded::default();
    let mut deferral = Deferral::default_backoff();
    deferral.wait(&sleeper);
    let until = RESET_NOW + 900;
    assert_eq!(
        deferral.wait_toward(&sleeper, RESET_NOW, until),
        ResetWaited::Slept {
            slept: Duration::from_secs(600)
        }
    );
    assert_eq!(deferral.round(), 1, "a slice is not a round");

    deferral.progressed();
    assert_eq!(deferral.round(), 0);
    assert_eq!(
        deferral.wait_toward(&sleeper, RESET_NOW, until),
        ResetWaited::Slept {
            slept: Duration::from_secs(600)
        },
        "progress left the 600 s already slept held, so the wait went on where it was"
    );
    assert_eq!(
        deferral.wait_toward(&sleeper, RESET_NOW, until),
        ResetWaited::Elapsed(DeferWaitElapsed4 {
            waited_ms: 900_000,
            round: 1,
        }),
        "progress reset the round, so this deferral is the first since"
    );
    assert_eq!(sleeper.waits(), slices(&[60, 600, 600, 300]));
}

#[test]
fn a_held_wait_leaves_the_backoff_as_it_was() {
    let plain_sleeper = Recorded::default();
    let holding_sleeper = Recorded::default();
    let mut plain = Deferral::new(Duration::from_secs(60));
    let mut holding = Deferral::new(Duration::from_secs(60));
    let until = RESET_NOW + 9_120;
    assert_eq!(
        holding.wait_toward(&holding_sleeper, RESET_NOW, until),
        ResetWaited::Slept {
            slept: Duration::from_secs(600)
        }
    );

    for _ in 0..6 {
        assert_eq!(holding.wait(&holding_sleeper), plain.wait(&plain_sleeper));
    }
    assert_eq!(
        plain_sleeper.waits(),
        slices(&[60, 120, 240, 480, 600, 600])
    );
    assert_eq!(
        holding_sleeper.waits().get(1..),
        Some(plain_sleeper.waits().as_slice()),
        "a held wait changed what `wait` sleeps"
    );
    assert_eq!(holding.round(), plain.round());
}

#[test]
fn deferred_task_does_not_block_halted_or_budget_exceeded_closure() {
    let mut fold = started();
    in_flight(&mut fold, BET, 0);
    settle_into(&mut fold, &finished(BET, 0, 1, Next::Defer));
    in_flight(&mut fold, ALEPH, 0);
    let mut halting = finished(ALEPH, 0, 1, Next::Fail);
    halting.halts_run = true;
    settle_into(&mut fold, &halting);

    assert_eq!(fold.task_state(BET), Some(TaskState::Deferred));
    assert_eq!(
        fold.derived_outcome(),
        DerivedOutcome::Ending(RunOutcome::Halted),
        "a deferred task delayed a halted closure"
    );
    let refused = fold
        .plan_transition(&ev(TopologyEventBody::DeferWaitElapsed {
            data: DeferWaitElapsed4 {
                waited_ms: 1,
                round: 1,
            },
        }))
        .expect_err("halt outranks backoff");
    assert!(
        format!("{refused}").contains("halting settlement"),
        "{refused}"
    );

    let mut fold = started();
    in_flight(&mut fold, BET, 0);
    settle_into(&mut fold, &finished(BET, 0, 1, Next::Defer));
    apply(&mut fold, &budget_exceeded(Epoch(0), ALEPH));
    assert_eq!(fold.task_state(BET), Some(TaskState::Deferred));
    assert_eq!(
        fold.derived_outcome(),
        DerivedOutcome::Ending(RunOutcome::BudgetExceeded),
        "a deferred task delayed a budget closure"
    );
    let refused = fold
        .plan_transition(&ev(TopologyEventBody::DeferWaitElapsed {
            data: DeferWaitElapsed4 {
                waited_ms: 1,
                round: 1,
            },
        }))
        .expect_err("the budget stop outranks backoff");
    assert!(format!("{refused}").contains("budget stop"), "{refused}");
}

#[test]
fn halting_settlement_starts_closure() {
    let mut fold = started();
    in_flight(&mut fold, ALEPH, 0);
    let mut halting = finished(ALEPH, 0, 1, Next::Fail);
    halting.halts_run = true;
    let settled = settle_failed(&fold, &halting).expect("settles");

    assert!(
        settled.event.halts_run(),
        "the settlement did not carry the halt"
    );
    assert_eq!(
        fold.derived_outcome(),
        DerivedOutcome::NotEnding,
        "the run was already ending before the halting settlement"
    );
    apply(
        &mut fold,
        &ev(TopologyEventBody::AttemptFinished {
            data: Box::new(settled.event),
        }),
    );
    assert_eq!(fold.halted_at(), Some(ALEPH));
    assert_eq!(
        fold.derived_outcome(),
        DerivedOutcome::Ending(RunOutcome::Halted)
    );

    let mut fold = started();
    in_flight(&mut fold, ALEPH, 0);
    settle_into(&mut fold, &finished(ALEPH, 0, 1, Next::Fail));
    assert_eq!(fold.halted_at(), None);
    assert_ne!(
        fold.derived_outcome(),
        DerivedOutcome::Ending(RunOutcome::Halted)
    );
}

#[test]
fn halting_drain_settlement_after_budget_exceeded_yields_halted() {
    let mut fold = started();
    in_flight(&mut fold, ALEPH, 0);
    apply(&mut fold, &budget_exceeded(Epoch(0), BET));
    assert_eq!(
        fold.budget_stop().map(|stop| stop.epoch),
        Some(Epoch(0)),
        "the stop belongs to the epoch that hit the ceiling"
    );

    let mut halting = finished(ALEPH, 0, 1, Next::Fail);
    halting.halts_run = true;
    settle_into(&mut fold, &halting);

    assert_eq!(fold.halted_at(), Some(ALEPH));
    assert_eq!(
        fold.derived_outcome(),
        DerivedOutcome::Ending(RunOutcome::Halted),
        "a halt that arrived during the budget drain reported the budget instead"
    );
}
