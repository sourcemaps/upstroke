use super::*;

#[test]
fn the_barrier_is_the_only_topology_route_from_a_proven_prefix_to_an_append_handle() {
    const ENTRY: &str = "into_log_and_fold(";
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let test_modules = {
        let mut all = Vec::new();
        let mut stack = vec![src.clone()];
        while let Some(dir) = stack.pop() {
            for entry in std::fs::read_dir(&dir).expect("src is readable") {
                let path = entry.expect("a directory entry").path();
                if path.is_dir() {
                    stack.push(path);
                } else if path.extension().is_some_and(|ext| ext == "rs") {
                    all.push(path);
                }
            }
        }
        crate::effects::census_domain::whole_file_test_modules(&src, &all, 13)
    };
    let mut stack = vec![src.clone()];
    let mut callers: Vec<(String, usize)> = Vec::new();
    let mut regions: Vec<(String, usize, usize)> = Vec::new();
    let mut scanned = 0_usize;
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).expect("src is readable") {
            let path = entry.expect("a directory entry").path();
            if path.is_dir() {
                stack.push(path);
                continue;
            }
            if path.extension().is_none_or(|ext| ext != "rs") {
                continue;
            }
            let relative = path
                .strip_prefix(&src)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            if !relative.starts_with("engine/topology") {
                continue;
            }
            if test_modules.contains(&path) {
                continue;
            }
            scanned += 1;
            let source = std::fs::read_to_string(&path).expect("a source file");
            let production = crate::effects::production_code(&source);
            let production = production.as_str();
            regions.push((relative.clone(), production.len(), source.len()));

            let count = production
                .match_indices(ENTRY)
                .filter(|(at, _)| !production[..*at].trim_end().ends_with("fn"))
                .count();
            if count > 0 {
                callers.push((relative, count));
            }
        }
    }
    callers.sort();

    assert!(
        scanned >= 4,
        "the walk found only {scanned} topology sources, so its zero counts would prove nothing"
    );
    for (file, region, whole) in &regions {
        assert!(
            *region * 10 > *whole,
            "{file}'s production region is {region} of {whole} bytes. A census over a fraction \
             of a file reports zero for the part it never read — this is `PR4-CENSUS-COMMENT-ORACLE`, \
             and it is how the driver was scanned at 4.7% while reading as a pass"
        );
    }
    assert_eq!(
        callers,
        vec![("engine/topology/recover/chain.rs".to_owned(), 1)],
        "a proven prefix becomes an append handle in exactly one production place in the topology \
         engine, and that place is `BarrierHeld::from`"
    );
}

#[test]
fn the_recovery_order_performs_every_step_the_packet_names() {
    let fixture = Fixture::healthy("every-step");
    let harness = harness();
    let runtime = runtime_holding_the_record();
    let certifies = AlwaysCertifies;
    let given = Given::healthy(&fixture, &runtime, &certifies);

    let (outcome, _) = resume(&fixture, &harness, &given);
    let recovered = outcome.expect("the healthy resume completes");

    let owed: Vec<RecoveryStep> = RecoveryStep::ALL
        .into_iter()
        .filter(|step| step.performer() == Performer::ThisOrder)
        .collect();

    let mut performed = recovered.steps.clone();
    performed.sort_unstable();
    let mut expected = owed.clone();
    expected.sort_unstable();
    assert_eq!(
        performed,
        expected,
        "the order performed {:?} and the packet names {:?} for it; a step in \
         the second list and not the first is a step no code performs, which \
         is the defect this test exists for",
        recovered
            .steps
            .iter()
            .map(|step| step.label())
            .collect::<Vec<_>>(),
        owed.iter().map(|step| step.label()).collect::<Vec<_>>()
    );

    let packet_order: Vec<RecoveryStep> = owed
        .iter()
        .copied()
        .filter(|step| step.position_override().is_none())
        .collect();
    let performed_order: Vec<RecoveryStep> = recovered
        .steps
        .iter()
        .copied()
        .filter(|step| step.position_override().is_none())
        .collect();
    assert_eq!(
        performed_order, packet_order,
        "the steps the packet alone positions ran out of order; a step that \
         must move carries the clause that moves it"
    );

    let at = |step: RecoveryStep| {
        recovered
            .steps
            .iter()
            .position(|performed| *performed == step)
            .expect("every owed step was performed")
    };
    assert!(
        at(RecoveryStep::D) < at(RecoveryStep::F) && at(RecoveryStep::E) < at(RecoveryStep::F),
        "(f)'s converging half appends, so it belongs with (d) and (e) rather \
         than before them. Its refusing half is unmarked because a refusal ends \
         the command and records no step"
    );
    assert!(
        at(RecoveryStep::F) < at(RecoveryStep::G) && at(RecoveryStep::G) < at(RecoveryStep::H),
        "and it stays in the packet's position: after (e), before (g) and (h)"
    );
}

