#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

fn plant_commondir_empty(wide: &Wide, name: &str) -> PathBuf {
    let admin = wide
        .env
        .fixture
        .manager
        .common_git_dir()
        .join("worktrees")
        .join(name);
    crate::workspace_manager::fixture::write_file(
        &admin.join("HEAD"),
        format!("{}\n", wide.env.fixture.head).as_bytes(),
    );
    crate::workspace_manager::fixture::write_file(
        &admin.join("gitdir"),
        format!(
            "{}\n",
            crate::workspace_manager::fixture::as_git_writes_it(&admin.join("checkout/.git"))
        )
        .as_bytes(),
    );
    crate::workspace_manager::fixture::write_file(&admin.join("commondir"), b"");
    admin
}

pub(super) fn run_a_shutdown_answered_during_a_registry_pause_dispatches_nothing_and_appends_nothing()
 {
    bounded("the review's dispatch witness", || {
        let tasks = [
            WideTask::independent("alpha"),
            WideTask::independent("beta"),
        ];
        let mut wide = Wide::started_with(
            "shutdown-in-pause-dispatch",
            &tasks,
            2,
            WidePlans::default(),
            holding(&tasks, &[]),
        );
        let _deadline = crate::workspace_manager::RegistryDeadline::hold(
            wide.env.fixture.manager.common_git_dir(),
            WITNESS_REGISTRY_DEADLINE,
        );
        let mut hooks = wide.env.hooks();
        let seams = wide.env.seams();
        let alpha = crate::engine::topology::run::begin_dispatch(
            &mut crate::engine::topology::run::Stepping {
                run: &mut wide.run,
                seams: &seams,
                hooks: &mut hooks,
            },
            seams.manager,
            TaskKey(0),
            GenerationId(0),
            false,
        )
        .expect("alpha starts first");
        let cancel = Cancellation::new();
        let watched = cancel.clone();
        let live = BTreeMap::from([(
            PipelineId(1),
            Live {
                identity: attempt_identity(0),
                cancel,
                cancelled: false,
                busy: Busy::Running,
                running: None,
                job: Some(alpha),
            },
        )]);
        let pipelines = wide.env.pipelines();
        let admin = plant_commondir_empty(&wide, "shutdown-held");
        let repair = std::thread::spawn(move || {
            let until = std::time::Instant::now() + Duration::from_secs(5);
            while !watched.is_cancelled() && std::time::Instant::now() < until {
                std::thread::sleep(Duration::from_millis(1));
            }
            let seen = watched.is_cancelled();
            crate::workspace_manager::fixture::write_file(&admin.join("commondir"), b"../..\n");
            seen
        });
        let before = wide.run.events().len();
        let (was_shutdown, result) = {
            let mut coordinator =
                coordinator_of(&mut wide.run, &seams, &mut hooks, &pipelines, live);
            coordinator
                .outbox
                .send(ToCoordinator::Shutdown)
                .expect("shutdown reaches inbox");
            let result = crate::engine::topology::run::begin_dispatch(
                &mut coordinator,
                seams.manager,
                TaskKey(1),
                GenerationId(0),
                false,
            );
            (
                matches!(coordinator.interrupt, Some(Interrupt::Shutdown)),
                result,
            )
        };
        assert!(
            repair.join().expect("the owned repair thread finishes"),
            "the coordinator processed the shutdown inside the registry pause"
        );
        let appended = kinds_of(&wide.run.events()[before..]);
        assert!(was_shutdown, "the shutdown was handled mid-pause");
        assert!(
            result.is_err() && appended.is_empty(),
            "a handled shutdown must not dispatch beta or append: {appended:?}"
        );
    });
}

