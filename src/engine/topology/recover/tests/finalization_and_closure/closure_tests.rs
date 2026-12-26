#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

pub(in super::super) fn run_a_budget_stopped_run_with_a_retained_generation_is_closed_run_ending_and_ends()
 {
    use crate::engine::topology::closure;
    use crate::engine::topology::select::Ceiling;
    use crate::topology::events::DerivedOutcome;
    use crate::topology::fold::GenerationClass;

    let fixture = Fixture::healthy("closure-retained-budget");
    let harness = harness();
    let adapters = crate::engine::topology::scaffold::ScaffoldAdapters::erroring();
    let manager = fixture.manager();
    let slot = crate::engine::topology::dispatch::task_slot(ALPHA, GEN);
    let worktree = manager.slot_path(&slot);

    let third = with_live_run(
        &fixture,
        &harness,
        Ceiling {
            run_usd: Some(0.2),
            task_usd: None,
        },
        &adapters,
        |run, seams, hooks| {
            let first = run.step(seams, hooks).expect("the first attempt settles");
            assert!(
                matches!(
                    first,
                    Progress::Settled {
                        accepted: false,
                        ..
                    }
                ),
                "{first:?}"
            );
            assert!(
                matches!(
                    run.fold()
                        .task(ALPHA)
                        .and_then(|task| task.generations.first())
                        .map(|generation| &generation.class),
                    Some(GenerationClass::RetainedIdle { .. })
                ),
                "the erroring worker's session is retained, or there is nothing for closure to \
                 close"
            );
            assert!(
                worktree.exists() && manager.intents().expect("intents").contains(&slot),
                "the retained generation holds its worktree and intent"
            );

            let second = run
                .step(seams, hooks)
                .expect("the ceiling refuses the retry");
            assert!(matches!(second, Progress::BudgetExceeded), "{second:?}");
            let fold = run.fold();
            assert!(fold.run_is_ending() && fold.budget_stop().is_some());
            assert_eq!(
                fold.derived_outcome(),
                DerivedOutcome::NotEnding,
                "the retained generation blocks `common`, so the fold derives NotEnding for a \
                 run that is budget-stopped: the shape the finding was filed on"
            );
            assert_eq!(
                closure::ending_outcome(fold).expect("budget outranks the fold's NotEnding"),
                RunOutcome::BudgetExceeded,
                "the ending outcome is read before the open generations are closed"
            );
            let blockers = closure::blockers(fold);
            assert!(
                blockers
                    .iter()
                    .any(|blocker| blocker.contains("retained idle")),
                "the diagnostic names the retained generation: {blockers:?}"
            );
            assert!(closure::unclosable(fold).is_empty());
            assert_eq!(closure::closable(fold), vec![ALPHA]);

            run.step(seams, hooks)
                .expect("closure closes the retained generation and ends the run")
        },
    );
    assert!(
        matches!(
            third,
            Progress::Finished {
                outcome: RunOutcome::BudgetExceeded,
                closed: 1,
                report_written: true,
                execution_root_removed: true,
            }
        ),
        "{third:?}"
    );

    let log = TopologyFold::parse_log(&fixture.log_bytes()).expect("the log parses");
    let closed = closed_generations(&log);
    assert_eq!(closed.len(), 1);
    assert_eq!(closed[0].key, ALPHA);
    assert_eq!(closed[0].generation, GEN);
    assert_eq!(
        closed[0].reason,
        crate::topology::events::GenerationCloseReason::RunEnding {
            outcome: RunOutcome::BudgetExceeded
        },
        "closure step (5) closes the retained generation with the outcome it is ending with"
    );
    assert_eq!(closed[0].lease, LeaseDisposition::PredictedReleased);
    let ends = finished_events(&log);
    assert_eq!(ends.len(), 1);
    assert_eq!(ends[0].outcome, RunOutcome::BudgetExceeded);
    assert_eq!(ends[0].halted_at, None);
    assert_eq!(
        durable_kinds(&fixture)
            .iter()
            .rev()
            .take(3)
            .rev()
            .cloned()
            .collect::<Vec<_>>(),
        vec!["budget_exceeded", "generation_closed", "run_finished"],
        "closure events precede `run_finished`, and `budget_exceeded` precedes every \
         budget-driven end"
    );
    let fold = replayed(&fixture);
    assert_eq!(fold.finished(), Some(&RunOutcome::BudgetExceeded));
    assert!(
        !worktree.exists() && !manager.intents().expect("intents").contains(&slot),
        "the closed generation's worktree and intent are pruned with the close (R9)"
    );
    assert!(
        !manager.execution_root().exists(),
        "and the emptied execution root is pruned (R18: pruned unless a later resume recreates \
         it)"
    );
    let report = report_of(&fixture);
    assert_eq!(report.outcome, Some(RunOutcome::BudgetExceeded));
    assert!(report.budget_stop.is_some());

    let runtime = runtime_holding_the_record();
    let certifies = AlwaysCertifies;
    let given = Given::healthy(&fixture, &runtime, &certifies);
    let fresh = Arc::new(Mutex::new(HookHarness::new()));
    let mut hooks = HarnessTopologyHooks::new(fresh);
    let (outcome, warnings) = resume_with(&fixture, &mut hooks, &given);
    let (recovered, handle) = outcome.expect("a budget-stopped run resumes");
    assert!(recovered.resumed.budget_stop_cleared);
    assert!(
        warnings
            .iter()
            .any(|warning| warning.contains("execution root was pruned")),
        "the resume says it recreated the pruned root: {warnings:?}"
    );
    assert!(
        manager.execution_root().exists(),
        "R18: recreated by the resume"
    );
    let fold = &handle.fold;
    assert_eq!(fold.finished(), None, "the resume reopens the run");
    assert!(
        fold.ready(ALPHA),
        "alpha is dispatchable from a fresh generation"
    );
    assert!(
        !fold.ready_retry(ALPHA),
        "and not retryable: the retained session went with the closed generation"
    );
}

