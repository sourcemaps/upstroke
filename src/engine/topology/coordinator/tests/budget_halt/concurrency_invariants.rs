#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::super::*;

pub(super) fn concurrent_attempts_at_one_generation_and_attempt_use_distinct_snapshot_slots() {
    let tasks = three();
    let runner = holding(&tasks, &[]);
    let plans = WidePlans {
        reviewers: 2,
        verify_reviewers: 2,
        ..WidePlans::default()
    };
    let mut wide = Wide::started_with("coordinator-st04", &tasks, 3, plans, runner);
    let runner = std::sync::Arc::clone(&wide.env.runner);
    let mut scheduler = Scheduler::seeded(&runner, 7);
    drive(&mut wide, Some(&mut scheduler)).expect("the run completes");
    let widest = scheduler.widest;
    drop(scheduler);
    assert_eq!(widest, 3, "all three attempts were in flight at once");

    let ran = wide.env.runner.ran();
    let mut identities: Vec<String> = ran.iter().map(|entry| entry.invocation.render()).collect();
    let total = identities.len();
    identities.sort();
    identities.dedup();
    assert_eq!(
        identities.len(),
        total,
        "every process had its own InvocationId"
    );

    let snapshots: Vec<(u32, std::path::PathBuf)> = ran
        .iter()
        .filter(|entry| {
            matches!(
                role_of(&entry.invocation),
                Some(AttemptRole::Gate(_) | AttemptRole::ReviewPass(_))
            )
        })
        .filter_map(|entry| {
            attempt_key(&entry.invocation).map(|key| (key, entry.workspace.clone()))
        })
        .collect();
    assert_eq!(
        snapshots.len(),
        9,
        "three tasks, one gate and two reviewers each"
    );
    let mut paths: Vec<&std::path::PathBuf> = snapshots.iter().map(|(_, path)| path).collect();
    paths.sort();
    paths.dedup();
    assert_eq!(
        paths.len(),
        9,
        "no two tasks at generation 0, attempt 1 shared a snapshot slot: {snapshots:?}"
    );
    for (key, path) in &snapshots {
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default();
        assert!(
            name.starts_with(&format!("k{key}-g0-a1-")),
            "task {key}'s snapshot `{name}` names its task"
        );
    }
    assert_eq!(
        wide.run.reservations_peak(),
        1,
        "at most one provisional reservation was ever outstanding"
    );
    assert!(wide.run.invocations_balance());
}

struct Folding {
    inner: crate::engine::topology::seams::HarnessTopologyHooks,
    states: Vec<(usize, Option<RunState>)>,
}

impl TopologyHooks for Folding {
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
        // Each log prefix needs its own state for comparison with replay after the run.
        self.states.push((events.len(), fold.state().cloned()));
    }
}

pub(super) fn live_state_equals_replay_after_every_append_at_width_three() {
    let tasks = three();
    let runner = holding(&tasks, &[]);
    let mut wide = Wide::started_with("coordinator-st10", &tasks, 3, WidePlans::default(), runner);
    assert!(
        wide.run.invocations_balance() && wide.run.entitlements_held() == 0,
        "the ledgers are empty at coordinator start"
    );
    let runner = std::sync::Arc::clone(&wide.env.runner);
    let mut scheduler = Scheduler::seeded(&runner, 3);
    let mut folding = Folding {
        inner: wide.env.hooks(),
        states: Vec::new(),
    };
    let pipelines = wide.env.pipelines();
    wide.run
        .run_concurrently(
            &wide.env.seams(),
            &pipelines,
            &mut folding,
            Some(&mut scheduler),
        )
        .expect("the run completes");
    drop(scheduler);
    let events = wide.env.durable_events();
    assert!(
        folding.states.len() > 20,
        "{} appends observed",
        folding.states.len()
    );
    for (length, live) in &folding.states {
        let prefix = events.get(..*length).expect("a prefix of the durable log");
        let replayed =
            TopologyFold::replay(wide.env.inputs.clone(), prefix).expect("every prefix replays");
        assert_eq!(
            replayed.state(),
            live.as_ref(),
            "after append {length} the live fold and the replay of the prefix differ"
        );
    }
    assert!(wide.run.invocations_balance(), "balanced at the end");
    assert_eq!(wide.run.entitlements_held(), 0);
}

