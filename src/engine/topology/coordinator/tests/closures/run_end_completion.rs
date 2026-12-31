#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

pub(super) fn run_authorized_publication_completed_at_run_end() {
    let tasks = [
        WideTask::independent("alpha"),
        WideTask::independent("beta"),
    ];
    let mut wide = halted_by_the_last_task("coordinator-fast-at-end", &tasks);
    let mut hooks = CasFailing::over(&wide);
    steps_to(
        &mut wide,
        &mut hooks,
        |progress| {
            matches!(
                progress,
                Progress::Settled {
                    key: TaskKey(0),
                    accepted: true,
                    ..
                }
            )
        },
        "alpha settles",
    );
    hooks.fail_the_next(crate::topology::effects::RefSite::CompareAndSwapIntegration);
    let seams = wide.env.seams();
    let error = wide
        .run
        .step(&seams, &mut hooks)
        .expect_err("the fast integration's CAS is made to fail once");
    assert!(
        error.to_string().contains("CompareAndSwapIntegration"),
        "{error}"
    );
    assert!(
        matches!(
            wide.run.fold().transaction().map(|open| &open.class),
            Some(crate::topology::fold::TransactionClass::Prepared {
                disposition: crate::topology::events::PreparedDisposition::Fast,
                ..
            })
        ),
        "`merge_prepared(fast)` is durable and `task_merged` is not: the state no \
         coordinator schedule reaches at a live end (R-AG)"
    );
    let before = wide.env.head(&wide.run);
    steps_to(
        &mut wide,
        &mut hooks,
        |progress| {
            matches!(
                progress,
                Progress::Settled {
                    key: TaskKey(1),
                    accepted: false,
                    ..
                }
            )
        },
        "beta parks",
    );
    steps_to(
        &mut wide,
        &mut hooks,
        |progress| matches!(progress, Progress::Answered { declined: true, .. }),
        "the decline is ingested",
    );
    let end = steps_to(
        &mut wide,
        &mut hooks,
        |progress| matches!(progress, Progress::Finished { .. }),
        "the closure ends the run",
    );
    assert_eq!(outcome_of(&end), RunOutcome::Halted);
    assert_eq!(
        after_the_halt(&wide),
        ["question_answered", "task_merged", "run_finished"],
        "the closure completed the authorized publication before it ended the run"
    );
    let after = wide.env.head(&wide.run);
    assert_ne!(after, before, "the CAS moved the integration ref");
    assert!(wide.run.fold().transaction().is_none());
    assert!(wide.run.invocations_balance());
    replay_equals_live(&wide);
}

pub(super) fn run_prepared_publication_completed_at_run_end() {
    let tasks = three();
    let armed = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let runner = RecordingRunner::new().answering(
        crate::engine::topology::scaffold::wide_responder_asking(&tasks, &[], &[2]),
    );
    runner.hold();
    let mut wide = Wide::started_with(
        "coordinator-prepared-at-end",
        &tasks,
        3,
        WidePlans::default(),
        runner,
    );
    halting(&mut wide.env);
    wide.env.answers = std::sync::Arc::new(DecliningOnceArmed(std::sync::Arc::clone(&armed)));
    let mut hooks = CasFailing::over(&wide);
    hooks.fail_after(
        crate::topology::effects::RefSite::CompareAndSwapIntegration,
        1,
    );
    let runner = std::sync::Arc::clone(&wide.env.runner);
    let mut scheduler = Scheduler::scripted(
        &runner,
        Box::new(|view: &Quiescent<'_>| {
            released(view, |invocation| worker(invocation) == Some(TaskKey(2)))
                .or_else(|| released(view, |invocation| attempt_key(invocation) == Some(0)))
                .or_else(|| released(view, |invocation| attempt_key(invocation) == Some(1)))
        }),
    );
    let pipelines = wide.env.pipelines();
    let error = wide
        .run
        .run_concurrently(
            &wide.env.seams(),
            &pipelines,
            &mut hooks,
            Some(&mut scheduler),
        )
        .expect_err("beta's stale integration verifies, prepares, and its CAS fails once");
    drop(scheduler);
    assert!(
        error.to_string().contains("CompareAndSwapIntegration"),
        "{error}"
    );
    let run_id = wide.run.fold().started().expect("started").run_id.clone();
    let pin = crate::engine::topology::integrate::prepared_pin_ref(&run_id, SequenceId(1));
    let manager = wide.env.fixture.manager.clone();
    assert!(
        matches!(
            wide.run.fold().transaction().map(|open| &open.class),
            Some(crate::topology::fold::TransactionClass::Prepared {
                disposition: crate::topology::events::PreparedDisposition::StaleClean,
                ..
            })
        ),
        "a stale-clean `merge_prepared` is durable and its publication is pending: {:?}",
        wide.run.fold().transaction()
    );
    let proposed = manager
        .direct_ref_target(pin.as_str())
        .expect("the pin is readable")
        .expect("the verified proposal is pinned");
    assert!(
        manager.intents().expect("intents").contains(
            &crate::engine::topology::integrate::staging_slot(SequenceId(1))
        ),
        "and its staging is still there"
    );

    armed.store(true, std::sync::atomic::Ordering::SeqCst);
    steps_to(
        &mut wide,
        &mut hooks,
        |progress| matches!(progress, Progress::Answered { declined: true, .. }),
        "gamma's decline is ingested",
    );
    let end = steps_to(
        &mut wide,
        &mut hooks,
        |progress| matches!(progress, Progress::Finished { .. }),
        "the closure ends the run",
    );
    assert_eq!(outcome_of(&end), RunOutcome::Halted);
    assert_eq!(
        after_the_halt(&wide),
        ["question_answered", "task_merged", "run_finished"],
        "the closure published the verified proposal before it ended the run"
    );
    assert_eq!(
        wide.env.head(&wide.run),
        proposed,
        "the CAS put the pinned proposal there"
    );
    assert_eq!(
        manager
            .direct_ref_target(pin.as_str())
            .expect("the pin is readable"),
        None,
        "and the pin was pruned"
    );
    replay_equals_live(&wide);
}

