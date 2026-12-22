#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;
use crate::config::RunnerSelection;
use crate::workspace_manager::Refusal;

pub(super) fn runtime_holding_the_record() -> FakeRuntime {
    let runtime = FakeRuntime::new(ContainerTrace::default());
    runtime.add_image(IMAGE_ID, Some("sha256:2222"));
    runtime.tag(IMAGE_REF, IMAGE_ID);
    runtime.add_volume(VOLUME);
    runtime
}

#[derive(Debug, Default)]
pub(super) struct RecordingRunner {
    seen: Mutex<Vec<RunnerRequest>>,
    failing: Mutex<Option<String>>,
    filters: Mutex<bool>,
    edits: Mutex<bool>,
    per_task: Mutex<bool>,
}

impl RecordingRunner {
    pub(super) fn filtering() -> Self {
        let runner = Self::editing();
        *runner
            .filters
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = true;
        runner
    }

    pub(super) fn editing() -> Self {
        let runner = Self::default();
        *runner.edits.lock().unwrap_or_else(PoisonError::into_inner) = true;
        runner
    }

    pub(super) fn editing_per_task() -> Self {
        let runner = Self::editing();
        *runner
            .per_task
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = true;
        runner
    }

    pub(super) fn failing(program: &str) -> Self {
        let runner = Self::default();
        *runner
            .failing
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(program.to_owned());
        runner
    }

