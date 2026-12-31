use super::run::scaffold_run_paths;
use super::*;

#[derive(Debug, Clone)]
pub(in crate::engine::topology) struct WideTask {
    pub(in crate::engine::topology) id: &'static str,
    pub(in crate::engine::topology) hints: Vec<String>,
    pub(in crate::engine::topology) depends_on: Vec<&'static str>,
    pub(in crate::engine::topology) writes: String,
    pub(in crate::engine::topology) deletes_every_tracked_file: bool,
}

impl WideTask {
    pub(in crate::engine::topology) fn independent(id: &'static str) -> Self {
        Self {
            id,
            hints: vec![format!("src/{id}/")],
            depends_on: Vec::new(),
            writes: format!("src/{id}/work.txt"),
            deletes_every_tracked_file: false,
        }
    }

    pub(in crate::engine::topology) fn after(
        id: &'static str,
        depends_on: &[&'static str],
    ) -> Self {
        Self {
            depends_on: depends_on.to_vec(),
            ..Self::independent(id)
        }
    }

    pub(in crate::engine::topology) fn hinted(
        id: &'static str,
        hints: &[&str],
        writes: &str,
    ) -> Self {
        Self {
            id,
            hints: hints.iter().map(|hint| (*hint).to_owned()).collect(),
            depends_on: Vec::new(),
            writes: writes.to_owned(),
            deletes_every_tracked_file: false,
        }
    }

    pub(in crate::engine::topology) fn deleting_every_tracked_file(id: &'static str) -> Self {
        Self {
            deletes_every_tracked_file: true,
            ..Self::independent(id)
        }
    }
}

pub(in crate::engine::topology) fn wide_plan(tasks: &[WideTask]) -> Plan {
    Plan {
        source: PlanSource {
            adapter: "markdown".to_owned(),
            hash: "scaffold-plan-hash".to_owned(),
        },
        tasks: tasks
            .iter()
            .map(|task| Task {
                id: TaskId::from(task.id),
                kind: TaskKind::Refactor,
                title: format!("{} title", task.id),
                body: format!("{} body", task.id),
                depends_on: task.depends_on.iter().map(|id| TaskId::from(*id)).collect(),
                acceptance: vec![format!("{} passes", task.id)],
                path_hints: task.hints.clone(),
                suggested_tier: None,
                min_tier: None,
                artifacts_in: Vec::new(),
                artifacts_out: Vec::new(),
            })
            .collect(),
        artifacts: Vec::new(),
    }
}

pub(in crate::engine::topology) struct WidePlans {
    pub(in crate::engine::topology) gates: usize,
    pub(in crate::engine::topology) reviewers: usize,
    pub(in crate::engine::topology) verify_gates: usize,
    pub(in crate::engine::topology) verify_reviewers: usize,
    pub(in crate::engine::topology) pool: Option<String>,
    pub(in crate::engine::topology) pools: Vec<(&'static str, Option<String>)>,
    pub(in crate::engine::topology) panic_verifying: bool,
    /// What the run's probes reported, by agent.
    pub(in crate::engine::topology) caps: Vec<(String, crate::agent::Caps)>,
}

impl WidePlans {
    fn pool_of(&self, agent: &str) -> Option<String> {
        self.pools
            .iter()
            .find(|(named, _)| *named == agent)
            .map_or_else(|| self.pool.clone(), |(_, pool)| pool.clone())
    }

    fn gate_plans(count: usize) -> Vec<GatePlan> {
        (0..count)
            .map(|index| {
                let (command, timeout) = crate::gates::ShellGate {
                    name: format!("scaffold-{index}"),
                    cmd: "gate --check".to_owned(),
                    timeout: Duration::from_secs(60),
                    shell: crate::gates::ShellKind::native(),
                }
                .command();
                GatePlan {
                    name: format!("scaffold-{index}"),
                    command,
                    timeout,
                }
            })
            .collect()
    }

