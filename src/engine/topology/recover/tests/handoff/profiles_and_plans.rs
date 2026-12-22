#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::super::*;

pub(super) fn run_a_run_assembled_with_a_profiled_pool_hands_its_worker_that_profile() {
    use crate::capacity::{Pool, PoolKind};
    use crate::engine::topology::profiled::profiled;
    use crate::engine::topology::run::{RunSeams, TopologyRun};
    use crate::engine::topology::select::Ceiling;

    let fixture = Fixture::healthy("driver-profiled");
    let harness = harness();
    let (_recovered, handle) =
        resume_with_real_refs(&fixture, &harness).expect("the healthy resume completes");

    let mut run = TopologyRun::resumed(handle, fixture.inputs(), Ceiling::unlimited());
    let mut hooks = HarnessTopologyHooks::new(Arc::clone(&harness));
    let sleeper = RecordingSleeper::default();
    let manager = fixture.manager();
    let profile = fixture.repo_root.join("profiles").join("personal");
    let mut pool = Pool::discovered("max", PoolKind::SubscriptionWindow, AGENT, Vec::new());
    pool.profile = Some(profile.to_string_lossy().into_owned());
    let pools = vec![pool];
    let recording = Arc::new(RecordingRunner::default());
    let runner = profiled(Arc::clone(&recording) as Arc<dyn Runner>, &pools);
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
        pools: &pools,
        caps: &[],
        worker_timeout: std::time::Duration::from_secs(300),
        decisions: &[],
    };
    let seams = RunSeams {
        manager: &manager,
        clock: &Frozen,
        sleeper: &sleeper,
        runner: &*runner,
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
        .expect("the branch performs its first four clauses");

    let requests = recording.requests();
    let workers: Vec<&RunnerRequest> = requests
        .iter()
        .filter(|request| request.role == crate::runner::ExecutionRole::Implement)
        .collect();
    assert!(
        !workers.is_empty(),
        "the step ran no worker, so there is nothing to read a profile from: {requests:?}"
    );
    for worker in workers {
        assert_eq!(
            worker.agent.as_ref().map(crate::runner::AgentId::as_str),
            Some(AGENT),
            "the fixture's worker is the profiled pool's agent"
        );
        assert_eq!(
            worker.credential_profile.as_deref(),
            Some(profile.as_path()),
            "the worker reached the runner without its agent's bound profile"
        );
    }
    for request in requests.iter().filter(|request| request.agent.is_none()) {
        assert_eq!(
            request.credential_profile, None,
            "a request with no agent was given a profile: {request:?}"
        );
    }
}

