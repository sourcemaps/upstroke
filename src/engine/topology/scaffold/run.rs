use super::*;

pub(super) fn scaffold_run_paths(fixture: &Fixture) -> crate::rundir::RunPaths {
    let paths = crate::rundir::RunPaths::with_private_root(
        &fixture.base,
        "01SCAFFOLD00000000000000AA",
        &fixture.root.join("home"),
    );
    paths.create().expect("the scaffold's run directories");
    paths
}

pub(in crate::engine::topology) struct Run {
    pub(in crate::engine::topology) paths: crate::rundir::RunPaths,
    pub(in crate::engine::topology) harness: Arc<Mutex<HookHarness>>,
    pub(in crate::engine::topology) hooks: Hooks,
    pub(in crate::engine::topology) timeline: Timeline,
    pub(in crate::engine::topology) emitter: FoldedEmitter,
    pub(in crate::engine::topology) runner: RecordingRunner,
    pub(in crate::engine::topology) invocations:
        crate::engine::topology::identity::InvocationLedger,
    pub(in crate::engine::topology) reservations: crate::engine::topology::identity::Reservations,
    pub(in crate::engine::topology) verify_gates: Vec<super::super::attempt::GatePlan>,
    pub(in crate::engine::topology) verify_reviewers: Vec<super::super::attempt::ReviewerPlan>,
    pub(in crate::engine::topology) verify_review: VerifyReview,
    pub(in crate::engine::topology) ids_source: super::super::seams::RealIds,
    pub(in crate::engine::topology) fixture: Fixture,
}

impl super::super::integrate::IntegrationJournal for Run {
    fn emit(&mut self, body: TopologyEventBody) -> Result<(), UpstrokeError> {
        self.emitter
            .emit(body, &mut self.hooks)
            .map_err(|failure| failure.discharging(&mut self.invocations))
    }

    fn fold(&self) -> &TopologyFold {
        self.emitter.fold()
    }

    fn hooks(&mut self) -> &mut dyn super::super::seams::TopologyHooks {
        &mut self.hooks
    }

    fn converted(&mut self, key: TaskKey) -> Result<(), UpstrokeError> {
        self.reservations.convert(
            key,
            crate::engine::topology::identity::ReservationKind::Integration,
        )
    }
}

#[derive(Debug, Clone)]
pub(in crate::engine::topology) enum VerifyReview {
    Passed,
    NeedsChanges,
    NeedsHuman,
    Unavailable(crate::ir::OutcomeStatus),
}

struct ScaffoldReviews {
    outcome: VerifyReview,
}

impl super::super::attempt::ReviewPasses for ScaffoldReviews {
    fn run(
        &self,
        cx: &crate::review::ReviewCx<'_>,
        runner: &dyn Runner,
        invocations: &crate::review::ReviewInvocations,
    ) -> Result<crate::review::ReviewOutcome, UpstrokeError> {
        let request = crate::runner::review_request(
            CommandSpec::new(cx.adapter.id()).arg("--review"),
            cx.workspace.to_path_buf(),
            AgentId::new(cx.adapter.id()),
            cx.timeout,
            invocations.pass.clone(),
        );
        if let Err(error) = runner.run_blocking(&request) {
            if error.is_cancelled() || error.fate.is_unresolved() {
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
                transcript: PathBuf::new(),
                never_started,
            });
        }
        let result = match &self.outcome {
            VerifyReview::Passed => crate::review::ReviewResult::Judged(crate::ir::Verdict {
                pass: true,
                reasons: Vec::new(),
                required_changes: Vec::new(),
                needs_human: false,
            }),
            VerifyReview::NeedsChanges => crate::review::ReviewResult::Judged(crate::ir::Verdict {
                pass: false,
                reasons: vec!["the proposed tree regresses merged behaviour".to_owned()],
                required_changes: vec!["restore it".to_owned()],
                needs_human: false,
            }),
            VerifyReview::NeedsHuman => crate::review::ReviewResult::Judged(crate::ir::Verdict {
                pass: false,
                reasons: vec!["a person must decide this integration".to_owned()],
                required_changes: Vec::new(),
                needs_human: true,
            }),
            VerifyReview::Unavailable(status) => crate::review::ReviewResult::Unavailable {
                status: *status,
                detail: "the integration reviewer was unavailable".to_owned(),
                limit_message: None,
            },
        };
        Ok(crate::review::ReviewOutcome {
            result,
            cost_usd: Some(0.2),
            invocations: 1,
            transcript: PathBuf::new(),
            never_started: false,
        })
    }
}

