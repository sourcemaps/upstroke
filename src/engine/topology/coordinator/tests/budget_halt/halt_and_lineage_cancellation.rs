#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::super::*;

pub(super) fn a_halt_whose_cancelled_process_is_unresolved_ends_the_command_without_closing() {
    let mut wide = durable_halting_on_gamma("coordinator-halt-unresolved");
    let beta = AttemptIdentities::new(TaskKey(1), GenerationId(0), AttemptNumber(1)).worker();
    wide.env.runner.unresolved_when_cancelled(beta.clone());
    let runner = std::sync::Arc::clone(&wide.env.runner);
    let mut scheduler = gamma_first(&runner);
    let error = drive(&mut wide, Some(&mut scheduler))
        .expect_err("closure is not entered over a process that may still run");
    drop(scheduler);
    let message = error.to_string();
    assert!(
        message.contains(&beta.render()) && message.contains("did not establish"),
        "the command ends naming the unresolved invocation: {message}"
    );
    let kinds = kinds_of_log(&wide);
    assert_eq!(
        kinds.last(),
        Some(&"question_answered"),
        "no terminal is appended and nothing is scrubbed over it: {kinds:?}"
    );
    let slot = crate::engine::topology::dispatch::task_slot(TaskKey(1), GenerationId(0));
    assert!(
        wide.env.fixture.manager.slot_path(&slot).exists(),
        "beta's worktree was left for the next process"
    );
    assert!(
        wide.env.runner.endings().contains(&(
            beta,
            crate::engine::topology::scaffold::Ending::CancelledUnresolved
        )),
        "{:?}",
        wide.env.runner.endings()
    );
    let (recovered, resumed) = finish_resumed_halted(wide, "unresolved");
    assert_eq!(recovered.interrupted, 2);
    ends_once_halted(&resumed, "unresolved");
}

pub(super) fn a_closure_never_settles_in_flight_work_its_coordinator_did_not_cancel() {
    use crate::topology::events::SettlementTransition;
    let tasks = three();
    let mut wide = Wide::durable(
        "coordinator-unvouched",
        &tasks,
        3,
        WidePlans::default(),
        holding(&tasks, &[]),
    );
    let runner = std::sync::Arc::clone(&wide.env.runner);
    let mut scheduler = shutdown_at_first_point(&runner);
    drive(&mut wide, Some(&mut scheduler)).expect_err("three attempts in flight, shut down");
    drop(scheduler);
    let mut hooks = wide.env.hooks();
    let seams = wide.env.seams();
    wide.run
        .emit(
            planted_settlement(
                TaskKey(0),
                SettlementTransition::Failed {
                    halts_run: true,
                    reason: "a halting settlement".to_owned(),
                },
            ),
            &seams,
            &mut hooks,
        )
        .expect("the fold takes the halting settlement");
    let before = std::fs::read(&wide.env.log).expect("the log");

    let pipelines = wide.env.pipelines();
    let error = wide
        .run
        .run_concurrently(&seams, &pipelines, &mut hooks, None)
        .expect_err("a coordinator that cancelled nothing vouches for nothing");
    let message = error.to_string();
    assert!(
        message.contains("no pipeline of this process was cancelled for")
            && message.contains("task k1 generation 0 is in flight")
            && message.contains("task k2 generation 0 is in flight")
            && message.contains("nothing was appended"),
        "{message}"
    );
    assert_eq!(
        std::fs::read(&wide.env.log).expect("the log"),
        before,
        "nothing was appended"
    );

    let (recovered, resumed) = finish_resumed_halted(wide, "unvouched");
    assert_eq!(
        recovered.interrupted, 2,
        "the next process's recovery settles what no live coordinator vouched for"
    );
    let events = resumed.env.durable_events();
    assert_eq!(count(&events, "run_finished"), 1);
    replay_equals_live(&resumed);
}

