#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::super::*;

fn deferring_alpha(tasks: &[WideTask], asking: &[u32]) -> RecordingRunner {
    let base = crate::engine::topology::scaffold::wide_responder_asking(tasks, &[], asking);
    let runner = RecordingRunner::new().answering(Box::new(move |request| {
        if let InvocationId::Attempt {
            key: TaskKey(0),
            generation: GenerationId(0),
            role: AttemptRole::ReviewPass(_),
            ..
        } = &request.invocation
        {
            return Err(crate::runner::RunnerError::new(
                &request.invocation,
                crate::error::ProcessFate::Gone,
                UpstrokeError::Refused {
                    message: "the scaffold's reviewer pool is unavailable".to_owned(),
                },
            ));
        }
        base(request)
    }));
    runner.hold();
    runner
}

pub(super) fn run_finished_halted_and_budget_exceeded_accepted_with_deferred_items_at_width_three()
{
    let tasks = three();
    let mut wide = Wide::durable_under(
        "coordinator-deferred-budget",
        &tasks,
        3,
        WidePlans::default(),
        deferring_alpha(&tasks, &[]),
        crate::engine::topology::select::Ceiling {
            run_usd: Some(0.6),
            task_usd: None,
        },
    );
    let runner = std::sync::Arc::clone(&wide.env.runner);
    let mut scheduler = Scheduler::scripted(
        &runner,
        Box::new(|view: &Quiescent<'_>| {
            released(view, |invocation| attempt_key(invocation) == Some(0))
                .or_else(|| released(view, |invocation| attempt_key(invocation) == Some(1)))
        }),
    );
    let progress = drive(&mut wide, Some(&mut scheduler)).expect("the budget stop ends the run");
    drop(scheduler);
    assert_eq!(outcome_of(&progress), RunOutcome::BudgetExceeded);
    assert_eq!(
        wide.run.fold().task_state(TaskKey(0)),
        Some(crate::topology::fold::TaskState::Deferred),
        "alpha's outage deferred it, and the deferral never blocked the budget-driven end"
    );
    let kinds = kinds_of_log(&wide);
    assert!(
        !kinds.contains(&"defer_wait_elapsed"),
        "no backoff is waited while pipelines are live or once the run is ending: {kinds:?}"
    );
    assert_eq!(
        kinds[position(&kinds, "budget_exceeded", 0)..]
            .iter()
            .filter(|kind| **kind == "candidate_prepared")
            .count(),
        1,
        "gamma drained after the stop: {kinds:?}"
    );

    let (recovered, mut resumed) = wide
        .resume(
            "inc-2",
            RecordingRunner::new().answering(wide_responder(&tasks, &[])),
            crate::engine::topology::select::Ceiling::unlimited(),
        )
        .expect("a budget-stopped run resumes");
    assert_eq!(recovered.interrupted, 0);
    assert!(recovered.resumed.budget_stop_cleared);
    assert_eq!(
        resumed.run.fold().task_state(TaskKey(0)),
        Some(crate::topology::fold::TaskState::Pending),
        "`run_resumed` woke the deferred task"
    );
    let progress = drive(&mut resumed, None).expect("the resumed run completes");
    assert_eq!(outcome_of(&progress), RunOutcome::Complete);
    assert_eq!(count(&resumed.env.durable_events(), "task_merged"), 3);
    replay_equals_live(&resumed);

    let mut wide = Wide::started_with(
        "coordinator-deferred-halt",
        &tasks,
        3,
        WidePlans::default(),
        deferring_alpha(&tasks, &[2]),
    );
    halting(&mut wide.env);
    let runner = std::sync::Arc::clone(&wide.env.runner);
    let mut scheduler = Scheduler::scripted(
        &runner,
        Box::new(|view: &Quiescent<'_>| {
            released(view, |invocation| attempt_key(invocation) == Some(0))
                .or_else(|| released(view, |invocation| worker(invocation) == Some(TaskKey(2))))
        }),
    );
    let mut recording = Recording::over(&wide);
    let pipelines = wide.env.pipelines();
    let progress = wide
        .run
        .run_concurrently(
            &wide.env.seams(),
            &pipelines,
            &mut recording,
            Some(&mut scheduler),
        )
        .expect("the halt ends the run");
    drop(scheduler);
    assert_eq!(outcome_of(&progress), RunOutcome::Halted);
    let (_, before_end) = &recording.folds[recording.folds.len() - 2];
    assert_eq!(
        before_end.task_state(TaskKey(0)),
        Some(crate::topology::fold::TaskState::Deferred)
    );
    assert!(
        ending_as(before_end, RunOutcome::Halted).is_ok(),
        "Halted is accepted with a deferred task present, which is void with the run"
    );
    let events = wide.env.durable_events();
    let kinds = kinds_of(&events);
    let halted = position(&kinds, "question_answered", 0);
    assert_eq!(
        &kinds[halted..],
        &["question_answered", "attempt_interrupted", "run_finished"],
        "beta, in flight, was interrupted; nothing is appended for the deferred alpha: {kinds:?}"
    );
}