pub(super) fn run_promoting_completed_by_the_closure_at_run_end() {
    let tasks = [
        WideTask::independent("alpha"),
        WideTask::independent("beta"),
    ];
    let mut wide = halted_by_the_last_task("coordinator-promoting-at-end", &tasks);
    let mut hooks = CasFailing::over(&wide);
    hooks.fail_the_next(crate::topology::effects::RefSite::CreateCandidates);
    let seams = wide.env.seams();
    let error = wide
        .run
        .step(&seams, &mut hooks)
        .expect_err("alpha's candidates ref is made to fail once");
    assert!(error.to_string().contains("CreateCandidates"), "{error}");
    assert!(
        matches!(
            wide.run
                .fold()
                .task(TaskKey(0))
                .and_then(|task| task.generations.first())
                .map(|generation| &generation.class),
            Some(crate::topology::fold::GenerationClass::Promoting)
        ),
        "`candidate_prepared` is durable and `task_candidate_created` is not"
    );
    steps_to(
        &mut wide,
        &mut hooks,
        |progress| {
            matches!(
                progress,
                Progress::Settled {
                    key: TaskKey(1),
                    accepted: false,
                    ..
                }
            )
        },
        "beta parks",
    );
    steps_to(
        &mut wide,
        &mut hooks,
        |progress| matches!(progress, Progress::Answered { declined: true, .. }),
        "the decline is ingested",
    );
    let end = steps_to(
        &mut wide,
        &mut hooks,
        |progress| matches!(progress, Progress::Finished { .. }),
        "the closure ends the run",
    );
    assert_eq!(outcome_of(&end), RunOutcome::Halted);
    assert_eq!(
        after_the_halt(&wide),
        [
            "question_answered",
            "task_candidate_created",
            "run_finished"
        ],
        "the closure completed the promotion before it ended the run"
    );
    let run_id = wide.run.fold().started().expect("started").run_id.clone();
    let names = crate::engine::topology::candidate::CandidateNames::of(
        &run_id,
        TaskKey(0),
        GenerationId(0),
    );
    let manager = wide.env.fixture.manager.clone();
    assert!(
        manager
            .direct_ref_target(names.candidate_ref.as_str())
            .expect("the candidates ref is readable")
            .is_some(),
        "the candidates ref was created, and Halted retains it"
    );
    assert_eq!(
        manager
            .direct_ref_target(names.prepared_ref.as_str())
            .expect("the pin is readable"),
        None,
        "the candidate-prepared pin was pruned"
    );
    replay_equals_live(&wide);
}

