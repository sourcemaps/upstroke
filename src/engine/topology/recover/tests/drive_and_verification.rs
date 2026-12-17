#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

#[derive(Default)]
pub(super) struct DriveSeams {
    pub(super) gate_fails: Option<crate::error::ProcessFate>,
    pub(super) review_fails: Option<crate::error::ProcessFate>,
    pub(super) gate_times_out: bool,
    pub(super) gate_exit_code: Option<i32>,
    pub(super) input_rejected: bool,
    pub(super) input_git_error: bool,
    pub(super) review_needs_human: bool,
    pub(super) review_cost_usd: Option<f64>,
    pub(super) run_ceiling_usd: Option<f64>,
    pub(super) answer: Option<crate::ir::Answer>,
    /// Which read of the answer source delivers `answer`; the other refuses
    /// or reports nobody there, so a test says which ingestion path it
    /// exercises and the other cannot stand in for it.
    pub(super) answer_delivery: AnswerDelivery,
    /// `RunSeams::halts_run`: a declined question halts the run.
    pub(super) halts_run: bool,
    /// Answers come from the run directory's `answers/` through the production
    /// `EventLogAnswers` with a zero wait, not from `answer`.
    pub(super) answers_from_run_dir: bool,
    pub(super) counting_question_ids: bool,
}

/// How [`DrivenAnswers`] delivers the seam's answer. PR #249's refusals
/// review found the mock answering `poll` and `resolve` alike, so removing
/// the pre-step ingestion (M4), replacing the non-blocking poll with the
/// blocking resolve (M5) and restoring PR8's hard-block refusal (M11) each
/// passed every topology test: either path satisfied the same assertions.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum AnswerDelivery {
    /// The answer is already delivered: `poll` returns it, and the blocking
    /// `resolve` is a refusal — it must never be reached while other work
    /// is runnable, and a test that gets its answer this way proves the
    /// non-blocking path carried it.
    #[default]
    Polled,
    /// Terminal-style: `poll` finds nobody there and `resolve` — the hard
    /// block's prompt — delivers the answer, so a test that gets its answer
    /// this way proves the hard block ingests it.
    Blocking,
}

pub(super) struct Driven {
    pub(super) progress: Vec<Result<crate::engine::topology::run::Progress, UpstrokeError>>,
    pub(super) implementers: Vec<PassBinding>,
    pub(super) reviewer_models: Vec<String>,
    pub(super) gate_heads: Vec<(crate::runner::InvocationId, Option<String>)>,
    pub(super) runs: Vec<DrivenRun>,
    pub(super) spend_before: f64,
    pub(super) spend_after: f64,
    pub(super) invocations_balance: bool,
    pub(super) entitlements_held: u32,
    pub(super) reservations_cancelled: u32,
    pub(super) transaction_open: bool,
    pub(super) pipeline_held: usize,
    pub(super) log: Vec<TopologyEvent>,
}

struct DrivenPlans<'a> {
    frozen: crate::engine::assembly::FrozenPlans<'a>,
    implementers: std::cell::RefCell<Vec<PassBinding>>,
}

impl crate::engine::topology::attempt::AttemptPlans for DrivenPlans<'_> {
    fn inputs(
        &self,
        request: &crate::engine::topology::attempt::InputsRequest<'_>,
    ) -> Result<crate::engine::topology::attempt::ReviewInputs, UpstrokeError> {
        self.frozen.inputs(request)
    }

    fn pool_for(&self, agent: &str) -> Option<String> {
        self.frozen.pool_for(agent)
    }

    fn plan(
        &self,
        request: &crate::engine::topology::attempt::PlanRequest<'_>,
    ) -> Result<crate::engine::topology::attempt::AttemptPlan, UpstrokeError> {
        self.frozen.plan(request)
    }

    fn verification(
        &self,
        request: &crate::engine::topology::attempt::VerificationRequest<'_>,
    ) -> Result<crate::engine::topology::attempt::VerificationPlan, UpstrokeError> {
        self.implementers
            .borrow_mut()
            .push(request.implementer.clone());
        self.frozen.verification(request)
    }
}

struct DrivenReviews {
    needs_human: bool,
    cost_usd: Option<f64>,
    models: Mutex<Vec<String>>,
}

impl crate::engine::topology::attempt::ReviewPasses for DrivenReviews {
    fn run(
        &self,
        cx: &crate::review::ReviewCx<'_>,
        runner: &dyn Runner,
        invocations: &crate::review::ReviewInvocations,
    ) -> Result<crate::review::ReviewOutcome, UpstrokeError> {
        self.models
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(cx.profile.model.clone());
        let request = crate::runner::review_request(
            CommandSpec::new(cx.adapter.id()).arg("--review"),
            cx.workspace.to_path_buf(),
            crate::runner::AgentId::new(cx.adapter.id()),
            cx.timeout,
            invocations.pass.clone(),
        );
        if let Err(error) = runner.run_blocking(&request) {
            if error.fate.is_unresolved() {
                return Err(error.into());
            }
            let never_started = matches!(error.fate, crate::error::ProcessFate::NeverStarted);
            return Ok(crate::review::ReviewOutcome {
                result: crate::review::ReviewResult::Unavailable {
                    status: crate::ir::OutcomeStatus::AgentError,
                    detail: format!("review process failed: {error}"),
                    limit_message: None,
                },
                cost_usd: None,
                invocations: 0,
                transcript: PathBuf::from("driven-review"),
                never_started,
            });
        }
        Ok(crate::review::ReviewOutcome {
            result: crate::review::ReviewResult::Judged(crate::ir::Verdict {
                pass: !self.needs_human,
                reasons: if self.needs_human {
                    vec!["a person must decide this integration".to_owned()]
                } else {
                    Vec::new()
                },
                required_changes: Vec::new(),
                needs_human: self.needs_human,
            }),
            cost_usd: self.cost_usd,
            invocations: 1,
            transcript: PathBuf::from("driven-review"),
            never_started: false,
        })
    }
}

#[derive(Debug, Clone)]
pub(super) struct DrivenRun {
    pub(super) invocation: crate::runner::InvocationId,
    pub(super) role: crate::runner::ExecutionRole,
    pub(super) workspace: PathBuf,
    pub(super) head: Option<String>,
    pub(super) checkout: BTreeMap<String, String>,
}

fn checkout_of(workspace: &Path) -> BTreeMap<String, String> {
    let listed = crate::workspace_manager::fixture::git_out(workspace, &["ls-files"]);
    if !listed.status.success() {
        return BTreeMap::new();
    }
    String::from_utf8_lossy(&listed.stdout)
        .lines()
        .filter_map(|name| {
            std::fs::read_to_string(workspace.join(name))
                .ok()
                .map(|content| (name.to_owned(), content))
        })
        .collect()
}

pub(super) struct DrivenRunner {
    fails: Option<crate::error::ProcessFate>,
    review_fails: Option<crate::error::ProcessFate>,
    times_out: bool,
    exit_code: i32,
    runs: Mutex<Vec<DrivenRun>>,
}

