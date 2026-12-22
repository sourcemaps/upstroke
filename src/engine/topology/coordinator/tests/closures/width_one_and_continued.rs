#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

pub(super) fn run_a_pipeline_is_granted_while_a_continued_dispatchs_worktree_check_waits_on_a_torn_registration()
 {
    let what = "a_pipeline_is_granted_while_a_continued_dispatchs_worktree_check_waits_on_a_torn_registration";
    bounded(what, move || {
        let tasks = [
            WideTask::independent("alpha"),
            WideTask::independent("beta"),
        ];
        let mut wide = Wide::durable(
            "registry-served-continued",
            &tasks,
            2,
            WidePlans::default(),
            RecordingRunner::new().answering(wide_responder(&tasks, &[])),
        );
        let beta_slot =
            wide.env
                .fixture
                .manager
                .slot_path(&crate::engine::topology::dispatch::task_slot(
                    TaskKey(1),
                    GenerationId(0),
                ));
        let blocked = beta_slot.clone();
        let mut breaking = TearHeld::new(&wide, "foreign-unused", TearAt::Fold(|_| false));
        breaking.also = Some((
            task_dispatched_of(1),
            Box::new(move || {
                crate::workspace_manager::fixture::write_file(
                    &blocked,
                    b"a file where beta's checkout goes\n",
                );
            }),
        ));
        let pipelines = wide.env.pipelines();
        let error = wide
            .run
            .run_concurrently(&wide.env.seams(), &pipelines, &mut breaking, None)
            .expect_err("beta's add meets a file at its destination after `task_dispatched`");
        drop(breaking);
        assert!(
            matches!(&error, UpstrokeError::Git { message } if message.contains("already exists")),
            "{error:?}"
        );
        crate::workspace_manager::fixture::remove_file(&beta_slot);
        let (_, mut resumed) = wide
            .resume(
                "inc-2",
                RecordingRunner::new().answering(wide_responder(&tasks, &[])),
                crate::engine::topology::select::Ceiling::unlimited(),
            )
            .expect("the next process resumes with beta's generation open and no attempt");
        let common = resumed.env.fixture.manager.common_git_dir().to_path_buf();
        let before = crate::workspace_manager::contended_attempts(&common);
        let mut hooks = TearHeld::new(
            &resumed,
            "foreign-held",
            TearAt::Access(attempt_started_of(0), 1),
        );
        let pipelines = resumed.env.pipelines();
        let slept = crate::workspace_manager::fixture::slept_pauses();
        let progress = resumed
            .run
            .run_concurrently(&resumed.env.seams(), &pipelines, &mut hooks, None)
            .expect("the continuation's access is passed once alpha was granted meanwhile");
        assert_eq!(
            crate::workspace_manager::fixture::slept_pauses(),
            slept,
            "no wait of a registry access the coordinator made slept on its thread"
        );
        hooks
            .finish()
            .expect("an invocation reached the runner while the continuation waited on the tear");
        drop(hooks);
        assert_eq!(outcome_of(&progress), RunOutcome::Complete);
        assert!(
            crate::workspace_manager::contended_attempts(&common) > before,
            "the continuation's access failed on the tear first"
        );
        let events = resumed.env.durable_events();
        let dispatched_beta = events
            .iter()
            .filter(|event| {
                matches!(&event.body, TopologyEventBody::TaskDispatched { data } if data.key == TaskKey(1))
            })
            .count();
        assert_eq!(
            dispatched_beta,
            1,
            "beta's generation was continued, not dispatched again: {:?}",
            kinds_of(&events)
        );
        assert!(resumed.run.invocations_balance());
    });
}