struct ArmsOnRetained {
    inner: crate::engine::topology::seams::HarnessTopologyHooks,
    armed: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl TopologyHooks for ArmsOnRetained {
    fn effects(&mut self) -> &mut dyn crate::workspace_manager::EffectHooks {
        self.inner.effects()
    }

    fn rundir(&mut self) -> &mut dyn crate::rundir::RunDirHooks {
        self.inner.rundir()
    }

    fn events(&mut self) -> &mut dyn crate::events::log::EventHooks {
        self.inner.events()
    }

    fn container(&mut self) -> &mut dyn crate::runner::container::ContainerHooks {
        self.inner.container()
    }

    fn spawn(&mut self) -> &mut dyn crate::agent::proc::SpawnHooks {
        self.inner.spawn()
    }

    fn folded(&mut self, fold: &TopologyFold, events: &[TopologyEvent]) {
        self.inner.folded(fold, events);
        let retained = events.last().is_some_and(|event| {
            matches!(&event.body, TopologyEventBody::AttemptFinished { data }
                if matches!(data.settlement,
                    crate::topology::events::AttemptSettlement::Retained { .. }))
        });
        if retained {
            self.armed.store(true, std::sync::atomic::Ordering::SeqCst);
        }
    }
}

fn generation_closed_run_ending(events: &[TopologyEvent]) -> Vec<(u32, RunOutcome)> {
    events
        .iter()
        .filter_map(|event| match &event.body {
            TopologyEventBody::GenerationClosed { data } => match &data.reason {
                crate::topology::events::GenerationCloseReason::RunEnding { outcome } => {
                    Some((data.key.0, outcome.clone()))
                }
                _ => None,
            },
            _ => None,
        })
        .collect()
}

pub(super) fn run_retained_generation_closed_at_run_end_at_width_three() {
    let tasks = three();
    let armed = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let runner = RecordingRunner::new().answering(
        crate::engine::topology::scaffold::wide_responder_asking(&tasks, &[(0, 1)], &[2]),
    );
    runner.hold();
    let mut wide = Wide::started_with(
        "coordinator-retained-halted",
        &tasks,
        3,
        WidePlans::default(),
        runner,
    );
    halting(&mut wide.env);
    wide.env.answers = std::sync::Arc::new(DecliningOnceArmed(std::sync::Arc::clone(&armed)));
    let runner = std::sync::Arc::clone(&wide.env.runner);
    let mut scheduler = Scheduler::scripted(
        &runner,
        Box::new(|view: &Quiescent<'_>| {
            released(view, |invocation| worker(invocation) == Some(TaskKey(2)))
                .or_else(|| released(view, |invocation| attempt_key(invocation) == Some(0)))
        }),
    );
    let mut hooks = ArmsOnRetained {
        inner: wide.env.hooks(),
        armed,
    };
    let pipelines = wide.env.pipelines();
    let progress = wide
        .run
        .run_concurrently(
            &wide.env.seams(),
            &pipelines,
            &mut hooks,
            Some(&mut scheduler),
        )
        .expect("the halt ends the run");
    drop(scheduler);
    assert_eq!(outcome_of(&progress), RunOutcome::Halted);
    assert_eq!(
        after_the_halt(&wide),
        [
            "question_answered",
            "attempt_interrupted",
            "generation_closed",
            "run_finished"
        ],
        "beta, in flight, is interrupted and alpha's retained generation closed run-ending"
    );
    assert_eq!(
        generation_closed_run_ending(&wide.env.durable_events()),
        vec![(0, RunOutcome::Halted)]
    );
    replay_equals_live(&wide);

    let mut wide = Wide::started_under(
        "coordinator-retained-budget",
        &tasks,
        3,
        WidePlans::default(),
        holding(&tasks, &[(0, 1)]),
        crate::engine::topology::select::Ceiling {
            run_usd: Some(0.2),
            task_usd: None,
        },
    );
    let runner = std::sync::Arc::clone(&wide.env.runner);
    let mut scheduler = Scheduler::scripted(
        &runner,
        Box::new(|view: &Quiescent<'_>| {
            released(view, |invocation| attempt_key(invocation) == Some(0))
        }),
    );
    let progress = drive(&mut wide, Some(&mut scheduler)).expect("the budget stop ends the run");
    drop(scheduler);
    assert_eq!(outcome_of(&progress), RunOutcome::BudgetExceeded);
    let events = wide.env.durable_events();
    let kinds = kinds_of(&events);
    let stop = position(&kinds, "budget_exceeded", 0);
    assert!(
        kinds[..stop].contains(&"attempt_finished") && !kinds[stop..].contains(&"attempt_started"),
        "the retry the retained generation was ready for is what the ceiling refused: {kinds:?}"
    );
    assert_eq!(
        generation_closed_run_ending(&events),
        vec![(0, RunOutcome::BudgetExceeded)],
        "{kinds:?}"
    );
    replay_equals_live(&wide);
}

