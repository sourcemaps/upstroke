#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::super::*;

fn budget_stopped_with_two_in_flight(
    tag: &str,
) -> (Wide, Recording, Result<Progress, UpstrokeError>) {
    let tasks = four();
    let mut wide = Wide::started_under(
        tag,
        &tasks,
        3,
        WidePlans::default(),
        holding(&tasks, &[]),
        TIGHT,
    );
    let runner = std::sync::Arc::clone(&wide.env.runner);
    let mut scheduler = Scheduler::scripted(
        &runner,
        Box::new(|view: &Quiescent<'_>| {
            released(view, |invocation| attempt_key(invocation) == Some(0))
        }),
    );
    let mut recording = Recording::over(&wide);
    let pipelines = wide.env.pipelines();
    let progress = wide.run.run_concurrently(
        &wide.env.seams(),
        &pipelines,
        &mut recording,
        Some(&mut scheduler),
    );
    drop(scheduler);
    (wide, recording, progress)
}

pub(super) fn over_budget_prefix_without_budget_exceeded_is_not_ending_at_width_three() {
    let (wide, recording, progress) =
        budget_stopped_with_two_in_flight("coordinator-over-budget-prefix");
    assert_eq!(
        outcome_of(&progress.expect("the budget-stopped run ends")),
        RunOutcome::BudgetExceeded
    );
    let stop = recording
        .folds
        .iter()
        .position(|(kind, _)| *kind == "budget_exceeded")
        .expect("the ceiling was reached");
    let (kind, before) = &recording.folds[stop - 1];
    assert_eq!(
        *kind, "task_candidate_created",
        "alpha's promotion crossed the ceiling"
    );
    let events = wide.env.durable_events();
    let kinds = kinds_of(&events);
    let durable_stop = position(&kinds, "budget_exceeded", 0);
    let crossed = crate::engine::topology::select::Spend::replay(&events[..durable_stop]).run_usd();
    assert!(
        crossed >= 0.4,
        "the settled spend had reached the ceiling before `budget_exceeded`: {crossed}"
    );
    assert!(
        !before.run_is_ending() && before.budget_stop().is_none(),
        "an over-budget prefix without `budget_exceeded` is not ending"
    );
    assert_eq!(
        before.derived_outcome(),
        crate::topology::events::DerivedOutcome::NotEnding
    );
    for outcome in [
        RunOutcome::BudgetExceeded,
        RunOutcome::Complete,
        RunOutcome::Parked,
    ] {
        let refused = ending_as(before, outcome.clone())
            .expect_err("the fold refuses every end of a run that is not ending");
        assert!(refused.contains("not ending"), "{outcome:?}: {refused}");
    }
    assert_eq!(
        kinds[durable_stop - 1],
        "task_candidate_created",
        "the loop appended `budget_exceeded` at its next selection, before any effect of \
         that selection: {kinds:?}"
    );
    assert!(
        !kinds[durable_stop..].iter().any(|kind| matches!(
            *kind,
            "task_dispatched" | "attempt_started" | "merge_prepared" | "merge_verification_started"
        )),
        "nothing was admitted after the stop: {kinds:?}"
    );
    assert_eq!(kinds.last(), Some(&"run_finished"), "{kinds:?}");
    assert!(
        ending_as(
            &recording.folds[recording.folds.len() - 2].1,
            RunOutcome::BudgetExceeded
        )
        .is_ok(),
        "with the record durable and the drain done, the budget-driven end is accepted"
    );
}

