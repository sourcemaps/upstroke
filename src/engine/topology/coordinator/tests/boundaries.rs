use super::*;

#[test]
fn a_resume_over_an_open_generation_whose_populated_slot_is_pruned_refuses_before_run_resumed() {
    bounded("f-c2-open-step-g", || {
        let tasks = f_one_task();
        let wide = f_open_generation_left("f-c2-open-step-g");
        let root = wide.env.fixture.manager.execution_root().to_path_buf();
        let checkout = f_only_checkout_under(&root.join("tasks"));
        crate::workspace_manager::fixture::write_file(
            &checkout.join("untracked.txt"),
            b"the operator's file\n",
        );
        f_prune_own_entry(&checkout);
        let before = f_files(&checkout);
        let Wide { run, env } = wide;
        drop(run);
        let runtime = crate::runner::container::FakeRuntime::new(
            crate::runner::container::runtime::ContainerTrace::off(),
        );
        let liveness = crate::runner::container::FakeOwnerLiveness::new();
        let mut hooks = env.hooks();
        let (refused, env) = match env.try_resume_over(
            "inc-2",
            RecordingRunner::new().answering(wide_responder(&tasks, &[])),
            crate::engine::topology::select::Ceiling::unlimited(),
            &crate::engine::topology::scaffold::ResumingOver {
                runtime: &runtime,
                liveness: &liveness,
                preflight: &crate::engine::topology::scaffold::Certifying,
                awaits_release: true,
            },
            &mut hooks,
        ) {
            Ok(_) => {
                panic!("the resume recreated a populated slot whose registration is not whole")
            }
            Err(refused) => *refused,
        };
        drop(hooks);
        match &refused {
            UpstrokeError::RegistryRefused { message } => assert!(
                message.contains("kept for the operator")
                    && message.contains(&checkout.display().to_string()),
                "{message}"
            ),
            other => panic!("step (g)'s kept-slot refusal, not {other:?}"),
        }
        assert!(
            !kinds_of(&env.durable_events()).contains(&"run_resumed"),
            "the resume refuses before run_resumed: {:?}",
            kinds_of(&env.durable_events())
        );
        assert_eq!(f_files(&checkout), before, "the slot and its file are kept");
    });
}

fn f_run_finished(body: &TopologyEventBody) -> bool {
    matches!(body, TopologyEventBody::RunFinished { .. })
}

fn f_converges_with_the_store_gone(tag: &str, halted: bool) {
    let tasks = f_one_task();
    let responder = if halted {
        crate::engine::topology::scaffold::wide_responder_asking(&tasks, &[], &[0])
    } else {
        wide_responder(&tasks, &[])
    };
    let mut wide = Wide::started_with(
        tag,
        &tasks,
        1,
        WidePlans::default(),
        RecordingRunner::new().answering(responder),
    );
    if halted {
        halting(&mut wide.env);
    }
    let manager = wide.env.fixture.manager.clone();
    let head = wide.env.fixture.head.clone();
    let planted = Arc::new(std::sync::Mutex::new(None::<PathBuf>));
    let mut hooks = FHooks::over(&wide);
    {
        let planted = Arc::clone(&planted);
        hooks.on_fold.push((
            f_run_finished,
            Box::new(move || {
                let slot =
                    crate::engine::topology::dispatch::task_slot(TaskKey(0), GenerationId(7));
                manager
                    .write_intent(&mut crate::workspace_manager::NoHooks, &slot)
                    .expect("the left slot's intent");
                let checkout = manager
                    .add_worktree(&mut crate::workspace_manager::NoHooks, &slot, &head)
                    .expect("the left slot");
                crate::workspace_manager::fixture::write_file(
                    &checkout.join("worker.txt"),
                    b"what the slot still holds\n",
                );
                f_prune_own_entry(&checkout);
                assert!(
                    !manager.common_git_dir().join("worktrees").exists(),
                    "the last entry's prune took the store"
                );
                *planted
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(checkout);
            }),
        ));
    }
    let seams = wide.env.seams();
    let result = f_step_to_error(&mut wide.run, &seams, &mut hooks);
    drop(hooks);
    let progress = result.unwrap_or_else(|error| {
        panic!(
            "finalization converges with the store gone: {error}: {:?}",
            kinds_of(&wide.env.durable_events())
        )
    });
    assert_eq!(
        outcome_of(&progress),
        if halted {
            RunOutcome::Halted
        } else {
            RunOutcome::Complete
        }
    );
    let checkout = planted
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
        .expect("the slot was planted");
    assert!(!checkout.exists(), "the slot is removed");
    assert!(
        !wide.env.fixture.manager.execution_root().exists(),
        "and the execution root with it"
    );
}

#[test]
fn a_complete_runs_finalization_converges_over_a_populated_slot_with_the_store_gone() {
    bounded("f-c3-2-complete", || {
        f_converges_with_the_store_gone("f-c3-2-complete", false);
    });
}

#[test]
fn a_halted_runs_finalization_converges_over_a_populated_slot_with_the_store_gone() {
    bounded("f-c3-2-halted", || {
        f_converges_with_the_store_gone("f-c3-2-halted", true);
    });
}