pub(super) fn run_a_shutdown_answered_during_an_admitted_dispatchs_pause_spawns_no_pipeline() {
    bounded("the admission's dispatch", || {
        let tasks = [
            WideTask::independent("alpha"),
            WideTask::independent("beta"),
        ];
        let mut wide = Wide::started_with(
            "shutdown-in-pause-admission",
            &tasks,
            2,
            WidePlans::default(),
            holding(&tasks, &[]),
        );
        let _deadline = crate::workspace_manager::RegistryDeadline::hold(
            wide.env.fixture.manager.common_git_dir(),
            WITNESS_REGISTRY_DEADLINE,
        );
        let mut hooks = wide.env.hooks();
        let seams = wide.env.seams();
        let pipelines = wide.env.pipelines();
        plant_commondir_empty(&wide, "admission-held");
        let before = wide.run.events().len();
        let (shutdown, spawned, admitted) = {
            let mut coordinator = coordinator_of(
                &mut wide.run,
                &seams,
                &mut hooks,
                &pipelines,
                BTreeMap::new(),
            );
            coordinator
                .outbox
                .send(ToCoordinator::Shutdown)
                .expect("shutdown reaches inbox");
            let admitted = coordinator.admit();
            (
                matches!(coordinator.interrupt, Some(Interrupt::Shutdown)),
                (coordinator.live.len(), coordinator.handles.len()),
                admitted,
            )
        };
        assert!(shutdown, "the admission's wait answered the shutdown");
        assert_eq!(
            spawned,
            (0, 0),
            "no pipeline was spawned after the shutdown"
        );
        let error = admitted.expect_err("the stopped dispatch ends the admission pass");
        assert!(error.to_string().contains("met a shutdown"), "{error}");
        assert!(
            wide.run.events()[before..].is_empty(),
            "{:?}",
            kinds_of(&wide.run.events()[before..])
        );
        assert!(
            wide.env.runner.ran().is_empty(),
            "no worker reached the runner"
        );
    });
}

pub(super) fn run_a_shutdown_consumed_during_a_registry_wait_publishes_no_candidate() {
    bounded("the review's integration witness", || {
        let tasks = two_independent();
        let mut wide = Wide::started_with(
            "shutdown-in-wait-integration",
            &tasks,
            2,
            WidePlans::default(),
            RecordingRunner::new().answering(wide_responder(&tasks, &[])),
        );
        let _deadline = crate::workspace_manager::RegistryDeadline::hold(
            wide.env.fixture.manager.common_git_dir(),
            WITNESS_REGISTRY_DEADLINE,
        );
        let mut hooks = wide.env.hooks();
        let seams = wide.env.seams();
        let progress = wide
            .run
            .step(&seams, &mut hooks)
            .expect("prepare one candidate");
        assert!(
            matches!(progress, Progress::Settled { accepted: true, .. }),
            "{progress:?}"
        );
        let Admitted::Integrate { candidate } = wide.run.admitted().expect("select a candidate")
        else {
            panic!("expected an integration");
        };
        let before = wide.run.events().len();
        let plant = Plant {
            admin: seams
                .manager
                .common_git_dir()
                .join("worktrees")
                .join("review-shutdown-tear"),
            head: wide.env.fixture.head.clone(),
            runner: Arc::clone(&wide.env.runner),
            wakes: Wakes::Contended,
            common: seams.manager.common_git_dir().to_path_buf(),
            torn: Torn::CommondirEmpty,
        };
        let prober = plant.tear();
        let pipelines = wide.env.pipelines();
        let (result, shutdown) = {
            let mut coordinator = coordinator_of(
                &mut wide.run,
                &seams,
                &mut hooks,
                &pipelines,
                BTreeMap::new(),
            );
            coordinator
                .outbox
                .send(ToCoordinator::Shutdown)
                .expect("queue the shutdown before the registry wait");
            let result = coordinator.integrate(*candidate);
            (
                result,
                matches!(coordinator.interrupt, Some(Interrupt::Shutdown)),
            )
        };
        let _ = prober.cancel.send(());
        prober
            .handle
            .join()
            .expect("the prober joined")
            .expect("the access reached contention");
        assert!(shutdown, "the shutdown was consumed in the wait");
        let appended = &wide.run.events()[before..];
        assert!(
            appended.is_empty(),
            "result={result:?}; events appended after the wait consumed Shutdown: {:?}",
            kinds_of(appended)
        );
        assert!(
            matches!(result, Ok(false)),
            "the interrupted integration ends the admission pass: {result:?}"
        );
        published_as_the_log_authorizes(&wide);
    });
}