pub(super) fn a_budget_stop_drains_live_pipelines_to_their_settlements_and_ends_budget_exceeded() {
    let (mut wide, _, progress) = budget_stopped_with_two_in_flight("coordinator-budget-drain");
    assert_eq!(
        outcome_of(&progress.expect("the budget-stopped run ends")),
        RunOutcome::BudgetExceeded
    );
    let events = wide.env.durable_events();
    let kinds = kinds_of(&events);
    let stop = position(&kinds, "budget_exceeded", 0);
    let drained: Vec<u32> = events[stop..]
        .iter()
        .filter_map(|event| match &event.body {
            TopologyEventBody::CandidatePrepared { data } => Some(data.key.0),
            _ => None,
        })
        .collect();
    assert_eq!(
        drained,
        vec![1, 2],
        "beta and gamma, live at the stop, drained to their natural settlements: {kinds:?}"
    );
    assert_eq!(
        count(&events, "attempt_interrupted"),
        0,
        "a budget stop cancels nothing"
    );
    assert!(
        !events.iter().any(|event| matches!(&event.body,
            TopologyEventBody::TaskDispatched { data } if data.key == TaskKey(3))),
        "delta was admissible and never admitted after the stop"
    );
    let TopologyEventBody::RunFinished { data } = &events.last().expect("an end").body else {
        panic!("the run ended");
    };
    assert_eq!(data.outcome, RunOutcome::BudgetExceeded);
    assert_eq!(
        wide.run.fold().queue().map(|queue| queue.entries().len()),
        Some(3),
        "the three queued candidates stay resumably open"
    );
    assert!(
        wide.env
            .runner
            .endings()
            .iter()
            .all(|(_, ending)| *ending == crate::engine::topology::scaffold::Ending::Completed),
        "no process was cancelled"
    );
    let mut paid_after_the_stop: Vec<u32> = wide
        .env
        .runner
        .ran()
        .iter()
        .filter(|ran| {
            ran.durable_at_spawn
                .iter()
                .any(|kind| kind == "budget_exceeded")
        })
        .filter(|ran| matches!(role_of(&ran.invocation), Some(AttemptRole::ReviewPass(_))))
        .filter_map(|ran| attempt_key(&ran.invocation))
        .collect();
    paid_after_the_stop.sort_unstable();
    assert_eq!(
        paid_after_the_stop,
        vec![1, 2],
        "beta and gamma, each running its worker when the stop was recorded, went on to start \
         their review passes after it: the overshoot is the remaining spend of every pipeline \
         admitted before the stop, its later review passes and re-asks included, not one \
         invocation each (`PR11-OVERSHOOT-BOUND-IN-NO-OUTPUT`)"
    );
    let ledger = wide.run.broker_mut().invocations();
    assert!(ledger.balances() && ledger.duplicates() == 0);
    replay_equals_live(&wide);
}

pub(super) fn the_overshoot_notes_bound_the_remaining_spend_of_every_pipeline_live_at_the_stop() {
    const SOURCE: &str = include_str!("../../../coordinator.rs");
    let section = SOURCE
        .lines()
        .take_while(|line| line.starts_with("//!"))
        .map(|line| line.trim_start_matches("//!"))
        .collect::<Vec<_>>()
        .join(" ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    for (proposition, pin) in [
        (
            "the exposure is what each live pipeline has still to spend",
            "remaining spend",
        ),
        ("its later review passes included", "review passes"),
        ("and their re-asks", "re-asks"),
        (
            "and no count of invocations bounds it",
            "not a count of invocations",
        ),
    ] {
        assert!(
            section.contains(pin),
            "the `Budget overshoot` notes must state that {proposition}; looked for {pin:?} \
             in:\n{section}"
        );
    }
    assert!(
        !section.contains("each running one invocation at a time:"),
        "the retired reading, which bounds the overshoot by one invocation per live pipeline, \
         must not come back:\n{section}"
    );
}

