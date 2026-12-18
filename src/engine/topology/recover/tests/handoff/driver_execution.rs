#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::super::*;

pub(super) fn run_the_driver_takes_over_from_the_recovery_order_and_steps() {
    use crate::engine::topology::run::{Progress, RunSeams, TopologyRun};
    use crate::engine::topology::select::Ceiling;

    let fixture = Fixture::healthy("driver-steps");
    let harness = harness();
    let (_recovered, handle) =
        resume_with_real_refs(&fixture, &harness).expect("the healthy resume completes");

    let mut run = TopologyRun::resumed(handle, fixture.inputs(), Ceiling::unlimited());
    let mut hooks = HarnessTopologyHooks::new(Arc::clone(&harness));
    let sleeper = RecordingSleeper::default();
    let manager = fixture.manager();
    let runner = RecordingRunner::default();
    let adapters = crate::engine::topology::scaffold::ScaffoldAdapters::new();
    let paths = crate::rundir::RunPaths::with_private_root(
        &fixture.repo_root,
        &fixture.started.run_id,
        &fixture.private_root,
    );
    paths.create().expect("the run directories are creatable");
    let plans = crate::engine::assembly::FrozenPlans {
        adapters: &adapters,
        paths: &paths,
        gates: &[],
        pools: &[],
        caps: &[],
        worker_timeout: std::time::Duration::from_secs(300),
        decisions: &[],
    };
    let seams = RunSeams {
        manager: &manager,
        clock: &Frozen,
        sleeper: &sleeper,
        runner: &runner,
        adapters: &adapters,
        paths: &paths,
        plans: &plans,
        reviews: &crate::engine::attempt::LegacyReviewPasses,
        input_policy: &crate::engine::attempt::LegacyReviewInputPolicy,
        answers: &crate::interaction::UnattendedAnswers,
        ids: &FixedIds,
        halts_run: false,
    };

    let kinds_before = durable_kinds(&fixture);
    let progress = run
        .step(&seams, &mut hooks)
        .expect("the branch performs its first four clauses");

    let Progress::Settled {
        key,
        accepted,
        spent_attempt,
    } = progress
    else {
        panic!("the ready-dispatch branch did not run an attempt: {progress:?}");
    };
    assert_eq!(key, TaskKey(0));

    assert!(
        !accepted,
        "a worker that edited nothing was judged acceptable, which means the \
         cheap rungs of the verification ladder did not run"
    );

    assert_eq!(
        durable_kinds(&fixture),
        {
            let mut expected = kinds_before.clone();
            expected.push("task_dispatched".to_owned());
            expected.push("attempt_started".to_owned());
            expected.push("attempt_finished".to_owned());
            expected
        },
        "the whole branch, in order: the dispatch, the attempt, the settlement"
    );

    assert!(
        spent_attempt,
        "an attempt whose worker ran and produced a diff to judge did not spend \
         one of its rung's attempts"
    );

    assert!(
        !runner.requests().is_empty(),
        "the attempt appended `attempt_started` and never spawned anything"
    );

    let recorded = TopologyFold::parse_log(&fixture.log_bytes())
        .expect("the log parses")
        .into_iter()
        .find_map(|event| match event.body {
            TopologyEventBody::TaskDispatched { data } => Some(data.lease),
            _ => None,
        })
        .expect("the dispatch is durable");
    let LeaseGrant::Predicted { paths: recorded } = recorded else {
        panic!("an ordinary dispatch takes a predicted lease")
    };
    assert_eq!(
        Some(recorded),
        run.fold().predicted_region(ALPHA),
        "the region in the log is the one the fold admitted on. Compared \
         against the fold rather than against a literal, because a literal \
         would agree with whichever derivation this test happened to use"
    );

    assert_eq!(
        run.entitlements_held(),
        0,
        "the dispatch reservation was converted at `task_dispatched`, not left \
         held across the refusal. A leaked entitlement here is
         `PR7-INTEGRATION-NO-ENTITLEMENT`'s failure wearing a different hat: at \
         the only width production creates, one held entitlement is a full \
         pipeline and nothing is ever selected again"
    );
}

