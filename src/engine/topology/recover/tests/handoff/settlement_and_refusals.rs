#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::super::*;

pub(super) fn run_the_driver_settles_an_outage_from_the_folds_deferral_count() {
    use crate::engine::topology::run::{Progress, RunSeams, TopologyRun};
    use crate::engine::topology::select::Ceiling;

    let fixture = Fixture::build(
        "driver-outage",
        Damage {
            extra: vec![
                dispatched(),
                attempt_started(1),
                attempt_finished(
                    1,
                    AttemptSettlement::Closed {
                        transition: SettlementTransition::Deferred {
                            defers: 1,
                            reason: "the pool was exhausted".to_owned(),
                        },
                        lease: LeaseDisposition::PredictedReleased,
                    },
                ),
            ],
            ..Damage::default()
        },
    );
    let harness = harness();
    let (_recovered, handle) =
        resume_with_real_refs(&fixture, &harness).expect("the healthy resume completes");

    let mut run = TopologyRun::resumed(handle, fixture.inputs(), Ceiling::unlimited());
    let mut hooks = HarnessTopologyHooks::new(Arc::clone(&harness));
    let sleeper = RecordingSleeper::default();
    let manager = fixture.manager();
    let runner = RecordingRunner::editing();
    let adapters = crate::engine::topology::scaffold::ScaffoldAdapters::rate_limiting();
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

    let progress = run
        .step(&seams, &mut hooks)
        .expect("the branch settles an outage");

    let Progress::Settled {
        accepted,
        spent_attempt,
        ..
    } = progress
    else {
        panic!("the ready-dispatch branch did not settle: {progress:?}");
    };
    assert!(
        !accepted,
        "a rate-limited worker produced nothing to accept"
    );

    assert!(
        !spent_attempt,
        "an outage spent one of the rung's attempts, which is the cell \
         `ladder::spends_allowance` exists to get right"
    );

    let settlements: Vec<u32> = TopologyFold::parse_log(&fixture.log_bytes())
        .expect("the log parses")
        .into_iter()
        .filter_map(|event| match event.body {
            TopologyEventBody::AttemptFinished { data } => match data.settlement {
                AttemptSettlement::Closed {
                    transition: SettlementTransition::Deferred { defers, .. },
                    ..
                } => Some(defers),
                _ => None,
            },
            _ => None,
        })
        .collect();
    assert_eq!(
        settlements,
        vec![1, 2],
        "the second deferral did not continue the first. A driver reading a \
         process-local zero records `1` here and defers forever"
    );
}

pub(super) fn run_the_driver_parks_an_attempt_with_the_question_it_raised() {
    use crate::engine::topology::run::{Progress, RunSeams, TopologyRun};
    use crate::engine::topology::select::Ceiling;

    let fixture = Fixture::healthy("driver-parks");
    let harness = harness();
    let (_recovered, handle) =
        resume_with_real_refs(&fixture, &harness).expect("the healthy resume completes");

    let mut run = TopologyRun::resumed(handle, fixture.inputs(), Ceiling::unlimited());
    let mut hooks = HarnessTopologyHooks::new(Arc::clone(&harness));
    let sleeper = RecordingSleeper::default();
    let manager = fixture.manager();
    let runner = RecordingRunner::editing();
    let adapters = crate::engine::topology::scaffold::ScaffoldAdapters::asking();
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

    let progress = run.step(&seams, &mut hooks).expect("the branch parks");

    let Progress::Settled {
        accepted,
        spent_attempt,
        ..
    } = progress
    else {
        panic!("the ready-dispatch branch did not settle: {progress:?}");
    };
    assert!(
        !accepted,
        "an agent that asked a question produced no verdict"
    );

    assert!(
        !spent_attempt,
        "a park spent one of the rung's attempts, which is the cell the \
         allowance fix exists for"
    );

    let parked = TopologyFold::parse_log(&fixture.log_bytes())
        .expect("the log parses")
        .into_iter()
        .find_map(|event| match event.body {
            TopologyEventBody::AttemptFinished { data } => match data.settlement {
                AttemptSettlement::Closed {
                    transition: SettlementTransition::Parked { question },
                    ..
                } => Some(question),
                _ => None,
            },
            _ => None,
        })
        .expect("a parking settlement is durable");

    assert_eq!(parked.id, crate::ir::QuestionId("q-park-fixed".to_owned()));
    assert_eq!(parked.key, TaskKey(0));
    assert_eq!(parked.kind, crate::ir::QuestionKind::Clarify);

    assert!(
        parked.context.contains("stopped and asked for a decision"),
        "the context is not `question_context`'s: {}",
        parked.context
    );
    assert!(
        parked
            .context
            .contains("two incompatible \\\n                      formats")
            || parked.context.contains("incompatible"),
        "the agent's own words are not quoted back: {}",
        parked.context
    );
    assert_eq!(
        parked.options,
        crate::engine::coordinator::topology_question_options(crate::ir::QuestionKind::Clarify),
        "the options are the schema-4 list, which promises nothing about typed text"
    );
}