impl super::super::integrate::Verification for Run {
    fn verify(
        &mut self,
        request: &super::super::integrate::VerifyRequest<'_>,
    ) -> Result<super::super::integrate::Verified, UpstrokeError> {
        use super::super::attempt::{
            Judge, JudgeIdentities, JudgeNames, SnapshotDisposal, SnapshotOf, Subject,
        };
        let manager = self.fixture.manager.clone();
        let parent = if request.already_present {
            self.base().0
        } else {
            request.head.0.clone()
        };
        let tree = if request.already_present {
            request.candidate.commit_sha.0.clone()
        } else {
            request.proposed.0.clone()
        };
        let diff = manager.candidate_diff(request.staging, &parent, &tree)?;
        let inputs = super::super::attempt::ReviewInputs {
            title: "integration".to_owned(),
            body: String::new(),
            acceptance: vec!["it integrates".to_owned()],
            diff,
            artifacts: Vec::new(),
            decisions: Vec::new(),
            stem: format!("s{}", request.sequence.0),
        };
        let gates = self.verify_gates.clone();
        let reviewers = self.verify_reviewers.clone();
        let reviews = ScaffoldReviews {
            outcome: self.verify_review.clone(),
        };
        let adapters = ScaffoldAdapters::new();
        let proposed = crate::workspace_manager::ObjectId::new(request.proposed.0.clone())
            .expect("the proposed commit is an object id");
        let onto = crate::workspace_manager::ObjectId::new(request.head.0.clone())
            .expect("the request's head is an object id");
        let identities = super::super::identity::SequenceIdentities::new(request.sequence);
        let mut judge = Judge {
            manager: &manager,
            hooks: &mut self.hooks,
            runner: &self.runner,
            standing: super::super::select::Standing::of(
                self.emitter.fold(),
                &identities.gate(0, 0),
            ),
            registrar: &std::sync::Mutex::new(&mut self.invocations),
            carried: &super::super::preflight::Carried::default(),
            adapters: &adapters,
            paths: &self.paths,
            reviews: &reviews,
        };
        match judge.judge(
            &Subject {
                snapshot: SnapshotOf::Commit {
                    commit: proposed,
                    onto,
                },
                disposal: SnapshotDisposal::AfterTheTerminal,
                names: JudgeNames::Integration {
                    sequence: u64::from(request.sequence.0),
                },
                identities: JudgeIdentities::Sequence(identities),
                stem: format!("integration-s{}", request.sequence.0),
                gates: &gates,
                reviewers: &reviewers,
                inputs: &inputs,
                prior_failure: None,
                invocations: &move |pass| crate::review::ReviewInvocations {
                    pass: identities.review_pass(pass, 0),
                    reask: identities.review_reask(pass, 0),
                },
            },
            &mut super::super::attempt::NoReviewAccount,
        ) {
            Ok(judgement) => Ok(super::super::integrate::Verified::Judged(judgement)),
            Err(super::super::attempt::JudgeError::Runner(error)) => {
                Ok(super::super::integrate::Verified::Unavailable {
                    kind: crate::topology::events::InfrastructureKind::RunnerSpawnFailure,
                    detail: error.to_string(),
                    reviews: Vec::new(),
                })
            }
            Err(super::super::attempt::JudgeError::Other(error)) => Err(error),
        }
    }

    fn ids(&self) -> &dyn super::super::seams::IdSource {
        &self.ids_source
    }
}

impl Run {
    pub(in crate::engine::topology) fn started(tag: &str) -> Self {
        let mut run = Self::bare(tag);
        let started = run_started(&run.fixture);
        Self::begin(&mut run, started);
        run
    }