pub(super) fn run_finished_complete_refused_with_queued_candidate_at_width_three() {
    let tasks = three();
    let mut wide = Wide::started_with(
        "coordinator-complete-refused-queued",
        &tasks,
        3,
        WidePlans::default(),
        holding(&tasks, &[]),
    );
    let runner = std::sync::Arc::clone(&wide.env.runner);
    let mut scheduler = Scheduler::seeded(&runner, 17);
    let mut recording = Recording::over(&wide);
    let pipelines = wide.env.pipelines();
    let progress = wide
        .run
        .run_concurrently(
            &wide.env.seams(),
            &pipelines,
            &mut recording,
            Some(&mut scheduler),
        )
        .expect("the run completes");
    drop(scheduler);
    assert_eq!(outcome_of(&progress), RunOutcome::Complete);
    let queued: Vec<&TopologyFold> = recording
        .folds
        .iter()
        .filter(|(_, fold)| fold.queue().is_some_and(|queue| !queue.is_empty()))
        .map(|(_, fold)| fold)
        .collect();
    assert!(!queued.is_empty(), "candidates were queued along the way");
    for fold in queued {
        for outcome in [RunOutcome::Complete, RunOutcome::Parked] {
            let refused = ending_as(fold, outcome.clone())
                .expect_err("a queued candidate makes the run not ending");
            assert!(refused.contains("not ending"), "{refused}");
        }
    }
    let (_, before_end) = &recording.folds[recording.folds.len() - 2];
    assert!(ending_as(before_end, RunOutcome::Complete).is_ok());
}

pub(super) fn run_finished_parked_refused_with_admissible_work_at_width_three() {
    let tasks = three();
    let runner = RecordingRunner::new().answering(
        crate::engine::topology::scaffold::wide_responder_asking(&tasks, &[], &[2]),
    );
    runner.hold();
    let mut wide = Wide::started_with(
        "coordinator-parked-refused",
        &tasks,
        3,
        WidePlans::default(),
        runner,
    );
    wide.env.adapters =
        std::sync::Arc::new(crate::engine::topology::scaffold::ScaffoldAdapters::echoing());
    let runner = std::sync::Arc::clone(&wide.env.runner);
    let mut scheduler = gamma_first(&runner);
    let mut recording = Recording::over(&wide);
    let pipelines = wide.env.pipelines();
    let progress = wide
        .run
        .run_concurrently(
            &wide.env.seams(),
            &pipelines,
            &mut recording,
            Some(&mut scheduler),
        )
        .expect("the run parks on gamma's question");
    drop(scheduler);
    assert_eq!(outcome_of(&progress), RunOutcome::Parked);
    let parked = recording
        .folds
        .iter()
        .position(|(_, fold)| fold.questions_open())
        .expect("gamma parked");
    let (_, at_park) = &recording.folds[parked];
    assert!(
        at_park.pipeline_held() >= 2,
        "alpha and beta were in flight when gamma parked"
    );
    for outcome in [RunOutcome::Parked, RunOutcome::Complete] {
        let refused = ending_as(at_park, outcome.clone())
            .expect_err("the in-flight and admissible work makes the run not ending");
        assert!(refused.contains("not ending"), "{outcome:?}: {refused}");
    }
    let events = wide.env.durable_events();
    assert_eq!(
        count(&events, "task_merged"),
        2,
        "alpha and beta ran to their merges after gamma parked"
    );
    let (_, before_end) = &recording.folds[recording.folds.len() - 2];
    assert!(ending_as(before_end, RunOutcome::Parked).is_ok());
}