pub(super) fn run_finished_budget_exceeded_refused_after_halting_drain_settlement_at_width_three() {
    use crate::topology::events::SettlementTransition;
    let tasks = three();
    let mut wide = Wide::durable(
        "coordinator-halting-drain",
        &tasks,
        3,
        WidePlans::default(),
        holding(&tasks, &[]),
    );
    let runner = std::sync::Arc::clone(&wide.env.runner);
    let mut scheduler = shutdown_at_first_point(&runner);
    drive(&mut wide, Some(&mut scheduler)).expect_err("three attempts in flight, shut down");
    drop(scheduler);

    let epoch = wide.run.fold().epoch().expect("started");
    let mut hooks = wide.env.hooks();
    let seams = wide.env.seams();
    let drained = [
        TopologyEventBody::BudgetExceeded {
            data: crate::topology::events::BudgetExceeded4 {
                epoch,
                budget: crate::events::BudgetKind::Run,
                limit_usd: 0.4,
                spent_usd: 0.5,
                key: None,
            },
        },
        planted_settlement(TaskKey(1), SettlementTransition::Retry),
        planted_settlement(TaskKey(2), SettlementTransition::Retry),
        planted_settlement(
            TaskKey(0),
            SettlementTransition::Failed {
                halts_run: true,
                reason: "the drained settlement halts".to_owned(),
            },
        ),
    ];
    for body in drained {
        wide.run
            .emit(body, &seams, &mut hooks)
            .expect("the fold takes the drain's prefix");
    }
    let fold = wide.run.fold().clone();
    assert!(fold.budget_stop().is_some() && fold.halted_at() == Some(TaskKey(0)));
    assert_eq!(
        fold.derived_outcome(),
        crate::topology::events::DerivedOutcome::Ending(RunOutcome::Halted),
        "halt outranks budget"
    );
    let refused = ending_as(&fold, RunOutcome::BudgetExceeded)
        .expect_err("run_finished(BudgetExceeded) is refused after a halting drain settlement");
    assert!(
        refused.contains("budget exceeded") && refused.contains("halted"),
        "{refused}"
    );
    assert_eq!(
        crate::engine::topology::closure::ending_outcome(&fold)
            .expect("the ending outcome reads the halt"),
        RunOutcome::Halted
    );

    let pipelines = wide.env.pipelines();
    let progress = wide
        .run
        .run_concurrently(&seams, &pipelines, &mut hooks, None)
        .expect("the closure ends the run");
    assert_eq!(outcome_of(&progress), RunOutcome::Halted);
    let events = wide.env.durable_events();
    let ends: Vec<(RunOutcome, Option<TaskKey>)> = events
        .iter()
        .filter_map(|event| match &event.body {
            TopologyEventBody::RunFinished { data } => Some((data.outcome.clone(), data.halted_at)),
            _ => None,
        })
        .collect();
    assert_eq!(ends, vec![(RunOutcome::Halted, Some(TaskKey(0)))]);
}

pub(super) fn a_halting_settlement_drained_after_a_budget_stop_cancels_the_live_worker_and_ends_halted_at_width_three()
 {
    use crate::engine::topology::scaffold::Ending;
    use crate::topology::events::SettlementTransition;
    let tasks = four();
    let mut wide = Wide::started_under(
        "coordinator-halting-drain-live",
        &tasks,
        3,
        WidePlans::default(),
        holding(&tasks, &[]),
        TIGHT,
    );
    let gamma = AttemptIdentities::new(TaskKey(2), GenerationId(0), AttemptNumber(1)).worker();
    let runner = std::sync::Arc::clone(&wide.env.runner);
    let mut drained_beside: Option<Vec<InvocationId>> = None;
    let mut scheduler = Scheduler::scripted(
        &runner,
        Box::new(|view: &Quiescent<'_>| {
            if view.run.fold().budget_stop().is_some() && drained_beside.is_none() {
                drained_beside = Some(view.invoking.clone());
                return Some(Release::Append(Box::new(planted_settlement(
                    TaskKey(1),
                    SettlementTransition::Failed {
                        halts_run: true,
                        reason: "the drained settlement halts".to_owned(),
                    },
                ))));
            }
            released(view, |invocation| attempt_key(invocation) == Some(0))
        }),
    );
    let progress = drive(&mut wide, Some(&mut scheduler));
    drop(scheduler);
    let beside = drained_beside.expect("the budget stop was recorded with pipelines live");
    assert!(
        beside.contains(&gamma),
        "gamma's worker was inside the Runner when beta's halting settlement was drained after \
         the stop: {beside:?}"
    );
    let endings = runner.endings();
    assert!(
        endings.contains(&(gamma.clone(), Ending::Cancelled)),
        "the halt the drained settlement records converts the drain: gamma's live worker is \
         cancelled through the Runner, not run on: {endings:?}; the command ended {progress:?}"
    );
    assert_eq!(
        outcome_of(&progress.expect("the closure ends the run")),
        RunOutcome::Halted
    );
    let events = wide.env.durable_events();
    let kinds = kinds_of(&events);
    let stop = position(&kinds, "budget_exceeded", 0);
    let interrupted: Vec<TaskKey> = events[stop..]
        .iter()
        .filter_map(|event| match &event.body {
            TopologyEventBody::AttemptInterrupted { data } => Some(data.key),
            _ => None,
        })
        .collect();
    assert_eq!(
        interrupted,
        vec![TaskKey(2)],
        "the closure ran as Halted from step (2) and settled gamma's attempt interrupted: \
         {kinds:?}"
    );
    assert!(
        !kinds.iter().any(|kind| matches!(
            *kind,
            "merge_prepared" | "merge_verification_started" | "task_merged"
        )),
        "nothing was published: {kinds:?}"
    );
    let TopologyEventBody::RunFinished { data } = &events.last().expect("an end").body else {
        panic!("the run ended: {kinds:?}");
    };
    assert_eq!(
        (data.outcome.clone(), data.halted_at),
        (RunOutcome::Halted, Some(TaskKey(1))),
        "halt outranks budget: the run finished Halted at beta, never BudgetExceeded"
    );
    assert!(wide.run.invocations_balance());
    replay_equals_live(&wide);
}