    fn bare(tag: &str) -> Self {
        let fixture = Fixture::created(tag);
        let harness = Arc::new(Mutex::new(HookHarness::new()));
        let timeline = Timeline::default();
        let log = EventLog::open(
            EventSite::OpenLog,
            &fixture.private.join("events.jsonl"),
            &mut Vec::new(),
        )
        .expect("open the schema-4 log");
        Self {
            emitter: FoldedEmitter {
                log,
                fold: TopologyFold::new(FrozenInputs {
                    plan: plan(),
                    normalized_plan_digest: NORMALIZED_DIGEST.to_owned(),
                }),
                hooks: Box::new(TimelineEvents {
                    inner: crate::events::log::HarnessEventHooks::new(Arc::clone(&harness)),
                    timeline: timeline.clone(),
                }),
                clock: super::super::seams::SystemClock,
            },
            hooks: Hooks::new(&harness, &timeline),
            invocations: crate::engine::topology::identity::InvocationLedger::new(),
            reservations: crate::engine::topology::identity::Reservations::new(),
            runner: RecordingRunner::new(),
            verify_gates: Vec::new(),
            verify_reviewers: Vec::new(),
            verify_review: VerifyReview::Passed,
            ids_source: super::super::seams::RealIds,
            timeline,
            harness,
            paths: scaffold_run_paths(&fixture),
            fixture,
        }
    }

    fn begin(run: &mut Self, started: RunStarted4) {
        let integration_ref = started.integration_ref.clone();
        run.emitter
            .emit(
                TopologyEventBody::RunStarted {
                    data: Box::new(started),
                },
                &mut run.hooks,
            )
            .expect("run_started");
        run.fixture
            .manager
            .create_ref_zero_old(
                run.hooks.effects(),
                crate::topology::effects::RefSite::CreateIntegration,
                integration_ref.as_str(),
                &run.fixture.head,
            )
            .expect("the integration ref");
        run.runner.watching(run.emitter.log.path());
    }

    pub(in crate::engine::topology) fn started_with_max_defers(tag: &str, max_defers: u32) -> Self {
        let mut run = Self::bare(tag);
        let mut started = run_started(&run.fixture);
        started.limits.max_defers = max_defers;
        Self::begin(&mut run, started);
        run
    }

    pub(in crate::engine::topology) fn wake_deferred(&mut self) {
        self.emitter
            .emit(
                TopologyEventBody::DeferWaitElapsed {
                    data: crate::topology::events::DeferWaitElapsed4 {
                        waited_ms: 1,
                        round: 1,
                    },
                },
                &mut self.hooks,
            )
            .expect("defer_wait_elapsed");
    }

    pub(in crate::engine::topology) fn manager(&self) -> &WorkspaceManager {
        &self.fixture.manager
    }

    pub(in crate::engine::topology) fn base(&self) -> CommitSha {
        CommitSha(self.fixture.head.clone())
    }

    pub(in crate::engine::topology) fn predicted(&self, key: TaskKey) -> PathSet {
        self.emitter
            .fold()
            .predicted_region(key)
            .expect("the scaffold's run has started, so its registry answers")
    }

    pub(in crate::engine::topology) fn observed(
        &self,
        site: EffectSiteId,
        phase: HookPhase,
    ) -> bool {
        self.harness
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .observed(site, phase)
    }

    pub(in crate::engine::topology) fn order_of(
        &self,
        site: EffectSiteId,
        phase: HookPhase,
    ) -> Option<usize> {
        self.timeline.positions(site, phase).first().copied()
    }

    pub(in crate::engine::topology) fn must_order_of(
        &self,
        site: EffectSiteId,
        phase: HookPhase,
    ) -> usize {
        self.order_of(site, phase)
            .unwrap_or_else(|| panic!("nothing drove `{site}` at its `{phase}` phase"))
    }

    pub(in crate::engine::topology) fn mark(&self) -> usize {
        self.timeline.mark()
    }

    pub(in crate::engine::topology) fn order_after(
        &self,
        mark: usize,
        site: EffectSiteId,
        phase: HookPhase,
    ) -> usize {
        self.timeline
            .positions(site, phase)
            .into_iter()
            .find(|position| *position >= mark)
            .unwrap_or_else(|| {
                panic!("nothing drove `{site}` at its `{phase}` phase after position {mark}")
            })
    }

    pub(in crate::engine::topology) fn count_after(
        &self,
        mark: usize,
        site: EffectSiteId,
        phase: HookPhase,
    ) -> usize {
        self.timeline
            .positions(site, phase)
            .into_iter()
            .filter(|position| *position >= mark)
            .count()
    }

    pub(in crate::engine::topology) fn arm(
        &mut self,
        site: EffectSiteId,
        phase: HookPhase,
        injection: Injection,
    ) {
        self.hooks.arm(site, phase, injection);
    }

