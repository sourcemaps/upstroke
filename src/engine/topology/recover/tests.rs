use std::cell::Cell;
#[cfg(unix)]
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use super::*;
use crate::agent::{AdapterSource, AgentAdapter, Caps, ProcessOutput, TaskRun};
use crate::config::RunnerSelection;
use crate::events::log::{BarrierStep, EventLog, TopologyLine};
use crate::events::{AttemptRecord, BindingSummary, BudgetKind, ChainSummary, GateSummary};
use crate::gates::ShellKind;
use crate::ir::Outcome;
use crate::ir::{
    Artifact, ArtifactId, Effort, Plan, PlanSource, ResolvedEffortPolicy, Task, TaskId, TaskKind,
    Tier,
};
use crate::review::{PassBinding, ReviewPlan};
use crate::rundir::{
    self, CommitRecord, CreatingMarker, NoHooks, OwnerRecord, RepoKey, RetainReason,
};
use crate::runner::container::resolve::RunnerPreflight;
use crate::runner::container::runtime::{ContainerRuntime, ContainerTrace};
use crate::runner::container::{DisposableDirView, FakeOwnerLiveness, FakeRuntime};
use crate::runner::policy::runner_policy_sha256;
use crate::runner::{CommandSpec, Runner, RunnerError, RunnerRequest};
use crate::topology::effects::EventSite;
use crate::topology::effects::{
    EffectSiteId, HookHarness, HookPhase, Injection, InjectionMode, LockSite, ObjectSite, RefSite,
    RunDirSite, SnapshotSite, SubEffectPoint, WorktreeSite,
};
use crate::topology::events::{
    AttemptFinished4, AttemptSettlement, AttemptStarted4, BudgetExceeded4, CommitSha, Epoch,
    GitRef, ImageIdentity, IncarnationId, LeaseGrant, RunFinished4, RunStarted4, RungBinding,
    RunnerContract, RunnerKind, RunnerPolicy, SessionId, SettlementTransition, TaskDispatched,
    TopologyEvent, TopologyLimits,
};
use crate::topology::fold::{FrozenInputs, TaskState};
use crate::topology::paths::{GitPath, PathSet};
use crate::topology::paths::{PathGrammar, PathPolicy, PathPolicyVersion};
use crate::topology::registry::{TaskKey, TaskRegistry};
use crate::topology::schema::TOPOLOGY_SCHEMA;

use crate::workspace_manager::Refusal;

use crate::engine::topology::identity::{InvocationLedger, ReservationKind, Reservations};
use crate::engine::topology::ledger::{
    self, Fact, Ledger, Outcome as LedgerOutcome, PhysicalInventory, ProcessLocal, Row,
};
use crate::engine::topology::preflight::RunPreflight;
use crate::engine::topology::run::Progress;
use crate::engine::topology::seams::{HarnessTopologyHooks, TimeSource, TopologyHooks};
use crate::engine::topology::startup::{FailedStep, RunDirOutcome};

#[cfg(test)]
mod candidate_and_staging;
#[cfg(test)]
mod crash_and_answers;
#[cfg(test)]
mod drive_and_verification;
#[cfg(test)]
mod fault_matrix;
#[cfg(test)]
mod finalization;
#[cfg(test)]
mod finalization_and_closure;
#[cfg(test)]
mod handoff;
#[cfg(test)]
mod kills_and_closure;
#[cfg(test)]
mod process_and_lease_faults;
#[cfg(test)]
mod publication;
#[cfg(test)]
mod repairs;
#[cfg(test)]
mod report_barriers;
#[cfg(test)]
mod resume_core;
#[cfg(test)]
mod verification;

use candidate_and_staging::{
    a_kill_at_the_candidate_pins_deletion_converges_on_the_next_resume, assert_replays_twice_equal,
    assert_staging_residue_reclaimed,
    assert_the_candidate_integrates_under_the_next_sequence_on_the_moved_head,
    interrupted_sequences, kill_the_candidate_sequence, kinds_after, object_present,
    plant_snapshot, plant_staging_intent, plant_staging_worktree, plant_stale_queued_candidate,
    plant_stale_verification, prepared_candidates_of, registered_with_git, staging,
    worktree_git_dir,
};
use crash_and_answers::{
    a_kill_at_the_answer_ingestion_converges_on_the_next_incarnation,
    a_resume_over_a_creation_that_stopped_after_its_marker_was_removed_converges, answers_of,
    report, upstroke_refs_on_disk,
};
#[cfg(target_os = "linux")]
use drive_and_verification::resume_holding_manager;
use drive_and_verification::{
    AnswerDelivery, DriveSeams, Driven, DrivenRun, REPAIR_MATERIALIZE, RUNTIME_LOST_MID_GATE,
    SnapshotOrderHooks, SnapshotRemovalObserver, attempt_starts_of, drive, drive_as, drive_handle,
    drive_handle_observing, drive_hooked, drive_observing, drive_with, driven_runner,
    last_event_kind, plant_live, plant_over_limit_repair, plant_rejected_repair,
    plant_repair_worktree, plant_task_worktree, production_container_runner,
    repair_attempt_started, repair_dispatched, repair_dispatched_in, repair_dispatches,
    retained_by_the_creator, snapshot_intents, unavailable_terminals,
};
use finalization::tear;
use finalization_and_closure::{
    AlphaEnd, ArmedFinalization, ArmedSite, FinishedResidue, OrderedHooks, PARKED_QUESTION,
    PlantedAnswerFiles, assert_finalized, assert_objects_kept, candidate_pins_on_disk,
    candidates_refs_of, closed_generations, fault_at_a_finalization_cell_and_converge,
    fault_at_every_finalization_cell, files_ending_with, files_under, finalization_effects,
    finished_events, kill_at_a_finalization_cell_and_converge, kill_at_every_finalization_cell,
    kill_inside_finalization, outcome_short, parked_settlement, pins_of, plant_finished_run,
    plant_finished_run_with, plant_unreachable_object, publish_alpha, publish_answer_file,
    referenced_objects, report_of, resume_in_a_fresh_process, slots_present, store_objects,
    with_a_candidate_pin_no_crash_leaves, with_live_run, with_live_run_hooked,
    with_live_run_hooked_runner,
};
use kills_and_closure::STAGING_PATH_KILL_CHILD;
#[cfg(windows)]
use process_and_lease_faults::SPAWNED_WORKER_PID;
use process_and_lease_faults::{
    CleanupHoldPastBound, FIRST_RESUMER, LeaseCopyWait, RELEASE_BOUND,
    a_fault_at_the_workers_termination_ends_the_step_and_the_next_resume_converges,
    a_fault_at_the_worktree_lease_ends_the_resume_and_the_next_resume_converges,
    await_own_lease_copies_release, await_previous_incarnations_release,
    refusal_after_an_expired_wait, the_runs_first_resume_by_an_incarnation_that_then_dies,
    wait_for_cleanup_hold_release,
};
#[cfg(unix)]
use process_and_lease_faults::{
    assert_no_process_holds_the_run, wait_for_cleanup_hold_release_within,
};
use report_barriers::BarrierHooks;
#[cfg(target_os = "linux")]
use verification::assert_a_later_resume_whose_every_rest_is_refused_reaches_production;

const RUN_ID: &str = "01KZTPR7E00000000000000001";

const CREATOR: &str = "01KZTAAAAAAAAAAAAAAAAAAAAA";

const RESUMER: &str = "01KZTBBBBBBBBBBBBBBBBBBBBB";

const TS: &str = "2026-08-23T09:41:02Z";

const IMAGE_REF: &str = "ghcr.io/example/upstroke-runner:1.4";

const IMAGE_ID: &str = "sha256:1111111111111111111111111111111111111111111111111111111111111111";

const VOLUME: &str = "upstroke-creds-claude";

const AGENT: &str = "claude-code";

const CREATOR_PID: u32 = 4242;

#[derive(Debug, Clone, Copy)]
struct Frozen;

impl TimeSource for Frozen {
    fn now_rfc3339(&self) -> String {
        TS.to_owned()
    }
}

fn fixture_tree(tag: &str) -> crate::rundir::scratch_tree::ScratchTree {
    let parent = std::env::temp_dir();
    match crate::rundir::scratch_tree::acquire(&parent, tag) {
        Ok(tree) => tree,
        Err(refusal) => panic!(
            "a scratch tree for `{tag}` under {}: {refusal:?}",
            parent.display()
        ),
    }
}

fn mkdir(path: &Path) {
    rundir::create_public_dir(path, &mut NoHooks).expect("the run-directory funnel creates a dir");
}

struct Fixture {
    root: PathBuf,
    base_sha: CommitSha,
    repo_root: PathBuf,
    git_dir: PathBuf,
    private_root: PathBuf,
    repo_key: RepoKey,
    started: RunStarted4,
    first_line: Vec<u8>,
    plan: Plan,
    resume_attempts: Cell<u32>,
    release_bound: Cell<Duration>,
    hold_past_bound: Cell<Option<CleanupHoldPastBound>>,
    #[cfg(unix)]
    release_once_held: RefCell<Option<crate::workspace_manager::fixture::ParkedFork>>,
    #[cfg(unix)]
    holder_released: Cell<Option<(u32, std::process::ExitStatus)>>,
    _tree: Option<crate::rundir::scratch_tree::ScratchTree>,
}