fn steps_to_the_last_merge(
    wide: &mut Wide,
    merges: usize,
    parks: bool,
) -> (String, String, Vec<String>) {
    let mut hooks = CasFailing::over(wide);
    let seams = wide.env.seams();
    let mut steps = 0_u32;
    while count(&wide.env.durable_events(), "task_merged") < merges
        || wide.run.fold().questions_open() != parks
    {
        steps += 1;
        assert!(steps < 20, "the run does not reach its last merge");
        let progress = wide
            .run
            .step(&seams, &mut hooks)
            .unwrap_or_else(|error| panic!("a step before the last merge: {error}"));
        assert!(
            !matches!(progress, Progress::Finished { .. }),
            "the run ended before the test moved its branch: {progress:?}"
        );
    }
    let started = wide.run.fold().started().expect("started");
    let merged = wide
        .env
        .durable_events()
        .iter()
        .filter_map(|event| match &event.body {
            TopologyEventBody::TaskMerged { data } => Some(data.merged_sha.0.clone()),
            _ => None,
        })
        .collect();
    (
        started.integration_ref.0.clone(),
        format!(
            "{}candidates/",
            crate::engine::topology::candidate::run_namespace(&started.run_id)
        ),
        merged,
    )
}

pub(super) fn run_a_run_whose_branch_moved_back_after_its_last_merge_is_not_recorded_complete() {
    let tasks = [
        WideTask::independent("alpha"),
        WideTask::independent("beta"),
    ];
    let mut wide = Wide::durable(
        "coordinator-branch-moved-back",
        &tasks,
        3,
        WidePlans::default(),
        RecordingRunner::new().answering(wide_responder(&tasks, &[])),
    );
    let (branch, namespace, merged) = steps_to_the_last_merge(&mut wide, 2, false);
    let [first, second] = merged.as_slice() else {
        panic!("two tasks merged: {merged:?}");
    };
    assert_ne!(first, second);
    assert_eq!(&wide.env.head(&wide.run), second);
    let candidates = wide
        .env
        .fixture
        .manager
        .refs_under(&namespace)
        .expect("the candidate refs are readable");
    assert_eq!(candidates.len(), 2, "{candidates:?}");

    crate::workspace_manager::fixture::git(
        &wide.env.fixture.base,
        &["update-ref", &branch, first, second],
    );
    let mut hooks = CasFailing::over(&wide);
    let error = wide
        .run
        .step(&wide.env.seams(), &mut hooks)
        .expect_err("the branch is not where the log put it, so the run does not end");
    let UpstrokeError::Refused { message } = &error else {
        panic!("the end is refused: {error:?}");
    };
    assert!(
        message.contains(&branch) && message.contains(first) && message.contains(second),
        "{message}"
    );
    assert!(message.contains("every candidate ref is kept"), "{message}");
    assert!(message.contains("complete"), "{message}");
    assert_eq!(count(&wide.env.durable_events(), "run_finished"), 0);
    assert_eq!(
        &wide.env.head(&wide.run),
        first,
        "the refusal moved nothing"
    );
    assert_eq!(
        wide.env
            .fixture
            .manager
            .refs_under(&namespace)
            .expect("the candidate refs are readable"),
        candidates,
        "the candidate refs still name the lost work"
    );

    crate::workspace_manager::fixture::git(
        &wide.env.fixture.base,
        &["update-ref", &branch, second, first],
    );
    let (_, mut resumed) = wide
        .resume(
            "inc-2",
            RecordingRunner::new().answering(wide_responder(&tasks, &[])),
            crate::engine::topology::select::Ceiling::unlimited(),
        )
        .expect("the run resumes once its branch is back");
    let end = drive(&mut resumed, None).expect("the resumed run ends");
    assert_eq!(outcome_of(&end), RunOutcome::Complete);
    assert_eq!(count(&resumed.env.durable_events(), "run_finished"), 1);
    assert_eq!(&resumed.env.head(&resumed.run), second);
    let left = resumed
        .env
        .fixture
        .manager
        .refs_under(&namespace)
        .expect("the candidate refs are readable");
    assert!(
        left.is_empty(),
        "a complete run deletes its candidate refs: {left:?}"
    );
    replay_equals_live(&resumed);
}