pub(super) fn run_a_reviewer_runs_at_the_review_effort_not_the_implementers() {
    let fixture = Fixture::healthy("review-effort");
    let harness = harness();
    let runtime = runtime_holding_the_record();
    let certifies = AlwaysCertifies;
    let given = Given::healthy(&fixture, &runtime, &certifies);
    let (outcome, _) = resume_holding(&fixture, &harness, &given);
    let (_recovered, handle) = outcome.expect("the healthy resume completes");

    let entry = handle
        .fold
        .registry()
        .and_then(|registry| registry.get(TaskKey(0)))
        .expect("the fixture registers alpha");
    assert_eq!(
        entry.ladder.effort.review,
        Effort::Medium,
        "the fixture's review axis moved; this test needs it to differ from the rung's"
    );
    assert_eq!(
        entry
            .ladder
            .effort
            .implementation_for(entry.ladder.rungs[0].tier),
        Effort::High,
        "the fixture's Mid rung moved; this test needs it to differ from review"
    );

    let manager = fixture.manager();
    let adapters = crate::engine::topology::scaffold::ScaffoldAdapters::new();
    let paths = crate::rundir::RunPaths::with_private_root(
        &fixture.repo_root,
        &fixture.started.run_id,
        &fixture.private_root,
    );
    paths.create().expect("the run directories are creatable");
    use crate::engine::topology::scaffold::REVIEW_AGENT;

    let mut reviewer_bound = entry.clone();
    reviewer_bound.reviews.primary = Some(crate::review::PassBinding::new(REVIEW_AGENT, "gpt"));
    let entry = &reviewer_bound;
    let pools = vec![
        crate::capacity::Pool::discovered(
            "the-implementers-pool",
            crate::capacity::PoolKind::SubscriptionWindow,
            AGENT,
            vec![crate::capacity::Source::Signals],
        ),
        crate::capacity::Pool::discovered(
            "the-reviewers-own-pool",
            crate::capacity::PoolKind::SubscriptionWindow,
            REVIEW_AGENT,
            vec![crate::capacity::Source::Signals],
        ),
    ];
    let plans = crate::engine::assembly::FrozenPlans {
        adapters: &adapters,
        paths: &paths,
        gates: &[],
        pools: &pools,
        caps: &[],
        worker_timeout: std::time::Duration::from_secs(300),
        decisions: &[],
    };
    let binding = handle
        .fold
        .frozen_rung_binding(TaskKey(0), 0)
        .expect("rung 0 is frozen");
    let plan = crate::engine::topology::attempt::AttemptPlans::plan(
        &plans,
        &crate::engine::topology::attempt::PlanRequest {
            key: TaskKey(0),
            entry,
            attempt: crate::topology::events::AttemptNumber(1),
            rung: 0,
            binding,
            pool: crate::engine::topology::attempt::AttemptPlans::pool_for(&plans, AGENT),
            workspace: &fixture.repo_root,
            resume_session: None,
            feedback: Vec::new(),
            materialization_observed: None,
        },
    )
    .expect("the plan assembles");

    assert!(
        !plan.reviewers.is_empty(),
        "this fixture plans no reviewer, so the effort below is unasserted"
    );
    assert_eq!(
        plan.pool.as_deref(),
        Some("the-implementers-pool"),
        "the implementer did not resolve its own agent's pool, so a reviewer carrying that value \
         would not tell us anything"
    );
    for reviewer in &plan.reviewers {
        assert_eq!(
            reviewer.agent.as_str(),
            REVIEW_AGENT,
            "reviewer `{}` runs on the implementer's agent, so its pool lookup and the \
             implementer's are one lookup and both behaviours pass",
            reviewer.lens.name()
        );
        assert_eq!(
            reviewer.profile.effort,
            Some(Effort::Medium),
            "reviewer `{}` runs at the implementer's effort",
            reviewer.lens.name()
        );

        assert_eq!(
            reviewer.profile.pool,
            "the-reviewers-own-pool",
            "reviewer `{}` carries pool `{}`",
            reviewer.lens.name(),
            reviewer.profile.pool
        );
    }
    let _ = manager;
}