#[derive(Default)]
struct Damage {
    no_private_half: bool,
    no_owner_record: bool,
    owner: Option<fn(&mut OwnerRecord)>,
    commit: Option<fn(&mut CommitRecord)>,
    locator: Option<String>,
    host_runner: bool,
    extra: Vec<TopologyEventBody>,
    open_generation: bool,
    two_tasks: bool,
    two_tier: bool,
    deep_ladder: bool,
    alternative_reviewer: bool,
    integration_second_opinion: bool,
    no_automatic_repairs: bool,
    alpha_kind: Option<TaskKind>,
    host_gate: Option<&'static str>,
    beta_depends_on_alpha: bool,
    /// Every task's chain is the one Small rung: a merge repair's Mid floor
    /// then intersects it empty, and the repair is admitted `HumanBinding`.
    small_only: bool,
    /// The mounts the container runner records, in both records.
    recorded_mounts: Vec<crate::topology::events::RecordedMount>,
}

impl Fixture {
    fn manager(&self) -> crate::workspace_manager::WorkspaceManager {
        crate::workspace_manager::WorkspaceManager::derive(
            &self.repo_root,
            &self.private_root,
            &self.started.run_id,
            &self.started.incarnation.0,
        )
        .expect("the fixture's repository and private root are real directories")
    }

    fn build(tag: &str, damage: Damage) -> Self {
        let tree = fixture_tree(tag);
        let root = tree.path().to_path_buf();
        let repo_root = root.join("repo");
        let git_dir = repo_root.join(".git");
        let private_root = root.join("private");
        mkdir(&repo_root);
        crate::workspace_manager::fixture::git(&repo_root, &["init", "-q", "-b", "main"]);
        for setting in [
            ["config", "user.email", "tests@upstroke.local"],
            ["config", "user.name", "upstroke tests"],
            ["config", "core.logAllRefUpdates", "true"],
            ["config", "core.autocrlf", "false"],
            ["config", "core.eol", "lf"],
        ] {
            crate::workspace_manager::fixture::git(&repo_root, &setting);
        }
        crate::workspace_manager::fixture::write_file(&repo_root.join("seed.txt"), b"seed\n");
        crate::workspace_manager::fixture::git(&repo_root, &["add", "-A"]);
        crate::workspace_manager::fixture::git(&repo_root, &["commit", "-q", "-m", "seed"]);
        let base_sha = CommitSha(crate::workspace_manager::fixture::git(
            &repo_root,
            &["rev-parse", "HEAD"],
        ));
        mkdir(&private_root);
        let repo_key = RepoKey::v1(&std::fs::canonicalize(&git_dir).expect("the git dir exists"));

        let public = rundir::public_dir(&repo_root, RUN_ID);
        mkdir(&public);
        let private_dir = private_root.join("runs").join(RUN_ID);
        if !damage.no_private_half {
            mkdir(&private_dir);
        }

        let mut plan = plan_with(damage.two_tasks);
        if damage.beta_depends_on_alpha {
            if let Some(beta) = plan.tasks.get_mut(1) {
                beta.depends_on = vec![TaskId::from("alpha")];
            }
        }
        if let Some(kind) = damage.alpha_kind {
            if let Some(alpha) = plan.tasks.first_mut() {
                alpha.kind = kind;
            }
        }
        let recorded_locator = damage
            .locator
            .clone()
            .unwrap_or_else(|| private_dir.display().to_string());
        let mut runner = if damage.host_runner {
            host_runner()
        } else {
            container_runner()
        };
        runner.mounts.clone_from(&damage.recorded_mounts);
        let started = run_started(&plan, &recorded_locator, runner, &base_sha, &damage);

        let marker = CreatingMarker {
            run_id: RUN_ID.to_owned(),
            repo_key: repo_key.as_str().to_owned(),
            private_dir: recorded_locator.clone(),
            incarnation: CREATOR.to_owned(),
            pid: CREATOR_PID,
            runner_policy_sha256: runner_policy_sha256(&started.runner),
        };
        rundir::stage_marker(&public, &marker, &mut NoHooks).expect("P1a stages the marker");
        rundir::publish_marker(&public, &mut NoHooks).expect("P1b publishes it");
        rundir::write_plan(&public, b"{\"plan\":\"planted\"}\n", &mut NoHooks)
            .expect("the plan is written");

        let mut warnings = Vec::new();
        let mut log = EventLog::open(
            EventSite::OpenLog,
            &public.join(rundir::EVENT_LOG),
            &mut warnings,
        )
        .expect("the Event funnel opens a fresh log");
        let (line, _) = TopologyLine::round_trip(&event(TopologyEventBody::RunStarted {
            data: Box::new(started.clone()),
        }))
        .expect("run_started survives its own wire format");
        log.append_topology(EventSite::AppendFirst, &line)
            .expect("the commitment boundary");
        let first_line = line.committed_bytes()[..line.committed_bytes().len() - 1].to_vec();
        let mut later: Vec<TopologyEventBody> = Vec::new();
        if damage.open_generation {
            later.push(dispatched_at(&base_sha));
        }
        later.extend(damage.extra.iter().cloned());
        for body in &later {
            let site = crate::events::log::site_for(body);
            let (line, _) =
                TopologyLine::round_trip(&event(body.clone())).expect("a valid later event");
            log.append_topology(site, &line).expect("a later append");
        }
        drop(log);

        if !damage.no_private_half {
            if !damage.no_owner_record {
                let mut owner = OwnerRecord {
                    run_id: RUN_ID.to_owned(),
                    repo_key: repo_key.as_str().to_owned(),
                    public_dir: canonical(&public),
                    incarnation: CREATOR.to_owned(),
                    runner: started.runner.clone(),
                };
                if let Some(damage) = damage.owner {
                    damage(&mut owner);
                }
                rundir::stage_owner_record(&private_dir, &owner, &mut NoHooks)
                    .expect("P3a stages the owner record");
                rundir::publish_owner_record(&private_dir, &mut NoHooks).expect("P3b publishes it");
            }
            let mut commit = CommitRecord {
                run_id: RUN_ID.to_owned(),
                repo_key: repo_key.as_str().to_owned(),
                public_dir: canonical(&public),
                incarnation: CREATOR.to_owned(),
                run_started_sha256: rundir::run_started_sha256(&first_line),
            };
            if let Some(damage) = damage.commit {
                damage(&mut commit);
            }
            rundir::stage_commit_record(&private_dir, &commit, &mut NoHooks)
                .expect("P5a stages the commit record");
            rundir::publish_commit_record(&private_dir, &mut NoHooks).expect("P5b publishes it");
        }

        Self {
            root,
            base_sha,
            repo_root,
            git_dir,
            private_root,
            repo_key,
            started,
            first_line,
            plan,
            resume_attempts: Cell::new(0),
            release_bound: Cell::new(RELEASE_BOUND),
            hold_past_bound: Cell::new(None),
            #[cfg(unix)]
            release_once_held: RefCell::new(None),
            #[cfg(unix)]
            holder_released: Cell::new(None),
            _tree: Some(tree),
        }
    }

    fn healthy(tag: &str) -> Self {
        Self::build(tag, Damage::default())
    }

    fn two_tasks(tag: &str) -> Self {
        Self::build(
            tag,
            Damage {
                two_tasks: true,
                ..Damage::default()
            },
        )
    }

    fn public(&self) -> PathBuf {
        rundir::public_dir(&self.repo_root, RUN_ID)
    }

    fn private(&self) -> PathBuf {
        self.private_root.join("runs").join(RUN_ID)
    }

    fn log(&self) -> PathBuf {
        self.public().join(rundir::EVENT_LOG)
    }

    fn log_bytes(&self) -> Vec<u8> {
        crate::util::read_file_bounded(&self.log()).unwrap_or_default()
    }

    fn inputs(&self) -> FrozenInputs {
        FrozenInputs {
            plan: self.plan.clone(),
            normalized_plan_digest: self.started.normalized_plan_digest.clone(),
        }
    }

    fn worktree_lock_file(&self) -> PathBuf {
        self.git_dir.join("upstroke-worktree.lock")
    }

    fn derive(&self, explicit: Option<&Path>) -> Result<RootDerived, UpstrokeError> {
        RootDerived::derive_with(&self.repo_root, RUN_ID, explicit, TOPOLOGY_SCHEMA)
    }

    #[cfg(unix)]
    fn holder_observed(&self, observation: u32) {
        crate::workspace_manager::fixture::a_wait_read_the_lease_held();
        if let Some(parked) = self.release_once_held.borrow_mut().take() {
            let status = parked.release();
            self.holder_released.set(Some((observation, status)));
        }
    }

    #[cfg(not(unix))]
    fn holder_observed(&self, _observation: u32) {}
}

struct Predecessor {
    root: PathBuf,
}

impl Drop for Predecessor {
    fn drop(&mut self) {
        let removed = rundir::remove_public_husk(&self.root, &mut NoHooks);
        assert!(
            removed.is_ok() || std::thread::panicking(),
            "the planted predecessor {} was not removed: {removed:?}",
            self.root.display()
        );
    }
}

struct PlantedHusk {
    public: PathBuf,
    private: PathBuf,
}

fn plant_husk(fixture: &Fixture, run_id: &str, committed: bool) -> PlantedHusk {
    let public = rundir::public_dir(&fixture.repo_root, run_id);
    let private = fixture.private_root.join("runs").join(run_id);
    mkdir(&public);
    mkdir(&private);

    let runner = container_runner();
    let marker = CreatingMarker {
        run_id: run_id.to_owned(),
        repo_key: fixture.repo_key.as_str().to_owned(),
        private_dir: private.display().to_string(),
        incarnation: CREATOR.to_owned(),
        pid: CREATOR_PID,
        runner_policy_sha256: runner_policy_sha256(&runner),
    };
    rundir::stage_marker(&public, &marker, &mut NoHooks).expect("P1a stages the husk's marker");
    rundir::publish_marker(&public, &mut NoHooks).expect("P1b publishes it");

    let owner = OwnerRecord {
        run_id: run_id.to_owned(),
        repo_key: fixture.repo_key.as_str().to_owned(),
        public_dir: canonical(&public),
        incarnation: CREATOR.to_owned(),
        runner,
    };
    rundir::stage_owner_record(&private, &owner, &mut NoHooks)
        .expect("P3a stages the owner record");
    rundir::publish_owner_record(&private, &mut NoHooks).expect("P3b publishes it");

    if committed {
        let record = CommitRecord {
            run_id: run_id.to_owned(),
            repo_key: fixture.repo_key.as_str().to_owned(),
            public_dir: canonical(&public),
            incarnation: CREATOR.to_owned(),
            run_started_sha256: rundir::run_started_sha256(b"a first line of its own"),
        };
        rundir::stage_commit_record(&private, &record, &mut NoHooks)
            .expect("P5a stages the commit record");
        rundir::publish_commit_record(&private, &mut NoHooks).expect("P5b publishes it");
    }

    PlantedHusk { public, private }
}