pub(super) fn a_declined_embedded_question_stops_the_verification_its_lineage_had_started() {
    let tasks = [
        WideTask::independent("alpha"),
        WideTask::independent("beta"),
        WideTask::independent("gamma"),
    ];
    let armed = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let mut wide = Wide::started_with(
        "coordinator-declined-verification",
        &tasks,
        3,
        WidePlans::default(),
        holding(&tasks, &[]),
    );
    wide.env.answers = std::sync::Arc::new(DecliningOnceArmed(std::sync::Arc::clone(&armed)));
    let runner = std::sync::Arc::clone(&wide.env.runner);
    let arming = std::sync::Arc::clone(&armed);
    let mut planted: Option<Vec<TopologyEventBody>> = None;
    let mut scheduler = Scheduler::scripted(
        &runner,
        Box::new(move |view: &Quiescent<'_>| {
            if count(view.run.events(), "task_merged") == 0 {
                return released(view, |invocation| attempt_key(invocation) == Some(0));
            }
            let verifying = view
                .live
                .iter()
                .any(|(_, identity)| matches!(identity, Identity::Verification { .. }));
            if verifying && planted.is_none() {
                let source = view
                    .run
                    .fold()
                    .transaction()
                    .map(|open| open.candidate.clone())
                    .expect("beta's candidate is being verified");
                planted = Some(sibling_parked_on(view.run, TaskKey(1), source));
            }
            if let Some(events) = planted.as_mut() {
                if !events.is_empty() {
                    return Some(Release::Append(Box::new(events.remove(0))));
                }
                arming.store(true, std::sync::atomic::Ordering::SeqCst);
                return released(view, |invocation| attempt_key(invocation) == Some(2)).or_else(
                    || {
                        released(view, |invocation| {
                            matches!(invocation, InvocationId::Sequence { .. })
                        })
                    },
                );
            }
            released(view, |invocation| attempt_key(invocation) == Some(1)).or_else(|| {
                released(view, |invocation| {
                    matches!(invocation, InvocationId::Sequence { .. })
                })
            })
        }),
    );
    let progress = drive(&mut wide, Some(&mut scheduler))
        .expect("the decline fails beta's lineage and the run goes on to its end");
    drop(scheduler);
    assert_eq!(outcome_of(&progress), RunOutcome::Complete);
    let events = wide.env.durable_events();
    let kinds = kinds_of(&events);
    let decline = position(&kinds, "question_answered", 0);
    let first = SequenceId(1);
    cancelled_terminal_after(&events, decline, first, LINEAGE_CANCELLED);
    let gate = SequenceIdentities::new(first).gate(0, 0);
    assert!(
        wide.env
            .runner
            .endings()
            .contains(&(gate, crate::engine::topology::scaffold::Ending::Cancelled)),
        "the verification's gate, held when the decline was ingested, was cancelled: {:?}",
        wide.env.runner.endings()
    );
    assert!(
        wide.run.warnings().iter().any(|warning| {
            warning.contains("was cancelled: a decline, or a failed settlement, failed its lineage")
        }),
        "{:?}",
        wide.run.warnings()
    );
    assert_eq!(
        count(&events, "task_merged"),
        2,
        "alpha and gamma merge; beta's lineage failed: {kinds:?}"
    );
    assert!(wide.run.invocations_balance(), "{:?}", wide.run.warnings());
    replay_equals_live(&wide);
}