    fn reviewer_plans(&self, count: usize) -> Vec<ReviewerPlan> {
        [
            (
                AGENT,
                "scaffold-model",
                "primary",
                crate::review::Lens::Acceptance,
            ),
            (
                REVIEW_AGENT,
                "scaffold-second-model",
                "second_opinion",
                crate::review::Lens::SecondOpinion,
            ),
            (
                REVIEW_AGENT,
                "scaffold-third-model",
                "third_opinion",
                crate::review::Lens::SecondOpinion,
            ),
        ]
        .into_iter()
        .take(count)
        .map(|(agent, model, name, lens)| {
            let mut profile = crate::review::profile_for(agent, model, name, Effort::High);
            profile.pool = self.pool_of(agent).unwrap_or_default();
            ReviewerPlan {
                agent: AgentId::new(agent),
                profile,
                lens,
                preflight_cli_version: None,
                timeout: Duration::from_secs(120),
            }
        })
        .collect()
    }
}

impl super::super::attempt::AttemptPlans for WidePlans {
    fn inputs(
        &self,
        request: &super::super::attempt::InputsRequest<'_>,
    ) -> Result<super::super::attempt::ReviewInputs, UpstrokeError> {
        Ok(super::super::attempt::ReviewInputs {
            title: request.entry.spec.title.clone(),
            body: request.entry.spec.body.clone(),
            acceptance: request.entry.spec.acceptance.clone(),
            diff: request.diff.clone(),
            artifacts: Vec::new(),
            decisions: Vec::new(),
            stem: crate::util::filename_component(request.entry.display_id.as_str()),
        })
    }

    fn pool_for(&self, agent: &str) -> Option<String> {
        self.pool_of(agent)
    }

    fn pools_for(&self, agent: &str) -> Vec<String> {
        let mut named = self.pools.iter().filter(|(of, _)| *of == agent).peekable();
        if named.peek().is_none() {
            return self.pool.iter().cloned().collect();
        }
        named.filter_map(|(_, pool)| pool.clone()).collect()
    }

    fn plan(
        &self,
        request: &super::super::attempt::PlanRequest<'_>,
    ) -> Result<AttemptPlan, UpstrokeError> {
        let display = request.entry.display_id.as_str().to_owned();
        let worker = CommandSpec::new(request.binding.agent.as_str())
            .arg("--implement")
            .arg(display);
        let worker = match &request.resume_session {
            Some(session) => worker.arg("--resume").arg(session.0.clone()),
            None => worker,
        };
        Ok(AttemptPlan {
            attempt: request.attempt,
            rung: request.rung,
            binding: request.binding.clone(),
            pool: request.pool.clone(),
            credential_profile: None,
            resume_session: request.resume_session.clone(),
            materialization_observed: request.materialization_observed,
            agent: AgentId::new(&request.binding.agent),
            session_resume: true,
            worker,
            worker_timeout: Duration::from_secs(300),
            gates: Self::gate_plans(self.gates),
            reviewers: self.reviewer_plans(self.reviewers),
        })
    }

    fn verification(
        &self,
        _request: &super::super::attempt::VerificationRequest<'_>,
    ) -> Result<super::super::attempt::VerificationPlan, UpstrokeError> {
        assert!(
            !self.panic_verifying,
            "the scaffold's verification plan fell over"
        );
        Ok(super::super::attempt::VerificationPlan {
            gates: Self::gate_plans(self.verify_gates),
            reviewers: self.reviewer_plans(self.verify_reviewers),
        })
    }