fn tree_bytes(root: &Path) -> std::collections::BTreeMap<PathBuf, Vec<u8>> {
    let mut out = std::collections::BTreeMap::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
                continue;
            }
            let relative = path.strip_prefix(root).unwrap_or(&path).to_path_buf();
            out.insert(
                relative,
                crate::util::read_file_bounded(&path).unwrap_or_default(),
            );
        }
    }
    out
}

fn event_kinds(log: &[u8]) -> Vec<String> {
    String::from_utf8_lossy(log)
        .lines()
        .filter_map(|line| {
            let at = line.find("\"event\":\"")? + "\"event\":\"".len();
            let rest = line.get(at..)?;
            let end = rest.find('"')?;
            rest.get(..end).map(std::borrow::ToOwned::to_owned)
        })
        .collect()
}

fn canonical(path: &Path) -> String {
    std::fs::canonicalize(path)
        .unwrap_or_else(|_| path.to_path_buf())
        .display()
        .to_string()
}

fn event(body: TopologyEventBody) -> TopologyEvent {
    TopologyEvent {
        ts: TS.to_owned(),
        body,
    }
}

fn plan_with(two_tasks: bool) -> Plan {
    let mut plan = plan();
    if two_tasks {
        let alpha = plan.tasks[0].clone();
        plan.tasks.push(Task {
            id: TaskId::from("beta"),
            title: "beta".to_owned(),
            body: "beta body".to_owned(),
            acceptance: vec!["beta passes".to_owned()],
            path_hints: vec!["src/beta/*.rs".to_owned()],
            artifacts_out: vec![ArtifactId::from("beta-out")],
            ..alpha
        });
        plan.artifacts.push(Artifact {
            id: ArtifactId::from("beta-out"),
            produced_by: Some(TaskId::from("beta")),
        });
    }
    plan
}

fn plan() -> Plan {
    Plan {
        source: PlanSource {
            adapter: "markdown".to_owned(),
            hash: "frozen-plan-hash".to_owned(),
        },
        tasks: vec![Task {
            id: TaskId::from("alpha"),
            kind: TaskKind::Refactor,
            title: "alpha".to_owned(),
            body: "alpha body".to_owned(),
            depends_on: Vec::new(),
            acceptance: vec!["alpha passes".to_owned()],
            path_hints: vec!["src/alpha/*.rs".to_owned()],
            suggested_tier: None,
            min_tier: None,
            artifacts_in: Vec::new(),
            artifacts_out: vec![ArtifactId::from("alpha-out")],
        }],
        artifacts: vec![Artifact {
            id: ArtifactId::from("alpha-out"),
            produced_by: Some(TaskId::from("alpha")),
        }],
    }
}

fn container_runner() -> RunnerPolicy {
    RunnerPolicy {
        kind: RunnerKind::Container,
        policy: RunnerContract::ContainerV1,
        image: Some(ImageIdentity {
            reference: IMAGE_REF.to_owned(),
            id: IMAGE_ID.to_owned(),
            digest: Some("sha256:2222".to_owned()),
        }),
        credential_volumes: Some(
            [(AGENT.to_owned(), VOLUME.to_owned())]
                .into_iter()
                .collect(),
        ),
        mounts: Vec::new(),
    }
}

fn host_runner() -> RunnerPolicy {
    RunnerPolicy {
        kind: RunnerKind::Host,
        policy: RunnerContract::HostV1,
        image: None,
        credential_volumes: None,
        mounts: Vec::new(),
    }
}

fn chain() -> ChainSummary {
    ChainSummary {
        task: "alpha".to_owned(),
        tiers: vec![Tier::Mid],
        attempts_per: 2,
        bindings: Some(vec![BindingSummary {
            tier: Tier::Mid,
            agent: AGENT.to_owned(),
            model: "claude-opus-5".to_owned(),
            pinned: false,
        }]),
    }
}

fn escalating_chain() -> ChainSummary {
    ChainSummary {
        task: "alpha".to_owned(),
        tiers: vec![Tier::Mid, Tier::Frontier],
        attempts_per: 1,
        bindings: Some(vec![
            BindingSummary {
                tier: Tier::Mid,
                agent: AGENT.to_owned(),
                model: "claude-opus-5".to_owned(),
                pinned: false,
            },
            BindingSummary {
                tier: Tier::Frontier,
                agent: AGENT.to_owned(),
                model: "claude-fable-5".to_owned(),
                pinned: false,
            },
        ]),
    }
}

fn small_chain() -> ChainSummary {
    ChainSummary {
        task: "alpha".to_owned(),
        tiers: vec![Tier::Small],
        attempts_per: 2,
        bindings: Some(vec![BindingSummary {
            tier: Tier::Small,
            agent: AGENT.to_owned(),
            model: "claude-haiku-4-5".to_owned(),
            pinned: false,
        }]),
    }
}

fn deep_chain() -> ChainSummary {
    ChainSummary {
        attempts_per: 2,
        ..escalating_chain()
    }
}

fn review_plan() -> ReviewPlan {
    ReviewPlan {
        enabled: Some(true),
        alternative_available: Some(false),
        pass_timeout_secs: Some(600),
        primary: Some(PassBinding::new(AGENT, "claude-opus-5")),
        alternative: None,
        second_opinion: vec![None],
    }
}

fn run_started(
    plan: &Plan,
    private_dir: &str,
    runner: RunnerPolicy,
    base: &CommitSha,
    damage: &Damage,
) -> RunStarted4 {
    let unauthenticated = RunStarted4 {
        schema: TOPOLOGY_SCHEMA,
        upstroke_version: env!("CARGO_PKG_VERSION").to_owned(),
        run_id: RUN_ID.to_owned(),
        incarnation: IncarnationId(CREATOR.to_owned()),
        runner,
        probed_agents: if damage.integration_second_opinion {
            vec![
                AGENT.to_owned(),
                crate::engine::topology::scaffold::REVIEW_AGENT.to_owned(),
            ]
        } else {
            vec![AGENT.to_owned()]
        },
        shell: if damage.host_gate.is_some() {
            ShellKind::Sh
        } else {
            ShellKind::Bash
        },
        branch: "upstroke/run".to_owned(),
        integration_ref: GitRef(format!("refs/upstroke/runs/{RUN_ID}/integration")),
        base_sha: base.clone(),
        execution_root: "/does/not/matter".to_owned(),
        private_dir: private_dir.to_owned(),
        plan_path: "PLAN.md".to_owned(),
        config_path: Some("upstroke.toml".to_owned()),
        plan_hash: "frozen-plan-hash".to_owned(),
        normalized_plan_digest: "sha256:aaaa".to_owned(),
        registry_digest: String::new(),
        path_policy: PathPolicy {
            version: PathPolicyVersion::V2,
            case_fold: false,
            grammar: PathGrammar::Globset,
        },
        limits: TopologyLimits {
            max_parallel: 1,
            max_defers: 3,
            max_merge_repairs: u32::from(!damage.no_automatic_repairs),
        },
        gates: vec!["clippy".to_owned()],
        gates_from_config: true,
        gate_cmds: vec![damage.host_gate.map_or_else(
            || GateSummary {
                name: "clippy".to_owned(),
                cmd: "cargo clippy".to_owned(),
                timeout: Duration::from_secs(600),
                shell: ShellKind::Bash,
            },
            |cmd| GateSummary {
                name: "clippy".to_owned(),
                cmd: cmd.to_owned(),
                timeout: Duration::from_secs(60),
                shell: ShellKind::Sh,
            },
        )],

        interaction_mode: "attached".to_owned(),
        chains: {
            let first = if damage.small_only {
                small_chain()
            } else if damage.deep_ladder {
                deep_chain()
            } else if damage.two_tier {
                escalating_chain()
            } else {
                chain()
            };
            let mut chains = vec![first.clone()];
            if damage.two_tasks {
                chains.push(ChainSummary {
                    task: "beta".to_owned(),
                    ..first
                });
            }
            chains
        },
        effort_policy: ResolvedEffortPolicy {
            small: Effort::Low,
            mid: Effort::High,
            frontier: Effort::Max,
            review: Effort::Medium,
        },
        reviews: {
            let mut reviews = review_plan();
            if damage.two_tasks {
                reviews.second_opinion.push(None);
            }
            if damage.integration_second_opinion {
                if let Some(first) = reviews.second_opinion.first_mut() {
                    *first = Some(PassBinding::new(
                        crate::engine::topology::scaffold::REVIEW_AGENT,
                        "gpt-5.6",
                    ));
                }
            }
            if damage.alternative_reviewer {
                reviews.alternative = Some(PassBinding::new(AGENT, "claude-fable-5"));
                reviews.alternative_available = Some(true);
            }
            reviews
        },
    };
    let registry_digest = TaskRegistry::originals_with_agents(
        plan,
        &unauthenticated.registry_record(),
        &unauthenticated.probed_agents,
    )
    .expect("the fixture record derives a registry")
    .digest();
    RunStarted4 {
        registry_digest,
        ..unauthenticated
    }
}