    pub(in crate::engine::topology) fn arm_point(
        &mut self,
        site: EffectSiteId,
        point: SubEffectPoint,
        mode: InjectionMode,
    ) {
        self.harness
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .arm(site, point, mode)
            .expect("the site exposes this point in this mode");
    }

    pub(in crate::engine::topology) fn task_state(&self, key: TaskKey) -> TaskState {
        self.emitter.task(key).state
    }
}

impl Run {
    pub(in crate::engine::topology) fn adopt(root: PathBuf) -> Self {
        let fixture = Fixture::adopt(root);
        let harness = Arc::new(Mutex::new(HookHarness::new()));
        let timeline = Timeline::default();
        let log_path = fixture.private.join("events.jsonl");
        let bytes = std::fs::read(&log_path).expect("the child's log survives it");
        let events = TopologyFold::parse_log(&bytes).expect("the child's log parses");
        let fold = TopologyFold::replay(
            FrozenInputs {
                plan: plan(),
                normalized_plan_digest: NORMALIZED_DIGEST.to_owned(),
            },
            &events,
        )
        .expect("the child's log replays");
        let log = EventLog::open(EventSite::OpenLog, &log_path, &mut Vec::new())
            .expect("reopen the schema-4 log");
        let adopted = Self {
            emitter: FoldedEmitter {
                log,
                fold,
                hooks: Box::new(TimelineEvents {
                    inner: crate::events::log::HarnessEventHooks::new(Arc::clone(&harness)),
                    timeline: timeline.clone(),
                }),
                clock: super::super::seams::SystemClock,
            },
            hooks: Hooks::new(&harness, &timeline),
            runner: RecordingRunner::new(),
            invocations: crate::engine::topology::identity::InvocationLedger::new(),
            reservations: crate::engine::topology::identity::Reservations::new(),
            verify_gates: Vec::new(),
            verify_reviewers: Vec::new(),
            verify_review: VerifyReview::Passed,
            ids_source: super::super::seams::RealIds,
            timeline,
            harness,
            paths: scaffold_run_paths(&fixture),
            fixture,
        };
        adopted.runner.watching(adopted.emitter.log.path());
        adopted
    }

    pub(in crate::engine::topology) fn hand_off(&self, dir: &Path) {
        write_file(
            &dir.join(HANDOFF),
            self.fixture.root.to_string_lossy().as_bytes(),
        );
    }

    pub(in crate::engine::topology) fn dispatch(
        &mut self,
        key: TaskKey,
        generation: u32,
    ) -> Dispatched {
        self.try_dispatch(key, generation).expect("dispatch")
    }

    pub(in crate::engine::topology) fn try_dispatch(
        &mut self,
        key: TaskKey,
        generation: u32,
    ) -> Result<Dispatched, UpstrokeError> {
        let request = DispatchRequest {
            key,
            generation: GenerationId(generation),
            base: self.base(),
            kind: DispatchKind::Ordinary {
                paths: self.predicted(key),
            },
        };
        dispatch(
            &self.fixture.manager,
            &mut self.hooks,
            &mut self.emitter,
            &request,
        )
        .map_err(|failure| failure.discharging(&mut self.invocations))
    }

    pub(in crate::engine::topology) fn spawn_repair(&mut self, root: TaskKey) -> TaskKey {
        let registry = self
            .emitter
            .fold()
            .registry()
            .expect("the run has a registry");
        let key = TaskKey(u32::try_from(registry.len()).expect("a small fixture registry"));
        let parent = registry.get(root).expect("the root is registered").clone();
        let mut entry = parent.clone();
        entry.key = key;
        entry.display_id =
            crate::ir::TaskId::from(repair_display_id(1, &parent.display_id).as_str());
        entry.origin = Origin::MergeRepair;
        entry.deps = Vec::new();
        entry.display_deps = Vec::new();
        entry.lineage = Some(Lineage {
            root,
            parent: root,
            index: 1,
        });
        self.emitter
            .emit(
                TopologyEventBody::TaskSpawned {
                    data: Box::new(TaskSpawned {
                        spawn: FrozenSpawn {
                            key,
                            entry,
                            admission: SpawnAdmission::Runnable,
                        },
                    }),
                },
                &mut self.hooks,
            )
            .expect("task_spawned");
        key
    }
}