pub(super) fn run_a_plan_carries_the_credential_profile_of_its_pool() {
    let fixture = Fixture::healthy("plan-profile");
    let harness = harness();
    let runtime = runtime_holding_the_record();
    let certifies = AlwaysCertifies;
    let given = Given::healthy(&fixture, &runtime, &certifies);
    let (outcome, _) = resume_holding(&fixture, &harness, &given);
    let (_recovered, handle) = outcome.expect("the healthy resume completes");

    let entry = handle
        .fold
        .registry()
        .and_then(|registry| registry.get(TaskKey(0)))
        .expect("the fixture registers alpha");
    let adapters = crate::engine::topology::scaffold::ScaffoldAdapters::new();
    let paths = crate::rundir::RunPaths::with_private_root(
        &fixture.repo_root,
        &fixture.started.run_id,
        &fixture.private_root,
    );
    paths.create().expect("the run directories are creatable");

    for profile in [Some("/profiles/implementer"), None] {
        let mut implementers = crate::capacity::Pool::discovered(
            "the-implementers-pool",
            crate::capacity::PoolKind::SubscriptionWindow,
            AGENT,
            vec![crate::capacity::Source::Signals],
        );
        implementers.profile = profile.map(str::to_owned);
        let mut spare = crate::capacity::Pool::discovered(
            "the-implementers-spare-pool",
            crate::capacity::PoolKind::SubscriptionWindow,
            AGENT,
            vec![crate::capacity::Source::Signals],
        );
        spare.profile = Some("/profiles/spare".to_owned());
        let mut reviewers = crate::capacity::Pool::discovered(
            "the-reviewers-own-pool",
            crate::capacity::PoolKind::SubscriptionWindow,
            crate::engine::topology::scaffold::REVIEW_AGENT,
            vec![crate::capacity::Source::Signals],
        );
        reviewers.profile = Some("/profiles/reviewer".to_owned());
        let pools = vec![implementers, reviewers, spare];
        let plans = crate::engine::assembly::FrozenPlans {
            adapters: &adapters,
            paths: &paths,
            gates: &[],
            pools: &pools,
            caps: &[],
            worker_timeout: std::time::Duration::from_secs(300),
            decisions: &[],
        };
        assert_eq!(
            crate::engine::topology::attempt::AttemptPlans::pools_for(&plans, AGENT),
            ["the-implementers-pool", "the-implementers-spare-pool"],
            "the implementer's agent has exactly the two pools the requests below name, in the \
             order the table lists them, and another agent's pool between them is not one"
        );

        for (named, named_profile) in [
            (Some("the-implementers-pool"), profile),
            (Some("the-implementers-spare-pool"), Some("/profiles/spare")),
            (None, None),
        ] {
            let binding = handle
                .fold
                .frozen_rung_binding(TaskKey(0), 0)
                .expect("rung 0 is frozen");
            let plan = crate::engine::topology::attempt::AttemptPlans::plan(
                &plans,
                &crate::engine::topology::attempt::PlanRequest {
                    key: TaskKey(0),
                    entry,
                    attempt: crate::topology::events::AttemptNumber(1),
                    rung: 0,
                    binding,
                    pool: named.map(str::to_owned),
                    workspace: &fixture.repo_root,
                    resume_session: None,
                    feedback: Vec::new(),
                    materialization_observed: None,
                },
            )
            .expect("the plan assembles");

            assert_eq!(
                plan.pool.as_deref(),
                named,
                "the plan is not on the pool its request named, so the profile below would be \
                 another pool's"
            );
            assert_eq!(
                plan.credential_profile,
                named_profile.map(PathBuf::from),
                "the plan on `{named:?}` does not carry that pool's own profile \
                 (`{named_profile:?}`), as written"
            );
        }
    }
}