    pub(super) fn requests(&self) -> Vec<RunnerRequest> {
        self.seen
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

impl crate::runner::contract::tests::InlineRunner for RecordingRunner {
    fn run_inline(&self, request: &RunnerRequest) -> Result<ProcessOutput, RunnerError> {
        self.seen
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(request.clone());
        let failing = self
            .failing
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let code = if failing.as_deref() == Some(request.command.program.as_str()) {
            127
        } else {
            0
        };
        if code == 0
            && request.role == crate::runner::ExecutionRole::Implement
            && *self.edits.lock().unwrap_or_else(PoisonError::into_inner)
        {
            let per_task = *self.per_task.lock().unwrap_or_else(PoisonError::into_inner);
            let name = match (&request.invocation, per_task) {
                (crate::runner::InvocationId::Attempt { key, .. }, true) => {
                    format!("worker-k{}.txt", key.0)
                }
                _ => "worker.txt".to_owned(),
            };
            crate::workspace_manager::fixture::write_file(
                &request.workspace.join(name),
                b"the worker's edit\n",
            );
            if *self.filters.lock().unwrap_or_else(PoisonError::into_inner) {
                crate::workspace_manager::fixture::write_file(
                    &request.workspace.join(".gitattributes"),
                    b"* filter=upstroke-test\n",
                );
            }
        }
        Ok(ProcessOutput {
            code: Some(code),
            stdout: "1.2.3".to_owned(),
            stderr: String::new(),
            duration: Duration::from_millis(1),
            timed_out: false,
            output_limited: false,
        })
    }
}

pub(super) struct AlwaysCertifies;

impl RunnerPreflight for AlwaysCertifies {
    fn certify(&self, _policy: &RunnerPolicy) -> Result<(), UpstrokeError> {
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum RefShape {
    Direct,
    Symbolic,
    CheckedOut,
}

pub(super) struct RecordingRefs {
    log: PathBuf,
    shape: RefShape,
    at: Mutex<Option<String>>,
    created: Mutex<Vec<(String, String)>>,
    targets_read: Mutex<usize>,
    entered: Mutex<Vec<Vec<u8>>>,
}

impl RecordingRefs {
    pub(super) fn with_log(log: &Path, shape: RefShape, at: Option<String>) -> Self {
        Self {
            log: log.to_path_buf(),
            shape,
            at: Mutex::new(at),
            created: Mutex::new(Vec::new()),
            targets_read: Mutex::new(0),
            entered: Mutex::new(Vec::new()),
        }
    }

    pub(super) fn absent(fixture: &Fixture) -> Self {
        Self::with_log(&fixture.log(), RefShape::Direct, None)
    }

    pub(super) fn at(fixture: &Fixture, sha: &str) -> Self {
        Self::with_log(&fixture.log(), RefShape::Direct, Some(sha.to_owned()))
    }

    pub(super) fn shaped(fixture: &Fixture, shape: RefShape) -> Self {
        Self::with_log(&fixture.log(), shape, None)
    }

    pub(super) fn created(&self) -> Vec<(String, String)> {
        self.created
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub(super) fn target(&self) -> Option<String> {
        self.at
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub(super) fn targets_read(&self) -> usize {
        *self
            .targets_read
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn log_bytes_at_entries(&self) -> Vec<Vec<u8>> {
        self.entered
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub(super) fn log_kinds_at_entries(&self) -> Vec<Vec<String>> {
        self.log_bytes_at_entries()
            .iter()
            .map(|bytes| event_kinds(bytes))
            .collect()
    }
}

impl IntegrationRefs for RecordingRefs {
    fn assert_publishable(&self, refname: &str) -> Result<(), UpstrokeError> {
        match self.shape {
            RefShape::Direct => Ok(()),
            RefShape::Symbolic => Err(Refusal::SymbolicRef {
                refname: refname.to_owned(),
                target: "refs/heads/somebody-elses-branch".to_owned(),
            }
            .into()),
            RefShape::CheckedOut => Err(Refusal::CheckedOutRef {
                refname: refname.to_owned(),
                worktree: PathBuf::from("worktrees").join("alpha"),
            }
            .into()),
        }
    }

    fn direct_target(&self, refname: &str) -> Result<Option<String>, UpstrokeError> {
        *self
            .targets_read
            .lock()
            .unwrap_or_else(PoisonError::into_inner) += 1;
        if self.shape == RefShape::Symbolic {
            return Err(Refusal::SymbolicRef {
                refname: refname.to_owned(),
                target: "refs/heads/somebody-elses-branch".to_owned(),
            }
            .into());
        }
        Ok(self.target())
    }

    fn create_zero_old(
        &self,
        hooks: &mut dyn crate::workspace_manager::EffectHooks,
        refname: &str,
        new: &str,
    ) -> Result<(), UpstrokeError> {
        crate::workspace_manager::refuse_new(refname, new)?;
        let site = EffectSiteId::Ref(RefSite::CreateIntegration);
        self.entered
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(crate::util::read_file_bounded(&self.log).unwrap_or_default());
        injected(
            hooks.phase(site, HookPhase::Before),
            site,
            HookPhase::Before,
        )?;
        {
            let mut at = self.at.lock().unwrap_or_else(PoisonError::into_inner);
            if at.is_some() {
                return Err(UpstrokeError::Git {
                    message: format!("`{refname}` already exists; zero-old refuses"),
                });
            }
            *at = Some(new.to_owned());
        }
        self.created
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((refname.to_owned(), new.to_owned()));
        injected(hooks.phase(site, HookPhase::After), site, HookPhase::After)
    }
}

pub(super) fn injected(
    injection: Injection,
    site: EffectSiteId,
    phase: HookPhase,
) -> Result<(), UpstrokeError> {
    match injection {
        Injection::Proceed => Ok(()),
        Injection::Kill => std::process::abort(),
        Injection::Error => Err(UpstrokeError::Refused {
            message: format!("the `{site}` funnel was made to fail at its `{phase}` phase"),
        }),
    }
}

pub(super) fn container_selection() -> RunnerSelection {
    RunnerSelection {
        kind: RunnerKind::Container,
        image: Some(IMAGE_REF.to_owned()),
        credential_volumes: [(AGENT.to_owned(), VOLUME.to_owned())]
            .into_iter()
            .collect(),
        mounts: Vec::new(),
        from_config: true,
    }
}

pub(super) struct Given<'a> {
    pub(super) runtime: &'a dyn ContainerRuntime,
    pub(super) preflight: &'a dyn RunnerPreflight,
    pub(super) today: RunnerSelection,
    pub(super) inputs: FrozenInputs,
    pub(super) explicit_root: Option<PathBuf>,
    pub(super) refs: RecordingRefs,
}

impl<'a> Given<'a> {
    pub(super) fn healthy(
        fixture: &Fixture,
        runtime: &'a FakeRuntime,
        preflight: &'a dyn RunnerPreflight,
    ) -> Self {
        Self {
            runtime,
            preflight,
            today: container_selection(),
            inputs: fixture.inputs(),
            explicit_root: None,
            refs: RecordingRefs::absent(fixture),
        }
    }
}

pub(super) fn resume(
    fixture: &Fixture,
    harness: &Arc<Mutex<HookHarness>>,
    given: &Given<'_>,
) -> (Result<Recovered, UpstrokeError>, Vec<String>) {
    let (outcome, warnings) = resume_holding(fixture, harness, given);
    (outcome.map(|(recovered, _handle)| recovered), warnings)
}

pub(super) fn resume_holding(
    fixture: &Fixture,
    harness: &Arc<Mutex<HookHarness>>,
    given: &Given<'_>,
) -> (Result<(Recovered, RunHandle), UpstrokeError>, Vec<String>) {
    let mut hooks = HarnessTopologyHooks::new(Arc::clone(harness)).recording_durability();
    resume_with(fixture, &mut hooks, given)
}

pub(super) fn resume_with(
    fixture: &Fixture,
    hooks: &mut dyn TopologyHooks,
    given: &Given<'_>,
) -> (Result<(Recovered, RunHandle), UpstrokeError>, Vec<String>) {
    let liveness = FakeOwnerLiveness::new();
    let view = DisposableDirView::new(ContainerTrace::default());
    let incarnation = IncarnationId(RESUMER.to_owned());
    let manager = fixture.manager();
    let mut warnings = Vec::new();
    let past_bound = await_previous_incarnations_release(fixture);
    let outcome = fixture
        .derive(given.explicit_root.as_deref())
        .and_then(|root| {
            run_recovery_order(
                root,
                &ResumeSeams {
                    repo_root: &fixture.repo_root,
                    worktree_git_dir: &fixture.git_dir,
                    repo_key: &fixture.repo_key,
                    incarnation: &incarnation,
                    inputs: given.inputs.clone(),
                    today: &given.today,
                    runtime: given.runtime,
                    liveness: &liveness,
                    view: &view,
                    preflight: given.preflight,
                    refs: &given.refs,
                    manager: &manager,
                    clock: &Frozen,
                },
                hooks,
                &mut warnings,
            )
        })
        .map_err(|error| refusal_after_an_expired_wait(error, past_bound));
    (outcome, warnings)
}

// The test keeps the ordered record after individual hook families drop
// their handles. The mutex serializes each observation and each read of it.
pub(super) fn harness() -> Arc<Mutex<HookHarness>> {
    Arc::new(Mutex::new(HookHarness::new()))
}

pub(super) const REPAIR_MATERIALIZE: EffectSiteId =
    EffectSiteId::Object(ObjectSite::RepairMaterialize);

pub(super) fn first_observation(
    harness: &Arc<Mutex<HookHarness>>,
    site: EffectSiteId,
) -> Option<usize> {
    let seen = harness.lock().unwrap_or_else(PoisonError::into_inner);
    seen.coverage()
        .iter()
        .position(|observation| observation.site == site)
}

pub(super) fn message(error: &UpstrokeError) -> String {
    error.to_string()
}

pub(super) fn chain_to_census(
    fixture: &Fixture,
    harness: &Arc<Mutex<HookHarness>>,
    runtime: &dyn ContainerRuntime,
    incarnation: &IncarnationId,
) -> Result<ResumeCensused, UpstrokeError> {
    let mut hooks = HarnessTopologyHooks::new(Arc::clone(harness));
    chain_to_census_with(fixture, &mut hooks, runtime, incarnation)
}

pub(super) fn chain_to_census_with(
    fixture: &Fixture,
    hooks: &mut dyn TopologyHooks,
    runtime: &dyn ContainerRuntime,
    incarnation: &IncarnationId,
) -> Result<ResumeCensused, UpstrokeError> {
    let liveness = FakeOwnerLiveness::new();
    let view = DisposableDirView::new(ContainerTrace::default());
    let mut warnings = Vec::new();
    let root = fixture.derive(None)?;
    let locks = LocksHeld::take(root, &fixture.repo_root, &fixture.git_dir, hooks.rundir())?;
    let records = RecordsVerified::verify(locks, &fixture.repo_key)?;
    let log_path = records.locks().root().log_path();
    let committed = records.commit().run_started_sha256.clone();
    let prefix = crate::events::log::establish_stable_prefix(
        &log_path,
        fixture.inputs(),
        Some(&committed),
        &mut warnings,
        hooks.events(),
    )?;
    let barrier = BarrierHeld::from(records, prefix)?;
    ResumeCensused::census(
        barrier,
        &CensusSeams {
            incarnation,
            repo_root: &fixture.repo_root,
            repo_key: &fixture.repo_key,
            runtime,
            liveness: &liveness,
            view: &view,
        },
        hooks,
    )
}

pub(super) fn replayed(fixture: &Fixture) -> TopologyFold {
    replayed_with_events(fixture).0
}

pub(super) fn replayed_with_events(fixture: &Fixture) -> (TopologyFold, Vec<TopologyEvent>) {
    let bytes = fixture.log_bytes();
    let events = TopologyFold::parse_log(&bytes).expect("the log parses");
    let fold = TopologyFold::replay(fixture.inputs(), &events).expect("and folds");
    (fold, events)
}

#[track_caller]
pub(super) fn assert_log_replays_twice_equal(
    fixture: &Fixture,
    live: Option<&TopologyFold>,
    context: &str,
) {
    let events = TopologyFold::parse_log(&fixture.log_bytes())
        .unwrap_or_else(|error| panic!("{context}: the log parses: {error}"));
    let once = TopologyFold::replay(fixture.inputs(), &events)
        .unwrap_or_else(|error| panic!("{context}: the log replays: {error:?}"));
    let twice = TopologyFold::replay(fixture.inputs(), &events)
        .unwrap_or_else(|error| panic!("{context}: the log replays again: {error:?}"));
    assert_eq!(once.state(), twice.state(), "{context}: replay twice equal");
    if let Some(live) = live {
        assert_eq!(
            live.state(),
            once.state(),
            "{context}: the live fold and a replay of the log disagree"
        );
    }
}

pub(super) fn create_ref_entries(harness: &Arc<Mutex<HookHarness>>) -> u32 {
    harness
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .count(
            EffectSiteId::Ref(RefSite::CreateIntegration),
            HookPhase::Before,
        )
}

pub(super) fn cas_integration_entries(harness: &Arc<Mutex<HookHarness>>) -> u32 {
    harness
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .count(
            EffectSiteId::Ref(RefSite::CompareAndSwapIntegration),
            HookPhase::Before,
        )
}

pub(super) fn resume_with_real_refs(
    fixture: &Fixture,
    harness: &Arc<Mutex<HookHarness>>,
) -> Result<(Recovered, RunHandle), UpstrokeError> {
    let mut hooks = HarnessTopologyHooks::new(Arc::clone(harness)).recording_durability();
    resume_with_real_refs_hooked(fixture, &mut hooks)
}

pub(super) fn resume_with_real_refs_hooked(
    fixture: &Fixture,
    hooks: &mut dyn TopologyHooks,
) -> Result<(Recovered, RunHandle), UpstrokeError> {
    resume_as(fixture, RESUMER, &runtime_holding_the_record(), hooks)
}

pub(super) fn resume_as(
    fixture: &Fixture,
    incarnation: &str,
    runtime: &dyn ContainerRuntime,
    hooks: &mut dyn TopologyHooks,
) -> Result<(Recovered, RunHandle), UpstrokeError> {
    resume_as_certified_by(fixture, incarnation, runtime, &AlwaysCertifies, hooks)
}

pub(super) fn resume_as_certified_by(
    fixture: &Fixture,
    incarnation: &str,
    runtime: &dyn ContainerRuntime,
    preflight: &dyn RunnerPreflight,
    hooks: &mut dyn TopologyHooks,
) -> Result<(Recovered, RunHandle), UpstrokeError> {
    let liveness = FakeOwnerLiveness::new();
    let view = DisposableDirView::new(ContainerTrace::default());
    let incarnation = IncarnationId(incarnation.to_owned());
    let manager = fixture.manager();
    let mut warnings = Vec::new();
    let past_bound = await_previous_incarnations_release(fixture);
    let root = fixture.derive(None)?;
    run_recovery_order(
        root,
        &ResumeSeams {
            repo_root: &fixture.repo_root,
            worktree_git_dir: &fixture.git_dir,
            repo_key: &fixture.repo_key,
            incarnation: &incarnation,
            inputs: fixture.inputs(),
            today: &container_selection(),
            runtime,
            liveness: &liveness,
            view: &view,
            preflight,
            refs: &manager,
            manager: &manager,
            clock: &Frozen,
        },
        hooks,
        &mut warnings,
    )
    .map_err(|error| refusal_after_an_expired_wait(error, past_bound))
}

pub(super) fn resume_holding_manager(
    fixture: &Fixture,
    manager: &crate::workspace_manager::WorkspaceManager,
    hooks: &mut dyn TopologyHooks,
) -> Result<(Recovered, RunHandle), UpstrokeError> {
    let liveness = FakeOwnerLiveness::new();
    let view = DisposableDirView::new(ContainerTrace::default());
    let incarnation = IncarnationId(RESUMER.to_owned());
    let runtime = runtime_holding_the_record();
    let refs = RecordingRefs::absent(fixture);
    let mut warnings = Vec::new();
    let past_bound = await_previous_incarnations_release(fixture);
    let root = fixture.derive(None)?;
    run_recovery_order(
        root,
        &ResumeSeams {
            repo_root: &fixture.repo_root,
            worktree_git_dir: &fixture.git_dir,
            repo_key: &fixture.repo_key,
            incarnation: &incarnation,
            inputs: fixture.inputs(),
            today: &container_selection(),
            runtime: &runtime,
            liveness: &liveness,
            view: &view,
            preflight: &AlwaysCertifies,
            refs: &refs,
            manager,
            clock: &Frozen,
        },
        hooks,
        &mut warnings,
    )
    .map_err(|error| refusal_after_an_expired_wait(error, past_bound))
}

pub(super) struct FixedIds;

impl crate::engine::topology::seams::IdSource for FixedIds {
    fn run_id(&self) -> String {
        RUN_ID.to_owned()
    }

    fn incarnation(&self) -> crate::topology::events::IncarnationId {
        crate::topology::events::IncarnationId("inc-fixed".to_owned())
    }

    fn pid(&self) -> u32 {
        4242
    }

    fn question_id(&self) -> crate::ir::QuestionId {
        crate::ir::QuestionId("q-park-fixed".to_owned())
    }
}

#[derive(Default)]
pub(super) struct CountingIds {
    questions: AtomicU32,
}

impl crate::engine::topology::seams::IdSource for CountingIds {
    fn run_id(&self) -> String {
        FixedIds.run_id()
    }

    fn incarnation(&self) -> crate::topology::events::IncarnationId {
        FixedIds.incarnation()
    }

    fn pid(&self) -> u32 {
        FixedIds.pid()
    }

    fn question_id(&self) -> crate::ir::QuestionId {
        let minted = self.questions.fetch_add(1, Ordering::SeqCst) + 1;
        crate::ir::QuestionId(format!("q-counted-{minted}"))
    }
}

pub(super) fn durable_kinds(fixture: &Fixture) -> Vec<String> {
    TopologyFold::parse_log(&fixture.log_bytes())
        .expect("the log parses")
        .iter()
        .map(|event| event.body.kind().to_owned())
        .collect()
}

#[derive(Default)]
pub(super) struct RecordingSleeper {
    slept: std::sync::Mutex<Vec<Duration>>,
}

impl crate::interaction::Sleeper for RecordingSleeper {
    fn sleep(&self, duration: Duration) {
        self.slept
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(duration);
    }
}

pub(super) fn progress_shape(step: &Result<Progress, UpstrokeError>) -> String {
    match step {
        Ok(Progress::Settled { key, accepted, .. }) => format!("settled(k{}, {accepted})", key.0),
        Ok(Progress::Integrated { key, sequence, .. }) => {
            format!("integrated(k{}, s{})", key.0, sequence.0)
        }
        Ok(Progress::Answered { key, declined, .. }) => {
            format!("answered(k{}, declined {declined})", key.0)
        }
        Ok(Progress::Finished {
            outcome,
            closed,
            report_written,
            execution_root_removed,
        }) => {
            format!("finished({outcome:?}, {closed}, {report_written}, {execution_root_removed})")
        }
        Ok(other) => format!("{other:?}"),
        Err(error) if error.to_string().contains("already finished as") => {
            "refused(finished)".to_owned()
        }
        Err(error) => format!("error({error})"),
    }
}