pub(in super::super) fn run_append_error_inside_closure_ends_command_and_resume_completes_closure()
{
    use crate::engine::topology::select::Ceiling;

    let fixture = Fixture::build(
        "closure-append-error",
        Damage {
            extra: vec![
                dispatched(),
                attempt_started(1),
                attempt_finished(
                    1,
                    AttemptSettlement::Closed {
                        transition: SettlementTransition::Failed {
                            halts_run: false,
                            reason: "the ladder ran out".to_owned(),
                        },
                        lease: LeaseDisposition::PredictedReleased,
                    },
                ),
            ],
            ..Damage::default()
        },
    );
    let harness = harness();
    let adapters = crate::engine::topology::scaffold::ScaffoldAdapters::new();
    let manager = fixture.manager();
    with_live_run(
        &fixture,
        &harness,
        Ceiling::unlimited(),
        &adapters,
        |run, seams, hooks| {
            harness
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .arm(
                    EffectSiteId::Event(EventSite::Append),
                    SubEffectPoint::Written,
                    InjectionMode::ErrorReturn,
                )
                .expect("the Written point supports an error return");
            let before = fixture.log_bytes();
            let error = run
                .step(seams, hooks)
                .expect_err("the run_finished append errors and ends the command");
            let text = error.to_string();
            assert!(
                text.contains("run_finished"),
                "the protocol names the event kind: {text}"
            );
            assert!(
                text.contains("does not contain the line"),
                "and reports the line absent from the proven prefix: {text}"
            );
            assert!(run.fold().is_poisoned(), "the fold is poisoned");
            assert!(
                run.fold().finished().is_none(),
                "nothing was folded from memory"
            );
            assert!(
                !fixture.public().join("report.json").exists(),
                "no report was derived from the poisoned fold"
            );
            assert!(manager.execution_root().exists(), "and no cleanup ran");
            let after = fixture.log_bytes();
            assert_eq!(
                after, before,
                "the error at `Written` left a torn tail, and the protocol's reopen through \
                 `Event.OpenLog` truncated it: the surviving prefix is the one before the append"
            );
            let again = run
                .step(seams, hooks)
                .expect_err("a poisoned fold selects nothing");
            assert!(again.to_string().contains("poisoned"), "{again}");
        },
    );
    assert!(
        finished_events(
            &TopologyFold::parse_log(&fixture.log_bytes())
                .expect("the torn tail is dropped by the reader")
        )
        .is_empty()
    );

    let seams = DriveSeams::default();
    let driven = drive_observing(
        &fixture,
        &seams,
        2,
        &driven_runner(&seams),
        &mut |step, run| {
            if step == 2 {
                assert_log_replays_twice_equal(&fixture, Some(run.fold()), "after the closure");
            }
        },
    );
    assert!(
        matches!(
            driven.progress.first(),
            Some(Ok(Progress::Finished {
                outcome: RunOutcome::Complete,
                closed: 0,
                ..
            }))
        ),
        "the next process truncates the torn tail at open and repeats the closure: {:?}",
        driven.progress
    );
    let ends = finished_events(&driven.log);
    assert_eq!(ends.len(), 1, "exactly one terminal per start");
    assert_eq!(ends[0].outcome, RunOutcome::Complete);
    assert!(fixture.log_bytes().ends_with(b"\n"));
    assert_eq!(report_of(&fixture).outcome, Some(RunOutcome::Complete));
    assert!(!manager.execution_root().exists());
}