impl DrivenRunner {
    pub(super) fn runs(&self) -> Vec<DrivenRun> {
        self.runs
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

impl crate::runner::contract::tests::InlineRunner for DrivenRunner {
    fn run_inline(&self, request: &RunnerRequest) -> Result<ProcessOutput, RunnerError> {
        let head = {
            let output = crate::workspace_manager::fixture::git_out(
                &request.workspace,
                &["rev-parse", "--verify", "--quiet", "HEAD"],
            );
            output
                .status
                .success()
                .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
        };
        self.runs
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(DrivenRun {
                invocation: request.invocation.clone(),
                role: request.role.clone(),
                workspace: request.workspace.clone(),
                head,
                checkout: checkout_of(&request.workspace),
            });
        let fate = self.fails.or_else(|| {
            (request.role == crate::runner::ExecutionRole::Review)
                .then_some(self.review_fails)
                .flatten()
        });
        if let Some(fate) = fate {
            return Err(RunnerError::new(
                &request.invocation,
                fate,
                UpstrokeError::Io {
                    path: PathBuf::from("missing-gate-executable"),
                    source: std::io::Error::from(std::io::ErrorKind::NotFound),
                },
            ));
        }
        Ok(ProcessOutput {
            code: if self.times_out {
                None
            } else {
                Some(self.exit_code)
            },
            stdout: String::new(),
            stderr: String::new(),
            duration: Duration::from_millis(1),
            timed_out: self.times_out,
            output_limited: false,
        })
    }
}

struct DrivenPolicy {
    reject: bool,
    git_error: bool,
}

impl crate::engine::topology::attempt::ReviewInputPolicy for DrivenPolicy {
    fn problem(&self, worktree: &Path, tree: &str) -> Result<Option<String>, UpstrokeError> {
        if self.git_error {
            crate::workspace_manager::fixture::write_file(
                &worktree_git_dir(worktree).join("index"),
                b"a corrupt index",
            );
            return crate::workspace::Workspace::open(worktree)?
                .review_input_problem_for_tree(tree);
        }
        Ok(self
            .reject
            .then(|| "the proposed tree has opaque review inputs".to_owned()))
    }
}

struct DrivenAnswers {
    answer: Option<crate::ir::Answer>,
    delivery: AnswerDelivery,
}

impl crate::interaction::AnswerSource for DrivenAnswers {
    fn id(&self) -> &'static str {
        "driven"
    }

    fn resolve(&self, question: &crate::ir::Question) -> Result<crate::ir::Answer, UpstrokeError> {
        match (self.delivery, &self.answer) {
            (AnswerDelivery::Blocking, answer) => {
                Ok(answer.clone().unwrap_or(crate::ir::Answer::Unanswered))
            }
            (AnswerDelivery::Polled, None) => Ok(crate::ir::Answer::Unanswered),
            (AnswerDelivery::Polled, Some(_)) => Err(UpstrokeError::Refused {
                message: format!(
                    "the blocking resolver was asked {} while a delivered answer was there to \
                     poll: the hard block ran where the non-blocking ingestion should have",
                    question.id
                ),
            }),
        }
    }

    fn poll(&self, _question: &crate::ir::Question) -> Result<crate::ir::Answer, UpstrokeError> {
        match self.delivery {
            AnswerDelivery::Polled => {
                Ok(self.answer.clone().unwrap_or(crate::ir::Answer::Unanswered))
            }
            AnswerDelivery::Blocking => Ok(crate::ir::Answer::Unanswered),
        }
    }
}

pub(super) fn drive(fixture: &Fixture, seams: &DriveSeams, steps: usize) -> Driven {
    let mut hooks = HarnessTopologyHooks::new(harness());
    drive_hooked(fixture, seams, steps, &mut hooks)
}

pub(super) fn drive_hooked(
    fixture: &Fixture,
    seams: &DriveSeams,
    steps: usize,
    hooks: &mut dyn TopologyHooks,
) -> Driven {
    let runner = driven_runner(seams);
    let mut driven = drive_with(fixture, seams, steps, &runner, hooks);
    let runs = runner.runs();
    driven.gate_heads = runs
        .iter()
        .filter(|run| run.role == crate::runner::ExecutionRole::Gate)
        .map(|run| (run.invocation.clone(), run.head.clone()))
        .collect();
    driven.runs = runs;
    driven
}

pub(super) struct SnapshotRemovalObserver {
    pub(super) log: PathBuf,
    pub(super) last_event_at_removal: Vec<String>,
}

impl crate::workspace_manager::EffectHooks for SnapshotRemovalObserver {
    fn phase(&mut self, site: EffectSiteId, phase: HookPhase) -> Injection {
        if site == EffectSiteId::Snapshot(crate::topology::effects::SnapshotSite::Remove)
            && phase == HookPhase::Before
        {
            let last = std::fs::read(&self.log)
                .ok()
                .and_then(|bytes| TopologyFold::parse_log(&bytes).ok())
                .and_then(|events| events.last().map(|event| event.body.kind().to_owned()))
                .unwrap_or_default();
            self.last_event_at_removal.push(last);
        }
        Injection::Proceed
    }

    fn refusal_cause(&self) -> Option<String> {
        None
    }
}

pub(super) struct SnapshotOrderHooks {
    pub(super) rest: HarnessTopologyHooks,
    pub(super) effects: SnapshotRemovalObserver,
}

impl TopologyHooks for SnapshotOrderHooks {
    fn effects(&mut self) -> &mut dyn crate::workspace_manager::EffectHooks {
        &mut self.effects
    }

    fn rundir(&mut self) -> &mut dyn rundir::RunDirHooks {
        self.rest.rundir()
    }

    fn events(&mut self) -> &mut dyn crate::events::log::EventHooks {
        self.rest.events()
    }

    fn container(&mut self) -> &mut dyn crate::runner::container::ContainerHooks {
        self.rest.container()
    }