fn runtime_holding_the_record() -> FakeRuntime {
    let runtime = FakeRuntime::new(ContainerTrace::default());
    runtime.add_image(IMAGE_ID, Some("sha256:2222"));
    runtime.tag(IMAGE_REF, IMAGE_ID);
    runtime.add_volume(VOLUME);
    runtime
}

#[derive(Debug, Default)]
struct RecordingRunner {
    seen: Mutex<Vec<RunnerRequest>>,
    failing: Mutex<Option<String>>,
    filters: Mutex<bool>,
    edits: Mutex<bool>,
    per_task: Mutex<bool>,
}

impl RecordingRunner {
    fn filtering() -> Self {
        let runner = Self::editing();
        *runner
            .filters
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = true;
        runner
    }

    fn editing() -> Self {
        let runner = Self::default();
        *runner.edits.lock().unwrap_or_else(PoisonError::into_inner) = true;
        runner
    }

    fn editing_per_task() -> Self {
        let runner = Self::editing();
        *runner
            .per_task
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = true;
        runner
    }

    fn failing(program: &str) -> Self {
        let runner = Self::default();
        *runner
            .failing
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(program.to_owned());
        runner
    }

    fn requests(&self) -> Vec<RunnerRequest> {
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

struct AlwaysCertifies;

impl RunnerPreflight for AlwaysCertifies {
    fn certify(&self, _policy: &RunnerPolicy) -> Result<(), UpstrokeError> {
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RefShape {
    Direct,
    Symbolic,
    CheckedOut,
}

struct RecordingRefs {
    log: PathBuf,
    shape: RefShape,
    at: Mutex<Option<String>>,
    created: Mutex<Vec<(String, String)>>,
    targets_read: Mutex<usize>,
    entered: Mutex<Vec<Vec<u8>>>,
}

impl RecordingRefs {
    fn with_log(log: &Path, shape: RefShape, at: Option<String>) -> Self {
        Self {
            log: log.to_path_buf(),
            shape,
            at: Mutex::new(at),
            created: Mutex::new(Vec::new()),
            targets_read: Mutex::new(0),
            entered: Mutex::new(Vec::new()),
        }
    }

    fn absent(fixture: &Fixture) -> Self {
        Self::with_log(&fixture.log(), RefShape::Direct, None)
    }

    fn at(fixture: &Fixture, sha: &str) -> Self {
        Self::with_log(&fixture.log(), RefShape::Direct, Some(sha.to_owned()))
    }

    fn shaped(fixture: &Fixture, shape: RefShape) -> Self {
        Self::with_log(&fixture.log(), shape, None)
    }

    fn created(&self) -> Vec<(String, String)> {
        self.created
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn target(&self) -> Option<String> {
        self.at
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn targets_read(&self) -> usize {
        *self
            .targets_read
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn log_bytes_at_entries(&self) -> Vec<Vec<u8>> {
        self.entered
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn log_kinds_at_entries(&self) -> Vec<Vec<String>> {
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

fn injected(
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

fn container_selection() -> RunnerSelection {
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

struct Given<'a> {
    runtime: &'a dyn ContainerRuntime,
    preflight: &'a dyn RunnerPreflight,
    today: RunnerSelection,
    inputs: FrozenInputs,
    explicit_root: Option<PathBuf>,
    refs: RecordingRefs,
}

impl<'a> Given<'a> {
    fn healthy(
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

fn resume(
    fixture: &Fixture,
    harness: &Arc<Mutex<HookHarness>>,
    given: &Given<'_>,
) -> (Result<Recovered, UpstrokeError>, Vec<String>) {
    let (outcome, warnings) = resume_holding(fixture, harness, given);
    (outcome.map(|(recovered, _handle)| recovered), warnings)
}

fn resume_holding(
    fixture: &Fixture,
    harness: &Arc<Mutex<HookHarness>>,
    given: &Given<'_>,
) -> (Result<(Recovered, RunHandle), UpstrokeError>, Vec<String>) {
    let mut hooks = HarnessTopologyHooks::new(Arc::clone(harness)).recording_durability();
    resume_with(fixture, &mut hooks, given)
}

fn resume_with(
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

fn harness() -> Arc<Mutex<HookHarness>> {
    Arc::new(Mutex::new(HookHarness::new()))
}

fn first_observation(harness: &Arc<Mutex<HookHarness>>, site: EffectSiteId) -> Option<usize> {
    let seen = harness.lock().unwrap_or_else(PoisonError::into_inner);
    seen.coverage()
        .iter()
        .position(|observation| observation.site == site)
}

fn message(error: &UpstrokeError) -> String {
    error.to_string()
}

const ALPHA: TaskKey = TaskKey(0);

const GEN: GenerationId = GenerationId(0);

fn dispatched_at(base: &CommitSha) -> TopologyEventBody {
    let TopologyEventBody::TaskDispatched { mut data } = dispatched() else {
        unreachable!("`dispatched` builds a `TaskDispatched`")
    };
    data.base_sha = base.clone();
    TopologyEventBody::TaskDispatched { data }
}

fn dispatched() -> TopologyEventBody {
    TopologyEventBody::TaskDispatched {
        data: TaskDispatched {
            key: ALPHA,
            generation: GEN,
            base_sha: CommitSha("a".repeat(40)),
            worktree_path: "wt/g0".to_owned(),
            lease: LeaseGrant::Predicted {
                paths: PathSet::Prefixes {
                    paths: vec![GitPath("src/alpha".to_owned())],
                },
            },
            source_candidate: None,
        },
    }
}

fn for_task(key: TaskKey, prefix: &str, body: TopologyEventBody) -> TopologyEventBody {
    match body {
        TopologyEventBody::TaskDispatched { mut data } => {
            data.key = key;
            data.worktree_path = format!("wt/{prefix}-g0");
            data.lease = LeaseGrant::Predicted {
                paths: PathSet::Prefixes {
                    paths: vec![GitPath(format!("src/{prefix}"))],
                },
            };
            TopologyEventBody::TaskDispatched { data }
        }
        TopologyEventBody::AttemptStarted { mut data } => {
            data.key = key;
            TopologyEventBody::AttemptStarted { data }
        }
        TopologyEventBody::AttemptFinished { mut data } => {
            data.key = key;
            TopologyEventBody::AttemptFinished { data }
        }
        other => other,
    }
}

fn in_generation(generation: GenerationId, body: TopologyEventBody) -> TopologyEventBody {
    match body {
        TopologyEventBody::TaskDispatched { mut data } => {
            data.generation = generation;
            data.worktree_path = format!("wt/g{}", generation.0);
            TopologyEventBody::TaskDispatched { data }
        }
        TopologyEventBody::AttemptStarted { mut data } => {
            data.generation = generation;
            TopologyEventBody::AttemptStarted { data }
        }
        TopologyEventBody::AttemptFinished { mut data } => {
            data.generation = generation;
            TopologyEventBody::AttemptFinished { data }
        }
        other => other,
    }
}

fn attempt_started(attempt: u32) -> TopologyEventBody {
    TopologyEventBody::AttemptStarted {
        data: AttemptStarted4 {
            key: ALPHA,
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
            materialization_observed: None,
        },
    }
}

/// The binding the fixture's own chain freezes for rung 0, so a planted
/// attempt agrees with whatever chain `Damage` selected.
fn planted_binding(fixture: &Fixture) -> RungBinding {
    let binding = fixture
        .started
        .chains
        .first()
        .and_then(|chain| chain.bindings.as_ref())
        .and_then(|bindings| bindings.first())
        .expect("the fixture's chain records a binding");
    RungBinding {
        tier: binding.tier,
        agent: binding.agent.clone(),
        model: binding.model.clone(),
        pinned: binding.pinned,
        effort: fixture
            .started
            .effort_policy
            .implementation_for(binding.tier),
    }
}

fn attempt_started_in(fixture: &Fixture, attempt: u32) -> TopologyEventBody {
    let TopologyEventBody::AttemptStarted { mut data } = attempt_started(attempt) else {
        panic!("attempt_started builds an attempt_started")
    };
    data.binding = planted_binding(fixture);
    TopologyEventBody::AttemptStarted { data }
}

fn attempt_record(attempt: u32) -> AttemptRecord {
    AttemptRecord {
        attempt,
        tier: "mid".to_owned(),
        model: "claude-opus-5".to_owned(),
        pool: None,
        resumed: false,
        duration: Duration::from_millis(5),
        cost_usd: Some(0.5),
        reviews: Vec::new(),
        session_id: None,
        usage: None,
        failure: None,
    }
}

fn attempt_finished(attempt: u32, settlement: AttemptSettlement) -> TopologyEventBody {
    let mut record = attempt_record(attempt);
    record.failure = Some(crate::events::FailureRecord {
        kind: crate::ladder::FailureKind::GateFailed,
        origin: crate::ladder::FailureOrigin::Worker,
        reason: "the fixture's judged failure".to_owned(),
        detail: None,
    });
    if let AttemptSettlement::Retained {
        retained_session, ..
    } = &settlement
    {
        record.session_id = Some(retained_session.0.clone());
    }
    TopologyEventBody::AttemptFinished {
        data: Box::new(AttemptFinished4 {
            key: ALPHA,
            generation: GEN,
            attempt: AttemptNumber(attempt),
            record: Box::new(record),
            settlement,
        }),
    }
}

fn attempt_finished_failing(
    attempt: u32,
    kind: crate::ladder::FailureKind,
    reason: &str,
    detail: &str,
    settlement: AttemptSettlement,
) -> TopologyEventBody {
    let TopologyEventBody::AttemptFinished { mut data } = attempt_finished(attempt, settlement)
    else {
        unreachable!("attempt_finished builds an attempt_finished")
    };
    data.record.failure = Some(crate::events::FailureRecord {
        kind,
        origin: crate::ladder::FailureOrigin::Worker,
        reason: reason.to_owned(),
        detail: Some(detail.to_owned()),
    });
    TopologyEventBody::AttemptFinished { data }
}

fn budget_exceeded(epoch: u32) -> TopologyEventBody {
    TopologyEventBody::BudgetExceeded {
        data: BudgetExceeded4 {
            epoch: Epoch(epoch),
            budget: BudgetKind::Run,
            limit_usd: 1.0,
            spent_usd: 2.0,
            key: Some(ALPHA),
        },
    }
}

fn run_finished(outcome: RunOutcome, halted_at: Option<TaskKey>) -> TopologyEventBody {
    TopologyEventBody::RunFinished {
        data: RunFinished4 {
            outcome,
            halted_at,
            merged: 0,
            parked: 0,
        },
    }
}

fn chain_to_census(
    fixture: &Fixture,
    harness: &Arc<Mutex<HookHarness>>,
    runtime: &dyn ContainerRuntime,
    incarnation: &IncarnationId,
) -> Result<ResumeCensused, UpstrokeError> {
    let mut hooks = HarnessTopologyHooks::new(Arc::clone(harness));
    chain_to_census_with(fixture, &mut hooks, runtime, incarnation)
}

fn chain_to_census_with(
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

fn replayed(fixture: &Fixture) -> TopologyFold {
    replayed_with_events(fixture).0
}

fn replayed_with_events(fixture: &Fixture) -> (TopologyFold, Vec<TopologyEvent>) {
    let bytes = fixture.log_bytes();
    let events = TopologyFold::parse_log(&bytes).expect("the log parses");
    let fold = TopologyFold::replay(fixture.inputs(), &events).expect("and folds");
    (fold, events)
}

#[track_caller]
fn assert_log_replays_twice_equal(fixture: &Fixture, live: Option<&TopologyFold>, context: &str) {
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

fn create_ref_entries(harness: &Arc<Mutex<HookHarness>>) -> u32 {
    harness
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .count(
            EffectSiteId::Ref(RefSite::CreateIntegration),
            HookPhase::Before,
        )
}

fn cas_integration_entries(harness: &Arc<Mutex<HookHarness>>) -> u32 {
    harness
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .count(
            EffectSiteId::Ref(RefSite::CompareAndSwapIntegration),
            HookPhase::Before,
        )
}

fn seed_candidate_commit(fixture: &Fixture, generation: u32) -> String {
    use crate::workspace_manager::fixture::{git, write_file};

    let repo = &fixture.repo_root;
    write_file(&repo.join("candidate.txt"), b"the worker's edit\n");
    git(repo, &["add", "--", "candidate.txt"]);
    let tree = git(repo, &["write-tree"]);
    let commit = git(
        repo,
        &[
            "commit-tree",
            &tree,
            "-p",
            fixture.base_sha.as_str(),
            "-m",
            "upstroke: alpha attempt 1",
        ],
    );
    git(repo, &["rm", "-q", "-f", "--", "candidate.txt"]);
    let pin = crate::engine::topology::candidate::candidate_pin_ref(
        RUN_ID,
        TaskKey(0),
        GenerationId(generation),
    );
    git(repo, &["update-ref", pin.as_str(), &commit]);
    commit
}

struct PlantedTransaction {
    candidate: crate::topology::events::CandidateRef,
    commit: CommitSha,
    tree: CommitSha,
}

fn append_events(fixture: &Fixture, bodies: &[TopologyEventBody]) {
    let mut warnings = Vec::new();
    let mut log = EventLog::open(EventSite::OpenLog, &fixture.log(), &mut warnings)
        .expect("reopen the fixture log");
    for body in bodies {
        let site = crate::events::log::site_for(body);
        let (line, _) =
            TopologyLine::round_trip(&event(body.clone())).expect("a valid later event");
        log.append_topology(site, &line).expect("a later append");
    }
}

fn alpha_commit(fixture: &Fixture) -> (CommitSha, CommitSha) {
    use crate::workspace_manager::fixture::{git, write_file};
    let repo = &fixture.repo_root;
    write_file(&repo.join("candidate.txt"), b"the candidate edit\n");
    git(repo, &["add", "--", "candidate.txt"]);
    let tree = git(repo, &["write-tree"]);
    let commit = git(
        repo,
        &[
            "commit-tree",
            &tree,
            "-p",
            fixture.base_sha.as_str(),
            "-m",
            "upstroke: alpha attempt 1",
        ],
    );
    git(repo, &["rm", "-q", "-f", "--", "candidate.txt"]);
    (CommitSha(commit), CommitSha(tree))
}

fn obliged_reviews_for(fixture: &Fixture, key: TaskKey) -> Vec<crate::events::ReviewRecord> {
    let events = TopologyFold::parse_log(&fixture.log_bytes()).expect("the log parses");
    let fold = TopologyFold::replay(fixture.inputs(), &events).expect("the log replays");
    fold.registry()
        .expect("a registry")
        .get(key)
        .expect("the task is registered")
        .reviews
        .obliged_lenses()
        .into_iter()
        .map(|lens| crate::events::ReviewRecord {
            pass: lens.name().to_owned(),
            agent: AGENT.to_owned(),
            model: "claude-opus-5".to_owned(),
            adapter: None,
            preflight_cli_version: None,
            effort: None,
            pool: None,
            cost_usd: Some(0.1),
            outcome: crate::events::ReviewPassOutcome::Passed,
        })
        .collect()
}

fn alpha_candidate_prepared(
    fixture: &Fixture,
    commit: &CommitSha,
    tree: &CommitSha,
    names: &crate::engine::topology::candidate::CandidateNames,
) -> TopologyEventBody {
    candidate_prepared_for(fixture, ALPHA, commit, tree, names, "candidate.txt")
}

fn candidate_prepared_for(
    fixture: &Fixture,
    key: TaskKey,
    commit: &CommitSha,
    tree: &CommitSha,
    names: &crate::engine::topology::candidate::CandidateNames,
    path: &str,
) -> TopologyEventBody {
    let paths = PathSet::Prefixes {
        paths: vec![GitPath(path.to_owned())],
    };
    let mut attempt = attempt_record(1);
    attempt.reviews = obliged_reviews_for(fixture, key);
    TopologyEventBody::CandidatePrepared {
        data: Box::new(crate::topology::events::CandidatePrepared {
            key,
            generation: GEN,
            attempt: Box::new(attempt),
            base_sha: fixture.base_sha.clone(),
            parent_sha: fixture.base_sha.clone(),
            tree_sha: tree.clone(),
            commit_sha: commit.clone(),
            message: format!("upstroke: task {} attempt 1", key.0),
            prepared_ref: names.prepared_ref.clone(),
            candidate_ref: names.candidate_ref.clone(),
            actual_paths: paths.clone(),
            lease_effect: crate::topology::events::CandidateLeaseEffect::ReplacesPredicted {
                paths,
            },
        }),
    }
}

fn plant_queued_candidate(fixture: &Fixture) -> PlantedTransaction {
    crate::workspace_manager::fixture::git(
        &fixture.repo_root,
        &[
            "update-ref",
            fixture.started.integration_ref.as_str(),
            fixture.base_sha.as_str(),
        ],
    );
    plant_queued_candidate_events(fixture)
}

fn plant_queued_candidate_events(fixture: &Fixture) -> PlantedTransaction {
    use crate::workspace_manager::fixture::git;
    let (commit, tree) = alpha_commit(fixture);
    let names = crate::engine::topology::candidate::CandidateNames::of(RUN_ID, ALPHA, GEN);
    git(
        &fixture.repo_root,
        &["update-ref", names.prepared_ref.as_str(), commit.as_str()],
    );
    git(
        &fixture.repo_root,
        &["update-ref", names.candidate_ref.as_str(), commit.as_str()],
    );
    let candidate = crate::topology::events::CandidateRef {
        key: ALPHA,
        generation: GEN,
        commit_sha: commit.clone(),
        candidate_ref: names.candidate_ref.clone(),
    };
    append_events(
        fixture,
        &[
            dispatched_at(&fixture.base_sha),
            attempt_started_in(fixture, 1),
            alpha_candidate_prepared(fixture, &commit, &tree, &names),
            TopologyEventBody::TaskCandidateCreated {
                data: crate::topology::events::TaskCandidateCreated {
                    candidate: candidate.clone(),
                },
            },
        ],
    );
    PlantedTransaction {
        candidate,
        commit,
        tree,
    }
}

fn fast_prepared(fixture: &Fixture, planted: &PlantedTransaction) -> TopologyEventBody {
    TopologyEventBody::MergePrepared {
        data: Box::new(crate::topology::events::MergePrepared {
            sequence: crate::topology::events::SequenceId(0),
            disposition: crate::topology::events::PreparedDisposition::Fast,
            expected_head: fixture.base_sha.clone(),
            proposed_sha: planted.commit.clone(),
            key: ALPHA,
            generation: GEN,
            candidate_sha: planted.commit.clone(),
            candidate_ref: planted.candidate.candidate_ref.clone(),
            prepared_ref: None,
            verification_source: crate::topology::events::VerificationSource::CandidatePrepared {
                key: ALPHA,
                generation: GEN,
            },
            verification: None,
            satisfies: vec![ALPHA],
        }),
    }
}

fn plant_prepared_fast(fixture: &Fixture) -> PlantedTransaction {
    let planted = plant_queued_candidate(fixture);
    append_events(fixture, &[fast_prepared(fixture, &planted)]);
    planted
}

fn ref_target(fixture: &Fixture, refname: &str) -> Option<String> {
    fixture
        .manager()
        .direct_ref_target(refname)
        .expect("read a ref")
}

fn merged_sequences(fixture: &Fixture) -> Vec<u32> {
    TopologyFold::parse_log(&fixture.log_bytes())
        .expect("the log parses")
        .into_iter()
        .filter_map(|event| match event.body {
            TopologyEventBody::TaskMerged { data } => Some(data.sequence.0),
            _ => None,
        })
        .collect()
}

fn resume_with_real_refs(
    fixture: &Fixture,
    harness: &Arc<Mutex<HookHarness>>,
) -> Result<(Recovered, RunHandle), UpstrokeError> {
    let mut hooks = HarnessTopologyHooks::new(Arc::clone(harness)).recording_durability();
    resume_with_real_refs_hooked(fixture, &mut hooks)
}

fn resume_with_real_refs_hooked(
    fixture: &Fixture,
    hooks: &mut dyn TopologyHooks,
) -> Result<(Recovered, RunHandle), UpstrokeError> {
    resume_as(fixture, RESUMER, &runtime_holding_the_record(), hooks)
}

fn resume_as(
    fixture: &Fixture,
    incarnation: &str,
    runtime: &dyn ContainerRuntime,
    hooks: &mut dyn TopologyHooks,
) -> Result<(Recovered, RunHandle), UpstrokeError> {
    resume_as_certified_by(fixture, incarnation, runtime, &AlwaysCertifies, hooks)
}

fn resume_as_certified_by(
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

fn assert_the_creation_prefix_is_complete(fixture: &Fixture, tag: &str) {
    assert!(
        !fixture.public().join(rundir::MARKER).exists()
            && !fixture.public().join(rundir::MARKER_STAGED).exists(),
        "{tag}: the creator's marker is gone"
    );
    assert!(
        fixture.manager().execution_root().is_dir(),
        "{tag}: the execution root stands"
    );
    assert!(
        ref_target(fixture, fixture.started.integration_ref.as_str()).is_some(),
        "{tag}: and the integration ref exists"
    );
    let pins: Vec<String> = upstroke_refs_on_disk(fixture)
        .into_iter()
        .filter(|line| line.contains("/candidate-prepared/"))
        .collect();
    assert!(
        pins.is_empty(),
        "{tag}: and no candidate-prepared pin stands under the run: `reclaim_after_creation` \
         deletes a candidate's pin before its promotion returns: {pins:?}"
    );
}

fn prune_the_planted_candidate_pins(fixture: &Fixture, keys: &[TaskKey], tag: &str) {
    use crate::workspace_manager::fixture::git;
    for key in keys {
        let pin =
            crate::engine::topology::candidate::CandidateNames::of(RUN_ID, *key, GEN).prepared_ref;
        let pinned = ref_target(fixture, pin.as_str()).unwrap_or_else(|| {
            panic!(
                "{tag}: the plant left task {}'s candidate-prepared pin standing",
                key.index()
            )
        });
        git(
            &fixture.repo_root,
            &["update-ref", "-d", pin.as_str(), pinned.as_str()],
        );
    }
}

fn assert_no_repair_of_the_creation_prefix(harness: &Arc<Mutex<HookHarness>>, tag: &str) {
    let seen = harness.lock().unwrap_or_else(PoisonError::into_inner);
    for site in [
        EffectSiteId::RunDir(RunDirSite::RemoveMarker),
        EffectSiteId::Worktree(WorktreeSite::CreateExecutionRoot),
        EffectSiteId::Ref(RefSite::CreateIntegration),
        EffectSiteId::Ref(RefSite::DeleteCandidatePin),
    ] {
        assert_eq!(
            seen.count(site, HookPhase::Before),
            0,
            "{tag}: the resume enters no `{site}`: the prefix carries no creation marker, its \
             execution root and its integration ref stand, and no candidate-prepared pin \
             outlives its promotion"
        );
    }
}

struct FixedIds;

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
struct CountingIds {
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

fn durable_kinds(fixture: &Fixture) -> Vec<String> {
    TopologyFold::parse_log(&fixture.log_bytes())
        .expect("the log parses")
        .iter()
        .map(|event| event.body.kind().to_owned())
        .collect()
}

#[derive(Default)]
struct RecordingSleeper {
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

fn commit_on(
    fixture: &Fixture,
    parent: &str,
    file: &str,
    content: &str,
    message: &str,
) -> CommitSha {
    use crate::workspace_manager::fixture::{git, write_file};
    let repo = &fixture.repo_root;
    write_file(&repo.join(file), content.as_bytes());
    git(repo, &["add", "--", file]);
    let tree = git(repo, &["write-tree"]);
    let commit = git(repo, &["commit-tree", &tree, "-p", parent, "-m", message]);
    git(repo, &["rm", "-q", "-f", "--", file]);
    CommitSha(commit)
}

const BETA: TaskKey = TaskKey(1);

fn plant_published_beta(fixture: &Fixture) -> CommitSha {
    plant_published_beta_editing(fixture, "other.txt", "another task\n")
}

fn plant_published_beta_editing(fixture: &Fixture, file: &str, content: &str) -> CommitSha {
    use crate::workspace_manager::fixture::git;
    let commit = commit_on(
        fixture,
        fixture.base_sha.as_str(),
        file,
        content,
        "upstroke: task 1 attempt 1",
    );
    let tree = CommitSha(git(
        &fixture.repo_root,
        &["rev-parse", &format!("{commit}^{{tree}}")],
    ));
    let names = crate::engine::topology::candidate::CandidateNames::of(RUN_ID, BETA, GEN);
    for refname in [&names.prepared_ref, &names.candidate_ref] {
        git(
            &fixture.repo_root,
            &["update-ref", refname.as_str(), commit.as_str()],
        );
    }
    let candidate = crate::topology::events::CandidateRef {
        key: BETA,
        generation: GEN,
        commit_sha: commit.clone(),
        candidate_ref: names.candidate_ref.clone(),
    };
    append_events(
        fixture,
        &[
            for_task(BETA, "beta", dispatched_at(&fixture.base_sha)),
            for_task(BETA, "beta", attempt_started_in(fixture, 1)),
            candidate_prepared_for(fixture, BETA, &commit, &tree, &names, file),
            TopologyEventBody::TaskCandidateCreated {
                data: crate::topology::events::TaskCandidateCreated {
                    candidate: candidate.clone(),
                },
            },
            TopologyEventBody::MergePrepared {
                data: Box::new(crate::topology::events::MergePrepared {
                    sequence: crate::topology::events::SequenceId(0),
                    disposition: crate::topology::events::PreparedDisposition::Fast,
                    expected_head: fixture.base_sha.clone(),
                    proposed_sha: commit.clone(),
                    key: BETA,
                    generation: GEN,
                    candidate_sha: commit.clone(),
                    candidate_ref: names.candidate_ref.clone(),
                    prepared_ref: None,
                    verification_source:
                        crate::topology::events::VerificationSource::CandidatePrepared {
                            key: BETA,
                            generation: GEN,
                        },
                    verification: None,
                    satisfies: vec![BETA],
                }),
            },
            TopologyEventBody::TaskMerged {
                data: crate::topology::events::TaskMerged {
                    sequence: crate::topology::events::SequenceId(0),
                    merged_sha: commit.clone(),
                    satisfies: vec![BETA],
                    lease_release: crate::topology::events::MergeLeaseRelease::Candidate {
                        key: BETA,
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
            commit.as_str(),
        ],
    );
    commit
}

#[test]
fn a_kill_before_an_answer_is_read_leaves_the_question_open_and_the_next_incarnation_ingests_it() {
    a_kill_at_the_answer_ingestion_converges_on_the_next_incarnation(
        HookPhase::Before,
        "answer-ingest-kill-before",
    );
}

#[test]
fn a_kill_after_an_answer_is_read_appends_nothing_and_the_next_incarnation_ingests_it() {
    a_kill_at_the_answer_ingestion_converges_on_the_next_incarnation(
        HookPhase::After,
        "answer-ingest-kill-after",
    );
}

impl Fixture {
    fn adopted_by_a_kill_child(root: PathBuf, plan: Plan) -> std::mem::ManuallyDrop<Self> {
        let repo_root = root.join("repo");
        let git_dir = repo_root.join(".git");
        let private_root = root.join("private");
        let log = crate::util::read_file_bounded(
            &rundir::public_dir(&repo_root, RUN_ID).join(rundir::EVENT_LOG),
        )
        .expect("the parent planted the log");
        let events = TopologyFold::parse_log(&log).expect("the planted log parses");
        let Some(TopologyEventBody::RunStarted { data }) = events.first().map(|event| &event.body)
        else {
            panic!("the planted log opens with `run_started`");
        };
        let started = (**data).clone();
        let first_line = log
            .split(|byte| *byte == b'\n')
            .next()
            .expect("the log has a first line")
            .to_vec();
        std::mem::ManuallyDrop::new(Self {
            root,
            base_sha: started.base_sha.clone(),
            repo_key: RepoKey::v1(&std::fs::canonicalize(&git_dir).expect("the git dir exists")),
            repo_root,
            git_dir,
            private_root,
            started,
            first_line,
            plan,
            resume_attempts: Cell::new(0),
            release_bound: Cell::new(RELEASE_BOUND),
            hold_past_bound: Cell::new(None),
            #[cfg(unix)]
            release_once_held: RefCell::new(None),
            #[cfg(unix)]
            holder_released: Cell::new(None),
            _tree: None,
        })
    }
}

#[test]
fn a_fault_before_the_worktree_lock_file_is_created_ends_the_resume_and_the_next_resume_creates_it()
{
    a_fault_at_the_worktree_lease_ends_the_resume_and_the_next_resume_converges(
        LockSite::CreateWorktreeLockFile,
        HookPhase::Before,
        "resume-lease-create-before",
    );
}

#[test]
fn a_fault_after_the_worktree_lock_file_is_created_ends_the_resume_and_the_next_resume_adopts_it() {
    a_fault_at_the_worktree_lease_ends_the_resume_and_the_next_resume_converges(
        LockSite::CreateWorktreeLockFile,
        HookPhase::After,
        "resume-lease-create-after",
    );
}

#[test]
fn a_fault_before_the_worktree_lease_is_taken_ends_the_resume_and_the_next_resume_takes_it() {
    a_fault_at_the_worktree_lease_ends_the_resume_and_the_next_resume_converges(
        LockSite::AcquireWorktree,
        HookPhase::Before,
        "resume-lease-acquire-before",
    );
}

#[test]
fn a_fault_after_the_worktree_lease_is_taken_ends_the_resume_with_it_released_and_the_next_resume_takes_it_again()
 {
    a_fault_at_the_worktree_lease_ends_the_resume_and_the_next_resume_converges(
        LockSite::AcquireWorktree,
        HookPhase::After,
        "resume-lease-acquire-after",
    );
}

#[test]
fn a_fault_before_the_workers_termination_ends_the_step_and_the_next_resume_converges() {
    a_fault_at_the_workers_termination_ends_the_step_and_the_next_resume_converges(
        HookPhase::Before,
        "terminate-fault-before-engine",
    );
}

#[test]
fn a_fault_after_the_workers_termination_ends_the_step_and_the_next_resume_converges() {
    a_fault_at_the_workers_termination_ends_the_step_and_the_next_resume_converges(
        HookPhase::After,
        "terminate-fault-after-engine",
    );
}

#[test]
fn a_resume_over_a_creation_that_stopped_after_removing_its_marker_creates_the_integration_ref_once()
 {
    a_resume_over_a_creation_that_stopped_after_its_marker_was_removed_converges(
        false,
        "creation-stopped-at-p7",
        &|_| {},
    );
}

#[test]
fn a_resume_over_a_creation_that_stopped_after_creating_its_integration_ref_adopts_it() {
    a_resume_over_a_creation_that_stopped_after_its_marker_was_removed_converges(
        true,
        "creation-stopped-at-p8",
        &|_| {},
    );
}

/// Beta's candidate queued at the base, unmerged, so that a second lineage
/// can be rooted at beta.
fn plant_queued_beta(fixture: &Fixture) -> crate::topology::events::CandidateRef {
    use crate::workspace_manager::fixture::git;
    let commit = commit_on(
        fixture,
        fixture.base_sha.as_str(),
        "other.txt",
        "another task\n",
        "upstroke: task 1 attempt 1",
    );
    let tree = CommitSha(git(
        &fixture.repo_root,
        &["rev-parse", &format!("{commit}^{{tree}}")],
    ));
    let names = crate::engine::topology::candidate::CandidateNames::of(RUN_ID, BETA, GEN);
    for refname in [&names.prepared_ref, &names.candidate_ref] {
        git(
            &fixture.repo_root,
            &["update-ref", refname.as_str(), commit.as_str()],
        );
    }
    let candidate = crate::topology::events::CandidateRef {
        key: BETA,
        generation: GEN,
        commit_sha: commit.clone(),
        candidate_ref: names.candidate_ref.clone(),
    };
    append_events(
        fixture,
        &[
            for_task(BETA, "beta", dispatched_at(&fixture.base_sha)),
            for_task(BETA, "beta", attempt_started_in(fixture, 1)),
            candidate_prepared_for(fixture, BETA, &commit, &tree, &names, "other.txt"),
            TopologyEventBody::TaskCandidateCreated {
                data: crate::topology::events::TaskCandidateCreated {
                    candidate: candidate.clone(),
                },
            },
        ],
    );
    candidate
}

#[test]
fn kill_after_report_before_each_cleanup_step_before_the_effect() {
    fault_at_every_finalization_cell(HookPhase::Before);
    a_kill_at_the_candidate_pins_deletion_converges_on_the_next_resume(HookPhase::Before);
}

#[test]
fn kill_after_report_before_each_cleanup_step_after_the_effect() {
    fault_at_every_finalization_cell(HookPhase::After);
    a_kill_at_the_candidate_pins_deletion_converges_on_the_next_resume(HookPhase::Before);
    a_kill_at_the_candidate_pins_deletion_converges_on_the_next_resume(HookPhase::After);
}

fn ledger_inventory(
    fixture: &Fixture,
    fold: &TopologyFold,
    released: &[String],
    store_before: &[String],
) -> PhysicalInventory {
    let manager = fixture.manager();
    let namespace = crate::engine::topology::candidate::run_namespace(RUN_ID);
    let public = fixture.public();
    let private_dir = fixture.private_root.join("runs").join(RUN_ID);
    let refs = |prefix: &str| {
        u32::try_from(
            manager
                .refs_under(&format!("{namespace}{prefix}"))
                .expect("refs")
                .len(),
        )
        .expect("a small count")
    };
    let missing = released
        .iter()
        .filter(|object| !manager.object_exists(object).unwrap_or(false))
        .count();
    let store = store_objects(&fixture.repo_root);
    let store_missing = store_before
        .iter()
        .filter(|object| store.binary_search(object).is_err())
        .count();
    let no_volume_site = EffectSiteId::all()
        .iter()
        .all(|site| !site.variant().contains("Volume"));
    let volumes_recorded = fold
        .started()
        .map(|started| started.runner.credential_volumes.clone());
    PhysicalInventory {
        task_slots: slots_present(&manager, "tasks", |slot| {
            matches!(slot, crate::workspace_manager::Slot::Task { .. })
        }),
        staging_slots: slots_present(&manager, "merge", |slot| {
            matches!(slot, crate::workspace_manager::Slot::Staging { .. })
        }),
        snapshot_slots: slots_present(&manager, "snapshots", |slot| {
            matches!(slot, crate::workspace_manager::Slot::Snapshot { .. })
        }),
        candidates_refs: refs("candidates/"),
        prepared_pins: refs("prepared/"),
        candidate_pins: refs("candidate-prepared/"),
        integration_ref_present: ref_target(fixture, fixture.started.integration_ref.as_str())
            .is_some(),
        execution_root_present: manager.execution_root().exists(),
        event_log_present: fixture.log().exists(),
        plan_present: public.join(rundir::PLAN).exists(),
        report_present: public.join("report.json").exists(),
        question_payloads: files_ending_with(&public.join("questions"), ".json"),
        answer_files: files_ending_with(&public.join("answers"), ".json"),
        partial_files: files_ending_with(&public.join("answers"), ".partial"),
        marker_present: public.join(rundir::MARKER).exists(),
        owner_record_present: private_dir.join(rundir::OWNER_RECORD).exists(),
        commit_record_present: private_dir.join(rundir::COMMIT_RECORD).exists(),
        private_artifacts: ["transcripts", "reviews", "settings", "gates"]
            .iter()
            .map(|dir| files_under(&private_dir.join(dir)))
            .sum(),
        run_lock_file_present: rundir::lock_file(&public).exists(),
        cleanup_lock_file_present: public.join("cleanup.lock").exists(),
        worktree_lock_file_present: fixture.worktree_lock_file().exists(),
        container_intents: files_ending_with(
            &crate::runner::container::intent::containers_dir(&fixture.private_root),
            ".intent",
        ),
        volumes_unchanged: no_volume_site
            && volumes_recorded == Some(fixture.started.runner.credential_volumes.clone()),
        unreachable_objects: u32::try_from(
            crate::workspace_manager::unreachable_objects(&fixture.repo_root)
                .expect("fsck")
                .len(),
        )
        .expect("a small count"),
        store_objects: u32::try_from(store.len()).expect("a small count"),
        store_objects_missing: u32::try_from(store_missing).expect("a small count"),
        released_objects_checked: u32::try_from(released.len()).expect("a small count"),
        released_objects_missing: u32::try_from(missing).expect("a small count"),
    }
}

fn progress_shape(step: &Result<Progress, UpstrokeError>) -> String {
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

fn observation_export_env() -> Vec<(String, String)> {
    std::env::var(crate::observations::OBSERVATIONS_ENV)
        .ok()
        .map(|dir| vec![(crate::observations::OBSERVATIONS_ENV.to_owned(), dir)])
        .unwrap_or_default()
}

#[cfg(target_os = "linux")]
#[test]
fn a_later_resume_through_resume_with_whose_every_rest_is_refused_reaches_production_at_its_bound()
{
    assert_a_later_resume_whose_every_rest_is_refused_reaches_production("resume_with");
}

// ===========================================================================
// Pinned test entrypoints delegating to themed child modules
// ===========================================================================

#[test]
#[ignore = "spawned as a subprocess by kill_during_recovery_repeats_recovery"]
fn recovery_kill_child() {
    crash_and_answers::run_recovery_kill_child();
}

#[test]
fn kill_during_recovery_repeats_recovery() {
    crash_and_answers::run_kill_during_recovery_repeats_recovery();
}

#[test]
#[ignore = "spawned as a subprocess by the two-crash proof"]
fn two_crash_kill_child() {
    crash_and_answers::run_two_crash_kill_child();
}

#[test]
fn barrier_sync_failure_before_cas_issues_no_cas_and_converges_after_loss() {
    crash_and_answers::run_barrier_sync_failure_before_cas_issues_no_cas_and_converges_after_loss();
}

#[test]
fn a_gate_spawn_failure_during_integration_verification_defers_inside_max_defers() {
    drive_and_verification::run_a_gate_spawn_failure_during_integration_verification_defers_inside_max_defers();
}

#[test]
fn a_lost_gate_container_is_reclaimed_by_the_next_resume_before_the_verification_is_settled() {
    drive_and_verification::run_a_lost_gate_container_is_reclaimed_by_the_next_resume_before_the_verification_is_settled();
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "run in a process of its own by the later-resume rest-refused regressions"]
fn a_later_resume_whose_every_rest_is_refused_child() {
    process_and_lease_faults::run_a_later_resume_whose_every_rest_is_refused_child();
}

#[test]
fn a_dependent_task_is_dispatched_into_its_dependencys_merged_work() {
    drive_and_verification::run_a_dependent_task_is_dispatched_into_its_dependencys_merged_work();
}

#[test]
fn a_dispatch_recorded_before_this_rule_resumes_at_the_base_it_recorded() {
    drive_and_verification::run_a_dispatch_recorded_before_this_rule_resumes_at_the_base_it_recorded();
}

#[test]
fn a_fresh_incarnation_closes_a_retained_repair_generation_lineage_held_and_the_next_materializes_again()
 {
    drive_and_verification::run_a_fresh_incarnation_closes_a_retained_repair_generation_lineage_held_and_the_next_materializes_again();
}

#[test]
fn a_binding_answer_naming_no_frozen_option_is_refused_before_any_append() {
    crash_and_answers::run_a_binding_answer_naming_no_frozen_option_is_refused_before_any_append();
}

#[test]
#[ignore = "spawned as a subprocess by the answer-ingestion kill witnesses"]
fn answer_ingest_kill_child() {
    crash_and_answers::run_answer_ingest_kill_child();
}

#[test]
fn a_resume_after_finalization_pruned_the_execution_root_and_the_pins_recreates_the_root_and_integrates_the_queued_candidate()
 {
    candidate_and_staging::run_a_resume_after_finalization_pruned_the_execution_root_and_the_pins_recreates_the_root_and_integrates_the_queued_candidate();
}

#[test]
fn a_fault_after_the_execution_root_is_recreated_leaves_the_root_and_the_next_resume_adopts_it() {
    candidate_and_staging::run_a_fault_after_the_execution_root_is_recreated_leaves_the_root_and_the_next_resume_adopts_it();
}

#[test]
fn a_resume_over_a_stale_queued_candidate_with_nothing_staged_takes_the_staging_path_and_publishes_the_proposal()
 {
    candidate_and_staging::run_a_resume_over_a_stale_queued_candidate_with_nothing_staged_takes_the_staging_path_and_publishes_the_proposal();
}

#[test]
fn a_clean_staging_worktree_left_at_the_integration_head_is_reclaimed_and_the_candidate_integrates()
{
    candidate_and_staging::run_a_clean_staging_worktree_left_at_the_integration_head_is_reclaimed_and_the_candidate_integrates();
}

#[test]
#[ignore = "spawned as a subprocess by the candidate-sequence kill witnesses"]
fn candidate_sequence_kill_child() {
    candidate_and_staging::run_candidate_sequence_kill_child();
}

#[test]
fn a_kill_before_the_candidate_commit_is_written_is_settled_interrupted_and_the_next_generation_writes_it()
 {
    candidate_and_staging::run_a_kill_before_the_candidate_commit_is_written_is_settled_interrupted_and_the_next_generation_writes_it();
}

#[test]
fn an_error_after_the_logs_torn_tail_is_truncated_refuses_the_resume_before_any_effect_and_the_next_resume_converges()
 {
    crash_and_answers::run_an_error_after_the_logs_torn_tail_is_truncated_refuses_the_resume_before_any_effect_and_the_next_resume_converges();
}

#[test]
#[ignore = "spawned as a subprocess by the process-spawn kill witnesses"]
fn process_spawn_kill_child() {
    process_and_lease_faults::run_process_spawn_kill_child();
}

#[test]
fn an_error_before_the_workers_process_is_spawned_spawns_nothing_and_the_next_step_spawns_it() {
    process_and_lease_faults::run_an_error_before_the_workers_process_is_spawned_spawns_nothing_and_the_next_step_spawns_it();
}

#[test]
#[ignore = "spawned as a subprocess by the git-view mount kill witnesses"]
fn container_mount_kill_child() {
    process_and_lease_faults::run_container_mount_kill_child();
}

#[test]
#[ignore = "spawned as a subprocess by the staging-path kill witness"]
fn staging_path_kill_child() {
    candidate_and_staging::run_staging_path_kill_child();
}

#[test]
fn a_budget_stopped_run_with_a_retained_generation_is_closed_run_ending_and_ends() {
    finalization_and_closure::run_a_budget_stopped_run_with_a_retained_generation_is_closed_run_ending_and_ends();
}

#[test]
fn append_error_inside_closure_ends_command_and_resume_completes_closure() {
    finalization_and_closure::run_append_error_inside_closure_ends_command_and_resume_completes_closure();
}

#[test]
#[ignore = "spawned by kill_inside_closure_recovers"]
fn closure_kill_child() {
    finalization_and_closure::run_closure_kill_child();
}

#[test]
#[ignore = "spawned as a subprocess by the finalization kill tests"]
fn finalization_kill_child() {
    finalization_and_closure::run_finalization_kill_child();
}

#[test]
#[ignore = "spawned as a subprocess by the finalization kill tests"]
fn finalization_resume_child() {
    finalization_and_closure::run_finalization_resume_child();
}

#[test]
fn kill_after_run_finished_before_report() {
    finalization_and_closure::run_kill_after_run_finished_before_report();
}

#[test]
fn kill_inside_closure_recovers() {
    finalization_and_closure::run_kill_inside_closure_recovers();
}

#[test]
fn a_checkouts_deletion_is_made_durable_before_its_intent_is_removed() {
    candidate_and_staging::run_a_checkouts_deletion_is_made_durable_before_its_intent_is_removed();
}

#[test]
fn a_failed_checkout_barrier_is_retried_before_its_intent_is_removed() {
    candidate_and_staging::run_a_failed_checkout_barrier_is_retried_before_its_intent_is_removed();
}

#[test]
fn an_absent_checkout_retries_its_parent_barrier() {
    candidate_and_staging::run_an_absent_checkout_retries_its_parent_barrier();
}

#[test]
fn a_failed_execution_root_barrier_is_retried_before_the_intent_is_removed() {
    candidate_and_staging::run_a_failed_execution_root_barrier_is_retried_before_the_intent_is_removed();
}

#[test]
fn a_kill_before_the_proposals_pin_leaves_a_picked_staging_worktree_the_next_resume_reclaims_and_the_candidate_integrates()
 {
    candidate_and_staging::run_a_kill_before_the_proposals_pin_leaves_a_picked_staging_worktree_the_next_resume_reclaims_and_the_candidate_integrates();
}

#[test]
fn two_lineages_publish_in_lineage_order_and_the_younger_candidate_waits_behind_the_older() {
    candidate_and_staging::run_two_lineages_publish_in_lineage_order_and_the_younger_candidate_waits_behind_the_older();
}

#[test]
fn unsynced_merge_prepared_two_crash_barrier_before_cas_then_power_loss_keeps_log_and_ref_agreeing()
{
    crash_and_answers::run_unsynced_merge_prepared_two_crash_barrier_before_cas_then_power_loss_keeps_log_and_ref_agreeing();
}

#[cfg(unix)]
#[test]
fn a_host_integration_reaper_holds_the_runs_cleanup_lease() {
    process_and_lease_faults::run_a_host_integration_reaper_holds_the_runs_cleanup_lease();
}

#[test]
fn a_resume_over_a_torn_open_generation_recreates_its_worktree() {
    drive_and_verification::run_a_resume_over_a_torn_open_generation_recreates_its_worktree();
}

#[test]
fn the_retaining_incarnation_retries_in_place() {
    drive_and_verification::run_the_retaining_incarnation_retries_in_place();
}

#[test]
fn a_fixture_never_builds_on_a_root_a_crashed_process_under_this_pid_left() {
    process_and_lease_faults::run_a_fixture_never_builds_on_a_root_a_crashed_process_under_this_pid_left();
}

#[test]
fn a_build_that_panics_half_way_leaves_no_tree_behind() {
    process_and_lease_faults::run_a_build_that_panics_half_way_leaves_no_tree_behind();
}

#[test]
fn repeated_container_launch_outages_before_start_consume_defers_through_the_production_runner() {
    drive_and_verification::run_repeated_container_launch_outages_before_start_consume_defers_through_the_production_runner();
}

#[test]
fn the_cost_of_a_parked_verification_still_refuses_the_next_integration_after_a_restart() {
    drive_and_verification::run_the_cost_of_a_parked_verification_still_refuses_the_next_integration_after_a_restart();
}

#[test]
fn sampled_cherry_pick_child_kills_every_residue_classified_and_recovered() {
    candidate_and_staging::run_sampled_cherry_pick_child_kills_every_residue_classified_and_recovered();
}

#[cfg(unix)]
#[test]
fn a_lease_copy_a_sibling_fork_inherited_is_waited_out_before_the_next_incarnation_resumes() {
    process_and_lease_faults::run_a_lease_copy_a_sibling_fork_inherited_is_waited_out_before_the_next_incarnation_resumes();
}

#[cfg(unix)]
#[test]
fn a_lease_holder_that_outlives_the_bound_still_refuses_the_next_incarnation() {
    process_and_lease_faults::run_a_lease_holder_that_outlives_the_bound_still_refuses_the_next_incarnation();
}

#[test]
fn a_call_census_needle_is_not_satisfied_by_a_longer_name_ending_in_it() {
    process_and_lease_faults::run_a_call_census_needle_is_not_satisfied_by_a_longer_name_ending_in_it();
}