pub(super) fn run_the_driver_carries_an_accepted_attempt_through_the_candidate_sequence() {
    use crate::engine::topology::run::{Progress, RunSeams, TopologyRun};
    use crate::engine::topology::select::Ceiling;

    let fixture = Fixture::healthy("driver-promotes");
    let harness = harness();
    let (_recovered, handle) =
        resume_with_real_refs(&fixture, &harness).expect("the healthy resume completes");

    let mut run = TopologyRun::resumed(handle, fixture.inputs(), Ceiling::unlimited());
    let mut hooks = TracedHooks::new(&harness);
    let sleeper = RecordingSleeper::default();
    let manager = fixture.manager();
    let runner = RecordingRunner::editing();
    let adapters = crate::engine::topology::scaffold::ScaffoldAdapters::new();
    let paths = crate::rundir::RunPaths::with_private_root(
        &fixture.repo_root,
        &fixture.started.run_id,
        &fixture.private_root,
    );
    paths.create().expect("the run directories are creatable");
    let plans = crate::engine::assembly::FrozenPlans {
        adapters: &adapters,
        paths: &paths,
        gates: &[],
        pools: &[],
        caps: &[],
        worker_timeout: std::time::Duration::from_secs(300),
        decisions: &[],
    };
    let seams = RunSeams {
        manager: &manager,
        clock: &Frozen,
        sleeper: &sleeper,
        runner: &runner,
        adapters: &adapters,
        paths: &paths,
        plans: &plans,
        reviews: &crate::engine::attempt::LegacyReviewPasses,
        input_policy: &crate::engine::attempt::LegacyReviewInputPolicy,
        answers: &crate::interaction::UnattendedAnswers,
        ids: &FixedIds,
        halts_run: false,
    };

    let kinds_before = durable_kinds(&fixture);
    let progress = run
        .step(&seams, &mut hooks)
        .expect("the branch performs its first four clauses");

    let Progress::Settled { key, accepted, .. } = progress else {
        panic!("the ready-dispatch branch did not run an attempt: {progress:?}");
    };
    assert_eq!(key, TaskKey(0));
    assert!(
        accepted,
        "the worker left a change and the plan configures no gates or reviewers, \
     so nothing could reject it"
    );

    assert_eq!(
        durable_kinds(&fixture),
        {
            let mut expected = kinds_before.clone();
            expected.push("task_dispatched".to_owned());
            expected.push("attempt_started".to_owned());
            expected.push("candidate_prepared".to_owned());
            expected.push("task_candidate_created".to_owned());
            expected
        },
        "the whole branch, in the order the packet specifies"
    );

    assert_eq!(
        hooks.timeline.order(&[
            EffectSiteId::Object(ObjectSite::CandidateCommitTree),
            EffectSiteId::Ref(RefSite::PinCandidatePrepared),
            EffectSiteId::Event(EventSite::Append),
            EffectSiteId::Ref(RefSite::CreateCandidates),
            EffectSiteId::Ref(RefSite::DeleteCandidatePin),
            EffectSiteId::Worktree(WorktreeSite::Remove),
        ]),
        vec![
            "Event.Append".to_owned(),
            "Event.Append".to_owned(),
            "Object.CandidateCommitTree".to_owned(),
            "Ref.PinCandidatePrepared".to_owned(),
            "Event.Append".to_owned(),
            "Ref.CreateCandidates".to_owned(),
            "Event.Append".to_owned(),
            "Ref.DeleteCandidatePin".to_owned(),
            "Worktree.Remove".to_owned(),
        ],
        "the driver's candidate sequence, as one observed order over both families"
    );
}

