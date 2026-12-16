use super::*;

fn f_prune_whole(base: &std::path::Path, checkout: &std::path::Path) {
    let pointer = checkout.join(".git");
    let bytes = std::fs::read(&pointer).expect("the checkout's .git");
    crate::workspace_manager::fixture::remove_file(&pointer);
    crate::workspace_manager::fixture::git(base, &["worktree", "prune", "--expire=now"]);
    crate::workspace_manager::fixture::write_file(&pointer, &bytes);
}

fn f_cls_tasks() -> [WideTask; 3] {
    [
        WideTask::deleting_every_tracked_file("beta"),
        WideTask::independent("alpha"),
        WideTask::hinted("gamma", &["src/gamma/"], "a.txt"),
    ]
}

fn f_stale_tasks() -> [WideTask; 3] {
    [
        WideTask::independent("beta"),
        WideTask::independent("alpha"),
        WideTask::independent("gamma"),
    ]
}

fn f_rejected_conflict_of_gamma(events: &[TopologyEvent]) -> bool {
    events.iter().any(|event| {
        matches!(
            &event.body,
            TopologyEventBody::MergeRejected { data }
                if data.candidate.key == TaskKey(2)
                    && matches!(
                        data.disposition,
                        crate::topology::events::RejectionDisposition::Conflict { .. }
                    )
        )
    })
}

fn f_gamma_queued(tag: &str, tasks: &[WideTask], runner: RecordingRunner) -> Wide {
    let mut wide = Wide::durable(tag, tasks, 3, WidePlans::default(), holding(tasks, &[]));
    let mut hooks = FHooks::over(&wide);
    hooks.effects.fail_at = Some((F_PICK, FPhase::Before));
    let pipelines = wide.env.pipelines();
    let held = Arc::clone(&wide.env.runner);
    let mut scheduler = if tasks.len() == 3 {
        Scheduler::scripted(&held, Box::new(alpha_waits_for_gammas_integration))
    } else {
        Scheduler::first(&held)
    };
    let ended = wide.run.run_concurrently(
        &wide.env.seams(),
        &pipelines,
        &mut hooks,
        Some(&mut scheduler),
    );
    drop(scheduler);
    drop(hooks);
    assert!(
        ended.is_err(),
        "the first command ends at gamma's pick: {:?}",
        kinds_of(&wide.env.durable_events())
    );
    assert!(f_verification_started_of_gamma(&wide.env.durable_events()).is_empty());
    let (_, resumed) = wide
        .resume(
            "inc-2",
            runner,
            crate::engine::topology::select::Ceiling::unlimited(),
        )
        .expect("the run resumes with gamma's stale candidate queued");
    resumed
}

fn f_delete_staging_index_at_the_classification(hooks: &mut FHooks, root: PathBuf, rewrite: bool) {
    hooks.effects.before_access.push((
        F_PICK,
        FPhase::Before,
        Box::new(move |_| {
            let checkout = f_only_checkout_under(&root.join("merge"));
            crate::workspace_manager::fixture::remove_file(&f_entry_of(&checkout).join("index"));
            if rewrite {
                crate::workspace_manager::fixture::git(&checkout, &["read-tree", "HEAD"]);
            }
        }),
    ));
}

fn f_cls_run_width_three(tag: &'static str, concurrency: bool) {
    bounded(tag, move || {
        let tasks = f_cls_tasks();
        let mut wide = Wide::durable(tag, &tasks, 3, WidePlans::default(), holding(&tasks, &[]));
        let root = wide.env.fixture.manager.execution_root().to_path_buf();
        let mut hooks = FHooks::over(&wide);
        f_delete_staging_index_at_the_classification(&mut hooks, root, false);
        let pipelines = wide.env.pipelines();
        let runner = Arc::clone(&wide.env.runner);
        let mut scheduler =
            Scheduler::scripted(&runner, Box::new(alpha_waits_for_gammas_integration));
        let result = wide.run.run_concurrently(
            &wide.env.seams(),
            &pipelines,
            &mut hooks,
            Some(&mut scheduler),
        );
        drop(scheduler);
        drop(hooks);
        f_registry_refused(result, &["classification", "index"], &wide);
        let events = wide.env.durable_events();
        assert!(
            f_verification_started_of_gamma(&events).is_empty(),
            "nothing is appended for gamma's sequence: {:?}",
            kinds_of(&events)
        );
        assert!(!f_rejected_conflict_of_gamma(&events));
        if concurrency {
            assert!(
                wide.run.discarded() >= 1,
                "the live attempt's completion is discarded: {}",
                wide.run.discarded()
            );
            assert!(
                !wide
                    .run
                    .warnings()
                    .iter()
                    .any(|warning| warning.contains("classification")),
                "{:?}",
                wide.run.warnings()
            );
        }
        let resumed = f_finish(wide, "inc-2", &tasks);
        let events = resumed.env.durable_events();
        assert!(
            f_rejected_conflict_of_gamma(&events),
            "the next resume integrates gamma again and rejects the conflict: {:?}",
            kinds_of(&events)
        );
        if concurrency {
            assert!(
                events.iter().any(|event| matches!(
                    &event.body,
                    TopologyEventBody::AttemptInterrupted { data } if data.key == TaskKey(1)
                )),
                "the attempt the refusal cancelled is settled interrupted: {:?}",
                kinds_of(&events)
            );
        }
    });
}

#[test]
fn a_stale_conflict_read_through_a_deleted_staging_index_ends_the_command_at_width_three() {
    f_cls_run_width_three("f-cls-run-width-three", false);
}

#[test]
fn a_classification_refused_beside_a_live_attempt_cancels_it_and_the_resume_integrates_again() {
    f_cls_run_width_three("f-conc-5-classification", true);
}

#[test]
fn a_stale_conflict_read_through_a_deleted_staging_index_ends_the_step_at_width_one() {
    bounded("f-cls-run-width-one", move || {
        let tasks = f_cls_tasks();
        let mut wide = f_gamma_queued(
            "f-cls-run-width-one",
            &tasks,
            RecordingRunner::new().answering(wide_responder(&tasks, &[])),
        );
        let root = wide.env.fixture.manager.execution_root().to_path_buf();
        let mut hooks = FHooks::over(&wide);
        f_delete_staging_index_at_the_classification(&mut hooks, root, false);
        let seams = wide.env.seams();
        let result = f_step_to_error(&mut wide.run, &seams, &mut hooks);
        drop(hooks);
        f_registry_refused(result, &["classification", "index"], &wide);
        assert!(f_verification_started_of_gamma(&wide.env.durable_events()).is_empty());
        let resumed = f_finish(wide, "inc-3", &tasks);
        assert!(f_rejected_conflict_of_gamma(&resumed.env.durable_events()));
    });
}

#[test]
fn a_staging_index_written_again_before_the_classification_reads_as_already_present() {
    bounded("f-residual-iii", move || {
        let tasks = f_cls_tasks();
        let mut wide = Wide::durable(
            "f-residual-iii",
            &tasks,
            3,
            WidePlans::default(),
            holding(&tasks, &[]),
        );
        let root = wide.env.fixture.manager.execution_root().to_path_buf();
        let mut hooks = FHooks::over(&wide);
        f_delete_staging_index_at_the_classification(&mut hooks, root, true);
        let pipelines = wide.env.pipelines();
        let runner = Arc::clone(&wide.env.runner);
        let mut scheduler =
            Scheduler::scripted(&runner, Box::new(alpha_waits_for_gammas_integration));
        let progress = wide
            .run
            .run_concurrently(
                &wide.env.seams(),
                &pipelines,
                &mut hooks,
                Some(&mut scheduler),
            )
            .expect("R-REWRITE: the rewritten index reads whole and the run goes on");
        drop(scheduler);
        drop(hooks);
        assert!(
            matches!(progress, Progress::Finished { .. }),
            "{progress:?}"
        );
        let events = wide.env.durable_events();
        assert!(
            events.iter().any(|event| matches!(
                &event.body,
                TopologyEventBody::MergeVerificationStarted { data }
                    if data.candidate.key == TaskKey(2)
                        && data.basis == crate::topology::events::VerificationBasis::AlreadyPresent
            )),
            "the conflict reads as an empty pick, not seen by any check: {:?}",
            kinds_of(&events)
        );
        assert!(!f_rejected_conflict_of_gamma(&events));
    });
}

fn f_prune_staging_when_gamma_verification_starts(
    hooks: &mut FHooks,
    root: PathBuf,
    base: PathBuf,
) {
    hooks.on_fold.push((
        |body| {
            matches!(
                body,
                TopologyEventBody::MergeVerificationStarted { data } if data.candidate.key == TaskKey(2)
            )
        },
        Box::new(move || {
            let checkout = f_only_checkout_under(&root.join("merge"));
            f_prune_whole(&base, &checkout);
        }),
    ));
}

#[test]
fn a_verification_whose_staging_entry_is_pruned_before_its_diff_ends_resumably_at_width_three() {
    bounded("f-p1-verify-width-three", move || {
        let tasks = f_stale_tasks();
        let mut wide = Wide::durable(
            "f-p1-verify-width-three",
            &tasks,
            3,
            WidePlans::default(),
            holding(&tasks, &[]),
        );
        let root = wide.env.fixture.manager.execution_root().to_path_buf();
        let base = wide.env.fixture.base.clone();
        let mut hooks = FHooks::over(&wide);
        f_prune_staging_when_gamma_verification_starts(&mut hooks, root, base);
        let pipelines = wide.env.pipelines();
        let runner = Arc::clone(&wide.env.runner);
        let mut scheduler =
            Scheduler::scripted(&runner, Box::new(alpha_waits_for_gammas_integration));
        let result = wide.run.run_concurrently(
            &wide.env.seams(),
            &pipelines,
            &mut hooks,
            Some(&mut scheduler),
        );
        drop(scheduler);
        drop(hooks);
        f_registry_refused(result, &["merge", "worktree registration failed"], &wide);
        let events = wide.env.durable_events();
        let started = f_verification_started_of_gamma(&events);
        assert_eq!(started.len(), 1, "{:?}", kinds_of(&events));
        assert_eq!(
            kinds_of(&events).last(),
            Some(&"merge_verification_started"),
            "nothing after merge_verification_started"
        );
        let refused = started.first().copied().expect("one sequence");
        let resumed = f_finish(wide, "inc-2", &tasks);
        f_interrupted_and_verified_again(&resumed, refused);
    });
}

