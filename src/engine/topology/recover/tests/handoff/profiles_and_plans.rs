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