pub(super) fn run_the_width_one_step_runs_the_same_transitions_and_its_access_waits_by_sleeping() {
    let what = "the_width_one_step_runs_the_same_transitions_and_its_access_waits_by_sleeping";
    bounded(what, move || {
        let tasks = two_independent();
        let mut narrow = Wide::started_with(
            "registry-width-one",
            &tasks,
            1,
            WidePlans::default(),
            RecordingRunner::new().answering(wide_responder(&tasks, &[])),
        );
        let common = narrow.env.fixture.manager.common_git_dir().to_path_buf();
        let before = crate::workspace_manager::contended_attempts(&common);
        let mut hooks = TearHeld::waking(
            &narrow,
            "foreign-held",
            TearAt::Fold(task_dispatched_of(1)),
            Wakes::Contended,
        );
        let seams = narrow.env.seams();
        let slept = crate::workspace_manager::fixture::slept_pauses();
        let mut steps = 0_u32;
        let outcome = loop {
            steps += 1;
            assert!(steps < 200, "the width-1 loop did not finish");
            if let Progress::Finished { outcome, .. } =
                narrow.run.step(&seams, &mut hooks).expect("a step")
            {
                break outcome;
            }
        };
        hooks
            .finish()
            .expect("the dispatch's access failed on the tear, and only then was it finished");
        drop(hooks);
        assert_eq!(outcome, RunOutcome::Complete);
        assert!(
            crate::workspace_manager::fixture::slept_pauses() > slept,
            "the width-1 access waited by sleeping on its own thread"
        );
        assert!(
            crate::workspace_manager::contended_attempts(&common) > before,
            "the width-1 dispatch's intent met the tear and was attempted again"
        );
        assert!(narrow.run.invocations_balance());
    });
}

struct FoldsSeen {
    inner: crate::engine::topology::seams::HarnessTopologyHooks,
    seen: Vec<&'static str>,
}

impl TopologyHooks for FoldsSeen {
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
        TopologyHooks::spawn(&mut self.inner)
    }

    fn folded(&mut self, fold: &TopologyFold, events: &[TopologyEvent]) {
        self.inner.folded(fold, events);
        if let Some(last) = events.last() {
            self.seen.push(last.body.kind());
        }
    }
}

pub(super) fn run_every_append_of_the_width_one_step_a_retrys_settlement_included_folds_through_the_callers_hooks()
 {
    let tasks = two_independent();
    let plans = WidePlans {
        gates: 2,
        ..WidePlans::default()
    };
    let mut narrow = Wide::started_with(
        "width-one-retry-hooks",
        &tasks,
        1,
        plans,
        RecordingRunner::new().answering(wide_responder(&tasks, &[(0, 1)])),
    );
    let mut hooks = FoldsSeen {
        inner: narrow.env.hooks(),
        seen: Vec::new(),
    };
    let seams = narrow.env.seams();
    let before = narrow.run.events().len();
    let mut steps = 0_u32;
    let mut retried = false;
    loop {
        steps += 1;
        assert!(steps < 200, "the width-1 loop did not finish");
        let retrying = matches!(narrow.run.admitted(), Ok(Admitted::Retry { .. }));
        let progress = narrow.run.step(&seams, &mut hooks).expect("a step");
        if retrying {
            retried = true;
            assert!(
                matches!(progress, Progress::Settled { accepted: true, .. }),
                "the retry was judged and settled in the same step: {progress:?}"
            );
        }
        if matches!(progress, Progress::Finished { .. }) {
            break;
        }
    }
    assert!(
        retried,
        "the width-1 step retried beta's retained generation"
    );
    let appended = kinds_of(&narrow.run.events()[before..]);
    assert_eq!(
        hooks.seen, appended,
        "every event the width-1 step appended, the retry's settlement included, was folded \
         through the hooks its caller passed"
    );
    assert_eq!(
        narrow
            .run
            .events()
            .iter()
            .filter(|event| matches!(&event.body,
                TopologyEventBody::CandidatePrepared { data } if data.key == TaskKey(0)))
            .count(),
        1,
        "beta's retry settled as its candidate: {appended:?}"
    );
}
