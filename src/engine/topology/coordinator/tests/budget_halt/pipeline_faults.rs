#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::super::*;

pub(super) fn a_pipeline_error_cancels_the_others_and_ends_the_command_resumably() {
    let tasks = three();
    let base = wide_responder(&tasks, &[]);
    let runner = RecordingRunner::new().answering(Box::new(move |request| {
        if attempt_key(&request.invocation) == Some(0)
            && matches!(role_of(&request.invocation), Some(AttemptRole::Gate(_)))
        {
            return Err(crate::runner::RunnerError::unresolved(
                &request.invocation,
                UpstrokeError::Refused {
                    message: "the scaffold lost track of this gate".to_owned(),
                },
            ));
        }
        base(request)
    }));
    runner.hold();
    let mut wide = Wide::started_with(
        "coordinator-pipeline-error",
        &tasks,
        3,
        WidePlans::default(),
        runner,
    );
    let runner = std::sync::Arc::clone(&wide.env.runner);
    let mut scheduler = Scheduler::scripted(
        &runner,
        Box::new(|view: &Quiescent<'_>| {
            released(view, |invocation| attempt_key(invocation) == Some(0))
        }),
    );
    let error = drive(&mut wide, Some(&mut scheduler)).expect_err("the command ends");
    drop(scheduler);
    assert!(
        error.to_string().contains("lost track of this gate"),
        "the pipeline's own error ends the command: {error}"
    );
    let events = wide.env.durable_events();
    let kinds = kinds_of(&events);
    assert_eq!(
        count(&events, "attempt_interrupted"),
        0,
        "no live `attempt_interrupted`: recovery settles the open attempts: {kinds:?}"
    );
    assert_eq!(count(&events, "attempt_started"), 3, "{kinds:?}");
    assert!(
        count(&events, "attempt_charged") == 1
            && kinds.ends_with(&["attempt_started", "attempt_charged"]),
        "one charge was appended after the error, and nothing else: {kinds:?}"
    );
    assert!(
        matches!(events.last().map(|event| &event.body),
            Some(TopologyEventBody::AttemptCharged { data })
                if data.key == TaskKey(0)
                    && data.generation == GenerationId(0)
                    && data.attempt == AttemptNumber(1)),
        "it is alpha's, whose worker had returned: {:?}",
        events.last()
    );
    let mut cancelled: Vec<u32> = wide
        .env
        .runner
        .endings()
        .into_iter()
        .filter(|(_, ending)| *ending == crate::engine::topology::scaffold::Ending::Cancelled)
        .filter_map(|(invocation, _)| attempt_key(&invocation))
        .collect();
    cancelled.sort_unstable();
    assert_eq!(
        cancelled,
        vec![1, 2],
        "the other two workers were cancelled"
    );
    let gate = AttemptIdentities::new(TaskKey(0), GenerationId(0), AttemptNumber(1)).gate(0, 0);
    settled_but(&mut wide.run, &[gate]).unwrap_or_else(|ledger| {
        panic!(
            "the gate whose process the Runner could not establish as ended keeps its \
             registration, and every other invocation is settled once: {ledger}"
        )
    });
    replay_equals_live(&wide);
}

pub(super) fn a_panicking_pipeline_ends_the_command_with_a_defined_error() {
    let tasks = three();
    let base = wide_responder(&tasks, &[]);
    let runner = RecordingRunner::new().answering(Box::new(move |request| {
        if attempt_key(&request.invocation) == Some(1)
            && matches!(role_of(&request.invocation), Some(AttemptRole::Gate(_)))
        {
            panic!("the scaffold's gate fell over");
        }
        base(request)
    }));
    let mut wide = Wide::started_with("coordinator-panic", &tasks, 3, WidePlans::default(), runner);
    let error = drive(&mut wide, None).expect_err("the command ends");
    assert!(
        error.to_string().contains("a pipeline panicked"),
        "the panic became the pipeline's completion: {error}"
    );
    let gate = AttemptIdentities::new(TaskKey(1), GenerationId(0), AttemptNumber(1)).gate(0, 0);
    settled_but(&mut wide.run, &[gate]).unwrap_or_else(|ledger| {
        panic!(
            "the gate the panic unwound through never reported its end, so it keeps its \
             registration, and every other invocation is settled once: {ledger}"
        )
    });
}