#[test]
fn the_transcribed_recovery_steps_are_the_packets_eleven() {
    assert_eq!(
        RecoveryStep::ALL
            .iter()
            .map(|step| step.label())
            .collect::<Vec<_>>(),
        vec!["a0", "a", "a1", "b", "c", "d", "e", "f", "g", "h", "i"],
        "transcribed from `decisions.sequential_substrate.recovery_order`"
    );
    assert_eq!(
        RecoveryStep::ALL
            .iter()
            .filter(|step| step.performer() != Performer::ThisOrder)
            .map(|step| (step.label(), step.performer()))
            .collect::<Vec<_>>(),
        vec![("a0", Performer::CallerBefore), ("i", Performer::LoopAfter)],
        "exactly two steps are delegated, and each is delegated to a named \
         performer with a reason: a step whose performer nobody states is \
         indistinguishable from a step nobody performs"
    );
}

#[test]
fn resume_recreates_an_open_no_attempt_worktree_at_its_base() {
    let fixture = Fixture::build(
        "step-g-recreate",
        Damage {
            open_generation: true,
            ..Damage::default()
        },
    );
    let harness = harness();
    let runtime = runtime_holding_the_record();
    let certifies = AlwaysCertifies;
    let given = Given::healthy(&fixture, &runtime, &certifies);

    let manager = fixture.manager();
    let slot = crate::engine::topology::dispatch::task_slot(ALPHA, GEN);
    let worktree = manager.slot_path(&slot);
    assert!(
        !worktree.exists(),
        "the fixture leaves the generation open with no worktree, which is what \
         the kill leaves and what (g) has to answer"
    );

    let (outcome, _) = resume(&fixture, &harness, &given);
    let recovered = outcome.expect("the resume completes");

    assert_eq!(
        recovered
            .recreated
            .iter()
            .map(|(key, generation, _)| (*key, *generation))
            .collect::<Vec<_>>(),
        vec![(ALPHA, GEN)],
        "(g) acts on exactly the open generation, and on nothing else"
    );
    assert!(
        worktree.exists(),
        "(g) recreates the worktree the generation records; without it the \
         resumed loop has a dispatched generation whose checkout does not exist"
    );
    assert_eq!(
        crate::workspace_manager::fixture::git(&worktree, &["rev-parse", "HEAD"]),
        fixture.base_sha.0,
        "at its **base** — `recovery_order` (g) says where, and a worktree cut \
         anywhere else silently changes what the next attempt starts from"
    );
}

