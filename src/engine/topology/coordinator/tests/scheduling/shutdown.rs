#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::super::*;

pub(super) fn a_shutdown_cancels_every_live_pipeline_and_ends_the_command_resumably() {
    let tasks = three();
    let runner = holding(&tasks, &[]);
    let mut wide = Wide::started_with(
        "coordinator-shutdown",
        &tasks,
        3,
        WidePlans::default(),
        runner,
    );
    let runner = std::sync::Arc::clone(&wide.env.runner);
    let mut granted: Option<Vec<InvocationId>> = None;
    let mut scheduler = Scheduler::scripted(
        &runner,
        Box::new(|view: &Quiescent<'_>| {
            if granted.is_some() {
                return None;
            }
            assert_eq!(view.live.len(), 3, "three pipelines are in flight");
            granted = Some(view.invoking.clone());
            assert!(view.injector.inject(ToCoordinator::Shutdown));
            Some(Release::Injected)
        }),
    );
    let error = drive(&mut wide, Some(&mut scheduler)).expect_err("a shutdown ends the command");
    drop(scheduler);
    assert!(error.to_string().contains("shut down"), "{error}");
    let events = wide.env.durable_events();
    let kinds = kinds_of(&events);
    assert_eq!(
        kinds.last(),
        Some(&"attempt_started"),
        "nothing is settled or appended by a shutdown: {kinds:?}"
    );
    let mut granted = granted.expect("the shutdown was injected at a quiescent point");
    granted.sort();
    assert_eq!(
        granted.iter().filter_map(worker).collect::<Vec<_>>(),
        vec![TaskKey(0), TaskKey(1), TaskKey(2)],
        "at the shutdown every live pipeline's worker was granted, and nothing else was"
    );
    let mut endings = wide.env.runner.endings();
    endings.sort_by(|left, right| left.0.cmp(&right.0));
    assert_eq!(
        endings,
        granted
            .iter()
            .map(|invocation| (
                invocation.clone(),
                crate::engine::topology::scaffold::Ending::Cancelled
            ))
            .collect::<Vec<_>>(),
        "a shutdown \"cancels/releases granted and non-slotted invocations after \
         termination\": every granted worker's process had started and was terminated as a \
         cancellation"
    );
    let ledger = wide.run.broker_mut().invocations();
    assert_eq!(
        (
            ledger.registered(),
            ledger.cancelled(),
            ledger.completed(),
            ledger.duplicates()
        ),
        (3, 3, 0, 0),
        "and each was released once, as a cancellation, when its pipeline reported the end \
         of the process: a release before the termination would make that report a counted \
         duplicate"
    );
    assert_eq!(wide.run.discarded(), 3, "and every completion discarded");
    assert!(wide.run.invocations_balance(), "{:?}", wide.run.warnings());
    replay_equals_live(&wide);
}

pub(super) fn a_shutdown_releases_each_invocation_once_whether_pending_unstarted_running_or_finished()
 {
    let tasks = [
        WideTask::independent("alpha"),
        WideTask::independent("beta"),
        WideTask::independent("gamma"),
        WideTask::independent("delta"),
    ];
    let worker_of =
        |key: u32| AttemptIdentities::new(TaskKey(key), GenerationId(0), AttemptNumber(1)).worker();
    let (unstarted, running, finished, pending) =
        (worker_of(0), worker_of(1), worker_of(2), worker_of(3));
    let runner = holding(&tasks, &[]);
    runner.bar(unstarted.clone());
    let mut wide = Wide::started_with(
        "coordinator-shutdown-positions",
        &tasks,
        4,
        WidePlans::default(),
        runner,
    );
    let runner = std::sync::Arc::clone(&wide.env.runner);
    let mut granted: Option<Vec<InvocationId>> = None;
    let mut scheduler = Scheduler::scripted(
        &runner,
        Box::new(|view: &Quiescent<'_>| {
            if granted.is_some() {
                return None;
            }
            granted = Some(view.invoking.clone());
            runner
                .release(&finished, BOUND)
                .unwrap_or_else(|error| panic!("finishing `{finished}`: {error}"));
            assert!(view.injector.inject(ToCoordinator::Shutdown));
            Some(Release::Injected)
        }),
    );
    let mut hooks = wide.env.hooks();
    let pipelines =
        wide.env
            .pipelines_limited(crate::engine::topology::scaffold::SlotLimitsOf::Exactly(
                3, 3,
            ));
    let error = wide
        .run
        .run_concurrently(
            &wide.env.seams(),
            &pipelines,
            &mut hooks,
            Some(&mut scheduler),
        )
        .expect_err("a shutdown ends the command");
    drop(scheduler);
    assert!(error.to_string().contains("shut down"), "{error}");
    let mut granted = granted.expect("the shutdown was injected at a quiescent point");
    granted.sort();
    assert_eq!(
        granted,
        vec![unstarted.clone(), running.clone(), finished.clone()],
        "three agent slots: three workers granted and the fourth pending at the shutdown"
    );

    let mut endings = wide.env.runner.endings();
    endings.sort_by(|left, right| left.0.cmp(&right.0));
    assert_eq!(
        endings,
        vec![
            (
                unstarted.clone(),
                crate::engine::topology::scaffold::Ending::CancelledBeforeStart
            ),
            (
                running.clone(),
                crate::engine::topology::scaffold::Ending::Cancelled
            ),
            (
                finished.clone(),
                crate::engine::topology::scaffold::Ending::Completed
            ),
        ],
        "the granted worker whose process had not started was cancelled before it started, \
         the running one was terminated, the one that had finished completed, and the pending \
         one was never handed to the runner"
    );
    let started: Vec<InvocationId> = wide
        .env
        .runner
        .ran()
        .into_iter()
        .map(|ran| ran.invocation)
        .collect();
    assert_eq!(
        started,
        vec![running, finished],
        "no process of the unstarted or the pending worker ever started"
    );
    let ledger = wide.run.broker_mut().invocations();
    assert!(
        ledger.settled(&pending) && ledger.settled(&unstarted),
        "the pending request was withdrawn and the unstarted grant released"
    );
    assert_eq!(
        (
            ledger.registered(),
            ledger.completed(),
            ledger.cancelled(),
            ledger.duplicates()
        ),
        (4, 1, 3, 0),
        "each registration was released exactly once: the finished one as a completion, the \
         pending, unstarted and running ones as cancellations"
    );
    assert!(ledger.balances(), "no registration or slot is left held");
    assert_eq!(wide.run.discarded(), 4, "every completion discarded");
    let events = wide.env.durable_events();
    let kinds = kinds_of(&events);
    assert!(
        count(&events, "attempt_charged") == 1
            && kinds.ends_with(&["attempt_started", "attempt_charged"]),
        "a shutdown settles nothing and appends one charge: {kinds:?}"
    );
    assert!(
        matches!(events.last().map(|event| &event.body),
            Some(TopologyEventBody::AttemptCharged { data })
                if data.key == TaskKey(2)
                    && data.generation == GenerationId(0)
                    && data.attempt == AttemptNumber(1)),
        "it is the finished worker's: {:?}",
        events.last()
    );
    replay_equals_live(&wide);
}