pub(super) fn run_a_halted_run_whose_branch_is_gone_is_not_recorded_as_ended() {
    let tasks = [
        WideTask::independent("alpha"),
        WideTask::independent("beta"),
    ];
    let runner = RecordingRunner::new().answering(
        crate::engine::topology::scaffold::wide_responder_asking(&tasks, &[], &[1]),
    );
    // What `halted_by_the_last_task` starts, over a durable run: its own cannot be resumed.
    let mut wide = Wide::durable(
        "coordinator-halted-branch-gone",
        &tasks,
        3,
        WidePlans::default(),
        runner,
    );
    halting(&mut wide.env);
    let (branch, namespace, merged) = steps_to_the_last_merge(&mut wide, 1, true);
    let [merged] = merged.as_slice() else {
        panic!("one task merged: {merged:?}");
    };
    let candidates = wide
        .env
        .fixture
        .manager
        .refs_under(&namespace)
        .expect("the candidate refs are readable");
    assert!(!candidates.is_empty());

    crate::workspace_manager::fixture::git(
        &wide.env.fixture.base,
        &["update-ref", "-d", &branch, merged],
    );
    let mut hooks = CasFailing::over(&wide);
    steps_to(
        &mut wide,
        &mut hooks,
        |progress| matches!(progress, Progress::Answered { declined: true, .. }),
        "the decline is ingested",
    );
    let error = wide
        .run
        .step(&wide.env.seams(), &mut hooks)
        .expect_err("the branch is gone, so the halted run does not end");
    let UpstrokeError::Refused { message } = &error else {
        panic!("the end is refused: {error:?}");
    };
    assert!(
        message.contains(&branch) && message.contains("names nothing") && message.contains(merged),
        "{message}"
    );
    assert!(message.contains("every candidate ref is kept"), "{message}");
    assert!(message.contains("halted"), "{message}");
    assert_eq!(count(&wide.env.durable_events(), "run_finished"), 0);
    assert_eq!(
        wide.env
            .fixture
            .manager
            .refs_under(&namespace)
            .expect("the candidate refs are readable"),
        candidates
    );

    crate::workspace_manager::fixture::git(
        &wide.env.fixture.base,
        &["update-ref", &branch, merged],
    );
    let (_, mut resumed) = wide
        .resume(
            "inc-2",
            RecordingRunner::new().answering(wide_responder(&tasks, &[])),
            crate::engine::topology::select::Ceiling::unlimited(),
        )
        .expect("the run resumes once its branch is back");
    let end = drive(&mut resumed, None).expect("the resumed run ends");
    assert_eq!(outcome_of(&end), RunOutcome::Halted);
    assert_eq!(count(&resumed.env.durable_events(), "run_finished"), 1);
    assert_eq!(&resumed.env.head(&resumed.run), merged);
    replay_equals_live(&resumed);
}

/// Move the branch from `merged` back to the run's base commit, take the step that would end the
/// run, and put the branch at `merged` again. The step is refused and names `ending`, nothing
/// records an end, and the candidate refs stay as they were.
fn the_end_is_refused_with_the_branch_at_the_base(
    wide: &mut Wide,
    branch: &str,
    namespace: &str,
    merged: &str,
    ending: &str,
) {
    let base = wide
        .run
        .fold()
        .started()
        .expect("started")
        .base_sha
        .0
        .clone();
    assert_ne!(base, merged);
    let candidates = wide
        .env
        .fixture
        .manager
        .refs_under(namespace)
        .expect("the candidate refs are readable");
    assert!(!candidates.is_empty());

    crate::workspace_manager::fixture::git(
        &wide.env.fixture.base,
        &["update-ref", branch, &base, merged],
    );
    let mut hooks = CasFailing::over(wide);
    let error = wide
        .run
        .step(&wide.env.seams(), &mut hooks)
        .expect_err("the branch is not where the log put it, so the run does not end");
    let UpstrokeError::Refused { message } = &error else {
        panic!("the end is refused: {error:?}");
    };
    for held in [
        ending,
        "every candidate ref is kept",
        branch,
        base.as_str(),
        merged,
    ] {
        assert!(message.contains(held), "no `{held}` in: {message}");
    }
    assert_eq!(count(&wide.env.durable_events(), "run_finished"), 0);
    assert_eq!(
        wide.env.head(&wide.run),
        base,
        "the refusal moved no branch"
    );
    assert_eq!(
        wide.env
            .fixture
            .manager
            .refs_under(namespace)
            .expect("the candidate refs are readable"),
        candidates,
        "the candidate refs still name the merged work"
    );

    crate::workspace_manager::fixture::git(
        &wide.env.fixture.base,
        &["update-ref", branch, merged, &base],
    );
}