#[test]
fn an_inherited_lease_on_an_ordinary_task_is_refused_at_the_barrier_before_step_g() {
    let repair = {
        let TopologyEventBody::TaskDispatched { mut data } = dispatched() else {
            unreachable!("`dispatched` builds a `TaskDispatched`")
        };
        data.lease = LeaseGrant::InheritedLineage { root: TaskKey(1) };
        TopologyEventBody::TaskDispatched { data }
    };
    let fixture = Fixture::build(
        "step-g-repair",
        Damage {
            extra: vec![repair],
            ..Damage::default()
        },
    );
    let harness = harness();
    let runtime = runtime_holding_the_record();
    let certifies = AlwaysCertifies;
    let given = Given::healthy(&fixture, &runtime, &certifies);

    let (outcome, _) = resume(&fixture, &harness, &given);
    let text = outcome
        .expect_err("the fold refuses the shape before any step sees it")
        .to_string();
    assert!(
        text.contains("an ordinary task belongs to no lineage and cannot inherit one's lease"),
        "the refusal is the fold's, at the replay, and not step (g)'s: {text}"
    );
    assert!(
        text.contains("stable-prefix barrier"),
        "and it lands at the barrier, so nothing fold-derived was acted on: {text}"
    );

    let registry = TaskRegistry::originals_with_agents(
        &fixture.plan,
        &fixture.started.registry_record(),
        &fixture.started.probed_agents,
    )
    .expect("the fixture's plan registers");
    assert!(
        !registry.entries().is_empty(),
        "a registry with no entries would satisfy the next assertion by having \
         nothing to check"
    );
    assert!(
        registry
            .entries()
            .iter()
            .all(|entry| entry.lineage.is_none()),
        "no original entry descends from a lineage; lineage members enter the registry \
         only through `merge_rejected`, so an inherited lease on an original is never valid \
         (a repair generation's own path through (g) is \
         `a_repair_dispatch_interrupted_before_its_attempt_is_recreated_at_its_base_and_materialized_once`)"
    );
}

#[test]
fn the_recovery_order_hands_the_run_on_rather_than_dropping_it() {
    let fixture = Fixture::healthy("hand-on");
    let harness = harness();
    let runtime = runtime_holding_the_record();
    let certifies = AlwaysCertifies;
    let given = Given::healthy(&fixture, &runtime, &certifies);

    let (outcome, _) = resume_holding(&fixture, &harness, &given);
    let (recovered, handle) = outcome.expect("the healthy resume completes");

    assert_eq!(
        handle.started.run_id, RUN_ID,
        "the handle names the run the order recovered"
    );
    assert!(
        !handle.fold.is_poisoned(),
        "and hands on a fold that may still be transitioned"
    );
    assert_eq!(
        handle.fold.epoch().map(|epoch| epoch.0),
        Some(recovered.resumed.epoch),
        "the fold in the handle is the one `(h)` incremented, not a second \
         derivation of the same log — a rebuilt fold is a rule that can \
         disagree with the one the barrier proved"
    );

    let contested = rundir::RunLock::acquire(&rundir::public_dir(&fixture.repo_root, RUN_ID));
    assert!(
        contested.is_err(),
        "the run lock is still held by the handle; a loop that had to retake \
         it would be racing itself"
    );

    drop(handle);
    rundir::RunLock::acquire(&rundir::public_dir(&fixture.repo_root, RUN_ID))
        .expect("dropping the handle releases the run lock");
}