pub(super) fn run_a_rate_limited_included_pool_never_moves_the_run_to_a_paid_pool_of_its_agent() {
    use crate::capacity::{Allowance, Pool, PoolKind};
    use crate::engine::topology::profiled::profiled;
    use crate::engine::topology::run::{RunSeams, TopologyRun};
    use crate::engine::topology::select::Ceiling;

    for paid_kind in [PoolKind::Credits, PoolKind::ApiKey] {
        for (allowance, budget) in [(Allowance::Auto, "auto"), (Allowance::Units(40.0), "units")] {
            for paid_first in [false, true] {
                let case = format!(
                    "a {paid_kind:?} pool with allowance {allowance}, listed {} the subscription \
                     pool",
                    if paid_first { "before" } else { "after" }
                );
                let fixture = Fixture::healthy(&format!(
                    "paid-pool-{}-{budget}-{}",
                    if paid_kind == PoolKind::Credits {
                        "credits"
                    } else {
                        "api-key"
                    },
                    if paid_first { "first" } else { "second" }
                ));
                let harness = harness();
                let (_recovered, handle) = resume_with_real_refs(&fixture, &harness)
                    .expect("the healthy resume completes");

                let mut run = TopologyRun::resumed(handle, fixture.inputs(), Ceiling::unlimited());
                let mut hooks = HarnessTopologyHooks::new(Arc::clone(&harness));
                let sleeper = RecordingSleeper::default();
                let manager = fixture.manager();
                let included_profile = fixture.repo_root.join("profiles").join("included");
                let paid_profile = fixture.repo_root.join("profiles").join("paid");
                let mut included =
                    Pool::discovered("max", PoolKind::SubscriptionWindow, AGENT, Vec::new());
                included.profile = Some(included_profile.to_string_lossy().into_owned());
                let mut paid = Pool::discovered("paid", paid_kind, AGENT, Vec::new());
                paid.profile = Some(paid_profile.to_string_lossy().into_owned());
                paid.monthly_allowance = allowance;
                let pools = if paid_first {
                    vec![paid, included]
                } else {
                    vec![included, paid]
                };
                let recording = Arc::new(RecordingRunner::editing());
                let runner = profiled(Arc::clone(&recording) as Arc<dyn Runner>, &pools);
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
                    pools: &pools,
                    caps: &[],
                    worker_timeout: std::time::Duration::from_secs(300),
                    decisions: &[],
                };
                let seams = RunSeams {
                    manager: &manager,
                    clock: &Frozen,
                    sleeper: &sleeper,
                    runner: &*runner,
                    adapters: &adapters,
                    paths: &paths,
                    plans: &plans,
                    reviews: &crate::engine::attempt::LegacyReviewPasses,
                    input_policy: &crate::engine::attempt::LegacyReviewInputPolicy,
                    answers: &crate::interaction::UnattendedAnswers,
                    ids: &FixedIds,
                    halts_run: false,
                };

                let events =
                    || TopologyFold::parse_log(&fixture.log_bytes()).expect("the log parses");
                let started = || -> Vec<Option<String>> {
                    events()
                        .into_iter()
                        .filter_map(|event| match event.body {
                            TopologyEventBody::AttemptStarted { data } => Some(data.pool),
                            _ => None,
                        })
                        .collect()
                };
                let mut steps = Vec::new();
                while started().len() < 2 {
                    assert!(
                        steps.len() < 8,
                        "{case}: eight steps started fewer than two attempts: {steps:?}"
                    );
                    steps.push(progress_shape(&run.step(&seams, &mut hooks)));
                }

                assert_eq!(
                    started(),
                    [Some("max".to_owned()), Some("max".to_owned())],
                    "{case}: both attempts start on the agent's included pool. A paid pool is \
                     no candidate while its agent lists an included one, neither to start on \
                     nor to fail over to: {steps:?}"
                );
                let first_settled = events()
                    .into_iter()
                    .find_map(|event| match event.body {
                        TopologyEventBody::AttemptFinished { data } => Some(data.settlement),
                        _ => None,
                    })
                    .expect("the first attempt settled before the second started");
                assert!(
                    matches!(
                        first_settled,
                        AttemptSettlement::Closed {
                            transition: SettlementTransition::Deferred { .. },
                            ..
                        }
                    ),
                    "{case}: the rate-limited attempt is deferred, not retried at once, since \
                     the free paid pool is no candidate to fail over to: {first_settled:?}"
                );

                let requests = recording.requests();
                let workers: Vec<&RunnerRequest> = requests
                    .iter()
                    .filter(|request| request.role == crate::runner::ExecutionRole::Implement)
                    .collect();
                assert!(
                    workers.len() >= 2,
                    "{case}: both started attempts ran a worker: {requests:?}"
                );
                for worker in workers {
                    assert_eq!(
                        worker.credential_profile.as_deref(),
                        Some(included_profile.as_path()),
                        "{case}: a worker ran under another profile than the included pool's"
                    );
                }
            }
        }
    }
}