    fn reported_caps(&self) -> Vec<(String, crate::agent::Caps)> {
        self.caps.clone()
    }
}

impl Default for WidePlans {
    fn default() -> Self {
        Self {
            gates: 1,
            reviewers: 1,
            verify_gates: 1,
            verify_reviewers: 1,
            pool: None,
            pools: Vec::new(),
            panic_verifying: false,
            caps: Vec::new(),
        }
    }
}

pub(in crate::engine::topology) fn wide_responder(
    tasks: &[WideTask],
    failing_gates: &[(u32, u32)],
) -> Responder {
    wide_responder_asking(tasks, failing_gates, &[])
}

pub(in crate::engine::topology) fn wide_responder_asking(
    tasks: &[WideTask],
    failing_gates: &[(u32, u32)],
    asking: &[u32],
) -> Responder {
    let writes: Vec<(String, &'static str)> = tasks
        .iter()
        .map(|task| (task.writes.clone(), task.id))
        .collect();
    let deleting: Vec<bool> = tasks
        .iter()
        .map(|task| task.deletes_every_tracked_file)
        .collect();
    let failing = failing_gates.to_vec();
    let asking = asking.to_vec();
    Box::new(move |request: &RunnerRequest| {
        let role = match &request.invocation {
            InvocationId::Attempt { role, .. } => Some(*role),
            InvocationId::Sequence { .. } | InvocationId::Probe { .. } => None,
        };
        if matches!(request.role, ExecutionRole::Review) {
            return Ok(exited(0, PASSING_VERDICT.to_owned()));
        }
        let InvocationId::Attempt { key, attempt, .. } = &request.invocation else {
            return Ok(exited(0, String::new()));
        };
        let Some(role) = role else {
            return Ok(exited(0, String::new()));
        };
        match role {
            crate::runner::invocation::AttemptRole::Worker if asking.contains(&key.0) => {
                Ok(exited(0, WORKER_QUESTION.to_owned()))
            }
            crate::runner::invocation::AttemptRole::Worker
                if deleting.get(key.0 as usize).copied().unwrap_or(false) =>
            {
                let id = writes.get(key.0 as usize).map_or("unknown", |(_, id)| *id);
                let tracked =
                    crate::workspace_manager::fixture::git(&request.workspace, &["ls-files"]);
                for path in tracked.lines() {
                    crate::workspace_manager::fixture::remove_file(&request.workspace.join(path));
                }
                Ok(exited(0, format!("{id} worked\n")))
            }
            crate::runner::invocation::AttemptRole::Worker => {
                let (path, id) = writes
                    .get(key.0 as usize)
                    .cloned()
                    .unwrap_or_else(|| (format!("unknown-{}.txt", key.0), "unknown"));
                write_file(
                    &request.workspace.join(&path),
                    format!("{id} attempt {}\n", attempt.0).as_bytes(),
                );
                Ok(exited(0, format!("{id} worked\n")))
            }
            crate::runner::invocation::AttemptRole::Gate(_)
                if failing.contains(&(key.0, attempt.0)) =>
            {
                Ok(exited(1, format!("{GATE_DIAGNOSTIC} (exit 1)\n")))
            }
            _ => Ok(exited(0, String::new())),
        }
    })
}

pub(in crate::engine::topology) struct WideEnv {
    pub(in crate::engine::topology) answers:
        Arc<dyn crate::interaction::AnswerSource + Send + Sync>,
    pub(in crate::engine::topology) halts_run: bool,
    pub(in crate::engine::topology) harness: Arc<Mutex<HookHarness>>,
    pub(in crate::engine::topology) runner: Arc<RecordingRunner>,
    pub(in crate::engine::topology) adapters: Arc<ScaffoldAdapters>,
    pub(in crate::engine::topology) plans: Arc<WidePlans>,
    pub(in crate::engine::topology) paths: crate::rundir::RunPaths,
    pub(in crate::engine::topology) log: PathBuf,
    pub(in crate::engine::topology) inputs: FrozenInputs,
    pub(in crate::engine::topology) max_parallel: u32,
    pub(in crate::engine::topology) fixture: Fixture,
}

pub(in crate::engine::topology) struct Wide {
    pub(in crate::engine::topology) run: super::super::run::TopologyRun,
    pub(in crate::engine::topology) env: WideEnv,
}

impl Wide {
    pub(in crate::engine::topology) fn started(
        tag: &str,
        tasks: &[WideTask],
        max_parallel: u32,
    ) -> Self {
        Self::started_with(
            tag,
            tasks,
            max_parallel,
            WidePlans::default(),
            RecordingRunner::new().answering(wide_responder(tasks, &[])),
        )
    }

    pub(in crate::engine::topology) fn started_with(
        tag: &str,
        tasks: &[WideTask],
        max_parallel: u32,
        plans: WidePlans,
        runner: RecordingRunner,
    ) -> Self {
        Self::started_under(
            tag,
            tasks,
            max_parallel,
            plans,
            runner,
            super::super::select::Ceiling::unlimited(),
        )
    }

    pub(in crate::engine::topology) fn started_under(
        tag: &str,
        tasks: &[WideTask],
        max_parallel: u32,
        plans: WidePlans,
        runner: RecordingRunner,
        ceiling: super::super::select::Ceiling,
    ) -> Self {
        let fixture = Fixture::created(tag);
        let plan = wide_plan(tasks);
        let started = run_started_of(&fixture, &plan, max_parallel, plans.reviewers >= 2);
        let inputs = FrozenInputs {
            plan,
            normalized_plan_digest: NORMALIZED_DIGEST.to_owned(),
        };
        let public =
            crate::rundir::public_dir(&fixture.base, crate::workspace_manager::fixture::RUN_ID);
        let lock = crate::rundir::RunLock::acquire(&public).expect("the run lock");
        let worktree =
            crate::rundir::WorktreeLock::acquire_in(&fixture.base, &fixture.base.join(".git"))
                .expect("the worktree lease");
        let log_path = fixture.private.join("events.jsonl");
        let mut log = EventLog::open(EventSite::OpenLog, &log_path, &mut Vec::new())
            .expect("open the schema-4 log");
        let event = TopologyEvent {
            ts: <super::super::seams::SystemClock as super::super::seams::TimeSource>::now_rfc3339(
                &super::super::seams::SystemClock,
            ),
            body: TopologyEventBody::RunStarted {
                data: Box::new(started.clone()),
            },
        };
        let (line, checked) = TopologyLine::round_trip(&event).expect("run_started round-trips");
        let mut fold = TopologyFold::new(inputs.clone());
        let delta = fold
            .plan_transition(&checked)
            .expect("the fold takes run_started");
        log.append_topology_hooked(
            site_for(&checked.body),
            &line,
            &mut crate::events::log::NoEventHooks,
        )
        .expect("append run_started");
        fold.apply_delta(delta);
        fixture
            .manager
            .create_ref_zero_old(
                &mut crate::workspace_manager::NoHooks,
                crate::topology::effects::RefSite::CreateIntegration,
                started.integration_ref.as_str(),
                &fixture.head,
            )
            .expect("the integration ref");
        let digest = crate::events::log::first_line_digest(line.committed_bytes())
            .expect("a committed first line");
        let mut handle =
            super::super::recover::RunHandle::created(started, digest, log, fold, lock, worktree);
        handle.events.push(checked);
        let run = super::super::run::TopologyRun::resumed(handle, inputs.clone(), ceiling);
        runner.watching(&log_path);
        let paths = scaffold_run_paths(&fixture);
        Self {
            run,
            env: WideEnv {
                answers: Arc::new(crate::interaction::UnattendedAnswers),
                halts_run: false,
                harness: Arc::new(Mutex::new(HookHarness::new())),
                runner: Arc::new(runner),
                adapters: Arc::new(ScaffoldAdapters::new()),
                plans: Arc::new(plans),
                paths,
                log: log_path,
                inputs,
                max_parallel,
                fixture,
            },
        }
    }
}

impl WideEnv {
    pub(in crate::engine::topology) fn seams(&self) -> super::super::run::RunSeams<'_> {
        super::super::run::RunSeams {
            manager: &self.fixture.manager,
            clock: &super::super::seams::SystemClock,
            sleeper: &NoSleep,
            runner: &*self.runner,
            adapters: &*self.adapters,
            paths: &self.paths,
            plans: &*self.plans,
            reviews: &crate::engine::attempt::LegacyReviewPasses,
            input_policy: &crate::engine::attempt::LegacyReviewInputPolicy,
            answers: &*self.answers,
            ids: &super::super::seams::RealIds,
            halts_run: self.halts_run,
        }
    }

    pub(in crate::engine::topology) fn pipelines(
        &self,
    ) -> super::super::coordinator::PipelineSeams {
        self.pipelines_limited(SlotLimitsOf::Defaulted)
    }

    pub(in crate::engine::topology) fn pipelines_limited(
        &self,
        limits: SlotLimitsOf,
    ) -> super::super::coordinator::PipelineSeams {
        let harness = Arc::clone(&self.harness);
        let slots = match limits {
            SlotLimitsOf::Defaulted => {
                super::super::identity::SlotLimits::defaulted(self.max_parallel)
            }
            SlotLimitsOf::Exactly(per_agent, per_pool) => {
                super::super::identity::SlotLimits::new(per_agent, per_pool).expect("slot limits")
            }
        };
        let runner: Arc<dyn Runner> = Arc::clone(&self.runner) as Arc<dyn Runner>;
        let adapters: Arc<dyn crate::agent::AdapterSource + Send + Sync> =
            Arc::clone(&self.adapters) as Arc<dyn crate::agent::AdapterSource + Send + Sync>;
        let plans: Arc<dyn super::super::attempt::AttemptPlans + Send + Sync> =
            Arc::clone(&self.plans) as Arc<dyn super::super::attempt::AttemptPlans + Send + Sync>;
        super::super::coordinator::PipelineSeams {
            manager: self.fixture.manager.clone(),
            runner,
            adapters,
            paths: self.paths.clone(),
            plans,
            reviews: Arc::new(crate::engine::attempt::LegacyReviewPasses),
            input_policy: Arc::new(crate::engine::attempt::LegacyReviewInputPolicy),
            hooks: Arc::new(move || {
                Box::new(super::super::seams::HarnessTopologyHooks::new(Arc::clone(
                    &harness,
                ))) as Box<dyn super::super::seams::TopologyHooks + Send>
            }),
            slots,
        }
    }

    pub(in crate::engine::topology) fn hooks(&self) -> super::super::seams::HarnessTopologyHooks {
        super::super::seams::HarnessTopologyHooks::new(Arc::clone(&self.harness))
    }

    pub(in crate::engine::topology) fn durable_events(&self) -> Vec<TopologyEvent> {
        let bytes = std::fs::read(&self.log).expect("read the log back");
        TopologyFold::parse_log(&bytes).expect("the log parses")
    }

    pub(in crate::engine::topology) fn head(&self, run: &super::super::run::TopologyRun) -> String {
        let integration = run
            .fold()
            .started()
            .expect("started")
            .integration_ref
            .clone();
        self.fixture
            .manager
            .direct_ref_target(integration.as_str())
            .expect("read the integration ref")
            .expect("the integration ref exists")
    }
}

#[derive(Debug, Clone, Copy)]
pub(in crate::engine::topology) enum SlotLimitsOf {
    Defaulted,
    Exactly(u32, u32),
}

pub(in crate::engine::topology) const DURABLE_INCARNATION: &str = "inc-1";

const PREVIOUS_PROCESS_RELEASE_BOUND: Duration = Duration::from_secs(20);

fn await_release_of_the_previous_process(public: &Path) {
    let started = crate::util::test_ambient::instant_now();
    while crate::rundir::observe_cleanup_hold(public, &mut crate::rundir::NoHooks)
        && started.elapsed() < PREVIOUS_PROCESS_RELEASE_BOUND
    {
        crate::workspace_manager::fixture::rest_within(
            Duration::from_millis(50),
            PREVIOUS_PROCESS_RELEASE_BOUND.saturating_sub(started.elapsed()),
        );
    }
}

pub(in crate::engine::topology) struct Certifying;

impl crate::runner::container::resolve::RunnerPreflight for Certifying {
    fn certify(&self, _policy: &RunnerPolicy) -> Result<(), UpstrokeError> {
        Ok(())
    }
}

fn durable_paths(fixture: &Fixture) -> crate::rundir::RunPaths {
    crate::rundir::RunPaths::with_private_root(
        &fixture.base,
        crate::workspace_manager::fixture::RUN_ID,
        &fixture.private,
    )
}

pub(super) fn durable_repo_key(fixture: &Fixture) -> crate::rundir::RepoKey {
    crate::rundir::RepoKey::v1(
        &std::fs::canonicalize(fixture.base.join(".git")).expect("the fixture's git dir"),
    )
}

impl Wide {
    pub(in crate::engine::topology) fn durable(
        tag: &str,
        tasks: &[WideTask],
        max_parallel: u32,
        plans: WidePlans,
        runner: RecordingRunner,
    ) -> Self {
        Self::durable_under(
            tag,
            tasks,
            max_parallel,
            plans,
            runner,
            super::super::select::Ceiling::unlimited(),
        )
    }