pub(super) fn run_a_runs_spend_is_the_same_live_as_on_replay() {
    use crate::engine::topology::run::{RunSeams, TopologyRun};
    use crate::engine::topology::select::{Ceiling, Spend};

    let fixture = Fixture::healthy("spend-parity");
    let harness = harness();
    let (_recovered, handle) =
        resume_with_real_refs(&fixture, &harness).expect("the healthy resume completes");

    let mut run = TopologyRun::resumed(handle, fixture.inputs(), Ceiling::unlimited());
    let mut hooks = HarnessTopologyHooks::new(Arc::clone(&harness));
    let sleeper = RecordingSleeper::default();
    let manager = fixture.manager();
    let runner = RecordingRunner::editing();
    let adapters = crate::engine::topology::scaffold::ScaffoldAdapters::new();
    let paths = crate::rundir::RunPaths::with_private_root(
        &fixture.repo_root,
        &fixture.started.run_id,
        &fixture.private_root,
    );
    paths.create().expect("the run directories are creatable");
    let plans = crate::engine::assembly::FrozenPlans {
        adapters: &adapters,
        paths: &paths,
        gates: &[],
        pools: &[],
        caps: &[],
        worker_timeout: std::time::Duration::from_secs(300),
        decisions: &[],
    };
    let seams = RunSeams {
        manager: &manager,
        clock: &Frozen,
        sleeper: &sleeper,
        runner: &runner,
        adapters: &adapters,
        paths: &paths,
        plans: &plans,
        reviews: &crate::engine::attempt::LegacyReviewPasses,
        input_policy: &crate::engine::attempt::LegacyReviewInputPolicy,
        answers: &crate::interaction::UnattendedAnswers,
        ids: &FixedIds,
        halts_run: false,
    };

    run.step(&seams, &mut hooks)
        .expect("the accepted attempt runs the candidate sequence");

    let live = run.spend().run_total();

    let events = TopologyFold::parse_log(&fixture.log_bytes()).expect("the log parses");
    let replayed = Spend::replay(&events).run_total();

    assert!(
        live > 0.0,
        "the fixture priced nothing, so this asserts two zeroes and proves \
         nothing: give the scaffold adapter a cost"
    );
    assert!(
        (live - replayed).abs() < 1e-9,
        "a live run and a replay of its own log price it differently: live \
         {live}, replay {replayed}. A resumed run would refuse work it could \
         afford, or buy work it could not"
    );
}

#[derive(Clone, Default)]
struct Timeline(Arc<Mutex<Vec<String>>>);

impl Timeline {
    fn push(&self, site: EffectSiteId, phase: HookPhase) {
        if phase != HookPhase::Before {
            return;
        }
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(site.to_string());
    }

    fn order(&self, of_interest: &[EffectSiteId]) -> Vec<String> {
        let names: Vec<String> = of_interest.iter().map(ToString::to_string).collect();
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .filter(|seen| names.contains(seen))
            .cloned()
            .collect()
    }
}

struct TracedEffects {
    inner: crate::workspace_manager::HarnessEffects,
    timeline: Timeline,
}

impl crate::workspace_manager::EffectHooks for TracedEffects {
    fn phase(
        &mut self,
        site: EffectSiteId,
        phase: HookPhase,
    ) -> crate::topology::effects::Injection {
        let answered = self.inner.phase(site, phase);
        self.timeline.push(site, phase);
        answered
    }

    fn durability_ledger(&self) -> crate::util::DurabilityLedger {
        self.inner.durability_ledger()
    }

    fn refusal_cause(&self) -> Option<String> {
        self.inner.refusal_cause()
    }
}

struct TracedEvents {
    inner: crate::events::log::HarnessEventHooks,
    timeline: Timeline,
}

impl crate::events::log::EventHooks for TracedEvents {
    fn phase(&mut self, site: crate::topology::effects::EventSite, phase: HookPhase) {
        self.inner.phase(site, phase);
        self.timeline.push(EffectSiteId::Event(site), phase);
    }
}

struct TracedHooks {
    effects: TracedEffects,
    events: TracedEvents,
    rest: HarnessTopologyHooks,
    timeline: Timeline,
}