/// Reads the answers `upstroke answer` leaves in a directory, and never waits for one.
struct AnswersIn(std::path::PathBuf);

impl crate::interaction::AnswerSource for AnswersIn {
    fn id(&self) -> &'static str {
        "answers-in"
    }

    fn resolve(&self, question: &crate::ir::Question) -> Result<crate::ir::Answer, UpstrokeError> {
        self.poll(question)
    }

    fn poll(&self, question: &crate::ir::Question) -> Result<crate::ir::Answer, UpstrokeError> {
        Ok(crate::interaction::read_answer(&self.0, &question.id)?
            .unwrap_or(crate::ir::Answer::Unanswered))
    }
}

pub(super) fn run_a_parked_run_whose_branch_moved_back_is_not_recorded_as_ended() {
    let tasks = [
        WideTask::independent("alpha"),
        WideTask::independent("beta"),
    ];
    let runner = RecordingRunner::new().answering(
        crate::engine::topology::scaffold::wide_responder_asking(&tasks, &[], &[1]),
    );
    let mut wide = Wide::durable(
        "coordinator-parked-branch-moved",
        &tasks,
        3,
        WidePlans::default(),
        runner,
    );
    wide.env.adapters =
        std::sync::Arc::new(crate::engine::topology::scaffold::ScaffoldAdapters::echoing());
    let (branch, namespace, merged) = steps_to_the_last_merge(&mut wide, 1, true);
    let [merged] = merged.as_slice() else {
        panic!("one task merged: {merged:?}");
    };
    the_end_is_refused_with_the_branch_at_the_base(
        &mut wide,
        &branch,
        &namespace,
        merged,
        "questions still open",
    );

    let open: Vec<crate::ir::QuestionId> = wide
        .run
        .fold()
        .open_questions()
        .expect("a started run has its questions")
        .keys()
        .cloned()
        .collect();
    let [asked] = open.as_slice() else {
        panic!("one question is open: {open:?}");
    };
    let answers = wide.env.paths.answers();
    crate::workspace_manager::fixture::create_dir(&answers);
    // The two funnels `interaction::write_answer` calls; the effect denylist refuses it here.
    let staged = crate::rundir::stage_answer(
        &answers,
        &crate::util::filename_component(asked.as_str()),
        &crate::interaction::AnswerRecord::unattributed(crate::ir::Answer::Answered {
            text: "keep the first".to_owned(),
        }),
        &mut crate::rundir::NoHooks,
    )
    .expect("the answer is staged");
    assert_eq!(
        crate::rundir::publish_answer(staged, &mut crate::rundir::NoHooks)
            .expect("the answer is published"),
        crate::interaction::AnswerPublication::Published
    );
    wide.env.answers = std::sync::Arc::new(AnswersIn(answers));
    let (_, mut resumed) = wide
        .resume(
            "inc-2",
            RecordingRunner::new().answering(wide_responder(&tasks, &[])),
            crate::engine::topology::select::Ceiling::unlimited(),
        )
        .expect("the run resumes once its branch is back");
    let end = drive(&mut resumed, None).expect("the resumed run ends");
    assert_eq!(outcome_of(&end), RunOutcome::Complete);
    let events = resumed.env.durable_events();
    assert_eq!(count(&events, "question_answered"), 1);
    assert_eq!(count(&events, "task_merged"), 2);
    assert_eq!(count(&events, "run_finished"), 1);
    replay_equals_live(&resumed);
}