impl Run {
    pub(in crate::engine::topology) fn commit_with(
        &self,
        parent: &str,
        file: &str,
        content: &str,
        message: &str,
    ) -> String {
        let repo = &self.fixture.base;
        let scratch = self.fixture.root.join(format!("scratch-{message}"));
        write_file(&scratch, content.as_bytes());
        let blob = crate::workspace_manager::fixture::git(
            repo,
            &[
                "hash-object",
                "-w",
                scratch.to_str().expect("a utf-8 scratch path"),
            ],
        );
        crate::workspace_manager::fixture::git(repo, &["read-tree", parent]);
        crate::workspace_manager::fixture::git(
            repo,
            &[
                "update-index",
                "--add",
                "--cacheinfo",
                &format!("100644,{blob},{file}"),
            ],
        );
        let tree = crate::workspace_manager::fixture::git(repo, &["write-tree"]);
        let commit = crate::workspace_manager::fixture::git(
            repo,
            &["commit-tree", &tree, "-p", parent, "-m", message],
        );
        crate::workspace_manager::fixture::git(repo, &["read-tree", "HEAD"]);
        commit
    }

    /// One commit on `parent` changing several paths at once: `Some(content)`
    /// writes the path, `None` removes it. A cherry-pick applies one commit's
    /// change against that commit's parent, so a candidate that has to
    /// conflict in several files must carry every one of those changes
    /// itself; a chain of one-file commits would pick only its tip.
    pub(in crate::engine::topology) fn commit_changing(
        &self,
        parent: &str,
        changes: &[(&str, Option<&str>)],
        message: &str,
    ) -> String {
        use crate::workspace_manager::fixture::git;

        let repo = &self.fixture.base;
        git(repo, &["read-tree", parent]);
        for (index, (file, content)) in changes.iter().enumerate() {
            match content {
                Some(content) => {
                    let scratch = self.fixture.root.join(format!("scratch-{message}-{index}"));
                    write_file(&scratch, content.as_bytes());
                    let blob = git(
                        repo,
                        &[
                            "hash-object",
                            "-w",
                            scratch.to_str().expect("a utf-8 scratch path"),
                        ],
                    );
                    git(
                        repo,
                        &[
                            "update-index",
                            "--add",
                            "--cacheinfo",
                            &format!("100644,{blob},{file}"),
                        ],
                    );
                }
                None => {
                    git(repo, &["update-index", "--force-remove", "--", file]);
                }
            }
        }
        let tree = git(repo, &["write-tree"]);
        let commit = git(repo, &["commit-tree", &tree, "-p", parent, "-m", message]);
        git(repo, &["read-tree", "HEAD"]);
        commit
    }

    pub(in crate::engine::topology) fn protect_candidate(
        &mut self,
        commit: &str,
    ) -> crate::topology::events::CandidateRef {
        let refname = "refs/upstroke/runs/run-1/candidates/k0/0".to_owned();
        self.fixture
            .manager
            .create_ref_zero_old(
                self.hooks.effects(),
                crate::topology::effects::RefSite::CreateCandidates,
                &refname,
                commit,
            )
            .expect("the authoritative candidates ref");
        crate::topology::events::CandidateRef {
            key: ALPHA,
            generation: GenerationId(0),
            commit_sha: CommitSha(commit.to_owned()),
            candidate_ref: GitRef(refname),
        }
    }
}

impl super::super::candidate::CandidateJournal for Run {
    fn emit(&mut self, body: TopologyEventBody) -> Result<(), UpstrokeError> {
        self.emitter
            .emit(body, &mut self.hooks)
            .map_err(|failure| failure.discharging(&mut self.invocations))
    }

    fn fold(&self) -> &TopologyFold {
        self.emitter.fold()
    }
}

impl Run {
    pub(in crate::engine::topology) fn queue_candidate(
        &mut self,
        key: TaskKey,
    ) -> crate::topology::events::CandidateRef {
        let path = format!("{key}-work.txt");
        let content = format!("work of task {key}\n");
        self.queue_candidate_editing(key, &path, &content)
    }

