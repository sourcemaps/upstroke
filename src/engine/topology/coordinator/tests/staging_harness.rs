#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

pub(in super::super) type FAct = Box<dyn FnMut()>;

pub(in super::super) type FFoldAct = (fn(&TopologyEventBody) -> bool, FAct);

pub(in super::super) type FSharedAct = Arc<dyn Fn() + Send + Sync>;

pub(in super::super) type FKept = Arc<std::sync::Mutex<Option<BTreeMap<PathBuf, Vec<u8>>>>>;

pub(in super::super) type FSite = crate::topology::effects::EffectSiteId;

pub(in super::super) type FPhase = crate::topology::effects::HookPhase;

pub(in super::super) const F_PICK: FSite =
    FSite::Object(crate::topology::effects::ObjectSite::ProposalCherryPick);

pub(in super::super) const F_WRITE_TREE: FSite =
    FSite::Object(crate::topology::effects::ObjectSite::CandidateWriteTree);

pub(in super::super) struct FEffects {
    pub(in super::super) effects: crate::workspace_manager::HarnessEffects,
    pub(in super::super) at_phase: Vec<(FSite, FPhase, FAct)>,
    pub(in super::super) before_access:
        Vec<(FSite, FPhase, crate::workspace_manager::fixture::AccessAct)>,
    pub(in super::super) planting: Option<crate::workspace_manager::fixture::AccessPlanting>,
    pub(in super::super) fail_at: Option<(FSite, FPhase)>,
}

