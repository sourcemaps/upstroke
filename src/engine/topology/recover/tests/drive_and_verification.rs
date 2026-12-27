#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

// Keep the entry points used by the pinned recovery tests.
pub(super) use super::candidate_and_staging::run_a_fresh_incarnation_closes_a_retained_repair_generation_lineage_held_and_the_next_materializes_again;
pub(super) use super::finalization::run_a_resume_over_a_torn_open_generation_recreates_its_worktree;
pub(super) use super::handoff::{
    run_a_dependent_task_is_dispatched_into_its_dependencys_merged_work,
    run_a_dispatch_recorded_before_this_rule_resumes_at_the_base_it_recorded,
    run_the_retaining_incarnation_retries_in_place,
};
pub(super) use super::verification::{
    run_a_gate_spawn_failure_during_integration_verification_defers_inside_max_defers,
    run_a_lost_gate_container_is_reclaimed_by_the_next_resume_before_the_verification_is_settled,
    run_repeated_container_launch_outages_before_start_consume_defers_through_the_production_runner,
    run_the_cost_of_a_parked_verification_still_refuses_the_next_integration_after_a_restart,
};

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
    /// What the run's probes reported, by agent.
    pub(super) caps: Vec<(String, Caps)>,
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

    fn reported_caps(&self) -> Vec<(String, Caps)> {
        self.frozen.reported_caps()
    }
}

/// The scaffold's adapters and one that answers for [`CODEX`], which the scaffold does not know.
struct DrivenAdapters {
    scaffold: crate::engine::topology::scaffold::ScaffoldAdapters,
    codex: crate::engine::topology::scaffold::AnsweringAdapter,
}

impl AdapterSource for DrivenAdapters {
    fn get(&self, id: &str) -> Option<&dyn AgentAdapter> {
        if id == CODEX {
            Some(&self.codex)
        } else {
            self.scaffold.get(id)
        }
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
    let adapters = DrivenAdapters {
        scaffold: crate::engine::topology::scaffold::ScaffoldAdapters::new(),
        codex: crate::engine::topology::scaffold::AnsweringAdapter::passing(CODEX),
    };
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
            caps: &seams.caps,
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
