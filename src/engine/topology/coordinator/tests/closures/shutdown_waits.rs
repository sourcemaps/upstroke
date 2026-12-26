#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

struct StoppedInItsWait {
    at: TearAt,
    torn: Torn,
    finish_at_shutdown: bool,
    /// The tasks whose attempts have a charge recorded after the shutdown, in order.
    charged: &'static [u32],
}

fn stopped_in_its_wait(
    tag: &str,
    stop: StoppedInItsWait,
    build: impl FnOnce(&str) -> Wide + Send + 'static,
    order: impl FnOnce(&TearHeld) -> Script<'static> + Send + 'static,
    check: impl FnOnce(&Wide, usize) + Send + 'static,
) {
    let (what, tag) = (tag.to_owned(), tag.to_owned());
    bounded(&what, move || {
        let mut wide = build(&tag);
        let common = wide.env.fixture.manager.common_git_dir().to_path_buf();
        let contended = crate::workspace_manager::contended_attempts(&common);
        let mut hooks = TearHeld::waking(&wide, "foreign-held", stop.at, Wakes::Never);
        hooks.tearing(stop.torn);
        let injected = std::rc::Rc::new(std::cell::Cell::new(None));
        let script = a_shutdown_injected_once_the_tear_stands(
            hooks.planted(),
            std::rc::Rc::clone(&injected),
            stop.finish_at_shutdown.then(|| hooks.plant.clone()),
            order(&hooks),
        );
        let pipelines = wide.env.pipelines();
        let runner = Arc::clone(&wide.env.runner);
        let mut scheduler = Scheduler::scripted(&runner, script);
        let slept = crate::workspace_manager::fixture::slept_pauses();
        let error = wide
            .run
            .run_concurrently(
                &wide.env.seams(),
                &pipelines,
                &mut hooks,
                Some(&mut scheduler),
            )
            .expect_err("a shutdown answered inside the access's wait ends the command");
        drop(scheduler);
        hooks.finish().expect("the tear was planted");
        drop(hooks);
        let Some(at_shutdown) = injected.get() else {
            panic!(
                "the shutdown was injected while the tear stood: it was not, and the command \
                 ended on {error}"
            );
        };
        let warnings = wide.run.warnings().join("\n");
        assert!(
            error.to_string().contains("shut"),
            "the command ends on the shutdown: {error}"
        );
        assert!(
            crate::workspace_manager::contended_attempts(&common) > contended,
            "the access failed on the tear first, so the shutdown came inside its wait"
        );
        assert_eq!(
            crate::workspace_manager::fixture::slept_pauses(),
            slept,
            "no wait of a registry access the coordinator made slept on its thread"
        );
        let events = wide.run.events();
        let after = events
            .get(at_shutdown..)
            .expect("the log holds what it held at the shutdown");
        let appended: Vec<Result<u32, &str>> = after
            .iter()
            .map(|event| match &event.body {
                TopologyEventBody::AttemptCharged { data } => Ok(data.key.0),
                other => Err(other.kind()),
            })
            .collect();
        let expected: Vec<Result<u32, &str>> = stop.charged.iter().copied().map(Ok).collect();
        assert_eq!(
            appended,
            expected,
            "nothing but these tasks' charges was appended after the wait answered the \
             shutdown: {:?}",
            kinds_of(after)
        );
        published_as_the_log_authorizes(&wide);
        assert!(wide.run.invocations_balance(), "{warnings}");
        assert!(
            wide.run.stopped().is_none(),
            "the run reopens when its coordinator is gone"
        );
        check(&wide, at_shutdown);
    });
}

fn two_held_gated(failing: &'static [(u32, u32)]) -> impl FnOnce(&str) -> Wide + Send {
    move |tag| {
        let tasks = two_independent();
        let plans = WidePlans {
            gates: 2,
            ..WidePlans::default()
        };
        Wide::started_with(tag, &tasks, 2, plans, holding(&tasks, failing))
    }
}

fn first_released(_: &TearHeld) -> Script<'static> {
    Box::new(first_invoking)
}

fn beta_settles_first(_: &TearHeld) -> Script<'static> {
    Box::new(beta_settles_while_alpha_holds_its_first_gate)
}