impl crate::workspace_manager::EffectHooks for FEffects {
    fn phase(&mut self, site: FSite, phase: FPhase) -> crate::topology::effects::Injection {
        let answer = self.effects.phase(site, phase);
        if let Some(index) = self
            .at_phase
            .iter()
            .position(|(at, when, _)| *at == site && *when == phase)
        {
            let (_, _, mut act) = self.at_phase.remove(index);
            act();
        }
        if let Some(index) = self
            .before_access
            .iter()
            .position(|(at, when, _)| *at == site && *when == phase)
        {
            let (_, _, act) = self.before_access.remove(index);
            self.planting = Some(crate::workspace_manager::fixture::before_registry_access(
                1, act,
            ));
        }
        if self.fail_at == Some((site, phase)) {
            self.fail_at = None;
            return crate::topology::effects::Injection::Error;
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

pub(in super::super) struct FHooks {
    pub(in super::super) inner: crate::engine::topology::seams::HarnessTopologyHooks,
    pub(in super::super) effects: FEffects,
    pub(in super::super) on_fold: Vec<FFoldAct>,
}

impl FHooks {
    pub(in super::super) fn over(wide: &Wide) -> Self {
        Self {
            inner: wide.env.hooks(),
            effects: FEffects {
                effects: crate::workspace_manager::HarnessEffects::new(Arc::clone(
                    &wide.env.harness,
                )),
                at_phase: Vec::new(),
                before_access: Vec::new(),
                planting: None,
                fail_at: None,
            },
            on_fold: Vec::new(),
        }
    }
}

impl TopologyHooks for FHooks {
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

    fn folded(&mut self, fold: &TopologyFold, events: &[TopologyEvent]) {
        self.inner.folded(fold, events);
        for event in events {
            if let Some(index) = self.on_fold.iter().position(|(when, _)| when(&event.body)) {
                let (_, mut act) = self.on_fold.remove(index);
                act();
            }
        }
    }
}

pub(in super::super) fn f_entry_of(checkout: &std::path::Path) -> PathBuf {
    let pointer =
        std::fs::read_to_string(checkout.join(".git")).expect("the checkout's .git pointer");
    PathBuf::from(
        pointer
            .trim()
            .strip_prefix("gitdir:")
            .expect("a gitdir pointer")
            .trim(),
    )
}

pub(in super::super) fn f_only_checkout_under(namespace: &std::path::Path) -> PathBuf {
    let mut found: Vec<PathBuf> = std::fs::read_dir(namespace)
        .expect("a slot namespace")
        .map(|entry| entry.expect("an entry").path())
        .filter(|path| path.is_dir())
        .collect();
    assert_eq!(
        found.len(),
        1,
        "one checkout under {}: {found:?}",
        namespace.display()
    );
    found.pop().expect("one checkout")
}

pub(in super::super) fn f_verification_started_of_gamma(
    events: &[TopologyEvent],
) -> Vec<SequenceId> {
    events
        .iter()
        .filter_map(|event| match &event.body {
            TopologyEventBody::MergeVerificationStarted { data }
                if data.candidate.key == TaskKey(2) =>
            {
                Some(data.sequence)
            }
            _ => None,
        })
        .collect()
}

pub(in super::super) fn f_registry_refused(
    result: Result<Progress, UpstrokeError>,
    words: &[&str],
    wide: &Wide,
) {
    match result {
        Err(UpstrokeError::RegistryRefused { message }) => {
            for word in words {
                assert!(
                    message.contains(word),
                    "a refusal naming `{word}`: {message}"
                );
            }
        }
        other => panic!(
            "a registry refusal, not {other:?}: {:?}",
            kinds_of(&wide.env.durable_events())
        ),
    }
}

pub(in super::super) fn f_step_to_error(
    run: &mut crate::engine::topology::run::TopologyRun,
    seams: &crate::engine::topology::run::RunSeams<'_>,
    hooks: &mut dyn TopologyHooks,
) -> Result<Progress, UpstrokeError> {
    let mut steps = 0_u32;
    loop {
        steps += 1;
        assert!(steps < 200, "the width-1 loop did not end");
        match run.step(seams, hooks) {
            Ok(progress @ Progress::Finished { .. }) => return Ok(progress),
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
}

pub(in super::super) fn f_finish(mut wide: Wide, incarnation: &str, tasks: &[WideTask]) -> Wide {
    let (_, mut resumed) = wide
        .resume(
            incarnation,
            holding(tasks, &[]),
            crate::engine::topology::select::Ceiling::unlimited(),
        )
        .expect("the next process resumes");
    let runner = Arc::clone(&resumed.env.runner);
    let mut scheduler = Scheduler::first(&runner);
    let progress = drive(&mut resumed, Some(&mut scheduler)).expect("the resumed run ends");
    drop(scheduler);
    assert!(
        matches!(progress, Progress::Finished { .. }),
        "{progress:?}"
    );
    wide = resumed;
    wide
}

pub(in super::super) fn f_interrupted_and_verified_again(resumed: &Wide, refused: SequenceId) {
    let events = resumed.env.durable_events();
    assert!(
        events.iter().any(|event| matches!(
            &event.body,
            TopologyEventBody::MergeVerificationInterrupted { data } if data.sequence == refused
        )),
        "the next resume settles the refused verification interrupted: {:?}",
        kinds_of(&events)
    );
    let started = f_verification_started_of_gamma(&events);
    assert!(
        started.iter().any(|sequence| *sequence != refused),
        "and verifies gamma again under a new sequence: {started:?}"
    );
    assert_eq!(
        count(&events, "merge_verification_unavailable"),
        0,
        "no deferral is spent: {:?}",
        kinds_of(&events)
    );
}

pub(in super::super) type FCheckoutAct = Box<dyn Fn(&std::path::Path) + Send + Sync>;

pub(in super::super) struct FPolicy {
    pub(in super::super) namespace: &'static str,
    pub(in super::super) act: FCheckoutAct,
    pub(in super::super) once: bool,
    pub(in super::super) acted: std::sync::atomic::AtomicBool,
    pub(in super::super) calls: Arc<std::sync::atomic::AtomicUsize>,
}

impl FPolicy {
    pub(in super::super) fn acting(namespace: &'static str, act: FCheckoutAct) -> Self {
        Self {
            namespace,
            act,
            once: true,
            acted: std::sync::atomic::AtomicBool::new(false),
            calls: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
        }
    }
}

impl crate::engine::topology::attempt::ReviewInputPolicy for FPolicy {
    fn problem(
        &self,
        worktree: &std::path::Path,
        tree: &str,
    ) -> Result<Option<String>, UpstrokeError> {
        self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let here = worktree
            .parent()
            .and_then(std::path::Path::file_name)
            .is_some_and(|name| name == self.namespace);
        if here && !(self.once && self.acted.swap(true, std::sync::atomic::Ordering::SeqCst)) {
            (self.act)(worktree);
        }
        <crate::engine::attempt::LegacyReviewInputPolicy as crate::engine::topology::attempt::ReviewInputPolicy>::problem(
            &crate::engine::attempt::LegacyReviewInputPolicy,
            worktree,
            tree,
        )
    }
}

pub(in super::super) fn f_keep_the_store(wide: &Wide) {
    let keeper = wide.env.fixture.root.join("f-store-keeper");
    crate::workspace_manager::fixture::git(
        &wide.env.fixture.base,
        &[
            "worktree",
            "add",
            "-q",
            "--detach",
            keeper.to_str().expect("a fixture path is UTF-8"),
            &wide.env.fixture.head,
        ],
    );
}

pub(in super::super) fn f_one_task() -> [WideTask; 1] {
    [WideTask::independent("alpha")]
}

pub(in super::super) fn f_prune_own_entry(checkout: &std::path::Path) {
    let entry = f_entry_of(checkout);
    let common = entry
        .parent()
        .and_then(std::path::Path::parent)
        .expect("an entry of a registration store")
        .to_path_buf();
    let pointer = checkout.join(".git");
    let bytes = std::fs::read(&pointer).expect("the checkout's .git");
    crate::workspace_manager::fixture::remove_file(&pointer);
    crate::workspace_manager::fixture::git(&common, &["worktree", "prune", "--expire=now"]);
    crate::workspace_manager::fixture::write_file(&pointer, &bytes);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in super::super) enum FSubject {
    Attempt,
    Verification,
}

pub(in super::super) type FGate = Arc<dyn Fn(&std::path::Path) -> i32 + Send + Sync>;

pub(in super::super) fn f_gate_responder(
    tasks: &[WideTask],
    subject: FSubject,
    gate: FGate,
) -> crate::engine::topology::scaffold::Responder {
    let base = wide_responder(tasks, &[]);
    let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
    Box::new(move |request: &crate::runner::RunnerRequest| {
        let ours = matches!(
            (&request.invocation, subject),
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
        );
        if ours && !done.swap(true, std::sync::atomic::Ordering::SeqCst) {
            let code = gate(&request.workspace);
            return Ok(crate::engine::topology::scaffold::exited(
                code,
                format!("the stub gate exited {code}\n"),
            ));
        }
        base(request)
    })
}

pub(in super::super) fn f_exit_of(output: &std::process::Output) -> i32 {
    output.status.code().unwrap_or(128)
}

pub(in super::super) fn f_construct(name: Option<&'static str>, snapshot: &std::path::Path) {
    match name {
        Some(name) => {
            crate::workspace_manager::fixture::remove_file(&f_entry_of(snapshot).join(name));
        }
        None => f_prune_own_entry(snapshot),
    }
}

pub(in super::super) fn f_rev_parse_gate(name: Option<&'static str>) -> FGate {
    Arc::new(move |snapshot| {
        f_construct(name, snapshot);
        f_exit_of(&crate::workspace_manager::fixture::git_out(
            snapshot,
            &["rev-parse", "--verify", "HEAD"],
        ))
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in super::super) enum FAnswer {
    Unavailable,
    Pass,
    MiscountedPass,
}

pub(in super::super) struct FReviewStub {
    pub(in super::super) subject: FSubject,
    pub(in super::super) at_pass: u32,
    pub(in super::super) prune: bool,
    pub(in super::super) answer: FAnswer,
}

impl FReviewStub {
    pub(in super::super) fn is_target(
        &self,
        invocations: &crate::review::ReviewInvocations,
    ) -> bool {
        match (&invocations.pass, self.subject) {
            (
                InvocationId::Attempt {
                    role: AttemptRole::ReviewPass(pass),
                    ..
                },
                FSubject::Attempt,
            )
            | (
                InvocationId::Sequence {
                    role: crate::runner::invocation::SequenceRole::ReviewPass(pass),
                    ..
                },
                FSubject::Verification,
            ) => *pass == self.at_pass,
            _ => false,
        }
    }
}

impl crate::engine::topology::attempt::ReviewPasses for FReviewStub {
    fn run(
        &self,
        cx: &crate::review::ReviewCx<'_>,
        runner: &dyn crate::runner::Runner,
        invocations: &crate::review::ReviewInvocations,
    ) -> Result<crate::review::ReviewOutcome, UpstrokeError> {
        if !self.is_target(invocations) {
            return <crate::engine::attempt::LegacyReviewPasses as crate::engine::topology::attempt::ReviewPasses>::run(
                &crate::engine::attempt::LegacyReviewPasses,
                cx,
                runner,
                invocations,
            );
        }
        if self.prune {
            f_prune_own_entry(cx.workspace);
        }
        Ok(crate::review::ReviewOutcome {
            result: match self.answer {
                FAnswer::Unavailable => crate::review::ReviewResult::Unavailable {
                    status: crate::ir::OutcomeStatus::AgentError,
                    detail: "the stub reviewer is unavailable".to_owned(),
                    limit_message: None,
                },
                FAnswer::Pass | FAnswer::MiscountedPass => {
                    crate::review::ReviewResult::Judged(crate::ir::Verdict {
                        pass: true,
                        reasons: Vec::new(),
                        required_changes: Vec::new(),
                        needs_human: false,
                    })
                }
            },
            cost_usd: Some(0.25),
            invocations: u32::from(self.answer == FAnswer::MiscountedPass),
            transcript: PathBuf::new(),
            never_started: false,
        })
    }
}

pub(in super::super) fn f_tasks_of(subject: FSubject, writes: &str) -> Vec<WideTask> {
    match subject {
        FSubject::Attempt => vec![WideTask::hinted("alpha", &["src/alpha/"], writes)],
        FSubject::Verification => vec![
            WideTask::independent("beta"),
            WideTask::independent("alpha"),
            WideTask::hinted("gamma", &["src/gamma/"], writes),
        ],
    }
}

pub(in super::super) fn f_two_reviewers() -> WidePlans {
    WidePlans {
        reviewers: 2,
        verify_reviewers: 2,
        ..WidePlans::default()
    }
}

pub(in super::super) fn f_files(root: &std::path::Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut files = BTreeMap::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(directory) = pending.pop() {
        for entry in std::fs::read_dir(&directory).expect("list a kept directory") {
            let path = entry.expect("an entry").path();
            if path.is_dir() {
                pending.push(path);
            } else {
                let bytes = std::fs::read(&path).expect("a kept file");
                files.insert(
                    path.strip_prefix(root)
                        .expect("under the root")
                        .to_path_buf(),
                    bytes,
                );
            }
        }
    }
    files
}

pub(in super::super) fn f_open_generation_left(tag: &str) -> Wide {
    let tasks = f_one_task();
    let mut wide = Wide::durable(
        tag,
        &tasks,
        1,
        WidePlans::default(),
        RecordingRunner::new().answering(wide_responder(&tasks, &[])),
    );
    f_keep_the_store(&wide);
    let mut first = FHooks::over(&wide);
    first.effects.fail_at = Some((
        FSite::Worktree(crate::topology::effects::WorktreeSite::Add),
        FPhase::After,
    ));
    let seams = wide.env.seams();
    let ended = f_step_to_error(&mut wide.run, &seams, &mut first);
    drop(first);
    assert!(
        ended.is_err(),
        "the dispatch's add ends the command after its event"
    );
    assert_eq!(
        kinds_of(&wide.env.durable_events()).last(),
        Some(&"task_dispatched"),
        "an open generation, before its first attempt"
    );
    wide
}