impl TracedHooks {
    fn new(harness: &Arc<Mutex<HookHarness>>) -> Self {
        let timeline = Timeline::default();
        Self {
            effects: TracedEffects {
                inner: crate::workspace_manager::HarnessEffects::new(Arc::clone(harness)),
                timeline: timeline.clone(),
            },
            events: TracedEvents {
                inner: crate::events::log::HarnessEventHooks::new(Arc::clone(harness)),
                timeline: timeline.clone(),
            },
            rest: HarnessTopologyHooks::new(Arc::clone(harness)),
            timeline,
        }
    }
}

impl TopologyHooks for TracedHooks {
    fn effects(&mut self) -> &mut dyn crate::workspace_manager::EffectHooks {
        &mut self.effects
    }

    fn rundir(&mut self) -> &mut dyn crate::rundir::RunDirHooks {
        self.rest.rundir()
    }

    fn events(&mut self) -> &mut dyn crate::events::log::EventHooks {
        &mut self.events
    }

    fn container(&mut self) -> &mut dyn crate::runner::container::ContainerHooks {
        self.rest.container()
    }

    fn spawn(&mut self) -> &mut dyn crate::agent::proc::SpawnHooks {
        self.rest.spawn()
    }
}

pub(super) fn run_the_loop_continues_an_attempt_recovery_recreated() {
    use crate::engine::topology::run::{Progress, RunSeams, TopologyRun};
    use crate::engine::topology::select::Ceiling;

    let fixture = Fixture::build(
        "continue-open",
        Damage {
            open_generation: true,
            ..Damage::default()
        },
    );
    let harness = harness();
    let runtime = runtime_holding_the_record();
    let certifies = AlwaysCertifies;
    let given = Given::healthy(&fixture, &runtime, &certifies);

    let (outcome, _) = resume_holding(&fixture, &harness, &given);
    let (_recovered, handle) = outcome.expect("the healthy resume completes");

    let mut run = TopologyRun::resumed(handle, fixture.inputs(), Ceiling::unlimited());
    let mut hooks = HarnessTopologyHooks::new(Arc::clone(&harness));
    let sleeper = RecordingSleeper::default();
    let manager = fixture.manager();
    let runner = RecordingRunner::editing();
    let adapters = crate::engine::topology::scaffold::ScaffoldAdapters::erroring();
    let paths = crate::rundir::RunPaths::with_private_root(
        &fixture.repo_root,
        &fixture.started.run_id,
        &fixture.private_root,
    );
    paths.create().expect("the run directories are creatable");
    let plans = crate::engine::assembly::FrozenPlans {
        adapters: &adapters,
        paths: &paths,
        gates: &[],
        pools: &[],
        caps: &[],
        worker_timeout: std::time::Duration::from_secs(300),
        decisions: &[],
    };
    let seams = RunSeams {
        manager: &manager,
        clock: &Frozen,
        sleeper: &sleeper,
        runner: &runner,
        adapters: &adapters,
        paths: &paths,
        plans: &plans,
        reviews: &crate::engine::attempt::LegacyReviewPasses,
        input_policy: &crate::engine::attempt::LegacyReviewInputPolicy,
        answers: &crate::interaction::UnattendedAnswers,
        ids: &FixedIds,
        halts_run: false,
    };

    let before = durable_kinds(&fixture);
    assert_eq!(
        before.iter().filter(|k| *k == "task_dispatched").count(),
        1,
        "the fixture must leave exactly one dispatch for the continuation to reuse"
    );

    let progress = run
        .step(&seams, &mut hooks)
        .expect("the loop continues the attempt rather than stalling");
    let Progress::Settled { key, .. } = progress else {
        panic!("the ready-dispatch branch did not continue the attempt: {progress:?}");
    };
    assert_eq!(key, TaskKey(0));

    let after = durable_kinds(&fixture);
    assert_eq!(
        after.iter().filter(|k| *k == "task_dispatched").count(),
        1,
        "the continuation opened a fresh generation instead of continuing the \
         one recovery recreated — `T-DISPATCH` says continue attempt, no spend \
         repeats"
    );
    assert_eq!(
        after.iter().filter(|k| *k == "attempt_started").count(),
        1,
        "the continuation started no attempt, so the entitlement is still held \
         by a generation nothing can drive"
    );
}
