#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

struct CountsRawPauses {
    inner: crate::engine::topology::seams::HarnessTopologyHooks,
    ledger: crate::util::DurabilityLedger,
    poisoned_cause: Option<String>,
    raw: usize,
}

impl CountsRawPauses {
    fn over(wide: &Wide) -> Self {
        let mut inner = wide.env.hooks();
        let ledger = inner.effects().durability_ledger();
        Self {
            inner,
            ledger,
            poisoned_cause: None,
            raw: 0,
        }
    }
}

impl crate::workspace_manager::EffectHooks for CountsRawPauses {
    fn phase(
        &mut self,
        site: crate::topology::effects::EffectSiteId,
        phase: crate::topology::effects::HookPhase,
    ) -> crate::topology::effects::Injection {
        let effects = self.inner.effects();
        let answer = effects.phase(site, phase);
        self.poisoned_cause = effects.refusal_cause();
        answer
    }

    fn refusal_cause(&self) -> Option<String> {
        self.poisoned_cause.clone()
    }

    fn durability_ledger(&self) -> crate::util::DurabilityLedger {
        self.ledger.clone()
    }

    fn registry_pause(&mut self, pause: Duration) -> Result<(), UpstrokeError> {
        self.raw += 1;
        self.inner.effects().registry_pause(pause)
    }
}

struct RawPausesUnder {
    counting: CountsRawPauses,
    tear: TearHeld,
}

impl TopologyHooks for RawPausesUnder {
    fn effects(&mut self) -> &mut dyn crate::workspace_manager::EffectHooks {
        &mut self.counting
    }

    fn rundir(&mut self) -> &mut dyn crate::rundir::RunDirHooks {
        self.tear.rundir()
    }

    fn events(&mut self) -> &mut dyn crate::events::log::EventHooks {
        self.tear.events()
    }

    fn container(&mut self) -> &mut dyn crate::runner::container::ContainerHooks {
        self.tear.container()
    }

    fn spawn(&mut self) -> &mut dyn crate::agent::proc::SpawnHooks {
        TopologyHooks::spawn(&mut self.tear)
    }

    fn folded(&mut self, fold: &TopologyFold, events: &[TopologyEvent]) {
        self.tear.folded(fold, events);
    }
}