    pub(in crate::engine::topology) fn durable_under(
        tag: &str,
        tasks: &[WideTask],
        max_parallel: u32,
        plans: WidePlans,
        runner: RecordingRunner,
        ceiling: super::super::select::Ceiling,
    ) -> Self {
        Self::durable_with(
            tag,
            tasks,
            max_parallel,
            plans,
            runner,
            ceiling,
            &DurableIdentity {
                incarnation: DURABLE_INCARNATION.to_owned(),
                runner: None,
            },
        )
    }

    pub(in crate::engine::topology) fn durable_contained(
        tag: &str,
        tasks: &[WideTask],
        max_parallel: u32,
        plans: WidePlans,
        runner: RecordingRunner,
        incarnation: &str,
    ) -> Self {
        Self::durable_with(
            tag,
            tasks,
            max_parallel,
            plans,
            runner,
            super::super::select::Ceiling::unlimited(),
            &DurableIdentity {
                incarnation: incarnation.to_owned(),
                runner: Some(container_policy()),
            },
        )
    }

    fn durable_with(
        tag: &str,
        tasks: &[WideTask],
        max_parallel: u32,
        plans: WidePlans,
        runner: RecordingRunner,
        ceiling: super::super::select::Ceiling,
        identity: &DurableIdentity,
    ) -> Self {
        Self::durable_over(
            Fixture::created(tag),
            tasks,
            max_parallel,
            plans,
            runner,
            ceiling,
            identity,
        )
    }

