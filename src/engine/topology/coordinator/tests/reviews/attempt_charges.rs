#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

struct CutAfterAttemptStarted {
    inner: crate::engine::topology::seams::HarnessTopologyHooks,
    harness: Arc<std::sync::Mutex<crate::topology::effects::HookHarness>>,
}

impl CutAfterAttemptStarted {
    fn over(wide: &Wide) -> Self {
        Self {
            inner: wide.env.hooks(),
            harness: Arc::clone(&wide.env.harness),
        }
    }
}

impl TopologyHooks for CutAfterAttemptStarted {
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
        if matches!(
            events.last().map(|event| &event.body),
            Some(TopologyEventBody::AttemptStarted { .. })
        ) {
            self.harness
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .arm(
                    crate::topology::effects::EffectSiteId::Event(
                        crate::topology::effects::EventSite::Append,
                    ),
                    crate::topology::effects::SubEffectPoint::Written,
                    crate::topology::effects::InjectionMode::ErrorReturn,
                )
                .expect("the Event append supports an error return while it writes");
        }
    }
}

fn live_total_is_the_logs(wide: &Wide, key: TaskKey) {
    let events = wide.env.durable_events();
    let replayed = crate::engine::topology::select::Spend::replay(&events);
    let live = wide.run.spend();
    for (what, replayed, live) in [
        ("run", replayed.run_usd(), live.run_usd()),
        ("task", replayed.task_usd(key), live.task_usd(key)),
    ] {
        assert!(
            (replayed - live).abs() < 1e-9,
            "the {what}'s live total {live} is what the log replays, {replayed}: {:?}",
            kinds_of(&events)
        );
    }
}

/// Settles a first attempt that fails its gate, so both totals hold a charge, then cuts off the
/// append of `torn`, which settles the second.
fn the_second_attempts_torn_settlement_is_not_charged(
    tag: &str,
    failing_gates: &[(u32, u32)],
    torn: &str,
) {
    let key = TaskKey(0);
    let tasks = [WideTask::independent("alpha")];
    let mut wide = Wide::started_with(
        tag,
        &tasks,
        1,
        WidePlans::default(),
        RecordingRunner::new().answering(wide_responder(&tasks, failing_gates)),
    );
    let seams = wide.env.seams();
    let mut hooks = wide.env.hooks();
    let settled = wide
        .run
        .step(&seams, &mut hooks)
        .expect("the first attempt settles");
    assert!(
        matches!(
            settled,
            Progress::Settled {
                accepted: false,
                ..
            }
        ),
        "the first attempt fails its gate: {settled:?}"
    );
    assert!(
        wide.run.spend().task_usd(key) > 0.0,
        "the first attempt is charged to its task"
    );
    live_total_is_the_logs(&wide, key);

    let mut hooks = CutAfterAttemptStarted::over(&wide);
    let error = wide
        .run
        .step(&seams, &mut hooks)
        .expect_err("the append that settles the second attempt is cut off")
        .to_string();
    assert!(
        error.contains(&format!("the `{torn}` append"))
            && error.contains("the proven prefix does not contain the line"),
        "the cut append is the second attempt's `{torn}`, and the log does not hold it: {error}"
    );
    let events = wide.env.durable_events();
    let kinds = kinds_of(&events);
    assert_eq!(count(&events, "attempt_started"), 2, "{kinds:?}");
    assert_eq!(
        kinds.last(),
        Some(&"attempt_started"),
        "the log ends before the second attempt's settlement: {kinds:?}"
    );
    live_total_is_the_logs(&wide, key);
}

pub(super) fn a_torn_candidate_append_leaves_the_live_total_with_the_log() {
    the_second_attempts_torn_settlement_is_not_charged(
        "coordinator-torn-candidate-spend",
        &[(0, 1)],
        "candidate_prepared",
    );
}

pub(super) fn a_torn_settlement_append_leaves_the_live_total_with_the_log() {
    the_second_attempts_torn_settlement_is_not_charged(
        "coordinator-torn-settlement-spend",
        &[(0, 1), (0, 2)],
        "attempt_finished",
    );
}