fn waits_through_the_coordinator(
    what: &'static str,
    build: impl FnOnce() -> Wide + Send + 'static,
    at: TearAt,
    torn: Torn,
    order: fn(&Quiescent<'_>) -> Option<Release>,
    outcome: RunOutcome,
) {
    bounded(what, move || {
        let mut wide = build();
        let common = wide.env.fixture.manager.common_git_dir().to_path_buf();
        let contended = crate::workspace_manager::contended_attempts(&common);
        let mut tear = TearHeld::waking(&wide, "foreign-held", at, Wakes::Contended);
        tear.tearing(torn);
        let mut hooks = RawPausesUnder {
            counting: CountsRawPauses::over(&wide),
            tear,
        };
        let pipelines = wide.env.pipelines();
        let runner = Arc::clone(&wide.env.runner);
        let mut scheduler = Scheduler::scripted(&runner, Box::new(order));
        let slept = crate::workspace_manager::fixture::slept_pauses();
        let progress = wide
            .run
            .run_concurrently(
                &wide.env.seams(),
                &pipelines,
                &mut hooks,
                Some(&mut scheduler),
            )
            .expect("the access is passed once its tear is finished");
        drop(scheduler);
        hooks
            .tear
            .finish()
            .expect("the access failed on the tear, and only then was it finished");
        assert_eq!(outcome_of(&progress), outcome);
        assert!(
            crate::workspace_manager::contended_attempts(&common) > contended,
            "the access failed on the tear first"
        );
        assert_eq!(
            hooks.counting.raw, 0,
            "the coordinator's caller's raw pause was never used: every wait went through \
             the coordinator"
        );
        assert_eq!(
            crate::workspace_manager::fixture::slept_pauses(),
            slept,
            "no wait of a registry access the coordinator made slept on its thread"
        );
    });
}

pub(super) fn run_a_finalizations_registry_wait_answers_on_the_coordinator() {
    waits_through_the_coordinator(
        "a finalization meeting a tear",
        || two_held("waits-finalization"),
        TearAt::Fold(run_finished),
        Torn::CommondirEmpty,
        first_invoking,
        RunOutcome::Complete,
    );
}

pub(super) fn run_a_closures_registry_wait_answers_on_the_coordinator() {
    waits_through_the_coordinator(
        "a halt's closure meeting a tear",
        || halting_on_gamma("waits-closure"),
        TearAt::Fold(attempt_interrupted),
        Torn::GitdirMissing,
        gamma_halts_while_alpha_gates,
        RunOutcome::Halted,
    );
}

pub(super) fn run_a_finalizations_scrub_discovery_answers_on_the_coordinator() {
    waits_through_the_coordinator(
        "a finalization scrub's registry read meeting an unreadable registration",
        || two_held("waits-scrub-discovery"),
        TearAt::Access(run_finished, 1),
        Torn::GitdirUnreadable,
        first_invoking,
        RunOutcome::Complete,
    );
}

pub(super) fn run_a_final_sweeps_registry_read_answers_on_the_coordinator() {
    waits_through_the_coordinator(
        "a final sweep's registry read meeting an unreadable registration",
        || two_held("waits-sweep-read"),
        TearAt::Access(run_finished, 6),
        Torn::GitdirUnreadable,
        first_invoking,
        RunOutcome::Complete,
    );
}

pub(super) fn run_a_closures_snapshot_discovery_answers_on_the_coordinator() {
    waits_through_the_coordinator(
        "a closure's snapshot reclaim's registry read meeting an unreadable registration",
        || halting_on_gamma("waits-closure-discovery"),
        TearAt::Access(attempt_interrupted, 1),
        Torn::GitdirUnreadable,
        gamma_halts_while_alpha_gates,
        RunOutcome::Halted,
    );
}

#[cfg(target_os = "linux")]
pub(super) fn run_a_wait_answers_a_queued_shutdown_when_no_thread_can_be_started() {
    bounded("a wait under thread exhaustion", || {
        let tasks = [WideTask::independent("alpha")];
        let mut wide = Wide::started_with(
            "wait-thread-exhaustion",
            &tasks,
            1,
            WidePlans::default(),
            holding(&tasks, &[]),
        );
        let mut hooks = wide.env.hooks();
        let seams = wide.env.seams();
        let pipelines = wide.env.pipelines();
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
            .expect("shutdown is queued");
        crate::workspace_manager::fixture::refuse_thread_creation_on_this_thread(libc::EAGAIN);
        let refused = std::thread::Builder::new()
            .spawn(|| ())
            .map(|thread| thread.join().is_ok())
            .expect_err("no thread can be started on this thread any more");
        assert_eq!(refused.raw_os_error(), Some(libc::EAGAIN), "{refused}");
        let slept = crate::workspace_manager::fixture::slept_pauses();
        let stopped = crate::workspace_manager::EffectHooks::registry_pause(
            &mut coordinator,
            Duration::from_millis(30),
        );
        assert!(
            matches!(coordinator.interrupt, Some(Interrupt::Shutdown)),
            "the wait answered the queued shutdown"
        );
        assert_eq!(coordinator.inbox.len(), 0, "nothing was left unanswered");
        assert_eq!(
            crate::workspace_manager::fixture::slept_pauses(),
            slept,
            "the coordinator never slept for the wait"
        );
        assert!(
            stopped
                .expect_err("the wait that answered a shutdown ends in an error")
                .to_string()
                .contains("met a shutdown")
        );
        assert!(
            !coordinator
                .run
                .warnings()
                .iter()
                .any(|warning| warning.contains("slept")),
            "{:?}",
            coordinator.run.warnings()
        );
    });
}

#[cfg(target_os = "linux")]
pub(super) fn run_a_coordinator_whose_timer_cannot_start_refuses_before_it_appends_anything() {
    bounded("a coordinator under thread exhaustion", || {
        let tasks = two_independent();
        let mut wide = Wide::started_with(
            "timer-thread-exhaustion",
            &tasks,
            2,
            WidePlans::default(),
            holding(&tasks, &[]),
        );
        let mut hooks = wide.env.hooks();
        let pipelines = wide.env.pipelines();
        let before = wide.run.events().len();
        let slept = crate::workspace_manager::fixture::slept_pauses();
        crate::workspace_manager::fixture::refuse_thread_creation_on_this_thread(libc::EAGAIN);
        let error = wide
            .run
            .run_concurrently(&wide.env.seams(), &pipelines, &mut hooks, None)
            .expect_err("a coordinator that cannot start its timer refuses");
        assert!(
            matches!(&error, UpstrokeError::Refused { message }
                if message.contains("wait timer could not be started")
                    && message.contains("nothing was spawned or appended")),
            "{error:?}"
        );
        assert_eq!(wide.run.events().len(), before, "nothing was appended");
        assert!(wide.env.runner.ran().is_empty(), "nothing was spawned");
        assert_eq!(
            crate::workspace_manager::fixture::slept_pauses(),
            slept,
            "nothing slept"
        );
    });
}

fn unwinding_sleep(_: Duration) {
    panic!("the timer's sleep unwinds, as a timer thread that dies would");
}

pub(super) fn run_a_wait_whose_timer_unwinds_is_still_woken_and_the_timer_serves_the_next() {
    bounded("a wait whose timer unwinds", || {
        let tasks = [WideTask::independent("alpha")];
        let mut wide = Wide::started_with(
            "timer-unwinds",
            &tasks,
            1,
            WidePlans::default(),
            holding(&tasks, &[]),
        );
        let mut hooks = wide.env.hooks();
        let seams = wide.env.seams();
        let pipelines = wide.env.pipelines();
        let mut coordinator = coordinator_of(
            &mut wide.run,
            &seams,
            &mut hooks,
            &pipelines,
            BTreeMap::new(),
        );
        coordinator.timer = Timer::starting(coordinator.outbox.clone(), unwinding_sleep)
            .expect("the wait timer starts");
        for wait in 1..=2 {
            crate::workspace_manager::EffectHooks::registry_pause(
                &mut coordinator,
                Duration::from_millis(5),
            )
            .unwrap_or_else(|error| {
                panic!("wait {wait} was answered by its wake and nothing else: {error}")
            });
        }
        assert!(coordinator.interrupt.is_none());
        coordinator.join();
        assert!(
            coordinator
                .run
                .warnings()
                .iter()
                .any(|warning| warning.contains("unwound inside 2 of its sleeps")),
            "{:?}",
            coordinator.run.warnings()
        );
    });
}

pub(super) fn run_a_wait_that_begins_after_a_shutdown_does_not_wait() {
    bounded("a wait after a shutdown", || {
        let tasks = [WideTask::independent("alpha")];
        let mut wide = Wide::started_with(
            "wait-after-shutdown",
            &tasks,
            1,
            WidePlans::default(),
            holding(&tasks, &[]),
        );
        let mut hooks = wide.env.hooks();
        let seams = wide.env.seams();
        let pipelines = wide.env.pipelines();
        let mut coordinator = coordinator_of(
            &mut wide.run,
            &seams,
            &mut hooks,
            &pipelines,
            BTreeMap::new(),
        );
        coordinator
            .handle(Origin::Pipeline, ToCoordinator::Shutdown)
            .expect("the shutdown is applied");
        let started = crate::util::test_ambient::instant_now();
        let stopped = crate::workspace_manager::EffectHooks::registry_pause(
            &mut coordinator,
            Duration::from_secs(60),
        )
        .expect_err("a wait that begins after a shutdown stops at once");
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "the wait did not wait out its length"
        );
        assert!(stopped.to_string().contains("met a shutdown"), "{stopped}");
        assert_eq!(coordinator.wakes, 0, "no wake was asked for");
    });
}