pub(super) fn run_finished_parked_or_complete_refused_while_deferred_items_exist_at_width_three() {
    let tasks = three();
    let mut wide = Wide::started_with(
        "coordinator-deferred-refused",
        &tasks,
        3,
        WidePlans::default(),
        deferring_alpha(&tasks, &[]),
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
    let progress = wide
        .run
        .run_concurrently(
            &wide.env.seams(),
            &pipelines,
            &mut recording,
            Some(&mut scheduler),
        )
        .expect("the run completes once the deferral is waited");
    drop(scheduler);
    assert_eq!(outcome_of(&progress), RunOutcome::Complete);
    let deferred: Vec<&TopologyFold> = recording
        .folds
        .iter()
        .filter(|(_, fold)| fold.backoff_pending())
        .map(|(_, fold)| fold)
        .collect();
    assert!(!deferred.is_empty(), "alpha was deferred");
    for fold in deferred {
        for outcome in [RunOutcome::Parked, RunOutcome::Complete] {
            let refused = ending_as(fold, outcome.clone())
                .expect_err("pending backoff makes Parked and Complete not ending");
            assert!(refused.contains("not ending"), "{outcome:?}: {refused}");
        }
    }
    let events = wide.env.durable_events();
    let kinds = kinds_of(&events);
    let waited = position(&kinds, "defer_wait_elapsed", 0);
    assert!(
        position(&kinds, "task_merged", 1) < waited,
        "the backoff was waited only once no pipeline was live: {kinds:?}"
    );
    assert_eq!(count(&events, "task_merged"), 3);
}

fn needs_human_verification(tasks: &[WideTask], asking: &[u32]) -> RecordingRunner {
    let base = crate::engine::topology::scaffold::wide_responder_asking(tasks, &[], asking);
    let runner = RecordingRunner::new().answering(Box::new(move |request| {
        if matches!(request.invocation, InvocationId::Sequence { .. })
            && matches!(request.role, crate::runner::ExecutionRole::Review)
        {
            return Ok(crate::engine::topology::scaffold::exited(
                0,
                "```json\n{\"pass\": false, \"reasons\": [\"a person must decide this \
                 integration\"], \"required_changes\": [], \"needs_human\": true}\n```"
                    .to_owned(),
            ));
        }
        base(request)
    }));
    runner.hold();
    runner
}

pub(super) fn run_finished_halted_accepted_after_declined_verification_park_at_width_three() {
    let tasks = three();
    let mut wide = Wide::started_with(
        "coordinator-declined-park",
        &tasks,
        3,
        WidePlans::default(),
        needs_human_verification(&tasks, &[]),
    );
    halting(&mut wide.env);
    let runner = std::sync::Arc::clone(&wide.env.runner);
    let mut scheduler = Scheduler::scripted(
        &runner,
        Box::new(|view: &Quiescent<'_>| {
            let merges = count(view.run.events(), "task_merged");
            if merges == 0 {
                return released(view, |invocation| attempt_key(invocation) == Some(0));
            }
            released(view, |invocation| attempt_key(invocation) == Some(1)).or_else(|| {
                released(view, |invocation| {
                    matches!(invocation, InvocationId::Sequence { .. })
                })
            })
        }),
    );
    let mut recording = Recording::over(&wide);
    let pipelines = wide.env.pipelines();
    let progress = wide
        .run
        .run_concurrently(
            &wide.env.seams(),
            &pipelines,
            &mut recording,
            Some(&mut scheduler),
        )
        .expect("the declined park halts the run");
    drop(scheduler);
    assert_eq!(outcome_of(&progress), RunOutcome::Halted);
    let events = wide.env.durable_events();
    let kinds = kinds_of(&events);
    let parked = position(&kinds, "merge_verification_unavailable", 0);
    let declined = position(&kinds, "question_answered", 0);
    assert!(parked < declined, "{kinds:?}");
    assert_eq!(
        &kinds[declined..],
        &["question_answered", "attempt_interrupted", "run_finished"],
        "the decline halts the run with gamma in flight, which the closure interrupts: \
         {kinds:?}"
    );
    let (_, before_end) = &recording.folds[recording.folds.len() - 2];
    assert!(ending_as(before_end, RunOutcome::Halted).is_ok());
    assert_eq!(
        wide.run.fold().task_state(TaskKey(1)),
        Some(crate::topology::fold::TaskState::Failed),
        "the declined verification park fails beta"
    );
    assert!(
        wide.run
            .fold()
            .queue()
            .is_some_and(|queue| queue.is_empty()),
        "and consumes its queue position"
    );
}