#[test]
fn a_verification_refused_at_placement_two_discards_a_waiting_attempt_and_the_resume_verifies_again()
 {
    bounded("f-conc-1", || {
        let tasks = f_tasks_of(FSubject::Verification, "src/work.txt");
        let responder = f_gate_responder(&tasks, FSubject::Verification, f_rev_parse_gate(None));
        let runner = RecordingRunner::new().answering(responder);
        runner.hold();
        let mut wide = Wide::durable("f-conc-1", &tasks, 3, WidePlans::default(), runner);
        let mut hooks = wide.env.hooks();
        let pipelines = wide.env.pipelines();
        let held = Arc::clone(&wide.env.runner);
        let mut scheduler = Scheduler::scripted(&held, Box::new(alpha_waits_for_gammas_merge));
        let result = wide.run.run_concurrently(
            &wide.env.seams(),
            &pipelines,
            &mut hooks,
            Some(&mut scheduler),
        );
        drop(scheduler);
        drop(hooks);
        f_registry_refused(result, &["the gates' verdicts"], &wide);
        assert!(
            wide.run.discarded() >= 1,
            "the waiting attempt's completion is discarded"
        );
        let refused = f_verification_started_of_gamma(&wide.env.durable_events())
            .last()
            .copied()
            .expect("gamma's verification started");
        let resumed = f_finish(wide, "inc-2", &tasks);
        let events = resumed.env.durable_events();
        assert!(
            events.iter().any(|event| matches!(
                &event.body,
                TopologyEventBody::AttemptInterrupted { data } if data.key == TaskKey(1)
            )),
            "the next resume settles the waiting attempt interrupted: {:?}",
            kinds_of(&events)
        );
        f_interrupted_and_verified_again(&resumed, refused);
    });
}

type FSignal = Arc<(std::sync::Mutex<bool>, std::sync::Condvar)>;

fn f_signal() -> FSignal {
    Arc::new((std::sync::Mutex::new(false), std::sync::Condvar::new()))
}

fn f_raise(signal: &FSignal) {
    let (lock, wake) = &**signal;
    *lock
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = true;
    wake.notify_all();
}

fn f_await(signal: &FSignal) -> bool {
    let (lock, wake) = &**signal;
    let guard = lock
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let (guard, _) = wake
        .wait_timeout_while(guard, BOUND, |raised| !*raised)
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    *guard
}

fn f_two_tasks_alpha_asks() -> [WideTask; 2] {
    [
        WideTask::independent("alpha"),
        WideTask::independent("beta"),
    ]
}

fn f_beta_refusing_after(blocked: FSignal, release: FSignal) -> FPolicy {
    FPolicy::acting(
        "tasks",
        Box::new(move |checkout| {
            f_raise(&blocked);
            assert!(
                f_await(&release),
                "the coordinator released the refusing pipeline"
            );
            crate::workspace_manager::fixture::write_file(
                &checkout.join("a.txt"),
                b"an unstaged change\n",
            );
            crate::workspace_manager::fixture::remove_file(&f_entry_of(checkout).join("index"));
        }),
    )
}

fn f_only_beta(policy: FPolicy) -> FPolicy {
    let FPolicy { act, calls, .. } = policy;
    FPolicy {
        namespace: "tasks",
        act: Box::new(move |checkout| {
            let beta = checkout
                .file_name()
                .and_then(std::ffi::OsStr::to_str)
                .is_some_and(|name| name.starts_with("k1-"));
            if beta {
                act(checkout);
            }
        }),
        once: false,
        acted: std::sync::atomic::AtomicBool::new(false),
        calls,
    }
}

struct FAfterBetaBlocks {
    inner: Arc<RecordingRunner>,
    blocked: FSignal,
}

impl Runner for FAfterBetaBlocks {
    fn run<'a>(
        &'a self,
        request: &'a crate::runner::RunnerRequest,
        call: crate::runner::RunnerCall<'a>,
    ) -> crate::runner::RunFuture<'a> {
        if matches!(
            &request.invocation,
            InvocationId::Attempt {
                key: TaskKey(0),
                role: AttemptRole::Worker,
                ..
            }
        ) {
            assert!(
                f_await(&self.blocked),
                "alpha's worker answers only once beta is blocked in its deletion policy"
            );
        }
        self.inner.run(request, call)
    }
}

#[derive(Debug, Clone)]
struct FHanded {
    changed: bool,
    index_gone: bool,
    answered: bool,
    not_whole: Option<String>,
}

struct FBetaRead {
    inner: FPolicy,
    common: PathBuf,
    handed: Arc<std::sync::Mutex<Vec<FHanded>>>,
}

impl ReviewInputPolicy for FBetaRead {
    fn problem(
        &self,
        worktree: &std::path::Path,
        tree: &str,
    ) -> Result<Option<String>, UpstrokeError> {
        let answer = self.inner.problem(worktree, tree);
        let beta = worktree
            .file_name()
            .and_then(std::ffi::OsStr::to_str)
            .is_some_and(|name| name.starts_with("k1-"));
        if beta {
            let handed = FHanded {
                changed: std::fs::read(worktree.join("a.txt"))
                    .is_ok_and(|bytes| bytes == b"an unstaged change\n"),
                index_gone: !f_entry_of(worktree).join("index").exists(),
                answered: matches!(answer, Ok(_) | Err(UpstrokeError::Git { .. })),
                not_whole: match crate::engine::topology::dispatch::registration_whole(
                    worktree,
                    &self.common,
                    &crate::workspace_manager::ComposedCommonDir::Unknown,
                ) {
                    crate::engine::topology::dispatch::Whole::No(found) => Some(found),
                    crate::engine::topology::dispatch::Whole::Yes => None,
                },
            };
            self.handed
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push(handed);
        }
        answer
    }
}

struct FInputsOf {
    inner: Arc<dyn AttemptPlans + Send + Sync>,
    key: TaskKey,
    asked: Arc<std::sync::atomic::AtomicUsize>,
}

