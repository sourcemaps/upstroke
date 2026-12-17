#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum AlphaEnd {
    Queued,
    Published,
    Parked,
}

#[derive(Debug, Clone, Copy, Default)]
pub(super) struct FinishedResidue {
    pub(super) snapshot: bool,
    pub(super) staging: bool,
    pub(super) prepared_pin: bool,
}

pub(super) struct FinishedPlanting {
    pub(super) fixture: Fixture,
    pub(super) candidate: crate::topology::events::CandidateRef,
    pub(super) prepared_pin: GitRef,
    surplus_candidate_pin: bool,
    pub(super) beta_slot: crate::workspace_manager::Slot,
    pub(super) beta_worktree: PathBuf,
    pub(super) snapshot: Option<PathBuf>,
    pub(super) staging: Option<PathBuf>,
    proposal_pin: Option<GitRef>,
    pub(super) answer_files: PlantedAnswerFiles,
    orphan: String,
    released: Vec<String>,
    store: Vec<String>,
    report_leftover: PathBuf,
}

pub(super) struct PlantedAnswerFiles {
    pub(super) published: PathBuf,
    pub(super) published_bytes: Vec<u8>,
    pub(super) partial: PathBuf,
    pub(super) partial_bytes: Vec<u8>,
}

impl PlantedAnswerFiles {
    pub(super) fn plant(fixture: &Fixture) -> Self {
        let answers = fixture.public().join("answers");
        mkdir(&answers);
        let id = crate::ir::QuestionId(PARKED_QUESTION.to_owned());
        publish_answer_file(&answers, &id, "go ahead");
        let published = crate::interaction::answer_path(&answers, &id);
        let partial = answers.join(format!(
            "q-another.json.{}-{}.partial",
            std::process::id(),
            crate::ulid::ulid()
        ));
        crate::workspace_manager::fixture::write_file(
            &partial,
            b"{\"answer\":\"answered\",\"text\":\"half",
        );
        Self {
            published_bytes: std::fs::read(&published).expect("published"),
            partial_bytes: std::fs::read(&partial).expect("partial"),
            published,
            partial,
        }
    }

    #[track_caller]
    pub(super) fn assert_untouched(&self, tag: &str) {
        assert_eq!(
            std::fs::read(&self.published).expect("still published"),
            self.published_bytes,
            "{tag}: the published answer is byte-identical"
        );
        assert_eq!(
            std::fs::read(&self.partial).expect("still staged"),
            self.partial_bytes,
            "{tag}: the writer-owned residue is byte-identical"
        );
    }
}

pub(super) const PARKED_QUESTION: &str = "q-alpha-parked";

pub(super) fn plant_finished_run(tag: &str, outcome: RunOutcome) -> FinishedPlanting {
    let alpha = match outcome {
        RunOutcome::Complete => AlphaEnd::Published,
        RunOutcome::Halted | RunOutcome::Parked | RunOutcome::BudgetExceeded => AlphaEnd::Queued,
    };
    plant_finished_run_with(tag, outcome, alpha, FinishedResidue::default())
}

pub(super) fn plant_finished_run_with(
    tag: &str,
    outcome: RunOutcome,
    alpha: AlphaEnd,
    residue: FinishedResidue,
) -> FinishedPlanting {
    use crate::workspace_manager::fixture::git;

    let fixture = Fixture::two_tasks(tag);
    let names = crate::engine::topology::candidate::CandidateNames::of(RUN_ID, ALPHA, GEN);
    let (candidate, head) = match alpha {
        AlphaEnd::Queued => {
            let planted = plant_queued_candidate(&fixture);
            prune_the_planted_candidate_pins(&fixture, &[ALPHA], tag);
            (planted.candidate, fixture.base_sha.clone())
        }
        AlphaEnd::Published => {
            let planted = publish_alpha(&fixture);
            prune_the_planted_candidate_pins(&fixture, &[ALPHA], tag);
            (planted.candidate, planted.commit)
        }
        AlphaEnd::Parked => {
            git(
                &fixture.repo_root,
                &[
                    "update-ref",
                    fixture.started.integration_ref.as_str(),
                    fixture.base_sha.as_str(),
                ],
            );
            append_events(
                &fixture,
                &[
                    dispatched_at(&fixture.base_sha),
                    attempt_started_in(&fixture, 1),
                    parked_settlement(1, PARKED_QUESTION),
                ],
            );
            (
                crate::topology::events::CandidateRef {
                    key: ALPHA,
                    generation: GEN,
                    commit_sha: fixture.base_sha.clone(),
                    candidate_ref: names.candidate_ref.clone(),
                },
                fixture.base_sha.clone(),
            )
        }
    };
    let halts_run = outcome == RunOutcome::Halted;
    append_events(
        &fixture,
        &[
            for_task(BETA, "beta", dispatched_at(&head)),
            for_task(BETA, "beta", attempt_started_in(&fixture, 1)),
            for_task(
                BETA,
                "beta",
                attempt_finished(
                    1,
                    AttemptSettlement::Closed {
                        transition: SettlementTransition::Failed {
                            halts_run,
                            reason: if halts_run {
                                "the ladder ran out".to_owned()
                            } else {
                                "the ladder ran out and the policy does not halt".to_owned()
                            },
                        },
                        lease: LeaseDisposition::PredictedReleased,
                    },
                ),
            ),
            run_finished(outcome, halts_run.then_some(BETA)),
        ],
    );
    let manager = fixture.manager();
    manager
        .create_execution_root(&mut crate::workspace_manager::NoHooks)
        .expect("the execution root the run left behind");
    let beta_worktree = plant_task_worktree(&fixture, BETA, head.as_str());
    let beta_slot = crate::engine::topology::dispatch::task_slot(BETA, GEN);
    let snapshot = residue
        .snapshot
        .then(|| plant_snapshot(&fixture, 7, fixture.base_sha.as_str()));
    let staging = residue
        .staging
        .then(|| plant_staging_worktree(&fixture, 7, fixture.base_sha.as_str()));
    let proposal_pin = residue.prepared_pin.then(|| {
        let pin = crate::engine::topology::integrate::prepared_pin_ref(
            RUN_ID,
            crate::topology::events::SequenceId(7),
        );
        git(
            &fixture.repo_root,
            &["update-ref", pin.as_str(), fixture.base_sha.as_str()],
        );
        pin
    });
    let answer_files = PlantedAnswerFiles::plant(&fixture);
    let orphan = plant_unreachable_object(&fixture, tag);
    let released = referenced_objects(&fixture);
    let store = store_objects(&fixture.repo_root);
    let report_leftover = plant_report_leftover(&fixture);
    FinishedPlanting {
        fixture,
        candidate,
        prepared_pin: names.prepared_ref,
        surplus_candidate_pin: false,
        beta_slot,
        beta_worktree,
        snapshot,
        staging,
        proposal_pin,
        answer_files,
        orphan,
        released,
        store,
        report_leftover,
    }
}

pub(super) fn with_a_candidate_pin_no_crash_leaves(planted: FinishedPlanting) -> FinishedPlanting {
    assert_eq!(
        ref_target(&planted.fixture, planted.prepared_pin.as_str()),
        None,
        "the finished plant completed the candidate's promotion: no candidate-prepared pin stands"
    );
    crate::workspace_manager::fixture::git(
        &planted.fixture.repo_root,
        &[
            "update-ref",
            planted.prepared_pin.as_str(),
            planted.candidate.commit_sha.as_str(),
        ],
    );
    FinishedPlanting {
        surplus_candidate_pin: true,
        ..planted
    }
}