    pub(in crate::engine::topology) fn queue_candidate_editing(
        &mut self,
        key: TaskKey,
        path: &str,
        content: &str,
    ) -> crate::topology::events::CandidateRef {
        use super::super::candidate::{
            JudgedTree, append_candidate_created, append_candidate_prepared, create_candidates_ref,
            pin_candidate, reclaim_after_creation, write_candidate_commit,
        };

        let generation =
            u32::try_from(self.emitter.task(key).generations.len()).expect("a small fixture");
        let dispatched = self.dispatch(key, generation);
        let binding = self.binding(key, 0);
        self.emitter
            .emit(
                TopologyEventBody::AttemptStarted {
                    data: crate::topology::events::AttemptStarted4 {
                        key,
                        generation: dispatched.generation,
                        attempt: AttemptNumber(1),
                        rung: 0,
                        binding,
                        pool: Some("scaffold-pool".to_owned()),
                        resume_session: None,
                        materialization_observed: None,
                    },
                },
                &mut self.hooks,
            )
            .expect("attempt_started");
        write_file(&dispatched.worktree.join(path), content.as_bytes());
        let manager = self.fixture.manager.clone();
        manager
            .candidate_stage(self.hooks.effects(), &dispatched.slot, &[])
            .expect("stage");
        let tree = manager
            .candidate_write_tree(self.hooks.effects(), &dispatched.slot)
            .expect("write-tree");
        let actual_paths = manager
            .changed_paths(&dispatched.slot, dispatched.base.as_str())
            .expect("changed paths");
        let judged = JudgedTree {
            key,
            generation: dispatched.generation,
            attempt: Box::new(AttemptRecord {
                attempt: 1,
                tier: "mid".to_owned(),
                model: format!("{}-mid-model", self.display_id(key)),
                pool: Some("scaffold-pool".to_owned()),
                resumed: false,
                duration: Duration::from_millis(5),
                cost_usd: Some(0.5),
                reviews: self
                    .emitter
                    .fold()
                    .registry()
                    .expect("a registry")
                    .get(key)
                    .expect("the task is registered")
                    .reviews
                    .obliged_lenses()
                    .into_iter()
                    .map(|lens| crate::events::ReviewRecord {
                        pass: lens.name().to_owned(),
                        agent: REVIEW_AGENT.to_owned(),
                        model: "scaffold-review-model".to_owned(),
                        adapter: None,
                        preflight_cli_version: None,
                        effort: None,
                        pool: None,
                        cost_usd: Some(0.1),
                        outcome: crate::events::ReviewPassOutcome::Passed,
                    })
                    .collect(),
                session_id: None,
                usage: None,
                failure: None,
            }),
            base_sha: dispatched.base.clone(),
            tree_sha: CommitSha(tree),
            message: format!("upstroke: {} attempt 1", self.display_id(key)),
            actual_paths: actual_paths.clone(),
            lease_effect: crate::topology::events::CandidateLeaseEffect::ReplacesPredicted {
                paths: actual_paths,
            },
        };
        let run_id = self
            .emitter
            .fold()
            .started()
            .expect("started")
            .run_id
            .clone();
        let unpinned =
            write_candidate_commit(&manager, &mut self.hooks, &run_id, judged).expect("commit");
        let pinned = pin_candidate(&manager, &mut self.hooks, unpinned).expect("pin");
        let promoting = append_candidate_prepared(self, pinned).expect("candidate_prepared");
        let candidate = promoting.candidate().clone();
        let referenced =
            create_candidates_ref(&manager, &mut self.hooks, promoting).expect("candidates ref");
        let created = append_candidate_created(self, referenced).expect("task_candidate_created");
        reclaim_after_creation(&manager, &mut self.hooks, &dispatched.slot, created)
            .expect("scrub");
        candidate
    }

    pub(in crate::engine::topology) fn display_id(&self, key: TaskKey) -> String {
        self.emitter
            .fold()
            .registry()
            .expect("a registry")
            .get(key)
            .expect("the task is registered")
            .display_id
            .as_str()
            .to_owned()
    }

    pub(in crate::engine::topology) fn integration_ref(&self) -> GitRef {
        self.emitter
            .fold()
            .started()
            .expect("started")
            .integration_ref
            .clone()
    }

    pub(in crate::engine::topology) fn head(&self) -> Option<String> {
        self.fixture
            .manager
            .direct_ref_target(self.integration_ref().as_str())
            .expect("read the integration ref")
    }

    pub(in crate::engine::topology) fn replay_twice_equal(&self) {
        let events = self.emitter.durable_events();
        let inputs = FrozenInputs {
            plan: plan(),
            normalized_plan_digest: NORMALIZED_DIGEST.to_owned(),
        };
        let first = TopologyFold::replay(inputs.clone(), &events).expect("the log replays");
        let second = TopologyFold::replay(inputs, &events).expect("the log replays again");
        assert_eq!(first.state(), second.state(), "two replays disagree");
        assert_eq!(
            self.emitter.fold().state(),
            first.state(),
            "the live fold and a replay of its own log disagree"
        );
    }
}