    pub(in crate::engine::topology) fn durable_based(
        tag: &str,
        below: &Path,
        tasks: &[WideTask],
        max_parallel: u32,
        plans: WidePlans,
        runner: RecordingRunner,
    ) -> Self {
        Self::durable_over(
            Fixture::created_based(tag, below),
            tasks,
            max_parallel,
            plans,
            runner,
            super::super::select::Ceiling::unlimited(),
            &DurableIdentity {
                incarnation: DURABLE_INCARNATION.to_owned(),
                runner: None,
            },
        )
    }

    fn durable_over(
        mut fixture: Fixture,
        tasks: &[WideTask],
        max_parallel: u32,
        plans: WidePlans,
        runner: RecordingRunner,
        ceiling: super::super::select::Ceiling,
        identity: &DurableIdentity,
    ) -> Self {
        let run_id = crate::workspace_manager::fixture::RUN_ID;
        if identity.incarnation != DURABLE_INCARNATION {
            fixture.manager = WorkspaceManager::derive(
                &fixture.base,
                &fixture.private,
                run_id,
                &identity.incarnation,
            )
            .expect("derive the durable run's manager for its incarnation");
        }
        let plan = wide_plan(tasks);
        let paths = durable_paths(&fixture);
        paths.create().expect("the durable run's directories");
        let recorded = run_started_of(&fixture, &plan, max_parallel, plans.reviewers >= 2);
        let started = RunStarted4 {
            run_id: run_id.to_owned(),
            incarnation: IncarnationId(identity.incarnation.clone()),
            branch: format!("upstroke/run-{run_id}"),
            integration_ref: GitRef(format!("refs/heads/upstroke/run-{run_id}")),
            private_dir: paths.private.to_string_lossy().into_owned(),
            runner: identity
                .runner
                .clone()
                .unwrap_or_else(|| recorded.runner.clone()),
            ..recorded
        };
        let inputs = FrozenInputs {
            plan,
            normalized_plan_digest: NORMALIZED_DIGEST.to_owned(),
        };
        let lock = crate::rundir::RunLock::acquire(&paths.public).expect("the run lock");
        let worktree =
            crate::rundir::WorktreeLock::acquire_in(&fixture.base, &fixture.base.join(".git"))
                .expect("the worktree lease");
        let log_path = paths.public.join(crate::rundir::EVENT_LOG);
        let mut log = EventLog::open(EventSite::OpenLog, &log_path, &mut Vec::new())
            .expect("open the durable run's log");
        let event = TopologyEvent {
            ts: <super::super::seams::SystemClock as super::super::seams::TimeSource>::now_rfc3339(
                &super::super::seams::SystemClock,
            ),
            body: TopologyEventBody::RunStarted {
                data: Box::new(started.clone()),
            },
        };
        let (line, checked) = TopologyLine::round_trip(&event).expect("run_started round-trips");
        let mut fold = TopologyFold::new(inputs.clone());
        let delta = fold
            .plan_transition(&checked)
            .expect("the fold takes run_started");
        log.append_topology_hooked(
            site_for(&checked.body),
            &line,
            &mut crate::events::log::NoEventHooks,
        )
        .expect("append run_started");
        fold.apply_delta(delta);
        let digest = crate::events::log::first_line_digest(line.committed_bytes())
            .expect("a committed first line");

        let repo_key = durable_repo_key(&fixture);
        let public = std::fs::canonicalize(&paths.public)
            .expect("the public directory")
            .display()
            .to_string();
        crate::rundir::stage_owner_record(
            &paths.private,
            &crate::rundir::OwnerRecord {
                run_id: run_id.to_owned(),
                repo_key: repo_key.as_str().to_owned(),
                public_dir: public.clone(),
                incarnation: identity.incarnation.clone(),
                runner: started.runner.clone(),
            },
            &mut crate::rundir::NoHooks,
        )
        .expect("stage the owner record");
        crate::rundir::publish_owner_record(&paths.private, &mut crate::rundir::NoHooks)
            .expect("publish the owner record");
        crate::rundir::stage_commit_record(
            &paths.private,
            &crate::rundir::CommitRecord {
                run_id: run_id.to_owned(),
                repo_key: repo_key.as_str().to_owned(),
                public_dir: public,
                incarnation: identity.incarnation.clone(),
                run_started_sha256: digest.clone(),
            },
            &mut crate::rundir::NoHooks,
        )
        .expect("stage the commit record");
        crate::rundir::publish_commit_record(&paths.private, &mut crate::rundir::NoHooks)
            .expect("publish the commit record");
        fixture
            .manager
            .create_ref_zero_old(
                &mut crate::workspace_manager::NoHooks,
                crate::topology::effects::RefSite::CreateIntegration,
                started.integration_ref.as_str(),
                &fixture.head,
            )
            .expect("the integration ref");

        let mut handle =
            super::super::recover::RunHandle::created(started, digest, log, fold, lock, worktree);
        handle.events.push(checked);
        let run = super::super::run::TopologyRun::resumed(handle, inputs.clone(), ceiling);
        runner.watching(&log_path);
        Self {
            run,
            env: WideEnv {
                answers: Arc::new(crate::interaction::UnattendedAnswers),
                halts_run: false,
                harness: Arc::new(Mutex::new(HookHarness::new())),
                runner: Arc::new(runner),
                adapters: Arc::new(ScaffoldAdapters::new()),
                plans: Arc::new(plans),
                paths,
                log: log_path,
                inputs,
                max_parallel,
                fixture,
            },
        }
    }