impl AttemptPlans for FInputsOf {
    fn inputs(
        &self,
        request: &crate::engine::topology::attempt::InputsRequest<'_>,
    ) -> Result<crate::engine::topology::attempt::ReviewInputs, UpstrokeError> {
        if request.entry.key == self.key {
            self.asked.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
        self.inner.inputs(request)
    }

    fn pool_for(&self, agent: &str) -> Option<String> {
        self.inner.pool_for(agent)
    }

    fn plan(
        &self,
        request: &crate::engine::topology::attempt::PlanRequest<'_>,
    ) -> Result<crate::engine::topology::attempt::AttemptPlan, UpstrokeError> {
        self.inner.plan(request)
    }

    fn verification(
        &self,
        request: &crate::engine::topology::attempt::VerificationRequest<'_>,
    ) -> Result<crate::engine::topology::attempt::VerificationPlan, UpstrokeError> {
        self.inner.verification(request)
    }
}

#[test]
fn a_refusal_arriving_after_a_halt_is_discarded_unread_and_the_halt_scrubs_its_slot() {
    bounded("f-conc-2", || {
        let tasks = f_two_tasks_alpha_asks();
        let blocked = f_signal();
        let release = f_signal();
        let responder = crate::engine::topology::scaffold::wide_responder_asking(&tasks, &[], &[0]);
        let mut wide = Wide::started_with(
            "f-conc-2",
            &tasks,
            3,
            WidePlans::default(),
            RecordingRunner::new().answering(responder),
        );
        halting(&mut wide.env);
        let root = wide.env.fixture.manager.execution_root().to_path_buf();
        let mut hooks = FHooks::over(&wide);
        {
            let release = Arc::clone(&release);
            hooks.on_fold.push((
                |body| matches!(body, TopologyEventBody::QuestionAnswered { .. }),
                Box::new(move || f_raise(&release)),
            ));
        }
        let mut pipelines = wide.env.pipelines();
        pipelines.runner = Arc::new(FAfterBetaBlocks {
            inner: Arc::clone(&wide.env.runner),
            blocked: Arc::clone(&blocked),
        });
        let handed = Arc::new(std::sync::Mutex::new(Vec::new()));
        pipelines.input_policy = Arc::new(FBetaRead {
            inner: f_only_beta(f_beta_refusing_after(Arc::clone(&blocked), release)),
            common: wide.env.fixture.manager.common_git_dir().to_path_buf(),
            handed: Arc::clone(&handed),
        });
        let asked = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        pipelines.plans = Arc::new(FInputsOf {
            inner: Arc::clone(&pipelines.plans),
            key: TaskKey(1),
            asked: Arc::clone(&asked),
        });
        let progress = wide
            .run
            .run_concurrently(&wide.env.seams(), &pipelines, &mut hooks, None)
            .expect("the halt's closure ends the run");
        drop(hooks);
        assert_eq!(outcome_of(&progress), RunOutcome::Halted);
        assert!(
            *blocked
                .0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
            "beta entered its deletion policy"
        );
        let handed = handed
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        assert!(
            matches!(
                handed.as_slice(),
                [read] if read.changed
                    && read.index_gone
                    && read.answered
                    && read.not_whole.as_deref().is_some_and(|found| found.contains("index"))
            ),
            "beta's policy handed back its checkout damaged (the change written, the index \
             gone, the registration not whole), so the check after it refuses: {handed:?}"
        );
        assert_eq!(
            asked.load(std::sync::atomic::Ordering::SeqCst),
            0,
            "beta's pipeline ended at its refused review-input read: it never asked for its \
             review inputs"
        );
        assert!(
            wide.run.discarded() >= 1,
            "the refused completion is counted"
        );
        assert!(
            !wide
                .run
                .warnings()
                .iter()
                .any(|warning| warning.contains("review-input")
                    || warning.contains("registration")),
            "no warning names the refusal: {:?}",
            wide.run.warnings()
        );
        let left: Vec<PathBuf> = std::fs::read_dir(root.join("tasks"))
            .map(|entries| {
                entries
                    .map(|entry| entry.expect("an entry").path())
                    .collect()
            })
            .unwrap_or_default();
        assert!(
            left.is_empty(),
            "the halt's closure scrubbed the in-flight slots, the pruned one included: {left:?}"
        );
    });
}

#[test]
fn a_kept_slots_read_waits_on_a_contended_registry_through_the_coordinators_hooks() {
    let what = "f-conc-3";
    bounded(what, move || {
        let tasks = two_independent();
        let plans = WidePlans {
            gates: 2,
            ..WidePlans::default()
        };
        let mut wide = Wide::started_with(what, &tasks, 2, plans, holding(&tasks, &[(0, 1)]));
        let common = wide.env.fixture.manager.common_git_dir().to_path_buf();
        let before = crate::workspace_manager::contended_attempts(&common);
        let mut hooks = TearHeld::waking(
            &wide,
            "foreign-held",
            TearAt::Access(retained_attempt_finished_of_beta, 3),
            Wakes::Ended,
        );
        hooks.tearing(Torn::GitdirUnreadable);
        let slot =
            wide.env
                .fixture
                .manager
                .slot_path(&crate::engine::topology::dispatch::task_slot(
                    TaskKey(0),
                    GenerationId(0),
                ));
        hooks.also = Some((
            retained_attempt_finished_of_beta,
            Box::new(move || f_prune_own_entry(&slot)),
        ));
        let pipelines = wide.env.pipelines();
        let runner = Arc::clone(&wide.env.runner);
        let mut scheduler = Scheduler::scripted(
            &runner,
            Box::new(beta_settles_while_alpha_holds_its_first_gate),
        );
        let slept = crate::workspace_manager::fixture::slept_pauses();
        let result = wide.run.run_concurrently(
            &wide.env.seams(),
            &pipelines,
            &mut hooks,
            Some(&mut scheduler),
        );
        assert_eq!(
            crate::workspace_manager::fixture::slept_pauses(),
            slept,
            "no wait of the kept slot's read slept on the coordinator's thread"
        );
        drop(scheduler);
        hooks
            .finish()
            .expect("an invocation ended while the kept slot's read waited on the tear");
        drop(hooks);
        f_registry_refused(
            result,
            &["the retry of retained generation", "kept for the operator"],
            &wide,
        );
        assert!(
            crate::workspace_manager::contended_attempts(&common) > before,
            "the kept slot's read failed on the tear first"
        );
    });
}

struct FEvents {
    armed_by: FSignal,
    poisoned: FSignal,
    injected: bool,
}

impl crate::events::log::EventHooks for FEvents {
    fn point(
        &mut self,
        site: crate::topology::effects::EventSite,
        point: crate::topology::effects::SubEffectPoint,
        mode: crate::topology::effects::InjectionMode,
    ) -> crate::topology::effects::Injection {
        let armed = *self
            .armed_by
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !self.injected
            && armed
            && site == crate::topology::effects::EventSite::Append
            && point == crate::topology::effects::SubEffectPoint::Synced
            && mode == crate::topology::effects::InjectionMode::ErrorReturn
        {
            self.injected = true;
            f_raise(&self.poisoned);
            return crate::topology::effects::Injection::Error;
        }
        crate::topology::effects::Injection::Proceed
    }
}

struct FAppendFailing {
    inner: FHooks,
    events: FEvents,
}

impl TopologyHooks for FAppendFailing {
    fn effects(&mut self) -> &mut dyn crate::workspace_manager::EffectHooks {
        self.inner.effects()
    }