pub(super) fn run_the_driver_refuses_a_tree_a_filter_has_transformed() {
    use crate::engine::topology::run::{Progress, RunSeams, TopologyRun};
    use crate::engine::topology::select::Ceiling;

    let fixture = Fixture::healthy("driver-filtered");
    let harness = harness();
    let (_recovered, handle) =
        resume_with_real_refs(&fixture, &harness).expect("the healthy resume completes");

    let mut run = TopologyRun::resumed(handle, fixture.inputs(), Ceiling::unlimited());
    let mut hooks = HarnessTopologyHooks::new(Arc::clone(&harness));
    let sleeper = RecordingSleeper::default();
    let manager = fixture.manager();
    let runner = RecordingRunner::filtering();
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

    let progress = run
        .step(&seams, &mut hooks)
        .expect("the branch settles the refusal");

    let Progress::Settled { accepted, .. } = progress else {
        panic!("the ready-dispatch branch did not settle: {progress:?}");
    };
    assert!(
        !accepted,
        "a tree a filter has transformed was accepted, so the ladder's third \
         cheap rung did not run"
    );

    let failure = TopologyFold::parse_log(&fixture.log_bytes())
        .expect("the log parses")
        .into_iter()
        .find_map(|event| match event.body {
            TopologyEventBody::AttemptFinished { data } => data.record.failure.clone(),
            _ => None,
        })
        .expect("the settlement records a failure");

    assert_eq!(failure.kind, crate::ladder::FailureKind::ReviewInputOpaque);
    assert_eq!(failure.origin, crate::ladder::FailureOrigin::Reviewer);
    assert!(
        failure.reason.contains("filter"),
        "the reason is not the policy's: {}",
        failure.reason
    );
}

pub(super) fn run_a_refused_step_leaves_no_entitlement_held() {
    use crate::engine::topology::run::{Progress, RunSeams, TopologyRun};
    use crate::engine::topology::select::Ceiling;

    let fixture = Fixture::build(
        "refused-entitlement",
        Damage {
            extra: vec![
                dispatched(),
                attempt_started(1),
                attempt_finished(
                    1,
                    AttemptSettlement::Closed {
                        transition: SettlementTransition::Retry,
                        lease: LeaseDisposition::PredictedReleased,
                    },
                ),
            ],
            ..Damage::default()
        },
    );

    let harness = harness();
    let runtime = runtime_holding_the_record();
    let certifies = AlwaysCertifies;
    let given = Given::healthy(&fixture, &runtime, &certifies);
    let (outcome, _) = resume_holding(&fixture, &harness, &given);
    let (_recovered, handle) = outcome.expect("the healthy resume completes");

    let mut run = TopologyRun::resumed(
        handle,
        fixture.inputs(),
        Ceiling {
            run_usd: Some(0.000_001),
            task_usd: None,
        },
    );
    assert!(
        run.spend().run_total() > 0.000_001,
        "the seeded attempt must cost more than the ceiling, or this test drives \
         an ordinary dispatch and asserts nothing about a refusal"
    );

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

    let progress = run.step(&seams, &mut hooks).expect("the ceiling refuses");
    assert!(
        matches!(progress, Progress::BudgetExceeded),
        "the seeded spend did not breach the ceiling: {progress:?}"
    );
    assert!(
        !run.holds_entitlement(),
        "the refused step is still holding a pipeline entitlement. At \
         `max_parallel = 1` that is the whole pipeline, held by a step that \
         did nothing"
    );
}

pub(super) fn run_the_driver_spends_the_allowance_the_log_records() {
    use crate::engine::topology::run::{Progress, RunSeams, TopologyRun};
    use crate::engine::topology::select::Ceiling;

    let fixture = Fixture::build(
        "driver-allowance",
        Damage {
            extra: vec![
                dispatched(),
                attempt_started(1),
                attempt_finished(
                    1,
                    AttemptSettlement::Closed {
                        transition: SettlementTransition::Retry,
                        lease: LeaseDisposition::PredictedReleased,
                    },
                ),
            ],
            ..Damage::default()
        },
    );
    let harness = harness();
    let (_recovered, handle) =
        resume_with_real_refs(&fixture, &harness).expect("the healthy resume completes");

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

    let progress = run
        .step(&seams, &mut hooks)
        .expect("the second attempt settles");
    let Progress::Settled { accepted, .. } = progress else {
        panic!("the ready-dispatch branch did not settle: {progress:?}");
    };
    assert!(!accepted, "an agent error is not an acceptable attempt");

    let last = TopologyFold::parse_log(&fixture.log_bytes())
        .expect("the log parses")
        .into_iter()
        .filter_map(|event| match event.body {
            TopologyEventBody::AttemptFinished { data } => Some(data.settlement),
            _ => None,
        })
        .next_back()
        .expect("the attempt settled");

    let AttemptSettlement::Closed { transition, .. } = last else {
        panic!("the second attempt did not close its generation: {last:?}");
    };
    let SettlementTransition::Parked { question } = transition else {
        panic!(
            "the second attempt on a two-attempt rung with nowhere to escalate \
             settled as {transition:?}. A driver reading a constant \
             `attempts_on_rung: 1` gets `Retry` here and the task retries forever"
        );
    };

    assert!(
        question.context.contains("2 attempt(s)"),
        "the question quotes the wrong attempt count: {}",
        question.context
    );
}