pub(super) fn candidate_pins_on_disk(fixture: &Fixture) -> Vec<String> {
    upstroke_refs_on_disk(fixture)
        .into_iter()
        .filter(|line| line.contains("/candidate-prepared/"))
        .collect()
}

fn plant_report_leftover(fixture: &Fixture) -> PathBuf {
    rundir::plant_report_staging_of_a_dead_writer(&fixture.public(), &fixture.private())
}

pub(super) fn report_of(fixture: &Fixture) -> crate::engine::topology::report::TopologyReport {
    let bytes = std::fs::read(fixture.public().join("report.json")).expect("report.json exists");
    serde_json::from_slice(&bytes).expect("report.json parses as the schema-4 report")
}

pub(super) fn with_live_run<R>(
    fixture: &Fixture,
    harness: &Arc<Mutex<HookHarness>>,
    ceiling: crate::engine::topology::select::Ceiling,
    adapters: &crate::engine::topology::scaffold::ScaffoldAdapters,
    body: impl FnOnce(
        &mut crate::engine::topology::run::TopologyRun,
        &crate::engine::topology::run::RunSeams<'_>,
        &mut dyn TopologyHooks,
    ) -> R,
) -> R {
    let mut hooks = HarnessTopologyHooks::new(Arc::clone(harness));
    with_live_run_hooked(fixture, &mut hooks, ceiling, adapters, body)
}

pub(super) fn with_live_run_hooked<R>(
    fixture: &Fixture,
    hooks: &mut dyn TopologyHooks,
    ceiling: crate::engine::topology::select::Ceiling,
    adapters: &crate::engine::topology::scaffold::ScaffoldAdapters,
    body: impl FnOnce(
        &mut crate::engine::topology::run::TopologyRun,
        &crate::engine::topology::run::RunSeams<'_>,
        &mut dyn TopologyHooks,
    ) -> R,
) -> R {
    use crate::engine::topology::run::{RunSeams, TopologyRun};

    let caps = vec![(
        crate::engine::topology::scaffold::AGENT.to_owned(),
        Caps {
            version: "1.2.3".to_owned(),
            json_output: true,
            session_resume: true,
            cost_reporting: true,
            read_only_mode: true,
            acp: false,
            model_list: false,
        },
    )];
    let (_recovered, handle) =
        resume_with_real_refs_hooked(fixture, hooks).expect("the planted state resumes");
    let mut run = TopologyRun::resumed(handle, fixture.inputs(), ceiling);
    let sleeper = RecordingSleeper::default();
    let manager = fixture.manager();
    let runner = RecordingRunner::editing();
    let paths = crate::rundir::RunPaths::with_private_root(
        &fixture.repo_root,
        &fixture.started.run_id,
        &fixture.private_root,
    );
    paths.create().expect("the run directories are creatable");
    let plans = crate::engine::assembly::FrozenPlans {
        adapters,
        paths: &paths,
        gates: &[],
        pools: &[],
        caps: &caps,
        worker_timeout: Duration::from_secs(300),
        decisions: &[],
    };
    let seams = RunSeams {
        manager: &manager,
        clock: &Frozen,
        sleeper: &sleeper,
        runner: &runner,
        adapters,
        paths: &paths,
        plans: &plans,
        reviews: &crate::engine::attempt::LegacyReviewPasses,
        input_policy: &crate::engine::attempt::LegacyReviewInputPolicy,
        answers: &crate::interaction::UnattendedAnswers,
        ids: &FixedIds,
        halts_run: false,
    };
    body(&mut run, &seams, hooks)
}

pub(super) fn closed_generations(
    log: &[TopologyEvent],
) -> Vec<crate::topology::events::GenerationClosed> {
    log.iter()
        .filter_map(|event| match &event.body {
            TopologyEventBody::GenerationClosed { data } => Some(data.clone()),
            _ => None,
        })
        .collect()
}

pub(super) fn finished_events(log: &[TopologyEvent]) -> Vec<RunFinished4> {
    log.iter()
        .filter_map(|event| match &event.body {
            TopologyEventBody::RunFinished { data } => Some(data.clone()),
            _ => None,
        })
        .collect()
}

pub(super) fn parked_settlement(attempt: u32, question: &str) -> TopologyEventBody {
    attempt_finished(
        attempt,
        AttemptSettlement::Closed {
            transition: SettlementTransition::Parked {
                question: crate::topology::events::FrozenQuestion {
                    id: crate::ir::QuestionId(question.to_owned()),
                    key: ALPHA,
                    kind: crate::ir::QuestionKind::Unblock,
                    context: "the worker asked a person".to_owned(),
                    options: crate::engine::coordinator::topology_question_options(
                        crate::ir::QuestionKind::Unblock,
                    ),
                },
            },
            lease: LeaseDisposition::PredictedReleased,
        },
    )
}