fn workers_of(wide: &Wide, key: u32) -> usize {
    wide.env
        .runner
        .ran()
        .iter()
        .filter(|ran| worker(&ran.invocation) == Some(TaskKey(key)))
        .count()
}

pub(super) fn run_a_shutdown_answered_inside_a_dispatchs_head_check_dispatches_and_spawns_nothing()
{
    stopped_in_its_wait(
        "shutdown-wait-head",
        StoppedInItsWait {
            at: TearAt::Fold(attempt_started_of(0)),
            torn: Torn::CommondirEmpty,
            finish_at_shutdown: true,
            charged: &[],
        },
        two_held,
        first_released,
        |wide, _| {
            let events = wide.run.events();
            assert_eq!(
                of_key(events, "task_dispatched", 1),
                0,
                "{:?}",
                kinds_of(events)
            );
            assert_eq!(
                workers_of(wide, 1),
                0,
                "no pipeline was spawned for the stopped dispatch"
            );
        },
    );
}

pub(super) fn run_a_shutdown_answered_inside_a_dispatchs_intent_starts_no_attempt_and_spawns_nothing()
 {
    stopped_in_its_wait(
        "shutdown-wait-intent",
        StoppedInItsWait {
            at: TearAt::Fold(task_dispatched_of(1)),
            torn: Torn::CommondirEmpty,
            finish_at_shutdown: true,
            charged: &[],
        },
        two_held,
        first_released,
        |wide, _| {
            let events = wide.run.events();
            assert_eq!(
                of_key(events, "task_dispatched", 1),
                1,
                "{:?}",
                kinds_of(events)
            );
            assert_eq!(
                of_key(events, "attempt_started", 1),
                0,
                "{:?}",
                kinds_of(events)
            );
            assert_eq!(
                workers_of(wide, 1),
                0,
                "no pipeline was spawned for the stopped dispatch"
            );
        },
    );
}

// Protocol (standards §10): the slow witness owns the worker that holds its
// access's first contended answer. The build step spawns the worker and
// sends it, with the sender that cancels its wait for that answer, over a
// channel to the check step, its one owner past the run. `finish` cancels
// what is left of that wait and joins the worker; a worker that panicked
// dropped its release unsent, which let the held access go on at once, and
// the witness fails on it rather than passing without the delay it is
// about. A scenario that unwinds first drops the channel, and the drop
// cancels and joins the worker in the same way, saying what it found.
struct DelayedRelease {
    cancel: std::sync::mpsc::Sender<()>,
    worker: Option<std::thread::JoinHandle<()>>,
}

impl DelayedRelease {
    fn finish(&mut self) -> Result<(), String> {
        let Some(worker) = self.worker.take() else {
            return Ok(());
        };
        let _ = self.cancel.send(());
        worker.join().map_err(|_| {
            "the worker that held the access's first contended answer panicked, so its \
             release dropped unsent and the access went on without the delay"
                .to_owned()
        })
    }
}

impl Drop for DelayedRelease {
    fn drop(&mut self) {
        if let Err(why) = self.finish() {
            if std::thread::panicking() {
                crate::workspace_manager::fixture::say(&why);
            } else {
                panic!("{why}");
            }
        }
    }
}

pub(super) fn run_a_delayed_release_whose_worker_panicked_fails_its_witness() {
    let (cancel, _cancelled) = std::sync::mpsc::channel::<()>();
    let worker = std::thread::spawn(|| {
        panic!("an injected failure of a delayed release's worker, before its delay");
    });
    let mut delayed = DelayedRelease {
        cancel,
        worker: Some(worker),
    };
    let finished = delayed.finish();
    assert!(
        matches!(&finished, Err(why) if why.contains("panicked")
            && why.contains("without the delay")),
        "a worker that panicked is reported, not taken for its delay: {finished:?}"
    );
}