pub(in crate::engine::topology) const RETAINED_SESSION: &str = "session-01SCAFFOLD";

impl Run {
    pub(in crate::engine::topology) fn binding(&self, key: TaskKey, rung: u32) -> RungBinding {
        let entry = self
            .emitter
            .fold()
            .registry()
            .expect("a registry")
            .get(key)
            .expect("the task is registered");
        let frozen = entry
            .ladder
            .rungs
            .get(rung as usize)
            .expect("the ladder has this rung");
        let effort = entry.ladder.effort.implementation_for(frozen.tier);
        RungBinding::from_frozen(frozen, effort)
    }

    pub(in crate::engine::topology) fn attempt_plan(
        &self,
        key: TaskKey,
        attempt: u32,
    ) -> AttemptPlan {
        AttemptPlan {
            attempt: AttemptNumber(attempt),
            rung: 0,
            binding: self.binding(key, 0),
            pool: Some("scaffold-pool".to_owned()),
            credential_profile: None,
            resume_session: None,
            materialization_observed: None,
            agent: AgentId::new(AGENT),
            session_resume: true,
            worker: CommandSpec::new("worker").arg("--implement"),
            worker_timeout: Duration::from_secs(300),
            gates: vec![{
                let (command, timeout) = crate::gates::ShellGate {
                    name: "scaffold".to_owned(),
                    cmd: "gate --check".to_owned(),
                    timeout: Duration::from_secs(60),
                    shell: crate::gates::ShellKind::native(),
                }
                .command();
                GatePlan {
                    name: "scaffold".to_owned(),
                    command,
                    timeout,
                }
            }],
            reviewers: vec![
                ReviewerPlan {
                    agent: AgentId::new(AGENT),
                    profile: crate::review::profile_for(
                        AGENT,
                        "scaffold-model",
                        "primary",
                        Effort::High,
                    ),
                    lens: crate::review::Lens::Acceptance,
                    preflight_cli_version: Some("scaffold-cli/1".to_owned()),
                    timeout: Duration::from_secs(120),
                },
                ReviewerPlan {
                    agent: AgentId::new(REVIEW_AGENT),
                    profile: crate::review::profile_for(
                        REVIEW_AGENT,
                        "scaffold-second-model",
                        "second_opinion",
                        Effort::High,
                    ),
                    lens: crate::review::Lens::SecondOpinion,
                    preflight_cli_version: None,
                    timeout: Duration::from_secs(120),
                },
            ],
        }
    }

    pub(in crate::engine::topology) fn review_inputs(&self) -> super::super::attempt::ReviewInputs {
        super::super::attempt::ReviewInputs {
            title: "scaffold task".to_owned(),
            body: String::new(),
            acceptance: vec!["it works".to_owned()],
            diff: "diff --git a/a b/a\n".to_owned(),
            artifacts: Vec::new(),
            decisions: Vec::new(),
            stem: "scaffold".to_owned(),
        }
    }

    pub(in crate::engine::topology) fn retain(
        &mut self,
        key: TaskKey,
        generation: GenerationId,
        attempt: u32,
    ) {
        self.emitter
            .emit(
                TopologyEventBody::AttemptFinished {
                    data: Box::new(AttemptFinished4 {
                        key,
                        generation,
                        attempt: AttemptNumber(attempt),
                        record: Box::new(AttemptRecord {
                            attempt,
                            tier: "mid".to_owned(),
                            model: "alpha-mid-model".to_owned(),
                            pool: Some("scaffold-pool".to_owned()),
                            resumed: false,
                            duration: Duration::from_millis(7),
                            cost_usd: None,
                            reviews: Vec::new(),
                            session_id: Some(RETAINED_SESSION.to_owned()),
                            usage: None,
                            failure: Some(crate::events::FailureRecord {
                                kind: crate::ladder::FailureKind::GateFailed,
                                origin: crate::ladder::FailureOrigin::Worker,
                                reason: "the scaffold's judged failure".to_owned(),
                                detail: None,
                            }),
                        }),
                        settlement: AttemptSettlement::Retained {
                            retained_session: SessionId(RETAINED_SESSION.to_owned()),
                            retained_incarnation: Epoch(0),
                        },
                    }),
                },
                &mut self.hooks,
            )
            .expect("attempt_finished(retained)");
    }
}