pub(super) fn run_a_budget_stopped_run_whose_branch_moved_back_is_not_recorded_as_ended() {
    let tasks = [
        WideTask::independent("alpha"),
        WideTask::independent("beta"),
    ];
    // One task costs 0.50, so alpha merges and beta's settlement reaches the ceiling.
    let mut wide = Wide::durable_under(
        "coordinator-budget-branch-moved",
        &tasks,
        3,
        WidePlans::default(),
        RecordingRunner::new().answering(wide_responder(&tasks, &[])),
        crate::engine::topology::select::Ceiling {
            run_usd: Some(0.6),
            task_usd: None,
        },
    );
    let (branch, namespace, merged) = steps_to_the_last_merge(&mut wide, 1, false);
    let [merged] = merged.as_slice() else {
        panic!("one task merged: {merged:?}");
    };
    let mut hooks = CasFailing::over(&wide);
    let mut steps = 0_u32;
    while count(&wide.env.durable_events(), "budget_exceeded") == 0 {
        steps += 1;
        assert!(steps < 20, "the run does not reach its ceiling");
        let progress = wide
            .run
            .step(&wide.env.seams(), &mut hooks)
            .unwrap_or_else(|error| panic!("a step before the budget stop: {error}"));
        assert!(
            !matches!(progress, Progress::Finished { .. }),
            "the run ended before the test moved its branch: {progress:?}"
        );
    }
    let events = wide.env.durable_events();
    assert_eq!(
        count(&events, "task_candidate_created"),
        2,
        "beta's candidate is made"
    );
    assert_eq!(count(&events, "task_merged"), 1, "and it waits");
    the_end_is_refused_with_the_branch_at_the_base(
        &mut wide,
        &branch,
        &namespace,
        merged,
        "stopped at its budget",
    );

    let (_, mut resumed) = wide
        .resume(
            "inc-2",
            RecordingRunner::new().answering(wide_responder(&tasks, &[])),
            crate::engine::topology::select::Ceiling::unlimited(),
        )
        .expect("the run resumes once its branch is back");
    let end = drive(&mut resumed, None).expect("the resumed run ends");
    assert_eq!(outcome_of(&end), RunOutcome::Complete);
    let events = resumed.env.durable_events();
    assert_eq!(count(&events, "run_finished"), 1);
    assert_eq!(count(&events, "task_merged"), 2);
    replay_equals_live(&resumed);
}

pub(super) fn run_a_run_with_nothing_merged_does_not_end_without_its_branch() {
    let tasks = [WideTask::independent("alpha")];
    let asking = || crate::engine::topology::scaffold::wide_responder_asking(&tasks, &[], &[0]);
    let mut wide = Wide::durable(
        "coordinator-parked-branch-gone",
        &tasks,
        3,
        WidePlans::default(),
        RecordingRunner::new().answering(asking()),
    );
    wide.env.adapters =
        std::sync::Arc::new(crate::engine::topology::scaffold::ScaffoldAdapters::echoing());
    let (branch, _, merged) = steps_to_the_last_merge(&mut wide, 0, true);
    assert!(merged.is_empty(), "nothing merged: {merged:?}");
    let base = wide
        .run
        .fold()
        .started()
        .expect("started")
        .base_sha
        .0
        .clone();

    crate::workspace_manager::fixture::git(
        &wide.env.fixture.base,
        &["update-ref", "-d", &branch, &base],
    );
    let mut hooks = CasFailing::over(&wide);
    let error = wide
        .run
        .step(&wide.env.seams(), &mut hooks)
        .expect_err("the branch is gone, so the parked run does not end");
    let UpstrokeError::Refused { message } = &error else {
        panic!("the end is refused: {error:?}");
    };
    assert!(
        message.contains(&branch) && message.contains("names nothing") && message.contains(&base),
        "{message}"
    );
    assert_eq!(count(&wide.env.durable_events(), "run_finished"), 0);

    let (_, mut resumed) = wide
        .resume(
            "inc-2",
            RecordingRunner::new().answering(asking()),
            crate::engine::topology::select::Ceiling::unlimited(),
        )
        .expect("the resume creates the branch again, because nothing is merged");
    let end = drive(&mut resumed, None).expect("the resumed run ends");
    assert_eq!(outcome_of(&end), RunOutcome::Parked);
    assert_eq!(count(&resumed.env.durable_events(), "run_finished"), 1);
    assert_eq!(resumed.env.head(&resumed.run), base);
}

struct DeletesTheBranchOnceHalted {
    inner: crate::engine::topology::seams::HarnessTopologyHooks,
    base: std::path::PathBuf,
    branch: String,
    deleted: bool,
}