pub(super) fn run_a_wait_after_its_timer_has_stopped_refuses_at_once_and_never_sleeps() {
    bounded("a wait with no timer", || {
        let tasks = [WideTask::independent("alpha")];
        let mut wide = Wide::started_with(
            "timer-stopped",
            &tasks,
            1,
            WidePlans::default(),
            holding(&tasks, &[]),
        );
        let mut hooks = wide.env.hooks();
        let seams = wide.env.seams();
        let pipelines = wide.env.pipelines();
        let mut coordinator = coordinator_of(
            &mut wide.run,
            &seams,
            &mut hooks,
            &pipelines,
            BTreeMap::new(),
        );
        assert_eq!(coordinator.timer.stop(), None);
        let slept = crate::workspace_manager::fixture::slept_pauses();
        let started = crate::util::test_ambient::instant_now();
        let stopped = crate::workspace_manager::EffectHooks::registry_pause(
            &mut coordinator,
            Duration::from_secs(60),
        )
        .expect_err("a wait that cannot be timed refuses");
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "the wait did not wait out its length"
        );
        assert_eq!(crate::workspace_manager::fixture::slept_pauses(), slept);
        assert!(
            matches!(&coordinator.interrupt, Some(Interrupt::Failed(UpstrokeError::Refused { message }))
                if message.contains("wait timer has stopped")),
            "the command ends on the typed refusal"
        );
        assert!(
            stopped
                .to_string()
                .contains("an error that ends the command"),
            "{stopped}"
        );
    });
}