pub(super) fn run_a_reviewer_is_planned_on_its_agents_included_pool_though_a_paid_one_is_listed_first()
 {
    use crate::capacity::{Allowance, Pool, PoolKind};
    use crate::engine::topology::scaffold::REVIEW_AGENT;

    let fixture = Fixture::healthy("review-paid-pool");
    let harness = harness();
    let runtime = runtime_holding_the_record();
    let certifies = AlwaysCertifies;
    let given = Given::healthy(&fixture, &runtime, &certifies);
    let (outcome, _) = resume_holding(&fixture, &harness, &given);
    let (_recovered, handle) = outcome.expect("the healthy resume completes");

    let entry = handle
        .fold
        .registry()
        .and_then(|registry| registry.get(TaskKey(0)))
        .expect("the fixture registers alpha");
    let mut reviewer_bound = entry.clone();
    reviewer_bound.reviews.primary = Some(crate::review::PassBinding::new(REVIEW_AGENT, "gpt"));
    let entry = &reviewer_bound;

    let adapters = crate::engine::topology::scaffold::ScaffoldAdapters::new();
    let paths = crate::rundir::RunPaths::with_private_root(
        &fixture.repo_root,
        &fixture.started.run_id,
        &fixture.private_root,
    );
    paths.create().expect("the run directories are creatable");

    for paid_kind in [PoolKind::Credits, PoolKind::ApiKey] {
        for allowance in [Allowance::Auto, Allowance::Units(40.0)] {
            let implementers = Pool::discovered(
                "the-implementers-pool",
                PoolKind::SubscriptionWindow,
                AGENT,
                Vec::new(),
            );
            let mut paid = Pool::discovered(
                "the-reviewers-paid-pool",
                paid_kind,
                REVIEW_AGENT,
                Vec::new(),
            );
            paid.profile = Some("/profiles/reviewer-paid".to_owned());
            paid.monthly_allowance = allowance;
            let mut included = Pool::discovered(
                "the-reviewers-included-pool",
                PoolKind::SubscriptionWindow,
                REVIEW_AGENT,
                Vec::new(),
            );
            included.profile = Some("/profiles/reviewer-included".to_owned());

            for (pools, planned) in [
                (
                    vec![implementers.clone(), paid.clone(), included],
                    "the-reviewers-included-pool",
                ),
                (vec![implementers, paid], "the-reviewers-paid-pool"),
            ] {
                let plans = crate::engine::assembly::FrozenPlans {
                    adapters: &adapters,
                    paths: &paths,
                    gates: &[],
                    pools: &pools,
                    caps: &[],
                    worker_timeout: std::time::Duration::from_secs(300),
                    decisions: &[],
                };
                let binding = handle
                    .fold
                    .frozen_rung_binding(TaskKey(0), 0)
                    .expect("rung 0 is frozen");
                let plan = crate::engine::topology::attempt::AttemptPlans::plan(
                    &plans,
                    &crate::engine::topology::attempt::PlanRequest {
                        key: TaskKey(0),
                        entry,
                        attempt: crate::topology::events::AttemptNumber(1),
                        rung: 0,
                        binding,
                        pool: crate::engine::topology::attempt::AttemptPlans::pool_for(
                            &plans, AGENT,
                        ),
                        workspace: &fixture.repo_root,
                        resume_session: None,
                        feedback: Vec::new(),
                        materialization_observed: None,
                    },
                )
                .expect("the plan assembles");

                let names: Vec<&str> = pools.iter().map(|pool| pool.name.as_str()).collect();
                assert!(
                    !plan.reviewers.is_empty(),
                    "{paid_kind:?}, {names:?}: this fixture plans no reviewer, so the pool below \
                     is unasserted"
                );
                for reviewer in &plan.reviewers {
                    assert_eq!(
                        reviewer.agent.as_str(),
                        REVIEW_AGENT,
                        "{paid_kind:?}, {names:?}: reviewer `{}` is not on the agent whose \
                         pools are listed",
                        reviewer.lens.name()
                    );
                    assert_eq!(
                        reviewer.profile.pool,
                        planned,
                        "{paid_kind:?} with allowance {allowance}, listed as {names:?}: reviewer \
                         `{}` is planned on the wrong pool of its agent",
                        reviewer.lens.name()
                    );
                }
            }
        }
    }
}