#[test]
fn the_driver_takes_over_from_the_recovery_order_and_steps() {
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

#[test]
fn a_run_assembled_with_a_profiled_pool_hands_its_worker_that_profile() {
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

#[test]
fn the_driver_carries_an_accepted_attempt_through_the_candidate_sequence() {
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

#[test]
fn a_runs_spend_is_the_same_live_as_on_replay() {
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

#[test]
fn the_driver_settles_an_outage_from_the_folds_deferral_count() {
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

#[test]
fn the_driver_parks_an_attempt_with_the_question_it_raised() {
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

#[test]
fn the_driver_refuses_a_tree_a_filter_has_transformed() {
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

#[test]
fn a_refused_step_leaves_no_entitlement_held() {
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

#[test]
fn a_retried_worker_is_told_what_the_last_attempt_failed_on() {
    use crate::engine::topology::run::{RunSeams, TopologyRun};
    use crate::engine::topology::select::Ceiling;

    let fixture = Fixture::build(
        "driver-brief",
        Damage {
            two_tier: true,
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

    run.step(&seams, &mut hooks)
        .expect("the first attempt settles");
    run.step(&seams, &mut hooks)
        .expect("the second attempt settles");

    let prompts: Vec<String> = runner
        .requests()
        .into_iter()
        .filter(|request| request.role == crate::runner::ExecutionRole::Implement)
        .map(|request| String::from_utf8_lossy(&request.command.stdin).into_owned())
        .collect();
    assert!(
        prompts.len() >= 2,
        "the fixture ran {} implementer(s); this test needs a second attempt to \
         have a prompt at all",
        prompts.len()
    );
    assert!(
        prompts[1].len() > prompts[0].len(),
        "the second worker's prompt is no longer than the first's, so nothing \
         was carried forward:\n--- first ---\n{}\n--- second ---\n{}",
        prompts[0],
        prompts[1]
    );

    let settled: Vec<serde_json::Value> = TopologyFold::parse_log(&fixture.log_bytes())
        .expect("the log parses")
        .into_iter()
        .filter_map(|event| match event.body {
            TopologyEventBody::AttemptFinished { data } => {
                serde_json::to_value(data.record.failure.as_ref()?).ok()
            }
            _ => None,
        })
        .collect();
    assert!(
        !settled.is_empty(),
        "no failed settlement in the log, so the assertion below is vacuous"
    );
    assert!(
        settled
            .iter()
            .any(|failure| failure["detail"].as_str().is_some_and(|d| !d.is_empty())),
        "every failed attempt this run settled carries `detail: null`, so the \
         schema-4 driver is asking for the legacy carrier and §11.4's feedback \
         is durable nowhere: {settled:?}"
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

#[test]
fn the_driver_escalates_onto_the_rung_above() {
    use crate::engine::topology::run::{RunSeams, TopologyRun};
    use crate::engine::topology::select::Ceiling;

    let fixture = Fixture::build(
        "driver-escalates",
        Damage {
            two_tier: true,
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

    run.step(&seams, &mut hooks)
        .expect("the first attempt settles");

    let escalated = TopologyFold::parse_log(&fixture.log_bytes())
        .expect("the log parses")
        .into_iter()
        .find_map(|event| match event.body {
            TopologyEventBody::AttemptFinished { data } => match data.settlement {
                AttemptSettlement::Closed {
                    transition: SettlementTransition::Escalated { rung },
                    ..
                } => Some(rung),
                _ => None,
            },
            _ => None,
        })
        .expect("the exhausted rung escalates");

    assert_eq!(
        escalated, 1,
        "the driver recorded an escalation onto rung {escalated}, the rung it is \
         leaving. The fold assigns `task.rung` from this number and resets the \
         allowance, so the task is selected again at the same tier and loops \
         forever — never reaching the tier its chain escalated it to"
    );

    run.step(&seams, &mut hooks)
        .expect("the second attempt settles");
    let ran_at = TopologyFold::parse_log(&fixture.log_bytes())
        .expect("the log parses")
        .into_iter()
        .filter_map(|event| match event.body {
            TopologyEventBody::AttemptStarted { data } => Some(data.binding.model.clone()),
            _ => None,
        })
        .next_back()
        .expect("the driver started a second attempt");
    assert_eq!(
        ran_at, "claude-fable-5",
        "the escalated task ran at {ran_at}, which is rung 0's model"
    );

    run.step(&seams, &mut hooks)
        .expect("the exhausted chain settles");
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
        .expect("the exhausted chain parks a question");

    assert!(
        parked.context.contains("2 attempt(s) across 2 rung(s)"),
        "the human is told the wrong history of this task. Two attempts across \
         two rungs failed; the question says:\n{}",
        parked.context
    );
}

#[test]
fn the_driver_dispatches_at_the_rung_the_log_records() {
    use crate::engine::topology::run::{RunSeams, TopologyRun};
    use crate::engine::topology::select::Ceiling;

    let fixture = Fixture::build(
        "driver-rung",
        Damage {
            two_tier: true,
            extra: vec![
                dispatched(),
                attempt_started(1),
                attempt_finished(
                    1,
                    AttemptSettlement::Closed {
                        transition: SettlementTransition::Escalated { rung: 1 },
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

    run.step(&seams, &mut hooks).expect("the attempt settles");

    let ran_at = TopologyFold::parse_log(&fixture.log_bytes())
        .expect("the log parses")
        .into_iter()
        .filter_map(|event| match event.body {
            TopologyEventBody::AttemptStarted { data } => Some(data.binding.model.clone()),
            _ => None,
        })
        .next_back()
        .expect("the driver started an attempt");

    assert_eq!(
        ran_at, "claude-fable-5",
        "the task escalated onto rung 1 and the driver ran it at {ran_at}, which \
         is rung 0's model. An escalated task dispatched at rung 0 never reaches \
         the tier its chain escalated it to, and the only symptom is a task that \
         never gets better"
    );
}

#[test]
fn a_crash_does_not_erase_what_the_last_attempt_was_told_to_fix() {
    const TAIL: &str = "error[E0308]: mismatched types\n  --> src/alpha.rs:12:9\n   \
                        expected `u32`, found `&str`";

    let fixture = Fixture::build(
        "driver-brief-resume",
        Damage {
            extra: vec![
                dispatched(),
                attempt_started(1),
                attempt_finished_failing(
                    1,
                    crate::ladder::FailureKind::GateFailed,
                    "gate `cargo test` failed: 1 failed",
                    TAIL,
                    AttemptSettlement::Closed {
                        transition: SettlementTransition::Retry,
                        lease: LeaseDisposition::PredictedReleased,
                    },
                ),
            ],
            ..Damage::default()
        },
    );

    let runner = RecordingRunner::editing();
    let prompts = drive_one_attempt(&fixture, &runner);

    assert_eq!(
        prompts.len(),
        1,
        "the resumed run dispatched {} implementer(s); this test needs exactly \
         the one the log entitles it to",
        prompts.len()
    );
    assert!(
        prompts[0].contains(TAIL),
        "the retry after the crash was not told what the gate printed. §11.4 \
         sends the gate log back to the same rung, and this prompt carries none \
         of it:\n--- prompt ---\n{}",
        prompts[0]
    );
}

#[test]
fn an_escalation_after_a_crash_carries_the_accumulated_feedback() {
    const FIRST_SUMMARY: &str = "review failed: the parser accepts a trailing comma";
    const SECOND_SUMMARY: &str = "review failed: the empty list still panics";
    const SECOND_DETAIL: &str = "- reject a trailing comma in `parse_list`\n\
                                 - the empty list must round-trip";

    let fixture = Fixture::build(
        "driver-brief-escalate",
        Damage {
            deep_ladder: true,
            extra: vec![
                dispatched(),
                attempt_started(1),
                attempt_finished_failing(
                    1,
                    crate::ladder::FailureKind::ReviewFailed,
                    FIRST_SUMMARY,
                    "- reject a trailing comma in `parse_list`",
                    AttemptSettlement::Closed {
                        transition: SettlementTransition::Retry,
                        lease: LeaseDisposition::PredictedReleased,
                    },
                ),
                in_generation(GenerationId(1), dispatched()),
                in_generation(GenerationId(1), attempt_started(1)),
                in_generation(
                    GenerationId(1),
                    attempt_finished_failing(
                        1,
                        crate::ladder::FailureKind::ReviewFailed,
                        SECOND_SUMMARY,
                        SECOND_DETAIL,
                        AttemptSettlement::Closed {
                            transition: SettlementTransition::Escalated { rung: 1 },
                            lease: LeaseDisposition::PredictedReleased,
                        },
                    ),
                ),
            ],
            ..Damage::default()
        },
    );

    let runner = RecordingRunner::editing();
    let prompts = drive_one_attempt(&fixture, &runner);
    assert_eq!(
        prompts.len(),
        1,
        "the resumed run dispatched {} implementer(s); this test needs the \
         escalation the log entitles it to",
        prompts.len()
    );
    let prompt = &prompts[0];

    for summary in [FIRST_SUMMARY, SECOND_SUMMARY] {
        assert!(
            prompt.contains(summary),
            "the escalated worker was not told `{summary}`. §11.4 carries the \
             accumulated feedback onto the next rung, and this prompt carries \
             part of it at best:\n--- prompt ---\n{prompt}"
        );
    }
    assert!(
        prompt.contains(SECOND_DETAIL),
        "the escalated worker was not given the reviewer's required changes \
         verbatim. §11.2 is what the retry gets back, and after a crash it \
         reached this prompt as a summary or not at \
         all:\n--- prompt ---\n{prompt}"
    );
    assert!(
        prompt.contains("Earlier attempts at this task failed"),
        "the escalated worker's prompt has no accumulated section, so at most \
         one record below its rung reached it:\n--- prompt ---\n{prompt}"
    );
}

#[test]
fn a_log_predating_the_detail_field_folds_and_resumes() {
    let fixture = Fixture::build(
        "driver-brief-oldlog",
        Damage {
            extra: vec![
                dispatched(),
                attempt_started(1),
                attempt_finished_failing(
                    1,
                    crate::ladder::FailureKind::GateFailed,
                    "gate `cargo test` failed: 1 failed",
                    "error[E0308]: mismatched types",
                    AttemptSettlement::Closed {
                        transition: SettlementTransition::Retry,
                        lease: LeaseDisposition::PredictedReleased,
                    },
                ),
            ],
            ..Damage::default()
        },
    );

    let current = String::from_utf8(fixture.log_bytes()).expect("the log is utf-8");
    let aged: String = current
        .lines()
        .enumerate()
        .map(|(position, line)| {
            if position == 0 {
                return format!("{line}\n");
            }
            let mut value: serde_json::Value =
                serde_json::from_str(line).expect("every log line is a json object");
            if let Some(failure) = value.pointer_mut("/data/record/failure") {
                if let Some(object) = failure.as_object_mut() {
                    object.remove("detail");
                }
            }
            format!("{value}\n")
        })
        .collect();
    assert!(
        !aged.contains("\"detail\""),
        "the aged log still carries a detail key, so this test is reading the \
         current shape and proving nothing about the older one"
    );
    assert!(
        aged.contains("attempt_finished"),
        "the aged log has no settlement in it, so the field being absent is \
         vacuous"
    );

    let events = TopologyFold::parse_log(aged.as_bytes()).expect(
        "a log written before the detail field existed still parses — if this \
         refuses, the field is not additive and SCHEMA_VERSION had to move",
    );
    let details: Vec<Option<String>> = events
        .iter()
        .filter_map(|event| match &event.body {
            TopologyEventBody::AttemptFinished { data } => {
                Some(data.record.failure.as_ref()?.detail.clone())
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        details,
        vec![None],
        "an absent detail key must read back as None; anything else means an \
         older log folds to a different value than it was written with"
    );

    let harness = harness();
    let runtime = runtime_holding_the_record();
    let certifies = AlwaysCertifies;
    let given = Given::healthy(&fixture, &runtime, &certifies);
    crate::workspace_manager::fixture::write_file(&fixture.log(), aged.as_bytes());
    let (outcome, _) = resume_holding(&fixture, &harness, &given);
    let (_recovered, handle) = outcome.expect("a run whose log predates the field still resumes");

    let brief = crate::engine::topology::run::Brief::replay(&handle.events);
    let lines = brief.lines(ALPHA);
    assert_eq!(
        lines.len(),
        1,
        "an older log's failure must still contribute its summary; the brief holds \
         {} line(s): {lines:?}",
        lines.len()
    );
    assert_eq!(
        lines[0].summary, "gate `cargo test` failed: 1 failed",
        "the summary is what an older log preserved and it must reach the next worker"
    );
    assert_eq!(
        lines[0].detail, None,
        "a log that never recorded the tail cannot produce one"
    );
}

fn drive_one_attempt(fixture: &Fixture, runner: &RecordingRunner) -> Vec<String> {
    use crate::engine::topology::run::{RunSeams, TopologyRun};
    use crate::engine::topology::select::Ceiling;

    let harness = harness();
    let (_recovered, handle) =
        resume_with_real_refs(fixture, &harness).expect("the healthy resume completes");

    let mut run = TopologyRun::resumed(handle, fixture.inputs(), Ceiling::unlimited());
    let mut hooks = HarnessTopologyHooks::new(Arc::clone(&harness));
    let sleeper = RecordingSleeper::default();
    let manager = fixture.manager();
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
        runner,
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
        .expect("the resumed attempt settles");

    runner
        .requests()
        .into_iter()
        .filter(|request| request.role == crate::runner::ExecutionRole::Implement)
        .map(|request| String::from_utf8_lossy(&request.command.stdin).into_owned())
        .collect()
}

#[test]
fn the_driver_spends_the_allowance_the_log_records() {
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

#[test]
fn the_loop_continues_an_attempt_recovery_recreated() {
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

#[test]
fn a_reviewer_runs_at_the_review_effort_not_the_implementers() {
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

#[test]
fn a_plan_carries_the_credential_profile_of_its_pool() {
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

#[test]
fn the_loop_inherits_the_committed_digest_recovery_verified() {
    let fixture = Fixture::healthy("digest-inherited");
    let harness = harness();
    let runtime = runtime_holding_the_record();
    let certifies = AlwaysCertifies;
    let given = Given::healthy(&fixture, &runtime, &certifies);

    let (outcome, _) = resume_holding(&fixture, &harness, &given);
    let (_recovered, handle) = outcome.expect("the healthy resume completes");

    let expected = crate::rundir::run_started_sha256(&fixture.first_line);

    assert_eq!(
        handle.committed_first_line_sha256, expected,
        "the handle carries a digest that is not the committed first line's"
    );
    assert!(
        !handle.committed_first_line_sha256.is_empty(),
        "an empty digest asserts nothing: this fixture must publish a commit \
         record for the comparison to mean anything"
    );

    let run = crate::engine::topology::run::TopologyRun::resumed(
        handle,
        fixture.inputs(),
        crate::engine::topology::select::Ceiling::unlimited(),
    );
    assert_eq!(
        run.commitment_digest(),
        Some(expected.as_str()),
        "the loop's appends cannot prove their committed first line"
    );
}

#[test]
fn a_prepared_pin_without_a_candidate_record_is_orphan_residue() {
    let fixture = Fixture::build(
        "e6-orphan",
        Damage {
            open_generation: true,
            extra: vec![attempt_started(1)],
            ..Damage::default()
        },
    );
    let commit = seed_candidate_commit(&fixture, 0);

    let harness = harness();
    let runtime = runtime_holding_the_record();
    let certifies = AlwaysCertifies;
    let given = Given::healthy(&fixture, &runtime, &certifies);
    let (outcome, _) = resume_holding(&fixture, &harness, &given);
    let (recovered, _handle) = outcome.expect("the resume completes rather than refusing");

    assert_eq!(
        recovered.interrupted, 1,
        "the attempt was running and nothing settled it, so the resume settles it \
         interrupted"
    );
    assert!(
        recovered.finished.is_empty(),
        "there is no candidate record, so there is no promotion to carry through: {:?}",
        recovered.finished
    );

    let prepared: Vec<_> = TopologyFold::parse_log(&fixture.log_bytes())
        .expect("the log parses")
        .into_iter()
        .filter(|event| matches!(event.body, TopologyEventBody::CandidatePrepared { .. }))
        .collect();
    assert!(
        prepared.is_empty(),
        "recovery synthesised a candidate around the pinned commit {commit:?}; with one \
         atomic settlement a pin without a record is residue, not authorization"
    );
}