pub(super) fn run_a_dispatch_begun_after_a_wait_answered_a_shutdown_appends_nothing() {
    bounded("a dispatch after a stopped wait", || {
        let tasks = two_independent();
        let mut wide = Wide::started_with(
            "stopped-then-dispatch",
            &tasks,
            2,
            WidePlans::default(),
            holding(&tasks, &[]),
        );
        let mut hooks = wide.env.hooks();
        let seams = wide.env.seams();
        let pipelines = wide.env.pipelines();
        let before = wide.run.events().len();
        let (stopped, dispatched) = {
            let mut coordinator = coordinator_of(
                &mut wide.run,
                &seams,
                &mut hooks,
                &pipelines,
                BTreeMap::new(),
            );
            coordinator
                .outbox
                .send(ToCoordinator::Shutdown)
                .expect("shutdown reaches inbox");
            let stopped = crate::workspace_manager::EffectHooks::registry_pause(
                &mut coordinator,
                Duration::from_millis(5),
            );
            let dispatched = crate::engine::topology::run::begin_dispatch(
                &mut coordinator,
                seams.manager,
                TaskKey(0),
                GenerationId(0),
                false,
            );
            (stopped, dispatched)
        };
        let stopped = stopped.expect_err("a wait that answered a shutdown ends in an error");
        assert!(stopped.to_string().contains("met a shutdown"), "{stopped}");
        let refused = dispatched.expect_err("the stopped run appends nothing for a dispatch");
        assert!(
            refused
                .to_string()
                .contains("nothing further is appended in this process"),
            "the run's emitter refused the dispatch's first append: {refused}"
        );
        assert!(
            wide.run.events()[before..].is_empty(),
            "{:?}",
            kinds_of(&wide.run.events()[before..])
        );
        assert!(wide.run.stopped().is_some());
        wide.run.reopen();
    });
}

pub(super) fn run_a_publication_begun_after_a_wait_answered_a_shutdown_moves_no_ref() {
    bounded("a publication after a stopped wait", || {
        let tasks = two_independent();
        let mut wide = Wide::started_with(
            "stopped-then-publish",
            &tasks,
            2,
            WidePlans::default(),
            RecordingRunner::new().answering(wide_responder(&tasks, &[])),
        );
        let mut hooks = wide.env.hooks();
        let seams = wide.env.seams();
        wide.run
            .step(&seams, &mut hooks)
            .expect("prepare one candidate");
        let Admitted::Integrate { candidate } = wide.run.admitted().expect("select a candidate")
        else {
            panic!("expected an integration");
        };
        let request = wide
            .run
            .integration_request(&candidate)
            .expect("an integration request");
        let authorized = crate::engine::topology::integrate::Authorized {
            sequence: request.sequence,
            key: candidate.key,
            expected_head: request.authorized.head.clone(),
            proposed_sha: candidate.commit_sha.clone(),
            satisfies: request.satisfies.clone(),
            lease_release: request.lease_release.clone(),
            integration_ref: request.integration_ref.clone(),
            pin: None,
            staging: None,
        };
        let before = wide.run.events().len();
        let pipelines = wide.env.pipelines();
        let published = {
            let mut coordinator = coordinator_of(
                &mut wide.run,
                &seams,
                &mut hooks,
                &pipelines,
                BTreeMap::new(),
            );
            coordinator
                .outbox
                .send(ToCoordinator::Shutdown)
                .expect("shutdown reaches inbox");
            let _ = crate::workspace_manager::EffectHooks::registry_pause(
                &mut coordinator,
                Duration::from_millis(5),
            );
            crate::engine::topology::integrate::publish(
                &mut DrivenJournal(&mut coordinator),
                seams.manager,
                authorized,
            )
        };
        let refused = published.expect_err("the stopped run publishes nothing");
        assert!(
            refused
                .to_string()
                .contains("nothing further is done in this process"),
            "the compare-and-swap was refused at its `before` hook: {refused}"
        );
        assert!(wide.run.events()[before..].is_empty());
        published_as_the_log_authorizes(&wide);
        wide.run.reopen();
    });
}