pub(super) fn an_unresolved_end_keeps_its_pair_and_no_waiting_invocation_starts_on_it() {
    let tasks = [
        WideTask::independent("alpha"),
        WideTask::independent("beta"),
    ];
    let alpha = AttemptIdentities::new(TaskKey(0), GenerationId(0), AttemptNumber(1)).worker();
    let beta = AttemptIdentities::new(TaskKey(1), GenerationId(0), AttemptNumber(1)).worker();
    let base = wide_responder(&tasks, &[]);
    let lost = alpha.clone();
    let runner = RecordingRunner::new().answering(Box::new(move |request| {
        if request.invocation == lost {
            return Err(crate::runner::RunnerError::unresolved(
                &request.invocation,
                UpstrokeError::Refused {
                    message: "the scaffold stopped supervising alpha's worker and could not \
                              establish that it ended"
                        .to_owned(),
                },
            ));
        }
        base(request)
    }));
    runner.hold();
    let mut wide = Wide::started_with(
        "coordinator-unresolved-pair",
        &tasks,
        2,
        WidePlans::default(),
        runner,
    );
    let runner = std::sync::Arc::clone(&wide.env.runner);
    let mut scheduler = Scheduler::scripted(
        &runner,
        Box::new(|view: &Quiescent<'_>| {
            released(view, |invocation| worker(invocation) == Some(TaskKey(0)))
        }),
    );
    let mut hooks = wide.env.hooks();
    let pipelines =
        wide.env
            .pipelines_limited(crate::engine::topology::scaffold::SlotLimitsOf::Exactly(
                1, 1,
            ));
    let error = wide
        .run
        .run_concurrently(
            &wide.env.seams(),
            &pipelines,
            &mut hooks,
            Some(&mut scheduler),
        )
        .expect_err("an unresolved process ends the command");
    drop(scheduler);
    assert!(
        !wide
            .env
            .runner
            .ran()
            .iter()
            .any(|ran| ran.invocation == beta),
        "beta's worker never started on the pair alpha's unresolved process holds: {:?}",
        wide.env.runner.endings()
    );
    let message = error.to_string();
    assert!(
        message.contains("could not establish that it ended"),
        "the command ends with alpha's own error: {message}"
    );
    let events = wide.env.durable_events();
    assert_eq!(
        kinds_of(&events).last(),
        Some(&"attempt_started"),
        "nothing is appended for either attempt: {:?}",
        kinds_of(&events)
    );
    settled_but(&mut wide.run, std::slice::from_ref(&alpha)).unwrap_or_else(|ledger| {
        panic!("alpha's worker keeps its registration and its pair, beta's request is withdrawn: {ledger}")
    });
    replay_equals_live(&wide);
}

pub(super) fn an_unreported_end_keeps_its_pair_and_no_waiting_invocation_starts_on_it() {
    let tasks = [
        WideTask::independent("alpha"),
        WideTask::independent("beta"),
    ];
    let alpha = AttemptIdentities::new(TaskKey(0), GenerationId(0), AttemptNumber(1)).worker();
    let beta = AttemptIdentities::new(TaskKey(1), GenerationId(0), AttemptNumber(1)).worker();
    let runner = holding(&tasks, &[]);
    runner.panic_when_released(alpha.clone());
    let mut wide = Wide::started_with(
        "coordinator-unreported-end",
        &tasks,
        2,
        WidePlans::default(),
        runner,
    );
    let runner = std::sync::Arc::clone(&wide.env.runner);
    let mut scheduler = Scheduler::scripted(
        &runner,
        Box::new(|view: &Quiescent<'_>| {
            released(view, |invocation| worker(invocation) == Some(TaskKey(0)))
        }),
    );
    let mut hooks = wide.env.hooks();
    let pipelines =
        wide.env
            .pipelines_limited(crate::engine::topology::scaffold::SlotLimitsOf::Exactly(
                1, 1,
            ));
    let error = wide
        .run
        .run_concurrently(
            &wide.env.seams(),
            &pipelines,
            &mut hooks,
            Some(&mut scheduler),
        )
        .expect_err("the panic ends the command");
    drop(scheduler);
    assert!(
        !wide
            .env
            .runner
            .ran()
            .iter()
            .any(|ran| ran.invocation == beta),
        "beta's worker never started on the pair alpha's unreported invocation holds: {:?}",
        wide.env.runner.endings()
    );
    let message = error.to_string();
    assert!(
        message.contains("a pipeline panicked") && message.contains("fell over"),
        "alpha's own completion ends the command: {message}"
    );
    settled_but(&mut wide.run, std::slice::from_ref(&alpha)).unwrap_or_else(|ledger| {
        panic!("alpha's worker keeps its registration and its pair, beta's request is withdrawn: {ledger}")
    });
    replay_equals_live(&wide);
}