    pub(in crate::engine::topology) fn resume(
        self,
        incarnation: &str,
        runner: RecordingRunner,
        ceiling: super::super::select::Ceiling,
    ) -> Result<(super::super::recover::Recovered, Self), UpstrokeError> {
        let Self { run, env } = self;
        drop(run);
        env.resume(incarnation, runner, ceiling)
    }
}

impl WideEnv {
    pub(in crate::engine::topology) fn adopted(
        root: PathBuf,
        tasks: &[WideTask],
        max_parallel: u32,
        plans: WidePlans,
    ) -> Self {
        Self::adopted_over(Fixture::adopt(root), tasks, max_parallel, plans)
    }

    pub(in crate::engine::topology) fn adopted_over(
        fixture: Fixture,
        tasks: &[WideTask],
        max_parallel: u32,
        plans: WidePlans,
    ) -> Self {
        let paths = durable_paths(&fixture);
        let log = paths.public.join(crate::rundir::EVENT_LOG);
        Self {
            answers: Arc::new(crate::interaction::UnattendedAnswers),
            halts_run: false,
            harness: Arc::new(Mutex::new(HookHarness::new())),
            runner: Arc::new(RecordingRunner::new()),
            adapters: Arc::new(ScaffoldAdapters::new()),
            plans: Arc::new(plans),
            paths,
            log,
            inputs: FrozenInputs {
                plan: wide_plan(tasks),
                normalized_plan_digest: NORMALIZED_DIGEST.to_owned(),
            },
            max_parallel,
            fixture,
        }
    }