pub(super) fn a_declined_embedded_question_stops_a_running_sibling_attempt() {
    let tasks = [
        WideTask::independent("alpha"),
        WideTask::independent("beta"),
    ];
    let armed = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let mut wide = Wide::started_with(
        "coordinator-declined-sibling",
        &tasks,
        2,
        WidePlans::default(),
        holding(&tasks, &[]),
    );
    wide.env.answers = std::sync::Arc::new(DecliningOnceArmed(std::sync::Arc::clone(&armed)));
    let runner = std::sync::Arc::clone(&wide.env.runner);
    let arming = std::sync::Arc::clone(&armed);
    let head = wide.env.head(&wide.run);
    let mut planted: Option<Vec<TopologyEventBody>> = None;
    let mut scheduler = Scheduler::scripted(
        &runner,
        Box::new(move |view: &Quiescent<'_>| {
            let beta_held = view
                .invoking
                .iter()
                .any(|invocation| worker(invocation) == Some(TaskKey(1)));
            if beta_held && planted.is_none() {
                let source = CandidateRef {
                    key: TaskKey(1),
                    generation: GenerationId(0),
                    commit_sha: crate::topology::events::CommitSha(head.clone()),
                    candidate_ref: crate::topology::events::GitRef(
                        "refs/upstroke/planted/sibling-source".to_owned(),
                    ),
                };
                planted = Some(sibling_parked_on(view.run, TaskKey(1), source));
            }
            if let Some(events) = planted.as_mut() {
                if !events.is_empty() {
                    return Some(Release::Append(Box::new(events.remove(0))));
                }
                arming.store(true, std::sync::atomic::Ordering::SeqCst);
            }
            released(view, |invocation| attempt_key(invocation) == Some(0))
                .or_else(|| released(view, |invocation| attempt_key(invocation) == Some(1)))
                .or_else(|| {
                    released(view, |invocation| {
                        matches!(invocation, InvocationId::Sequence { .. })
                    })
                })
        }),
    );
    let progress = drive(&mut wide, Some(&mut scheduler))
        .expect("the decline fails beta's lineage and the run goes on to its end");
    drop(scheduler);
    assert_eq!(outcome_of(&progress), RunOutcome::Complete);
    let beta = AttemptIdentities::new(TaskKey(1), GenerationId(0), AttemptNumber(1));
    assert!(
        wide.env.runner.endings().contains(&(
            beta.worker(),
            crate::engine::topology::scaffold::Ending::Cancelled
        )),
        "beta's worker, held when the decline was ingested, was cancelled: {:?}",
        wide.env.runner.endings()
    );
    assert!(
        !wide
            .env
            .runner
            .ran()
            .iter()
            .any(|ran| attempt_key(&ran.invocation) == Some(1) && ran.invocation != beta.worker()),
        "no gate or review of beta's closed generation ever started: {:?}",
        wide.env.runner.endings()
    );
    let events = wide.env.durable_events();
    assert!(
        !events.iter().any(|event| matches!(&event.body,
            TopologyEventBody::CandidatePrepared { data } if data.key == TaskKey(1))),
        "beta's late result was never settled: {:?}",
        kinds_of(&events)
    );
    assert_eq!(count(&events, "task_merged"), 1, "{:?}", kinds_of(&events));
    let report =
        crate::engine::RunReport::from_topology(wide.run.fold(), wide.run.events(), Vec::new());
    let unpriced: Vec<_> = report
        .tasks
        .iter()
        .filter(|task| task.cost_incomplete() || task.review_cost_incomplete)
        .collect();
    let [task] = unpriced.as_slice() else {
        panic!("beta alone has a cost nobody knows: {report:#?}");
    };
    assert_eq!(task.id, "beta");
    let [record] = task.attempts.as_slice() else {
        panic!("beta's cancelled attempt has one row: {report:#?}");
    };
    assert_eq!(
        (
            record.attempt,
            record.cost_usd,
            record.reviews.len(),
            record.failure.as_ref().map(|failure| failure.kind),
        ),
        (1, None, 0, Some(crate::ladder::FailureKind::Interrupted)),
        "{report:#?}"
    );
    assert!(
        report.total_is_floor(),
        "beta's worker had started, so the total is a lower bound: {report:#?}"
    );
    assert!(wide.run.invocations_balance(), "{:?}", wide.run.warnings());
    replay_equals_live(&wide);
}

pub(super) fn a_halt_answers_a_request_its_intake_still_buffers() {
    bounded("the halted run", || {
        let tasks = [
            WideTask::independent("alpha"),
            WideTask::independent("beta"),
        ];
        let armed = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let runner = RecordingRunner::new().answering(
            crate::engine::topology::scaffold::wide_responder_asking(&tasks, &[], &[0]),
        );
        runner.hold();
        let mut wide = Wide::started_with(
            "coordinator-halt-buffered",
            &tasks,
            2,
            WidePlans::default(),
            runner,
        );
        halting(&mut wide.env);
        wide.env.answers = std::sync::Arc::new(DecliningOnceArmed(std::sync::Arc::clone(&armed)));
        let runner = std::sync::Arc::clone(&wide.env.runner);
        let mut scheduler = Scheduler::scripted(
            &runner,
            Box::new(move |view: &Quiescent<'_>| {
                let parked = view
                    .run
                    .fold()
                    .open_questions()
                    .is_some_and(|open| !open.is_empty());
                if !parked {
                    return released(view, |invocation| worker(invocation) == Some(TaskKey(0)));
                }
                armed.store(true, std::sync::atomic::Ordering::SeqCst);
                released(view, |invocation| attempt_key(invocation) == Some(1))
            }),
        );
        let progress = drive(&mut wide, Some(&mut scheduler)).expect("the halt ends the run");
        drop(scheduler);
        assert_eq!(outcome_of(&progress), RunOutcome::Halted);
        let events = wide.env.durable_events();
        let kinds = kinds_of(&events);
        assert_eq!(
            count(&events, "attempt_interrupted"),
            1,
            "beta, whose snapshot request was buffered when the halt cancelled it, is settled \
             interrupted: {kinds:?}"
        );
        assert!(wide.run.invocations_balance(), "{:?}", wide.run.warnings());
        replay_equals_live(&wide);
    });
}