pub(super) fn a_verifications_review_spend_is_charged_before_the_next_selection() {
    let tasks = [
        WideTask::independent("t0"),
        WideTask::independent("t1"),
        WideTask::independent("t2"),
        WideTask::independent("t3"),
        WideTask::independent("t4"),
    ];
    let mut wide = Wide::started_under(
        "coordinator-verification-spend",
        &tasks,
        3,
        WidePlans::default(),
        holding(&tasks, &[]),
        crate::engine::topology::select::Ceiling {
            run_usd: Some(1.6),
            task_usd: None,
        },
    );
    let runner = std::sync::Arc::clone(&wide.env.runner);
    let mut arrived_before_t3: Option<bool> = None;
    let mut scheduler = Scheduler::scripted(
        &runner,
        Box::new(|view: &Quiescent<'_>| {
            let merges = count(view.run.events(), "task_merged");
            let verifying = view.run.fold().transaction().is_some();
            if !verifying {
                return released(view, |invocation| {
                    attempt_key(invocation) == Some(if merges == 0 { 0 } else { 1 })
                });
            }
            released(view, |invocation| worker(invocation) == Some(TaskKey(2)))
                .or_else(|| {
                    released(view, |invocation| {
                        attempt_key(invocation) == Some(3)
                            && matches!(
                                role_of(invocation),
                                Some(AttemptRole::Worker | AttemptRole::Gate(_))
                            )
                    })
                })
                .or_else(|| {
                    released(view, |invocation| {
                        matches!(invocation, InvocationId::Sequence { .. })
                    })
                })
                .or_else(|| {
                    if arrived_before_t3.is_none() {
                        arrived_before_t3 = Some(!view.live.iter().any(|(_, identity)| {
                            matches!(identity, Identity::Verification { .. })
                        }));
                    }
                    released(view, |invocation| attempt_key(invocation) == Some(3))
                })
                .or_else(|| released(view, |invocation| attempt_key(invocation) == Some(2)))
        }),
    );
    let progress = drive(&mut wide, Some(&mut scheduler)).expect("the budget stop ends the run");
    drop(scheduler);
    assert_eq!(
        arrived_before_t3,
        Some(true),
        "the verification's completion had arrived while t2's gate snapshot kept `verify` \
         waiting, before t3 settled"
    );
    assert_eq!(outcome_of(&progress), RunOutcome::BudgetExceeded);
    let events = wide.env.durable_events();
    let kinds = kinds_of(&events);
    let stop = position(&kinds, "budget_exceeded", 0);
    assert!(
        !events.iter().any(|event| matches!(&event.body,
            TopologyEventBody::TaskDispatched { data } if data.key == TaskKey(4))),
        "t4 was never dispatched: the verification's review spend counted at the selection \
         t3's settlement opened, before `verify` returned: {kinds:?}"
    );
    assert!(
        position(&kinds, "candidate_prepared", 2) < stop
            && stop < position(&kinds, "merge_prepared", 1),
        "the stop came after t3 settled and before the verification's terminal: {kinds:?}"
    );
}