pub(super) fn run_a_shutdown_answered_inside_a_slow_dispatchs_intent_starts_no_attempt_and_spawns_nothing()
 {
    let (handing, handed) = std::sync::mpsc::channel::<DelayedRelease>();
    stopped_in_its_wait(
        "shutdown-wait-intent-slow",
        StoppedInItsWait {
            at: TearAt::Fold(task_dispatched_of(1)),
            torn: Torn::CommondirEmpty,
            finish_at_shutdown: true,
            charged: &[],
        },
        move |tag| {
            let wide = two_held(tag);
            let common = wide.env.fixture.manager.common_git_dir().to_path_buf();
            let before = crate::workspace_manager::contended_attempts(&common);
            let release = crate::workspace_manager::hold_next_contended(&common);
            let (cancel, cancelled) = std::sync::mpsc::channel::<()>();
            let worker = std::thread::spawn(move || {
                let deadline = crate::util::test_ambient::instant_now() + BOUND;
                while crate::workspace_manager::contended_attempts(&common) == before
                    && cancelled.try_recv() == Err(std::sync::mpsc::TryRecvError::Empty)
                    && crate::util::test_ambient::instant_now() < deadline
                {
                    std::thread::sleep(Duration::from_millis(1));
                }
                std::thread::sleep(Duration::from_millis(700));
                let _ = release.send(());
            });
            handing
                .send(DelayedRelease {
                    cancel,
                    worker: Some(worker),
                })
                .expect("the check step holds the worker's channel");
            wide
        },
        first_released,
        move |wide, _| {
            let mut delayed = handed
                .try_recv()
                .expect("the build step handed its worker over");
            if let Err(why) = delayed.finish() {
                panic!("{why}");
            }
            let events = wide.run.events();
            assert_eq!(
                of_key(events, "attempt_started", 1),
                0,
                "{:?}",
                kinds_of(events)
            );
            assert_eq!(
                workers_of(wide, 1),
                0,
                "no pipeline was spawned for the stopped dispatch"
            );
        },
    );
}

