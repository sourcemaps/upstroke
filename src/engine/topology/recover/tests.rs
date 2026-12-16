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
mod fault_matrix;
#[cfg(test)]
mod finalization;
#[cfg(test)]
mod handoff;
#[cfg(test)]
mod kills_and_closure;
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

use finalization::tear;
use kills_and_closure::STAGING_PATH_KILL_CHILD;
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

fn the_root_the_pid_keyed_helper_gave_a_first_fixture(tag: &str) -> PathBuf {
    std::env::temp_dir().join(format!("upstroke-pr7e-{}-{tag}-0", std::process::id()))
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AlphaEnd {
    Queued,
    Published,
    Parked,
}

#[derive(Debug, Clone, Copy, Default)]
struct FinishedResidue {
    snapshot: bool,
    staging: bool,
    prepared_pin: bool,
}

struct FinishedPlanting {
    fixture: Fixture,
    candidate: crate::topology::events::CandidateRef,
    prepared_pin: GitRef,
    surplus_candidate_pin: bool,
    beta_slot: crate::workspace_manager::Slot,
    beta_worktree: PathBuf,
    snapshot: Option<PathBuf>,
    staging: Option<PathBuf>,
    proposal_pin: Option<GitRef>,
    answer_files: PlantedAnswerFiles,
    orphan: String,
    released: Vec<String>,
    store: Vec<String>,
    report_leftover: PathBuf,
}

struct PlantedAnswerFiles {
    published: PathBuf,
    published_bytes: Vec<u8>,
    partial: PathBuf,
    partial_bytes: Vec<u8>,
}

impl PlantedAnswerFiles {
    fn plant(fixture: &Fixture) -> Self {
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
    fn assert_untouched(&self, tag: &str) {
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

const PARKED_QUESTION: &str = "q-alpha-parked";

fn plant_finished_run(tag: &str, outcome: RunOutcome) -> FinishedPlanting {
    let alpha = match outcome {
        RunOutcome::Complete => AlphaEnd::Published,
        RunOutcome::Halted | RunOutcome::Parked | RunOutcome::BudgetExceeded => AlphaEnd::Queued,
    };
    plant_finished_run_with(tag, outcome, alpha, FinishedResidue::default())
}

fn plant_finished_run_with(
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

fn with_a_candidate_pin_no_crash_leaves(planted: FinishedPlanting) -> FinishedPlanting {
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

fn candidate_pins_on_disk(fixture: &Fixture) -> Vec<String> {
    upstroke_refs_on_disk(fixture)
        .into_iter()
        .filter(|line| line.contains("/candidate-prepared/"))
        .collect()
}

fn plant_report_leftover(fixture: &Fixture) -> PathBuf {
    rundir::plant_report_staging_of_a_dead_writer(&fixture.public(), &fixture.private())
}

fn report_of(fixture: &Fixture) -> crate::engine::topology::report::TopologyReport {
    let bytes = std::fs::read(fixture.public().join("report.json")).expect("report.json exists");
    serde_json::from_slice(&bytes).expect("report.json parses as the schema-4 report")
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

#[test]
#[ignore = "spawned as a subprocess by kill_during_recovery_repeats_recovery"]
fn recovery_kill_child() {
    let repo_root = PathBuf::from(
        std::env::var("UPSTROKE_TEST_KILL_REPO").expect("the parent names the repository"),
    );
    let git_dir = PathBuf::from(
        std::env::var("UPSTROKE_TEST_KILL_GITDIR").expect("the parent names the git dir"),
    );
    let repo_key = RepoKey::v1(&std::fs::canonicalize(&git_dir).expect("the git dir exists"));

    let harness = harness();
    harness
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .arm(
            EffectSiteId::Event(EventSite::Append),
            SubEffectPoint::Written,
            InjectionMode::Kill,
        )
        .expect("the Written point supports a kill");
    let mut hooks = HarnessTopologyHooks::new(harness);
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
    let _ = run_recovery_order(
        root,
        &ResumeSeams {
            repo_root: &repo_root,
            worktree_git_dir: &git_dir,
            repo_key: &repo_key,
            incarnation: &incarnation,
            inputs: FrozenInputs {
                plan: plan(),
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
        &mut hooks,
        &mut warnings,
    );
    unreachable!("the kill must have taken this process");
}

#[test]
fn kill_during_recovery_repeats_recovery() {
    let fixture = Fixture::healthy("kill-recovery");
    let before = fixture.log_bytes();

    let exe = std::env::current_exe().expect("the test binary knows where it is");
    let request = RunnerRequest {
        command: CommandSpec {
            program: exe.display().to_string(),
            args: vec![
                "--exact".to_owned(),
                "engine::topology::recover::tests::recovery_kill_child".to_owned(),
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
        invocation: crate::runner::InvocationId::probe(crate::runner::ProbeTarget::Shell, 7)
            .expect("a probe identity for the spawned child"),
        credential_profile: None,
    };
    let output = crate::runner::host::HostRunner::new()
        .run_blocking(&request)
        .expect("the child runs");
    assert_ne!(
        output.code,
        Some(0),
        "the child must have died rather than finished: {output:?}"
    );
    assert!(
        !output.stdout.contains("test result:"),
        "the child printed a test result, so it finished rather than dying: {}",
        output.stdout
    );
    assert!(
        !output
            .stdout
            .contains("the kill must have taken this process"),
        "the child reached its `unreachable!`, so the injection did not kill it: {}",
        output.stdout
    );

    let after_kill = fixture.log_bytes();
    assert!(
        after_kill.len() > before.len(),
        "the kill is at `Written`, after the bytes reached the file"
    );

    const AFTER_THE_KILL: &str = "01KZTKILL00000000000000004";
    let husk = plant_husk(&fixture, AFTER_THE_KILL, false);
    assert!(husk.private.exists() && husk.public.exists());

    let harness = harness();
    let runtime = runtime_holding_the_record();
    let certifies = AlwaysCertifies;
    let given = Given::healthy(&fixture, &runtime, &certifies);
    let (result, _) = resume(&fixture, &harness, &given);
    let recovered = result.expect("the next process recovers");

    let seen = harness.lock().unwrap_or_else(PoisonError::into_inner);
    for site in [
        EffectSiteId::Lock(LockSite::AcquireWorktree),
        EffectSiteId::Lock(LockSite::AcquireRun),
        EffectSiteId::Event(EventSite::OpenLog),
        EffectSiteId::Event(EventSite::ProvePrefixStable),
        EffectSiteId::RunDir(RunDirSite::RemovePrivateHusk),
        EffectSiteId::RunDir(RunDirSite::RemovePublicHusk),
    ] {
        assert!(
            seen.observed(site, HookPhase::Before),
            "the repeat runs `{site}` again — a kill repeats from (a0), it does not resume from a \
             checkpoint"
        );
    }
    drop(seen);
    assert!(
        !husk.private.exists() && !husk.public.exists(),
        "and the repeat's census reclaimed the husk it found, both halves"
    );
    assert_eq!(
        recovered.resumed.epoch, 2,
        "the killed process's `run_resumed` line survived, so this resume opens the epoch after it"
    );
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

const FIRST_RESUMER: &str = "01KZTFFFFFFFFFFFFFFFFFFFFF";

fn the_runs_first_resume_by_an_incarnation_that_then_dies(fixture: &Fixture, tag: &str) -> usize {
    let (_, handle) = resume_as(
        fixture,
        FIRST_RESUMER,
        &runtime_holding_the_record(),
        &mut HarnessTopologyHooks::new(harness()),
    )
    .expect("the run's first resume");
    drop(handle);
    assert_the_creation_prefix_is_complete(fixture, tag);
    assert_eq!(
        durable_kinds(fixture),
        vec!["run_started", "run_resumed"],
        "{tag}: the first resume recorded itself and nothing else"
    );
    assert_no_process_holds_the_run(fixture, tag);
    durable_kinds(fixture).len()
}

/// The first incarnation's death, observed: no process holds the run once
/// this process's own copies of its cleanup lease are released. The first
/// resume's integration-ref write held the lease in this process, and a fork
/// another thread made during it keeps a copy until it execs or exits
/// (`rundir::hold_cleanup_lease_for_child`). So the copies are waited out
/// first (`await_own_lease_copies_release`), with the bound every later
/// resume's wait has, and only a lease an observation finds held is waited
/// on: an observation that fails fails here at once, as the single
/// observation before the wait did, and a copy that outlives the bound still
/// fails. Then `rundir::is_running` is read once, so the run lock, this
/// process's claim and a lock that cannot be inspected read running at once
/// too. A failure names what the wait stopped on and what acquiring the run
/// lock answers.
fn assert_no_process_holds_the_run(fixture: &Fixture, tag: &str) {
    let public = fixture.public();
    let released = await_own_lease_copies_release(fixture);
    assert!(
        released.is_ok() && !rundir::is_running(&public),
        "{tag}: and no process holds the run: the cleanup lease's wait {released:?}, the run \
         lock's acquisition {:?}",
        rundir::RunLock::acquire(&public).map(drop)
    );
}

/// What [`await_own_lease_copies_release`] stopped on.
#[derive(Debug)]
enum LeaseCopyWait {
    /// An observation answered neither held nor free: the lease file would
    /// not open, or `flock` failed otherwise. `rundir::observe_cleanup_hold`
    /// reads that held, fail-closed; it is no holder, and nothing waits on it.
    Unobservable {
        observation: u32,
        error: std::io::Error,
    },
    /// A lease the observations found held, every one of them, to the bound.
    PastBound(CleanupHoldPastBound),
}

impl std::fmt::Display for LeaseCopyWait {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unobservable { observation, error } => write!(
                f,
                "observation {observation} of the run's cleanup.lock answered neither held nor \
                 free: {error}"
            ),
            Self::PastBound(held) => write!(f, "{held}"),
        }
    }
}

/// The wait for this process's own copies of the run's cleanup lease that
/// comes before the first incarnation's death is read and before a creation
/// body's first resume. It is #320's wait
/// (`wait_for_cleanup_hold_release_observing`), with its bound
/// (`release_bound`), its rest and its acknowledgement of each held reading
/// (`Fixture::holder_observed`), over observations told apart
/// (`workspace_manager::fixture::observe_cleanup_lease`). The production
/// observation reads an inspection error as held, and a wait that trusted it
/// retried the error until it passed (I5-1); here only a lease an observation
/// finds held is waited on, and an observation that fails ends the wait at
/// once with its error.
fn await_own_lease_copies_release(fixture: &Fixture) -> Result<(), LeaseCopyWait> {
    let public = fixture.public();
    let bound = fixture.release_bound.get();
    let started = std::time::Instant::now();
    let mut observations = 0_u32;
    loop {
        observations += 1;
        match crate::workspace_manager::fixture::observe_cleanup_lease(&public) {
            Ok(false) => return Ok(()),
            Ok(true) => {}
            Err(error) => {
                return Err(LeaseCopyWait::Unobservable {
                    observation: observations,
                    error,
                });
            }
        }
        fixture.holder_observed(observations);
        let waited = started.elapsed();
        if waited >= bound {
            return Err(LeaseCopyWait::PastBound(CleanupHoldPastBound {
                bound,
                waited,
                observations,
            }));
        }
        crate::workspace_manager::fixture::rest_within(
            Duration::from_millis(50),
            bound.saturating_sub(started.elapsed()),
        );
    }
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

fn plant_staging_intent(fixture: &Fixture, sequence: u32) {
    let manager = fixture.manager();
    let mut hooks = HarnessTopologyHooks::new(harness()).recording_durability();
    manager
        .write_intent(
            hooks.effects(),
            &crate::engine::topology::integrate::staging_slot(crate::topology::events::SequenceId(
                sequence,
            )),
        )
        .expect("plant a staging intent");
}

fn plant_staging_worktree(fixture: &Fixture, sequence: u32, head: &str) -> PathBuf {
    plant_staging_intent(fixture, sequence);
    let manager = fixture.manager();
    let mut hooks = HarnessTopologyHooks::new(harness()).recording_durability();
    manager
        .add_worktree(
            hooks.effects(),
            &crate::engine::topology::integrate::staging_slot(crate::topology::events::SequenceId(
                sequence,
            )),
            head,
        )
        .expect("plant a staging worktree")
}

fn plant_snapshot(fixture: &Fixture, sequence: u64, commit: &str) -> PathBuf {
    let snapshot = fixture
        .manager()
        .add_snapshot(
            &mut crate::workspace_manager::NoHooks,
            &crate::workspace_manager::SnapshotName::integration(sequence),
            &crate::workspace_manager::SnapshotInput::Commit(
                crate::workspace_manager::ObjectId::new(commit.to_owned()).expect("an object id"),
            ),
        )
        .expect("plant a snapshot");
    snapshot.path().to_path_buf()
}

fn plant_stale_verification(
    fixture: &Fixture,
) -> (crate::topology::events::CandidateRef, CommitSha, GitRef) {
    use crate::workspace_manager::fixture::git;
    let head = plant_published_beta(fixture);
    let planted = plant_queued_candidate_events(fixture);

    let proposal = commit_on(
        fixture,
        head.as_str(),
        "candidate.txt",
        "the candidate edit\n",
        "upstroke: proposal s1",
    );
    let pin = crate::engine::topology::integrate::prepared_pin_ref(
        RUN_ID,
        crate::topology::events::SequenceId(1),
    );
    git(
        &fixture.repo_root,
        &["update-ref", pin.as_str(), proposal.as_str()],
    );
    plant_staging_worktree(fixture, 1, proposal.as_str());

    append_events(
        fixture,
        &[TopologyEventBody::MergeVerificationStarted {
            data: crate::topology::events::MergeVerificationStarted {
                sequence: crate::topology::events::SequenceId(1),
                candidate: planted.candidate.clone(),
                basis: crate::topology::events::VerificationBasis::StaleClean {
                    prepared_ref: pin.clone(),
                },
                expected_head: head.clone(),
                proposed_sha: proposal.clone(),
            },
        }],
    );
    (planted.candidate, head, pin)
}

fn interrupted_sequences(fixture: &Fixture) -> Vec<u32> {
    TopologyFold::parse_log(&fixture.log_bytes())
        .expect("the log parses")
        .into_iter()
        .filter_map(|event| match event.body {
            TopologyEventBody::MergeVerificationInterrupted { data } => Some(data.sequence.0),
            _ => None,
        })
        .collect()
}

fn append_event_hooked(
    fixture: &Fixture,
    body: TopologyEventBody,
    hooks: &mut HarnessTopologyHooks,
) -> Result<(), UpstrokeError> {
    let mut warnings = Vec::new();
    let mut log = EventLog::open_hooked(
        EventSite::OpenLog,
        &fixture.log(),
        &mut warnings,
        hooks.events(),
    )?;
    let site = crate::events::log::site_for(&body);
    let (line, _) = TopologyLine::round_trip(&event(body)).expect("a valid event");
    log.append_topology_hooked(site, &line, hooks.events())
}

fn proven_durable_len(hooks: &HarnessTopologyHooks, fixture: &Fixture) -> u64 {
    hooks
        .event_observer()
        .ledger()
        .records_for(&fixture.log())
        .into_iter()
        .filter(|record| {
            matches!(
                record.step,
                crate::util::DurableStep::SyncedData | crate::util::DurableStep::SyncedFile
            )
        })
        .map(|record| record.len)
        .next_back()
        .expect("a sync was recorded")
}

fn lose_unsynced_writes(fixture: &Fixture, durable: u64) {
    let bytes = fixture.log_bytes();
    let keep = usize::try_from(durable).expect("a small fixture log");
    assert!(
        keep <= bytes.len(),
        "the ledger proved more durable than exists"
    );
    crate::workspace_manager::fixture::write_file(&fixture.log(), &bytes[..keep]);
}

fn crash_with_unsynced_merge_prepared(
    fixture: &Fixture,
    planted: &PlantedTransaction,
) -> HarnessTopologyHooks {
    let durable_before = fixture.log_bytes().len();
    let harness = harness();
    harness
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .arm(
            EffectSiteId::Event(EventSite::Append),
            SubEffectPoint::WrittenFull,
            InjectionMode::ErrorReturn,
        )
        .expect("`Event.Append` exposes `WrittenFull` with an error contract");
    let mut hooks = HarnessTopologyHooks::new(harness).recording_durability();
    let error = append_event_hooked(fixture, fast_prepared(fixture, planted), &mut hooks)
        .expect_err("the append was made to fail after the full line was written");
    assert!(
        message(&error).contains("WrittenFull"),
        "the failure is the injected one: {}",
        message(&error)
    );
    let bytes = fixture.log_bytes();
    assert!(
        bytes.len() > durable_before
            && bytes.ends_with(b"\n")
            && String::from_utf8_lossy(&bytes).contains("merge_prepared"),
        "the complete merge_prepared line reached the file"
    );
    let last = hooks
        .event_observer()
        .ledger()
        .records_for(&fixture.log())
        .pop()
        .expect("the ledger recorded the append");
    assert_eq!(
        last.step,
        crate::util::DurableStep::Wrote,
        "the write was the last thing recorded: nothing flushed or synced it"
    );
    assert_eq!(
        proven_durable_len(&hooks, fixture),
        u64::try_from(durable_before).expect("a small fixture log"),
        "the ledger proves durable exactly the prefix before the unsynced line"
    );
    hooks
}

struct ReportingHooks {
    inner: HarnessTopologyHooks,
    effects: ReportingEffects,
    events: ReportingEvents,
    rundir: ReportingRunDir,
}

struct ReportingRunDir {
    inner: rundir::HarnessHooks,
    report: PathBuf,
}

struct ReportingEffects {
    inner: crate::workspace_manager::HarnessEffects,
    report: PathBuf,
}

struct ReportingEvents {
    inner: crate::events::log::HarnessEventHooks,
    report: PathBuf,
}

fn report(path: &Path, line: &str) {
    let mut content = std::fs::read_to_string(path).unwrap_or_default();
    content.push_str(line);
    content.push('\n');
    crate::workspace_manager::fixture::write_file(path, content.as_bytes());
}

impl ReportingHooks {
    fn new(harness: Arc<Mutex<HookHarness>>, report: &Path) -> Self {
        Self {
            inner: HarnessTopologyHooks::new(Arc::clone(&harness)),
            effects: ReportingEffects {
                inner: crate::workspace_manager::HarnessEffects::new(Arc::clone(&harness)),
                report: report.to_path_buf(),
            },
            events: ReportingEvents {
                inner: crate::events::log::HarnessEventHooks::new(Arc::clone(&harness)),
                report: report.to_path_buf(),
            },
            rundir: ReportingRunDir {
                inner: rundir::HarnessHooks::new(harness),
                report: report.to_path_buf(),
            },
        }
    }
}

impl rundir::RunDirHooks for ReportingRunDir {
    fn hook(&mut self, site: EffectSiteId, phase: HookPhase) -> Injection {
        if site == EffectSiteId::RunDir(RunDirSite::RemoveMarker) && phase == HookPhase::Before {
            report(&self.report, &format!("repair {site}"));
        }
        self.inner.hook(site, phase)
    }

    fn durability_ledger(&self) -> crate::util::DurabilityLedger {
        self.inner.durability_ledger()
    }
}

impl crate::workspace_manager::EffectHooks for ReportingEffects {
    fn phase(&mut self, site: EffectSiteId, phase: HookPhase) -> Injection {
        if phase == HookPhase::Before {
            if site == EffectSiteId::Ref(RefSite::CompareAndSwapIntegration) {
                report(&self.report, "cas");
            }
            if site == EffectSiteId::Worktree(WorktreeSite::CreateExecutionRoot)
                || site == EffectSiteId::Ref(RefSite::CreateIntegration)
                || site == EffectSiteId::Ref(RefSite::DeleteCandidatePin)
            {
                report(&self.report, &format!("repair {site}"));
            }
        }
        self.inner.phase(site, phase)
    }

    fn durability_ledger(&self) -> crate::util::DurabilityLedger {
        self.inner.durability_ledger()
    }

    fn refusal_cause(&self) -> Option<String> {
        self.inner.refusal_cause()
    }
}

impl crate::events::log::EventHooks for ReportingEvents {
    fn phase(&mut self, site: EventSite, phase: HookPhase) {
        self.inner.phase(site, phase);
    }

    fn point(&mut self, site: EventSite, point: SubEffectPoint, mode: InjectionMode) -> Injection {
        self.inner.point(site, point, mode)
    }

    fn written_kill_shape(&mut self, site: EventSite) -> crate::events::log::WrittenShape {
        self.inner.written_kill_shape(site)
    }

    fn durability_ledger(&self) -> crate::util::DurabilityLedger {
        self.inner.durability_ledger()
    }

    fn synced(&mut self, record: &crate::events::log::SyncRecord) {
        if record.target == crate::events::log::SyncTarget::LogFile {
            report(&self.report, &format!("synced {}", record.len));
        }
        self.inner.synced(record);
    }
}

impl TopologyHooks for ReportingHooks {
    fn effects(&mut self) -> &mut dyn crate::workspace_manager::EffectHooks {
        &mut self.effects
    }

    fn rundir(&mut self) -> &mut dyn crate::rundir::RunDirHooks {
        &mut self.rundir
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

#[test]
#[ignore = "spawned as a subprocess by the two-crash proof"]
fn two_crash_kill_child() {
    let repo_root = PathBuf::from(
        std::env::var("UPSTROKE_TEST_KILL_REPO").expect("the parent names the repository"),
    );
    let git_dir = PathBuf::from(
        std::env::var("UPSTROKE_TEST_KILL_GITDIR").expect("the parent names the git dir"),
    );
    let report_path = PathBuf::from(
        std::env::var("UPSTROKE_TEST_KILL_REPORT").expect("the parent names the report"),
    );
    let repo_key = RepoKey::v1(&std::fs::canonicalize(&git_dir).expect("the git dir exists"));

    let harness = harness();
    harness
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .arm(
            EffectSiteId::Event(EventSite::Append),
            SubEffectPoint::Written,
            InjectionMode::Kill,
        )
        .expect("the Written point supports a kill");
    let mut hooks = ReportingHooks::new(harness, &report_path);
    let runtime = runtime_holding_the_record();
    let liveness = FakeOwnerLiveness::new();
    let view = DisposableDirView::new(ContainerTrace::default());
    let certifies = AlwaysCertifies;
    let incarnation = IncarnationId(RESUMER.to_owned());
    let today = container_selection();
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
    let outcome = run_recovery_order(
        root,
        &ResumeSeams {
            repo_root: &repo_root,
            worktree_git_dir: &git_dir,
            repo_key: &repo_key,
            incarnation: &incarnation,
            inputs: FrozenInputs {
                plan: plan(),
                normalized_plan_digest: "sha256:aaaa".to_owned(),
            },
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
    );
    let returned = match &outcome {
        Ok(_) => "recovery returned Ok past the armed kill".to_owned(),
        Err(error) => format!("recovery returned before the armed append: {error}"),
    };
    report(&report_path, &returned);
    panic!("the kill armed at the task_merged write must have taken this process; {returned}");
}

#[test]
fn barrier_sync_failure_before_cas_issues_no_cas_and_converges_after_loss() {
    let fixture = Fixture::healthy("barrier-sync-fails");
    the_runs_first_resume_by_an_incarnation_that_then_dies(&fixture, "barrier-sync-fails");
    let planted = plant_queued_candidate(&fixture);
    prune_the_planted_candidate_pins(&fixture, &[ALPHA], "barrier-sync-fails");
    let first = crash_with_unsynced_merge_prepared(&fixture, &planted);
    let durable = proven_durable_len(&first, &fixture);
    drop(first);
    assert_the_creation_prefix_is_complete(&fixture, "barrier-sync-fails");
    let before = fixture.log_bytes();

    let harness = harness();
    harness
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .arm(
            EffectSiteId::Event(EventSite::OpenLog),
            SubEffectPoint::SyncPrefix,
            InjectionMode::ErrorReturn,
        )
        .expect("`Event.OpenLog` exposes `SyncPrefix` with an error contract");
    let mut hooks = HarnessTopologyHooks::new(Arc::clone(&harness)).recording_durability();
    let error = resume_with_real_refs_hooked(&fixture, &mut hooks)
        .expect_err("a barrier whose sync fails ends the command");
    let text = message(&error);
    assert!(
        text.contains("SyncPrefix"),
        "the refusal names the barrier step that failed: {text}"
    );
    assert_eq!(cas_integration_entries(&harness), 0, "no CAS was issued");
    assert_eq!(
        ref_target(&fixture, fixture.started.integration_ref.as_str()).as_deref(),
        Some(fixture.base_sha.as_str()),
        "the ref did not move"
    );
    assert_eq!(fixture.log_bytes(), before, "nothing was appended");
    assert!(
        hooks
            .event_observer()
            .ledger()
            .records_for(&fixture.log())
            .is_empty(),
        "the failed barrier synced nothing, so the unsynced line is still unsynced"
    );

    lose_unsynced_writes(&fixture, durable);
    assert!(
        !String::from_utf8_lossy(&fixture.log_bytes()).contains("merge_prepared"),
        "the unsynced line was lost"
    );
    let seams = DriveSeams::default();
    let converging = Arc::new(Mutex::new(HookHarness::new()));
    let mut hooks = HarnessTopologyHooks::new(Arc::clone(&converging));
    let (_, handle) = resume_as(&fixture, RESUMER, &runtime_holding_the_record(), &mut hooks)
        .expect("the resume after the loss converges");
    assert_no_repair_of_the_creation_prefix(&converging, "barrier-sync-fails");
    for phase in [HookPhase::Before, HookPhase::After] {
        let seen = converging.lock().unwrap_or_else(PoisonError::into_inner);
        assert!(
            seen.observed(EffectSiteId::Lock(LockSite::AcquireRun), phase)
                && seen.observed(EffectSiteId::Lock(LockSite::ProbeCleanupExclusive), phase),
            "the converging resume takes the run lock again and repeats the exclusive cleanup \
             probe ({phase})"
        );
    }
    let driven = drive_handle_observing(
        &fixture,
        handle,
        &seams,
        1,
        &driven_runner(&seams),
        &mut hooks,
        &mut |_, run| assert_log_replays_twice_equal(&fixture, Some(run.fold()), "after the loss"),
    );
    assert!(
        matches!(
            driven.progress.first(),
            Some(Ok(Progress::Integrated {
                key: ALPHA,
                sequence: crate::topology::events::SequenceId(0),
                ..
            }))
        ),
        "the candidate was still queued and integrated under sequence 0: {:?}",
        driven.progress
    );
    assert_eq!(merged_sequences(&fixture), vec![0]);
    assert_eq!(
        ref_target(&fixture, fixture.started.integration_ref.as_str()).as_deref(),
        Some(planted.commit.as_str())
    );
}

#[derive(Default)]
struct DriveSeams {
    gate_fails: Option<crate::error::ProcessFate>,
    review_fails: Option<crate::error::ProcessFate>,
    gate_times_out: bool,
    gate_exit_code: Option<i32>,
    input_rejected: bool,
    input_git_error: bool,
    review_needs_human: bool,
    review_cost_usd: Option<f64>,
    run_ceiling_usd: Option<f64>,
    answer: Option<crate::ir::Answer>,
    /// Which read of the answer source delivers `answer`; the other refuses
    /// or reports nobody there, so a test says which ingestion path it
    /// exercises and the other cannot stand in for it.
    answer_delivery: AnswerDelivery,
    /// `RunSeams::halts_run`: a declined question halts the run.
    halts_run: bool,
    /// Answers come from the run directory's `answers/` through the production
    /// `EventLogAnswers` with a zero wait, not from `answer`.
    answers_from_run_dir: bool,
    counting_question_ids: bool,
}

/// How [`DrivenAnswers`] delivers the seam's answer. PR #249's refusals
/// review found the mock answering `poll` and `resolve` alike, so removing
/// the pre-step ingestion (M4), replacing the non-blocking poll with the
/// blocking resolve (M5) and restoring PR8's hard-block refusal (M11) each
/// passed every topology test: either path satisfied the same assertions.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum AnswerDelivery {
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

struct Driven {
    progress: Vec<Result<crate::engine::topology::run::Progress, UpstrokeError>>,
    implementers: Vec<PassBinding>,
    reviewer_models: Vec<String>,
    gate_heads: Vec<(crate::runner::InvocationId, Option<String>)>,
    runs: Vec<DrivenRun>,
    spend_before: f64,
    spend_after: f64,
    invocations_balance: bool,
    entitlements_held: u32,
    reservations_cancelled: u32,
    transaction_open: bool,
    pipeline_held: usize,
    log: Vec<TopologyEvent>,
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
struct DrivenRun {
    invocation: crate::runner::InvocationId,
    role: crate::runner::ExecutionRole,
    workspace: PathBuf,
    head: Option<String>,
    checkout: BTreeMap<String, String>,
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

struct DrivenRunner {
    fails: Option<crate::error::ProcessFate>,
    review_fails: Option<crate::error::ProcessFate>,
    times_out: bool,
    exit_code: i32,
    runs: Mutex<Vec<DrivenRun>>,
}

impl DrivenRunner {
    fn runs(&self) -> Vec<DrivenRun> {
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

fn drive(fixture: &Fixture, seams: &DriveSeams, steps: usize) -> Driven {
    let mut hooks = HarnessTopologyHooks::new(harness());
    drive_hooked(fixture, seams, steps, &mut hooks)
}

fn drive_hooked(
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

struct SnapshotRemovalObserver {
    log: PathBuf,
    last_event_at_removal: Vec<String>,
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

struct SnapshotOrderHooks {
    rest: HarnessTopologyHooks,
    effects: SnapshotRemovalObserver,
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

fn drive_with(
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

fn driven_runner(seams: &DriveSeams) -> DrivenRunner {
    DrivenRunner {
        fails: seams.gate_fails,
        review_fails: seams.review_fails,
        times_out: seams.gate_times_out,
        exit_code: seams.gate_exit_code.unwrap_or(0),
        runs: Mutex::new(Vec::new()),
    }
}

fn plant_live(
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

fn drive_as(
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
fn drive_handle(
    fixture: &Fixture,
    handle: RunHandle,
    seams: &DriveSeams,
    steps: usize,
    runner: &dyn Runner,
    hooks: &mut dyn TopologyHooks,
) -> Driven {
    drive_handle_observing(fixture, handle, seams, steps, runner, hooks, &mut |_, _| {})
}

fn drive_observing(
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

fn drive_handle_observing(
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

fn unavailable_terminals(
    log: &[TopologyEvent],
) -> Vec<crate::topology::events::MergeVerificationUnavailable> {
    log.iter()
        .filter_map(|event| match &event.body {
            TopologyEventBody::MergeVerificationUnavailable { data } => Some(data.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn a_gate_spawn_failure_during_integration_verification_defers_inside_max_defers() {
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

fn production_container_runner(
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

const RUNTIME_LOST_MID_GATE: [crate::runner::container::runtime::RuntimeOp; 3] = [
    crate::runner::container::runtime::RuntimeOp::Observe,
    crate::runner::container::runtime::RuntimeOp::Stop,
    crate::runner::container::runtime::RuntimeOp::Remove,
];

fn last_event_kind(fixture: &Fixture) -> String {
    TopologyFold::parse_log(&fixture.log_bytes())
        .expect("the log parses")
        .last()
        .map(|event| event.body.kind().to_owned())
        .expect("the log has events")
}

fn snapshot_intents(fixture: &Fixture) -> Vec<crate::workspace_manager::Slot> {
    fixture
        .manager()
        .intents()
        .expect("intents")
        .into_iter()
        .filter(|slot| matches!(slot, crate::workspace_manager::Slot::Snapshot { .. }))
        .collect()
}

#[test]
fn a_lost_gate_container_is_reclaimed_by_the_next_resume_before_the_verification_is_settled() {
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

fn plant_over_limit_repair(fixture: &Fixture) -> (crate::topology::events::MergeRejected, TaskKey) {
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
fn plant_rejected_repair(fixture: &Fixture) -> (crate::topology::events::MergeRejected, TaskKey) {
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

fn plant_stale_queued_candidate(fixture: &Fixture) -> (PlantedTransaction, CommitSha) {
    let head = plant_published_beta(fixture);
    let planted = plant_queued_candidate_events(fixture);
    (planted, head)
}

fn worktree_git_dir(worktree: &Path) -> PathBuf {
    PathBuf::from(crate::workspace_manager::fixture::git(
        worktree,
        &["rev-parse", "--absolute-git-dir"],
    ))
}

fn assert_staging_residue_reclaimed(fixture: &Fixture, staging: &Path, handle: &RunHandle) {
    assert!(
        !staging.exists(),
        "the staging worktree was removed with force"
    );
    assert!(
        fixture.manager().intents().expect("intents").is_empty(),
        "the staging intent was reclaimed"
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
        "no pin was created for a sequence that never started"
    );
    assert!(handle.fold.transaction().is_none());
    assert_eq!(
        handle.fold.task_state(ALPHA),
        Some(TaskState::AwaitingMerge),
        "the candidate is still queued: nothing was recorded for the interrupted pick"
    );
    assert!(
        merged_sequences(fixture) == vec![0] && interrupted_sequences(fixture).is_empty(),
        "only BETA's publication is recorded"
    );
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "run in a process of its own by the later-resume rest-refused regressions"]
fn a_later_resume_whose_every_rest_is_refused_child() {
    use crate::workspace_manager::fixture::{ParkedFork, refuse_rests_on_this_thread};

    let trunk =
        std::env::var("UPSTROKE_TEST_REST_REFUSED_TRUNK").expect("the parent names the trunk");
    let fixture = Fixture::healthy(&format!("rest-refused-{trunk}"));
    fixture.release_bound.set(Duration::from_millis(100));
    let parked = ParkedFork::holding_the_lease_of(&fixture.public());
    assert!(
        parked.is_alive() && rundir::observe_cleanup_hold(&fixture.public(), &mut NoHooks),
        "the parked fork {} holds the run's cleanup lease",
        parked.pid()
    );
    let before = fixture.log_bytes();
    let first = resume_through(&fixture, &trunk)
        .expect_err("production refuses a first resume at once while the lease is held");
    assert!(
        message(&first).contains("still has a process of its own alive"),
        "the first resume is production's own refusal: {}",
        message(&first)
    );
    assert_eq!(
        fixture.resume_attempts.get(),
        1,
        "the first resume is counted once"
    );
    assert!(
        fixture.hold_past_bound.get().is_none(),
        "a first resume waits for nothing"
    );
    refuse_rests_on_this_thread().expect("every rest of this thread is refused");
    let started = std::time::Instant::now();
    let later = resume_through(&fixture, &trunk).expect_err(
        "a later resume whose wait ran out still reaches production, which refuses the held lease",
    );
    let took = started.elapsed();
    let text = message(&later);
    assert!(
        text.contains("still has a process of its own alive") && text.contains(RUN_ID),
        "production's refusal, naming the run: {text}"
    );
    assert!(
        text.contains("still held after the full 100ms bound"),
        "with the wait's report that its whole bound ran out, every rest refused: {text}"
    );
    assert!(
        took >= Duration::from_millis(100) && took < Duration::from_secs(30),
        "the wait spent its bound and came back to it: {took:?}"
    );
    assert_eq!(
        fixture.resume_attempts.get(),
        2,
        "the later resume is counted once"
    );
    assert_eq!(fixture.log_bytes(), before, "nothing was appended");
    assert!(parked.is_alive(), "the holder outlived both refusals");
    let status = parked.release();
    assert!(
        status.success(),
        "the released fork exited cleanly: {status:?}"
    );
}

#[cfg(target_os = "linux")]
fn resume_through(fixture: &Fixture, trunk: &str) -> Result<(Recovered, RunHandle), UpstrokeError> {
    let mut hooks = HarnessTopologyHooks::new(harness());
    let runtime = runtime_holding_the_record();
    match trunk {
        "resume_with" => {
            resume_with(
                fixture,
                &mut hooks,
                &Given::healthy(fixture, &runtime, &AlwaysCertifies),
            )
            .0
        }
        "resume_as_certified_by" => {
            resume_as_certified_by(fixture, RESUMER, &runtime, &AlwaysCertifies, &mut hooks)
        }
        "resume_holding_manager" => resume_holding_manager(fixture, &fixture.manager(), &mut hooks),
        other => panic!("no trunk is named {other}"),
    }
}

#[test]
fn a_dependent_task_is_dispatched_into_its_dependencys_merged_work() {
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

#[test]
fn a_dispatch_recorded_before_this_rule_resumes_at_the_base_it_recorded() {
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

// ---------------------------------------------------------------------------
// PR9: a repair across a process boundary.
// ---------------------------------------------------------------------------

const REPAIR_MATERIALIZE: EffectSiteId = EffectSiteId::Object(ObjectSite::RepairMaterialize);

/// The repair's dispatch as the creator would have appended it: at the head
/// that rejected the candidate, inside its root's lineage lease, naming the
/// rejected candidate as its source.
fn repair_dispatched(
    rejection: &crate::topology::events::MergeRejected,
    key: TaskKey,
    generation: GenerationId,
) -> TopologyEventBody {
    repair_dispatched_in(rejection, key, generation, ALPHA)
}

fn repair_dispatched_in(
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
fn repair_attempt_started(key: TaskKey, attempt: u32) -> TopologyEventBody {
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

fn retained_by_the_creator(session: &str) -> AttemptSettlement {
    AttemptSettlement::Retained {
        retained_session: SessionId(session.to_owned()),
        retained_incarnation: Epoch(0),
    }
}

/// The repair's worktree as the killed creator left it: registered at the
/// slot the manager derives, at the recorded base, with nothing done in it.
fn plant_repair_worktree(fixture: &Fixture, key: TaskKey, base: &str) -> PathBuf {
    plant_task_worktree(fixture, key, base)
}

/// Any task's generation-0 worktree as a dead incarnation left it: intent
/// written, worktree added at `base`, nothing done in it.
fn plant_task_worktree(fixture: &Fixture, key: TaskKey, base: &str) -> PathBuf {
    let manager = fixture.manager();
    let slot = crate::engine::topology::dispatch::task_slot(key, GEN);
    manager
        .write_intent(&mut crate::workspace_manager::NoHooks, &slot)
        .expect("the repair's intent");
    manager
        .add_worktree(&mut crate::workspace_manager::NoHooks, &slot, base)
        .expect("the repair's worktree")
}

fn repair_dispatches(log: &[TopologyEvent], key: TaskKey) -> Vec<&TaskDispatched> {
    log.iter()
        .filter_map(|event| match &event.body {
            TopologyEventBody::TaskDispatched { data } if data.key == key => Some(data),
            _ => None,
        })
        .collect()
}

fn attempt_starts_of(log: &[TopologyEvent], key: TaskKey) -> Vec<&AttemptStarted4> {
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
#[test]
fn a_fresh_incarnation_closes_a_retained_repair_generation_lineage_held_and_the_next_materializes_again()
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

fn answers_of(
    log: &[TopologyEvent],
    key: TaskKey,
) -> Vec<&crate::topology::events::QuestionAnswered4> {
    log.iter()
        .filter_map(|event| match &event.body {
            TopologyEventBody::QuestionAnswered { data } if data.key == key => Some(data),
            _ => None,
        })
        .collect()
}

/// A one-off binding activates only through an option the spawn froze: text
/// that names no option is refused before anything is appended.
#[test]
fn a_binding_answer_naming_no_frozen_option_is_refused_before_any_append() {
    let fixture = Fixture::build(
        "one-off-binding-refused",
        Damage {
            two_tasks: true,
            small_only: true,
            ..Damage::default()
        },
    );
    let (_rejection, repair) = plant_rejected_repair(&fixture);
    let kinds_before = durable_kinds(&fixture);
    let driven = drive(
        &fixture,
        &DriveSeams {
            answer: Some(crate::ir::Answer::Answered {
                text: "gpt-5".to_owned(),
            }),
            ..DriveSeams::default()
        },
        1,
    );
    let refusal = match driven.progress.first() {
        Some(Err(error)) => error.to_string(),
        other => panic!("an answer naming no option was not refused: {other:?}"),
    };
    assert!(
        refusal.contains("none of the") && refusal.contains(&format!("task {}", repair.0)),
        "the refusal names the task and the offered options: {refusal}"
    );
    let mut expected = kinds_before;
    expected.push("run_resumed".to_owned());
    assert_eq!(
        durable_kinds(&fixture),
        expected,
        "nothing beyond the resume's own record was appended"
    );
    assert_eq!(
        replayed(&fixture).task_state(repair),
        Some(TaskState::AwaitingInput),
        "the question is still open"
    );
}

const ANSWER_INGEST_KILL_CHILD: &str = "engine::topology::recover::tests::answer_ingest_kill_child";

struct IngestKilledAt {
    inner: rundir::HarnessHooks,
    at: HookPhase,
}

impl rundir::RunDirHooks for IngestKilledAt {
    fn hook(&mut self, site: EffectSiteId, phase: HookPhase) -> Injection {
        let answered = self.inner.hook(site, phase);
        if site == EffectSiteId::Answer(crate::topology::effects::AnswerSite::Ingest)
            && phase == self.at
        {
            crate::observations::Exported::new(Arc::clone(self.inner.harness()))
                .carried(Injection::Kill)
        } else {
            answered
        }
    }
}

struct FunnelAnswers {
    dir: PathBuf,
    hooks: Mutex<IngestKilledAt>,
}

impl crate::interaction::AnswerSource for FunnelAnswers {
    fn id(&self) -> &'static str {
        "event-log"
    }

    fn resolve(&self, question: &crate::ir::Question) -> Result<crate::ir::Answer, UpstrokeError> {
        self.poll(question)
    }

    fn poll(&self, question: &crate::ir::Question) -> Result<crate::ir::Answer, UpstrokeError> {
        let component = crate::util::filename_component(question.id.as_str());
        let mut hooks = self.hooks.lock().unwrap_or_else(PoisonError::into_inner);
        match rundir::ingest_answer(&self.dir, &component, &mut *hooks)? {
            Some(text) => serde_json::from_str(&text).map_err(|error| UpstrokeError::Parse {
                message: format!("{component}: {error}"),
            }),
            None => Ok(crate::ir::Answer::Unanswered),
        }
    }
}

#[test]
#[ignore = "spawned as a subprocess by the answer-ingestion kill witnesses"]
fn answer_ingest_kill_child() {
    use crate::engine::topology::run::{RunSeams, TopologyRun};
    use crate::engine::topology::select::Ceiling;

    let repo_root = PathBuf::from(
        std::env::var("UPSTROKE_TEST_KILL_REPO").expect("the parent names the repository"),
    );
    let git_dir = PathBuf::from(
        std::env::var("UPSTROKE_TEST_KILL_GITDIR").expect("the parent names the git dir"),
    );
    let at = match std::env::var("UPSTROKE_TEST_KILL_PHASE")
        .expect("the parent names the phase")
        .as_str()
    {
        "before" => HookPhase::Before,
        "after" => HookPhase::After,
        other => panic!("`{other}` is not a phase of `Answer.Ingest`"),
    };
    let repo_key = RepoKey::v1(&std::fs::canonicalize(&git_dir).expect("the git dir exists"));
    let harness = harness();
    let mut hooks = HarnessTopologyHooks::new(Arc::clone(&harness));
    let runtime = runtime_holding_the_record();
    let liveness = FakeOwnerLiveness::new();
    let view = DisposableDirView::new(ContainerTrace::default());
    let incarnation = IncarnationId(RESUMER.to_owned());
    let today = container_selection();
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
    let inputs = FrozenInputs {
        plan: plan_with(true),
        normalized_plan_digest: "sha256:aaaa".to_owned(),
    };
    let mut warnings = Vec::new();
    let (_recovered, handle) = run_recovery_order(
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
            preflight: &AlwaysCertifies,
            refs: &manager,
            manager: &manager,
            clock: &Frozen,
        },
        &mut hooks,
        &mut warnings,
    )
    .expect("the child resumes the planted run");
    let mut run = TopologyRun::resumed(handle, inputs, Ceiling::unlimited());
    let sleeper = RecordingSleeper::default();
    let runner = RecordingRunner::default();
    let adapters = crate::engine::topology::scaffold::ScaffoldAdapters::new();
    let paths = crate::rundir::RunPaths::with_private_root(&repo_root, RUN_ID, &private_root);
    let plans = crate::engine::assembly::FrozenPlans {
        adapters: &adapters,
        paths: &paths,
        gates: &[],
        pools: &[],
        caps: &[],
        worker_timeout: Duration::from_secs(300),
        decisions: &[],
    };
    let answers = FunnelAnswers {
        dir: paths.answers(),
        hooks: Mutex::new(IngestKilledAt {
            inner: rundir::HarnessHooks::new(Arc::clone(&harness)),
            at,
        }),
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
        answers: &answers,
        ids: &FixedIds,
        halts_run: false,
    };
    let stepped = run.step(&seams, &mut hooks);
    panic!(
        "the kill at `Answer.Ingest` ({at}) did not take this process: {:?}",
        stepped.map(|_| ())
    );
}

fn a_kill_at_the_answer_ingestion_converges_on_the_next_incarnation(phase: HookPhase, tag: &str) {
    use crate::engine::topology::scaffold::KILL_CHILD_BOUND;
    use crate::topology::effects::{AnswerSite, EntryPhase, ResumeAction};
    use crate::workspace_manager::fixture::{died_by_abort, run_kill_child_within};

    let fixture = Fixture::build(
        tag,
        Damage {
            two_tasks: true,
            no_automatic_repairs: true,
            ..Damage::default()
        },
    );
    let (rejection, repair) = plant_over_limit_repair(&fixture);
    let question = rejection
        .repair
        .admission
        .question()
        .expect("a human admission carries its question")
        .clone();
    let paths = crate::rundir::RunPaths::with_private_root(
        &fixture.repo_root,
        &fixture.started.run_id,
        &fixture.private_root,
    );
    paths.create().expect("the run directories are creatable");
    let component = crate::util::filename_component(question.id.as_str());
    let stage = crate::rundir::stage_answer(
        &paths.answers(),
        &component,
        &crate::ir::Answer::Answered {
            text: question.options.first().expect("an option").clone(),
        },
        &mut crate::rundir::NoHooks,
    )
    .expect("the answer is staged");
    assert_eq!(
        crate::rundir::publish_answer(stage, &mut crate::rundir::NoHooks).expect("and published"),
        crate::interaction::AnswerPublication::Published
    );
    let published = paths.answers().join(format!("{component}.json"));
    let answer_bytes = std::fs::read(&published).expect("the published answer");
    let before = fixture.log_bytes();
    let events_before = TopologyFold::parse_log(&before)
        .expect("the planted log parses")
        .len();

    let Some(status) = run_kill_child_within(
        ANSWER_INGEST_KILL_CHILD,
        &[
            ("UPSTROKE_TEST_KILL_REPO", fixture.repo_root.as_os_str()),
            ("UPSTROKE_TEST_KILL_GITDIR", fixture.git_dir.as_os_str()),
            (
                "UPSTROKE_TEST_KILL_PHASE",
                std::ffi::OsStr::new(&phase.to_string()),
            ),
        ],
        KILL_CHILD_BOUND,
    ) else {
        panic!(
            "{tag}: the kill child armed at `Answer.Ingest` ({phase}) did not end within \
             {KILL_CHILD_BOUND:?}, and was killed and reaped"
        );
    };
    assert!(
        died_by_abort(&status),
        "{tag}: the child did not die by the kill at `Answer.Ingest` ({phase}): {status:?}"
    );
    assert!(
        !rundir::is_running(&fixture.public()),
        "{tag}: the run lock went with the dead process"
    );
    let after_kill = fixture.log_bytes();
    assert!(
        after_kill.starts_with(&before),
        "{tag}: the kill rewrote nothing of the planted log"
    );
    let events = TopologyFold::parse_log(&after_kill).expect("the log the kill left parses");
    assert_eq!(
        events
            .iter()
            .skip(events_before)
            .map(|event| event.body.kind())
            .collect::<Vec<_>>(),
        vec!["run_resumed"],
        "{tag}: the durable prefix is the child's resume and nothing after it"
    );
    assert!(
        answers_of(&events, repair).is_empty(),
        "{tag}: no `question_answered` precedes the recovery"
    );
    let site = EffectSiteId::Answer(AnswerSite::Ingest);
    let semantics = site.semantics(match phase {
        HookPhase::Before => EntryPhase::Before,
        HookPhase::After => EntryPhase::After,
        HookPhase::Point { .. } => panic!("the ingestion's coordinates are its two phases"),
    });
    assert!(
        semantics.rows.is_empty(),
        "{tag}: a read-only observation leaves no row holding anything ({:?})",
        semantics.rows
    );
    assert_eq!(
        semantics.action,
        match phase {
            HookPhase::Before => ResumeAction::ResumeUnperformed,
            _ => ResumeAction::RepeatObservation,
        },
        "{tag}: the action the authority tables for `{site}` ({phase})"
    );

    let observed = harness();
    let mut read_hooks = rundir::HarnessHooks::new(Arc::clone(&observed));
    let read = rundir::ingest_answer(&paths.answers(), &component, &mut read_hooks)
        .expect("the answer file reads")
        .expect("R21: the published answer survives the kill");
    drop(read_hooks);
    assert_eq!(
        read.as_bytes(),
        answer_bytes.as_slice(),
        "{tag}: byte for byte"
    );
    for seen in [HookPhase::Before, HookPhase::After] {
        assert!(
            observed
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .observed(site, seen),
            "{tag}: the surviving file is read through `{site}` ({seen}) under the production \
             adapter"
        );
    }

    let seams = DriveSeams {
        answers_from_run_dir: true,
        ..DriveSeams::default()
    };
    let runner = driven_runner(&seams);
    let mut hooks = HarnessTopologyHooks::new(harness());
    let driven = drive_as(
        &fixture,
        "01KZTCCCCCCCCCCCCCCCCCCCCC",
        &runtime_holding_the_record(),
        &seams,
        2,
        &runner,
        &mut hooks,
    );
    assert!(
        matches!(
            driven.progress.first(),
            Some(Ok(Progress::Answered {
                key,
                declined: false,
                ..
            })) if *key == repair
        ),
        "{tag}: the next incarnation's first step ingests the answer the dead one did not: {:?}",
        driven.progress
    );
    assert!(
        matches!(
            driven.progress.get(1),
            Some(Ok(Progress::Settled {
                key,
                accepted: true,
                ..
            })) if *key == repair
        ),
        "{tag}: and the activated repair runs: {:?}",
        driven.progress
    );
    let answers = answers_of(&driven.log, repair);
    assert_eq!(
        answers.len(),
        1,
        "{tag}: exactly one `question_answered` across the kill and the recovery"
    );
    assert_eq!(answers[0].question, question.id);
    assert_eq!(answers[0].via, "event-log");
    assert_eq!(
        std::fs::read(&published).expect("R21: the answer file is never pruned"),
        answer_bytes,
        "{tag}: the ingested file is left as it was published"
    );
    let again = drive_as(
        &fixture,
        "01KZTDDDDDDDDDDDDDDDDDDDDD",
        &runtime_holding_the_record(),
        &seams,
        2,
        &driven_runner(&seams),
        &mut HarnessTopologyHooks::new(harness()),
    );
    assert!(
        again
            .progress
            .iter()
            .all(|step| !matches!(step, Ok(Progress::Answered { .. }))),
        "{tag}: a further resume with the file still on disk ingests nothing, because its \
         question is closed: {:?}",
        again
            .progress
            .iter()
            .map(progress_shape)
            .collect::<Vec<_>>()
    );
    assert_eq!(
        answers_of(&again.log, repair).len(),
        1,
        "{tag}: still exactly one `question_answered`"
    );
    assert_eq!(
        std::fs::read(&published).expect("R21: the answer file is never pruned"),
        answer_bytes,
        "{tag}: and the file is untouched"
    );
    let events = TopologyFold::parse_log(&fixture.log_bytes()).expect("parses");
    let once = TopologyFold::replay(fixture.inputs(), &events).expect("replays");
    let twice = TopologyFold::replay(fixture.inputs(), &events).expect("replays again");
    assert_eq!(once.state(), twice.state(), "{tag}: replay twice equal");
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

fn plant_a_budget_stopped_run_whose_finalization_pruned_the_root(
    tag: &str,
) -> (Fixture, crate::topology::events::CandidateRef) {
    use crate::workspace_manager::fixture::git;

    let fixture = Fixture::build(
        tag,
        Damage {
            two_tasks: true,
            extra: vec![
                dispatched(),
                attempt_started(1),
                attempt_finished(
                    1,
                    AttemptSettlement::Closed {
                        transition: SettlementTransition::Retry,
                        lease: LeaseDisposition::PredictedReleased,
                    },
                ),
            ],
            ..Damage::default()
        },
    );
    let beta = plant_queued_beta(&fixture);
    git(
        &fixture.repo_root,
        &[
            "update-ref",
            fixture.started.integration_ref.as_str(),
            fixture.base_sha.as_str(),
        ],
    );
    let names = crate::engine::topology::candidate::CandidateNames::of(RUN_ID, BETA, GEN);
    assert!(
        ref_target(&fixture, names.prepared_ref.as_str()).is_some(),
        "{tag}: beta's candidate-prepared pin stands before the budget stop"
    );
    let stopped = drive(
        &fixture,
        &DriveSeams {
            run_ceiling_usd: Some(0.000_001),
            ..DriveSeams::default()
        },
        2,
    );
    let shapes: Vec<String> = stopped.progress.iter().map(progress_shape).collect();
    assert!(
        matches!(
            stopped.progress.get(1),
            Some(Ok(Progress::Finished {
                outcome: RunOutcome::BudgetExceeded,
                execution_root_removed: true,
                ..
            }))
        ),
        "{tag}: the run ends BudgetExceeded and finalization removes the execution root: {shapes:?}"
    );
    assert!(
        !fixture.manager().execution_root().exists(),
        "{tag}: the durable state the next resume starts from has no execution root"
    );
    assert_eq!(
        ref_target(&fixture, names.prepared_ref.as_str()),
        None,
        "{tag}: finalization pruned beta's candidate-prepared pin (R23)"
    );
    assert_eq!(
        ref_target(&fixture, beta.candidate_ref.as_str()).as_deref(),
        Some(beta.commit_sha.as_str()),
        "{tag}: the authoritative candidates ref stands (R11)"
    );
    (fixture, beta)
}

#[track_caller]
fn assert_the_resume_integrates_the_queued_candidate(
    fixture: &Fixture,
    beta: &crate::topology::events::CandidateRef,
    resumed: &Driven,
    tag: &str,
) {
    let shapes: Vec<String> = resumed.progress.iter().map(progress_shape).collect();
    assert!(
        resumed
            .progress
            .iter()
            .any(|step| matches!(step, Ok(Progress::Integrated { key, .. }) if *key == BETA)),
        "{tag}: the resume publishes the queued candidate without its pruned pin: {shapes:?}"
    );
    assert_eq!(
        ref_target(fixture, fixture.started.integration_ref.as_str()).as_deref(),
        Some(beta.commit_sha.as_str()),
        "{tag}: the integration ref is at beta's candidate commit"
    );
    let (once, events) = replayed_with_events(fixture);
    let twice = TopologyFold::replay(fixture.inputs(), &events).expect("replays again");
    assert_eq!(once.state(), twice.state(), "{tag}: replay twice equal");
}

#[test]
fn a_resume_after_finalization_pruned_the_execution_root_and_the_pins_recreates_the_root_and_integrates_the_queued_candidate()
 {
    let tag = "pruned-root-and-pins";
    let (fixture, beta) = plant_a_budget_stopped_run_whose_finalization_pruned_the_root(tag);
    let observed = harness();
    let mut hooks = HarnessTopologyHooks::new(Arc::clone(&observed));
    let resumed = drive_hooked(
        &fixture,
        &DriveSeams {
            run_ceiling_usd: Some(10.0),
            ..DriveSeams::default()
        },
        6,
        &mut hooks,
    );
    drop(hooks);
    let create_root = EffectSiteId::Worktree(WorktreeSite::CreateExecutionRoot);
    for phase in [HookPhase::Before, HookPhase::After] {
        assert!(
            observed
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .observed(create_root, phase),
            "{tag}: the resume recreates the pruned root through `{create_root}` ({phase})"
        );
    }
    assert_the_resume_integrates_the_queued_candidate(&fixture, &beta, &resumed, tag);
}

#[test]
fn a_fault_after_the_execution_root_is_recreated_leaves_the_root_and_the_next_resume_adopts_it() {
    let tag = "root-recreated-then-faulted";
    let (fixture, beta) = plant_a_budget_stopped_run_whose_finalization_pruned_the_root(tag);
    let create_root = EffectSiteId::Worktree(WorktreeSite::CreateExecutionRoot);
    let before = fixture.log_bytes();

    let faulted = harness();
    let mut armed = ArmedFinalization::new(&faulted, (create_root, HookPhase::After));
    let error = message(
        &resume_with_real_refs_hooked(&fixture, &mut armed)
            .expect_err("the fault after the root's creation ends the resume"),
    );
    drop(armed);
    assert!(
        error.contains(&format!("{create_root}")) && error.contains("after"),
        "{tag}: the injected error is the one returned: {error}"
    );
    assert!(
        faulted
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .observed(create_root, HookPhase::After),
        "{tag}: the armed coordinate was reached"
    );
    assert!(
        fixture.manager().execution_root().is_dir(),
        "{tag}: the root the funnel created stands (R18)"
    );
    assert_eq!(
        fixture.log_bytes(),
        before,
        "{tag}: nothing was appended before the fault"
    );

    let observed = harness();
    let mut hooks = HarnessTopologyHooks::new(Arc::clone(&observed));
    let resumed = drive_hooked(
        &fixture,
        &DriveSeams {
            run_ceiling_usd: Some(10.0),
            ..DriveSeams::default()
        },
        6,
        &mut hooks,
    );
    drop(hooks);
    assert_eq!(
        observed
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .count(create_root, HookPhase::Before),
        0,
        "{tag}: the next resume adopts the root the faulted one created and does not create it \
         again"
    );
    assert_the_resume_integrates_the_queued_candidate(&fixture, &beta, &resumed, tag);
}

#[track_caller]
fn assert_the_candidate_integrates_under_the_next_sequence_on_the_moved_head(
    fixture: &Fixture,
    driven: &Driven,
    head: &CommitSha,
    tag: &str,
) {
    assert!(
        matches!(
            driven.progress.first(),
            Some(Ok(Progress::Integrated {
                key: ALPHA,
                sequence: crate::topology::events::SequenceId(1),
                ..
            }))
        ),
        "{tag}: the stale candidate integrates under sequence 1: {:?}",
        driven.progress
    );
    let published =
        ref_target(fixture, fixture.started.integration_ref.as_str()).expect("the ref moved");
    assert_eq!(
        crate::workspace_manager::fixture::git(
            &fixture.repo_root,
            &["rev-parse", &format!("{published}^")]
        ),
        head.0,
        "{tag}: the proposal sits on the moved head"
    );
    assert!(
        fixture.manager().intents().expect("intents").is_empty(),
        "{tag}: nothing of the staging path is left after the publication"
    );
    assert_eq!(merged_sequences(fixture), vec![0, 1], "{tag}");
    let (once, events) = replayed_with_events(fixture);
    let twice = TopologyFold::replay(fixture.inputs(), &events).expect("replays again");
    assert_eq!(once.state(), twice.state(), "{tag}: replay twice equal");
}

#[test]
fn a_resume_over_a_stale_queued_candidate_with_nothing_staged_takes_the_staging_path_and_publishes_the_proposal()
 {
    let tag = "stale-nothing-staged";
    let fixture = Fixture::build(
        tag,
        Damage {
            two_tasks: true,
            ..Damage::default()
        },
    );
    the_runs_first_resume_by_an_incarnation_that_then_dies(&fixture, tag);
    let (_planted, head) = plant_stale_queued_candidate(&fixture);
    prune_the_planted_candidate_pins(&fixture, &[ALPHA, BETA], tag);
    assert_the_creation_prefix_is_complete(&fixture, tag);
    assert!(
        fixture.manager().intents().expect("intents").is_empty(),
        "{tag}: the durable prefix stages nothing: no staging intent, no staging worktree"
    );
    assert_eq!(
        ref_target(
            &fixture,
            crate::engine::topology::integrate::prepared_pin_ref(
                RUN_ID,
                crate::topology::events::SequenceId(1)
            )
            .as_str()
        ),
        None,
        "{tag}: and no prepared pin for the next sequence"
    );
    assert_eq!(merged_sequences(&fixture), vec![0], "{tag}");

    let observed = harness();
    let mut hooks = HarnessTopologyHooks::new(Arc::clone(&observed));
    let driven = drive_hooked(&fixture, &DriveSeams::default(), 1, &mut hooks);
    drop(hooks);
    assert_no_repair_of_the_creation_prefix(&observed, tag);
    for (site, phase) in [
        (
            EffectSiteId::Worktree(WorktreeSite::WriteStagingIntent),
            HookPhase::Before,
        ),
        (
            EffectSiteId::Worktree(WorktreeSite::WriteStagingIntent),
            HookPhase::After,
        ),
        (
            EffectSiteId::Worktree(WorktreeSite::AddStaging),
            HookPhase::After,
        ),
        (
            EffectSiteId::Object(ObjectSite::ProposalCherryPick),
            HookPhase::After,
        ),
        (EffectSiteId::Ref(RefSite::PinPrepared), HookPhase::After),
    ] {
        assert!(
            observed
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .observed(site, phase),
            "{tag}: the resumed step takes the staging path through `{site}` ({phase})"
        );
    }
    assert_the_candidate_integrates_under_the_next_sequence_on_the_moved_head(
        &fixture, &driven, &head, tag,
    );
}

#[test]
fn a_clean_staging_worktree_left_at_the_integration_head_is_reclaimed_and_the_candidate_integrates()
{
    let tag = "clean-staging-left";
    let fixture = Fixture::build(
        tag,
        Damage {
            two_tasks: true,
            ..Damage::default()
        },
    );
    the_runs_first_resume_by_an_incarnation_that_then_dies(&fixture, tag);
    let (_planted, head) = plant_stale_queued_candidate(&fixture);
    prune_the_planted_candidate_pins(&fixture, &[ALPHA, BETA], tag);
    let staging = plant_staging_worktree(&fixture, 1, head.as_str());
    assert_the_creation_prefix_is_complete(&fixture, tag);
    let site = EffectSiteId::Object(ObjectSite::ProposalCherryPick);
    let target = crate::workspace_manager::ResidueTarget::new(&fixture.repo_root)
        .at(&staging)
        .from_base(head.as_str());
    assert_eq!(
        crate::workspace_manager::classify_object_residue(site, &target).expect("classified"),
        crate::topology::effects::ObjectResidue::None,
        "{tag}: the staging worktree stands at the integration head with nothing cherry-picked \
         into it: `Worktree.AddStaging`'s after phase, `{site}`'s before phase"
    );

    let recovery = harness();
    let (_, handle) = resume_with_real_refs(&fixture, &recovery)
        .expect("the resume reclaims the clean staging worktree rather than refusing");
    assert_no_repair_of_the_creation_prefix(&recovery, tag);
    assert_staging_residue_reclaimed(&fixture, &staging, &handle);
    drop(handle);

    let driven = drive(&fixture, &DriveSeams::default(), 1);
    assert_the_candidate_integrates_under_the_next_sequence_on_the_moved_head(
        &fixture, &driven, &head, tag,
    );
}

const CANDIDATE_SEQUENCE_KILL_CHILD: &str =
    "engine::topology::recover::tests::candidate_sequence_kill_child";

struct EffectKilledAt {
    inner: HarnessTopologyHooks,
    effects: KillingEffects,
}

struct KillingEffects {
    inner: crate::workspace_manager::HarnessEffects,
    harness: Arc<Mutex<HookHarness>>,
    at: (EffectSiteId, HookPhase),
}

impl EffectKilledAt {
    fn new(harness: &Arc<Mutex<HookHarness>>, at: (EffectSiteId, HookPhase)) -> Self {
        Self {
            inner: HarnessTopologyHooks::new(Arc::clone(harness)),
            effects: KillingEffects {
                inner: crate::workspace_manager::HarnessEffects::new(Arc::clone(harness)),
                harness: Arc::clone(harness),
                at,
            },
        }
    }
}

impl crate::workspace_manager::EffectHooks for KillingEffects {
    fn phase(&mut self, site: EffectSiteId, phase: HookPhase) -> Injection {
        let answered = self.inner.phase(site, phase);
        if (site, phase) == self.at {
            crate::observations::Exported::new(Arc::clone(&self.harness)).carried(Injection::Kill)
        } else {
            answered
        }
    }

    fn refusal_cause(&self) -> Option<String> {
        self.inner.refusal_cause()
    }
}

impl TopologyHooks for EffectKilledAt {
    fn effects(&mut self) -> &mut dyn crate::workspace_manager::EffectHooks {
        &mut self.effects
    }

    fn rundir(&mut self) -> &mut dyn rundir::RunDirHooks {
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
    }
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
#[ignore = "spawned as a subprocess by the candidate-sequence kill witnesses"]
fn candidate_sequence_kill_child() {
    let root = PathBuf::from(
        std::env::var("UPSTROKE_TEST_KILL_ROOT").expect("the parent names the fixture root"),
    );
    let at = match std::env::var("UPSTROKE_TEST_KILL_COORDINATE")
        .expect("the parent names the coordinate")
        .as_str()
    {
        "before-commit-tree" => (
            EffectSiteId::Object(ObjectSite::CandidateCommitTree),
            HookPhase::Before,
        ),
        "commit-tree-id-unread" => (
            EffectSiteId::Object(ObjectSite::CandidateCommitTree),
            HookPhase::Point {
                point: SubEffectPoint::IdUnread,
                mode: InjectionMode::Kill,
            },
        ),
        "before-candidate-pin" => (
            EffectSiteId::Ref(RefSite::PinCandidatePrepared),
            HookPhase::Before,
        ),
        "after-candidates-ref" => (
            EffectSiteId::Ref(RefSite::CreateCandidates),
            HookPhase::After,
        ),
        "before-candidates-ref" => (
            EffectSiteId::Ref(RefSite::CreateCandidates),
            HookPhase::Before,
        ),
        "after-candidate-pin" => (
            EffectSiteId::Ref(RefSite::PinCandidatePrepared),
            HookPhase::After,
        ),
        "before-candidate-pin-delete" => (
            EffectSiteId::Ref(RefSite::DeleteCandidatePin),
            HookPhase::Before,
        ),
        "after-candidate-pin-delete" => (
            EffectSiteId::Ref(RefSite::DeleteCandidatePin),
            HookPhase::After,
        ),
        "after-candidate-stage" => (
            EffectSiteId::Object(ObjectSite::CandidateStage),
            HookPhase::After,
        ),
        "before-candidate-write-tree" => (
            EffectSiteId::Object(ObjectSite::CandidateWriteTree),
            HookPhase::Before,
        ),
        "after-candidate-write-tree" => (
            EffectSiteId::Object(ObjectSite::CandidateWriteTree),
            HookPhase::After,
        ),
        "after-snapshot-commit-tree" => (
            EffectSiteId::Object(ObjectSite::SnapshotCommitTree),
            HookPhase::After,
        ),
        "snapshot-commit-tree-id-unread" => (
            EffectSiteId::Object(ObjectSite::SnapshotCommitTree),
            HookPhase::Point {
                point: SubEffectPoint::IdUnread,
                mode: InjectionMode::Kill,
            },
        ),
        "after-snapshot-intent" => (
            EffectSiteId::Snapshot(SnapshotSite::WriteIntent),
            HookPhase::After,
        ),
        "before-snapshot-add" => (EffectSiteId::Snapshot(SnapshotSite::Add), HookPhase::Before),
        "after-snapshot-add" => (EffectSiteId::Snapshot(SnapshotSite::Add), HookPhase::After),
        other => panic!("`{other}` is not a coordinate of the candidate sequence"),
    };
    let fixture = Fixture::adopted_by_a_kill_child(root, plan());
    let armed = harness();
    if let HookPhase::Point { point, mode } = at.1 {
        armed
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .arm(at.0, point, mode)
            .expect("the point supports a kill");
    }
    let mut hooks = EffectKilledAt::new(&armed, at);
    let driven = drive_as(
        &fixture,
        RESUMER,
        &runtime_holding_the_record(),
        &DriveSeams::default(),
        1,
        &RecordingRunner::editing(),
        &mut hooks,
    );
    panic!(
        "the kill at `{}` ({}) did not take this process: {:?}",
        at.0,
        at.1,
        driven
            .progress
            .iter()
            .map(progress_shape)
            .collect::<Vec<_>>()
    );
}

fn kill_the_candidate_sequence(fixture: &Fixture, coordinate: &str, tag: &str) -> usize {
    use crate::engine::topology::scaffold::KILL_CHILD_BOUND;
    use crate::workspace_manager::fixture::{died_by_abort, run_kill_child_within};

    let planted = durable_kinds(fixture).len();
    let Some(status) = run_kill_child_within(
        CANDIDATE_SEQUENCE_KILL_CHILD,
        &[
            ("UPSTROKE_TEST_KILL_ROOT", fixture.root.as_os_str()),
            (
                "UPSTROKE_TEST_KILL_COORDINATE",
                std::ffi::OsStr::new(coordinate),
            ),
        ],
        KILL_CHILD_BOUND,
    ) else {
        panic!(
            "{tag}: the kill child armed at `{coordinate}` did not end within \
             {KILL_CHILD_BOUND:?}, and was killed and reaped"
        );
    };
    assert!(
        died_by_abort(&status),
        "{tag}: the child did not die by the kill at `{coordinate}`: {status:?}"
    );
    assert!(
        !rundir::is_running(&fixture.public()),
        "{tag}: the run lock went with the dead process"
    );
    planted
}

fn kinds_after(fixture: &Fixture, planted: usize) -> Vec<String> {
    durable_kinds(fixture).into_iter().skip(planted).collect()
}

fn unreachable_commit_subjects_of(fixture: &Fixture) -> Vec<String> {
    use crate::workspace_manager::fixture::git;

    crate::workspace_manager::unreachable_objects(&fixture.repo_root)
        .expect("fsck")
        .into_iter()
        .filter(|object| git(&fixture.repo_root, &["cat-file", "-t", object]) == "commit")
        .map(|commit| git(&fixture.repo_root, &["show", "-s", "--format=%s", &commit]))
        .collect()
}

#[track_caller]
fn assert_no_unreachable_commit_but_snapshot_inputs(fixture: &Fixture, tag: &str) {
    let subjects = unreachable_commit_subjects_of(fixture);
    assert!(
        subjects
            .iter()
            .all(|subject| subject == "upstroke: ephemeral snapshot input"),
        "{tag}: the only unreferenced commits are the judge's snapshot inputs: {subjects:?}"
    );
}

fn prepared_candidates_of(fixture: &Fixture) -> Vec<crate::topology::events::CandidatePrepared> {
    TopologyFold::parse_log(&fixture.log_bytes())
        .expect("the log parses")
        .into_iter()
        .filter_map(|event| match event.body {
            TopologyEventBody::CandidatePrepared { data } => Some(*data),
            _ => None,
        })
        .collect()
}

#[track_caller]
fn assert_replays_twice_equal(fixture: &Fixture, tag: &str) {
    let (once, events) = replayed_with_events(fixture);
    let twice = TopologyFold::replay(fixture.inputs(), &events).expect("replays again");
    assert_eq!(once.state(), twice.state(), "{tag}: replay twice equal");
}

/// Whether Git lists `worktree` among the repository's registered worktrees: a
/// settlement that removes only the intent, or the directory by hand, leaves the
/// registration behind.
fn registered_with_git(
    manager: &crate::workspace_manager::WorkspaceManager,
    worktree: &Path,
) -> bool {
    manager
        .worktree_records()
        .expect("worktree records")
        .iter()
        .any(|record| {
            record.path().file_name() == worktree.file_name()
                && match (record.path().parent(), worktree.parent()) {
                    (Some(listed), Some(wanted)) => crate::util::same_path(listed, wanted),
                    _ => false,
                }
        })
}

#[test]
fn a_kill_before_the_candidate_commit_is_written_is_settled_interrupted_and_the_next_generation_writes_it()
 {
    use crate::engine::topology::candidate::{CandidateRecovery, recovery_for};
    use crate::topology::effects::{EntryPhase, ResumeAction};

    let tag = "kill-before-candidate-commit";
    let fixture = Fixture::healthy(tag);
    let planted = kill_the_candidate_sequence(&fixture, "before-commit-tree", tag);

    let site = EffectSiteId::Object(ObjectSite::CandidateCommitTree);
    let semantics = site.semantics(EntryPhase::Before);
    assert!(
        semantics.rows.is_empty(),
        "{tag}: nothing of `{site}` was performed, so no row holds anything ({:?})",
        semantics.rows
    );
    assert_eq!(semantics.action, ResumeAction::ResumeUnperformed, "{tag}");
    assert_eq!(
        kinds_after(&fixture, planted),
        vec!["run_resumed", "task_dispatched", "attempt_started"],
        "{tag}: the attempt is in flight and nothing durable names a candidate"
    );
    let manager = fixture.manager();
    let slot = crate::engine::topology::dispatch::task_slot(ALPHA, GEN);
    let worktree = manager.slot_path(&slot);
    assert!(
        worktree.is_dir() && manager.intents().expect("intents").contains(&slot),
        "{tag}: R9: the attempt's worktree and intent stand"
    );
    assert!(
        registered_with_git(&manager, &worktree),
        "{tag}: and Git lists the worktree"
    );
    assert_no_unreachable_commit_but_snapshot_inputs(&fixture, tag);
    assert!(
        pins_of(&fixture).is_empty() && candidates_refs_of(&fixture).is_empty(),
        "{tag}: and no ref names one"
    );
    assert_eq!(
        recovery_for(&manager, RUN_ID, &replayed(&fixture), ALPHA).expect("classify"),
        CandidateRecovery {
            promotion: None,
            orphan_pin: None,
            settles_interrupted: true,
        },
        "{tag}: the unsettled attempt is owed an interrupted settlement and no object"
    );

    let observed = harness();
    let mut hooks = HarnessTopologyHooks::new(Arc::clone(&observed));
    let (recovered, handle) = resume_as(
        &fixture,
        "01KZTCCCCCCCCCCCCCCCCCCCCC",
        &runtime_holding_the_record(),
        &mut hooks,
    )
    .expect("the next incarnation resumes");
    assert_eq!(
        recovered.interrupted, 1,
        "{tag}: step (d) settles the attempt the dead incarnation left in flight"
    );
    assert!(
        recovered.finished.is_empty(),
        "{tag}: there is no promotion to finish"
    );
    assert!(
        !worktree.exists() && !manager.intents().expect("intents").contains(&slot),
        "{tag}: the closed generation's worktree and intent are reclaimed"
    );
    assert!(
        !registered_with_git(&manager, &worktree),
        "{tag}: and its Git registration is gone"
    );
    assert!(
        !observed
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .observed(site, HookPhase::Before),
        "{tag}: the recovery writes no candidate commit of its own"
    );
    let runner = RecordingRunner::editing();
    let driven = drive_handle(
        &fixture,
        handle,
        &DriveSeams::default(),
        1,
        &runner,
        &mut hooks,
    );
    drop(hooks);
    assert!(
        matches!(
            driven.progress.first(),
            Some(Ok(Progress::Settled {
                key: ALPHA,
                accepted: true,
                ..
            }))
        ),
        "{tag}: the next generation's attempt is accepted: {:?}",
        driven
            .progress
            .iter()
            .map(progress_shape)
            .collect::<Vec<_>>()
    );
    assert_eq!(
        kinds_after(&fixture, planted),
        vec![
            "run_resumed",
            "task_dispatched",
            "attempt_started",
            "attempt_interrupted",
            "run_resumed",
            "task_dispatched",
            "attempt_started",
            "candidate_prepared",
            "task_candidate_created",
        ],
        "{tag}: the settlement, then the next generation's whole candidate sequence"
    );
    for phase in [HookPhase::Before, HookPhase::After] {
        assert!(
            observed
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .observed(site, phase),
            "{tag}: the resumed incarnation performs `{site}` ({phase}) from the prefix in which \
             nothing was performed"
        );
    }
    let prepared = prepared_candidates_of(&fixture);
    assert_eq!(prepared.len(), 1, "{tag}: one candidate across the kill");
    let candidate = prepared.first().expect("the next generation's candidate");
    assert_eq!(candidate.generation, GenerationId(1), "{tag}");
    assert_eq!(
        candidates_refs_of(&fixture),
        vec![(
            candidate.candidate_ref.0.clone(),
            candidate.commit_sha.0.clone()
        )],
        "{tag}: R11 at the commit the next generation wrote"
    );
    assert!(pins_of(&fixture).is_empty(), "{tag}: its pin is pruned");
    assert_no_unreachable_commit_but_snapshot_inputs(&fixture, tag);
    assert!(
        recovery_for(&manager, RUN_ID, &replayed(&fixture), ALPHA)
            .expect("classify again")
            .is_empty(),
        "{tag}: nothing is owed after the recovery"
    );
    assert_replays_twice_equal(&fixture, tag);
}

fn object_present(fixture: &Fixture, object: &str) -> bool {
    crate::workspace_manager::fixture::git_out(&fixture.repo_root, &["cat-file", "-e", object])
        .status
        .success()
}

fn a_kill_at_the_candidate_pins_deletion_converges_on_the_next_resume(phase: HookPhase) {
    use crate::engine::topology::candidate::recovery_for;
    use crate::topology::effects::{EntryPhase, ResourceRow, ResumeAction};
    use crate::topology::fold::GenerationClass;

    let pin_stands = phase == HookPhase::Before;
    let (tag, coordinate) = if pin_stands {
        (
            "kill-before-candidate-pin-delete",
            "before-candidate-pin-delete",
        )
    } else {
        (
            "kill-after-candidate-pin-delete",
            "after-candidate-pin-delete",
        )
    };
    let fixture = Fixture::healthy(tag);
    let planted = kill_the_candidate_sequence(&fixture, coordinate, tag);

    let site = EffectSiteId::Ref(RefSite::DeleteCandidatePin);
    let semantics = site.semantics(if pin_stands {
        EntryPhase::Before
    } else {
        EntryPhase::After
    });
    assert_eq!(
        (semantics.rows, semantics.action),
        if pin_stands {
            (vec![ResourceRow::R23], ResumeAction::ResumeUnperformed)
        } else {
            (vec![ResourceRow::R27], ResumeAction::ReclaimReleased)
        },
        "{tag}"
    );
    assert_eq!(
        kinds_after(&fixture, planted),
        vec![
            "run_resumed",
            "task_dispatched",
            "attempt_started",
            "candidate_prepared",
            "task_candidate_created",
        ],
        "{tag}: the candidate is created and queued, and nothing follows its queue position"
    );
    let prepared = prepared_candidates_of(&fixture);
    let candidate = prepared.first().expect("the prepared candidate").clone();
    let commit = candidate.commit_sha.0.clone();
    assert_eq!(
        candidates_refs_of(&fixture),
        vec![(candidate.candidate_ref.0.clone(), commit.clone())],
        "{tag}: R11: the candidates ref stands at the recorded commit"
    );
    assert_eq!(
        ref_target(&fixture, candidate.prepared_ref.as_str()),
        pin_stands.then(|| commit.clone()),
        "{tag}: R23: the pin stands at the recorded commit before its deletion and is gone after"
    );
    assert_eq!(
        candidate_pins_on_disk(&fixture).len(),
        usize::from(pin_stands),
        "{tag}: and Git lists no other candidate-prepared pin"
    );
    assert!(
        !crate::workspace_manager::unreachable_objects(&fixture.repo_root)
            .expect("fsck")
            .contains(&commit),
        "{tag}: the candidates ref keeps the commit reachable with or without the pin"
    );
    let manager = fixture.manager();
    let slot = crate::engine::topology::dispatch::task_slot(ALPHA, GEN);
    let worktree = manager.slot_path(&slot);
    assert!(
        worktree.is_dir() && manager.intents().expect("intents").contains(&slot),
        "{tag}: the deletion comes before the reclaim: the generation's worktree and intent stand"
    );
    let fold = replayed(&fixture);
    assert_eq!(
        fold.task(ALPHA)
            .and_then(|task| task.generations.last())
            .map(|generation| generation.class.clone()),
        Some(GenerationClass::Closed),
        "{tag}: `task_candidate_created` closed the generation"
    );
    let recovery = recovery_for(&manager, RUN_ID, &fold, ALPHA).expect("classify");
    assert!(
        !recovery.settles_interrupted && recovery.orphan_pin.is_none(),
        "{tag}: {recovery:?}"
    );
    assert_eq!(
        recovery.promotion.is_some(),
        pin_stands,
        "{tag}: a standing pin is an unfinished promotion, and a deleted one owes nothing: \
         {recovery:?}"
    );

    let observed = harness();
    let mut hooks = HarnessTopologyHooks::new(Arc::clone(&observed));
    let (recovered, handle) = resume_as(
        &fixture,
        "01KZTCCCCCCCCCCCCCCCCCCCCC",
        &runtime_holding_the_record(),
        &mut hooks,
    )
    .expect("the next incarnation resumes");
    assert_eq!(
        recovered.finished,
        if pin_stands { vec![ALPHA] } else { Vec::new() },
        "{tag}: step (f) finishes the promotion a standing pin leaves unfinished"
    );
    assert_eq!(recovered.interrupted, 0, "{tag}: nothing is in flight");
    {
        let seen = observed.lock().unwrap_or_else(PoisonError::into_inner);
        for entered in [HookPhase::Before, HookPhase::After] {
            assert_eq!(
                seen.count(site, entered),
                u32::from(pin_stands),
                "{tag}: the resume deletes the pin once from the prefix in which it stands, and \
                 adopts the deletion the dead incarnation completed ({entered})"
            );
        }
        assert_eq!(
            seen.count(
                EffectSiteId::Ref(RefSite::CreateCandidates),
                HookPhase::Before
            ),
            0,
            "{tag}: and creates no candidates ref: the one that stands is adopted"
        );
    }
    assert_eq!(
        kinds_after(&fixture, planted),
        vec![
            "run_resumed",
            "task_dispatched",
            "attempt_started",
            "candidate_prepared",
            "task_candidate_created",
            "run_resumed",
        ],
        "{tag}: the recovery appends its `run_resumed` and no second queue position"
    );
    assert_eq!(
        candidates_refs_of(&fixture),
        vec![(candidate.candidate_ref.0.clone(), commit.clone())],
        "{tag}: R11 is not moved"
    );
    assert!(pins_of(&fixture).is_empty(), "{tag}: no pin stands");
    assert!(
        !worktree.exists()
            && !registered_with_git(&manager, &worktree)
            && !manager.intents().expect("intents").contains(&slot),
        "{tag}: the closed generation's worktree is reclaimed, its Git registration and intent \
         gone"
    );
    assert!(
        recovery_for(&manager, RUN_ID, &replayed(&fixture), ALPHA)
            .expect("classify again")
            .is_empty(),
        "{tag}: a finished promotion owes nothing"
    );
    assert_replays_twice_equal(&fixture, tag);

    let runner = RecordingRunner::editing();
    let driven = drive_handle(
        &fixture,
        handle,
        &DriveSeams::default(),
        1,
        &runner,
        &mut hooks,
    );
    drop(hooks);
    assert!(
        matches!(
            driven.progress.first(),
            Some(Ok(Progress::Integrated { key: ALPHA, .. }))
        ),
        "{tag}: the queued candidate integrates: {:?}",
        driven
            .progress
            .iter()
            .map(progress_shape)
            .collect::<Vec<_>>()
    );
    assert_eq!(
        ref_target(&fixture, fixture.started.integration_ref.as_str()),
        Some(commit),
        "{tag}: the integration ref is at the candidate the dead incarnation created"
    );
    assert_eq!(
        durable_kinds(&fixture)
            .iter()
            .filter(|kind| *kind == "task_candidate_created")
            .count(),
        1,
        "{tag}: one queue position across the kill and the recovery"
    );
    assert_replays_twice_equal(&fixture, &format!("{tag}: after the next step"));
}

#[test]
fn an_error_after_the_logs_torn_tail_is_truncated_refuses_the_resume_before_any_effect_and_the_next_resume_converges()
 {
    use crate::topology::effects::{EntryPhase, ResourceRow};

    let tag = "open-log-truncate-error";
    let fixture = Fixture::healthy(tag);
    let planted = the_runs_first_resume_by_an_incarnation_that_then_dies(&fixture, tag);
    let committed = fixture.log_bytes();
    crate::workspace_manager::fixture::write_file(
        &fixture.log(),
        &[
            committed.as_slice(),
            b"{\"ts\":\"2026-08-23T09:41".as_slice(),
        ]
        .concat(),
    );
    let site = EffectSiteId::Event(EventSite::OpenLog);
    let point = SubEffectPoint::TruncateTornTail;
    let mode = InjectionMode::ErrorReturn;
    assert_eq!(
        site.semantics(EntryPhase::Point { point, mode }).rows,
        vec![ResourceRow::R21],
        "{tag}"
    );
    assert_the_creation_prefix_is_complete(&fixture, tag);

    let faulted = harness();
    faulted
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .arm(site, point, mode)
        .expect("TruncateTornTail supports an error return");
    let text = message(
        &resume_with_real_refs(&fixture, &faulted)
            .map(|_| ())
            .expect_err("the error after the truncation refuses the resume"),
    );
    assert!(
        text.contains(point.name()) && text.contains("the run is resumable"),
        "{tag}: the write command refuses resumably, naming the point: {text}"
    );
    assert_eq!(
        fixture.log_bytes(),
        committed,
        "{tag}: the unterminated final line is truncated and nothing is appended"
    );
    {
        let seen = faulted.lock().unwrap_or_else(PoisonError::into_inner);
        assert!(
            seen.observed(site, HookPhase::Point { point, mode }),
            "{tag}: the armed point fired"
        );
        assert!(
            !seen.touched(EffectSiteId::Event(EventSite::ProvePrefixStable))
                && !seen.touched(EffectSiteId::RunDir(RunDirSite::RemoveMarker))
                && !seen.touched(EffectSiteId::Event(EventSite::Append)),
            "{tag}: no proof, no census effect and no recovery event follow the refusal"
        );
        let beyond_the_open: Vec<EffectSiteId> = seen
            .coverage()
            .iter()
            .map(|observation| observation.site)
            .filter(|site| {
                !matches!(
                    site,
                    EffectSiteId::Lock(_) | EffectSiteId::Event(EventSite::OpenLog)
                )
            })
            .collect();
        assert!(
            beyond_the_open.is_empty(),
            "{tag}: the refused resume entered nothing but its locks and the open: \
             {beyond_the_open:?}"
        );
    }

    let observed = harness();
    let (_, handle) =
        resume_with_real_refs(&fixture, &observed).expect("the next resume converges");
    drop(handle);
    assert_no_repair_of_the_creation_prefix(&observed, tag);
    {
        let seen = observed.lock().unwrap_or_else(PoisonError::into_inner);
        assert!(
            seen.observed(site, HookPhase::After)
                && seen.observed(
                    EffectSiteId::Event(EventSite::ProvePrefixStable),
                    HookPhase::After
                ),
            "{tag}: the next open repeats the barrier"
        );
        assert!(
            !seen.reached_point(site, point, mode),
            "{tag}: the truncation the refused open made stands, so nothing is truncated again"
        );
    }
    assert!(
        fixture.log_bytes().starts_with(&committed),
        "{tag}: the committed prefix survives"
    );
    assert_eq!(
        kinds_after(&fixture, planted),
        vec!["run_resumed"],
        "{tag}: the next resume appends after the committed prefix"
    );
    assert_replays_twice_equal(&fixture, tag);
}

fn worktree_lease_answer(fixture: &Fixture) -> String {
    let exe = std::env::current_exe().expect("the test binary");
    let spec = CommandSpec::new(exe.to_string_lossy().into_owned())
        .arg("--exact")
        .arg("rundir::tests::worktree_lease_probe_child")
        .arg("--ignored")
        .arg("--nocapture")
        .env(
            "UPSTROKE_TEST_WORKTREE_DIR",
            fixture.repo_root.to_string_lossy().into_owned(),
        )
        .env(
            "UPSTROKE_TEST_WORKTREE_GIT_DIR",
            fixture.git_dir.to_string_lossy().into_owned(),
        );
    let output = crate::runner::host::HostRunner::new()
        .run_blocking(&crate::runner::gate_request(
            spec,
            fixture.root.clone(),
            Duration::from_secs(60),
            crate::runner::InvocationId::attempt(
                ALPHA,
                GEN,
                crate::topology::events::AttemptNumber(1),
                crate::runner::invocation::AttemptRole::Gate(0),
                0,
            ),
        ))
        .expect("the lease probe runs through the process funnel");
    assert_eq!(
        output.code,
        Some(0),
        "the lease probe failed: {}",
        output.stderr
    );
    output
        .stdout
        .lines()
        .find(|line| matches!(*line, "absent" | "free" | "refused"))
        .unwrap_or_else(|| panic!("the lease probe gave no answer: {}", output.stdout))
        .to_owned()
}

fn a_fault_at_the_worktree_lease_ends_the_resume_and_the_next_resume_converges(
    site: LockSite,
    phase: HookPhase,
    tag: &str,
) {
    use crate::topology::effects::{EntryPhase, ResourceRow, ResumeAction};

    let fixture = Fixture::healthy(tag);
    let lock_file = fixture.worktree_lock_file();
    assert!(
        !lock_file.exists(),
        "{tag}: the planted run has never taken its worktree lease"
    );
    let create = EffectSiteId::Lock(LockSite::CreateWorktreeLockFile);
    let site = EffectSiteId::Lock(site);
    let semantics = site.semantics(match phase {
        HookPhase::Before => EntryPhase::Before,
        HookPhase::After => EntryPhase::After,
        HookPhase::Point { .. } => panic!("a lease site's coordinates are its two hook phases"),
    });
    assert_eq!(
        semantics.rows,
        match (phase, site == create) {
            (HookPhase::After, true) => vec![ResourceRow::R25],
            (HookPhase::After, false) => vec![ResourceRow::R17],
            _ => Vec::new(),
        },
        "{tag}"
    );
    assert_eq!(
        semantics.action,
        if phase == HookPhase::Before {
            ResumeAction::ResumeUnperformed
        } else {
            ResumeAction::AdoptPerformed
        },
        "{tag}"
    );
    let planted = durable_kinds(&fixture).len();
    let before = fixture.log_bytes();

    let faulted = harness();
    let mut armed = ArmedFinalization::new(&faulted, (site, phase));
    let error = message(
        &resume_with_real_refs_hooked(&fixture, &mut armed)
            .expect_err("the fault at the lease ends the resume"),
    );
    drop(armed);
    assert!(
        error.contains(&format!("`{site}` ({phase})")),
        "{tag}: the injected error is the one returned: {error}"
    );
    {
        let seen = faulted.lock().unwrap_or_else(PoisonError::into_inner);
        assert!(
            seen.observed(site, phase),
            "{tag}: the armed coordinate was reached"
        );
        assert!(
            !seen.touched(EffectSiteId::Event(EventSite::OpenLog))
                && !seen.touched(EffectSiteId::RunDir(RunDirSite::RemoveMarker))
                && !seen.touched(EffectSiteId::Event(EventSite::Append)),
            "{tag}: nothing after the lease ran"
        );
    }
    assert_eq!(fixture.log_bytes(), before, "{tag}: nothing was appended");
    let create_performed = (site, phase) != (create, HookPhase::Before);
    assert_eq!(
        lock_file.exists(),
        create_performed,
        "{tag}: the lease's file is left exactly when its create was performed"
    );
    assert!(
        !rundir::is_running(&fixture.public()),
        "{tag}: the run lock went with the command"
    );
    if create_performed {
        assert_eq!(
            worktree_lease_answer(&fixture),
            "free",
            "{tag}: the command that ended holds no lease"
        );
        crate::workspace_manager::fixture::write_file(&lock_file, b"adopted");
    } else {
        assert_eq!(worktree_lease_answer(&fixture), "absent", "{tag}");
    }

    let observed = harness();
    let (_, handle) =
        resume_with_real_refs(&fixture, &observed).expect("the next resume takes the lease");
    {
        let seen = observed.lock().unwrap_or_else(PoisonError::into_inner);
        for (converged, phase) in [
            (LockSite::CreateWorktreeLockFile, HookPhase::Before),
            (LockSite::CreateWorktreeLockFile, HookPhase::After),
            (LockSite::AcquireWorktree, HookPhase::Before),
            (LockSite::AcquireWorktree, HookPhase::After),
        ] {
            assert!(
                seen.observed(EffectSiteId::Lock(converged), phase),
                "{tag}: the next resume runs `Lock.{}` ({phase})",
                converged.name()
            );
        }
    }
    assert_eq!(
        worktree_lease_answer(&fixture),
        "refused",
        "{tag}: the next resume holds the lease"
    );
    drop(handle);
    assert_eq!(
        worktree_lease_answer(&fixture),
        "free",
        "{tag}: and releases it with its handle"
    );
    if create_performed {
        assert_eq!(
            std::fs::read(&lock_file).expect("the lock file reads"),
            b"adopted",
            "{tag}: the file the faulted command created was adopted, not replaced"
        );
    }
    assert_eq!(
        kinds_after(&fixture, planted),
        vec!["run_resumed"],
        "{tag}: the next resume appends after the planted prefix"
    );
    assert_replays_twice_equal(&fixture, tag);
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

const SPAWNED_WORKER_PID: &str = "spawned-worker.pid";

struct SpawnPhaseFault {
    inner: crate::runner::HarnessHooks,
    at: Option<(crate::topology::effects::ProcessSite, HookPhase)>,
    injection: Injection,
    pid_file: Option<PathBuf>,
}

impl crate::agent::proc::SpawnHooks for SpawnPhaseFault {
    fn point(&mut self, point: SubEffectPoint) -> Injection {
        self.inner.point(point)
    }

    fn point_mode(&mut self, point: SubEffectPoint, mode: InjectionMode) -> Injection {
        self.inner.point_mode(point, mode)
    }

    fn phase(
        &mut self,
        site: crate::topology::effects::ProcessSite,
        phase: HookPhase,
    ) -> Injection {
        let answered = self.inner.phase(site, phase);
        if Some((site, phase)) == self.at {
            crate::observations::Exported::new(Arc::clone(self.inner.harness()))
                .carried(self.injection)
        } else {
            answered
        }
    }

    fn child_created(&mut self, pid: u32) {
        self.inner.child_created(pid);
        if let Some(file) = &self.pid_file {
            #[cfg(windows)]
            let record = format!(
                "{pid} {}",
                crate::agent::proc::process_creation_time(pid).unwrap_or(0)
            );
            #[cfg(not(windows))]
            let record = pid.to_string();
            crate::workspace_manager::fixture::write_file(file, record.as_bytes());
        }
    }
}

struct SpawningRunner {
    host: crate::runner::host::HostRunner,
    editing: RecordingRunner,
    program: CommandSpec,
    timeout: Option<Duration>,
}

impl crate::runner::contract::tests::InlineRunner for SpawningRunner {
    fn run_inline(&self, request: &RunnerRequest) -> Result<ProcessOutput, RunnerError> {
        if request.role == crate::runner::ExecutionRole::Implement {
            self.host.run_blocking(&RunnerRequest {
                command: self.program.clone(),
                timeout: self.timeout.unwrap_or(request.timeout),
                ..request.clone()
            })?;
        }
        self.editing.run_blocking(request)
    }
}

fn this_binary_running(test: &str) -> CommandSpec {
    CommandSpec::new(
        std::env::current_exe()
            .expect("the test binary")
            .to_string_lossy()
            .into_owned(),
    )
    .arg("--exact")
    .arg(test)
    .arg("--ignored")
}

fn spawn_point_named(name: &str) -> SubEffectPoint {
    crate::runner::SPAWN_SITE
        .sub_effects()
        .iter()
        .copied()
        .find(|point| point.name() == name)
        .unwrap_or_else(|| panic!("`{name}` is not a point of `Process.Spawn`"))
}

#[test]
#[ignore = "spawned as a subprocess by the process-spawn kill witnesses"]
fn process_spawn_kill_child() {
    use crate::engine::topology::select::Ceiling;

    let root = PathBuf::from(
        std::env::var("UPSTROKE_TEST_KILL_ROOT").expect("the parent names the fixture root"),
    );
    let coordinate =
        std::env::var("UPSTROKE_TEST_KILL_COORDINATE").expect("the parent names the coordinate");
    let fixture = Fixture::adopted_by_a_kill_child(root, plan());
    let harness = harness();
    let at = if coordinate == "After" {
        Some((
            crate::topology::effects::ProcessSite::Spawn,
            HookPhase::After,
        ))
    } else {
        harness
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .arm(
                crate::runner::SPAWN_SITE,
                spawn_point_named(&coordinate),
                InjectionMode::Kill,
            )
            .expect("the point supports a kill");
        None
    };
    let mut hooks = SpawnPhaseFault {
        inner: crate::runner::HarnessHooks::new(Arc::clone(&harness)),
        at,
        injection: Injection::Kill,
        pid_file: Some(fixture.root.join(SPAWNED_WORKER_PID)),
    };
    if coordinate == "AmbientJobJoined" {
        let contained = crate::runner::host::contain_write_command(&mut hooks);
        panic!("the kill at `{coordinate}` did not take this process: {contained:?}");
    }
    crate::runner::host::contain_write_command(&mut crate::agent::proc::NoHooks)
        .expect("the coordinator is contained, as every write command is before it spawns");
    let runner = SpawningRunner {
        host: crate::runner::host::HostRunner::new().with_hooks(Box::new(hooks)),
        editing: RecordingRunner::editing(),
        program: this_binary_running("engine::topology::coverage::tests::sleeps_until_terminated"),
        timeout: None,
    };
    let adapters = crate::engine::topology::scaffold::ScaffoldAdapters::new();
    with_live_run_hooked_runner(
        &fixture,
        &harness,
        Ceiling::unlimited(),
        &adapters,
        &runner,
        |run, seams, hooks| {
            let stepped = run.step(seams, hooks).map(|_| ());
            panic!("the kill at `{coordinate}` did not take this process: {stepped:?}");
        },
    );
}

fn a_fault_at_the_workers_termination_ends_the_step_and_the_next_resume_converges(
    phase: HookPhase,
    tag: &str,
) {
    use crate::engine::topology::select::Ceiling;
    use crate::topology::effects::ProcessSite;

    let fixture = Fixture::healthy(tag);
    let planted = durable_kinds(&fixture).len();
    let site = EffectSiteId::Process(ProcessSite::Terminate);
    let faulted = harness();
    let runner = SpawningRunner {
        host: crate::runner::host::HostRunner::new().with_hooks(Box::new(SpawnPhaseFault {
            inner: crate::runner::HarnessHooks::new(Arc::clone(&faulted)),
            at: Some((ProcessSite::Terminate, phase)),
            injection: Injection::Error,
            pid_file: None,
        })),
        editing: RecordingRunner::editing(),
        program: this_binary_running("engine::topology::coverage::tests::sleeps_until_terminated"),
        timeout: Some(Duration::from_secs(1)),
    };
    let adapters = crate::engine::topology::scaffold::ScaffoldAdapters::new();
    let stepped = with_live_run_hooked_runner(
        &fixture,
        &faulted,
        Ceiling::unlimited(),
        &adapters,
        &runner,
        |run, seams, hooks| run.step(seams, hooks),
    );
    let error = message(&stepped.expect_err("the fault at the worker's termination ends the step"));
    assert!(
        error.contains("Terminate") && error.contains(&format!("({phase})")),
        "{tag}: the injected error is the one the step returns: {error}"
    );
    assert!(
        faulted
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .observed(site, phase),
        "{tag}: the worker outlived its timeout and the funnel reached `{site}` ({phase})"
    );
    assert_eq!(
        kinds_after(&fixture, planted),
        vec!["run_resumed", "task_dispatched", "attempt_started"],
        "{tag}: the attempt is left in flight"
    );
    assert!(
        wait_for_cleanup_hold_release(&fixture.public()),
        "{tag}: no hold outlives the step: the funnel settled the worker it could not terminate \
         cleanly"
    );

    let observed = harness();
    let mut hooks = HarnessTopologyHooks::new(Arc::clone(&observed));
    let (recovered, handle) = resume_as(
        &fixture,
        "01KZTCCCCCCCCCCCCCCCCCCCCC",
        &runtime_holding_the_record(),
        &mut hooks,
    )
    .expect("the next resume converges");
    assert_eq!(
        recovered.interrupted, 1,
        "{tag}: step (d) settles the attempt"
    );
    let runner = RecordingRunner::editing();
    let driven = drive_handle(
        &fixture,
        handle,
        &DriveSeams::default(),
        1,
        &runner,
        &mut hooks,
    );
    drop(hooks);
    assert!(
        matches!(
            driven.progress.first(),
            Some(Ok(Progress::Settled {
                key: ALPHA,
                accepted: true,
                ..
            }))
        ),
        "{tag}: the next attempt is accepted: {:?}",
        driven
            .progress
            .iter()
            .map(progress_shape)
            .collect::<Vec<_>>()
    );
    assert_replays_twice_equal(&fixture, tag);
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
fn an_error_before_the_workers_process_is_spawned_spawns_nothing_and_the_next_step_spawns_it() {
    use crate::engine::topology::select::Ceiling;

    let tag = "spawn-error-before";
    let fixture = Fixture::healthy(tag);
    let planted = durable_kinds(&fixture).len();
    let site = crate::runner::SPAWN_SITE;
    let faulted = harness();
    let created_in_the_refused_step = fixture.root.join("created-in-the-refused-step.pid");
    let runner = SpawningRunner {
        host: crate::runner::host::HostRunner::new().with_hooks(Box::new(SpawnPhaseFault {
            inner: crate::runner::HarnessHooks::new(Arc::clone(&faulted)),
            at: Some((
                crate::topology::effects::ProcessSite::Spawn,
                HookPhase::Before,
            )),
            injection: Injection::Error,
            pid_file: Some(created_in_the_refused_step.clone()),
        })),
        editing: RecordingRunner::editing(),
        program: this_binary_running("a_test_this_tree_does_not_contain_and_never_will"),
        timeout: None,
    };
    let adapters = crate::engine::topology::scaffold::ScaffoldAdapters::new();
    let first = with_live_run_hooked_runner(
        &fixture,
        &faulted,
        Ceiling::unlimited(),
        &adapters,
        &runner,
        |run, seams, hooks| run.step(seams, hooks),
    );
    {
        let seen = faulted.lock().unwrap_or_else(PoisonError::into_inner);
        assert!(
            seen.observed(site, HookPhase::Before) && !seen.observed(site, HookPhase::After),
            "{tag}: the error came at the spawn's before phase"
        );
    }
    assert!(
        !created_in_the_refused_step.exists(),
        "{tag}: the funnel created a worker process before the refusal: {:?}",
        std::fs::read_to_string(&created_in_the_refused_step)
    );
    let kinds = kinds_after(&fixture, planted);
    assert!(
        kinds.starts_with(&[
            "run_resumed".to_owned(),
            "task_dispatched".to_owned(),
            "attempt_started".to_owned()
        ]) && !kinds.iter().any(|kind| kind == "candidate_prepared"),
        "{tag}: the attempt started and produced no candidate: {kinds:?} ({first:?})"
    );
    assert!(
        wait_for_cleanup_hold_release(&fixture.public()),
        "{tag}: no hold outlives a spawn that never happened"
    );

    let observed = harness();
    let mut hooks = HarnessTopologyHooks::new(Arc::clone(&observed));
    let (_, handle) = resume_as(
        &fixture,
        "01KZTCCCCCCCCCCCCCCCCCCCCC",
        &runtime_holding_the_record(),
        &mut hooks,
    )
    .expect("the next resume converges");
    let created_in_the_next_step = fixture.root.join("created-in-the-next-step.pid");
    let runner = SpawningRunner {
        host: crate::runner::host::HostRunner::new().with_hooks(Box::new(SpawnPhaseFault {
            inner: crate::runner::HarnessHooks::new(harness()),
            at: None,
            injection: Injection::Proceed,
            pid_file: Some(created_in_the_next_step.clone()),
        })),
        editing: RecordingRunner::editing(),
        program: this_binary_running("a_test_this_tree_does_not_contain_and_never_will"),
        timeout: None,
    };
    let driven = drive_handle(
        &fixture,
        handle,
        &DriveSeams::default(),
        2,
        &runner,
        &mut hooks,
    );
    drop(hooks);
    assert!(
        created_in_the_next_step.exists(),
        "{tag}: the next attempt's worker process was created through the funnel"
    );
    assert!(
        driven.progress.iter().any(|step| matches!(
            step,
            Ok(Progress::Settled {
                key: ALPHA,
                accepted: true,
                ..
            })
        )),
        "{tag}: the attempt whose worker was spawned is accepted: {:?}",
        driven
            .progress
            .iter()
            .map(progress_shape)
            .collect::<Vec<_>>()
    );
    assert_replays_twice_equal(&fixture, tag);
}

struct ContainerKilledAt {
    inner: crate::runner::container::HarnessHooks,
    at: (EffectSiteId, HookPhase),
}

impl crate::runner::container::ContainerHooks for ContainerKilledAt {
    fn phase(&mut self, site: EffectSiteId, phase: HookPhase) -> Injection {
        let answered = self.inner.phase(site, phase);
        if (site, phase) == self.at {
            crate::observations::Exported::new(Arc::clone(self.inner.harness()))
                .carried(Injection::Kill)
        } else {
            answered
        }
    }

    fn trace(&self) -> ContainerTrace {
        self.inner.trace()
    }
}

fn mount_phase_named(name: &str) -> HookPhase {
    match name {
        "Before" => HookPhase::Before,
        "After" => HookPhase::After,
        other => panic!("`{other}` is not a phase of `Container.MountGitView`"),
    }
}

#[test]
#[ignore = "spawned as a subprocess by the git-view mount kill witnesses"]
fn container_mount_kill_child() {
    use crate::topology::effects::ContainerSite;

    let root = PathBuf::from(
        std::env::var("UPSTROKE_TEST_KILL_ROOT").expect("the parent names the fixture root"),
    );
    let phase = mount_phase_named(
        &std::env::var("UPSTROKE_TEST_KILL_COORDINATE").expect("the parent names the phase"),
    );
    let fixture = Fixture::adopted_by_a_kill_child(root, plan_with(true));
    let fake = runtime_holding_the_record();
    let runner =
        production_container_runner(&fixture, &fake).with_hooks(Box::new(ContainerKilledAt {
            inner: crate::runner::container::HarnessHooks::new(harness()),
            at: (EffectSiteId::Container(ContainerSite::MountGitView), phase),
        }));
    let driven = drive_with(
        &fixture,
        &DriveSeams::default(),
        1,
        &runner,
        &mut HarnessTopologyHooks::new(harness()),
    );
    panic!(
        "the kill at the git view's mount ({phase}) did not take this process: {:?}",
        driven
            .progress
            .iter()
            .map(progress_shape)
            .collect::<Vec<_>>()
    );
}

fn integration_ref_reflog(fixture: &Fixture) -> Vec<String> {
    crate::workspace_manager::fixture::git(
        &fixture.repo_root,
        &[
            "reflog",
            "show",
            "--format=%H",
            fixture.started.integration_ref.as_str(),
        ],
    )
    .lines()
    .map(str::to_owned)
    .collect()
}

fn upstroke_refs_on_disk(fixture: &Fixture) -> Vec<String> {
    crate::workspace_manager::fixture::git(
        &fixture.repo_root,
        &[
            "for-each-ref",
            "--format=%(refname) %(objectname)",
            "refs/upstroke/",
        ],
    )
    .lines()
    .map(str::to_owned)
    .collect()
}

fn a_resume_over_a_creation_that_stopped_after_its_marker_was_removed_converges(
    ref_created: bool,
    tag: &str,
    before_the_resume: &dyn Fn(&Fixture),
) {
    let fixture = Fixture::healthy(tag);
    crate::workspace_manager::fixture::git(
        &fixture.repo_root,
        &["config", "core.logAllRefUpdates", "always"],
    );
    let manager = fixture.manager();
    let integration_ref = fixture.started.integration_ref.as_str().to_owned();
    let base = fixture.started.base_sha.as_str().to_owned();
    let remove_marker = EffectSiteId::RunDir(RunDirSite::RemoveMarker);
    let create_ref = EffectSiteId::Ref(RefSite::CreateIntegration);
    let committed = fixture.log_bytes();
    let marker = fixture.public().join(rundir::MARKER);
    assert!(
        marker.exists(),
        "{tag}: the fixture's creator left its marker standing (P6)"
    );

    let constructed = harness();
    rundir::remove_marker(
        &fixture.public(),
        &mut rundir::HarnessHooks::new(Arc::clone(&constructed)),
    )
    .expect("P7: the creator's marker is removed through its funnel");
    if ref_created {
        ensure_integration_ref(
            &manager,
            &mut crate::workspace_manager::HarnessEffects::new(Arc::clone(&constructed)),
            &integration_ref,
            &base,
        )
        .expect("P8: the integration ref is created through its funnel");
    }
    {
        let seen = constructed.lock().unwrap_or_else(PoisonError::into_inner);
        assert!(
            seen.observed(remove_marker, HookPhase::After)
                && seen.observed(create_ref, HookPhase::After) == ref_created,
            "{tag}: the prefix was built through the funnels whose phases it ends at"
        );
    }
    assert!(!marker.exists(), "{tag}: the marker is gone");
    assert_eq!(
        ref_target(&fixture, &integration_ref),
        ref_created.then(|| base.clone()),
        "{tag}: the ref exists exactly when its creation was performed"
    );
    assert_eq!(
        upstroke_refs_on_disk(&fixture),
        if ref_created {
            vec![format!("{integration_ref} {base}")]
        } else {
            Vec::new()
        },
        "{tag}: and it is the repository's own ref, as Git lists it, beside no other ref of the run"
    );
    assert!(
        !manager.execution_root().exists(),
        "{tag}: nothing the run does after its creation is on disk"
    );
    assert_eq!(
        fixture.log_bytes(),
        committed,
        "{tag}: the log is the creator's committed prefix"
    );

    before_the_resume(&fixture);
    // This process wrote the prefix above through the funnels, as the
    // creator's incarnation, and P8's ref write held the run's cleanup lease
    // here: the resume is a later incarnation's, and this process's own copies
    // of the lease are waited out first, as before every later resume, with
    // its bound and its refusal's note. Only a lease an observation finds held
    // is waited on: an observation that fails fails here at once.
    let past_bound = match await_own_lease_copies_release(&fixture) {
        Ok(()) => None,
        Err(LeaseCopyWait::PastBound(held)) => Some(held),
        Err(unobservable) => {
            panic!("{tag}: the run's cleanup lease, observed before the resume: {unobservable}")
        }
    };
    let recovery = harness();
    let (_, handle) = resume_with_real_refs(&fixture, &recovery)
        .map_err(|error| refusal_after_an_expired_wait(error, past_bound))
        .expect("the resume over the creation's prefix converges");
    drop(handle);
    assert_eq!(
        recovery
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .count(remove_marker, HookPhase::Before),
        0,
        "{tag}: the resume adopts the marker's removal and enters no `{remove_marker}`"
    );
    assert_eq!(
        create_ref_entries(&recovery),
        u32::from(!ref_created),
        "{tag}: the resume creates the ref only when the prefix does not hold it"
    );
    assert_eq!(
        ref_target(&fixture, &integration_ref),
        Some(base.clone()),
        "{tag}"
    );
    assert_eq!(
        upstroke_refs_on_disk(&fixture),
        vec![format!("{integration_ref} {base}")],
        "{tag}: the repository holds the run's integration ref at the recorded base, and no \
         other ref of the run"
    );
    assert_eq!(
        integration_ref_reflog(&fixture),
        vec![base],
        "{tag}: across the prefix and the resume the ref was created once, at the recorded name \
         and base"
    );
    let after = fixture.log_bytes();
    assert!(
        after.starts_with(&committed)
            && event_kinds(&after).last().map(String::as_str) == Some("run_resumed"),
        "{tag}: the resume appended its `run_resumed` after the committed prefix"
    );
    assert_replays_twice_equal(&fixture, tag);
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

#[test]
#[ignore = "spawned as a subprocess by the staging-path kill witness"]
fn staging_path_kill_child() {
    let root = PathBuf::from(
        std::env::var("UPSTROKE_TEST_KILL_ROOT").expect("the parent names the fixture root"),
    );
    let at = match std::env::var("UPSTROKE_TEST_KILL_COORDINATE")
        .expect("the parent names the coordinate")
        .as_str()
    {
        "before-prepared-pin" => (EffectSiteId::Ref(RefSite::PinPrepared), HookPhase::Before),
        "after-staging-intent" => (
            EffectSiteId::Worktree(WorktreeSite::WriteStagingIntent),
            HookPhase::After,
        ),
        "before-staging-add" => (
            EffectSiteId::Worktree(WorktreeSite::AddStaging),
            HookPhase::Before,
        ),
        "after-prepared-pin" => (EffectSiteId::Ref(RefSite::PinPrepared), HookPhase::After),
        other => panic!("`{other}` is not a coordinate of the staging path"),
    };
    let fixture = Fixture::adopted_by_a_kill_child(root, plan_with(true));
    let mut hooks = EffectKilledAt::new(&harness(), at);
    let driven = drive_hooked(&fixture, &DriveSeams::default(), 1, &mut hooks);
    panic!(
        "the kill at `{}` ({}) did not take this process: {:?}",
        at.0,
        at.1,
        driven
            .progress
            .iter()
            .map(progress_shape)
            .collect::<Vec<_>>()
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

fn with_live_run<R>(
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

fn with_live_run_hooked<R>(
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

fn closed_generations(log: &[TopologyEvent]) -> Vec<crate::topology::events::GenerationClosed> {
    log.iter()
        .filter_map(|event| match &event.body {
            TopologyEventBody::GenerationClosed { data } => Some(data.clone()),
            _ => None,
        })
        .collect()
}

fn finished_events(log: &[TopologyEvent]) -> Vec<RunFinished4> {
    log.iter()
        .filter_map(|event| match &event.body {
            TopologyEventBody::RunFinished { data } => Some(data.clone()),
            _ => None,
        })
        .collect()
}

fn parked_settlement(attempt: u32, question: &str) -> TopologyEventBody {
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

#[test]
fn a_budget_stopped_run_with_a_retained_generation_is_closed_run_ending_and_ends() {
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

fn publish_alpha(fixture: &Fixture) -> PlantedTransaction {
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

#[test]
fn append_error_inside_closure_ends_command_and_resume_completes_closure() {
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

#[test]
#[ignore = "spawned by kill_inside_closure_recovers"]
fn closure_kill_child() {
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

struct ArmedFinalization {
    inner: HarnessTopologyHooks,
    effects: ArmedSite,
    rundir: ArmedSite,
}

struct OrderedHooks {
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
    fn new(harness: &Arc<Mutex<HookHarness>>) -> Self {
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

    fn timeline(&self) -> SharedTimeline {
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

struct ArmedSite {
    harness: Arc<Mutex<HookHarness>>,
    at: (EffectSiteId, HookPhase),
    injection: Injection,
    nth: usize,
    seen: usize,
    report: Option<PathBuf>,
}

impl ArmedSite {
    fn consult(&mut self, site: EffectSiteId, phase: HookPhase) -> Injection {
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
    fn new(harness: &Arc<Mutex<HookHarness>>, at: (EffectSiteId, HookPhase)) -> Self {
        Self::answering(harness, at, Injection::Error)
    }

    fn answering(
        harness: &Arc<Mutex<HookHarness>>,
        at: (EffectSiteId, HookPhase),
        injection: Injection,
    ) -> Self {
        Self::answering_at_nth(harness, at, injection, 1)
    }

    fn answering_at_nth(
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

fn candidates_refs_of(fixture: &Fixture) -> Vec<(String, String)> {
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

fn pins_of(fixture: &Fixture) -> Vec<String> {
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
fn assert_finalized(planted: &FinishedPlanting, outcome: &RunOutcome, tag: &str) {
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

struct FinalizationEffect {
    sites: Vec<EffectSiteId>,
    label: &'static str,
    done: fn(&FinishedPlanting) -> bool,
    planted: fn(&FinishedPlanting) -> bool,
}

fn finalization_effects(outcome: &RunOutcome) -> Vec<FinalizationEffect> {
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
fn assert_objects_kept(planted: &FinishedPlanting, tag: &str) {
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

fn fault_at_a_finalization_cell_and_converge(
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

fn fault_at_every_finalization_cell(part: HookPhase) {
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

#[test]
#[ignore = "spawned as a subprocess by the finalization kill tests"]
fn finalization_kill_child() {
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

#[test]
#[ignore = "spawned as a subprocess by the finalization kill tests"]
fn finalization_resume_child() {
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
fn kill_inside_finalization(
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
fn resume_in_a_fresh_process(planted: &FinishedPlanting, tag: &str) -> (String, bool) {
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

fn kill_at_a_finalization_cell_and_converge(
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

fn kill_at_every_finalization_cell(outcome: &RunOutcome, part: HookPhase) {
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

fn outcome_short(outcome: &RunOutcome) -> &'static str {
    match outcome {
        RunOutcome::Complete => "complete",
        RunOutcome::Halted => "halted",
        RunOutcome::Parked => "parked",
        RunOutcome::BudgetExceeded => "budget",
    }
}

#[test]
fn kill_after_run_finished_before_report() {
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
    fn candidates_ref_display(&self) -> &str {
        self.candidate.candidate_ref.as_str()
    }
}

fn publish_answer_file(answers: &Path, id: &crate::ir::QuestionId, text: &str) {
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

fn with_live_run_hooked_runner<R>(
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

fn referenced_objects(fixture: &Fixture) -> Vec<String> {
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

fn slots_present(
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

fn files_ending_with(dir: &Path, suffix: &str) -> u32 {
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

fn files_under(dir: &Path) -> u32 {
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

fn store_objects(repo_root: &Path) -> Vec<String> {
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

fn plant_unreachable_object(fixture: &Fixture, tag: &str) -> String {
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

#[derive(Clone, Copy, Debug)]
struct CleanupHoldPastBound {
    bound: Duration,
    waited: Duration,
    observations: u32,
}

impl std::fmt::Display for CleanupHoldPastBound {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "the run's cleanup.lock was still held after the full {:?} bound, every one of {} \
             observations over {:?} finding it held",
            self.bound, self.observations, self.waited
        )
    }
}

const RELEASE_BOUND: Duration = Duration::from_secs(20);

fn wait_for_cleanup_hold_release_within(
    public: &Path,
    bound: Duration,
) -> Result<(), CleanupHoldPastBound> {
    wait_for_cleanup_hold_release_observing(public, bound, &mut |_| {})
}

fn wait_for_cleanup_hold_release_observing(
    public: &Path,
    bound: Duration,
    on_held: &mut dyn FnMut(u32),
) -> Result<(), CleanupHoldPastBound> {
    let started = std::time::Instant::now();
    let mut observations = 0_u32;
    loop {
        observations += 1;
        if !rundir::observe_cleanup_hold(public, &mut crate::rundir::NoHooks) {
            return Ok(());
        }
        on_held(observations);
        let waited = started.elapsed();
        if waited >= bound {
            return Err(CleanupHoldPastBound {
                bound,
                waited,
                observations,
            });
        }
        crate::workspace_manager::fixture::rest_within(
            Duration::from_millis(50),
            bound.saturating_sub(started.elapsed()),
        );
    }
}

fn wait_for_cleanup_hold_release(public: &Path) -> bool {
    wait_for_cleanup_hold_release_within(public, RELEASE_BOUND).is_ok()
}

fn await_previous_incarnations_release(fixture: &Fixture) -> Option<CleanupHoldPastBound> {
    let attempts = fixture.resume_attempts.get();
    fixture.resume_attempts.set(attempts + 1);
    if attempts == 0 {
        return None;
    }
    let past_bound = wait_for_cleanup_hold_release_observing(
        &fixture.public(),
        fixture.release_bound.get(),
        &mut |observation| fixture.holder_observed(observation),
    )
    .err();
    fixture.hold_past_bound.set(past_bound);
    past_bound
}

fn refusal_after_an_expired_wait(
    error: UpstrokeError,
    past_bound: Option<CleanupHoldPastBound>,
) -> UpstrokeError {
    match (error, past_bound) {
        (UpstrokeError::Refused { message }, Some(held))
            if message.contains("holds the run's cleanup lease") =>
        {
            UpstrokeError::Refused {
                message: format!(
                    "{message} -- after the fixture had waited for the previous incarnation's \
                     release: {held}"
                ),
            }
        }
        (error, _) => error,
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

fn staging(sequence: u32) -> crate::workspace_manager::Slot {
    crate::engine::topology::integrate::staging_slot(crate::topology::events::SequenceId(sequence))
}

fn resume_holding_manager(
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

// ===========================================================================
// Helpers for retained pinned tests
// ===========================================================================

/// A lineage member's prepared candidate: it widens its lineage by the region
/// its diff touched and takes no lease of its own.
fn lineage_candidate_prepared(
    fixture: &Fixture,
    key: TaskKey,
    root: TaskKey,
    commit: &CommitSha,
    tree: &CommitSha,
    names: &crate::engine::topology::candidate::CandidateNames,
    paths: &[&str],
) -> TopologyEventBody {
    let first = paths.first().expect("a candidate touches a path");
    let TopologyEventBody::CandidatePrepared { mut data } =
        candidate_prepared_for(fixture, key, commit, tree, names, first)
    else {
        panic!("candidate_prepared_for builds a candidate_prepared")
    };
    let region = PathSet::Prefixes {
        paths: paths
            .iter()
            .map(|path| GitPath((*path).to_owned()))
            .collect(),
    };
    data.actual_paths = region.clone();
    data.lease_effect = crate::topology::events::CandidateLeaseEffect::WidensLineage {
        root,
        paths: region,
    };
    TopologyEventBody::CandidatePrepared { data }
}

/// A commit on `parent` editing several files: `commit_on` for more than one.
fn commit_editing(
    fixture: &Fixture,
    parent: &str,
    files: &[(&str, &str)],
    message: &str,
) -> CommitSha {
    use crate::workspace_manager::fixture::{git, write_file};
    let repo = &fixture.repo_root;
    for (file, content) in files {
        write_file(&repo.join(file), content.as_bytes());
        git(repo, &["add", "--", file]);
    }
    let tree = git(repo, &["write-tree"]);
    let commit = git(repo, &["commit-tree", &tree, "-p", parent, "-m", message]);
    for (file, _) in files {
        git(repo, &["rm", "-q", "-f", "--", file]);
    }
    CommitSha(commit)
}

thread_local! {
    static ABANDONED_AT: std::cell::RefCell<Option<PathBuf>> =
        const { std::cell::RefCell::new(None) };
}

fn abandon_the_build(owner: &mut OwnerRecord) {
    ABANDONED_AT.set(Some(PathBuf::from(&owner.public_dir)));
    panic!("the build is abandoned half-way");
}

fn remove_packed_refs_lock_residue(git_dir: &Path) -> Option<PathBuf> {
    let packed = git_dir.join("packed-refs.lock");
    packed.exists().then(|| {
        crate::workspace_manager::fixture::remove_file(&packed);
        packed
    })
}

fn child_outran_the_kill(status: &std::process::ExitStatus) -> bool {
    status.success()
}

// ===========================================================================
// Retained tests cited by findings/ records (and kill_inside_closure_recovers)
// ===========================================================================

#[test]
fn kill_inside_closure_recovers() {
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

#[test]
fn a_checkouts_deletion_is_made_durable_before_its_intent_is_removed() {
    use crate::topology::effects::{LockSite, SnapshotSite};
    for (outcome, alpha) in [
        (RunOutcome::Complete, AlphaEnd::Published),
        (RunOutcome::Halted, AlphaEnd::Queued),
    ] {
        let planted = plant_finished_run_with(
            &format!("scrub-durable-{}", outcome_short(&outcome)),
            outcome.clone(),
            alpha,
            FinishedResidue {
                snapshot: true,
                staging: true,
                prepared_pin: true,
            },
        );
        let fixture = &planted.fixture;
        let plain = |path: &Path| -> PathBuf {
            let shown = path.to_string_lossy();
            PathBuf::from(shown.strip_prefix(r"\\?\").unwrap_or(&shown))
        };
        let canonical = |path: &Path| {
            plain(&std::fs::canonicalize(path).expect("the checkout exists before the resume"))
        };
        let parent_of =
            |checkout: &Path| canonical(checkout.parent().expect("a slot has a parent directory"));
        let slots = [
            (
                "beta's task worktree",
                EffectSiteId::Worktree(WorktreeSite::Remove),
                EffectSiteId::Worktree(WorktreeSite::RemoveIntent),
                parent_of(&planted.beta_worktree),
                canonical(&planted.beta_worktree),
            ),
            (
                "the snapshot",
                EffectSiteId::Snapshot(SnapshotSite::Remove),
                EffectSiteId::Snapshot(SnapshotSite::RemoveIntent),
                parent_of(planted.snapshot.as_deref().expect("planted")),
                canonical(planted.snapshot.as_deref().expect("planted")),
            ),
            (
                "the staging worktree",
                EffectSiteId::Worktree(WorktreeSite::RemoveStaging),
                EffectSiteId::Worktree(WorktreeSite::RemoveStagingIntent),
                parent_of(planted.staging.as_deref().expect("planted")),
                canonical(planted.staging.as_deref().expect("planted")),
            ),
        ];
        let runtime = runtime_holding_the_record();
        let certifies = AlwaysCertifies;
        let given = Given::healthy(fixture, &runtime, &certifies);
        let harness = harness();
        let mut hooks = BarrierHooks::armed(
            &harness,
            (EffectSiteId::Lock(LockSite::Release), HookPhase::After),
            Injection::Proceed,
        );
        let (result, _) = resume_with(fixture, &mut hooks, &given);
        let text = message(&result.expect_err("the resume finalizes then refuses"));
        assert!(text.contains("already finished as"), "{outcome:?}: {text}");
        let timeline = hooks.timeline();
        let records = hooks.ledger_records();
        let position = |site: EffectSiteId, phase: HookPhase| {
            timeline
                .iter()
                .position(|seen| seen.site == site && seen.phase == phase)
                .unwrap_or_else(|| {
                    panic!("{outcome:?}: `{site}`/{phase} was not reached: {timeline:?}")
                })
        };
        for (label, remove, remove_intent, parent, checkout) in &slots {
            let before = position(*remove, HookPhase::Before);
            let after = position(*remove, HookPhase::After);
            let intent = position(*remove_intent, HookPhase::Before);
            assert!(
                before < after && after < intent,
                "{outcome:?}/{label}: the removal's two phases precede the intent's removal: \
                 {timeline:?}"
            );
            let synced_at = |index: usize| {
                timeline[index]
                    .synced_dirs
                    .iter()
                    .any(|dir| plain(dir) == *parent)
            };
            assert!(
                !synced_at(before),
                "{outcome:?}/{label}: the checkout's directory was not yet synced when its \
                 removal began: {:?}",
                timeline[before].synced_dirs
            );
            assert!(
                synced_at(after),
                "{outcome:?}/{label}: the checkout's directory ({}) was synced inside the \
                 removal's site, before its after phase — the deletion durable before the funnel \
                 returned: {:?}",
                parent.display(),
                timeline[after].synced_dirs
            );
            assert!(
                synced_at(intent),
                "{outcome:?}/{label}: and therefore before the intent that names the checkout \
                 was removed"
            );
            let barrier = records
                .iter()
                .find(|record| {
                    record.step == crate::util::DurableStep::SyncedDirectory
                        && plain(&record.path) == *parent
                        && record
                            .entry
                            .as_ref()
                            .is_some_and(|entry| plain(&entry.path) == *checkout)
                })
                .unwrap_or_else(|| {
                    panic!(
                        "{outcome:?}/{label}: the checkout's directory was synced with the \
                         checkout itself observed in the statement before the barrier: {records:?}"
                    )
                });
            assert_eq!(
                barrier.entry.as_ref().map(|entry| entry.present),
                Some(false),
                "{outcome:?}/{label}: at the instant of the barrier the checkout was already \
                 gone — the sync followed the deletion, not the other way round"
            );
        }
        assert_finalized(&planted, &outcome, "after the resume");
    }
}

#[test]
fn a_failed_checkout_barrier_is_retried_before_its_intent_is_removed() {
    for outcome in [RunOutcome::Complete, RunOutcome::Halted] {
        let planted = plant_finished_run(
            &format!("checkout-barrier-retry-{}", outcome_short(&outcome)),
            outcome.clone(),
        );
        let fixture = &planted.fixture;
        let runtime = runtime_holding_the_record();
        let certifies = AlwaysCertifies;
        let given = Given::healthy(fixture, &runtime, &certifies);
        let parent = planted
            .beta_worktree
            .parent()
            .expect("a checkout has a parent directory")
            .to_path_buf();
        let fault = crate::util::fail_barriers_at(&parent);
        for attempt in 1..=2 {
            let (result, _) = resume(fixture, &harness(), &given);
            let error =
                message(&result.expect_err(
                    "the checkout's directory barrier refuses, and the resume ends there",
                ));
            assert!(
                error.contains("injected barrier fault"),
                "{outcome:?}, attempt {attempt}: the resume ends at the barrier's own diagnostic, \
                 the checkout's deletion unproven — absence is not proof: {error}"
            );
            assert!(
                !planted.beta_worktree.exists(),
                "{outcome:?}, attempt {attempt}: the checkout is gone, its deletion unproven"
            );
            assert!(
                fixture
                    .manager()
                    .intents()
                    .expect("intents")
                    .contains(&planted.beta_slot),
                "{outcome:?}, attempt {attempt}: the intent that names the checkout stands until \
                 the barrier holds"
            );
            assert!(
                wait_for_cleanup_hold_release(&fixture.public()),
                "{outcome:?}, attempt {attempt}: the run's cleanup lease is still held"
            );
        }
        drop(fault);
        let (result, _) = resume(fixture, &harness(), &given);
        let text = message(&result.expect_err("with the barrier holding, finalize then refuse"));
        assert!(
            text.contains("already finished as") && text.contains("finalized"),
            "{outcome:?}: {text}"
        );
        assert_finalized(
            &planted,
            &outcome,
            &format!("{outcome:?}: after the barrier holds"),
        );
    }
}

#[test]
fn an_absent_checkout_retries_its_parent_barrier() {
    let planted = plant_finished_run("absent-checkout-barrier", RunOutcome::Complete);
    let manager = planted.fixture.manager();
    let parent = planted
        .beta_worktree
        .parent()
        .expect("a checkout has a parent directory")
        .to_path_buf();
    let fault = crate::util::fail_barriers_at(&parent);
    let mut hooks = crate::workspace_manager::NoHooks;
    let first = message(
        &manager
            .remove_worktree_proving(
                &mut hooks,
                &planted.beta_slot,
                crate::workspace_manager::WriterProof::NoWriterAlive,
            )
            .expect_err("the first removal deletes the checkout and its barrier refuses"),
    );
    assert!(first.contains("injected barrier fault"), "{first}");
    assert!(
        !planted.beta_worktree.exists(),
        "the checkout is gone, its deletion unproven"
    );
    let second = message(
        &manager
            .remove_worktree_proving(
                &mut hooks,
                &planted.beta_slot,
                crate::workspace_manager::WriterProof::NoWriterAlive,
            )
            .expect_err(
                "the retry meets an absent checkout and takes the barrier again: absence is not \
                 proof that the first attempt finished",
            ),
    );
    assert!(second.contains("injected barrier fault"), "{second}");
    assert!(
        manager
            .intents()
            .expect("intents")
            .contains(&planted.beta_slot),
        "the intent stands: nothing has removed it"
    );
    drop(fault);
    manager
        .remove_worktree_proving(
            &mut hooks,
            &planted.beta_slot,
            crate::workspace_manager::WriterProof::NoWriterAlive,
        )
        .expect("with the barrier holding, the absent checkout's removal converges");
}

#[test]
fn a_failed_execution_root_barrier_is_retried_before_the_intent_is_removed() {
    for outcome in [RunOutcome::Complete, RunOutcome::Halted] {
        let planted = plant_finished_run(
            &format!("root-barrier-retry-{}", outcome_short(&outcome)),
            outcome.clone(),
        );
        let fixture = &planted.fixture;
        let runtime = runtime_holding_the_record();
        let certifies = AlwaysCertifies;
        let given = Given::healthy(fixture, &runtime, &certifies);
        let tasks = planted
            .beta_worktree
            .parent()
            .expect("a checkout has a parent directory")
            .to_path_buf();
        let root = fixture.manager().execution_root().to_path_buf();
        {
            let fault = crate::util::fail_barriers_at(&tasks);
            let (result, _) = resume(fixture, &harness(), &given);
            let error = message(
                &result.expect_err("the first resume removes the checkout and its barrier refuses"),
            );
            assert!(
                error.contains("injected barrier fault"),
                "{outcome:?}: {error}"
            );
            assert!(
                wait_for_cleanup_hold_release(&fixture.public()),
                "{outcome:?}: the run's cleanup lease is still held"
            );
            drop(fault);
        }
        assert!(
            !planted.beta_worktree.exists(),
            "{outcome:?}: the checkout is gone, its deletion unproven"
        );
        crate::workspace_manager::fixture::remove_dir(&tasks);
        let fault = crate::util::fail_barriers_at(&root);
        for attempt in 1..=2 {
            let (result, _) = resume(fixture, &harness(), &given);
            let error = message(
                &result
                    .expect_err("the execution root's barrier refuses, and the resume ends there"),
            );
            assert!(
                fixture
                    .manager()
                    .intents()
                    .expect("intents")
                    .contains(&planted.beta_slot),
                "{outcome:?}, attempt {attempt}: the intent that names the checkout stands until \
                 the root's barrier holds — a barrier whose error was discarded would have let the \
                 intent go: {error}"
            );
            assert!(
                error.contains("injected barrier fault"),
                "{outcome:?}, attempt {attempt}: the resume ends at the barrier's own diagnostic: \
                 {error}"
            );
            assert!(
                !tasks.exists() && !planted.beta_worktree.exists(),
                "{outcome:?}, attempt {attempt}: the slot directory and the checkout are absent \
                 throughout"
            );
            assert!(
                wait_for_cleanup_hold_release(&fixture.public()),
                "{outcome:?}, attempt {attempt}: the run's cleanup lease is still held"
            );
        }
        drop(fault);
        let (result, _) = resume(fixture, &harness(), &given);
        let text = message(&result.expect_err("with the barrier holding, finalize then refuse"));
        assert!(
            text.contains("already finished as") && text.contains("finalized"),
            "{outcome:?}: {text}"
        );
        assert_finalized(
            &planted,
            &outcome,
            &format!("{outcome:?}: after the root's barrier holds"),
        );
    }
}

#[test]
fn a_kill_before_the_proposals_pin_leaves_a_picked_staging_worktree_the_next_resume_reclaims_and_the_candidate_integrates()
 {
    use crate::engine::topology::scaffold::KILL_CHILD_BOUND;
    use crate::workspace_manager::fixture::{died_by_abort, git, run_kill_child_within};

    let tag = "kill-before-prepared-pin";
    let fixture = Fixture::build(
        tag,
        Damage {
            two_tasks: true,
            ..Damage::default()
        },
    );
    let (_planted, head) = plant_stale_queued_candidate(&fixture);
    let planted = durable_kinds(&fixture).len();
    let Some(status) = run_kill_child_within(
        STAGING_PATH_KILL_CHILD,
        &[
            ("UPSTROKE_TEST_KILL_ROOT", fixture.root.as_os_str()),
            (
                "UPSTROKE_TEST_KILL_COORDINATE",
                std::ffi::OsStr::new("before-prepared-pin"),
            ),
        ],
        KILL_CHILD_BOUND,
    ) else {
        panic!(
            "{tag}: the kill child armed before the proposal's pin did not end within \
             {KILL_CHILD_BOUND:?}, and was killed and reaped"
        );
    };
    assert!(
        died_by_abort(&status),
        "{tag}: the child did not die by the kill before the proposal's pin: {status:?}"
    );
    assert_eq!(
        kinds_after(&fixture, planted),
        vec!["run_resumed"],
        "{tag}: the staging path records nothing before its pin"
    );
    let manager = fixture.manager();
    let slot =
        crate::engine::topology::integrate::staging_slot(crate::topology::events::SequenceId(1));
    let staging = manager.slot_path(&slot);
    assert!(
        staging.is_dir() && manager.intents().expect("intents").contains(&slot),
        "{tag}: R10: the staging worktree and its intent stand"
    );
    let proposal = git(&staging, &["rev-parse", "HEAD"]);
    assert_eq!(
        git(&fixture.repo_root, &["rev-parse", &format!("{proposal}^")]),
        head.0,
        "{tag}: the pick completed: the staging worktree's head is the proposal on the moved head"
    );
    assert_eq!(
        ref_target(
            &fixture,
            crate::engine::topology::integrate::prepared_pin_ref(
                RUN_ID,
                crate::topology::events::SequenceId(1)
            )
            .as_str()
        ),
        None,
        "{tag}: and no prepared pin names it"
    );
    assert!(
        !rundir::is_running(&fixture.public()),
        "{tag}: the run lock went with the dead process"
    );

    let (_, handle) = resume_with_real_refs(&fixture, &harness())
        .expect("the resume reclaims the picked staging worktree rather than refusing");
    assert_staging_residue_reclaimed(&fixture, &staging, &handle);
    drop(handle);
    assert!(
        crate::workspace_manager::unreachable_objects(&fixture.repo_root)
            .expect("fsck")
            .contains(&proposal),
        "{tag}: the unpinned proposal commit is left to Git"
    );

    let driven = drive(&fixture, &DriveSeams::default(), 1);
    assert_the_candidate_integrates_under_the_next_sequence_on_the_moved_head(
        &fixture, &driven, &head, tag,
    );
}

/// Two lineages at runtime, overlapping on one path: the younger lineage's
/// repair has already queued its candidate when the older lineage's repair has
/// not started. The loop dispatches the older repair first (the younger
/// candidate is queued but ineligible behind the older lineage it overlaps),
/// publishes the older lineage, and only then the younger — lineage order,
/// not queue position.
#[test]
fn two_lineages_publish_in_lineage_order_and_the_younger_candidate_waits_behind_the_older() {
    use crate::workspace_manager::fixture::git;

    let fixture = Fixture::two_tasks("two-lineages");
    let alpha = plant_queued_candidate(&fixture);
    let beta = plant_queued_beta(&fixture);
    let base = fixture.base_sha.clone();

    let reject =
        |candidate: &crate::topology::events::CandidateRef, sequence: u32, contended: &[&str]| {
            let events = TopologyFold::parse_log(&fixture.log_bytes()).expect("parses");
            let fold = TopologyFold::replay(fixture.inputs(), &events).expect("replays");
            let paths = PathSet::Prefixes {
                paths: contended
                    .iter()
                    .map(|path| GitPath((*path).to_owned()))
                    .collect(),
            };
            let rejection = crate::engine::topology::repair::merge_rejected(
                &fold,
                &FixedIds,
                candidate,
                base.clone(),
                crate::topology::events::SequenceId(sequence),
                crate::topology::events::RejectionDisposition::Conflict {
                    paths: paths.clone(),
                },
                paths,
            )
            .expect("the conflict registers a repair");
            assert!(
                matches!(
                    rejection.repair.admission,
                    crate::topology::events::SpawnAdmission::Runnable
                ),
                "sequence {sequence}: the first repair of a lineage is runnable"
            );
            append_events(
                &fixture,
                &[TopologyEventBody::MergeRejected {
                    data: Box::new(rejection.clone()),
                }],
            );
            rejection
        };
    // Both conflicts contend `shared.txt`, so the two lineage regions overlap
    // and the younger lineage's candidate, which touches it, queues behind the
    // older lineage.
    let rejection_a = reject(&alpha.candidate, 0, &["candidate.txt", "shared.txt"]);
    let repair_a = rejection_a.repair.key;
    let rejection_b = reject(&beta, 1, &["other.txt", "shared.txt"]);
    let repair_b = rejection_b.repair.key;
    assert!(
        repair_a < repair_b,
        "the older lineage's repair registered first"
    );

    // The younger lineage's repair already ran to a candidate.
    let repaired_b = commit_editing(
        &fixture,
        base.as_str(),
        &[
            ("other.txt", "another task, repaired\n"),
            ("shared.txt", "the younger lineage's resolution\n"),
        ],
        "upstroke: task 3 attempt 1",
    );
    let tree_b = CommitSha(git(
        &fixture.repo_root,
        &["rev-parse", &format!("{repaired_b}^{{tree}}")],
    ));
    let names_b = crate::engine::topology::candidate::CandidateNames::of(RUN_ID, repair_b, GEN);
    for refname in [&names_b.prepared_ref, &names_b.candidate_ref] {
        git(
            &fixture.repo_root,
            &["update-ref", refname.as_str(), repaired_b.as_str()],
        );
    }
    let candidate_b = crate::topology::events::CandidateRef {
        key: repair_b,
        generation: GEN,
        commit_sha: repaired_b.clone(),
        candidate_ref: names_b.candidate_ref.clone(),
    };
    append_events(
        &fixture,
        &[
            repair_dispatched_in(&rejection_b, repair_b, GEN, BETA),
            repair_attempt_started(repair_b, 1),
            lineage_candidate_prepared(
                &fixture,
                repair_b,
                BETA,
                &repaired_b,
                &tree_b,
                &names_b,
                &["other.txt", "shared.txt"],
            ),
            TopologyEventBody::TaskCandidateCreated {
                data: crate::topology::events::TaskCandidateCreated {
                    candidate: candidate_b,
                },
            },
        ],
    );
    let before = replayed(&fixture);
    assert!(
        before
            .queue()
            .expect("started")
            .get(repair_b, GEN)
            .is_some(),
        "the younger lineage's candidate is queued"
    );
    assert!(
        before.eligible_integration_candidate().is_none(),
        "and ineligible: it overlaps the older lineage's region, and that lineage has no \
         candidate yet"
    );

    let driven = drive(&fixture, &DriveSeams::default(), 3);
    assert!(
        matches!(
            driven.progress.first(),
            Some(Ok(Progress::Settled {
                key,
                accepted: true,
                ..
            })) if *key == repair_a
        ),
        "step 1 dispatches the older lineage's repair rather than integrating the younger's \
         queued candidate: {:?}",
        driven.progress
    );
    assert!(
        matches!(
            driven.progress.get(1),
            Some(Ok(Progress::Integrated {
                key,
                sequence: crate::topology::events::SequenceId(2),
                ..
            })) if *key == repair_a
        ),
        "step 2 publishes the older lineage: {:?}",
        driven.progress
    );
    assert!(
        matches!(
            driven.progress.get(2),
            Some(Ok(Progress::Integrated {
                key,
                sequence: crate::topology::events::SequenceId(3),
                ..
            })) if *key == repair_b
        ),
        "step 3 publishes the younger, re-verified onto the head the older left: {:?}",
        driven.progress
    );
    let merged: Vec<(
        u32,
        Vec<TaskKey>,
        crate::topology::events::MergeLeaseRelease,
    )> = driven
        .log
        .iter()
        .filter_map(|event| match &event.body {
            TopologyEventBody::TaskMerged { data } => Some((
                data.sequence.0,
                data.satisfies.clone(),
                data.lease_release.clone(),
            )),
            _ => None,
        })
        .collect();
    assert_eq!(
        merged,
        vec![
            (
                2,
                vec![ALPHA, repair_a],
                crate::topology::events::MergeLeaseRelease::Lineage { root: ALPHA },
            ),
            (
                3,
                vec![BETA, repair_b],
                crate::topology::events::MergeLeaseRelease::Lineage { root: BETA },
            ),
        ],
        "each publication satisfies its lineage's closure and releases its lineage lease, \
         in lineage order"
    );
    let fold = replayed(&fixture);
    for key in [ALPHA, BETA, repair_a, repair_b] {
        assert_eq!(fold.task_state(key), Some(TaskState::Merged), "task {key}");
    }
    assert!(!fold.leases().expect("started").any_candidate_or_lineage());
    assert!(fold.queue().expect("started").is_empty());
    assert!(driven.invocations_balance);
    assert_eq!(driven.entitlements_held, 0);
}

#[test]
fn unsynced_merge_prepared_two_crash_barrier_before_cas_then_power_loss_keeps_log_and_ref_agreeing()
{
    let fixture = Fixture::healthy("two-crash");
    the_runs_first_resume_by_an_incarnation_that_then_dies(&fixture, "two-crash");
    let planted = plant_queued_candidate(&fixture);
    prune_the_planted_candidate_pins(&fixture, &[ALPHA], "two-crash");
    let first = crash_with_unsynced_merge_prepared(&fixture, &planted);
    let prefix_with_prepared = u64::try_from(fixture.log_bytes().len()).expect("a small log");
    drop(first);
    assert_the_creation_prefix_is_complete(&fixture, "two-crash");

    let report_path = fixture.root.join("two-crash-report");
    let status = crate::workspace_manager::fixture::run_kill_child(
        "engine::topology::recover::tests::two_crash_kill_child",
        &[
            ("UPSTROKE_TEST_KILL_REPO", fixture.repo_root.as_os_str()),
            ("UPSTROKE_TEST_KILL_GITDIR", fixture.git_dir.as_os_str()),
            ("UPSTROKE_TEST_KILL_REPORT", report_path.as_os_str()),
        ],
    );
    assert!(
        crate::workspace_manager::fixture::died_by_abort(&status),
        "the child must have died at the task_merged write, and it ended {status:?}; it \
         reported: {}",
        std::fs::read_to_string(&report_path).unwrap_or_default()
    );

    let reported = std::fs::read_to_string(&report_path).expect("the child reported");
    assert_eq!(
        reported.lines().collect::<Vec<_>>(),
        vec![format!("synced {prefix_with_prepared}").as_str(), "cas"],
        "the barrier's sync covered the merge_prepared line and preceded the swap, and the \
         resumed incarnation repaired nothing of the creation's prefix on the way to it"
    );
    assert_eq!(
        ref_target(&fixture, fixture.started.integration_ref.as_str()).as_deref(),
        Some(planted.commit.as_str()),
        "the swap moved the ref to the proposal"
    );
    let killed = fixture.log_bytes();
    assert!(
        u64::try_from(killed.len()).expect("a small log") > prefix_with_prepared
            && killed.ends_with(b"\n")
            && String::from_utf8_lossy(&killed).contains("task_merged"),
        "the complete task_merged line reached the file before the kill"
    );

    lose_unsynced_writes(&fixture, prefix_with_prepared);
    let surviving = String::from_utf8_lossy(&fixture.log_bytes()).into_owned();
    assert!(
        surviving.contains("merge_prepared") && !surviving.contains("task_merged"),
        "the log still contains merge_prepared and lost task_merged"
    );
    assert_eq!(
        ref_target(&fixture, fixture.started.integration_ref.as_str()).as_deref(),
        Some(planted.commit.as_str()),
        "the ref is at proposed_sha: the log and the ref agree on an authorized, completed swap"
    );

    let third = harness();
    let (_, handle) = resume_with_real_refs(&fixture, &third)
        .expect("the ref already at the proposal is recorded, not swapped again");
    assert_no_repair_of_the_creation_prefix(&third, "two-crash");
    assert_eq!(merged_sequences(&fixture), vec![0]);
    assert_eq!(cas_integration_entries(&third), 0);
    assert!(handle.fold.transaction().is_none());
    assert_eq!(handle.fold.task_state(ALPHA), Some(TaskState::Merged));
    drop(handle);

    let events = TopologyFold::parse_log(&fixture.log_bytes()).expect("parses");
    let once = TopologyFold::replay(fixture.inputs(), &events).expect("replays");
    let twice = TopologyFold::replay(fixture.inputs(), &events).expect("replays again");
    assert_eq!(once.state(), twice.state(), "replay twice equal");
}

#[cfg(unix)]
#[test]
fn a_host_integration_reaper_holds_the_runs_cleanup_lease() {
    struct LeaseObserver {
        public: PathBuf,
        holds: Arc<Mutex<Vec<bool>>>,
    }

    impl crate::agent::proc::SpawnHooks for LeaseObserver {
        fn point(&mut self, point: SubEffectPoint) -> Injection {
            if point == SubEffectPoint::ReaperStarted {
                self.holds
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push(rundir::observe_cleanup_hold(&self.public, &mut NoHooks));
            }
            Injection::Proceed
        }
    }

    let fixture = Fixture::build(
        "host-reaper-lease",
        Damage {
            two_tasks: true,
            host_runner: true,
            host_gate: Some("exit 1"),
            ..Damage::default()
        },
    );
    plant_stale_verification(&fixture);
    let holds = Arc::new(Mutex::new(Vec::new()));
    let runner = crate::runner::host::HostRunner::new().with_hooks(Box::new(LeaseObserver {
        public: fixture.public(),
        holds: Arc::clone(&holds),
    }));
    let driven = drive_with(
        &fixture,
        &DriveSeams::default(),
        1,
        &runner,
        &mut HarnessTopologyHooks::new(harness()),
    );
    assert!(
        matches!(driven.progress.first(), Some(Ok(Progress::Rejected { .. }))),
        "the re-verification ran its gate through the production host runner and the gate's \
         exit 1 rejected it: {:?}",
        driven.progress
    );
    let observed = holds.lock().unwrap_or_else(PoisonError::into_inner).clone();
    assert!(
        !observed.is_empty(),
        "no reaper was started for the gate, so nothing was observed"
    );
    assert!(
        observed.iter().all(|held| *held),
        "at ReaperStarted the gate's reaper held no lease on this run's cleanup.lock (R28), so a \
         resume after the coordinator's death would take the exclusive side while the reaper \
         still reclaims the group: {observed:?}"
    );
    if let Err(held) = wait_for_cleanup_hold_release_within(&fixture.public(), RELEASE_BOUND) {
        panic!("the hold outlived the reaper that took it: {held}");
    }
}

#[test]
fn a_resume_over_a_torn_open_generation_recreates_its_worktree() {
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

#[test]
fn the_retaining_incarnation_retries_in_place() {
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

#[test]
fn a_fixture_never_builds_on_a_root_a_crashed_process_under_this_pid_left() {
    let tag = format!("recycled-{}", crate::ulid::ulid());
    let predecessor = Predecessor {
        root: the_root_the_pid_keyed_helper_gave_a_first_fixture(&tag),
    };
    let left = predecessor.root.join("a-crashed-fixtures-bytes");
    crate::workspace_manager::fixture::write_file(&left, b"a predecessor's fixture");

    let fixture = Fixture::healthy(&tag);

    assert_ne!(
        fixture.root, predecessor.root,
        "the fixture was built on the root a crashed process under this pid left"
    );
    assert!(
        !fixture.root.join("a-crashed-fixtures-bytes").exists(),
        "a fresh fixture holds a predecessor's bytes"
    );
    drop(fixture);
    assert_eq!(
        crate::util::read_file_bounded(&left).expect("the predecessor's bytes survive the fixture"),
        b"a predecessor's fixture",
        "the fixture's teardown removed a root it never owned"
    );
}

#[test]
fn a_build_that_panics_half_way_leaves_no_tree_behind() {
    let outcome = std::panic::catch_unwind(|| {
        Fixture::build(
            "abandoned-build",
            Damage {
                owner: Some(abandon_the_build),
                ..Damage::default()
            },
        )
    });
    assert!(outcome.is_err(), "the build has to actually panic");
    let public = ABANDONED_AT
        .take()
        .expect("the build reached the owner record before it was abandoned");
    let root = public
        .ancestors()
        .nth(4)
        .expect("the public directory is four levels below the fixture root");
    assert!(
        crate::rundir::scratch_tree::proves_absent(root),
        "the half-built fixture survived the panic: {}",
        root.display()
    );
}

#[test]
fn repeated_container_launch_outages_before_start_consume_defers_through_the_production_runner() {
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
#[test]
fn the_cost_of_a_parked_verification_still_refuses_the_next_integration_after_a_restart() {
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

#[test]
fn sampled_cherry_pick_child_kills_every_residue_classified_and_recovered() {
    use crate::workspace_manager::fixture::{KillBudget, KillableGitChild, died_by_kill, time_git};

    const SAMPLING_N: u32 = 8;
    /// One bounded retry: when the first `SAMPLING_N` all completed before
    /// their kill, the ladder has been re-aimed inside what they took, and
    /// `SAMPLING_N` more are sampled on it before the refusal below fires.
    const MAX_SPAWNS: u32 = 2 * SAMPLING_N;
    /// A warm-up the budget discards, then the three it takes the median of.
    const PROBE_PICKS: usize = 4;
    let site = EffectSiteId::Object(ObjectSite::ProposalCherryPick);

    let two_tasks = || Damage {
        two_tasks: true,
        ..Damage::default()
    };
    let mut budget = {
        let probe = Fixture::build("sample-probe", two_tasks());
        let (planted, head) = plant_stale_queued_candidate(&probe);
        let staging = plant_staging_worktree(&probe, 1, head.as_str());
        let argv = vec!["cherry-pick".to_owned(), planted.commit.0.clone()];
        let mut picks = Vec::with_capacity(PROBE_PICKS);
        for _ in 0..PROBE_PICKS {
            picks.push(time_git(&staging, &argv));
            crate::workspace_manager::fixture::git(
                &staging,
                &["reset", "-q", "--hard", head.as_str()],
            );
        }
        KillBudget::probed(&picks)
    };

    let mut observed = Vec::new();
    let mut refusals = Vec::new();
    let mut timeline = Vec::new();
    let mut killed_while_running = 0_u32;
    // Kills that found the pick's own state — its index lock, its sequencer
    // state, an object written and not yet published (`Internal`): a kill
    // after the pick's first write and before its publish, inside a pick
    // under way, which is what a sample is advertised as evidence of. A
    // kill that found nothing written (`None`) interrupted a child that had
    // not begun, and one that found the commit published (`After`) a pick
    // that had finished; both are kills, and the ultra reviews of
    // `2d3fa9d1` and `8441c5fe` each passed this test on seven of the
    // first kind alone.
    let mut killed_while_writing = 0_u32;
    let mut spawns = 0_u32;
    let mut planned = SAMPLING_N;
    while spawns < planned {
        let run = spawns;
        spawns += 1;
        let fixture = Fixture::build(&format!("sample-{run}"), two_tasks());
        let (planted, head) = plant_stale_queued_candidate(&fixture);
        let staging = plant_staging_worktree(&fixture, 1, head.as_str());

        let aim = budget.aim(run % SAMPLING_N, SAMPLING_N);
        let mut child = KillableGitChild::spawn(
            &staging,
            &["cherry-pick".to_owned(), planted.commit.0.clone()],
        );
        let ran = child.run_until(aim);
        let running_at_kill = ran.is_none();
        let status = child.wait();
        let died_by_kill = died_by_kill(&status);
        assert!(
            died_by_kill || status.success(),
            "run {run}: the child ended {status:?}, which is neither the kill's signature nor \
             a completed pick; the sample says nothing about a kill"
        );
        if died_by_kill {
            killed_while_running += 1;
        } else {
            assert!(
                !running_at_kill || child_outran_the_kill(&status),
                "run {run}: the child was running when the kill fired and yet exited \
                 {status:?}"
            );
            // A completed pick measured the pick, and what is fed back is the
            // clock at which the parent established its exit: `ran`, the poll
            // that found it gone, or, when the kill attempt did not stop it —
            // it exited between the poll that found it running and the system
            // call, or the attempt failed and sent nothing — the clock once
            // `wait` had returned its status. The kill's own clock is neither
            // (the ultra reviews of `2d3fa9d1` and `8441c5fe`, finding 1 of
            // each).
            if let Some(clock) = ran.or(child.reaped()) {
                budget.completed(clock);
            }
        }
        let fired = child
            .fired()
            .map_or_else(|| "never".to_owned(), |fired| format!("{fired:?}"));
        let reaped = child
            .reaped()
            .map_or_else(|| "never".to_owned(), |reaped| format!("{reaped:?}"));
        timeline.push(format!(
            "run {run}: aimed at {aim:?}, {}",
            match (ran, child.kill_error()) {
                (Some(ran), _) => format!("completed in {ran:?}"),
                (None, _) if died_by_kill => format!("killed, the kill returned at {fired}"),
                (None, None) => {
                    format!("outran the kill, which returned at {fired}; exited by {reaped}")
                }
                (None, Some(error)) => format!(
                    "outlived the kill, which failed at {fired} ({error}); exited by {reaped}"
                ),
            }
        ));
        let _ = remove_packed_refs_lock_residue(&fixture.git_dir);

        let target = crate::workspace_manager::ResidueTarget::new(&fixture.repo_root)
            .at(&staging)
            .from_base(head.as_str());
        match crate::workspace_manager::classify_object_residue(site, &target) {
            Ok(class) => {
                if died_by_kill && class == crate::topology::effects::ObjectResidue::Internal {
                    killed_while_writing += 1;
                }
                observed.push((class, status));
            }
            Err(error) => refusals.push(format!("run {run}: {error}")),
        }

        let (_, handle) = resume_with_real_refs(&fixture, &harness())
            .unwrap_or_else(|error| panic!("run {run}: the resume did not converge: {error}"));
        assert_staging_residue_reclaimed(&fixture, &staging, &handle);
        drop(handle);
        let driven = drive(&fixture, &DriveSeams::default(), 1);
        assert!(
            matches!(
                driven.progress.first(),
                Some(Ok(Progress::Integrated {
                    key: ALPHA,
                    sequence: crate::topology::events::SequenceId(1),
                    ..
                }))
            ),
            "run {run}: the candidate integrates after the reclaim under sequence 1: {:?}",
            driven.progress
        );

        // The first batch is in. When no kill in it landed inside a writing
        // pick — every child completed before its kill, or every kill found
        // a child that had not begun or one that had finished — the ladder
        // has by then been re-aimed inside every pick that completed, and a
        // whole second batch is sampled on it, as the T-ATTEMPT sibling's is
        // — not a second batch cut short at its first kill, which made one
        // earliest-rung kill the evidence of eight.
        if spawns == SAMPLING_N && killed_while_writing == 0 {
            planned = MAX_SPAWNS;
        }
    }

    assert!(
        refusals.is_empty(),
        "the classifier refused {} of {spawns} samples: {refusals:?}",
        refusals.len()
    );
    assert_eq!(
        observed.len(),
        spawns as usize,
        "every sample was classified into one of the site's classes and recovered"
    );
    assert!(
        killed_while_running >= 1,
        "no sample died by the kill: the ladder is aimed at fractions of the probe's median pick \
         and re-aimed inside every pick that completed before its kill, and when the first \
         {SAMPLING_N} samples all completed, {SAMPLING_N} more were sampled on the re-aimed \
         ladder, so a kill that reaches a running child cannot leave it exit 0, and a run in \
         which every child exited cleanly is a run in which nothing was killed — the evidence of \
         {spawns} samples was of completed picks, not of kills: {observed:?}; the probe measured \
         {:?}, and the ladder followed {} completion(s): {timeline:?}",
        budget.probe(),
        budget.completions()
    );
    assert!(
        killed_while_writing >= 1,
        "none of the {killed_while_running} kills in {spawns} spawns landed while the pick was \
         writing — each found a child that had not begun (`None`, nothing written) or one \
         that had published its commit (`After`) — so the sample interrupted no pick under \
         way: {observed:?}; the probe measured {:?}, and the ladder followed {} \
         completion(s): {timeline:?}",
        budget.probe(),
        budget.completions()
    );
}

#[cfg(unix)]
#[test]
fn a_lease_copy_a_sibling_fork_inherited_is_waited_out_before_the_next_incarnation_resumes() {
    use crate::workspace_manager::fixture::ParkedFork;

    let fixture = Fixture::two_tasks("inherited-lease-copy");
    plant_stale_verification(&fixture);
    let first = drive(&fixture, &DriveSeams::default(), 1);
    first
        .progress
        .first()
        .expect("one step")
        .as_ref()
        .expect("the previous incarnation re-verified and published");
    assert_eq!(
        fixture.resume_attempts.get(),
        1,
        "the previous incarnation was this process's first resume of the run"
    );

    let parked = ParkedFork::holding_the_lease_of(&fixture.public());
    let holder = parked.pid();
    assert!(parked.is_alive(), "the parked fork {holder} is alive");
    assert!(
        rundir::observe_cleanup_hold(&fixture.public(), &mut NoHooks),
        "and its inherited copy alone holds the run's cleanup lease, this process having closed \
         its own"
    );
    fixture.release_once_held.replace(Some(parked));
    let resumed = resume_as(
        &fixture,
        "resumer-after-the-fork",
        &runtime_holding_the_record(),
        &mut HarnessTopologyHooks::new(harness()),
    );
    let Some((released_at, status)) = fixture.holder_released.get() else {
        panic!(
            "the later resume's wait observed the copy held and, from inside that observation, \
             released the fork {holder}: without the wait there is no observation and no release"
        );
    };
    assert_eq!(
        released_at, 1,
        "the wait's first observation read the copy held, so the release came after it and the \
         resume after the release"
    );
    assert!(
        status.success(),
        "the released fork exited cleanly: {status:?}"
    );
    let (_, handle) =
        resumed.expect("the next incarnation resumes once the parked fork's copy is released");
    assert!(
        fixture.hold_past_bound.get().is_none(),
        "the wait ended inside its bound: {:?}",
        fixture.hold_past_bound.get()
    );
    drop(handle);
}

#[cfg(unix)]
#[test]
fn a_lease_holder_that_outlives_the_bound_still_refuses_the_next_incarnation() {
    use crate::workspace_manager::fixture::ParkedFork;

    let fixture = Fixture::two_tasks("lease-holder-past-bound");
    plant_stale_verification(&fixture);
    fixture.release_bound.set(Duration::from_millis(500));
    let first = drive(&fixture, &DriveSeams::default(), 1);
    first
        .progress
        .first()
        .expect("one step")
        .as_ref()
        .expect("the previous incarnation re-verified and published");
    let before = fixture.log_bytes();

    // Two parked copies of the lease: the holder that outlives the bound, and
    // a sibling -- a second fork in its own window -- whose copy outlasts the
    // holder's release, which is the condition the observation after that
    // release is bounded for.
    let parked = ParkedFork::holding_the_lease_of(&fixture.public());
    let sibling = ParkedFork::holding_the_lease_of(&fixture.public());
    let holder = parked.pid();
    let sibling_pid = sibling.pid();
    assert!(
        rundir::observe_cleanup_hold(&fixture.public(), &mut NoHooks),
        "the parked forks' copies hold the run's cleanup lease"
    );
    let started = std::time::Instant::now();
    let error = resume_as(
        &fixture,
        "resumer-past-the-bound",
        &runtime_holding_the_record(),
        &mut HarnessTopologyHooks::new(harness()),
    )
    .expect_err("a holder still alive after the bound is refused by the resume itself");
    let refused_after = started.elapsed();
    let text = message(&error);
    assert!(
        text.contains("still has a process of its own alive") && text.contains(RUN_ID),
        "the production refusal, naming the run: {text}"
    );
    assert!(
        text.contains("still held after the full 500ms bound"),
        "and the fixture's note that it waited the bound out first: {text}"
    );
    let held = fixture
        .hold_past_bound
        .get()
        .expect("the wait recorded that it ran out");
    assert!(
        held.waited >= held.bound,
        "the wait ran its whole bound: {held}"
    );
    assert!(
        refused_after >= Duration::from_millis(500),
        "the bound was waited out before the resume was made: {refused_after:?}"
    );
    assert!(
        parked.is_alive() && rundir::observe_cleanup_hold(&fixture.public(), &mut NoHooks),
        "the holder {holder} outlived the probe that refused: alive and holding after it"
    );
    assert_eq!(
        fixture.log_bytes(),
        before,
        "nothing was appended: resumable"
    );

    let status = parked.release();
    assert!(
        status.success(),
        "the released fork exited cleanly: {status:?}"
    );
    // The lease is still held, by the sibling's copy: observed within the
    // bound with the sibling's release in the observation's hands, so that
    // held, released, free is an order the observation acknowledged, and a
    // single observation right after the holder's release -- which reads the
    // sibling's copy -- is never made.
    let mut sibling = Some(sibling);
    let mut released = None;
    let observed = wait_for_cleanup_hold_release_observing(
        &fixture.public(),
        RELEASE_BOUND,
        &mut |observation| {
            if let Some(sibling) = sibling.take() {
                released = Some((observation, sibling.release()));
            }
        },
    );
    let (released_at, sibling_status) = released.expect(
        "the observation after the holder's release read the sibling's copy held, and only then \
         released the sibling",
    );
    assert_eq!(
        released_at, 1,
        "the sibling {sibling_pid} held its copy until the first observation had read it"
    );
    assert!(
        sibling_status.success(),
        "the released sibling exited cleanly: {sibling_status:?}"
    );
    if let Err(held) = observed {
        panic!("released with the forks' exits: {held}");
    }
    let (_, handle) = resume_as(
        &fixture,
        "resumer-after-the-holder",
        &runtime_holding_the_record(),
        &mut HarnessTopologyHooks::new(harness()),
    )
    .expect("with the holder gone the next incarnation resumes");
    drop(handle);
}

#[cfg(target_os = "linux")]
#[test]
fn a_later_resume_through_resume_with_whose_every_rest_is_refused_reaches_production_at_its_bound()
{
    assert_a_later_resume_whose_every_rest_is_refused_reaches_production("resume_with");
}

#[test]
fn a_call_census_needle_is_not_satisfied_by_a_longer_name_ending_in_it() {
    assert_eq!(
        crate::effects::census_domain::production_calls(
            "            .refuse_unexpected_refs(&namespace, &expected)?;\n",
            "expected_refs",
            crate::effects::census_domain::Call::Free
        ),
        0,
        "a longer identifier ending in the entry's name satisfied its census entry"
    );
    assert_eq!(
        crate::effects::census_domain::production_calls(
            "        let expected = crate::engine::topology::candidate::expected_refs(&r, f);\n",
            "expected_refs",
            crate::effects::census_domain::Call::Free
        ),
        1,
        "a genuine call through a path was rejected: `:` is not an identifier byte"
    );
    assert_eq!(
        crate::effects::census_domain::production_calls(
            "    let e = expected_refs(&run_id, fold);\n",
            "expected_refs",
            crate::effects::census_domain::Call::Free
        ),
        1,
        "a genuine bare call was rejected"
    );
    assert_eq!(
        crate::effects::census_domain::production_calls(
            "pub fn expected_refs(run_id: &str, fold: &TopologyFold) -> Vec<String> {\n",
            "expected_refs",
            crate::effects::census_domain::Call::Free
        ),
        0,
        "a definition is not a call: a function that calls only itself is what this census exists \
         to catch"
    );

    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let source =
        std::fs::read_to_string(manifest.join("src/workspace_manager.rs")).expect("a source file");
    let moved = std::fs::read_to_string(manifest.join("src/workspace_manager/tests.rs"))
        .expect("a source file");
    let code = crate::effects::production_code(&source);
    let whole = source.matches("expected_refs(").count() + moved.matches("expected_refs(").count();
    let region = code.matches("expected_refs(").count();
    assert!(
        whole >= 4 && region >= 1,
        "`workspace_manager` no longer carries the substring this test is about ({whole} in \
         the module, {region} in the production region), so the zero below proves nothing"
    );
    assert_eq!(
        crate::effects::census_domain::production_calls(
            &code,
            "expected_refs",
            crate::effects::census_domain::Call::Free
        ),
        0,
        "the production region of `workspace_manager.rs` has {region} occurrence(s) of \
         `expected_refs(` and every one of them belongs to `refuse_unexpected_refs`; counting \
         them is how a census entry gets proved by a function that is not the one it names"
    );
}