pub(super) fn replayed_conflicting_outcome_refused_at_width_three() {
    let mut wide = durable_halting_on_gamma("coordinator-conflicting-outcome");
    let runner = std::sync::Arc::clone(&wide.env.runner);
    let mut scheduler = gamma_first(&runner);
    let progress = drive(&mut wide, Some(&mut scheduler)).expect("the halted run ends");
    drop(scheduler);
    assert_eq!(outcome_of(&progress), RunOutcome::Halted);

    let log = std::fs::read(&wide.env.log).expect("the log");
    let body = &log[..log.len() - 1];
    let last = body
        .iter()
        .rposition(|byte| *byte == b'\n')
        .expect("a prefix")
        + 1;
    let forged = TopologyEvent {
        ts: "2026-09-30T00:00:00Z".to_owned(),
        body: TopologyEventBody::RunFinished {
            data: crate::topology::events::RunFinished4 {
                outcome: RunOutcome::Complete,
                halted_at: None,
                merged: 0,
                parked: 0,
            },
        },
    };
    let (line, _) =
        crate::events::log::TopologyLine::round_trip(&forged).expect("the forged end serializes");
    let mut rewritten = log[..last].to_vec();
    rewritten.extend_from_slice(line.committed_bytes());
    crate::workspace_manager::fixture::write_file(&wide.env.log, &rewritten);

    let events = TopologyFold::parse_log(&rewritten).expect("the forged log parses");
    let refused = TopologyFold::replay(wide.env.inputs.clone(), &events)
        .expect_err("the checked replay refuses the conflicting outcome");
    assert!(
        matches!(
            refused,
            crate::topology::fold::FoldError::OutcomeMismatch { .. }
        ),
        "{refused}"
    );
    let text = refused.to_string();
    assert!(
        text.contains("complete") && text.contains("halted"),
        "{text}"
    );

    let tasks = three();
    let error = match wide.resume(
        "inc-2",
        RecordingRunner::new().answering(wide_responder(&tasks, &[])),
        crate::engine::topology::select::Ceiling::unlimited(),
    ) {
        Ok(_) => panic!("a resume of a log with a conflicting outcome must refuse"),
        Err(error) => error.to_string(),
    };
    assert!(
        error.contains("complete") && error.contains("halted"),
        "the resume's barrier refuses with the same mismatch: {error}"
    );
}