pub(super) fn run_a_shutdown_answered_inside_a_continued_dispatchs_wait_starts_no_attempt() {
    stopped_in_its_wait(
        "shutdown-wait-continued",
        StoppedInItsWait {
            at: TearAt::Access(attempt_started_of(0), 1),
            torn: Torn::CommondirEmpty,
            finish_at_shutdown: true,
            charged: &[],
        },
        |tag| {
            let tasks = [
                WideTask::independent("alpha"),
                WideTask::independent("beta"),
            ];
            let mut wide = Wide::durable(
                tag,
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
            let (_, resumed) = wide
                .resume(
                    "inc-2",
                    holding(&tasks, &[]),
                    crate::engine::topology::select::Ceiling::unlimited(),
                )
                .expect("the next process resumes with beta's generation open and no attempt");
            resumed
        },
        first_released,
        |wide, _| {
            let events = wide.run.events();
            assert_eq!(
                of_key(events, "attempt_started", 1),
                0,
                "the continuation started no attempt: {:?}",
                kinds_of(events)
            );
            assert_eq!(
                workers_of(wide, 1),
                0,
                "no pipeline was spawned for the continuation"
            );
        },
    );
}

pub(super) fn run_a_shutdown_answered_inside_a_retrys_wait_starts_no_retry() {
    stopped_in_its_wait(
        "shutdown-wait-retry",
        StoppedInItsWait {
            at: TearAt::Fold(retained_attempt_finished_of_beta),
            torn: Torn::CommondirEmpty,
            finish_at_shutdown: true,
            charged: &[1],
        },
        two_held_gated(&[(0, 1)]),
        beta_settles_first,
        |wide, _| {
            let events = wide.run.events();
            assert_eq!(
                of_key(events, "attempt_started", 0),
                1,
                "beta's retry was not started: {:?}",
                kinds_of(events)
            );
        },
    );
}

pub(super) fn run_a_shutdown_answered_inside_a_settlements_wait_promotes_nothing() {
    stopped_in_its_wait(
        "shutdown-wait-settle",
        StoppedInItsWait {
            at: TearAt::Access(attempt_started_of(1), 1),
            torn: Torn::CommondirEmpty,
            finish_at_shutdown: true,
            // Beta's settlement is the transition that stopped, and alpha was at its first gate.
            charged: &[0, 1],
        },
        two_held_gated(&[]),
        beta_settles_first,
        |wide, _| {
            let events = wide.run.events();
            assert_eq!(
                of_key(events, "candidate_prepared", 0),
                0,
                "{:?}",
                kinds_of(events)
            );
            assert_eq!(
                of_key(events, "attempt_finished", 0),
                0,
                "{:?}",
                kinds_of(events)
            );
        },
    );
}

pub(super) fn run_a_shutdown_answered_inside_a_verifications_wait_starts_no_retry() {
    stopped_in_its_wait(
        "shutdown-wait-verify",
        StoppedInItsWait {
            at: TearAt::Access(retained_attempt_finished_of_beta, 2),
            torn: Torn::CommondirEmpty,
            finish_at_shutdown: true,
            charged: &[1],
        },
        two_held_gated(&[(0, 1)]),
        |hooks| alpha_waits_for_the_tear(hooks.planted()),
        |wide, _| {
            let events = wide.run.events();
            assert_eq!(
                of_key(events, "attempt_started", 0),
                1,
                "the verified retry was not started: {:?}",
                kinds_of(events)
            );
        },
    );
}

pub(super) fn run_a_shutdown_answered_inside_a_repairs_wait_starts_no_repair_attempt() {
    stopped_in_its_wait(
        "shutdown-wait-repair",
        StoppedInItsWait {
            at: TearAt::Access(repair_dispatched, 4),
            torn: Torn::CommondirEmpty,
            finish_at_shutdown: true,
            charged: &[],
        },
        |tag| {
            let tasks = [
                WideTask::independent("beta"),
                WideTask::independent("alpha"),
                WideTask::hinted("gamma", &["src/gamma/"], "src/beta/work.txt"),
            ];
            Wide::started_with(tag, &tasks, 3, WidePlans::default(), holding(&tasks, &[]))
        },
        |_| Box::new(alpha_waits_for_gammas_integration),
        |wide, _| {
            let events = wide.run.events();
            let repairs: Vec<u32> = events
                .iter()
                .filter_map(|event| match &event.body {
                    TopologyEventBody::TaskDispatched { data }
                        if data.source_candidate.is_some() =>
                    {
                        Some(data.key.0)
                    }
                    _ => None,
                })
                .collect();
            assert_eq!(repairs.len(), 1, "{:?}", kinds_of(events));
            for key in repairs {
                assert_eq!(
                    of_key(events, "attempt_started", key),
                    0,
                    "the repair started no attempt: {:?}",
                    kinds_of(events)
                );
                assert_eq!(workers_of(wide, key), 0);
            }
        },
    );
}

pub(super) fn run_a_shutdown_answered_inside_an_integrations_decision_prepares_and_publishes_nothing()
 {
    stopped_in_its_wait(
        "shutdown-wait-decide",
        StoppedInItsWait {
            at: TearAt::Access(candidate_created_of_beta, 3),
            torn: Torn::CommondirEmpty,
            finish_at_shutdown: true,
            charged: &[1],
        },
        two_held_gated(&[]),
        beta_settles_first,
        |wide, _| {
            let events = wide.run.events();
            assert_eq!(count(events, "merge_prepared"), 0, "{:?}", kinds_of(events));
            assert_eq!(count(events, "task_merged"), 0, "{:?}", kinds_of(events));
        },
    );
}

pub(super) fn run_a_shutdown_answered_inside_a_publications_wait_publishes_nothing() {
    stopped_in_its_wait(
        "shutdown-wait-publish",
        StoppedInItsWait {
            at: TearAt::Fold(merge_prepared_of_beta),
            torn: Torn::CommondirEmpty,
            finish_at_shutdown: true,
            charged: &[1],
        },
        two_held_gated(&[]),
        beta_settles_first,
        |wide, _| {
            let events = wide.run.events();
            assert_eq!(count(events, "merge_prepared"), 1, "{:?}", kinds_of(events));
            assert_eq!(count(events, "task_merged"), 0, "{:?}", kinds_of(events));
        },
    );
}

pub(super) fn run_a_shutdown_answered_inside_a_publications_swap_recheck_publishes_nothing() {
    stopped_in_its_wait(
        "shutdown-wait-swap-recheck",
        StoppedInItsWait {
            at: TearAt::Access(merge_prepared_of_beta, 2),
            torn: Torn::CommondirEmpty,
            finish_at_shutdown: true,
            charged: &[1],
        },
        two_held_gated(&[]),
        beta_settles_first,
        |wide, _| {
            let events = wide.run.events();
            assert_eq!(count(events, "merge_prepared"), 1, "{:?}", kinds_of(events));
            assert_eq!(count(events, "task_merged"), 0, "{:?}", kinds_of(events));
        },
    );
}

pub(super) fn run_a_shutdown_answered_inside_a_stale_picks_wait_classifies_nothing_into_the_log() {
    stopped_in_its_wait(
        "shutdown-wait-pick",
        StoppedInItsWait {
            at: TearAt::Access(candidate_created_of_gamma, 7),
            torn: Torn::CommondirEmpty,
            finish_at_shutdown: true,
            charged: &[],
        },
        |tag| {
            let tasks = [
                WideTask::independent("beta"),
                WideTask::independent("alpha"),
                WideTask::independent("gamma"),
            ];
            Wide::started_with(tag, &tasks, 3, WidePlans::default(), holding(&tasks, &[]))
        },
        |_| Box::new(alpha_waits_for_gammas_integration),
        |wide, at_shutdown| {
            let events = wide.run.events();
            let after = events.get(at_shutdown..).unwrap_or_default();
            assert_eq!(count(after, "merge_verification_started"), 0);
            assert_eq!(count(after, "merge_rejected"), 0);
        },
    );
}

pub(super) fn run_a_shutdown_answered_inside_a_closures_wait_closes_nothing_further() {
    stopped_in_its_wait(
        "shutdown-wait-closure",
        StoppedInItsWait {
            at: TearAt::Fold(attempt_interrupted),
            torn: Torn::GitdirMissing,
            finish_at_shutdown: true,
            charged: &[],
        },
        halting_on_gamma,
        |_| Box::new(gamma_halts_while_alpha_gates),
        |wide, _| {
            let events = wide.run.events();
            assert_eq!(
                count(events, "attempt_interrupted"),
                1,
                "{:?}",
                kinds_of(events)
            );
            assert_eq!(count(events, "run_finished"), 0, "{:?}", kinds_of(events));
        },
    );
}

pub(super) fn run_a_shutdown_answered_inside_a_finalizations_wait_finalizes_nothing_further() {
    stopped_in_its_wait(
        "shutdown-wait-finalize",
        StoppedInItsWait {
            at: TearAt::Fold(run_finished),
            torn: Torn::CommondirEmpty,
            finish_at_shutdown: true,
            charged: &[],
        },
        two_held,
        first_released,
        |wide, _| {
            let events = wide.run.events();
            assert_eq!(kinds_of(events).last(), Some(&"run_finished"));
            assert!(
                wide.env.fixture.manager.execution_root().exists(),
                "the finalization stopped before it removed the execution root"
            );
        },
    );
}

pub(super) fn run_a_shutdown_answered_inside_a_finalizations_scrub_discovery_finalizes_nothing_further()
 {
    stopped_in_its_wait(
        "shutdown-wait-scrub",
        StoppedInItsWait {
            at: TearAt::Access(run_finished, 1),
            torn: Torn::GitdirUnreadable,
            finish_at_shutdown: true,
            charged: &[],
        },
        two_held,
        first_released,
        |wide, _| {
            let events = wide.run.events();
            assert_eq!(kinds_of(events).last(), Some(&"run_finished"));
            assert!(
                wide.env.fixture.manager.execution_root().exists(),
                "the finalization stopped before the execution root was removed"
            );
        },
    );
}

pub(super) fn run_a_shutdown_answered_inside_a_final_sweeps_wait_removes_nothing_further() {
    stopped_in_its_wait(
        "shutdown-wait-sweep",
        StoppedInItsWait {
            at: TearAt::Access(run_finished, 6),
            torn: Torn::GitdirUnreadable,
            finish_at_shutdown: true,
            charged: &[],
        },
        two_held,
        first_released,
        |wide, _| {
            let events = wide.run.events();
            assert_eq!(kinds_of(events).last(), Some(&"run_finished"));
            assert!(
                wide.env.fixture.manager.execution_root().exists(),
                "the sweep stopped before the execution root was removed"
            );
        },
    );
}