pub(super) fn a_retained_retry_is_admitted_beside_other_pipelines_and_regates_on_fresh_snapshots() {
    let tasks = three();
    let runner = holding(&tasks, &[(0, 1)]);
    let mut wide = Wide::started_with("coordinator-st15", &tasks, 3, WidePlans::default(), runner);
    let runner = std::sync::Arc::clone(&wide.env.runner);
    let mut scheduler = Scheduler::scripted(
        &runner,
        Box::new(|view: &Quiescent<'_>| {
            released(view, |invocation| attempt_key(invocation) == Some(0))
        }),
    );
    drive(&mut wide, Some(&mut scheduler)).expect("the run completes");
    drop(scheduler);
    let events = wide.env.durable_events();
    let kinds = kinds_of(&events);
    let retry = events
        .iter()
        .position(|event| {
            matches!(&event.body, TopologyEventBody::AttemptStarted { data }
                if data.key == TaskKey(0) && data.attempt == AttemptNumber(2))
        })
        .expect("the retry started");
    let TopologyEventBody::AttemptStarted { data } = &events.get(retry).expect("the retry").body
    else {
        panic!("the retry is an attempt_started");
    };
    assert_eq!(data.generation, GenerationId(0), "the same generation");
    assert!(
        data.resume_session.is_some(),
        "the retained session resumes"
    );
    let others_settled = events.iter().position(|event| {
        matches!(&event.body, TopologyEventBody::CandidatePrepared { data } if data.key != TaskKey(0))
    });
    assert!(
        others_settled.is_some_and(|settled| settled > retry),
        "the retry was admitted while the other tasks were still in flight: {kinds:?}"
    );
    let ran = wide.env.runner.ran();
    let gates: Vec<String> = ran
        .iter()
        .filter(|entry| {
            attempt_key(&entry.invocation) == Some(0)
                && matches!(role_of(&entry.invocation), Some(AttemptRole::Gate(_)))
        })
        .map(|entry| {
            entry
                .workspace
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or_default()
                .to_owned()
        })
        .collect();
    assert_eq!(
        gates,
        gate_snapshot_names(&wide.env.fixture.manager, 0, 0, &[1, 2]),
        "the retry re-gated on a fresh snapshot of its own"
    );
    assert_eq!(count(&events, "task_merged"), 3, "{kinds:?}");
    assert!(wide.run.invocations_balance());
}

pub(super) fn adversarial_orders_with_one_slot_per_agent_and_pool_always_reach_run_finished() {
    let tasks = three();
    for seed in scheduled_here(0..12, &[0]) {
        let runner = holding(&tasks, &[]);
        let plans = WidePlans {
            reviewers: 2,
            verify_reviewers: 2,
            pool: Some("scaffold-pool".to_owned()),
            ..WidePlans::default()
        };
        let mut wide = Wide::started_with(
            &format!("coordinator-deadlock-{seed}"),
            &tasks,
            3,
            plans,
            runner,
        );
        let runner = std::sync::Arc::clone(&wide.env.runner);
        let mut scheduler = Scheduler::seeded(&runner, seed ^ 0xDEAD);
        let mut hooks = wide.env.hooks();
        let pipelines =
            wide.env
                .pipelines_limited(crate::engine::topology::scaffold::SlotLimitsOf::Exactly(
                    1, 1,
                ));
        let progress = wide
            .run
            .run_concurrently(
                &wide.env.seams(),
                &pipelines,
                &mut hooks,
                Some(&mut scheduler),
            )
            .unwrap_or_else(|error| panic!("seed {seed}: {error}"));
        assert_eq!(outcome_of(&progress), RunOutcome::Complete, "seed {seed}");
        assert_eq!(
            scheduler.widest_slotted, 1,
            "seed {seed}: one slot for the agent and the pool admits one agent process at a \
             time (gates take no slot)"
        );
        assert!(
            scheduler.points < 200,
            "seed {seed}: {} steps",
            scheduler.points
        );
        drop(scheduler);
        assert!(wide.run.invocations_balance(), "seed {seed}");
    }
}