    fn spawn(&mut self) -> &mut dyn crate::agent::proc::SpawnHooks {
        self.rest.spawn()
    }
}

pub(super) fn drive_with(
    fixture: &Fixture,
    seams: &DriveSeams,
    steps: usize,
    runner: &dyn Runner,
    hooks: &mut dyn TopologyHooks,
) -> Driven {
    drive_as(
        fixture,
        RESUMER,
        &runtime_holding_the_record(),
        seams,
        steps,
        runner,
        hooks,
    )
}

pub(super) fn driven_runner(seams: &DriveSeams) -> DrivenRunner {
    DrivenRunner {
        fails: seams.gate_fails,
        review_fails: seams.review_fails,
        times_out: seams.gate_times_out,
        exit_code: seams.gate_exit_code.unwrap_or(0),
        runs: Mutex::new(Vec::new()),
    }
}

pub(super) fn plant_live(
    fixture: &Fixture,
    handle: &mut RunHandle,
    bodies: Vec<TopologyEventBody>,
    hooks: &mut dyn TopologyHooks,
) {
    use crate::engine::topology::emit::{EmitState, RunIdentity, emit};
    use crate::engine::topology::identity::Reservations;
    let identity = RunIdentity {
        run_id: RUN_ID.to_owned(),
        inputs: fixture.inputs(),
        committed_first_line_sha256: Some(handle.committed_first_line_sha256.clone()),
    };
    let mut reservations = Reservations::new();
    let mut warnings = Vec::new();
    for body in bodies {
        let kind = body.kind().to_owned();
        let mut state = EmitState {
            fold: &mut handle.fold,
            log: &mut handle.log,
            events: &mut handle.events,
            reservations: &mut reservations,
            warnings: &mut warnings,
        };
        emit(&identity, &mut state, &Frozen, body, hooks)
            .unwrap_or_else(|error| panic!("`{kind}` is appended in the live epoch: {error:?}"));
    }
}

pub(super) fn drive_as(
    fixture: &Fixture,
    incarnation: &str,
    resume_runtime: &dyn ContainerRuntime,
    seams: &DriveSeams,
    steps: usize,
    runner: &dyn Runner,
    hooks: &mut dyn TopologyHooks,
) -> Driven {
    let (_, handle) = resume_as(fixture, incarnation, resume_runtime, hooks)
        .expect("the resume settles the planted state");
    drive_handle(fixture, handle, seams, steps, runner, hooks)
}

/// The steps of [`drive_as`] on a handle the caller already resumed, so a
/// test can read the `Recovered` the resume produced before the loop moves.
pub(super) fn drive_handle(
    fixture: &Fixture,
    handle: RunHandle,
    seams: &DriveSeams,
    steps: usize,
    runner: &dyn Runner,
    hooks: &mut dyn TopologyHooks,
) -> Driven {
    drive_handle_observing(fixture, handle, seams, steps, runner, hooks, &mut |_, _| {})
}

pub(super) fn drive_observing(
    fixture: &Fixture,
    seams: &DriveSeams,
    steps: usize,
    runner: &dyn Runner,
    observe: &mut dyn FnMut(usize, &crate::engine::topology::run::TopologyRun),
) -> Driven {
    let mut hooks = HarnessTopologyHooks::new(harness());
    let (_, handle) = resume_as(fixture, RESUMER, &runtime_holding_the_record(), &mut hooks)
        .expect("the resume settles the planted state");
    drive_handle_observing(fixture, handle, seams, steps, runner, &mut hooks, observe)
}

pub(super) fn drive_handle_observing(
    fixture: &Fixture,
    handle: RunHandle,
    seams: &DriveSeams,
    steps: usize,
    runner: &dyn Runner,
    hooks: &mut dyn TopologyHooks,
    observe: &mut dyn FnMut(usize, &crate::engine::topology::run::TopologyRun),
) -> Driven {
    use crate::engine::topology::run::{RunSeams, TopologyRun};

    let mut run = TopologyRun::resumed(
        handle,
        fixture.inputs(),
        crate::engine::topology::select::Ceiling {
            run_usd: seams.run_ceiling_usd,
            task_usd: None,
        },
    );
    let sleeper = RecordingSleeper::default();
    let manager = fixture.manager();
    let input_policy = DrivenPolicy {
        reject: seams.input_rejected,
        git_error: seams.input_git_error,
    };
    let adapters = crate::engine::topology::scaffold::ScaffoldAdapters::new();
    let paths = crate::rundir::RunPaths::with_private_root(
        &fixture.repo_root,
        &fixture.started.run_id,
        &fixture.private_root,
    );
    paths.create().expect("the run directories are creatable");
    let gates: Vec<crate::gates::ShellGate> = fixture
        .started
        .gate_cmds
        .iter()
        .map(crate::gates::ShellGate::from_record)
        .collect();
    let plans = DrivenPlans {
        frozen: crate::engine::assembly::FrozenPlans {
            adapters: &adapters,
            paths: &paths,
            gates: &gates,
            pools: &[],
            caps: &[],
            worker_timeout: Duration::from_secs(300),
            decisions: &[],
        },
        implementers: std::cell::RefCell::new(Vec::new()),
    };
    let reviews = DrivenReviews {
        needs_human: seams.review_needs_human,
        cost_usd: seams.review_cost_usd,
        models: Mutex::new(Vec::new()),
    };
    let driven_answers = DrivenAnswers {
        answer: seams.answer.clone(),
        delivery: seams.answer_delivery,
    };
    let run_dir_answers = crate::interaction::EventLogAnswers::with_poll(
        paths.answers(),
        Duration::ZERO,
        Duration::from_millis(1),
        &sleeper,
    );
    let answers: &dyn crate::interaction::AnswerSource = if seams.answers_from_run_dir {
        &run_dir_answers
    } else {
        &driven_answers
    };
    let counting_ids = CountingIds::default();
    let ids: &dyn crate::engine::topology::seams::IdSource = if seams.counting_question_ids {
        &counting_ids
    } else {
        &FixedIds
    };
    let run_seams = RunSeams {
        manager: &manager,
        clock: &Frozen,
        sleeper: &sleeper,
        runner,
        adapters: &adapters,
        paths: &paths,
        plans: &plans,
        reviews: &reviews,
        input_policy: &input_policy,
        answers,
        ids,
        halts_run: seams.halts_run,
    };
    let spend_before = run.spend().run_total();
    let mut progress = Vec::with_capacity(steps);
    for step in 1..=steps {
        progress.push(run.step(&run_seams, &mut *hooks));
        observe(step, &run);
    }
    Driven {
        progress,
        implementers: plans.implementers.into_inner(),
        reviewer_models: reviews
            .models
            .into_inner()
            .unwrap_or_else(PoisonError::into_inner),
        gate_heads: Vec::new(),
        runs: Vec::new(),
        spend_before,
        spend_after: run.spend().run_total(),
        invocations_balance: run.invocations_balance(),
        entitlements_held: run.entitlements_held(),
        reservations_cancelled: run.reservations_cancelled(),
        transaction_open: run.fold().transaction().is_some(),
        pipeline_held: run.fold().pipeline_held(),
        log: TopologyFold::parse_log(&fixture.log_bytes()).expect("the result log parses"),
    }
}

pub(super) fn unavailable_terminals(
    log: &[TopologyEvent],
) -> Vec<crate::topology::events::MergeVerificationUnavailable> {
    log.iter()
        .filter_map(|event| match &event.body {
            TopologyEventBody::MergeVerificationUnavailable { data } => Some(data.clone()),
            _ => None,
        })
        .collect()
}

pub(super) fn run_a_gate_spawn_failure_during_integration_verification_defers_inside_max_defers() {
    let fixture = Fixture::two_tasks("gate-spawn-outage");
    plant_stale_verification(&fixture);
    let driven = drive(
        &fixture,
        &DriveSeams {
            gate_fails: Some(crate::error::ProcessFate::NeverStarted),
            ..DriveSeams::default()
        },
        5,
    );
    let shapes: Vec<String> = driven
        .progress
        .iter()
        .map(|step| match step {
            Ok(Progress::Unavailable {
                parked, sequence, ..
            }) => {
                format!("unavailable(s{}, parked={parked})", sequence.0)
            }
            Ok(Progress::Waited { .. }) => "waited".to_owned(),
            other => format!("{other:?}"),
        })
        .collect();
    assert_eq!(
        shapes,
        vec![
            "unavailable(s2, parked=false)",
            "waited",
            "unavailable(s3, parked=false)",
            "waited",
            "unavailable(s4, parked=true)",
        ],
        "each outage deferred inside the allowance and the third parked at it"
    );
    let terminals = unavailable_terminals(&driven.log);
    assert_eq!(terminals.len(), 3);
    for (index, terminal) in terminals.iter().enumerate() {
        assert!(
            matches!(
                terminal.cause,
                crate::topology::events::UnavailableCause::Infrastructure {
                    kind: crate::topology::events::InfrastructureKind::RunnerSpawnFailure
                }
            ),
            "terminal {index} names the runner: {:?}",
            terminal.cause
        );
    }
    assert!(matches!(
        terminals[0].outcome,
        crate::topology::events::UnavailableOutcome::Deferred { defers: 1 }
    ));
    assert!(matches!(
        terminals[1].outcome,
        crate::topology::events::UnavailableOutcome::Deferred { defers: 2 }
    ));
    let crate::topology::events::UnavailableOutcome::Parked { question } = &terminals[2].outcome
    else {
        panic!("the third outage parks: {:?}", terminals[2].outcome);
    };
    assert!(
        question.context.contains("missing-gate-executable"),
        "the park question carries what the Runner reported: {}",
        question.context
    );
    assert!(
        fixture.manager().intents().expect("intents").is_empty(),
        "every sequence's staging and snapshots were reclaimed at its terminal"
    );
    assert!(
        fixture
            .manager()
            .refs_under(&format!(
                "{}/{RUN_ID}/prepared/",
                crate::engine::topology::candidate::RUN_REF_ROOT
            ))
            .expect("refs")
            .is_empty(),
        "every sequence's pin was deleted at its terminal"
    );
    assert!(
        driven.invocations_balance && driven.entitlements_held == 0,
        "the failed invocations were cancelled and both entitlements released"
    );
}

pub(super) fn production_container_runner(
    fixture: &Fixture,
    fake: &FakeRuntime,
) -> crate::runner::container::exec::ContainerRunner {
    crate::runner::container::exec::ContainerRunner::new(
        fixture.started.runner.clone(),
        crate::runner::container::exec::RunIdentity {
            private_root: fixture.private_root.clone(),
            run_id: RUN_ID.to_owned(),
            run_dir: fixture.public(),
            incarnation: RESUMER.to_owned(),
            repo_key: fixture.repo_key.as_str().to_owned(),
        },
        &fixture.repo_root,
        crate::runner::container::resolve::fixtures::plain_checkout(
            &fixture.repo_root.join(".git"),
        ),
        crate::runner::container::env::ContainerEnvironment::from_image(vec![
            ("PATH".to_owned(), "/usr/bin:/bin".to_owned()),
            ("HOME".to_owned(), "/root".to_owned()),
        ]),
        Box::new(fake.clone()),
    )
    .expect("the fixture records a container policy")
    .with_view(Box::new(DisposableDirView::new(ContainerTrace::default())))
    .with_poll(Duration::ZERO)
}

pub(super) const RUNTIME_LOST_MID_GATE: [crate::runner::container::runtime::RuntimeOp; 3] = [
    crate::runner::container::runtime::RuntimeOp::Observe,
    crate::runner::container::runtime::RuntimeOp::Stop,
    crate::runner::container::runtime::RuntimeOp::Remove,
];

pub(super) fn last_event_kind(fixture: &Fixture) -> String {
    TopologyFold::parse_log(&fixture.log_bytes())
        .expect("the log parses")
        .last()
        .map(|event| event.body.kind().to_owned())
        .expect("the log has events")
}

pub(super) fn snapshot_intents(fixture: &Fixture) -> Vec<crate::workspace_manager::Slot> {
    fixture
        .manager()
        .intents()
        .expect("intents")
        .into_iter()
        .filter(|slot| matches!(slot, crate::workspace_manager::Slot::Snapshot { .. }))
        .collect()
}

pub(super) fn run_a_lost_gate_container_is_reclaimed_by_the_next_resume_before_the_verification_is_settled()
 {
    use crate::topology::effects::ContainerSite;

    let fixture = Fixture::two_tasks("lost-gate-reclaimed");
    plant_stale_verification(&fixture);
    let fake = runtime_holding_the_record();
    for op in RUNTIME_LOST_MID_GATE {
        fake.set_unreachable(op);
    }
    let runner = production_container_runner(&fixture, &fake);
    let driven = drive_with(
        &fixture,
        &DriveSeams::default(),
        1,
        &runner,
        &mut HarnessTopologyHooks::new(harness()),
    );
    assert!(
        driven.progress.first().is_some_and(Result::is_err),
        "the command ended resumably: {:?}",
        driven.progress
    );
    let after_loss = fixture.log_bytes();
    let survivor = fake.container_names();
    assert_eq!(survivor.len(), 1);

    let refused = message(
        &resume_as(
            &fixture,
            "resumer-2",
            &fake,
            &mut HarnessTopologyHooks::new(harness()),
        )
        .expect_err("a resume cannot reclaim the container while the runtime is unreachable"),
    );
    assert_eq!(
        fixture.log_bytes(),
        after_loss,
        "the refusal appended nothing: {refused}"
    );
    assert_eq!(
        fake.container_names(),
        survivor,
        "and touched no container: {refused}"
    );

    for op in RUNTIME_LOST_MID_GATE {
        fake.set_reachable(op);
    }
    let recovery = harness();
    let (_, handle) = resume_as(
        &fixture,
        "resumer-2",
        &fake,
        &mut HarnessTopologyHooks::new(Arc::clone(&recovery)),
    )
    .expect("with the runtime back the resume converges");
    assert!(
        fake.container_names().is_empty(),
        "the census reclaimed the earlier incarnation's container"
    );
    assert_eq!(
        interrupted_sequences(&fixture),
        vec![1, 2],
        "the lost verification was settled interrupted after the planted one"
    );
    let stopped = first_observation(&recovery, EffectSiteId::Container(ContainerSite::Stop))
        .expect("the container was stopped through its funnel");
    let appended = first_observation(&recovery, EffectSiteId::Event(EventSite::Append))
        .expect("the interrupted terminal was appended");
    assert!(
        stopped < appended,
        "the container was reclaimed (at {stopped}) before any recovery event (at {appended})"
    );
    assert!(
        snapshot_intents(&fixture).is_empty(),
        "the snapshot left after the terminal, once nothing could be running in it"
    );
    assert_log_replays_twice_equal(&fixture, Some(&handle.fold), "after the resume");
    drop(handle);

    let driven = drive(&fixture, &DriveSeams::default(), 1);
    assert!(
        matches!(
            driven.progress.first(),
            Some(Ok(Progress::Integrated {
                key: ALPHA,
                sequence: crate::topology::events::SequenceId(3),
                ..
            }))
        ),
        "the candidate re-verifies and publishes under the next sequence: {:?}",
        driven.progress
    );
}

pub(super) fn plant_over_limit_repair(
    fixture: &Fixture,
) -> (crate::topology::events::MergeRejected, TaskKey) {
    let (rejection, key) = plant_rejected_repair(fixture);
    assert!(
        matches!(
            rejection.repair.admission,
            crate::topology::events::SpawnAdmission::HumanRequired { limit: 0, .. }
        ),
        "with no automatic repairs the first repair asks a person"
    );
    (rejection, key)
}

/// A stale verification of alpha's candidate at beta's published head,
/// rejected by review: the rejection registers alpha's first repair, admitted
/// as the fixture's `max_merge_repairs` decides (`Runnable` at the default of
/// one, `HumanRequired` under `no_automatic_repairs`).
pub(super) fn plant_rejected_repair(
    fixture: &Fixture,
) -> (crate::topology::events::MergeRejected, TaskKey) {
    let (candidate, head, _pin) = plant_stale_verification(fixture);
    let rejection = {
        let events = TopologyFold::parse_log(&fixture.log_bytes()).expect("parses");
        let fold = TopologyFold::replay(fixture.inputs(), &events).expect("replays");
        crate::engine::topology::repair::merge_rejected(
            &fold,
            &FixedIds,
            &candidate,
            head,
            crate::topology::events::SequenceId(1),
            crate::topology::events::RejectionDisposition::CodeRejected {
                verification: crate::engine::topology::repair::code_rejection_record(
                    true,
                    Vec::new(),
                    "the reviewer rejected the proposal".to_owned(),
                ),
            },
            PathSet::Prefixes {
                paths: vec![GitPath("candidate.txt".to_owned())],
            },
        )
        .expect("the rejection registers a repair")
    };
    let key = rejection.repair.key;
    append_events(
        fixture,
        &[TopologyEventBody::MergeRejected {
            data: Box::new(rejection.clone()),
        }],
    );
    (rejection, key)
}

pub(super) fn run_a_dependent_task_is_dispatched_into_its_dependencys_merged_work() {
    let fixture = Fixture::build(
        "dependent-dispatch",
        Damage {
            two_tasks: true,
            beta_depends_on_alpha: true,
            ..Damage::default()
        },
    );
    let planted = plant_queued_candidate(&fixture);
    let planned = TopologyFold::replay(
        fixture.inputs(),
        &TopologyFold::parse_log(&fixture.log_bytes()).expect("the planted log parses"),
    )
    .expect("the planted log replays");
    assert!(
        !planned.ready(BETA),
        "beta waits on alpha, so its dispatch is the one that follows a publication"
    );

    let driven = drive(&fixture, &DriveSeams::default(), 2);

    assert!(
        matches!(
            driven.progress.first(),
            Some(Ok(Progress::Integrated { key: ALPHA, .. }))
        ),
        "the first step publishes alpha: {:?}",
        driven.progress
    );
    assert_eq!(
        ref_target(&fixture, fixture.started.integration_ref.as_str()).as_deref(),
        Some(planted.commit.as_str()),
        "and the integration ref carries that publication"
    );

    let worker = driven
        .runs
        .iter()
        .find(|run| {
            matches!(
                run.invocation,
                crate::runner::InvocationId::Attempt {
                    key: BETA,
                    role: crate::runner::invocation::AttemptRole::Worker,
                    ..
                }
            )
        })
        .expect("the second step starts beta's worker");
    assert_eq!(
        worker.checkout.get("candidate.txt").map(String::as_str),
        Some("the candidate edit\n"),
        "beta's agent reads what alpha merged, in the worktree it was handed: DESIGN §26 \
         verdict 1 dispatches at the run's integration head at dispatch, and beta is the first \
         task this run dispatches after a publication moved that head. The checkout held {:?}",
        worker.checkout.keys().collect::<Vec<_>>()
    );
    assert_eq!(
        worker.head.as_deref(),
        Some(planted.commit.as_str()),
        "which is the head the log authorizes and not the base the run started at ({})",
        fixture.base_sha.as_str()
    );

    let dispatched = driven
        .log
        .iter()
        .find_map(|event| match &event.body {
            TopologyEventBody::TaskDispatched { data } if data.key == BETA => Some(data),
            _ => None,
        })
        .expect("beta's dispatch is durable");
    assert_eq!(
        dispatched.base_sha, planted.commit,
        "and the durable record names the base the worktree was actually created at, which is \
         what a resume rebuilds it from"
    );

    let events = TopologyFold::parse_log(&fixture.log_bytes()).expect("the result log parses");
    let once = TopologyFold::replay(fixture.inputs(), &events).expect("replays");
    let twice = TopologyFold::replay(fixture.inputs(), &events).expect("replays again");
    assert_eq!(once.state(), twice.state(), "replay twice equal");
}

pub(super) fn run_a_dispatch_recorded_before_this_rule_resumes_at_the_base_it_recorded() {
    let fixture = Fixture::two_tasks("old-log-dispatch-base");
    let published = plant_published_beta(&fixture);
    append_events(&fixture, &[dispatched_at(&fixture.base_sha)]);
    assert_ne!(
        published, fixture.base_sha,
        "the publication moved the head away from the run's starting base"
    );

    let old_log = TopologyFold::parse_log(&fixture.log_bytes()).expect("the old log parses");
    let replayed = TopologyFold::replay(fixture.inputs(), &old_log).expect("the old log replays");
    assert_eq!(
        replayed
            .task(ALPHA)
            .and_then(|task| task.generations.first())
            .map(|generation| generation.base_sha.clone()),
        Some(fixture.base_sha.clone()),
        "the fold takes the open generation's base from `task_dispatched`, which is where a log \
         written before the dispatch rule changed put the run's starting base"
    );

    let driven = drive(&fixture, &DriveSeams::default(), 1);

    assert_eq!(
        ref_target(&fixture, fixture.started.integration_ref.as_str()).as_deref(),
        Some(published.as_str()),
        "the integration head is elsewhere throughout"
    );
    let worker = driven
        .runs
        .iter()
        .find(|run| {
            matches!(
                run.invocation,
                crate::runner::InvocationId::Attempt {
                    key: ALPHA,
                    role: crate::runner::invocation::AttemptRole::Worker,
                    ..
                }
            )
        })
        .expect("the step continues alpha's open generation");
    assert_eq!(
        worker.head.as_deref(),
        Some(fixture.base_sha.as_str()),
        "a resume rebuilds the worktree at the base the dispatch recorded, not at the head that \
         has since been published: the durable record decides, so an old log replays to the \
         decisions it recorded"
    );
    assert!(
        !worker.checkout.contains_key("other.txt"),
        "and nothing merged after that dispatch appears in it: {:?}",
        worker.checkout.keys().collect::<Vec<_>>()
    );

    let dispatches: Vec<&CommitSha> = driven
        .log
        .iter()
        .filter_map(|event| match &event.body {
            TopologyEventBody::TaskDispatched { data } if data.key == ALPHA => Some(&data.base_sha),
            _ => None,
        })
        .collect();
    assert_eq!(
        dispatches,
        vec![&fixture.base_sha],
        "a continuation appends no second `task_dispatched` and rewrites no base"
    );

    let events = TopologyFold::parse_log(&fixture.log_bytes()).expect("the result log parses");
    let once = TopologyFold::replay(fixture.inputs(), &events).expect("replays");
    let twice = TopologyFold::replay(fixture.inputs(), &events).expect("replays again");
    assert_eq!(once.state(), twice.state(), "replay twice equal");
}

pub(super) const REPAIR_MATERIALIZE: EffectSiteId =
    EffectSiteId::Object(ObjectSite::RepairMaterialize);

/// The repair's dispatch as the creator would have appended it: at the head
/// that rejected the candidate, inside its root's lineage lease, naming the
/// rejected candidate as its source.
pub(super) fn repair_dispatched(
    rejection: &crate::topology::events::MergeRejected,
    key: TaskKey,
    generation: GenerationId,
) -> TopologyEventBody {
    repair_dispatched_in(rejection, key, generation, ALPHA)
}

pub(super) fn repair_dispatched_in(
    rejection: &crate::topology::events::MergeRejected,
    key: TaskKey,
    generation: GenerationId,
    root: TaskKey,
) -> TopologyEventBody {
    TopologyEventBody::TaskDispatched {
        data: TaskDispatched {
            key,
            generation,
            base_sha: rejection.rejecting_head.clone(),
            worktree_path: format!("wt/repair-g{}", generation.0),
            lease: LeaseGrant::InheritedLineage { root },
            source_candidate: Some(rejection.candidate.clone()),
        },
    }
}

/// A repair's first attempt at generation 0: the root's one rung, and the
/// observation a lineage member's attempt must record.
pub(super) fn repair_attempt_started(key: TaskKey, attempt: u32) -> TopologyEventBody {
    TopologyEventBody::AttemptStarted {
        data: AttemptStarted4 {
            key,
            generation: GEN,
            attempt: AttemptNumber(attempt),
            rung: 0,
            binding: RungBinding {
                tier: Tier::Mid,
                agent: AGENT.to_owned(),
                model: "claude-opus-5".to_owned(),
                pinned: false,
                effort: Effort::High,
            },
            pool: None,
            resume_session: None,
            materialization_observed: Some(crate::topology::events::Materialization::Clean),
        },
    }
}

pub(super) fn retained_by_the_creator(session: &str) -> AttemptSettlement {
    AttemptSettlement::Retained {
        retained_session: SessionId(session.to_owned()),
        retained_incarnation: Epoch(0),
    }
}

/// The repair's worktree as the killed creator left it: registered at the
/// slot the manager derives, at the recorded base, with nothing done in it.
pub(super) fn plant_repair_worktree(fixture: &Fixture, key: TaskKey, base: &str) -> PathBuf {
    plant_task_worktree(fixture, key, base)
}

/// Any task's generation-0 worktree as a dead incarnation left it: intent
/// written, worktree added at `base`, nothing done in it.
pub(super) fn plant_task_worktree(fixture: &Fixture, key: TaskKey, base: &str) -> PathBuf {
    let manager = fixture.manager();
    let slot = crate::engine::topology::dispatch::task_slot(key, GEN);
    manager
        .write_intent(&mut crate::workspace_manager::NoHooks, &slot)
        .expect("the repair's intent");
    manager
        .add_worktree(&mut crate::workspace_manager::NoHooks, &slot, base)
        .expect("the repair's worktree")
}

pub(super) fn repair_dispatches(log: &[TopologyEvent], key: TaskKey) -> Vec<&TaskDispatched> {
    log.iter()
        .filter_map(|event| match &event.body {
            TopologyEventBody::TaskDispatched { data } if data.key == key => Some(data),
            _ => None,
        })
        .collect()
}

pub(super) fn attempt_starts_of(log: &[TopologyEvent], key: TaskKey) -> Vec<&AttemptStarted4> {
    log.iter()
        .filter_map(|event| match &event.body {
            TopologyEventBody::AttemptStarted { data } if data.key == key => Some(data),
            _ => None,
        })
        .collect()
}

/// `ST-11` for a repair: a fresh incarnation closes the retained generation
/// with `LineageHeld` (the lineage keeps its region; the generation held no
/// lease of its own) and the loop opens the next generation, which is
/// materialized again from the same recorded source.
pub(super) fn run_a_fresh_incarnation_closes_a_retained_repair_generation_lineage_held_and_the_next_materializes_again()
 {
    let fixture = Fixture::build(
        "retained-repair",
        Damage {
            two_tasks: true,
            ..Damage::default()
        },
    );
    let (rejection, repair) = plant_rejected_repair(&fixture);
    let retained_worktree =
        plant_repair_worktree(&fixture, repair, rejection.rejecting_head.as_str());
    let retained_slot = crate::engine::topology::dispatch::task_slot(repair, GEN);
    append_events(
        &fixture,
        &[
            repair_dispatched(&rejection, repair, GEN),
            repair_attempt_started(repair, 1),
            for_task(
                repair,
                "repair",
                attempt_finished(1, retained_by_the_creator("the-repairs-session")),
            ),
        ],
    );
    assert!(
        replayed(&fixture).ready_retry(repair),
        "the retained repair generation is retryable by its own incarnation, or the close \
         below closes nothing"
    );
    assert!(
        retained_worktree.exists()
            && fixture
                .manager()
                .intents()
                .expect("intents")
                .contains(&retained_slot),
        "the dead incarnation left the retained generation's worktree and intent, or the \
         reclaim below reclaims nothing"
    );

    let harness = harness();
    let mut hooks = HarnessTopologyHooks::new(Arc::clone(&harness));
    let (recovered, handle) =
        resume_as(&fixture, RESUMER, &runtime_holding_the_record(), &mut hooks)
            .expect("a run with a retained repair session resumes");
    assert_eq!(
        recovered.retained_closed, 1,
        "(e) closes the retained repair generation"
    );
    assert!(
        !retained_worktree.exists(),
        "PR #249's crash review, finding 2: a generation (e) closes owns nothing (R9), so \
         its worktree is reclaimed with the close rather than kept for the life of the run"
    );
    assert!(
        !fixture
            .manager()
            .intents()
            .expect("intents")
            .contains(&retained_slot),
        "and its durable intent with it"
    );
    let closed = TopologyFold::parse_log(&fixture.log_bytes())
        .expect("parses")
        .into_iter()
        .find_map(|event| match event.body {
            TopologyEventBody::GenerationClosed { data } if data.key == repair => Some(data),
            _ => None,
        })
        .expect("the repair's generation is closed");
    assert_eq!(
        closed.reason,
        crate::topology::events::GenerationCloseReason::ResumeDiscardsRetainedSession
    );
    assert_eq!(
        closed.lease,
        crate::topology::events::LeaseDisposition::LineageHeld,
        "a lineage member's generation closes with the lineage still holding its region"
    );
    assert!(
        !replayed(&fixture).ready_retry(repair),
        "the retained session is gone with the incarnation that held it"
    );

    let seams = DriveSeams::default();
    let runner = driven_runner(&seams);
    let driven = drive_handle(&fixture, handle, &seams, 2, &runner, &mut hooks);
    assert!(
        matches!(
            driven.progress.first(),
            Some(Ok(Progress::Settled {
                key,
                accepted: true,
                ..
            })) if *key == repair
        ),
        "the next generation of the repair runs to a candidate: {:?}",
        driven.progress
    );
    assert!(
        matches!(
            driven.progress.get(1),
            Some(Ok(Progress::Integrated { key, .. })) if *key == repair
        ),
        "and merges: {:?}",
        driven.progress
    );
    let dispatches = repair_dispatches(&driven.log, repair);
    assert_eq!(
        dispatches
            .iter()
            .map(|dispatched| dispatched.generation)
            .collect::<Vec<_>>(),
        vec![GEN, GenerationId(1)],
        "a closed generation is never recreated; the repair opens its next one"
    );
    for dispatched in &dispatches {
        assert_eq!(
            dispatched.source_candidate.as_ref(),
            Some(&rejection.candidate),
            "every generation of the repair is materialized from the rejected candidate"
        );
        assert_eq!(
            dispatched.lease,
            LeaseGrant::InheritedLineage { root: ALPHA }
        );
    }
    let starts = attempt_starts_of(&driven.log, repair);
    assert_eq!(
        starts.len(),
        2,
        "the planted attempt and the fresh generation's"
    );
    let fresh = starts[1];
    assert_eq!(fresh.generation, GenerationId(1));
    assert_eq!(fresh.attempt, AttemptNumber(1));
    assert_eq!(
        fresh.resume_session, None,
        "a fresh generation resumes no session: the retained one died with its incarnation"
    );
    assert_eq!(
        fresh.materialization_observed,
        Some(crate::topology::events::Materialization::Clean),
        "and it is materialized again, observing the pick onto its base"
    );
    assert_eq!(
        harness
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .count(REPAIR_MATERIALIZE, HookPhase::Before),
        1,
        "the closed generation is never re-materialized; the fresh one is, once"
    );
    let worker = runner
        .runs()
        .into_iter()
        .find(|run| run.role == crate::runner::ExecutionRole::Implement)
        .expect("the fresh generation's worker was invoked");
    assert_eq!(
        worker.checkout.get("candidate.txt").map(String::as_str),
        Some("the candidate edit\n"),
        "the fresh generation hands its worker the protected source's bytes: {:?}",
        worker.checkout
    );
    let fold = replayed(&fixture);
    assert_eq!(fold.task_state(ALPHA), Some(TaskState::Merged));
    assert_eq!(fold.task_state(repair), Some(TaskState::Merged));
    assert!(driven.invocations_balance);
    assert_eq!(driven.entitlements_held, 0);
    {
        let events = TopologyFold::parse_log(&fixture.log_bytes()).expect("parses");
        let report =
            crate::engine::topology::report::TopologyReport::derive(RUN_ID, &fold, &events)
                .expect("derives");
        let projected = report
            .tasks
            .iter()
            .find(|task| task.key == repair.0)
            .expect("the repair is projected");
        assert_eq!(projected.origin, "merge_repair");
        let registered = rejection
            .repair
            .entry
            .lineage
            .expect("a repair descends from its root");
        assert_eq!(
            (registered.root, registered.parent, registered.index),
            (ALPHA, ALPHA, 0)
        );
        assert_eq!(
            projected.lineage,
            Some(crate::engine::topology::report::TaskLineage {
                root: registered.root.0,
                parent: registered.parent.0,
                index: registered.index,
            })
        );
        assert_eq!(projected.lineage_root, Some(ALPHA.0));
        let original = report
            .tasks
            .iter()
            .find(|task| task.key == ALPHA.0)
            .expect("the original is projected");
        assert_eq!(original.origin, "original");
        assert!(original.lineage.is_none());
    }
    let (again, _handle) = resume_as(
        &fixture,
        "01KZTCCCCCCCCCCCCCCCCCCCCC",
        &runtime_holding_the_record(),
        &mut hooks,
    )
    .expect("another complete resume after the replacement generation merged");
    assert_eq!(
        again.retained_closed, 0,
        "the prior generation is already closed in the log"
    );
    assert!(
        !retained_worktree.exists()
            && !fixture
                .manager()
                .intents()
                .expect("intents")
                .contains(&retained_slot),
        "the closed generation stays reclaimed across a later resume"
    );
    assert_replays_twice_equal(&fixture, "retained-repair");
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

pub(super) fn run_a_resume_over_a_torn_open_generation_recreates_its_worktree() {
    let fixture = Fixture::build(
        "torn-open-generation",
        Damage {
            open_generation: true,
            ..Damage::default()
        },
    );
    let worktree = plant_task_worktree(&fixture, ALPHA, fixture.base_sha.as_str());
    let manager = fixture.manager();
    let admin = tear(&manager, &worktree);

    let mut hooks = HarnessTopologyHooks::new(harness()).recording_durability();
    let (recovered, handle) = resume_holding_manager(&fixture, &manager, &mut hooks)
        .expect("a resume over a torn open generation converges");
    drop(handle);
    assert_eq!(
        recovered.recreated,
        vec![(
            ALPHA,
            GEN,
            Reuse::Recreated {
                failure: crate::workspace_manager::VerifyFailure::NotRegistered
            }
        )]
    );
    assert!(worktree.exists());
    assert_eq!(
        crate::workspace_manager::fixture::git(&worktree, &["rev-parse", "HEAD"]),
        fixture.base_sha.0
    );
    assert!(
        manager
            .worktree_records()
            .expect("Git enumerates again")
            .iter()
            .any(|record| crate::util::same_path(record.path(), &worktree))
    );
    assert_eq!(
        manager.intents().expect("intents"),
        vec![crate::engine::topology::dispatch::task_slot(ALPHA, GEN)]
    );
    let commondir = admin.join("commondir");
    assert!(
        !commondir.exists()
            || std::fs::metadata(&commondir)
                .expect("the new registration's commondir")
                .len()
                > 0
    );
}

pub(super) fn run_the_retaining_incarnation_retries_in_place() {
    use crate::engine::topology::run::{Progress, RunSeams, TopologyRun};
    use crate::engine::topology::select::Ceiling;

    const RETRY_POOL: &str = "the-retrying-agents-pool";

    let fixture = Fixture::healthy("driver-retries");
    let caps = vec![(
        crate::engine::topology::scaffold::AGENT.to_owned(),
        crate::agent::Caps {
            version: "1.2.3".to_owned(),
            json_output: true,
            session_resume: true,
            cost_reporting: true,
            read_only_mode: true,
            acp: false,
            model_list: false,
        },
    )];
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
    let pools = vec![crate::capacity::Pool::discovered(
        RETRY_POOL,
        crate::capacity::PoolKind::SubscriptionWindow,
        crate::engine::topology::scaffold::AGENT,
        vec![crate::capacity::Source::Signals],
    )];
    let plans = crate::engine::assembly::FrozenPlans {
        adapters: &adapters,
        paths: &paths,
        gates: &[],
        pools: &pools,
        caps: &caps,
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

    let first = run
        .step(&seams, &mut hooks)
        .expect("the first attempt settles");
    let Progress::Settled { accepted, .. } = first else {
        panic!("the first iteration did not settle: {first:?}");
    };
    assert!(!accepted, "an agent error is not an acceptable attempt");

    let retained = TopologyFold::parse_log(&fixture.log_bytes())
        .expect("the log parses")
        .into_iter()
        .filter_map(|event| match event.body {
            TopologyEventBody::AttemptFinished { data } => Some(data.settlement),
            _ => None,
        })
        .next_back()
        .expect("the first attempt settled");
    assert!(
        matches!(retained, AttemptSettlement::Retained { .. }),
        "the generation did not retain its session: {retained:?}"
    );

    let second = run
        .step(&seams, &mut hooks)
        .expect("the retry runs in the retained generation");
    let Progress::Settled { key, .. } = second else {
        panic!("the second iteration did not run a retry: {second:?}");
    };
    assert_eq!(key, TaskKey(0));

    let starts: Vec<(u32, bool, Option<String>)> = TopologyFold::parse_log(&fixture.log_bytes())
        .expect("the log parses")
        .into_iter()
        .filter_map(|event| match event.body {
            TopologyEventBody::AttemptStarted { data } => Some((
                data.attempt.0,
                data.resume_session.is_some(),
                data.pool.clone(),
            )),
            _ => None,
        })
        .collect();
    assert_eq!(
        starts,
        vec![
            (1, false, Some(RETRY_POOL.to_owned())),
            (2, true, Some(RETRY_POOL.to_owned())),
        ],
        "the retry is not the same generation's second attempt on a resumed session, drawing on \
         the pool the assembler resolves for its agent. A `None` here is the ledger and the plan \
         disagreeing about which subscription one attempt drained"
    );
    assert_eq!(
        durable_kinds(&fixture)
            .iter()
            .filter(|kind| *kind == "task_dispatched")
            .count(),
        1,
        "the retry opened a fresh generation instead of continuing the retained one"
    );

    let briefed = runner
        .requests()
        .iter()
        .filter(|request| request.role == crate::runner::ExecutionRole::Implement)
        .filter(|request| {
            request
                .command
                .args
                .iter()
                .any(|arg| arg.contains("agent error"))
        })
        .count();
    assert_eq!(
        briefed, 1,
        "exactly one of the two worker prompts should carry the previous \
         attempt's failure, and it is the second"
    );

    assert!(
        run.invocations_balance(),
        "the invocation ledger does not balance, so some process was \
         registered and never settled"
    );

    let resumed = runner
        .requests()
        .iter()
        .filter(|request| request.role == crate::runner::ExecutionRole::Implement)
        .filter(|request| request.command.args.iter().any(|arg| arg == "--resume"))
        .count();
    assert_eq!(
        resumed, 1,
        "exactly one of the two worker invocations should carry a session to \
         resume, and it is the second"
    );
}

pub(super) fn run_repeated_container_launch_outages_before_start_consume_defers_through_the_production_runner()
 {
    use crate::runner::container::ContainerHooks;
    use crate::runner::container::runtime::RuntimeOp;
    use crate::topology::effects::ContainerSite;

    struct RuntimeLostAtCreate {
        fake: FakeRuntime,
        trace: ContainerTrace,
    }

    impl ContainerHooks for RuntimeLostAtCreate {
        fn phase(&mut self, site: EffectSiteId, phase: HookPhase) -> Injection {
            if site == EffectSiteId::Container(ContainerSite::Create) && phase == HookPhase::Before
            {
                for op in [RuntimeOp::Create, RuntimeOp::Stop, RuntimeOp::Remove] {
                    self.fake.set_unreachable(op);
                }
            }
            Injection::Proceed
        }

        fn trace(&self) -> ContainerTrace {
            self.trace.clone()
        }
    }

    let fixture = Fixture::two_tasks("container-launch-outages");
    plant_stale_verification(&fixture);
    let fake = runtime_holding_the_record();
    let mut shapes = Vec::new();
    for (restart, incarnation) in ["resumer-1", "resumer-2", "resumer-3"]
        .into_iter()
        .enumerate()
    {
        for op in [RuntimeOp::Create, RuntimeOp::Stop, RuntimeOp::Remove] {
            fake.set_reachable(op);
        }
        let runner = production_container_runner(&fixture, &fake).with_hooks(Box::new(
            RuntimeLostAtCreate {
                fake: fake.clone(),
                trace: ContainerTrace::default(),
            },
        ));
        let driven = drive_as(
            &fixture,
            incarnation,
            &fake,
            &DriveSeams::default(),
            1,
            &runner,
            &mut HarnessTopologyHooks::new(harness()),
        );
        shapes.push(match driven.progress.first() {
            Some(Ok(Progress::Unavailable {
                parked, sequence, ..
            })) => format!("unavailable(s{}, parked={parked})", sequence.0),
            other => format!("restart {restart}: {other:?}"),
        });
        assert!(
            fake.container_names().is_empty(),
            "restart {restart}: no container exists after an outage before start"
        );
        assert!(
            driven.entitlements_held == 0 && driven.invocations_balance,
            "restart {restart}: the terminal released the sequence's holdings"
        );
    }
    assert_eq!(
        shapes,
        vec![
            "unavailable(s2, parked=false)",
            "unavailable(s3, parked=false)",
            "unavailable(s4, parked=true)",
        ],
        "each observed pre-start outage consumed a defer and the third parked at the limit"
    );
    assert!(
        !fake.calls().contains(&RuntimeOp::Start),
        "no gate process was ever started: {:?}",
        fake.calls()
    );
    let terminals = unavailable_terminals(
        &TopologyFold::parse_log(&fixture.log_bytes()).expect("the log parses"),
    );
    assert_eq!(terminals.len(), 3);
    for (index, terminal) in terminals.iter().enumerate() {
        assert!(
            matches!(
                terminal.cause,
                crate::topology::events::UnavailableCause::Infrastructure {
                    kind: crate::topology::events::InfrastructureKind::RunnerSpawnFailure
                }
            ),
            "terminal {index} is the spawn failure it was: {:?}",
            terminal.cause
        );
    }
    assert!(matches!(
        terminals[0].outcome,
        crate::topology::events::UnavailableOutcome::Deferred { defers: 1 }
    ));
    assert!(matches!(
        terminals[1].outcome,
        crate::topology::events::UnavailableOutcome::Deferred { defers: 2 }
    ));
    assert!(matches!(
        terminals[2].outcome,
        crate::topology::events::UnavailableOutcome::Parked { .. }
    ));
    assert_eq!(
        interrupted_sequences(&fixture),
        vec![1],
        "only the planted stale verification was settled interrupted; none of the three \
         outages was mistaken for one"
    );
}

/// PR8-R2-SPEND-REPLAY's own sequence, across the restart that is the whole of
/// it: the paid park charges the run live, the answer returns the candidate,
/// and a second incarnation replaying that log must refuse the integration the
/// first one refused. Before the terminal carried its reviews the replayed
/// total came back without the 2.50 and the restarted selector admitted it.
pub(super) fn run_the_cost_of_a_parked_verification_still_refuses_the_next_integration_after_a_restart()
 {
    let options =
        crate::engine::coordinator::topology_question_options(crate::ir::QuestionKind::Clarify);
    let fixture = Fixture::two_tasks("paid-park-restart");
    plant_stale_verification(&fixture);
    let paid = DriveSeams {
        review_needs_human: true,
        review_cost_usd: Some(2.5),
        run_ceiling_usd: Some(2.2),
        answer: Some(crate::ir::Answer::Answered {
            text: options[0].clone(),
        }),
        ..DriveSeams::default()
    };
    let first = drive_as(
        &fixture,
        "resumer-park",
        &runtime_holding_the_record(),
        &paid,
        2,
        &driven_runner(&paid),
        &mut HarnessTopologyHooks::new(harness()),
    );
    let shapes: Vec<String> = first
        .progress
        .iter()
        .map(|step| match step {
            Ok(Progress::Unavailable { parked, .. }) => format!("unavailable(parked={parked})"),
            Ok(Progress::Answered { declined, .. }) => format!("answered(declined={declined})"),
            other => format!("{other:?}"),
        })
        .collect();
    assert_eq!(
        shapes,
        vec!["unavailable(parked=true)", "answered(declined=false)"],
        "the paid review parks and the answer returns the candidate to the queue"
    );
    assert!(
        first.spend_before < 2.2 && first.spend_after > 2.2,
        "the ceiling sits between the first incarnation's opening and closing total: {} < 2.2 < {}",
        first.spend_before,
        first.spend_after
    );

    let restarted = DriveSeams {
        run_ceiling_usd: Some(2.2),
        ..DriveSeams::default()
    };
    let second = drive_as(
        &fixture,
        "resumer-restart",
        &runtime_holding_the_record(),
        &restarted,
        1,
        &driven_runner(&restarted),
        &mut HarnessTopologyHooks::new(harness()),
    );
    assert!(
        matches!(second.progress.first(), Some(Ok(Progress::BudgetExceeded))),
        "the restarted incarnation refuses the integration the one before it refused: {:?}",
        second.progress
    );
    assert!(
        second.reviewer_models.is_empty(),
        "so no reviewer was invoked by it: {:?}",
        second.reviewer_models
    );
    assert!(
        (second.spend_before - first.spend_after).abs() < 1e-9,
        "and its replayed total is the one the parked incarnation reached: {} vs {}",
        second.spend_before,
        first.spend_after
    );
}