impl TopologyHooks for DeletesTheBranchOnceHalted {
    fn effects(&mut self) -> &mut dyn crate::workspace_manager::EffectHooks {
        self.inner.effects()
    }

    fn rundir(&mut self) -> &mut dyn crate::rundir::RunDirHooks {
        self.inner.rundir()
    }

    fn events(&mut self) -> &mut dyn crate::events::log::EventHooks {
        self.inner.events()
    }

    fn container(&mut self) -> &mut dyn crate::runner::container::ContainerHooks {
        self.inner.container()
    }

    fn spawn(&mut self) -> &mut dyn crate::agent::proc::SpawnHooks {
        self.inner.spawn()
    }

    fn folded(&mut self, fold: &TopologyFold, events: &[TopologyEvent]) {
        self.inner.folded(fold, events);
        if !self.deleted && fold.halted_at().is_some() {
            self.deleted = true;
            crate::workspace_manager::fixture::git(&self.base, &["update-ref", "-d", &self.branch]);
        }
    }
}

pub(super) fn run_a_halted_run_at_width_three_keeps_the_candidate_its_refused_end_promoted() {
    let tasks = three();
    let runner = RecordingRunner::new().answering(
        crate::engine::topology::scaffold::wide_responder_asking(&tasks, &[], &[2]),
    );
    let mut wide = Wide::durable(
        "coordinator-halted-promoted",
        &tasks,
        3,
        WidePlans::default(),
        runner,
    );
    halting(&mut wide.env);
    let mut hooks = CasFailing::over(&wide);
    hooks.fail_the_next(crate::topology::effects::RefSite::CreateCandidates);
    let error = wide
        .run
        .step(&wide.env.seams(), &mut hooks)
        .expect_err("alpha's candidates ref is made to fail once");
    assert!(error.to_string().contains("CreateCandidates"), "{error}");
    let started = wide.run.fold().started().expect("started");
    let (branch, base) = (
        started.integration_ref.0.clone(),
        started.base_sha.0.clone(),
    );
    let names = crate::engine::topology::candidate::CandidateNames::of(
        &started.run_id,
        TaskKey(0),
        GenerationId(0),
    );
    let manager = wide.env.fixture.manager.clone();
    let pinned = manager
        .direct_ref_target(names.prepared_ref.as_str())
        .expect("the pin is readable")
        .expect("alpha's prepared commit is pinned");
    assert_eq!(
        manager
            .direct_ref_target(names.candidate_ref.as_str())
            .expect("the candidates ref is readable"),
        None,
        "alpha has no candidate ref yet"
    );

    let runner = std::sync::Arc::clone(&wide.env.runner);
    runner.hold();
    let mut scheduler = gamma_first(&runner);
    let mut hooks = DeletesTheBranchOnceHalted {
        inner: wide.env.hooks(),
        base: wide.env.fixture.base.clone(),
        branch,
        deleted: false,
    };
    let pipelines = wide.env.pipelines();
    let error = wide
        .run
        .run_concurrently(
            &wide.env.seams(),
            &pipelines,
            &mut hooks,
            Some(&mut scheduler),
        )
        .expect_err("the branch is gone, so the halted run does not end");
    drop(scheduler);
    let UpstrokeError::Refused { message } = &error else {
        panic!("the end is refused: {error:?}");
    };
    for held in [
        "halted",
        "names nothing",
        "every candidate ref is kept",
        base.as_str(),
    ] {
        assert!(message.contains(held), "no `{held}` in: {message}");
    }
    assert_eq!(
        after_the_halt(&wide),
        [
            "question_answered",
            "attempt_interrupted",
            "task_candidate_created"
        ],
        "beta, in flight, is interrupted, alpha is promoted, and no end is recorded"
    );
    assert_eq!(
        manager
            .direct_ref_target(names.candidate_ref.as_str())
            .expect("the candidates ref is readable"),
        Some(pinned.clone()),
        "alpha's candidate ref holds the commit its pin held"
    );

    let (_, resumed) = finish_resumed_halted(wide, "halted-promoted");
    assert_eq!(count(&resumed.env.durable_events(), "run_finished"), 1);
    assert_eq!(
        resumed
            .env
            .fixture
            .manager
            .direct_ref_target(names.candidate_ref.as_str())
            .expect("the candidates ref is readable"),
        Some(pinned),
        "Halted retains it"
    );
    replay_equals_live(&resumed);
}