#[test]
fn a_verification_whose_staging_entry_is_pruned_before_its_diff_ends_resumably_at_width_one() {
    bounded("f-p1-verify-width-one", move || {
        let tasks = f_stale_tasks();
        let mut wide = f_gamma_queued(
            "f-p1-verify-width-one",
            &tasks,
            RecordingRunner::new().answering(wide_responder(&tasks, &[])),
        );
        f_keep_the_store(&wide);
        let root = wide.env.fixture.manager.execution_root().to_path_buf();
        let base = wide.env.fixture.base.clone();
        let mut hooks = FHooks::over(&wide);
        f_prune_staging_when_gamma_verification_starts(&mut hooks, root, base);
        let seams = wide.env.seams();
        let result = f_step_to_error(&mut wide.run, &seams, &mut hooks);
        drop(hooks);
        f_registry_refused(result, &["merge", "worktree registration failed"], &wide);
        let events = wide.env.durable_events();
        let refused = f_verification_started_of_gamma(&events)
            .last()
            .copied()
            .expect("gamma's verification started");
        assert_eq!(
            kinds_of(&events).last(),
            Some(&"merge_verification_started")
        );
        let resumed = f_finish(wide, "inc-3", &tasks);
        f_interrupted_and_verified_again(&resumed, refused);
    });
}

fn f_removing(name: &'static str) -> FCheckoutAct {
    Box::new(move |checkout| {
        crate::workspace_manager::fixture::remove_file(&f_entry_of(checkout).join(name));
    })
}

fn f_pruning(base: PathBuf) -> FCheckoutAct {
    Box::new(move |checkout| f_prune_whole(&base, checkout))
}

fn f_corrupting() -> FCheckoutAct {
    Box::new(|checkout| {
        crate::workspace_manager::fixture::write_file(
            &f_entry_of(checkout).join("index"),
            b"a corrupt index",
        );
    })
}

fn f_unstaging(and_delete_the_index: bool) -> FCheckoutAct {
    Box::new(move |checkout| {
        crate::workspace_manager::fixture::write_file(
            &checkout.join("a.txt"),
            b"an unstaged change\n",
        );
        if and_delete_the_index {
            crate::workspace_manager::fixture::remove_file(&f_entry_of(checkout).join("index"));
        }
    })
}

fn f_verify_width_three(
    tag: &str,
    tasks: &[WideTask],
    keeper: bool,
    policy: FPolicy,
) -> (Wide, Result<Progress, UpstrokeError>) {
    let mut wide = Wide::durable(tag, tasks, 3, WidePlans::default(), holding(tasks, &[]));
    if keeper {
        f_keep_the_store(&wide);
    }
    let mut hooks = wide.env.hooks();
    let mut pipelines = wide.env.pipelines();
    pipelines.input_policy = Arc::new(policy);
    let runner = Arc::clone(&wide.env.runner);
    let mut scheduler = if tasks.len() == 3 {
        Scheduler::scripted(&runner, Box::new(alpha_waits_for_gammas_integration))
    } else {
        Scheduler::first(&runner)
    };
    let result = wide.run.run_concurrently(
        &wide.env.seams(),
        &pipelines,
        &mut hooks,
        Some(&mut scheduler),
    );
    drop(scheduler);
    drop(hooks);
    (wide, result)
}

fn f_verify_width_one(
    tag: &str,
    tasks: &[WideTask],
    keeper: bool,
    policy: FPolicy,
) -> (Wide, Result<Progress, UpstrokeError>) {
    let mut wide = f_gamma_queued(
        tag,
        tasks,
        RecordingRunner::new().answering(wide_responder(tasks, &[])),
    );
    if keeper {
        f_keep_the_store(&wide);
    }
    let mut hooks = wide.env.hooks();
    let seams = crate::engine::topology::run::RunSeams {
        input_policy: &policy,
        ..wide.env.seams()
    };
    let result = f_step_to_error(&mut wide.run, &seams, &mut hooks);
    drop(hooks);
    (wide, result)
}

fn f_two_stale_tasks() -> [WideTask; 2] {
    [
        WideTask::independent("beta"),
        WideTask::independent("gamma"),
    ]
}