    fn rundir(&mut self) -> &mut dyn crate::rundir::RunDirHooks {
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

    fn folded(&mut self, fold: &TopologyFold, events: &[TopologyEvent]) {
        self.inner.folded(fold, events);
    }
}

#[test]
fn a_refusal_arriving_after_an_append_error_is_discarded_on_the_poisoned_fold() {
    bounded("f-conc-4", || {
        let tasks = f_two_tasks_alpha_asks();
        let blocked = f_signal();
        let poisoned = f_signal();
        let mut wide = Wide::durable(
            "f-conc-4",
            &tasks,
            3,
            WidePlans::default(),
            RecordingRunner::new().answering(wide_responder(&tasks, &[])),
        );
        let mut hooks = FAppendFailing {
            inner: FHooks::over(&wide),
            events: FEvents {
                armed_by: Arc::clone(&blocked),
                poisoned: Arc::clone(&poisoned),
                injected: false,
            },
        };
        let mut pipelines = wide.env.pipelines();
        pipelines.input_policy = Arc::new(f_alpha_after_beta_blocks(
            Arc::clone(&blocked),
            f_only_beta(f_beta_refusing_after(blocked, poisoned)),
        ));
        let result = wide
            .run
            .run_concurrently(&wide.env.seams(), &pipelines, &mut hooks, None);
        drop(hooks);
        match &result {
            Err(UpstrokeError::RegistryRefused { message }) => {
                panic!("the append error is the command's error, not the refusal: {message}")
            }
            Err(_) => {}
            Ok(progress) => panic!("the append error ends the command: {progress:?}"),
        }
        assert!(
            wide.run.discarded() >= 1,
            "the refused completion is counted"
        );
        assert!(
            !wide
                .run
                .warnings()
                .iter()
                .any(|warning| warning.contains("review-input")
                    || warning.contains("registration")),
            "no warning names the refusal: {:?}",
            wide.run.warnings()
        );
        let root = wide.env.fixture.manager.execution_root().to_path_buf();
        let Wide { run, env } = wide;
        drop(run);
        let runtime = crate::runner::container::FakeRuntime::new(
            crate::runner::container::runtime::ContainerTrace::off(),
        );
        let liveness = crate::runner::container::FakeOwnerLiveness::new();
        let mut hooks = env.hooks();
        let (refused, env) = match env.try_resume_over(
            "inc-2",
            holding(&tasks, &[]),
            crate::engine::topology::select::Ceiling::unlimited(),
            &crate::engine::topology::scaffold::ResumingOver {
                runtime: &runtime,
                liveness: &liveness,
                preflight: &crate::engine::topology::scaffold::Certifying,
                awaits_release: true,
            },
            &mut hooks,
        ) {
            Ok(_) => panic!("the guard keeps the refused attempt's slot, whose index is gone"),
            Err(refused) => *refused,
        };
        drop(hooks);
        let kept = match &refused {
            UpstrokeError::RegistryRefused { message }
                if message.contains("recovery's reclaim") && message.contains("index") =>
            {
                std::fs::read_dir(root.join("tasks"))
                    .expect("the task namespace")
                    .map(|entry| entry.expect("an entry").path())
                    .find(|path| {
                        path.file_name()
                            .and_then(std::ffi::OsStr::to_str)
                            .is_some_and(|name| name.starts_with("k1-"))
                            && message.contains(&path.display().to_string())
                    })
                    .expect("the refusal names beta's kept slot")
            }
            other => panic!("the guard's refusal at the next resume, not {other:?}"),
        };
        let interrupted = count(&env.durable_events(), "attempt_interrupted");
        assert!(
            interrupted >= 1,
            "the resume followed the surviving prefix, settling the attempts interrupted: {:?}",
            kinds_of(&env.durable_events())
        );
        let held: Vec<PathBuf> = std::fs::read_dir(&kept)
            .expect("the kept slot")
            .map(|entry| entry.expect("an entry").path())
            .collect();
        for path in held {
            if path.is_dir() {
                f_remove_tree_by_hand(&path);
            } else {
                crate::workspace_manager::fixture::remove_file(&path);
            }
        }
        crate::workspace_manager::fixture::remove_dir(&kept);
        let (_, mut resumed) = env
            .resume(
                "inc-3",
                holding(&tasks, &[]),
                crate::engine::topology::select::Ceiling::unlimited(),
            )
            .expect("once the operator removed the kept slot the next resume reclaims it");
        let runner = Arc::clone(&resumed.env.runner);
        let mut scheduler = Scheduler::first(&runner);
        let progress = drive(&mut resumed, Some(&mut scheduler)).expect("the run ends");
        drop(scheduler);
        assert!(
            matches!(progress, Progress::Finished { .. }),
            "{progress:?}"
        );
    });
}

fn f_remove_tree_by_hand(root: &std::path::Path) {
    let entries: Vec<PathBuf> = std::fs::read_dir(root)
        .expect("a directory to remove")
        .map(|entry| entry.expect("an entry").path())
        .collect();
    for path in entries {
        if path.is_dir() {
            f_remove_tree_by_hand(&path);
        } else {
            crate::workspace_manager::fixture::remove_file(&path);
        }
    }
    crate::workspace_manager::fixture::remove_dir(root);
}

fn f_alpha_after_beta_blocks(blocked: FSignal, beta: FPolicy) -> FPolicy {
    let FPolicy { act, calls, .. } = beta;
    FPolicy {
        namespace: "tasks",
        act: Box::new(move |checkout| {
            let alpha = checkout
                .file_name()
                .and_then(std::ffi::OsStr::to_str)
                .is_some_and(|name| name.starts_with("k0-"));
            if alpha {
                assert!(f_await(&blocked), "beta reached its refusal point");
            } else {
                act(checkout);
            }
        }),
        once: false,
        acted: std::sync::atomic::AtomicBool::new(false),
        calls,
    }
}

#[test]
fn a_verification_refused_after_its_passes_were_charged_records_them_under_o14b() {
    for width in [1, 3] {
        for answer in [FAnswer::Unavailable, FAnswer::Pass] {
            let case = format!("width {width}, pass 1 {answer:?}");
            bounded(&format!("f-o14b {case}"), move || {
                let tasks = f_tasks_of(FSubject::Verification, "src/work.txt");
                let stub = Arc::new(FCostedReviewStub {
                    target: FReviewStub {
                        subject: FSubject::Verification,
                        at_pass: 1,
                        prune: true,
                        answer,
                    },
                });
                let (wide, result) =
                    f_drive_costed(&format!("f-o14b-w{width}-{answer:?}"), &tasks, width, stub);
                f_registry_refused(result, &["the verdict of review pass 1"], &wide);
                let events = wide.env.durable_events();
                let records = charged_records(&events);
                let [(refused, reviews)] = records.as_slice() else {
                    panic!(
                        "{case}: one merge_verification_charged before the command ends: {:?}",
                        kinds_of(&events)
                    );
                };
                let refused = *refused;
                assert_eq!(
                    reviews
                        .iter()
                        .map(|review| review.cost_usd)
                        .collect::<Vec<_>>(),
                    vec![Some(PASS_COST), Some(PASS_COST)],
                    "{case}: the record holds pass 0 and the refused pass 1, as charged"
                );
                assert!(
                    terminals_of(&events, refused).is_empty(),
                    "{case}: the refused verification has no terminal yet: {:?}",
                    kinds_of(&events)
                );
                let live = wide.run.spend().run_total();
                let logged = crate::engine::topology::select::Spend::replay(&events).run_total();
                let without = crate::engine::topology::select::Spend::replay(&unrecorded(&events))
                    .run_total();
                assert!(
                    (live - logged).abs() < 1e-9,
                    "{case}: the log holds both passes the live spend holds: live {live}, \
                     logged {logged}"
                );
                assert!(
                    (logged - without - 2.0 * PASS_COST).abs() < 1e-9,
                    "{case}: the record carries both passes: {without} -> {logged}"
                );
                let next = if width == 1 { "inc-3" } else { "inc-2" };
                let (_, resumed) = wide
                    .resume(
                        next,
                        holding(&tasks, &[]),
                        crate::engine::topology::select::Ceiling::unlimited(),
                    )
                    .expect("the next process resumes");
                let events = resumed.env.durable_events();
                assert_eq!(
                    terminals_of(&events, refused),
                    vec!["merge_verification_interrupted"],
                    "{case}: the next resume settles the refused verification interrupted: {:?}",
                    kinds_of(&events)
                );
                assert_eq!(
                    charged_records(&events).len(),
                    1,
                    "{case}: the resume records no second set of passes"
                );
                let replayed = crate::engine::topology::select::Spend::replay(&events).run_total();
                assert!(
                    (replayed - logged).abs() < 1e-9,
                    "{case}: after the resume the replay counts both passes once: {replayed} \
                     vs {logged}"
                );
            });
        }
    }
}

struct FCostedReviewStub {
    target: FReviewStub,
}

impl crate::engine::topology::attempt::ReviewPasses for FCostedReviewStub {
    fn run(
        &self,
        cx: &crate::review::ReviewCx<'_>,
        runner: &dyn crate::runner::Runner,
        invocations: &crate::review::ReviewInvocations,
    ) -> Result<crate::review::ReviewOutcome, UpstrokeError> {
        let verification = matches!(&invocations.pass, InvocationId::Sequence { .. });
        if verification && !self.target.is_target(invocations) {
            return Ok(crate::review::ReviewOutcome {
                result: crate::review::ReviewResult::Judged(crate::ir::Verdict {
                    pass: true,
                    reasons: Vec::new(),
                    required_changes: Vec::new(),
                    needs_human: false,
                }),
                cost_usd: Some(0.25),
                invocations: 0,
                transcript: PathBuf::new(),
                never_started: false,
            });
        }
        <FReviewStub as crate::engine::topology::attempt::ReviewPasses>::run(
            &self.target,
            cx,
            runner,
            invocations,
        )
    }
}

fn f_drive_costed(
    tag: &str,
    tasks: &[WideTask],
    width: u32,
    stub: Arc<FCostedReviewStub>,
) -> (Wide, Result<Progress, UpstrokeError>) {
    let mut wide = Wide::durable(tag, tasks, 3, f_two_reviewers(), holding(tasks, &[]));
    if width == 1 {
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
                RecordingRunner::new().answering(wide_responder(tasks, &[])),
                crate::engine::topology::select::Ceiling::unlimited(),
            )
            .expect("the run resumes with gamma queued");
        let mut hooks = wide.env.hooks();
        let seams = crate::engine::topology::run::RunSeams {
            reviews: &*stub,
            ..wide.env.seams()
        };
        let result = f_step_to_error(&mut wide.run, &seams, &mut hooks);
        drop(hooks);
        return (wide, result);
    }
    let mut hooks = wide.env.hooks();
    let mut pipelines = wide.env.pipelines();
    pipelines.reviews = stub;
    let held = Arc::clone(&wide.env.runner);
    let mut scheduler = Scheduler::scripted(&held, Box::new(alpha_waits_for_gammas_integration));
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

fn f_promoting_left(tag: &str, keep_the_store: bool) -> Wide {
    let tasks = f_one_task();
    let mut wide = Wide::durable(
        tag,
        &tasks,
        1,
        WidePlans::default(),
        RecordingRunner::new().answering(wide_responder(&tasks, &[])),
    );
    if keep_the_store {
        f_keep_the_store(&wide);
    }
    let mut first = FHooks::over(&wide);
    first.effects.fail_at = Some((
        FSite::Ref(crate::topology::effects::RefSite::CreateCandidates),
        FPhase::Before,
    ));
    let seams = wide.env.seams();
    let ended = f_step_to_error(&mut wide.run, &seams, &mut first);
    drop(first);
    assert!(
        ended.is_err(),
        "the candidates ref's creation ends the command after `candidate_prepared`"
    );
    assert_eq!(
        kinds_of(&wide.env.durable_events()).last(),
        Some(&"candidate_prepared"),
        "a promoting generation: `candidate_prepared` is durable and \
         `task_candidate_created` is not"
    );
    wide
}

fn f_pruned_promoting_checkout(wide: &Wide) -> PathBuf {
    let manager = &wide.env.fixture.manager;
    let checkout = f_only_checkout_under(&manager.execution_root().join("tasks"));
    crate::workspace_manager::fixture::write_file(
        &checkout.join("untracked.txt"),
        b"the attempt's output its candidate does not pin\n",
    );
    f_prune_own_entry(&checkout);
    checkout
}

fn f_resume_fresh(
    wide: Wide,
    tasks: &[WideTask],
) -> (
    Result<Vec<TaskKey>, UpstrokeError>,
    Vec<TopologyEvent>,
    crate::engine::topology::scaffold::WideEnv,
) {
    let Wide { run, env } = wide;
    drop(run);
    let runtime = crate::runner::container::FakeRuntime::new(
        crate::runner::container::runtime::ContainerTrace::off(),
    );
    let liveness = crate::runner::container::FakeOwnerLiveness::new();
    let mut hooks = env.hooks();
    let resumed = env.try_resume_over(
        "inc-2",
        RecordingRunner::new().answering(wide_responder(tasks, &[])),
        crate::engine::topology::select::Ceiling::unlimited(),
        &crate::engine::topology::scaffold::ResumingOver {
            runtime: &runtime,
            liveness: &liveness,
            preflight: &crate::engine::topology::scaffold::Certifying,
            awaits_release: true,
        },
        &mut hooks,
    );
    drop(hooks);
    match resumed {
        Ok((recovered, wide)) => {
            let Wide { run, env } = wide;
            drop(run);
            let events = env.durable_events();
            (Ok(recovered.finished), events, env)
        }
        Err(failed) => {
            let (error, env) = *failed;
            let events = env.durable_events();
            (Err(error), events, env)
        }
    }
}

fn f_promotion_kept(
    resumed: Result<Vec<TaskKey>, UpstrokeError>,
    events: &[TopologyEvent],
    checkout: &std::path::Path,
    before: &BTreeMap<PathBuf, Vec<u8>>,
) {
    match resumed {
        Ok(finished) => panic!(
            "the resume finished the promotion of {finished:?} over a populated slot whose \
             registration is not whole: {:?}",
            kinds_of(events)
        ),
        Err(UpstrokeError::RegistryRefused { message }) => assert!(
            message.contains("kept for the operator")
                && message.contains("completion of the promotion")
                && message.contains(&checkout.display().to_string()),
            "{message}"
        ),
        Err(other) => panic!("the promotion's kept-slot refusal, not {other:?}"),
    }
    let kinds = kinds_of(events);
    assert!(
        !kinds.contains(&"task_candidate_created") && !kinds.contains(&"run_resumed"),
        "the resume refuses before the candidate is created and before run_resumed: {kinds:?}"
    );
    assert_eq!(
        &f_files(checkout),
        before,
        "the slot and what it holds are kept"
    );
}

#[test]
fn a_resume_keeps_a_promoting_generations_pruned_populated_slot_with_the_store_gone() {
    bounded("f-promoting-store-gone", || {
        let tasks = f_one_task();
        let wide = f_promoting_left("f-promoting-store-gone", false);
        let checkout = f_pruned_promoting_checkout(&wide);
        assert!(
            !wide
                .env
                .fixture
                .manager
                .common_git_dir()
                .join("worktrees")
                .exists(),
            "the last entry's prune took the store"
        );
        let before = f_files(&checkout);
        let (resumed, events, env) = f_resume_fresh(wide, &tasks);
        f_promotion_kept(resumed, &events, &checkout, &before);
        drop(env);
    });
}

#[test]
fn a_resume_keeps_a_promoting_generations_pruned_populated_slot_while_the_store_stays() {
    bounded("f-promoting-store-kept", || {
        let tasks = f_one_task();
        let wide = f_promoting_left("f-promoting-store-kept", true);
        let checkout = f_pruned_promoting_checkout(&wide);
        assert!(
            wide.env
                .fixture
                .manager
                .common_git_dir()
                .join("worktrees")
                .is_dir(),
            "another registration keeps the store"
        );
        let before = f_files(&checkout);
        let (resumed, events, env) = f_resume_fresh(wide, &tasks);
        f_promotion_kept(resumed, &events, &checkout, &before);
        drop(env);
    });
}

#[test]
fn the_kept_slot_comparison_fails_once_a_kept_file_is_removed_by_hand() {
    bounded("f-promoting-kept-control", || {
        let tasks = f_one_task();
        let wide = f_promoting_left("f-promoting-kept-control", false);
        let checkout = f_pruned_promoting_checkout(&wide);
        let before = f_files(&checkout);
        let (resumed, events, env) = f_resume_fresh(wide, &tasks);
        let refused = resumed.expect_err("the resume refuses the promotion's completion");
        let kept = checkout.join("untracked.txt");
        assert!(kept.is_file(), "the refused resume kept {}", kept.display());
        crate::workspace_manager::fixture::remove_file(&kept);
        let payload = std::panic::catch_unwind(AssertUnwindSafe(|| {
            f_promotion_kept(Err(refused), &events, &checkout, &before);
        }))
        .expect_err("the comparison fails once a kept file is gone");
        let message = payload
            .downcast_ref::<String>()
            .map(String::as_str)
            .unwrap_or_default();
        assert!(
            message.contains("the slot and what it holds are kept"),
            "the comparison, not an earlier check, fails: {message:?}"
        );
        drop(env);
    });
}

#[test]
fn a_resume_finishes_the_promotion_once_the_operator_has_removed_its_kept_slot() {
    bounded("f-promoting-released", || {
        let tasks = f_one_task();
        let wide = f_promoting_left("f-promoting-released", false);
        let checkout = f_pruned_promoting_checkout(&wide);
        f_remove_tree_by_hand(&checkout);
        let (resumed, events, env) = f_resume_fresh(wide, &tasks);
        let finished =
            resumed.unwrap_or_else(|error| panic!("the resume finishes the promotion: {error}"));
        assert_eq!(
            finished,
            vec![TaskKey(0)],
            "step (f) finishes the promotion"
        );
        let kinds = kinds_of(&events);
        assert!(
            kinds.contains(&"task_candidate_created") && kinds.contains(&"run_resumed"),
            "{kinds:?}"
        );
        assert!(!checkout.exists(), "nothing is left at the slot");
        drop(env);
    });
}

#[test]
fn a_live_promotion_still_removes_its_pruned_populated_slot_with_the_store_gone() {
    bounded("f-promotion-live-cleanup", || {
        let tasks = f_one_task();
        let mut wide = Wide::started_with(
            "f-promotion-live-cleanup",
            &tasks,
            1,
            WidePlans::default(),
            RecordingRunner::new().answering(wide_responder(&tasks, &[])),
        );
        let manager = wide.env.fixture.manager.clone();
        let planted = Arc::new(std::sync::Mutex::new(None::<PathBuf>));
        let mut hooks = FHooks::over(&wide);
        {
            let planted = Arc::clone(&planted);
            hooks.effects.at_phase.push((
                FSite::Ref(crate::topology::effects::RefSite::CreateCandidates),
                FPhase::Before,
                Box::new(move || {
                    let checkout = f_only_checkout_under(&manager.execution_root().join("tasks"));
                    crate::workspace_manager::fixture::write_file(
                        &checkout.join("untracked.txt"),
                        b"the attempt's output its candidate does not pin\n",
                    );
                    f_prune_own_entry(&checkout);
                    assert!(
                        !manager.common_git_dir().join("worktrees").exists(),
                        "the last entry's prune took the store"
                    );
                    *planted
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(checkout);
                }),
            ));
        }
        let seams = wide.env.seams();
        let result = f_step_to_error(&mut wide.run, &seams, &mut hooks);
        drop(hooks);
        let progress = result.unwrap_or_else(|error| {
            panic!(
                "the run completes: {error}: {:?}",
                kinds_of(&wide.env.durable_events())
            )
        });
        assert_eq!(outcome_of(&progress), RunOutcome::Complete);
        let checkout = planted
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
            .expect("the slot was pruned at the promotion");
        assert!(
            !checkout.exists(),
            "the live promotion's reclaim removed the slot with what it held"
        );
        assert!(
            kinds_of(&wide.env.durable_events()).contains(&"task_candidate_created"),
            "the promotion was completed live"
        );
    });
}

#[test]
fn the_run_end_closure_still_removes_a_promoting_generations_pruned_populated_slot() {
    bounded("f-promoting-at-run-end", || {
        let tasks = [
            WideTask::independent("alpha"),
            WideTask::independent("beta"),
        ];
        let mut wide = halted_by_the_last_task("f-promoting-at-run-end", &tasks);
        let mut hooks = CasFailing::over(&wide);
        hooks.fail_the_next(crate::topology::effects::RefSite::CreateCandidates);
        let seams = wide.env.seams();
        let error = wide
            .run
            .step(&seams, &mut hooks)
            .expect_err("alpha's candidates ref is made to fail once");
        assert!(error.to_string().contains("CreateCandidates"), "{error}");
        steps_to(
            &mut wide,
            &mut hooks,
            |progress| {
                matches!(
                    progress,
                    Progress::Settled {
                        key: TaskKey(1),
                        accepted: false,
                        ..
                    }
                )
            },
            "beta parks",
        );
        steps_to(
            &mut wide,
            &mut hooks,
            |progress| matches!(progress, Progress::Answered { declined: true, .. }),
            "the decline is ingested",
        );
        let checkout =
            wide.env
                .fixture
                .manager
                .slot_path(&crate::engine::topology::dispatch::task_slot(
                    TaskKey(0),
                    GenerationId(0),
                ));
        crate::workspace_manager::fixture::write_file(
            &checkout.join("untracked.txt"),
            b"the attempt's output its candidate does not pin\n",
        );
        f_prune_own_entry(&checkout);
        let end = steps_to(
            &mut wide,
            &mut hooks,
            |progress| matches!(progress, Progress::Finished { .. }),
            "the closure ends the run",
        );
        assert_eq!(outcome_of(&end), RunOutcome::Halted);
        assert_eq!(
            after_the_halt(&wide),
            [
                "question_answered",
                "task_candidate_created",
                "run_finished"
            ],
            "the closure completed the promotion before it ended the run"
        );
        assert!(
            !checkout.exists(),
            "run-end closure removed the slot with what it held"
        );
    });
}

#[test]
fn a_clean_run_resumed_under_a_linked_registry_is_refused_until_the_link_is_gone() {
    assert!(
        crate::util::test_ambient::env_var_os(crate::workspace_manager::COMMON_DIR).is_none(),
        "the condition under test is that no `GIT_COMMON_DIR` is inherited, and this process \
         inherits one"
    );
    let tasks = [WideTask::independent("alpha")];
    let Wide { run, env } = Wide::durable(
        "resume-linked-registry",
        &tasks,
        1,
        WidePlans::default(),
        RecordingRunner::new().answering(wide_responder(&tasks, &[])),
    );
    drop(run);
    let registry = env.fixture.base.join(".git").join("worktrees");
    let elsewhere = env.fixture.root.join("other").join("worktrees");
    crate::workspace_manager::fixture::create_dir(&elsewhere);
    crate::workspace_manager::fixture::link_directory(&elsewhere, &registry);
    let log = std::fs::read(&env.log).expect("the run's log");
    let execution_root = env.fixture.manager.execution_root().to_path_buf();
    let trace = crate::runner::container::runtime::ContainerTrace::recording();
    let runtime = crate::runner::container::FakeRuntime::new(trace.clone());
    let liveness = crate::runner::container::FakeOwnerLiveness::new();
    let mut hooks = env.hooks();
    let (refused, env) = match env.try_resume_over(
        "inc-2",
        RecordingRunner::new().answering(wide_responder(&tasks, &[])),
        crate::engine::topology::select::Ceiling::unlimited(),
        &crate::engine::topology::scaffold::ResumingOver {
            runtime: &runtime,
            liveness: &liveness,
            preflight: &crate::engine::topology::scaffold::Certifying,
            awaits_release: false,
        },
        &mut hooks,
    ) {
        Ok(_) => panic!("the resume went ahead under a registry linked out of the run"),
        Err(refused) => *refused,
    };
    let message = refused.to_string();
    let target = std::path::Path::new("other").join("worktrees");
    assert!(
        message.contains("refusing to start or resume a schema-4 run")
            && message.contains("no `GIT_COMMON_DIR` is inherited")
            && message.contains(&target.display().to_string()),
        "the resume refuses, naming the entry and its target: {message}"
    );
    assert_eq!(
        std::fs::read(&env.log).expect("the run's log"),
        log,
        "the refused resume appended nothing"
    );
    assert!(
        trace.entries().is_empty(),
        "no runtime inspection or probe ran after the refusal: {:?}",
        trace.rendered()
    );
    for (directory, what) in [
        (execution_root.join("tasks"), "slot"),
        (execution_root.join("intents"), "intent"),
        (elsewhere, "registration in the linked directory"),
    ] {
        assert_eq!(
            std::fs::read_dir(&directory)
                .expect("a directory of the run")
                .count(),
            0,
            "the refused resume made no {what}"
        );
    }
    crate::workspace_manager::fixture::unlink_directory(&registry);
    let (_, mut resumed) = env
        .resume(
            "inc-2",
            RecordingRunner::new().answering(wide_responder(&tasks, &[])),
            crate::engine::topology::select::Ceiling::unlimited(),
        )
        .expect("once the link is gone the run resumes");
    let progress = drive(&mut resumed, None).expect("the resumed run completes");
    assert_eq!(outcome_of(&progress), RunOutcome::Complete);
}

#[cfg(unix)]
#[test]
fn a_relative_object_directory_refuses_derive_with_the_resumes_arguments() {
    let tasks = [WideTask::independent("alpha")];
    let Wide { run, env } = Wide::durable(
        "resume-relative-objects",
        &tasks,
        1,
        WidePlans::default(),
        RecordingRunner::new().answering(wide_responder(&tasks, &[])),
    );
    drop(run);
    let log = std::fs::read(&env.log).expect("the run's log");
    let execution_root = env.fixture.manager.execution_root().to_path_buf();
    let ended = crate::agent::proc::test_support::run_test_isolated(
        "engine::topology::coordinator::tests::relative_name_derive_boundary_child",
        &[
            ("GIT_OBJECT_DIRECTORY", std::ffi::OsStr::new("../objects")),
            (BOUNDARY_ROOT, env.fixture.root.as_os_str()),
        ],
        BOUND,
    );
    assert!(
        ended.status.is_some_and(|status| status.success()) && ended.stdout.contains("1 passed"),
        "{ended}"
    );
    assert_eq!(
        std::fs::read(&env.log).expect("the run's log"),
        log,
        "the refused `derive` left the run's log as it was"
    );
    for name in ["tasks", "intents"] {
        assert_eq!(
            std::fs::read_dir(execution_root.join(name))
                .expect("a directory of the run")
                .count(),
            0,
            "the refused `derive` made nothing in `{name}`"
        );
    }
    let (_, mut resumed) = env
        .resume(
            "inc-2",
            RecordingRunner::new().answering(wide_responder(&tasks, &[])),
            crate::engine::topology::select::Ceiling::unlimited(),
        )
        .expect("without the relative value the run resumes");
    let progress = drive(&mut resumed, None).expect("the resumed run completes");
    assert_eq!(outcome_of(&progress), RunOutcome::Complete);
}