    pub(in crate::engine::topology) fn resume(
        self,
        incarnation: &str,
        runner: RecordingRunner,
        ceiling: super::super::select::Ceiling,
    ) -> Result<(super::super::recover::Recovered, Wide), UpstrokeError> {
        let runtime = crate::runner::container::FakeRuntime::new(
            crate::runner::container::runtime::ContainerTrace::default(),
        );
        let liveness = crate::runner::container::FakeOwnerLiveness::new();
        let mut hooks = self.hooks();
        self.resume_over(
            incarnation,
            runner,
            ceiling,
            &ResumingOver {
                runtime: &runtime,
                liveness: &liveness,
                preflight: &Certifying,
                awaits_release: true,
            },
            &mut hooks,
        )
    }

    pub(in crate::engine::topology) fn resume_over(
        self,
        incarnation: &str,
        runner: RecordingRunner,
        ceiling: super::super::select::Ceiling,
        over: &ResumingOver<'_>,
        hooks: &mut dyn super::super::seams::TopologyHooks,
    ) -> Result<(super::super::recover::Recovered, Wide), UpstrokeError> {
        self.try_resume_over(incarnation, runner, ceiling, over, hooks)
            .map_err(|failed| failed.0)
    }

    pub(in crate::engine::topology) fn try_resume_over(
        mut self,
        incarnation: &str,
        runner: RecordingRunner,
        ceiling: super::super::select::Ceiling,
        over: &ResumingOver<'_>,
        hooks: &mut dyn super::super::seams::TopologyHooks,
    ) -> Result<(super::super::recover::Recovered, Wide), Box<(UpstrokeError, Self)>> {
        let run_id = crate::workspace_manager::fixture::RUN_ID;
        self.harness
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .disarm();
        if over.awaits_release {
            await_release_of_the_previous_process(&self.paths.public);
        }
        let manager = match WorkspaceManager::derive(
            &self.fixture.base,
            &self.fixture.private,
            run_id,
            incarnation,
        ) {
            Ok(manager) => manager,
            Err(error) => return Err(Box::new((error, self))),
        };
        let root = match super::super::recover::chain::RootDerived::derive_with(
            &self.fixture.base,
            run_id,
            None,
            TOPOLOGY_SCHEMA,
        ) {
            Ok(root) => root,
            Err(error) => return Err(Box::new((error, self))),
        };
        let git_dir = self.fixture.base.join(".git");
        let repo_key = durable_repo_key(&self.fixture);
        let view = crate::runner::container::DisposableDirView::new(
            crate::runner::container::runtime::ContainerTrace::default(),
        );
        let today = crate::config::RunnerSelection::host_default();
        let incarnation = IncarnationId(incarnation.to_owned());
        let mut warnings = Vec::new();
        let recovered = super::super::recover::run_recovery_order(
            root,
            &super::super::recover::ResumeSeams {
                repo_root: &self.fixture.base,
                worktree_git_dir: &git_dir,
                repo_key: &repo_key,
                incarnation: &incarnation,
                inputs: self.inputs.clone(),
                today: &today,
                runtime: over.runtime,
                liveness: over.liveness,
                view: &view,
                preflight: over.preflight,
                refs: &manager,
                manager: &manager,
                clock: &super::super::seams::SystemClock,
            },
            hooks,
            &mut warnings,
        );
        let (recovered, handle) = match recovered {
            Ok(recovered) => recovered,
            Err(error) => return Err(Box::new((error, self))),
        };
        self.fixture.manager = manager;
        runner.watching(&self.log);
        self.runner = Arc::new(runner);
        let run = super::super::run::TopologyRun::resumed(handle, self.inputs.clone(), ceiling);
        Ok((recovered, Wide { run, env: self }))
    }
}