pub(super) fn a_shutdown_with_pipelines_in_flight_is_settled_by_the_next_resume_whose_ledgers_start_empty()
 {
    let tasks = three();
    let mut wide = Wide::durable(
        "coordinator-shutdown-resume",
        &tasks,
        3,
        WidePlans::default(),
        holding(&tasks, &[]),
    );
    let runner = std::sync::Arc::clone(&wide.env.runner);
    let mut scheduler = shutdown_at_first_point(&runner);
    let error = drive(&mut wide, Some(&mut scheduler)).expect_err("a shutdown ends the command");
    drop(scheduler);
    assert!(error.to_string().contains("shut down"), "{error}");
    assert!(
        error
            .to_string()
            .contains("every pending request was withdrawn"),
        "{error}"
    );
    let kinds = kinds_of_log(&wide);
    assert_eq!(
        kinds
            .iter()
            .filter(|kind| **kind == "attempt_started")
            .count(),
        3,
        "{kinds:?}"
    );
    assert_eq!(
        kinds.last(),
        Some(&"attempt_started"),
        "a shutdown appends nothing"
    );
    assert_eq!(
        wide.env
            .runner
            .endings()
            .iter()
            .filter(|(_, ending)| *ending == crate::engine::topology::scaffold::Ending::Cancelled)
            .count(),
        3,
        "every granted process was terminated"
    );
    let ledger = wide.run.broker_mut().invocations();
    assert_eq!(
        (
            ledger.registered(),
            ledger.cancelled(),
            ledger.completed(),
            ledger.duplicates()
        ),
        (3, 3, 0, 0),
        "each was released once, after its termination"
    );
    assert!(ledger.balances());
    assert_eq!(
        wide.run.entitlements_held(),
        0,
        "no provisional reservation outlives it"
    );
    assert_eq!(wide.run.discarded(), 3, "every completion discarded");

    let (recovered, mut resumed) = wide
        .resume(
            "inc-2",
            holding(&tasks, &[]),
            crate::engine::topology::select::Ceiling::unlimited(),
        )
        .expect("the next process resumes the shut-down run");
    assert_eq!(
        recovered.interrupted, 3,
        "the resume settles every in-flight identity interrupted"
    );
    assert!(
        resumed.run.invocations_balance()
            && resumed.run.entitlements_held() == 0
            && resumed.run.reservations_peak() == 0
            && resumed.run.broker_duplicates() == 0,
        "the coordinator's ledgers are empty at restart"
    );
    let kinds = kinds_of_log(&resumed);
    let resumed_at = position(&kinds, "run_resumed", 0);
    assert_eq!(
        kinds[resumed_at - 3..resumed_at],
        [
            "attempt_interrupted",
            "attempt_interrupted",
            "attempt_interrupted"
        ],
        "{kinds:?}"
    );
    let runner = std::sync::Arc::clone(&resumed.env.runner);
    let mut scheduler = Scheduler::first(&runner);
    let progress = drive(&mut resumed, Some(&mut scheduler)).expect("the resumed run completes");
    drop(scheduler);
    assert_eq!(outcome_of(&progress), RunOutcome::Complete);
    assert_eq!(count(&resumed.env.durable_events(), "task_merged"), 3);
    assert!(resumed.run.invocations_balance());
    replay_equals_live(&resumed);
}