const HANDOFF: &str = "fixture-root";

pub(in crate::engine::topology) const KILL_CHILD_BOUND: Duration = Duration::from_secs(120);

/// The handoff directory a kill child is pointed at, guarded.
///
/// It was `temp_dir()/upstroke-topo-<tag>-<pid>-<ordinal>`, created by the
/// parent and removed by nobody (`PR7-SCRATCH-FIXTURE-LEAK`, measured at 8
/// surviving directories per green suite run). This is the **parent's**
/// directory and the parent returns normally, so its guard runs; the child's
/// own fixture root is adopted and reclaimed separately
/// (`workspace_manager::fixture::Fixture::adopt`).
pub(in crate::engine::topology) fn kill_dir(tag: &str) -> crate::rundir::scratch_tree::ScratchTree {
    let parent = std::env::temp_dir();
    match crate::rundir::scratch_tree::acquire(&parent, tag) {
        Ok(tree) => tree,
        Err(refusal) => panic!(
            "a handoff directory for `{tag}` under {}: {refusal:?}",
            parent.display()
        ),
    }
}

pub(in crate::engine::topology) fn child_temporary_of(
    dir: &Path,
) -> [(&'static str, &std::ffi::OsStr); 3] {
    let dir = dir.as_os_str();
    [("TMPDIR", dir), ("TMP", dir), ("TEMP", dir)]
}

pub(in crate::engine::topology) fn kill_child_and_adopt(test: &str, dir: &Path, site: &str) -> Run {
    launch_the_kill_child_and_adopt(test, dir, site, &[])
}

pub(in crate::engine::topology) fn kill_child_and_adopt_in_a_scratch_tree(
    test: &str,
    site: &str,
) -> (crate::rundir::scratch_tree::ScratchTree, Run) {
    let tree = crate::rundir::scratch_tree::acquire(&std::env::temp_dir(), "kill").unwrap_or_else(
        |refusal| panic!("`{site}`: a scratch tree for the kill child: {refusal:?}"),
    );
    let temporary = tree.path().as_os_str();
    let run = launch_the_kill_child_and_adopt(
        test,
        tree.path(),
        site,
        &[
            ("TMPDIR", temporary),
            ("TMP", temporary),
            ("TEMP", temporary),
        ],
    );
    (tree, run)
}

fn launch_the_kill_child_and_adopt(
    test: &str,
    dir: &Path,
    site: &str,
    temporary: &[(&str, &std::ffi::OsStr)],
) -> Run {
    let mut env = vec![
        ("UPSTROKE_TEST_KILL_DIR", dir.as_os_str()),
        ("UPSTROKE_TEST_KILL_SITE", std::ffi::OsStr::new(site)),
    ];
    env.extend_from_slice(temporary);
    let Some(status) = run_kill_child_within(test, &env, KILL_CHILD_BOUND) else {
        panic!(
            "`{site}`: the kill child `{test}` did not end within {KILL_CHILD_BOUND:?}, and was \
             killed and reaped"
        );
    };
    assert!(
        died_by_abort(&status),
        "`{site}`: the child must have died by `std::process::abort()`, and it ended {status:?} \
         — a child that reached its own `unreachable!` panics instead, which means the injection \
         stopped killing"
    );
    let root = std::fs::read_to_string(dir.join(HANDOFF))
        .unwrap_or_else(|error| panic!("`{site}`: the child left no handoff: {error}"));
    Run::adopt(PathBuf::from(root))
}

pub(in crate::engine::topology) fn kill_child_environment() -> (PathBuf, String) {
    (
        PathBuf::from(std::env::var("UPSTROKE_TEST_KILL_DIR").expect("UPSTROKE_TEST_KILL_DIR")),
        std::env::var("UPSTROKE_TEST_KILL_SITE").expect("UPSTROKE_TEST_KILL_SITE"),
    )
}

pub(in crate::engine::topology) const OUTCOME: RunOutcome = RunOutcome::Complete;

#[derive(Debug, Clone, Copy, Default)]
pub(in crate::engine::topology) struct NoSleep;

impl crate::interaction::Sleeper for NoSleep {
    fn sleep(&self, _duration: Duration) {}
}
