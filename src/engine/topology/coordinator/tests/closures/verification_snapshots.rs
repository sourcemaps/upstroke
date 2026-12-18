#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

pub(super) fn run_a_verification_whose_snapshot_checkout_fails_after_the_takeover_ends_resumably_and_its_resume_reverifies()
 {
    let tasks = [
        WideTask::independent("alpha"),
        WideTask::independent("beta"),
    ];
    let mut wide = Wide::durable(
        "registry-verification-genuine",
        &tasks,
        2,
        WidePlans::default(),
        holding(&tasks, &[]),
    );
    let base = wide.env.fixture.base.clone();
    let info = wide.env.fixture.manager.common_git_dir().join("info");
    let policy = Arc::new(RequiresAFailingFilter {
        base: base.clone(),
        info: info.clone(),
        remaining: std::sync::atomic::AtomicUsize::new(1),
    });
    let error = match registry_drive(&mut wide, policy) {
        Err(error) => error,
        Ok(progress) => panic!(
            "a snapshot whose checkout fails after the takeover ends the command, not \
             {progress:?}: {:?}",
            kinds_of_log(&wide)
        ),
    };
    assert!(
        matches!(&error, UpstrokeError::RegistryRefused { message } if message.contains("b329fails") || message.contains("is gone")),
        "{error:?}"
    );
    let kinds = kinds_of_log(&wide);
    assert!(
        !kinds.contains(&"merge_verification_unavailable") && !kinds.contains(&"run_finished"),
        "nothing durable: {kinds:?}"
    );
    assert_eq!(
        kinds.last(),
        Some(&"merge_verification_started"),
        "{kinds:?}"
    );
    crate::workspace_manager::fixture::remove_file(&info.join("attributes"));
    crate::workspace_manager::fixture::git(
        &base,
        &["config", "--remove-section", "filter.b329fails"],
    );
    let (_, mut resumed) = wide
        .resume(
            "inc-2",
            holding(&tasks, &[]),
            crate::engine::topology::select::Ceiling::unlimited(),
        )
        .expect("the next process resumes once the environment is repaired");
    let runner = Arc::clone(&resumed.env.runner);
    let mut scheduler = Scheduler::first(&runner);
    let progress = drive(&mut resumed, Some(&mut scheduler)).expect("the resumed run completes");
    drop(scheduler);
    assert_eq!(outcome_of(&progress), RunOutcome::Complete);
    let events = resumed.env.durable_events();
    assert_eq!(count(&events, "merge_verification_interrupted"), 1);
    assert_eq!(count(&events, "merge_verification_unavailable"), 0);
    assert_eq!(count(&events, "task_merged"), 2);
    replay_equals_live(&resumed);
}

struct DeniesTheSnapshots {
    snapshots: PathBuf,
    remaining: std::sync::atomic::AtomicUsize,
}

impl ReviewInputPolicy for DeniesTheSnapshots {
    fn problem(
        &self,
        worktree: &std::path::Path,
        _tree: &str,
    ) -> Result<Option<String>, UpstrokeError> {
        let verifying = worktree.parent().and_then(std::path::Path::file_name)
            == Some(std::ffi::OsStr::new("merge"));
        if verifying
            && self
                .remaining
                .compare_exchange(
                    1,
                    0,
                    std::sync::atomic::Ordering::SeqCst,
                    std::sync::atomic::Ordering::SeqCst,
                )
                .is_ok()
        {
            crate::workspace_manager::fixture::set_mode(&self.snapshots, 0o555);
        }
        Ok(None)
    }
}

struct RestoresTheSnapshots {
    inner: crate::engine::topology::seams::HarnessTopologyHooks,
    snapshots: PathBuf,
}

impl crate::engine::topology::seams::TopologyHooks for RestoresTheSnapshots {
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
        if events
            .last()
            .is_some_and(|event| event.body.kind() == "merge_verification_unavailable")
        {
            crate::workspace_manager::fixture::set_mode(&self.snapshots, 0o755);
        }
    }
}

pub(super) fn run_a_verification_whose_snapshot_destination_cannot_be_made_defers_as_before() {
    let tasks = [
        WideTask::independent("alpha"),
        WideTask::independent("beta"),
    ];
    let mut wide = Wide::started_with(
        "registry-verification-destination",
        &tasks,
        2,
        WidePlans::default(),
        holding(&tasks, &[]),
    );
    let snapshots = wide.env.fixture.manager.execution_root().join("snapshots");
    let _restore = crate::workspace_manager::fixture::ModeRestored::of(&snapshots);
    let mut pipelines = wide.env.pipelines();
    pipelines.input_policy = Arc::new(DeniesTheSnapshots {
        snapshots: snapshots.clone(),
        remaining: std::sync::atomic::AtomicUsize::new(1),
    });
    let mut hooks = RestoresTheSnapshots {
        inner: wide.env.hooks(),
        snapshots,
    };
    let runner = Arc::clone(&wide.env.runner);
    let mut scheduler = Scheduler::first(&runner);
    let progress = wide
        .run
        .run_concurrently(
            &wide.env.seams(),
            &pipelines,
            &mut hooks,
            Some(&mut scheduler),
        )
        .expect("a destination that cannot be made is Git state the verification defers on");
    drop(scheduler);
    assert_eq!(outcome_of(&progress), RunOutcome::Complete);
    let events = wide.run.events();
    assert_eq!(
        count(events, "merge_verification_unavailable"),
        1,
        "{:?}",
        kinds_of(events)
    );
    assert_eq!(count(events, "task_merged"), 2);
    replay_equals_live(&wide);
}