fn f_policy_cases(width: usize) -> Vec<(String, Result<(), String>)> {
    let what = if width == 3 {
        "f-c1-4-width-three"
    } else {
        "f-c1-4-width-one"
    };
    let mut cases = Vec::new();
    let shapes: [(&str, bool, bool, Option<&'static str>); 4] = [
        ("pruned whole, the store kept", true, true, None),
        ("pruned whole, the store gone", false, false, None),
        ("HEAD removed", true, true, Some("HEAD")),
        ("commondir removed", true, true, Some("commondir")),
    ];
    for (index, (label, alpha, keeper, name)) in shapes.into_iter().enumerate() {
        cases.push(f_bounded_case(format!("{what} {label}"), move || {
            let three = f_stale_tasks();
            let two = f_two_stale_tasks();
            let tag = format!("f-c1-4-w{width}-{index}");
            let tasks: &[WideTask] = if alpha { &three } else { &two };
            let act_for = move |base: PathBuf| -> FCheckoutAct {
                match name {
                    Some(name) => f_removing(name),
                    None => f_pruning(base),
                }
            };
            let (wide, result) = if width == 3 {
                let mut wide =
                    Wide::durable(&tag, tasks, 3, WidePlans::default(), holding(tasks, &[]));
                let policy = FPolicy::acting("merge", act_for(wide.env.fixture.base.clone()));
                if keeper {
                    f_keep_the_store(&wide);
                }
                let mut hooks = wide.env.hooks();
                let mut pipelines = wide.env.pipelines();
                pipelines.input_policy = Arc::new(policy);
                let runner = Arc::clone(&wide.env.runner);
                let mut scheduler = if alpha {
                    Scheduler::scripted(&runner, Box::new(alpha_waits_for_gammas_integration))
                } else {
                    Scheduler::first(&runner)
                };
                let result = wide.run.run_concurrently(
                    &wide.env.seams(),
                    &pipelines,
                    &mut hooks,
                    Some(&mut scheduler),
                );
                drop(scheduler);
                drop(hooks);
                (wide, result)
            } else {
                let mut wide = f_gamma_queued(
                    &tag,
                    tasks,
                    RecordingRunner::new().answering(wide_responder(tasks, &[])),
                );
                let policy = FPolicy::acting("merge", act_for(wide.env.fixture.base.clone()));
                if keeper {
                    f_keep_the_store(&wide);
                }
                let mut hooks = wide.env.hooks();
                let seams = crate::engine::topology::run::RunSeams {
                    input_policy: &policy,
                    ..wide.env.seams()
                };
                let result = f_step_to_error(&mut wide.run, &seams, &mut hooks);
                drop(hooks);
                (wide, result)
            };
            let outcome = match result {
                Err(UpstrokeError::RegistryRefused { message })
                    if message.contains("is not used")
                        && message.contains("merge")
                        && !kinds_of(&wide.env.durable_events())
                            .contains(&"merge_verification_unavailable") =>
                {
                    Ok(())
                }
                other => Err(format!(
                    "{other:?}: {:?}",
                    kinds_of(&wide.env.durable_events())
                )),
            };
            (label.to_owned(), outcome)
        }));
    }
    cases
}

fn f_report(cases: &[(String, Result<(), String>)]) {
    let failed: Vec<String> = cases
        .iter()
        .filter_map(|(label, outcome)| outcome.as_ref().err().map(|why| format!("{label}: {why}")))
        .collect();
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

#[test]
fn a_review_input_read_failing_in_a_staging_checkout_whose_registration_is_not_whole_is_refused_at_width_three()
 {
    f_report(&f_policy_cases(3));
}

#[test]
fn a_review_input_read_failing_in_a_staging_checkout_whose_registration_is_not_whole_is_refused_at_width_one()
 {
    f_report(&f_policy_cases(1));
}

fn f_unavailable_of_gamma(events: &[TopologyEvent]) -> bool {
    let gamma = f_verification_started_of_gamma(events);
    events.iter().any(|event| {
        matches!(
            &event.body,
            TopologyEventBody::MergeVerificationUnavailable { data } if gamma.contains(&data.sequence)
        )
    })
}

#[test]
fn a_review_input_git_error_in_a_whole_staging_registration_settles_an_outage_at_both_widths() {
    for width in [3, 1] {
        bounded(&format!("f-c1-4-control width {width}"), move || {
            let tasks = f_stale_tasks();
            let policy = FPolicy::acting("merge", f_corrupting());
            let tag = format!("f-c1-4-control-w{width}");
            let (wide, result) = if width == 3 {
                f_verify_width_three(&tag, &tasks, false, policy)
            } else {
                f_verify_width_one(&tag, &tasks, false, policy)
            };
            let progress = result.unwrap_or_else(|error| panic!("width {width}: {error}"));
            assert!(
                matches!(progress, Progress::Finished { .. }),
                "width {width}"
            );
            let events = wide.env.durable_events();
            assert!(
                f_unavailable_of_gamma(&events),
                "width {width}: a corrupt index in a whole registration is an outage: {:?}",
                kinds_of(&events)
            );
        });
    }
}

fn f_answer_case(width: usize, delete: bool) -> (Wide, Result<Progress, UpstrokeError>) {
    let tasks = f_stale_tasks();
    let policy = FPolicy::acting("merge", f_unstaging(delete));
    let tag = format!("f-c1-4-answer-w{width}-{delete}");
    if width == 3 {
        f_verify_width_three(&tag, &tasks, false, policy)
    } else {
        f_verify_width_one(&tag, &tasks, false, policy)
    }
}

#[test]
fn a_review_input_problem_read_through_a_deleted_staging_index_is_refused_not_hidden() {
    let mut cases = Vec::new();
    for width in [3, 1] {
        let case = format!("width {width}");
        cases.push(f_bounded_case(format!("f-c1-4-answer {case}"), move || {
            let (wide, result) = f_answer_case(width, true);
            let outcome = match result {
                Err(UpstrokeError::RegistryRefused { message })
                    if message.contains("the verification's review-input read")
                        && message.contains("index") =>
                {
                    Ok(())
                }
                other => Err(format!(
                    "{other:?}: {:?}",
                    kinds_of(&wide.env.durable_events())
                )),
            };
            (case, outcome)
        }));
    }
    f_report(&cases);
}

#[test]
fn a_review_input_problem_in_a_whole_staging_registration_is_a_review_input_failure() {
    for width in [3, 1] {
        bounded(&format!("f-c1-4-answer-control width {width}"), move || {
            let (wide, result) = f_answer_case(width, false);
            let progress = result.unwrap_or_else(|error| panic!("width {width}: {error}"));
            assert!(
                matches!(progress, Progress::Finished { .. }),
                "width {width}"
            );
            let events = wide.env.durable_events();
            assert!(
                !events.iter().any(|event| task_merged_of_gamma(&event.body)),
                "width {width}: the unstaged change is a review-input failure, and gamma is \
                 not published: {:?}",
                kinds_of(&events)
            );
        });
    }
}

fn f_attempt_run(
    tag: &str,
    width: u32,
    policy: FPolicy,
    configure: impl FnOnce(&mut Wide) -> Option<(FSite, FPhase, FSharedAct)>,
    responder: Option<crate::engine::topology::scaffold::Responder>,
) -> (Wide, Result<Progress, UpstrokeError>) {
    let tasks = f_one_task();
    let runner =
        RecordingRunner::new().answering(responder.unwrap_or_else(|| wide_responder(&tasks, &[])));
    let mut wide = Wide::started_with(tag, &tasks, width, WidePlans::default(), runner);
    let hooks_at = configure(&mut wide);
    let result = if width == 1 {
        let mut hooks = FHooks::over(&wide);
        if let Some((site, phase, act)) = hooks_at {
            hooks
                .effects
                .at_phase
                .push((site, phase, Box::new(move || act())));
        }
        let seams = crate::engine::topology::run::RunSeams {
            input_policy: &policy,
            ..wide.env.seams()
        };
        let result = f_step_to_error(&mut wide.run, &seams, &mut hooks);
        drop(hooks);
        result
    } else {
        let mut hooks = wide.env.hooks();
        let mut pipelines = wide.env.pipelines();
        pipelines.input_policy = Arc::new(policy);
        if let Some((site, phase, act)) = hooks_at {
            pipelines.hooks = f_pipeline_hooks(&wide, site, phase, act);
        }
        wide.run
            .run_concurrently(&wide.env.seams(), &pipelines, &mut hooks, None)
    };
    (wide, result)
}

struct FPipelineEffects {
    effects: crate::workspace_manager::HarnessEffects,
    at: (FSite, FPhase),
    act: FSharedAct,
}

impl crate::workspace_manager::EffectHooks for FPipelineEffects {
    fn phase(&mut self, site: FSite, phase: FPhase) -> crate::topology::effects::Injection {
        let answer = self.effects.phase(site, phase);
        if (site, phase) == self.at {
            (self.act)();
        }
        answer
    }

    fn durability_ledger(&self) -> crate::util::DurabilityLedger {
        self.effects.durability_ledger()
    }

    fn refusal_cause(&self) -> Option<String> {
        self.effects.refusal_cause()
    }

    fn registry_pause(&mut self, pause: Duration) -> Result<(), UpstrokeError> {
        self.effects.registry_pause(pause)
    }
}

struct FPipelineHooks {
    inner: crate::engine::topology::seams::HarnessTopologyHooks,
    effects: FPipelineEffects,
}

impl TopologyHooks for FPipelineHooks {
    fn effects(&mut self) -> &mut dyn crate::workspace_manager::EffectHooks {
        &mut self.effects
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
}

fn f_pipeline_hooks(
    wide: &Wide,
    site: FSite,
    phase: FPhase,
    act: FSharedAct,
) -> super::HooksFactory {
    let harness = Arc::clone(&wide.env.harness);
    Arc::new(move || {
        Box::new(FPipelineHooks {
            inner: crate::engine::topology::seams::HarnessTopologyHooks::new(Arc::clone(&harness)),
            effects: FPipelineEffects {
                effects: crate::workspace_manager::HarnessEffects::new(Arc::clone(&harness)),
                at: (site, phase),
                act: Arc::clone(&act),
            },
        }) as Box<dyn TopologyHooks + Send>
    })
}

fn f_once_in_the_task_slot(root: PathBuf, name: &'static str) -> FSharedAct {
    let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
    Arc::new(move || {
        if !done.swap(true, std::sync::atomic::Ordering::SeqCst) {
            let checkout = f_only_checkout_under(&root.join("tasks"));
            crate::workspace_manager::fixture::remove_file(&f_entry_of(&checkout).join(name));
        }
    })
}

#[test]
fn an_attempts_review_input_problem_read_through_a_deleted_index_is_refused_not_hidden() {
    let mut cases = Vec::new();
    for width in [1_u32, 3] {
        let case = format!("width {width}");
        cases.push(f_bounded_case(format!("f-c1-ap {case}"), move || {
            let policy = FPolicy::acting("tasks", f_unstaging(true));
            let (wide, result) =
                f_attempt_run(&format!("f-c1-ap-w{width}"), width, policy, |_| None, None);
            let outcome = match result {
                Err(UpstrokeError::RegistryRefused { message })
                    if message.contains("the attempt's review-input read")
                        && message.contains("index") =>
                {
                    Ok(())
                }
                other => Err(format!(
                    "{other:?}: {:?}",
                    kinds_of(&wide.env.durable_events())
                )),
            };
            (case, outcome)
        }));
    }
    f_report(&cases);
}

#[test]
fn an_attempts_review_input_problem_in_a_whole_registration_fails_the_attempt() {
    for width in [1_u32, 3] {
        bounded(&format!("f-c1-ap-control width {width}"), move || {
            let policy = FPolicy::acting("tasks", f_unstaging(false));
            let (wide, result) = f_attempt_run(
                &format!("f-c1-ap-control-w{width}"),
                width,
                policy,
                |_| None,
                None,
            );
            let progress = result.unwrap_or_else(|error| panic!("width {width}: {error}"));
            assert!(
                matches!(progress, Progress::Finished { .. }),
                "width {width}"
            );
            let events = wide.env.durable_events();
            assert!(
                count(&events, "attempt_finished") == 1
                    && count(&events, "candidate_prepared") == 0,
                "width {width}: the attempt is judged on its review input and settled without a \
                 candidate: {:?}",
                kinds_of(&events)
            );
        });
    }
}

fn f_no_change_responder() -> crate::engine::topology::scaffold::Responder {
    let tasks = f_one_task();
    let base = wide_responder(&tasks, &[]);
    Box::new(move |request: &crate::runner::RunnerRequest| {
        if matches!(
            &request.invocation,
            InvocationId::Attempt {
                role: AttemptRole::Worker,
                ..
            }
        ) {
            return Ok(crate::engine::topology::scaffold::exited(
                0,
                "alpha worked\n".to_owned(),
            ));
        }
        base(request)
    })
}

#[test]
fn an_attempts_failure_assessed_in_a_slot_whose_registration_is_not_whole_is_refused_not_spent() {
    let mut cases = Vec::new();
    for width in [1_u32, 3] {
        for (label, name, erroring) in [
            ("(a) a failed worker, gitdir removed", "gitdir", true),
            ("(b) a failed worker, index removed", "index", true),
            ("(b) a worker with no change, index removed", "index", false),
        ] {
            let case = format!("width {width}: {label}");
            cases.push(f_bounded_case(format!("f-c1-p3 {case}"), move || {
                let tag = format!("f-c1-p3-w{width}-{name}-{erroring}");
                let policy = FPolicy::acting("tasks", Box::new(|_| {}));
                let calls = Arc::clone(&policy.calls);
                let configure = move |wide: &mut Wide| {
                    let root = wide.env.fixture.manager.execution_root().to_path_buf();
                    if erroring {
                        wide.env.adapters = Arc::new(
                            crate::engine::topology::scaffold::ScaffoldAdapters::erroring(),
                        );
                    }
                    Some((
                        F_WRITE_TREE,
                        FPhase::After,
                        f_once_in_the_task_slot(root, name),
                    ))
                };
                let responder = (!erroring).then(f_no_change_responder);
                let (wide, result) = f_attempt_run(&tag, width, policy, configure, responder);
                let outcome = match result {
                    Err(UpstrokeError::RegistryRefused { message })
                        if message.contains("the attempt's assessed failure")
                            && message.contains(name)
                            && calls.load(std::sync::atomic::Ordering::SeqCst) == 0 =>
                    {
                        Ok(())
                    }
                    other => Err(format!(
                        "{other:?}, the policy called {} time(s): {:?}",
                        calls.load(std::sync::atomic::Ordering::SeqCst),
                        kinds_of(&wide.env.durable_events())
                    )),
                };
                (case, outcome)
            }));
        }
    }
    f_report(&cases);
}

#[test]
fn an_attempts_failure_assessed_in_a_whole_registration_is_spent() {
    for width in [1_u32, 3] {
        bounded(&format!("f-c1-p3-control width {width}"), move || {
            let (wide, result) = f_attempt_run(
                &format!("f-c1-p3-control-w{width}"),
                width,
                FPolicy::acting("tasks", Box::new(|_| {})),
                |wide| {
                    wide.env.adapters =
                        Arc::new(crate::engine::topology::scaffold::ScaffoldAdapters::erroring());
                    None
                },
                None,
            );
            let progress = result.unwrap_or_else(|error| panic!("width {width}: {error}"));
            assert!(
                matches!(progress, Progress::Finished { .. }),
                "width {width}"
            );
            let events = wide.env.durable_events();
            assert!(
                events.iter().any(|event| matches!(
                    &event.body,
                    TopologyEventBody::AttemptFinished { data } if data.key == TaskKey(0)
                )),
                "width {width}: the failure is judged and the attempt settled: {:?}",
                kinds_of(&events)
            );
        });
    }
}

struct FReview {
    at_call: u32,
    act: FSharedAct,
    calls: std::sync::atomic::AtomicU32,
}

impl crate::engine::topology::attempt::ReviewPasses for FReview {
    fn run(
        &self,
        cx: &crate::review::ReviewCx<'_>,
        runner: &dyn crate::runner::Runner,
        invocations: &crate::review::ReviewInvocations,
    ) -> Result<crate::review::ReviewOutcome, UpstrokeError> {
        if self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == self.at_call {
            (self.act)();
        }
        <crate::engine::attempt::LegacyReviewPasses as crate::engine::topology::attempt::ReviewPasses>::run(
            &crate::engine::attempt::LegacyReviewPasses,
            cx,
            runner,
            invocations,
        )
    }
}

#[test]
fn a_promotions_path_read_through_a_deleted_index_ends_the_step_without_a_candidate() {
    bounded("f-ans-promo", || {
        let tasks = f_one_task();
        let mut wide = Wide::started_with(
            "f-ans-promo",
            &tasks,
            1,
            WidePlans::default(),
            RecordingRunner::new().answering(wide_responder(&tasks, &[])),
        );
        let root = wide.env.fixture.manager.execution_root().to_path_buf();
        let review = FReview {
            at_call: 0,
            act: f_once_in_the_task_slot(root, "index"),
            calls: std::sync::atomic::AtomicU32::new(0),
        };
        let mut hooks = wide.env.hooks();
        let seams = crate::engine::topology::run::RunSeams {
            reviews: &review,
            ..wide.env.seams()
        };
        let result = f_step_to_error(&mut wide.run, &seams, &mut hooks);
        drop(hooks);
        f_registry_refused(result, &["changed paths", "index"], &wide);
        let events = wide.env.durable_events();
        assert_eq!(
            count(&events, "candidate_prepared"),
            0,
            "no candidate is prepared from a deleted index: {:?}",
            kinds_of(&events)
        );
    });
}

fn f_index_gate() -> FGate {
    Arc::new(|snapshot| {
        f_construct(Some("index"), snapshot);
        f_exit_of(&crate::workspace_manager::fixture::git_out(
            snapshot,
            &["ls-files", "--error-unmatch", "a.txt"],
        ))
    })
}

fn f_forbidden_gate(delete_the_index: bool) -> FGate {
    Arc::new(move |snapshot| {
        if delete_the_index {
            f_construct(Some("index"), snapshot);
        }
        let listed = crate::workspace_manager::fixture::git_out(
            snapshot,
            &["ls-files", "--", "*.forbidden"],
        );
        i32::from(!listed.stdout.is_empty() || !listed.status.success())
    })
}

fn f_blind_gate_in_a_pruned_snapshot() -> FGate {
    Arc::new(|snapshot| {
        f_construct(None, snapshot);
        0
    })
}

fn f_drive_subject(
    tag: &str,
    tasks: &[WideTask],
    subject: FSubject,
    width: u32,
    responder: crate::engine::topology::scaffold::Responder,
    plans: WidePlans,
    reviews: Option<Arc<FReviewStub>>,
) -> (Wide, Result<Progress, UpstrokeError>) {
    let legacy = crate::engine::attempt::LegacyReviewPasses;
    match (subject, width) {
        (FSubject::Attempt, 1) => {
            let mut wide = Wide::started_with(
                tag,
                tasks,
                1,
                plans,
                RecordingRunner::new().answering(responder),
            );
            let mut hooks = wide.env.hooks();
            let seams = crate::engine::topology::run::RunSeams {
                reviews: match &reviews {
                    Some(stub) => &**stub,
                    None => &legacy,
                },
                ..wide.env.seams()
            };
            let result = f_step_to_error(&mut wide.run, &seams, &mut hooks);
            drop(hooks);
            (wide, result)
        }
        (FSubject::Attempt, _) => {
            let mut wide = Wide::started_with(
                tag,
                tasks,
                width,
                plans,
                RecordingRunner::new().answering(responder),
            );
            let mut hooks = wide.env.hooks();
            let mut pipelines = wide.env.pipelines();
            if let Some(stub) = reviews {
                pipelines.reviews = stub;
            }
            let result = wide
                .run
                .run_concurrently(&wide.env.seams(), &pipelines, &mut hooks, None);
            (wide, result)
        }
        (FSubject::Verification, 1) => {
            let mut wide = Wide::durable(tag, tasks, 3, plans, holding(tasks, &[]));
            let mut first = FHooks::over(&wide);
            first.effects.fail_at = Some((F_PICK, FPhase::Before));
            let pipelines = wide.env.pipelines();
            let held = Arc::clone(&wide.env.runner);
            let mut scheduler =
                Scheduler::scripted(&held, Box::new(alpha_waits_for_gammas_integration));
            let ended = wide.run.run_concurrently(
                &wide.env.seams(),
                &pipelines,
                &mut first,
                Some(&mut scheduler),
            );
            drop(scheduler);
            drop(first);
            assert!(ended.is_err(), "the first command ends at gamma's pick");
            let (_, mut wide) = wide
                .resume(
                    "inc-2",
                    RecordingRunner::new().answering(responder),
                    crate::engine::topology::select::Ceiling::unlimited(),
                )
                .expect("the run resumes with gamma queued");
            let mut hooks = wide.env.hooks();
            let seams = crate::engine::topology::run::RunSeams {
                reviews: match &reviews {
                    Some(stub) => &**stub,
                    None => &legacy,
                },
                ..wide.env.seams()
            };
            let result = f_step_to_error(&mut wide.run, &seams, &mut hooks);
            drop(hooks);
            (wide, result)
        }
        (FSubject::Verification, _) => {
            let runner = RecordingRunner::new().answering(responder);
            runner.hold();
            let mut wide = Wide::durable(tag, tasks, 3, plans, runner);
            let mut hooks = wide.env.hooks();
            let mut pipelines = wide.env.pipelines();
            if let Some(stub) = reviews {
                pipelines.reviews = stub;
            }
            let held = Arc::clone(&wide.env.runner);
            let mut scheduler =
                Scheduler::scripted(&held, Box::new(alpha_waits_for_gammas_integration));
            let result = wide.run.run_concurrently(
                &wide.env.seams(),
                &pipelines,
                &mut hooks,
                Some(&mut scheduler),
            );
            drop(scheduler);
            drop(hooks);
            (wide, result)
        }
    }
}

fn f_refused_case(
    label: String,
    wide: &Wide,
    result: Result<Progress, UpstrokeError>,
    words: &[&str],
) -> (String, Result<(), String>) {
    let outcome = match result {
        Err(UpstrokeError::RegistryRefused { message })
            if words.iter().all(|word| message.contains(word)) =>
        {
            Ok(())
        }
        other => Err(format!(
            "{other:?}: {:?}",
            kinds_of(&wide.env.durable_events())
        )),
    };
    (label, outcome)
}

fn f_bounded_case(
    what: String,
    case: impl FnOnce() -> (String, Result<(), String>) + Send + 'static,
) -> (String, Result<(), String>) {
    let (sent, outcome) = std::sync::mpsc::channel();
    bounded(&what, move || {
        let _ = sent.send(case());
    });
    outcome
        .recv()
        .expect("a case that ended within its bound sent its outcome")
}

const F_MATRIX: [(FSubject, u32); 4] = [
    (FSubject::Attempt, 1),
    (FSubject::Attempt, 3),
    (FSubject::Verification, 1),
    (FSubject::Verification, 3),
];

#[test]
fn a_gate_verdict_read_in_a_snapshot_whose_registration_is_not_whole_is_refused() {
    let mut cases = Vec::new();
    for (subject, width) in F_MATRIX {
        for (label, gate) in [
            ("pruned whole", f_rev_parse_gate(None)),
            ("HEAD removed", f_rev_parse_gate(Some("HEAD"))),
            ("commondir removed", f_rev_parse_gate(Some("commondir"))),
            ("index removed, an index gate", f_index_gate()),
        ] {
            let case = format!("{subject:?} width {width}: {label}");
            cases.push(f_bounded_case(format!("f-c1-p2-gate {case}"), move || {
                let tasks = f_tasks_of(subject, "src/work.txt");
                let tag = format!("f-p2-gate-{subject:?}-w{width}-{}", label.len());
                let responder = f_gate_responder(&tasks, subject, gate);
                let (wide, result) = f_drive_subject(
                    &tag,
                    &tasks,
                    subject,
                    width,
                    responder,
                    WidePlans::default(),
                    None,
                );
                f_refused_case(case, &wide, result, &["the gates' verdicts"])
            }));
        }
    }
    f_report(&cases);
}

#[test]
fn a_genuinely_failing_gate_in_a_whole_snapshot_is_judged() {
    for (subject, width) in F_MATRIX {
        let case = format!("{subject:?} width {width}");
        bounded(&format!("f-c1-p2-gate-control {case}"), move || {
            let tasks = f_tasks_of(subject, "src/work.txt");
            let responder = f_gate_responder(&tasks, subject, Arc::new(|_| 1));
            let (wide, result) = f_drive_subject(
                &format!("f-p2-gate-control-{subject:?}-w{width}"),
                &tasks,
                subject,
                width,
                responder,
                WidePlans::default(),
                None,
            );
            let progress =
                result.unwrap_or_else(|error| panic!("{subject:?} width {width}: {error}"));
            assert!(matches!(progress, Progress::Finished { .. }));
            let events = wide.env.durable_events();
            match subject {
                FSubject::Attempt => assert!(
                    count(&events, "attempt_started") >= 2,
                    "width {width}: the failing gate spends the attempt: {:?}",
                    kinds_of(&events)
                ),
                FSubject::Verification => assert!(
                    events
                        .iter()
                        .any(|event| merge_rejected_of_gamma(&event.body)),
                    "width {width}: the failing gate rejects gamma: {:?}",
                    kinds_of(&events)
                ),
            }
        });
    }
}

#[test]
fn a_gate_that_passes_through_a_deleted_index_is_refused_not_published() {
    let mut cases = Vec::new();
    for (subject, width) in F_MATRIX {
        let case = format!("{subject:?} width {width}");
        cases.push(f_bounded_case(format!("f-c1-p2-pass {case}"), move || {
            let tasks = f_tasks_of(subject, "x.forbidden");
            let responder = f_gate_responder(&tasks, subject, f_forbidden_gate(true));
            let (wide, result) = f_drive_subject(
                &format!("f-p2-pass-{subject:?}-w{width}"),
                &tasks,
                subject,
                width,
                responder,
                WidePlans::default(),
                None,
            );
            f_refused_case(case, &wide, result, &["the gates' verdicts", "index"])
        }));
    }
    f_report(&cases);
}

#[test]
fn a_gate_reading_a_whole_index_fails_on_the_forbidden_file() {
    for (subject, width) in F_MATRIX {
        let case = format!("{subject:?} width {width}");
        bounded(&format!("f-c1-p2-pass-control {case}"), move || {
            let tasks = f_tasks_of(subject, "x.forbidden");
            let responder = f_gate_responder(&tasks, subject, f_forbidden_gate(false));
            let (wide, result) = f_drive_subject(
                &format!("f-p2-pass-control-{subject:?}-w{width}"),
                &tasks,
                subject,
                width,
                responder,
                WidePlans::default(),
                None,
            );
            let progress =
                result.unwrap_or_else(|error| panic!("{subject:?} width {width}: {error}"));
            assert!(matches!(progress, Progress::Finished { .. }));
            let events = wide.env.durable_events();
            match subject {
                FSubject::Attempt => assert!(
                    count(&events, "attempt_started") >= 2,
                    "width {width}: the gate fails on the tracked file: {:?}",
                    kinds_of(&events)
                ),
                FSubject::Verification => assert!(
                    events
                        .iter()
                        .any(|event| merge_rejected_of_gamma(&event.body)),
                    "width {width}: the gate fails on the tracked file: {:?}",
                    kinds_of(&events)
                ),
            }
        });
    }
}

#[test]
fn a_passing_gate_that_reads_no_git_state_in_a_pruned_snapshot_is_refused() {
    let mut cases = Vec::new();
    for (subject, width) in F_MATRIX {
        let case = format!("{subject:?} width {width}");
        cases.push(f_bounded_case(
            format!("f-c1-p2-pass-liveness {case}"),
            move || {
                let tasks = f_tasks_of(subject, "src/work.txt");
                let responder =
                    f_gate_responder(&tasks, subject, f_blind_gate_in_a_pruned_snapshot());
                let (wide, result) = f_drive_subject(
                    &format!("f-p2-pass-liveness-{subject:?}-w{width}"),
                    &tasks,
                    subject,
                    width,
                    responder,
                    WidePlans::default(),
                    None,
                );
                f_refused_case(case, &wide, result, &["the gates' verdicts"])
            },
        ));
    }
    f_report(&cases);
}

fn f_gate_of(subject: FSubject, invocation: &InvocationId) -> bool {
    matches!(
        (invocation, subject),
        (
            InvocationId::Attempt {
                role: AttemptRole::Gate(_),
                ..
            },
            FSubject::Attempt,
        ) | (
            InvocationId::Sequence {
                role: crate::runner::invocation::SequenceRole::Gate(_),
                ..
            },
            FSubject::Verification,
        )
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FLaunch {
    HeadRemoved,
    PrunedWhole,
    Intact,
    CreateFailing,
    Lost,
    Cancelled,
    Unresolved,
}

#[derive(Debug, Clone)]
struct FLaunched {
    failed: Option<(crate::error::ProcessFate, bool)>,
    message: String,
    head: PathBuf,
    head_after: bool,
}

type FLaunches = Arc<std::sync::Mutex<Vec<FLaunched>>>;

fn f_launch(
    request: &crate::runner::RunnerRequest,
    launch: FLaunch,
) -> Result<crate::agent::ProcessOutput, crate::runner::RunnerError> {
    match launch {
        FLaunch::HeadRemoved | FLaunch::Lost | FLaunch::Cancelled | FLaunch::Unresolved => {
            crate::workspace_manager::fixture::remove_file(
                &f_entry_of(&request.workspace).join("HEAD"),
            );
        }
        FLaunch::PrunedWhole => f_prune_own_entry(&request.workspace),
        FLaunch::Intact | FLaunch::CreateFailing => {}
    }
    let stub = |what: &str| UpstrokeError::Refused {
        message: format!("the stub gate's run {what}"),
    };
    match launch {
        FLaunch::Lost => {
            return Err(crate::runner::RunnerError::gone(
                &request.invocation,
                stub("lost its process after it started"),
            ));
        }
        FLaunch::Cancelled => {
            return Err(crate::runner::RunnerError::cancelled(
                &request.invocation,
                crate::error::ProcessFate::NeverStarted,
            ));
        }
        FLaunch::Unresolved => {
            return Err(crate::runner::RunnerError::unresolved(
                &request.invocation,
                stub("could not establish that its process ended"),
            ));
        }
        FLaunch::HeadRemoved | FLaunch::PrunedWhole | FLaunch::Intact | FLaunch::CreateFailing => {}
    }
    let context = crate::workspace_manager::fixture::Fixture::new("f-container-gate");
    let runtime = crate::engine::topology::scaffold::container_host()
        .starting(crate::engine::topology::scaffold::exiting());
    if launch == FLaunch::CreateFailing {
        runtime.set_failing(crate::runner::container::runtime::RuntimeOp::Create);
    }
    let runner = crate::engine::topology::scaffold::container_runner(
        crate::runner::container::exec::RunIdentity {
            private_root: context.private.clone(),
            run_id: crate::workspace_manager::fixture::RUN_ID.to_owned(),
            run_dir: context.root.join("container-run"),
            incarnation: "f_container_gate".to_owned(),
            repo_key: "f_container_gate".to_owned(),
        },
        &context.base,
        Box::new(runtime),
        Duration::from_millis(1),
    )
    .with_view(Box::new(crate::runner::container::view::RoleGitView::new(
        crate::runner::container::runtime::ContainerTrace::off(),
    )));
    runner.run_blocking(request)
}

fn f_launching_gate_responder(
    tasks: &[WideTask],
    subject: FSubject,
    launch: FLaunch,
    launched: FLaunches,
) -> crate::engine::topology::scaffold::Responder {
    let base = wide_responder(tasks, &[]);
    Box::new(move |request: &crate::runner::RunnerRequest| {
        if !f_gate_of(subject, &request.invocation) {
            return base(request);
        }
        let head = f_entry_of(&request.workspace).join("HEAD");
        let result = f_launch(request, launch);
        launched
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(FLaunched {
                failed: result
                    .as_ref()
                    .err()
                    .map(|error| (error.fate, error.is_cancelled())),
                message: result
                    .as_ref()
                    .err()
                    .map(ToString::to_string)
                    .unwrap_or_default(),
                head_after: head.exists(),
                head,
            });
        result
    })
}

fn f_first_launch(launched: &FLaunches) -> Result<FLaunched, String> {
    launched
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .first()
        .cloned()
        .ok_or_else(|| "no gate of the subject was launched".to_owned())
}

fn f_names_path(message: &str, path: &std::path::Path) -> bool {
    let spelled = |text: &str| text.replace('\\', "/");
    spelled(message).contains(&spelled(&path.display().to_string()))
}

fn f_launch_witnessed(launched: &FLaunches, launch: FLaunch) -> Result<(), String> {
    let first = f_first_launch(launched)?;
    let fate = match launch {
        FLaunch::Lost => crate::error::ProcessFate::Gone,
        _ => crate::error::ProcessFate::NeverStarted,
    };
    let names_head = launch == FLaunch::Lost || f_names_path(&first.message, &first.head);
    if first.failed == Some((fate, false)) && names_head && !first.head_after {
        Ok(())
    } else {
        Err(format!(
            "the launch was not the failure the construction makes ({fate:?}, HEAD named \
             and still absent): {first:?}"
        ))
    }
}

const F_WINGUEST_LAUNCHES: [(&str, FLaunch, &str, &str); 8] = [
    (
        "Attempt width 1",
        FLaunch::HeadRemoved,
        r"the Runner could not complete `k0.g0.a1.gate0.o0` (no process of it was started): failed to read C:\Users\Administrator\AppData\Local\Temp\upstroke-f-p2-launch-Attempt-w1-HeadRemoved-WT5SPRCJHR\repo\.git\worktrees\k0-g0-a1-gates_WG9T4H5MXCSP\HEAD: The system cannot find the file specified. (os error 2)",
        r"C:/Users/Administrator/AppData/Local/Temp/upstroke-f-p2-launch-Attempt-w1-HeadRemoved-WT5SPRCJHR/repo/.git/worktrees/k0-g0-a1-gates_WG9T4H5MXCSP\HEAD",
    ),
    (
        "Attempt width 1",
        FLaunch::PrunedWhole,
        r"the Runner could not complete `k0.g0.a1.gate0.o0` (no process of it was started): failed to read C:\Users\Administrator\AppData\Local\Temp\upstroke-f-p2-launch-Attempt-w1-PrunedWhole-7JXKYQN9EN\repo\.git\worktrees\k0-g0-a1-gates_WG9T4H5MXCSP\HEAD: The system cannot find the path specified. (os error 3)",
        r"C:/Users/Administrator/AppData/Local/Temp/upstroke-f-p2-launch-Attempt-w1-PrunedWhole-7JXKYQN9EN/repo/.git/worktrees/k0-g0-a1-gates_WG9T4H5MXCSP\HEAD",
    ),
    (
        "Attempt width 3",
        FLaunch::HeadRemoved,
        r"the Runner could not complete `k0.g0.a1.gate0.o0` (no process of it was started): failed to read C:\Users\Administrator\AppData\Local\Temp\upstroke-f-p2-launch-Attempt-w3-HeadRemoved-QTTBDR2DRH\repo\.git\worktrees\k0-g0-a1-gates_WG9T4H5MXCSP\HEAD: The system cannot find the file specified. (os error 2)",
        r"C:/Users/Administrator/AppData/Local/Temp/upstroke-f-p2-launch-Attempt-w3-HeadRemoved-QTTBDR2DRH/repo/.git/worktrees/k0-g0-a1-gates_WG9T4H5MXCSP\HEAD",
    ),
    (
        "Attempt width 3",
        FLaunch::PrunedWhole,
        r"the Runner could not complete `k0.g0.a1.gate0.o0` (no process of it was started): failed to read C:\Users\Administrator\AppData\Local\Temp\upstroke-f-p2-launch-Attempt-w3-PrunedWhole-ENJM7WFVHB\repo\.git\worktrees\k0-g0-a1-gates_WG9T4H5MXCSP\HEAD: The system cannot find the path specified. (os error 3)",
        r"C:/Users/Administrator/AppData/Local/Temp/upstroke-f-p2-launch-Attempt-w3-PrunedWhole-ENJM7WFVHB/repo/.git/worktrees/k0-g0-a1-gates_WG9T4H5MXCSP\HEAD",
    ),
    (
        "Verification width 1",
        FLaunch::HeadRemoved,
        r"the Runner could not complete `s1.gate0.o0` (no process of it was started): failed to read C:\Users\Administrator\AppData\Local\Temp\upstroke-f-p2-launch-Verification-w1-HeadRemoved-X183YXRX9H\repo\.git\worktrees\s1-integration_M8TPQSPRW3HB\HEAD: The system cannot find the file specified. (os error 2)",
        r"C:/Users/Administrator/AppData/Local/Temp/upstroke-f-p2-launch-Verification-w1-HeadRemoved-X183YXRX9H/repo/.git/worktrees/s1-integration_M8TPQSPRW3HB\HEAD",
    ),
    (
        "Verification width 1",
        FLaunch::PrunedWhole,
        r"the Runner could not complete `s1.gate0.o0` (no process of it was started): failed to read C:\Users\Administrator\AppData\Local\Temp\upstroke-f-p2-launch-Verification-w1-PrunedWhole-XJMT3Z76HF\repo\.git\worktrees\s1-integration_M8TPQSPRW3HB\HEAD: The system cannot find the path specified. (os error 3)",
        r"C:/Users/Administrator/AppData/Local/Temp/upstroke-f-p2-launch-Verification-w1-PrunedWhole-XJMT3Z76HF/repo/.git/worktrees/s1-integration_M8TPQSPRW3HB\HEAD",
    ),
    (
        "Verification width 3",
        FLaunch::HeadRemoved,
        r"the Runner could not complete `s1.gate0.o0` (no process of it was started): failed to read C:\Users\Administrator\AppData\Local\Temp\upstroke-f-p2-launch-Verification-w3-HeadRemoved-CEVDNZ555A\repo\.git\worktrees\s1-integration_WG9T4H5MXCSP\HEAD: The system cannot find the file specified. (os error 2)",
        r"C:/Users/Administrator/AppData/Local/Temp/upstroke-f-p2-launch-Verification-w3-HeadRemoved-CEVDNZ555A/repo/.git/worktrees/s1-integration_WG9T4H5MXCSP\HEAD",
    ),
    (
        "Verification width 3",
        FLaunch::PrunedWhole,
        r"the Runner could not complete `s1.gate0.o0` (no process of it was started): failed to read C:\Users\Administrator\AppData\Local\Temp\upstroke-f-p2-launch-Verification-w3-PrunedWhole-7YF46G19N6\repo\.git\worktrees\s1-integration_WG9T4H5MXCSP\HEAD: The system cannot find the path specified. (os error 3)",
        r"C:/Users/Administrator/AppData/Local/Temp/upstroke-f-p2-launch-Verification-w3-PrunedWhole-7YF46G19N6/repo/.git/worktrees/s1-integration_WG9T4H5MXCSP\HEAD",
    ),
];

const F_LINUX_LAUNCHES: [(&str, FLaunch, &str, &str); 2] = [
    (
        "Attempt width 1",
        FLaunch::HeadRemoved,
        "the Runner could not complete `k0.g0.a1.gate0.o0` (no process of it was started): failed to read /tmp/upstroke-f-p2-launch-Attempt-w1-HeadRemoved-378Z7T187T/repo/.git/worktrees/k0-g0-a1-gates_WG9T4H5MXCSP/HEAD: No such file or directory (os error 2)",
        "/tmp/upstroke-f-p2-launch-Attempt-w1-HeadRemoved-378Z7T187T/repo/.git/worktrees/k0-g0-a1-gates_WG9T4H5MXCSP/HEAD",
    ),
    (
        "Attempt width 1",
        FLaunch::PrunedWhole,
        "the Runner could not complete `k0.g0.a1.gate0.o0` (no process of it was started): failed to read /tmp/upstroke-f-p2-launch-Attempt-w1-PrunedWhole-7M7TD3C7JZ/repo/.git/worktrees/k0-g0-a1-gates_WG9T4H5MXCSP/HEAD: No such file or directory (os error 2)",
        "/tmp/upstroke-f-p2-launch-Attempt-w1-PrunedWhole-7M7TD3C7JZ/repo/.git/worktrees/k0-g0-a1-gates_WG9T4H5MXCSP/HEAD",
    ),
];

const F_LINUX_LOST_LAUNCH: (&str, &str) = (
    "the Runner could not complete `k0.g0.a1.gate0.o0` (its process is gone): the stub gate's run lost its process after it started",
    "/tmp/upstroke-f-p2-launch-Attempt-w1-Lost-TGWCYTJX30/repo/.git/worktrees/k0-g0-a1-gates_WG9T4H5MXCSP/HEAD",
);

fn f_premise_of(
    launch: FLaunch,
    failed: Option<(crate::error::ProcessFate, bool)>,
    message: &str,
    head: &str,
    head_after: bool,
) -> Result<(), String> {
    let launched = FLaunches::default();
    launched
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .push(FLaunched {
            failed,
            message: message.to_owned(),
            head: PathBuf::from(head),
            head_after,
        });
    f_launch_witnessed(&launched, launch)
}

#[test]
fn the_launch_premise_names_the_deleted_head_in_either_separator_spelling_and_nothing_else() {
    let never = Some((crate::error::ProcessFate::NeverStarted, false));
    let gone = Some((crate::error::ProcessFate::Gone, false));
    let mut cases = Vec::new();
    for (spelling, launches, raw) in [
        ("winguest", F_WINGUEST_LAUNCHES.as_slice(), false),
        ("linux", F_LINUX_LAUNCHES.as_slice(), true),
    ] {
        for &(cell, launch, message, head) in launches {
            cases.push((
                format!("{spelling} {cell}: {launch:?}, as printed"),
                match f_premise_of(launch, never, message, head, false) {
                    Ok(()) if message.contains(head) == raw => Ok(()),
                    other => Err(format!(
                        "{other:?}; the raw comparison finds the head: {}",
                        message.contains(head)
                    )),
                },
            ));
        }
    }
    let [winguest, winguest_elsewhere, ..] = F_WINGUEST_LAUNCHES;
    let [linux, linux_elsewhere] = F_LINUX_LAUNCHES;
    for (spelling, separator, (cell, launch, message, head), (_, _, elsewhere, _)) in [
        ("winguest", '\\', winguest, winguest_elsewhere),
        ("linux", '/', linux, linux_elsewhere),
    ] {
        let swapped = |from: &str, to: &str| {
            let text = message.replacen(from, to, 1);
            assert_ne!(text, message, "{spelling}: {from:?} is in the message");
            text
        };
        let other_entry = swapped("k0-g0-a1-gates", "k1-g0-a1-gates");
        let gitdir = swapped(
            &format!("{separator}HEAD: "),
            &format!("{separator}gitdir: "),
        );
        let directory = swapped(&format!("{separator}HEAD: "), ": ");
        let cut = message
            .split_once("failed to read ")
            .map(|(before, _)| before.to_owned())
            .expect("the message reads a path");
        for (what, judged) in [
            (
                "another snapshot's HEAD",
                f_premise_of(launch, never, elsewhere, head, false),
            ),
            (
                "another entry's HEAD in the same store",
                f_premise_of(launch, never, &other_entry, head, false),
            ),
            (
                "the entry's gitdir instead of HEAD",
                f_premise_of(launch, never, &gitdir, head, false),
            ),
            (
                "the entry directory alone",
                f_premise_of(launch, never, &directory, head, false),
            ),
            (
                "no path: the error cut before it",
                f_premise_of(launch, never, &cut, head, false),
            ),
            (
                "no path: no error text",
                f_premise_of(launch, never, "", head, false),
            ),
            (
                "HEAD there after the launch",
                f_premise_of(launch, never, message, head, true),
            ),
            (
                "a cancellation",
                f_premise_of(
                    launch,
                    Some((crate::error::ProcessFate::NeverStarted, true)),
                    message,
                    head,
                    false,
                ),
            ),
            (
                "no failure",
                f_premise_of(launch, None, message, head, false),
            ),
            (
                "the Lost fate under the container's construction",
                f_premise_of(launch, gone, message, head, false),
            ),
            (
                "the container's fate under the Lost construction",
                f_premise_of(FLaunch::Lost, never, message, head, false),
            ),
        ] {
            cases.push((
                format!("{spelling} {cell}: {launch:?}, refused: {what}"),
                match judged {
                    Err(_) => Ok(()),
                    Ok(()) => Err("accepted".to_owned()),
                },
            ));
        }
    }
    let (lost_message, lost_head) = F_LINUX_LOST_LAUNCH;
    cases.push((
        "linux Attempt width 1: Lost, kept apart: its stub error names no path".to_owned(),
        f_premise_of(FLaunch::Lost, gone, lost_message, lost_head, false),
    ));
    f_report(&cases);
}

#[test]
fn a_gate_run_failing_in_a_snapshot_whose_registration_is_not_whole_is_refused() {
    let mut cases = Vec::new();
    for (subject, width) in F_MATRIX {
        for launch in [FLaunch::HeadRemoved, FLaunch::PrunedWhole, FLaunch::Lost] {
            let label = format!("{subject:?} width {width}: {launch:?}");
            cases.push(f_bounded_case(
                format!("f-c1-p2-launch {label}"),
                move || {
                    let tasks = f_tasks_of(subject, "src/work.txt");
                    let launched = FLaunches::default();
                    let responder =
                        f_launching_gate_responder(&tasks, subject, launch, Arc::clone(&launched));
                    let (wide, result) = f_drive_subject(
                        &format!("f-p2-launch-{subject:?}-w{width}-{launch:?}"),
                        &tasks,
                        subject,
                        width,
                        responder,
                        WidePlans::default(),
                        None,
                    );
                    match f_launch_witnessed(&launched, launch) {
                        Ok(()) => {
                            f_refused_case(label, &wide, result, &["'s run, which failed", "HEAD"])
                        }
                        Err(why) => (label, Err(why)),
                    }
                },
            ));
        }
    }
    f_report(&cases);
}

#[test]
fn a_container_gate_launched_in_a_whole_snapshot_is_judged() {
    for (subject, width) in F_MATRIX {
        let case = format!("{subject:?} width {width}");
        bounded(&format!("f-c1-p2-launch-control {case}"), move || {
            let tasks = f_tasks_of(subject, "src/work.txt");
            let launched = FLaunches::default();
            let responder =
                f_launching_gate_responder(&tasks, subject, FLaunch::Intact, Arc::clone(&launched));
            let (wide, result) = f_drive_subject(
                &format!("f-p2-launch-control-{subject:?}-w{width}"),
                &tasks,
                subject,
                width,
                responder,
                WidePlans::default(),
                None,
            );
            let progress =
                result.unwrap_or_else(|error| panic!("{subject:?} width {width}: {error}"));
            assert_eq!(outcome_of(&progress), RunOutcome::Complete);
            let launched = launched
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone();
            assert!(
                !launched.is_empty() && launched.iter().all(|one| one.failed.is_none()),
                "{subject:?} width {width}: the real Git-view reader materialized every \
                 gate's view: {launched:?}"
            );
            let events = wide.env.durable_events();
            assert_eq!(
                count(&events, "merge_verification_unavailable"),
                0,
                "{subject:?} width {width}: no outage: {:?}",
                kinds_of(&events)
            );
        });
    }
}

#[test]
fn a_gate_launch_failing_in_a_whole_snapshot_is_the_outage_it_was() {
    for (subject, width) in F_MATRIX {
        let case = format!("{subject:?} width {width}");
        bounded(&format!("f-c1-p2-launch-outage {case}"), move || {
            let tasks = f_tasks_of(subject, "src/work.txt");
            let launched = FLaunches::default();
            let responder = f_launching_gate_responder(
                &tasks,
                subject,
                FLaunch::CreateFailing,
                Arc::clone(&launched),
            );
            let (wide, result) = f_drive_subject(
                &format!("f-p2-launch-outage-{subject:?}-w{width}"),
                &tasks,
                subject,
                width,
                responder,
                WidePlans::default(),
                None,
            );
            let first = f_first_launch(&launched)
                .unwrap_or_else(|why| panic!("{subject:?} width {width}: {why}"));
            assert!(
                first.failed == Some((crate::error::ProcessFate::NeverStarted, false))
                    && first.head_after,
                "{subject:?} width {width}: the create fails in a whole snapshot: {first:?}"
            );
            let events = wide.env.durable_events();
            match subject {
                FSubject::Attempt => assert!(
                    matches!(
                        result,
                        Err(UpstrokeError::Runner {
                            fate: crate::error::ProcessFate::NeverStarted,
                            ..
                        })
                    ),
                    "width {width}: the Runner's error ends the command as it did: {result:?}"
                ),
                FSubject::Verification => {
                    let progress = result.unwrap_or_else(|error| panic!("width {width}: {error}"));
                    assert!(matches!(progress, Progress::Finished { .. }));
                    assert!(
                        count(&events, "merge_verification_unavailable") >= 1,
                        "width {width}: the failed launch settles an outage: {:?}",
                        kinds_of(&events)
                    );
                }
            }
        });
    }
}

#[test]
fn a_cancelled_or_unresolved_gate_run_ends_the_command_as_it_did_whatever_the_registration() {
    let mut cases = Vec::new();
    for (subject, width) in F_MATRIX {
        for launch in [FLaunch::Cancelled, FLaunch::Unresolved] {
            let case = format!("{subject:?} width {width}: {launch:?}");
            cases.push(f_bounded_case(
                format!("f-c1-p2-launch-fates {case}"),
                move || {
                    let tasks = f_tasks_of(subject, "src/work.txt");
                    let launched = FLaunches::default();
                    let responder =
                        f_launching_gate_responder(&tasks, subject, launch, Arc::clone(&launched));
                    let (wide, result) = f_drive_subject(
                        &format!("f-p2-launch-fates-{subject:?}-w{width}-{launch:?}"),
                        &tasks,
                        subject,
                        width,
                        responder,
                        WidePlans::default(),
                        None,
                    );
                    let as_it_did = match (launch, &result) {
                        (FLaunch::Cancelled, Err(UpstrokeError::Runner { source, .. })) => {
                            source.to_string().contains("cancelled")
                        }
                        (
                            FLaunch::Unresolved,
                            Err(UpstrokeError::Runner {
                                fate: crate::error::ProcessFate::Unresolved,
                                ..
                            }),
                        ) => width == 1,
                        (FLaunch::Unresolved, Err(UpstrokeError::Refused { message })) => {
                            width != 1 && message.contains("ended with its process unresolved")
                        }
                        _ => false,
                    };
                    let witnessed = f_first_launch(&launched)
                        .map(|first| first.failed.is_some() && !first.head_after)
                        .unwrap_or(false);
                    (
                        case,
                        if as_it_did && witnessed {
                            Ok(())
                        } else {
                            Err(format!(
                                "{result:?}; the launch removed HEAD and failed: {witnessed}; {:?}",
                                kinds_of(&wide.env.durable_events())
                            ))
                        },
                    )
                },
            ));
        }
    }
    f_report(&cases);
}

#[test]
fn a_review_verdict_read_in_a_snapshot_whose_registration_is_not_whole_is_refused() {
    let mut cases = Vec::new();
    for (subject, width) in F_MATRIX {
        for (label, at_pass, answer) in [
            ("pass 0 unavailable", 0, FAnswer::Unavailable),
            (
                "pass 1 unavailable after pass 0 passed",
                1,
                FAnswer::Unavailable,
            ),
            ("pass 0 passing", 0, FAnswer::Pass),
        ] {
            let case = format!("{subject:?} width {width}: {label}");
            cases.push(f_bounded_case(
                format!("f-c1-p2-review {case}"),
                move || {
                    let tasks = f_tasks_of(subject, "src/work.txt");
                    let stub = Arc::new(FReviewStub {
                        subject,
                        at_pass,
                        prune: true,
                        answer,
                    });
                    let (wide, result) = f_drive_subject(
                        &format!("f-p2-review-{subject:?}-w{width}-{at_pass}-{answer:?}"),
                        &tasks,
                        subject,
                        width,
                        wide_responder(&tasks, &[]),
                        f_two_reviewers(),
                        Some(stub),
                    );
                    f_refused_case(
                        case,
                        &wide,
                        result,
                        &[&format!("the verdict of review pass {at_pass}")],
                    )
                },
            ));
        }
    }
    f_report(&cases);
}

#[test]
fn a_review_verdict_read_in_a_whole_snapshot_is_judged() {
    for (subject, width) in F_MATRIX {
        let case = format!("{subject:?} width {width}");
        bounded(&format!("f-c1-p2-review-control {case}"), move || {
            let tasks = f_tasks_of(subject, "src/work.txt");
            let stub = Arc::new(FReviewStub {
                subject,
                at_pass: 0,
                prune: false,
                answer: FAnswer::Unavailable,
            });
            let (wide, result) = f_drive_subject(
                &format!("f-p2-review-control-{subject:?}-w{width}"),
                &tasks,
                subject,
                width,
                wide_responder(&tasks, &[]),
                f_two_reviewers(),
                Some(stub),
            );
            let progress =
                result.unwrap_or_else(|error| panic!("{subject:?} width {width}: {error}"));
            assert!(matches!(progress, Progress::Finished { .. }));
            let events = wide.env.durable_events();
            match subject {
                FSubject::Attempt => assert!(
                    count(&events, "attempt_finished") >= 1,
                    "width {width}: the unavailable review is judged: {:?}",
                    kinds_of(&events)
                ),
                FSubject::Verification => assert!(
                    f_unavailable_of_gamma(&events),
                    "width {width}: the unavailable review settles an outage: {:?}",
                    kinds_of(&events)
                ),
            }
        });
    }
}

#[test]
fn a_review_whose_process_count_disagrees_keeps_that_refusal_when_its_snapshot_is_not_whole() {
    bounded("f-c1-p2-order", || {
        let tasks = f_tasks_of(FSubject::Attempt, "src/work.txt");
        let stub = Arc::new(FReviewStub {
            subject: FSubject::Attempt,
            at_pass: 0,
            prune: true,
            answer: FAnswer::MiscountedPass,
        });
        let (wide, result) = f_drive_subject(
            "f-p2-order",
            &tasks,
            FSubject::Attempt,
            1,
            wide_responder(&tasks, &[]),
            WidePlans::default(),
            Some(stub),
        );
        match result {
            Err(UpstrokeError::Refused { message }) => {
                assert!(message.contains("process(es)"), "{message}");
            }
            other => panic!(
                "the process-count refusal, which precedes placement 2: {other:?}: {:?}",
                kinds_of(&wide.env.durable_events())
            ),
        }
    });
}

#[test]
fn a_review_input_read_over_a_lost_shared_index_settles_an_outage() {
    bounded("f-residual-i", || {
        let tasks = f_stale_tasks();
        let policy = FPolicy::acting(
            "merge",
            Box::new(|checkout| {
                crate::workspace_manager::fixture::git(
                    checkout,
                    &["update-index", "--split-index"],
                );
                let entry = f_entry_of(checkout);
                let shared: Vec<PathBuf> = std::fs::read_dir(&entry)
                    .expect("the entry")
                    .map(|found| found.expect("an entry").path())
                    .filter(|path| {
                        path.file_name()
                            .and_then(std::ffi::OsStr::to_str)
                            .is_some_and(|name| name.starts_with("sharedindex."))
                    })
                    .collect();
                assert!(!shared.is_empty(), "the split index wrote its shared file");
                for path in shared {
                    crate::workspace_manager::fixture::remove_file(&path);
                }
            }),
        );
        let (wide, result) = f_verify_width_three("f-residual-i", &tasks, false, policy);
        let progress = result.expect("R-OUTSIDE: the check reads whole and the outage settles");
        assert!(matches!(progress, Progress::Finished { .. }));
        assert!(
            f_unavailable_of_gamma(&wide.env.durable_events()),
            "{:?}",
            kinds_of(&wide.env.durable_events())
        );
    });
}

#[test]
fn a_gate_index_written_again_before_the_check_reads_whole_and_is_judged() {
    bounded("f-residual-ii", || {
        let tasks = f_tasks_of(FSubject::Verification, "src/work.txt");
        let gate: FGate = Arc::new(|snapshot| {
            f_construct(Some("index"), snapshot);
            crate::workspace_manager::fixture::git(snapshot, &["read-tree", "HEAD"]);
            1
        });
        let responder = f_gate_responder(&tasks, FSubject::Verification, gate);
        let (wide, result) = f_drive_subject(
            "f-residual-ii",
            &tasks,
            FSubject::Verification,
            3,
            responder,
            WidePlans::default(),
            None,
        );
        let progress = result.expect("R-REWRITE: the rewritten index reads whole");
        assert!(matches!(progress, Progress::Finished { .. }));
        assert!(
            wide.env
                .durable_events()
                .iter()
                .any(|event| merge_rejected_of_gamma(&event.body)),
            "{:?}",
            kinds_of(&wide.env.durable_events())
        );
    });
}

fn f_retained_of_alpha(body: &TopologyEventBody) -> bool {
    matches!(
        body,
        TopologyEventBody::AttemptFinished { data }
            if data.key == TaskKey(0)
                && matches!(data.settlement, crate::topology::events::AttemptSettlement::Retained { .. })
    )
}

fn f_retained_retry(
    tag: &str,
    width: u32,
    act: FCheckoutAct,
) -> (Wide, Result<Progress, UpstrokeError>, FKept) {
    let tasks = f_one_task();
    let mut wide = Wide::started_with(
        tag,
        &tasks,
        width,
        WidePlans::default(),
        RecordingRunner::new().answering(wide_responder(&tasks, &[(0, 1)])),
    );
    f_keep_the_store(&wide);
    let root = wide.env.fixture.manager.execution_root().to_path_buf();
    let kept = Arc::new(std::sync::Mutex::new(None));
    let mut hooks = FHooks::over(&wide);
    {
        let kept = Arc::clone(&kept);
        hooks.on_fold.push((
            f_retained_of_alpha,
            Box::new(move || {
                let checkout = f_only_checkout_under(&root.join("tasks"));
                act(&checkout);
                *kept
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(f_files(&checkout));
            }),
        ));
    }
    let result = if width == 1 {
        let seams = wide.env.seams();
        f_step_to_error(&mut wide.run, &seams, &mut hooks)
    } else {
        let pipelines = wide.env.pipelines();
        wide.run
            .run_concurrently(&wide.env.seams(), &pipelines, &mut hooks, None)
    };
    drop(hooks);
    (wide, result, kept)
}

#[test]
fn a_retained_retry_over_a_pruned_populated_slot_refuses_and_keeps_the_generation_retained() {
    let mut cases = Vec::new();
    for width in [1_u32, 3] {
        let case = format!("width {width}");
        cases.push(f_bounded_case(format!("f-c2-retained {case}"), move || {
            let (wide, result, kept) = f_retained_retry(
                &format!("f-c2-retained-w{width}"),
                width,
                Box::new(f_prune_own_entry),
            );
            let events = wide.env.durable_events();
            let class = wide
                .run
                .fold()
                .task(TaskKey(0))
                .and_then(|task| task.generations.first())
                .map(|generation| generation.class.clone());
            let root = wide.env.fixture.manager.execution_root().to_path_buf();
            let before = kept
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone()
                .expect("the retained fold acted");
            let slot_kept = || {
                std::fs::read_dir(root.join("tasks"))
                    .is_ok_and(|mut entries| entries.next().is_some())
                    && f_files(&f_only_checkout_under(&root.join("tasks"))) == before
            };
            let outcome = match result {
                Err(UpstrokeError::RegistryRefused { message })
                    if message.contains("the retry of retained generation")
                        && message.contains("kept for the operator")
                        && kinds_of(&events).last() == Some(&"attempt_finished")
                        && wide.run.entitlements_held() == 0
                        && matches!(
                            class,
                            Some(crate::topology::fold::GenerationClass::RetainedIdle { .. })
                        )
                        && slot_kept() =>
                {
                    Ok(())
                }
                other => Err(format!(
                    "{other:?}, entitlements held {}, class {class:?}: {:?}",
                    wide.run.entitlements_held(),
                    kinds_of(&events)
                )),
            };
            (case, outcome)
        }));
    }
    f_report(&cases);
}

fn f_closed_worktree_missing_of_alpha(events: &[TopologyEvent]) -> bool {
    events.iter().any(|event| {
        matches!(
            &event.body,
            TopologyEventBody::GenerationClosed { data }
                if data.key == TaskKey(0)
                    && data.reason == crate::topology::events::GenerationCloseReason::WorktreeMissing
        )
    })
}

#[test]
fn a_retained_retry_over_a_whole_slot_that_no_longer_holds_its_tree_closes_and_scrubs() {
    for width in [1_u32, 3] {
        bounded(&format!("f-c2-retained-control width {width}"), move || {
            let (wide, result, _) = f_retained_retry(
                &format!("f-c2-retained-control-w{width}"),
                width,
                Box::new(|checkout| {
                    crate::workspace_manager::fixture::write_file(
                        &checkout.join("left-by-hand.txt"),
                        b"no longer the retained tree\n",
                    );
                    crate::workspace_manager::fixture::git(checkout, &["add", "left-by-hand.txt"]);
                }),
            );
            let progress = result.unwrap_or_else(|error| panic!("width {width}: {error}"));
            assert!(matches!(progress, Progress::Finished { .. }));
            assert!(
                f_closed_worktree_missing_of_alpha(&wide.env.durable_events()),
                "width {width}: a genuine mismatch in a whole registration closes as on master: {:?}",
                kinds_of(&wide.env.durable_events())
            );
        });
    }
}

#[test]
fn a_retained_retry_reading_residue_closes_and_scrubs_whatever_the_registration() {
    for width in [1_u32, 3] {
        bounded(&format!("f-c2-retained-residue width {width}"), move || {
            let (wide, result, _) = f_retained_retry(
                &format!("f-c2-retained-residue-w{width}"),
                width,
                Box::new(|checkout| {
                    let entry = f_entry_of(checkout);
                    crate::workspace_manager::fixture::write_file(&entry.join("index.lock"), b"");
                    crate::workspace_manager::fixture::remove_file(&entry.join("index"));
                }),
            );
            let progress = result.unwrap_or_else(|error| panic!("width {width}: {error}"));
            assert!(matches!(progress, Progress::Finished { .. }));
            assert!(
                f_closed_worktree_missing_of_alpha(&wide.env.durable_events()),
                "width {width}: residue closes and scrubs as before: {:?}",
                kinds_of(&wide.env.durable_events())
            );
        });
    }
}

#[test]
fn an_open_generation_continued_live_over_a_pruned_populated_slot_is_kept_and_refused() {
    bounded("f-c2-open-live", || {
        let tasks = f_one_task();
        let wide = f_open_generation_left("f-c2-open-live");
        let (_, mut wide) = wide
            .resume(
                "inc-2",
                RecordingRunner::new().answering(wide_responder(&tasks, &[])),
                crate::engine::topology::select::Ceiling::unlimited(),
            )
            .expect("step (g) recreates the open generation");
        let root = wide.env.fixture.manager.execution_root().to_path_buf();
        let checkout = f_only_checkout_under(&root.join("tasks"));
        crate::workspace_manager::fixture::write_file(
            &checkout.join("untracked.txt"),
            b"the operator's file\n",
        );
        f_prune_own_entry(&checkout);
        let before = f_files(&checkout);
        let appended = wide.env.durable_events().len();
        let mut hooks = wide.env.hooks();
        let seams = wide.env.seams();
        let result = f_step_to_error(&mut wide.run, &seams, &mut hooks);
        drop(hooks);
        f_registry_refused(
            result,
            &["the reuse of generation 0", "kept for the operator"],
            &wide,
        );
        assert_eq!(
            wide.env.durable_events().len(),
            appended,
            "nothing is appended"
        );
        assert!(matches!(
            wide.run
                .fold()
                .task(TaskKey(0))
                .and_then(|task| task.generations.first())
                .map(|generation| generation.class.clone()),
            Some(crate::topology::fold::GenerationClass::OpenNoAttempt)
        ));
        assert_eq!(f_files(&checkout), before, "the slot and its file are kept");
    });
}