pub(super) fn run_a_budget_stopped_run_with_a_retained_generation_is_closed_run_ending_and_ends() {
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

pub(super) fn publish_alpha(fixture: &Fixture) -> PlantedTransaction {
    use crate::workspace_manager::fixture::git;
    let planted = plant_queued_candidate(fixture);
    append_events(
        fixture,
        &[
            fast_prepared(fixture, &planted),
            TopologyEventBody::TaskMerged {
                data: crate::topology::events::TaskMerged {
                    sequence: crate::topology::events::SequenceId(0),
                    merged_sha: planted.commit.clone(),
                    satisfies: vec![ALPHA],
                    lease_release: crate::topology::events::MergeLeaseRelease::Candidate {
                        key: ALPHA,
                        generation: GEN,
                    },
                },
            },
        ],
    );
    git(
        &fixture.repo_root,
        &[
            "update-ref",
            fixture.started.integration_ref.as_str(),
            planted.commit.as_str(),
        ],
    );
    planted
}

pub(super) fn run_append_error_inside_closure_ends_command_and_resume_completes_closure() {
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

pub(super) fn run_closure_kill_child() {
    use crate::engine::topology::run::{RunSeams, TopologyRun};
    use crate::engine::topology::select::Ceiling;

    let repo_root = PathBuf::from(
        std::env::var("UPSTROKE_TEST_KILL_REPO").expect("the parent names the repository"),
    );
    let git_dir = PathBuf::from(
        std::env::var("UPSTROKE_TEST_KILL_GITDIR").expect("the parent names the git dir"),
    );
    let shape = match std::env::var("UPSTROKE_TEST_KILL_SHAPE").as_deref() {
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

pub(super) struct ArmedFinalization {
    inner: HarnessTopologyHooks,
    effects: ArmedSite,
    rundir: ArmedSite,
}

pub(super) struct OrderedHooks {
    inner: HarnessTopologyHooks,
    effects: OrderedEffects,
    events: OrderedEvents,
}

type SharedTimeline = Arc<Mutex<Vec<(EffectSiteId, HookPhase)>>>;

struct OrderedEffects {
    inner: crate::workspace_manager::HarnessEffects,
    timeline: SharedTimeline,
}

struct OrderedEvents {
    inner: crate::events::log::HarnessEventHooks,
    timeline: SharedTimeline,
}

impl OrderedHooks {
    pub(super) fn new(harness: &Arc<Mutex<HookHarness>>) -> Self {
        let timeline: SharedTimeline = Arc::new(Mutex::new(Vec::new()));
        Self {
            inner: HarnessTopologyHooks::new(Arc::clone(harness)),
            effects: OrderedEffects {
                inner: crate::workspace_manager::HarnessEffects::new(Arc::clone(harness)),
                timeline: Arc::clone(&timeline),
            },
            events: OrderedEvents {
                inner: crate::events::log::HarnessEventHooks::new(Arc::clone(harness)),
                timeline,
            },
        }
    }

    pub(super) fn timeline(&self) -> SharedTimeline {
        Arc::clone(&self.effects.timeline)
    }
}

impl crate::workspace_manager::EffectHooks for OrderedEffects {
    fn phase(&mut self, site: EffectSiteId, phase: HookPhase) -> Injection {
        self.timeline
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((site, phase));
        self.inner.phase(site, phase)
    }

    fn refusal_cause(&self) -> Option<String> {
        self.inner.refusal_cause()
    }
}

impl crate::events::log::EventHooks for OrderedEvents {
    fn phase(&mut self, site: EventSite, phase: HookPhase) {
        self.timeline
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((EffectSiteId::Event(site), phase));
        self.inner.phase(site, phase);
    }

    fn point(&mut self, site: EventSite, point: SubEffectPoint, mode: InjectionMode) -> Injection {
        self.inner.point(site, point, mode)
    }
}

impl TopologyHooks for OrderedHooks {
    fn effects(&mut self) -> &mut dyn crate::workspace_manager::EffectHooks {
        &mut self.effects
    }

    fn rundir(&mut self) -> &mut dyn rundir::RunDirHooks {
        self.inner.rundir()
    }

    fn events(&mut self) -> &mut dyn crate::events::log::EventHooks {
        &mut self.events
    }

    fn container(&mut self) -> &mut dyn crate::runner::container::ContainerHooks {
        self.inner.container()
    }

    fn spawn(&mut self) -> &mut dyn crate::agent::proc::SpawnHooks {
        self.inner.spawn()
    }
}

pub(super) struct ArmedSite {
    pub(super) harness: Arc<Mutex<HookHarness>>,
    pub(super) at: (EffectSiteId, HookPhase),
    pub(super) injection: Injection,
    pub(super) nth: usize,
    pub(super) seen: usize,
    pub(super) report: Option<PathBuf>,
}

impl ArmedSite {
    pub(super) fn consult(&mut self, site: EffectSiteId, phase: HookPhase) -> Injection {
        self.harness
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .hook(site, phase);
        if let Some(path) = &self.report {
            report(
                path,
                &serde_json::to_string(&(site, phase)).expect("a consulted cell serializes"),
            );
        }
        if (site, phase) != self.at {
            return Injection::Proceed;
        }
        self.seen += 1;
        if self.seen == self.nth {
            self.injection
        } else {
            Injection::Proceed
        }
    }
}

impl ArmedFinalization {
    pub(super) fn new(harness: &Arc<Mutex<HookHarness>>, at: (EffectSiteId, HookPhase)) -> Self {
        Self::answering(harness, at, Injection::Error)
    }

    fn answering(
        harness: &Arc<Mutex<HookHarness>>,
        at: (EffectSiteId, HookPhase),
        injection: Injection,
    ) -> Self {
        Self::answering_at_nth(harness, at, injection, 1)
    }

    pub(super) fn answering_at_nth(
        harness: &Arc<Mutex<HookHarness>>,
        at: (EffectSiteId, HookPhase),
        injection: Injection,
        nth: usize,
    ) -> Self {
        let armed = || ArmedSite {
            harness: Arc::clone(harness),
            at,
            injection,
            nth,
            seen: 0,
            report: None,
        };
        Self {
            inner: HarnessTopologyHooks::new(Arc::clone(harness)),
            effects: armed(),
            rundir: armed(),
        }
    }

    fn reporting_to(mut self, path: &Path) -> Self {
        self.effects.report = Some(path.to_path_buf());
        self.rundir.report = Some(path.to_path_buf());
        self
    }
}

impl crate::workspace_manager::EffectHooks for ArmedSite {
    fn phase(&mut self, site: EffectSiteId, phase: HookPhase) -> Injection {
        self.consult(site, phase)
    }

    fn refusal_cause(&self) -> Option<String> {
        None
    }
}

impl rundir::RunDirHooks for ArmedSite {
    fn hook(&mut self, site: EffectSiteId, phase: HookPhase) -> Injection {
        self.consult(site, phase)
    }
}

impl TopologyHooks for ArmedFinalization {
    fn effects(&mut self) -> &mut dyn crate::workspace_manager::EffectHooks {
        &mut self.effects
    }

    fn rundir(&mut self) -> &mut dyn rundir::RunDirHooks {
        &mut self.rundir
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
}

pub(super) fn candidates_refs_of(fixture: &Fixture) -> Vec<(String, String)> {
    let mut refs: Vec<(String, String)> = fixture
        .manager()
        .refs_under(&format!(
            "{}candidates/",
            crate::engine::topology::candidate::run_namespace(RUN_ID)
        ))
        .expect("refs");
    refs.sort();
    refs
}

pub(super) fn pins_of(fixture: &Fixture) -> Vec<String> {
    let namespace = crate::engine::topology::candidate::run_namespace(RUN_ID);
    fixture
        .manager()
        .refs_under(&namespace)
        .expect("refs")
        .into_iter()
        .map(|(refname, _)| refname)
        .filter(|refname| {
            refname.contains("/prepared/") || refname.contains("/candidate-prepared/")
        })
        .collect()
}

#[track_caller]
pub(super) fn assert_finalized(planted: &FinishedPlanting, outcome: &RunOutcome, tag: &str) {
    let fixture = &planted.fixture;
    let manager = fixture.manager();
    assert!(
        !planted.beta_worktree.exists(),
        "{tag}: (i) the closed generation's worktree is pruned"
    );
    assert!(
        manager.intents().expect("intents").is_empty(),
        "{tag}: every intent — task, snapshot, staging — is pruned: {:?}",
        manager.intents().expect("intents")
    );
    if let Some(snapshot) = &planted.snapshot {
        assert!(!snapshot.exists(), "{tag}: (ii) the snapshot is pruned");
    }
    if let Some(staging) = &planted.staging {
        assert!(
            !staging.exists(),
            "{tag}: (iii) the staging worktree is pruned"
        );
    }
    assert!(
        pins_of(fixture).is_empty(),
        "{tag}: (iv) every prepared and candidate-prepared pin is pruned: {:?}",
        pins_of(fixture)
    );
    let refs = candidates_refs_of(fixture);
    match outcome {
        RunOutcome::Complete => assert!(
            refs.is_empty(),
            "{tag}: (v) Complete prunes every candidates ref: {refs:?}"
        ),
        _ => assert_eq!(
            refs,
            vec![(
                planted.candidate.candidate_ref.as_str().to_owned(),
                planted.candidate.commit_sha.as_str().to_owned()
            )],
            "{tag}: (v) every other outcome retains the candidates refs"
        ),
    }
    assert!(
        !manager.execution_root().exists(),
        "{tag}: (vi) the emptied execution root is pruned"
    );
    planted.answer_files.assert_untouched(tag);
    let report = report_of(fixture);
    assert_eq!(report.outcome.as_ref(), Some(outcome), "{tag}");
    assert_eq!(
        report.retained_candidates.len(),
        usize::from(*outcome != RunOutcome::Complete),
        "{tag}: the report lists the retained refs and nothing at Complete"
    );
    assert_eq!(
        finished_events(&TopologyFold::parse_log(&fixture.log_bytes()).expect("parses")).len(),
        1,
        "{tag}: finalization appends nothing"
    );
    assert!(
        !planted.report_leftover.exists()
            && rundir::report_staging_leftovers(&fixture.public(), &fixture.private())
                .expect("listed")
                .is_empty(),
        "{tag}: the staged report a dead writer left is reclaimed inside the report site, on \
         either branch, and nothing of the report's protocol is left staged"
    );
    assert_objects_kept(planted, tag);
}

pub(super) struct FinalizationEffect {
    pub(super) sites: Vec<EffectSiteId>,
    pub(super) label: &'static str,
    pub(super) done: fn(&FinishedPlanting) -> bool,
    planted: fn(&FinishedPlanting) -> bool,
}

pub(super) fn finalization_effects(outcome: &RunOutcome) -> Vec<FinalizationEffect> {
    use crate::topology::effects::{LockSite, SnapshotSite};
    fn has_slot(
        planted: &FinishedPlanting,
        is: fn(&crate::workspace_manager::Slot) -> bool,
    ) -> bool {
        planted
            .fixture
            .manager()
            .intents()
            .expect("intents")
            .iter()
            .any(is)
    }
    fn ref_present(planted: &FinishedPlanting, refname: &str) -> bool {
        ref_target(&planted.fixture, refname).is_some()
    }
    let mut effects = vec![
        FinalizationEffect {
            sites: vec![
                EffectSiteId::RunDir(RunDirSite::WriteReport),
                EffectSiteId::Report(crate::topology::effects::ReportSite::Write),
            ],
            label: "report written",
            done: |planted| {
                planted.fixture.public().join("report.json").is_file()
                    && !planted.report_leftover.exists()
            },
            planted: |_| true,
        },
        FinalizationEffect {
            sites: vec![EffectSiteId::Worktree(WorktreeSite::Remove)],
            label: "beta's worktree removed",
            done: |planted| !planted.beta_worktree.exists(),
            planted: |_| true,
        },
        FinalizationEffect {
            sites: vec![EffectSiteId::Worktree(WorktreeSite::RemoveIntent)],
            label: "beta's intent removed",
            done: |planted| {
                !has_slot(planted, |slot| {
                    matches!(slot, crate::workspace_manager::Slot::Task { .. })
                })
            },
            planted: |_| true,
        },
        FinalizationEffect {
            sites: vec![EffectSiteId::Snapshot(SnapshotSite::Remove)],
            label: "the snapshot removed",
            done: |planted| planted.snapshot.as_ref().is_some_and(|path| !path.exists()),
            planted: |_| true,
        },
        FinalizationEffect {
            sites: vec![EffectSiteId::Snapshot(SnapshotSite::RemoveIntent)],
            label: "the snapshot's intent removed",
            done: |planted| {
                !has_slot(planted, |slot| {
                    matches!(slot, crate::workspace_manager::Slot::Snapshot { .. })
                })
            },
            planted: |_| true,
        },
        FinalizationEffect {
            sites: vec![EffectSiteId::Worktree(WorktreeSite::RemoveStaging)],
            label: "the staging worktree removed",
            done: |planted| planted.staging.as_ref().is_some_and(|path| !path.exists()),
            planted: |_| true,
        },
        FinalizationEffect {
            sites: vec![EffectSiteId::Worktree(WorktreeSite::RemoveStagingIntent)],
            label: "the staging intent removed",
            done: |planted| {
                !has_slot(planted, |slot| {
                    matches!(slot, crate::workspace_manager::Slot::Staging { .. })
                })
            },
            planted: |_| true,
        },
        FinalizationEffect {
            sites: vec![EffectSiteId::Ref(RefSite::DeletePreparedPin)],
            label: "the prepared pin deleted",
            done: |planted| {
                planted
                    .proposal_pin
                    .as_ref()
                    .is_some_and(|pin| !ref_present(planted, pin.as_str()))
            },
            planted: |_| true,
        },
        FinalizationEffect {
            sites: vec![EffectSiteId::Ref(RefSite::DeleteCandidatePin)],
            label: "the candidate-prepared pin deleted",
            done: |planted| !ref_present(planted, planted.prepared_pin.as_str()),
            planted: |planted| planted.surplus_candidate_pin,
        },
    ];
    if *outcome == RunOutcome::Complete {
        effects.push(FinalizationEffect {
            sites: vec![EffectSiteId::Ref(RefSite::DeleteCandidatesRef)],
            label: "the candidates ref deleted",
            done: |planted| candidates_refs_of(&planted.fixture).is_empty(),
            planted: |_| true,
        });
    }
    effects.push(FinalizationEffect {
        sites: vec![EffectSiteId::Worktree(WorktreeSite::RemoveExecutionRoot)],
        label: "the execution root removed",
        done: |planted| !planted.fixture.manager().execution_root().exists(),
        planted: |_| true,
    });
    effects.push(FinalizationEffect {
        sites: vec![EffectSiteId::Lock(LockSite::Release)],
        label: "the run lock released",
        done: |planted| !rundir::is_running(&planted.fixture.public()),
        planted: |_| true,
    });
    effects
}

fn finalization_sites(outcome: &RunOutcome) -> Vec<(EffectSiteId, HookPhase)> {
    finalization_effects(outcome)
        .iter()
        .flat_map(|effect| {
            effect
                .sites
                .iter()
                .flat_map(|site| [(*site, HookPhase::Before), (*site, HookPhase::After)])
                .collect::<Vec<_>>()
        })
        .collect()
}

#[track_caller]
fn assert_finalization_order(
    planted: &FinishedPlanting,
    faulted_harness: &Arc<Mutex<HookHarness>>,
    outcome: &RunOutcome,
    cell: (EffectSiteId, HookPhase),
    tag: &str,
) {
    use crate::topology::effects::LockSite;
    let effects = finalization_effects(outcome);
    let faulted = effects
        .iter()
        .position(|effect| effect.sites.contains(&cell.0))
        .expect("the cell names an effect of this outcome");
    let release = EffectSiteId::Lock(LockSite::Release);
    let survivable = cell.0 == release;
    for (index, effect) in effects.iter().enumerate() {
        if !(effect.planted)(planted) {
            assert!(
                index != faulted && (effect.done)(planted),
                "{tag}: `{}` has no residue in this plant, so no fault lands in it and it \
                 stays done",
                effect.label
            );
            continue;
        }
        let releases = effect.sites.contains(&release);
        let expected = (survivable && !releases)
            || index < faulted
            || (index == faulted && cell.1 == HookPhase::After);
        let done = if releases {
            faulted_harness
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .observed(release, HookPhase::After)
        } else {
            (effect.done)(planted)
        };
        assert_eq!(
            done,
            expected,
            "{tag}: after the fault, `{}` ({}) should {}be done — the cleanup order is \
             `CleanupStep::ORDER` and the fault stops it where it fires",
            effect
                .sites
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("+"),
            effect.label,
            if expected { "" } else { "not " }
        );
    }
    assert!(
        !rundir::is_running(&planted.fixture.public()),
        "{tag}: the faulted resume's guard released the run lock file"
    );
}

#[track_caller]
pub(super) fn assert_objects_kept(planted: &FinishedPlanting, tag: &str) {
    let fixture = &planted.fixture;
    let (fold, _) = replayed_with_events(fixture);
    let inventory = ledger_inventory(fixture, &fold, &planted.released, &planted.store);
    let store = store_objects(&fixture.repo_root);
    let missing: Vec<&String> = planted
        .store
        .iter()
        .filter(|object| store.binary_search(object).is_err())
        .collect();
    assert_eq!(
        (
            inventory.released_objects_missing,
            inventory.store_objects_missing
        ),
        (0, 0),
        "{tag}: R27 — finalization deleted an object the run's refs and worktrees referenced \
         ({} checked) or one the store held before it ({} listed; missing {missing:?}, the \
         planted orphan being {})",
        inventory.released_objects_checked,
        inventory.store_objects,
        planted.orphan
    );
    assert!(
        fixture
            .manager()
            .object_exists(&planted.orphan)
            .expect("cat-file"),
        "{tag}: R27 — the already-unreachable object the run never made is still in the store"
    );
    assert!(
        crate::workspace_manager::unreachable_objects(&fixture.repo_root)
            .expect("fsck")
            .contains(&planted.orphan),
        "{tag}: and still unreachable: finalization neither pruned nor referenced it"
    );
}

pub(super) fn fault_at_a_finalization_cell_and_converge(
    planted: &FinishedPlanting,
    outcome: &RunOutcome,
    (site, phase): (EffectSiteId, HookPhase),
    tag: &str,
) {
    let declared = planted.surplus_candidate_pin;
    let fixture = &planted.fixture;
    assert!(
        finalization_effects(outcome)
            .iter()
            .filter(|effect| !effect
                .sites
                .contains(&EffectSiteId::Lock(LockSite::Release)))
            .all(|effect| (effect.planted)(planted) != (effect.done)(planted)),
        "{tag}: the residue each step prunes is there to be pruned, and nothing stands \
         where the plant left none"
    );
    assert_eq!(
        candidate_pins_on_disk(fixture).len(),
        usize::from(declared),
        "{tag}: a candidate-prepared pin stands only where the cell declares the damage"
    );
    let before = fixture.log_bytes();
    let runtime = runtime_holding_the_record();
    let certifies = AlwaysCertifies;
    let given = Given::healthy(fixture, &runtime, &certifies);

    let faulted = harness();
    let mut armed = ArmedFinalization::new(&faulted, (site, phase));
    let (result, _) = resume_with(fixture, &mut armed, &given);
    let error = message(&result.expect_err("the fault ends the command"));
    let survivable = site == EffectSiteId::Lock(LockSite::Release);
    if survivable {
        assert!(
            error.contains("already finished as") && error.contains("finalized"),
            "{tag}: the release's fault is absorbed and the resume refuses: {error}"
        );
    } else {
        assert!(
            !error.contains("already finished"),
            "{tag}: the faulted resume did not reach the refusal: {error}"
        );
    }
    assert!(
        faulted
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .observed(site, phase),
        "{tag}: the armed site was reached, or the fault proved nothing"
    );
    assert_eq!(fixture.log_bytes(), before, "{tag}: nothing appended");
    planted
        .answer_files
        .assert_untouched(&format!("{tag}: after the fault"));
    assert!(
        wait_for_cleanup_hold_release(&fixture.public()),
        "{tag}: the run's cleanup lease is still held"
    );
    assert_finalization_order(planted, &faulted, outcome, (site, phase), tag);

    let second = harness();
    let (result, _) = resume(fixture, &second, &given);
    let text = message(&result.expect_err("the next resume finalizes then refuses"));
    if survivable {
        assert!(text.contains("already current"), "{tag}: {text}");
    } else {
        assert!(
            text.contains("already finished as") && text.contains("finalized"),
            "{tag}: {text}"
        );
    }
    assert_eq!(
        second.lock().unwrap_or_else(PoisonError::into_inner).count(
            EffectSiteId::Ref(RefSite::DeleteCandidatePin),
            HookPhase::Before
        ),
        u32::from(declared && phase == HookPhase::Before),
        "{tag}: the next resume deletes a candidate-prepared pin only where the cell \
         declared one and the fault came before its deletion"
    );
    assert_finalized(planted, outcome, tag);
    assert_eq!(fixture.log_bytes(), before, "{tag}: still nothing appended");

    assert!(
        wait_for_cleanup_hold_release(&fixture.public()),
        "{tag}: the run's cleanup lease is still held"
    );
    let report_bytes = std::fs::read(fixture.public().join("report.json"))
        .expect("the report the second resume left current");
    let leftover = plant_report_leftover(fixture);
    let staging = leftover
        .parent()
        .expect("the staged file is inside the staging directory")
        .to_path_buf();
    let third = harness();
    let (result, _) = resume(fixture, &third, &given);
    let text = message(&result.expect_err("a finalized run refuses again"));
    assert!(text.contains("already current"), "{tag}: {text}");
    let seen = third.lock().unwrap_or_else(PoisonError::into_inner);
    for site in [
        EffectSiteId::RunDir(RunDirSite::WriteReport),
        EffectSiteId::Report(crate::topology::effects::ReportSite::Write),
    ] {
        for phase in [HookPhase::Before, HookPhase::After] {
            assert!(
                seen.observed(site, phase),
                "{tag}: a converged finalization finds the report current and takes its \
                 directory barrier through `{site}` ({phase}), the fresh branch's since \
                 round 5"
            );
        }
    }
    assert_eq!(
        std::fs::read(fixture.public().join("report.json")).expect("the report stands"),
        report_bytes,
        "{tag}: and writes nothing: the report is byte-identical"
    );
    assert!(
        !leftover.exists(),
        "{tag}: the staged file a dead writer left before this resume is gone after the \
         fresh branch"
    );
    assert!(
        !staging.exists(),
        "{tag}: the directory its record names is gone after the fresh branch"
    );
    assert!(
        !rundir::report_staging_record(&fixture.private()).exists(),
        "{tag}: the record naming that directory is gone after the fresh branch"
    );
    assert!(
        !planted.report_leftover.exists()
            && rundir::report_staging_leftovers(&fixture.public(), &fixture.private())
                .expect("listed")
                .is_empty(),
        "{tag}: nothing was staged, and the staged report a dead writer left before this \
         resume is reclaimed on the fresh branch too"
    );
    for site in [
        EffectSiteId::Worktree(WorktreeSite::Remove),
        EffectSiteId::Snapshot(crate::topology::effects::SnapshotSite::Remove),
        EffectSiteId::Worktree(WorktreeSite::RemoveStaging),
        EffectSiteId::Ref(RefSite::DeletePreparedPin),
        EffectSiteId::Ref(RefSite::DeleteCandidatePin),
        EffectSiteId::Ref(RefSite::DeleteCandidatesRef),
    ] {
        assert!(
            !seen.touched(site),
            "{tag}: a converged finalization runs `{site}` again"
        );
    }
    assert!(
        seen.observed(EffectSiteId::Lock(LockSite::Release), HookPhase::After),
        "{tag}: a converged finalization still releases the run lock through the funnel"
    );
    planted
        .answer_files
        .assert_untouched(&format!("{tag}: after the repeated finalization"));
    assert_objects_kept(planted, &format!("{tag}: after the repeated finalization"));
}

pub(super) fn fault_at_every_finalization_cell(part: HookPhase) {
    for outcome in [RunOutcome::Halted, RunOutcome::Complete] {
        let mut cells = 0;
        for (site, phase) in finalization_sites(&outcome) {
            if phase != part {
                continue;
            }
            if site == EffectSiteId::Ref(RefSite::DeleteCandidatePin) {
                continue;
            }
            let tag = format!("{outcome:?}/{site}/{phase}");
            let planted = plant_finished_run_with(
                &format!("finalize-kill-{phase}-{cells}-{}", outcome_short(&outcome)),
                outcome.clone(),
                if outcome == RunOutcome::Complete {
                    AlphaEnd::Published
                } else {
                    AlphaEnd::Queued
                },
                FinishedResidue {
                    snapshot: true,
                    staging: true,
                    prepared_pin: true,
                },
            );
            assert!(
                !planted.surplus_candidate_pin
                    && candidate_pins_on_disk(&planted.fixture).is_empty(),
                "{tag}: this matrix plants no damage: the finished run's planting completed \
                 alpha's promotion, and no candidate-prepared pin stands"
            );
            cells += 1;
            fault_at_a_finalization_cell_and_converge(&planted, &outcome, (site, phase), &tag);
        }
        assert_eq!(
            cells,
            if outcome == RunOutcome::Complete {
                24 / 2
            } else {
                22 / 2
            },
            "{outcome:?}/{part}: both phases of every effect's site but the candidate-prepared \
             pin's, the report's two sites among them, are 24 cells at Complete and 22 at \
             Halted; `finalization_sites` yields both phases of every site, so this phase's \
             part runs half of them and the other phase's part the other half"
        );
    }
}

const FINALIZATION_KILL_CHILD: &str = "engine::topology::recover::tests::finalization_kill_child";

const FINALIZATION_RESUME_CHILD: &str =
    "engine::topology::recover::tests::finalization_resume_child";

const FINALIZATION_CHILD_BOUND: Duration = Duration::from_secs(120);

fn resume_the_planted_run_in_this_child(
    hooks: &mut dyn TopologyHooks,
) -> Result<(Recovered, RunHandle), UpstrokeError> {
    let repo_root = PathBuf::from(
        std::env::var_os("UPSTROKE_TEST_KILL_REPO").expect("the parent names the repository"),
    );
    let git_dir = PathBuf::from(
        std::env::var_os("UPSTROKE_TEST_KILL_GITDIR").expect("the parent names the git dir"),
    );
    let repo_key = RepoKey::v1(&std::fs::canonicalize(&git_dir).expect("the git dir exists"));
    let runtime = runtime_holding_the_record();
    let liveness = FakeOwnerLiveness::new();
    let view = DisposableDirView::new(ContainerTrace::default());
    let certifies = AlwaysCertifies;
    let incarnation = IncarnationId(RESUMER.to_owned());
    let today = container_selection();
    let refs = RecordingRefs::with_log(
        &rundir::public_dir(&repo_root, RUN_ID).join(rundir::EVENT_LOG),
        RefShape::Direct,
        None,
    );
    let mut warnings = Vec::new();
    let root = RootDerived::derive_with(&repo_root, RUN_ID, None, TOPOLOGY_SCHEMA)
        .expect("(a0) derives in the child");
    let manager = crate::workspace_manager::WorkspaceManager::derive(
        &repo_root,
        root.private_root(),
        RUN_ID,
        RESUMER,
    )
    .expect("the child's repository and private root are real directories");
    run_recovery_order(
        root,
        &ResumeSeams {
            repo_root: &repo_root,
            worktree_git_dir: &git_dir,
            repo_key: &repo_key,
            incarnation: &incarnation,
            inputs: FrozenInputs {
                plan: plan_with(true),
                normalized_plan_digest: "sha256:aaaa".to_owned(),
            },
            today: &today,
            runtime: &runtime,
            liveness: &liveness,
            view: &view,
            preflight: &certifies,
            refs: &refs,
            manager: &manager,
            clock: &Frozen,
        },
        hooks,
        &mut warnings,
    )
}

pub(super) fn run_finalization_kill_child() {
    let cell: (EffectSiteId, HookPhase) = serde_json::from_str(
        &std::env::var("UPSTROKE_TEST_KILL_SITE").expect("the parent names the cell"),
    )
    .expect("the cell the parent names parses");
    let report_path = PathBuf::from(
        std::env::var_os("UPSTROKE_TEST_KILL_REPORT").expect("the parent names the report"),
    );
    let harness = harness();
    let mut hooks =
        ArmedFinalization::answering(&harness, cell, Injection::Kill).reporting_to(&report_path);
    let outcome = resume_the_planted_run_in_this_child(&mut hooks);
    let returned = format!(
        "the kill inside finalization did not take this process: {:?}",
        outcome.map(|(recovered, _)| recovered)
    );
    report(&report_path, &returned);
    panic!("{returned}");
}

pub(super) fn run_finalization_resume_child() {
    let report_path = PathBuf::from(
        std::env::var_os("UPSTROKE_TEST_KILL_REPORT").expect("the parent names the report"),
    );
    let harness = harness();
    let mut hooks = HarnessTopologyHooks::new(Arc::clone(&harness)).recording_durability();
    let outcome = resume_the_planted_run_in_this_child(&mut hooks);
    let released = {
        let seen = harness.lock().unwrap_or_else(PoisonError::into_inner);
        seen.observed(EffectSiteId::Lock(LockSite::Release), HookPhase::Before)
            && seen.observed(EffectSiteId::Lock(LockSite::Release), HookPhase::After)
    };
    let candidate_pin_deletions = harness
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .count(
            EffectSiteId::Ref(RefSite::DeleteCandidatePin),
            HookPhase::Before,
        );
    let resumed = serde_json::json!({
        "candidate_pin_deletions": candidate_pin_deletions,
        "refusal": outcome.as_ref().err().map(message),
        "continued": outcome.as_ref().ok().map(|(recovered, _)| format!("{recovered:?}")),
        "released_through_the_funnel": released,
    });
    report(&report_path, &resumed.to_string());
}

#[track_caller]
pub(super) fn kill_inside_finalization(
    planted: &FinishedPlanting,
    cell: (EffectSiteId, HookPhase),
    tag: &str,
) -> Arc<Mutex<HookHarness>> {
    use crate::workspace_manager::fixture::{died_by_abort, run_kill_child_within};

    let fixture = &planted.fixture;
    let report_path = fixture.root.join("finalization-kill-report");
    let armed = serde_json::to_string(&cell).expect("a cell serializes");
    let Some(status) = run_kill_child_within(
        FINALIZATION_KILL_CHILD,
        &[
            ("UPSTROKE_TEST_KILL_REPO", fixture.repo_root.as_os_str()),
            ("UPSTROKE_TEST_KILL_GITDIR", fixture.git_dir.as_os_str()),
            ("UPSTROKE_TEST_KILL_SITE", std::ffi::OsStr::new(&armed)),
            ("UPSTROKE_TEST_KILL_REPORT", report_path.as_os_str()),
        ],
        FINALIZATION_CHILD_BOUND,
    ) else {
        panic!(
            "{tag}: the kill child armed at `{}` ({}) did not end within \
             {FINALIZATION_CHILD_BOUND:?}, and was killed and reaped; it reported:\n{}",
            cell.0,
            cell.1,
            std::fs::read_to_string(&report_path).unwrap_or_default()
        );
    };
    assert!(
        died_by_abort(&status),
        "{tag}: the child did not die by the kill inside finalization: {status:?}; it reported:\n{}",
        std::fs::read_to_string(&report_path).unwrap_or_default()
    );
    let consulted: Vec<(EffectSiteId, HookPhase)> = std::fs::read_to_string(&report_path)
        .expect("the child reported what it consulted")
        .lines()
        .map(|line| serde_json::from_str(line).expect("each line the child reported is a cell"))
        .collect();
    assert_eq!(
        consulted.last(),
        Some(&cell),
        "{tag}: the kill took the child at the armed cell, the last one it consulted"
    );
    let observed = harness();
    for (site, phase) in consulted {
        observed
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .hook(site, phase);
    }
    observed
}

#[track_caller]
pub(super) fn resume_in_a_fresh_process(planted: &FinishedPlanting, tag: &str) -> (String, bool) {
    use crate::workspace_manager::fixture::run_kill_child_within;

    let fixture = &planted.fixture;
    let report_path = fixture.root.join("finalization-resume-report");
    let Some(status) = run_kill_child_within(
        FINALIZATION_RESUME_CHILD,
        &[
            ("UPSTROKE_TEST_KILL_REPO", fixture.repo_root.as_os_str()),
            ("UPSTROKE_TEST_KILL_GITDIR", fixture.git_dir.as_os_str()),
            ("UPSTROKE_TEST_KILL_REPORT", report_path.as_os_str()),
        ],
        FINALIZATION_CHILD_BOUND,
    ) else {
        panic!(
            "{tag}: the resume child did not end within {FINALIZATION_CHILD_BOUND:?}, and was \
             killed and reaped; it reported:\n{}",
            std::fs::read_to_string(&report_path).unwrap_or_default()
        );
    };
    let reported = std::fs::read_to_string(&report_path).unwrap_or_default();
    assert!(
        status.success(),
        "{tag}: the resume child did not finish: {status:?}; it reported:\n{reported}"
    );
    let resumed: serde_json::Value = serde_json::from_str(reported.trim_end())
        .expect("the resume child reported one JSON object");
    let refusal = resumed
        .get("refusal")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_else(|| panic!("{tag}: the next resume did not refuse: {resumed}"));
    let released = resumed
        .get("released_through_the_funnel")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or_else(|| panic!("{tag}: the resume child reported no release: {resumed}"));
    (refusal.to_owned(), released)
}

#[track_caller]
fn candidate_pin_deletions_of_the_fresh_resume(planted: &FinishedPlanting, tag: &str) -> u64 {
    let reported = std::fs::read_to_string(planted.fixture.root.join("finalization-resume-report"))
        .unwrap_or_default();
    serde_json::from_str::<serde_json::Value>(reported.trim_end())
        .ok()
        .and_then(|resumed| {
            resumed
                .get("candidate_pin_deletions")
                .and_then(serde_json::Value::as_u64)
        })
        .unwrap_or_else(|| {
            panic!("{tag}: the resume child reported no candidate-pin count: {reported}")
        })
}

pub(super) fn kill_at_a_finalization_cell_and_converge(
    planted: &FinishedPlanting,
    outcome: &RunOutcome,
    (site, phase): (EffectSiteId, HookPhase),
    tag: &str,
) {
    let declared = planted.surplus_candidate_pin;
    let pin_outlives_the_kill = declared && phase == HookPhase::Before;
    let fixture = &planted.fixture;
    let before = fixture.log_bytes();
    assert_eq!(
        candidate_pins_on_disk(fixture).len(),
        usize::from(declared),
        "{tag}: a candidate-prepared pin stands only where the cell declares the damage"
    );

    let observed = kill_inside_finalization(planted, (site, phase), tag);
    assert_eq!(
        fixture.log_bytes(),
        before,
        "{tag}: the death appended nothing"
    );
    assert_eq!(
        candidate_pins_on_disk(fixture).len(),
        usize::from(pin_outlives_the_kill),
        "{tag}: at the boundary the next resume reads, no candidate-prepared pin stands \
         beside the completed promotion but the declared one a kill before its deletion left"
    );
    planted
        .answer_files
        .assert_untouched(&format!("{tag}: after the kill"));
    assert!(
        wait_for_cleanup_hold_release(&fixture.public()),
        "{tag}: the dead child's cleanup lease is still held"
    );
    assert_finalization_order(planted, &observed, outcome, (site, phase), tag);
    let report_current = fixture.public().join("report.json").is_file();

    let (text, released) = resume_in_a_fresh_process(planted, tag);
    assert!(
        text.contains(&format!("already finished as `{}`", outcome_short(outcome)))
            && text.contains("finalized")
            && text.contains(if report_current {
                "already current"
            } else {
                "regenerated"
            }),
        "{tag}: the next resume finalizes then refuses, and writes the report only when the \
         kill came before it: {text}"
    );
    assert_eq!(
        candidate_pin_deletions_of_the_fresh_resume(planted, tag),
        u64::from(pin_outlives_the_kill),
        "{tag}: the fresh resume deletes no candidate-prepared pin but the declared one, so \
         what it repairs is what the kill at this cell left"
    );
    assert_finalized(planted, outcome, &format!("{tag}: after the kill"));
    assert_eq!(fixture.log_bytes(), before, "{tag}: still nothing appended");
    assert_eq!(
        report_of(fixture).runner,
        fixture.started.runner,
        "{tag}: the report names the recorded runner"
    );
    assert!(
        released,
        "{tag}: the converging resume released the run lock through the funnel"
    );
    let once = replayed(fixture);
    let twice = replayed(fixture);
    assert_eq!(
        once.state(),
        twice.state(),
        "{tag}: replay from disk twice equal"
    );
    assert_eq!(
        once.finished(),
        Some(outcome),
        "{tag}: the replayed log ends as the run finished"
    );
}

pub(super) fn kill_at_every_finalization_cell(outcome: &RunOutcome, part: HookPhase) {
    let mut cells = 0;
    for (site, phase) in finalization_sites(outcome) {
        if phase != part {
            continue;
        }
        if site == EffectSiteId::Ref(RefSite::DeleteCandidatePin) {
            continue;
        }
        let tag = format!("{outcome:?}/{site}/{phase}");
        let planted = plant_finished_run_with(
            &format!("finalize-killed-{phase}-{cells}-{}", outcome_short(outcome)),
            outcome.clone(),
            if *outcome == RunOutcome::Complete {
                AlphaEnd::Published
            } else {
                AlphaEnd::Queued
            },
            FinishedResidue {
                snapshot: true,
                staging: true,
                prepared_pin: true,
            },
        );
        assert!(
            !planted.surplus_candidate_pin && candidate_pins_on_disk(&planted.fixture).is_empty(),
            "{tag}: this matrix plants no damage: the finished run's planting completed alpha's \
             promotion, and no candidate-prepared pin stands"
        );
        cells += 1;
        kill_at_a_finalization_cell_and_converge(&planted, outcome, (site, phase), &tag);
    }
    assert_eq!(
        cells,
        if *outcome == RunOutcome::Complete {
            24 / 2
        } else {
            22 / 2
        },
        "{outcome:?}/{part}: both phases of every effect's site but the candidate-prepared \
         pin's, the report's two sites among them, are 24 cells at Complete and 22 at Halted; \
         `finalization_sites` yields both phases of every site, so this phase's part runs half \
         of them and the other phase's part the other half"
    );
}

pub(super) fn outcome_short(outcome: &RunOutcome) -> &'static str {
    match outcome {
        RunOutcome::Complete => "complete",
        RunOutcome::Halted => "halted",
        RunOutcome::Parked => "parked",
        RunOutcome::BudgetExceeded => "budget",
    }
}

pub(super) fn run_kill_after_run_finished_before_report() {
    use crate::engine::topology::select::Ceiling;

    let fixture = Fixture::build(
        "finalize-before-report",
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
    let manager = fixture.manager();
    let observed = harness();
    let mut armed = ArmedFinalization::new(
        &observed,
        (
            EffectSiteId::RunDir(RunDirSite::WriteReport),
            HookPhase::Before,
        ),
    );
    let adapters = crate::engine::topology::scaffold::ScaffoldAdapters::new();
    with_live_run_hooked(
        &fixture,
        &mut armed,
        Ceiling::unlimited(),
        &adapters,
        |run, seams, hooks| {
            let error = run
                .step(seams, hooks)
                .expect_err("the report write faults after run_finished");
            assert!(!error.to_string().contains("already finished"), "{error}");
            assert_eq!(
                run.fold().finished(),
                Some(&RunOutcome::Complete),
                "the end is durable and folded before the report"
            );
        },
    );
    let log = TopologyFold::parse_log(&fixture.log_bytes()).expect("parses");
    assert_eq!(finished_events(&log).len(), 1, "run_finished is durable");
    assert!(
        !fixture.public().join("report.json").exists(),
        "and nothing after it ran"
    );
    assert!(manager.execution_root().exists());

    let runtime = runtime_holding_the_record();
    let certifies = AlwaysCertifies;
    let given = Given::healthy(&fixture, &runtime, &certifies);
    let second = harness();
    let (result, _) = resume(&fixture, &second, &given);
    let text = message(&result.expect_err("the next process finalizes then refuses"));
    assert!(
        text.contains("already finished as `complete`") && text.contains("regenerated"),
        "{text}"
    );
    assert_eq!(report_of(&fixture).outcome, Some(RunOutcome::Complete));
    assert!(!manager.execution_root().exists());
    assert_eq!(
        finished_events(&TopologyFold::parse_log(&fixture.log_bytes()).expect("parses")).len(),
        1
    );
}

impl FinishedPlanting {
    pub(super) fn candidates_ref_display(&self) -> &str {
        self.candidate.candidate_ref.as_str()
    }
}

pub(super) fn publish_answer_file(answers: &Path, id: &crate::ir::QuestionId, text: &str) {
    let component = crate::util::filename_component(id.as_str());
    let staged = crate::rundir::stage_answer(
        answers,
        &component,
        &crate::ir::Answer::Answered {
            text: text.to_owned(),
        },
        &mut NoHooks,
    )
    .expect("the answer is staged");
    assert_eq!(
        crate::rundir::publish_answer(staged, &mut NoHooks).expect("the answer is published"),
        crate::interaction::AnswerPublication::Published
    );
}

pub(super) fn with_live_run_hooked_runner<R>(
    fixture: &Fixture,
    harness: &Arc<Mutex<HookHarness>>,
    ceiling: crate::engine::topology::select::Ceiling,
    adapters: &crate::engine::topology::scaffold::ScaffoldAdapters,
    runner: &dyn Runner,
    body: impl FnOnce(
        &mut crate::engine::topology::run::TopologyRun,
        &crate::engine::topology::run::RunSeams<'_>,
        &mut dyn TopologyHooks,
    ) -> R,
) -> R {
    use crate::engine::topology::run::{RunSeams, TopologyRun};

    let mut hooks = HarnessTopologyHooks::new(Arc::clone(harness));
    let (_recovered, handle) =
        resume_with_real_refs_hooked(fixture, &mut hooks).expect("the planted state resumes");
    let mut run = TopologyRun::resumed(handle, fixture.inputs(), ceiling);
    let sleeper = RecordingSleeper::default();
    let manager = fixture.manager();
    let paths = crate::rundir::RunPaths::with_private_root(
        &fixture.repo_root,
        &fixture.started.run_id,
        &fixture.private_root,
    );
    paths.create().expect("the run directories are creatable");
    let plans = crate::engine::assembly::FrozenPlans {
        adapters,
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
        runner,
        adapters,
        paths: &paths,
        plans: &plans,
        reviews: &crate::engine::attempt::LegacyReviewPasses,
        input_policy: &crate::engine::attempt::LegacyReviewInputPolicy,
        answers: &crate::interaction::UnattendedAnswers,
        ids: &FixedIds,
        halts_run: false,
    };
    body(&mut run, &seams, &mut hooks)
}

pub(super) fn referenced_objects(fixture: &Fixture) -> Vec<String> {
    use crate::workspace_manager::fixture::git;
    let manager = fixture.manager();
    let namespace = crate::engine::topology::candidate::run_namespace(RUN_ID);
    let mut objects: Vec<String> = manager
        .refs_under(&namespace)
        .expect("refs")
        .into_iter()
        .map(|(_, oid)| oid)
        .collect();
    for slot in manager.intents().expect("intents") {
        let worktree = manager.slot_path(&slot);
        if worktree.join(".git").exists() {
            objects.push(git(&worktree, &["rev-parse", "HEAD"]));
        }
    }
    objects.sort();
    objects.dedup();
    objects
}

pub(super) fn slots_present(
    manager: &crate::workspace_manager::WorkspaceManager,
    namespace: &str,
    is: fn(&crate::workspace_manager::Slot) -> bool,
) -> u32 {
    let mut seen: std::collections::BTreeSet<PathBuf> = manager
        .intents()
        .expect("intents")
        .into_iter()
        .filter(is)
        .map(|slot| manager.slot_path(&slot))
        .collect();
    if let Ok(entries) = std::fs::read_dir(manager.execution_root().join(namespace)) {
        seen.extend(entries.flatten().map(|entry| entry.path()));
    }
    u32::try_from(seen.len()).expect("a small count")
}

pub(super) fn files_ending_with(dir: &Path, suffix: &str) -> u32 {
    let count = std::fs::read_dir(dir)
        .map(|entries| {
            entries
                .flatten()
                .filter(|entry| entry.file_name().to_string_lossy().ends_with(suffix))
                .count()
        })
        .unwrap_or(0);
    u32::try_from(count).expect("a small count")
}

pub(super) fn files_under(dir: &Path) -> u32 {
    fn walk(dir: &Path, count: &mut u32) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(&path, count);
            } else {
                *count += 1;
            }
        }
    }
    let mut count = 0;
    walk(dir, &mut count);
    count
}

pub(super) fn store_objects(repo_root: &Path) -> Vec<String> {
    use crate::workspace_manager::fixture::git;
    let mut objects: Vec<String> = git(
        repo_root,
        &[
            "cat-file",
            "--batch-all-objects",
            "--batch-check=%(objectname)",
        ],
    )
    .lines()
    .map(|line| line.trim().to_owned())
    .filter(|line| !line.is_empty())
    .collect();
    objects.sort();
    objects
}

pub(super) fn plant_unreachable_object(fixture: &Fixture, tag: &str) -> String {
    use crate::workspace_manager::fixture::{git, write_file};
    let path = fixture.private_root.join(format!("orphan-{tag}.txt"));
    write_file(
        &path,
        format!(
            "an object nothing references: {tag} {}\n",
            std::process::id()
        )
        .as_bytes(),
    );
    let object = git(
        &fixture.repo_root,
        &["hash-object", "-w", &path.to_string_lossy()],
    )
    .trim()
    .to_owned();
    assert!(
        crate::workspace_manager::unreachable_objects(&fixture.repo_root)
            .expect("fsck")
            .contains(&object),
        "the planted object is unreachable"
    );
    object
}

pub(super) fn run_kill_inside_closure_recovers() {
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