pub(super) fn a_fatal_verification_completion_interrupts_on_receipt_without_waiting_for_the_snapshots()
 {
    let tasks = [
        WideTask::independent("alpha"),
        WideTask::independent("beta"),
        WideTask::independent("gamma"),
    ];
    let plans = WidePlans {
        panic_verifying: true,
        ..WidePlans::default()
    };
    let mut wide = Wide::started_with(
        "coordinator-fatal-verification",
        &tasks,
        3,
        plans,
        holding(&tasks, &[]),
    );
    let runner = std::sync::Arc::clone(&wide.env.runner);
    let mut waited_after_arrival: Vec<Vec<InvocationId>> = Vec::new();
    let mut scheduler = Scheduler::scripted(
        &runner,
        Box::new(|view: &Quiescent<'_>| {
            let verifying = view.run.fold().transaction().is_some();
            let verification_live = view
                .live
                .iter()
                .any(|(_, identity)| matches!(identity, Identity::Verification { .. }));
            if verifying && !verification_live {
                waited_after_arrival.push(view.invoking.clone());
            }
            if count(view.run.events(), "task_merged") == 0 {
                return released(view, |invocation| attempt_key(invocation) == Some(0));
            }
            released(view, |invocation| worker(invocation) == Some(TaskKey(2)))
                .or_else(|| released(view, |invocation| attempt_key(invocation) == Some(1)))
                .or_else(|| released(view, |invocation| attempt_key(invocation) == Some(2)))
        }),
    );
    let error = drive(&mut wide, Some(&mut scheduler)).expect_err("the panic ends the command");
    drop(scheduler);
    assert!(
        waited_after_arrival.is_empty(),
        "the coordinator never waited, with the fatal completion received, for gamma's \
         snapshot to drain: it waited at {waited_after_arrival:?}"
    );
    let message = error.to_string();
    assert!(
        message.contains("a pipeline panicked") && message.contains("fell over"),
        "the verification's own error ends the command: {message}"
    );
    let review =
        AttemptIdentities::new(TaskKey(2), GenerationId(0), AttemptNumber(1)).review_pass(0, 0);
    assert!(
        wide.env
            .runner
            .endings()
            .contains(&(review, crate::engine::topology::scaffold::Ending::Cancelled)),
        "gamma's review, held when the panic arrived, was cancelled: {:?}",
        wide.env.runner.endings()
    );
    let events = wide.env.durable_events();
    assert!(
        kinds_of(&events).ends_with(&["merge_verification_started", "attempt_charged"]),
        "one event is appended after the verification started: {:?}",
        kinds_of(&events)
    );
    assert!(
        matches!(events.last().map(|event| &event.body),
            Some(TopologyEventBody::AttemptCharged { data })
                if data.key == TaskKey(2)
                    && data.generation == GenerationId(0)
                    && data.attempt == AttemptNumber(1)
                    && data.cost_usd.is_some()
                    && data.reviews.is_empty()),
        "it charges gamma's attempt its worker's price, and no pass, since its review was \
         cancelled: {:?}",
        events.last()
    );
    assert!(wide.run.invocations_balance(), "{:?}", wide.run.warnings());
    replay_equals_live(&wide);
}