pub(in super::super) fn run_closure_kill_child() {
    use crate::engine::topology::run::{RunSeams, TopologyRun};
    use crate::engine::topology::select::Ceiling;

    let repo_root = PathBuf::from(
        crate::util::test_ambient::env_var("UPSTROKE_TEST_KILL_REPO")
            .expect("the parent names the repository"),
    );
    let git_dir = PathBuf::from(
        crate::util::test_ambient::env_var("UPSTROKE_TEST_KILL_GITDIR")
            .expect("the parent names the git dir"),
    );
    let shape = match crate::util::test_ambient::env_var("UPSTROKE_TEST_KILL_SHAPE").as_deref() {
        Ok("torn") => crate::events::log::WrittenShape::Torn,
        Ok("complete") => crate::events::log::WrittenShape::Complete,
        other => panic!("the parent names the kill shape: {other:?}"),
    };
    let repo_key = RepoKey::v1(&std::fs::canonicalize(&git_dir).expect("the git dir exists"));
    let inputs = FrozenInputs {
        plan: plan(),
        normalized_plan_digest: "sha256:aaaa".to_owned(),
    };

    let harness = harness();
    let mut hooks = HarnessTopologyHooks::new(Arc::clone(&harness)).with_written_kill_shape(shape);
    let runtime = runtime_holding_the_record();
    let liveness = FakeOwnerLiveness::new();
    let view = DisposableDirView::new(ContainerTrace::default());
    let certifies = AlwaysCertifies;
    let incarnation = IncarnationId(RESUMER.to_owned());
    let today = container_selection();
    let mut warnings = Vec::new();

    let root = RootDerived::derive_with(&repo_root, RUN_ID, None, TOPOLOGY_SCHEMA)
        .expect("(a0) derives in the child");
    let private_root = root.private_root().to_path_buf();
    let manager = crate::workspace_manager::WorkspaceManager::derive(
        &repo_root,
        &private_root,
        RUN_ID,
        RESUMER,
    )
    .expect("the child's repository and private root are real directories");
    let (_, handle) = run_recovery_order(
        root,
        &ResumeSeams {
            repo_root: &repo_root,
            worktree_git_dir: &git_dir,
            repo_key: &repo_key,
            incarnation: &incarnation,
            inputs: inputs.clone(),
            today: &today,
            runtime: &runtime,
            liveness: &liveness,
            view: &view,
            preflight: &certifies,
            refs: &manager,
            manager: &manager,
            clock: &Frozen,
        },
        &mut hooks,
        &mut warnings,
    )
    .expect("the child resumes the planted run");

    harness
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .arm(
            EffectSiteId::Event(EventSite::Append),
            SubEffectPoint::Written,
            InjectionMode::Kill,
        )
        .expect("the Written point supports a kill");

    let mut run = TopologyRun::resumed(handle, inputs, Ceiling::unlimited());
    let sleeper = RecordingSleeper::default();
    let runner = RecordingRunner::default();
    let adapters = crate::engine::topology::scaffold::ScaffoldAdapters::new();
    let paths = crate::rundir::RunPaths::with_private_root(&repo_root, RUN_ID, &private_root);
    paths.create().expect("the run directories are creatable");
    let plans = crate::engine::assembly::FrozenPlans {
        adapters: &adapters,
        paths: &paths,
        gates: &[],
        pools: &[],
        caps: &[],
        worker_timeout: Duration::from_secs(300),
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
    let _ = run.step(&seams, &mut hooks);
    unreachable!("the kill must have taken this process");
}

pub(in super::super) fn run_kill_inside_closure_recovers() {
    for shape in ["torn", "complete"] {
        let fixture = Fixture::build(
            &format!("kill-closure-{shape}"),
            Damage {
                extra: vec![
                    dispatched(),
                    attempt_started(1),
                    attempt_finished(
                        1,
                        AttemptSettlement::Closed {
                            transition: SettlementTransition::Failed {
                                halts_run: false,
                                reason: "the ladder ran out".to_owned(),
                            },
                            lease: LeaseDisposition::PredictedReleased,
                        },
                    ),
                ],
                ..Damage::default()
            },
        );
        let before = fixture.log_bytes();

        let exe = std::env::current_exe().expect("the test binary knows where it is");
        let request = RunnerRequest {
            command: CommandSpec {
                program: exe.display().to_string(),
                args: vec![
                    "--exact".to_owned(),
                    "engine::topology::recover::tests::closure_kill_child".to_owned(),
                    "--ignored".to_owned(),
                    "--test-threads".to_owned(),
                    "1".to_owned(),
                ],
                env: [
                    (
                        "UPSTROKE_TEST_KILL_REPO".to_owned(),
                        fixture.repo_root.display().to_string(),
                    ),
                    (
                        "UPSTROKE_TEST_KILL_GITDIR".to_owned(),
                        fixture.git_dir.display().to_string(),
                    ),
                    ("UPSTROKE_TEST_KILL_SHAPE".to_owned(), shape.to_owned()),
                ]
                .into_iter()
                .chain(observation_export_env())
                .collect(),
                stdin: Vec::new(),
                settings_file: None,
            },
            workspace: fixture.repo_root.clone(),
            role: crate::runner::ExecutionRole::Gate,
            timeout: Duration::from_secs(120),
            agent: None,
            invocation: crate::runner::InvocationId::probe(crate::runner::ProbeTarget::Shell, 9)
                .expect("a probe identity for the spawned child"),
            credential_profile: None,
        };
        let output = crate::runner::host::HostRunner::new()
            .run_blocking(&request)
            .expect("the child runs");
        assert_ne!(output.code, Some(0), "{shape}: the child died: {output:?}");
        assert!(
            !output.stdout.contains("test result:")
                && !output
                    .stdout
                    .contains("the kill must have taken this process"),
            "{shape}: the child finished rather than dying: {}",
            output.stdout
        );

        let after_kill = fixture.log_bytes();
        assert!(
            after_kill.len() > before.len(),
            "{shape}: the child appended"
        );
        let torn = after_kill.last() != Some(&b'\n');
        assert_eq!(
            torn,
            shape == "torn",
            "{shape}: the kill shape the child was told"
        );
        let durable = TopologyFold::parse_log(&after_kill).expect("the reader drops a torn tail");
        assert_eq!(
            finished_events(&durable).len(),
            usize::from(!torn),
            "{shape}: a torn `run_finished` is not an event; a complete one is"
        );
        assert!(
            !fixture.public().join("report.json").exists(),
            "{shape}: the child died before the report"
        );

        if torn {
            let seams = DriveSeams::default();
            let driven = drive_observing(
                &fixture,
                &seams,
                1,
                &driven_runner(&seams),
                &mut |_, run| assert_log_replays_twice_equal(&fixture, Some(run.fold()), shape),
            );
            assert!(
                matches!(
                    driven.progress.first(),
                    Some(Ok(Progress::Finished {
                        outcome: RunOutcome::Complete,
                        closed: 0,
                        ..
                    }))
                ),
                "{shape}: the next process repeats the closure: {:?}",
                driven.progress
            );
        } else {
            let harness = harness();
            let runtime = runtime_holding_the_record();
            let certifies = AlwaysCertifies;
            let given = Given::healthy(&fixture, &runtime, &certifies);
            let (result, _) = resume(&fixture, &harness, &given);
            let text = message(&result.expect_err("a finished run does not continue"));
            assert!(
                text.contains("already finished as `complete`") && text.contains("finalized"),
                "{shape}: the next process finalizes then refuses: {text}"
            );
            assert_log_replays_twice_equal(&fixture, None, shape);
        }
        let log = TopologyFold::parse_log(&fixture.log_bytes()).expect("parses");
        let ends = finished_events(&log);
        assert_eq!(ends.len(), 1, "{shape}: exactly one terminal per start");
        assert_eq!(ends[0].outcome, RunOutcome::Complete);
        assert_eq!(report_of(&fixture).outcome, Some(RunOutcome::Complete));
        assert!(
            !fixture.manager().execution_root().exists(),
            "{shape}: finalization emptied and removed the execution root"
        );
        assert_eq!(
            replayed(&fixture).finished(),
            Some(&RunOutcome::Complete),
            "{shape}: replay twice agrees"
        );
    }
}