/// The signal comes before the pause (`entry`), or inside it: before a snapshot's request is read
/// (`snapshot`), or before the wake (`wake`).
#[cfg(unix)]
pub(super) fn run_a_registry_pause_beside_a_signal() {
    use crate::agent::proc::stop::alone;

    let Some(case) = alone::case() else {
        return;
    };
    bounded("a registry pause beside a signal", move || {
        let mut wide = two_held("signal-beside-pause");
        let mut hooks = wide.env.hooks();
        let seams = wide.env.seams();
        let pipelines = wide.env.pipelines();
        let runner = Arc::clone(&wide.env.runner);
        let (outbox, inbox) = mpsc::unbounded_channel();
        let waker = outbox.clone();
        let (reply, answer) = oneshot::channel();
        // The pause is woken once the snapshot has its answer, or will never have one.
        let answered = std::thread::spawn(move || {
            let answer = answer.blocking_recv();
            let _ = waker.send(ToCoordinator::Wake { token: 1 });
            answer
        });
        let mut reply = Some(reply);
        // Called on the coordinator's own thread, inside the pause.
        let mut paused = Scheduler::scripted(
            &runner,
            Box::new(|_: &Quiescent<'_>| {
                let reply = reply.take()?;
                if case != "entry" {
                    alone::signal();
                }
                if case == "snapshot" {
                    let pipeline = PipelineId(1);
                    let asked = outbox.send(ToCoordinator::SnapshotBegin { pipeline, reply });
                    assert!(asked.is_ok());
                }
                Some(Release::Nothing)
            }),
        );
        let none = BTreeMap::new();
        let mut coordinator = coordinator_of(&mut wide.run, &seams, &mut hooks, &pipelines, none);
        let alpha = crate::engine::topology::run::begin_dispatch(
            &mut coordinator,
            seams.manager,
            TaskKey(0),
            GenerationId(0),
            false,
        );
        let open = Live {
            identity: attempt_identity(0),
            cancel: Cancellation::new(),
            cancelled: false,
            busy: Busy::Awaiting,
            running: None,
            job: Some(alpha.expect("alpha starts")),
        };
        coordinator.live.insert(PipelineId(1), open);
        coordinator.inbox = inbox;
        coordinator.observer = Some(&mut paused);
        // Its wakes reach nobody: the test sends the one that counts.
        coordinator.timer = Timer::starting(mpsc::unbounded_channel().0, |_| {}).expect("a timer");
        if case == "entry" {
            alone::signal();
        }
        let result = crate::workspace_manager::EffectHooks::registry_pause(
            &mut coordinator,
            Duration::from_millis(5),
        );
        let waits = coordinator.wakes;
        drop(coordinator);
        drop(paused);
        drop(reply);
        let answer = answered.join().expect("the waking thread ends");
        assert!(
            !matches!(answer, Ok(Ok(()))),
            "a snapshot is granted after the signal"
        );
        let stopped = result.expect_err("a pause that a signal meets ends in an error");
        assert!(stopped.to_string().contains("met a shutdown"), "{stopped}");
        assert_eq!(waits, u64::from(case != "entry"), "no wait begins after it");
        wide.run.reopen();
    });
}
