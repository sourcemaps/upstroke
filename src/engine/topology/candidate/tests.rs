use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::*;
use crate::agent::ProcessOutput;
use crate::events::log::{EventLog, TopologyLine, site_for};
use crate::events::{BindingSummary, ChainSummary};
use crate::events::{GateSummary, ReviewPassOutcome, ReviewRecord};
use crate::gates::ShellKind;
use crate::ir::{Effort, Plan, PlanSource, ResolvedEffortPolicy, Task, TaskId, TaskKind, Tier};
use crate::review::{PassBinding, ReviewPlan};
use crate::runner::container::view::fixtures as git_fixtures;
use crate::runner::invocation::AttemptRole;
use crate::runner::{CommandSpec, InvocationId, Runner, gate_request, host::HostRunner};
use crate::topology::effects::{
    EventSite, HookHarness, HookPhase, Injection, InjectionMode, SnapshotSite, SubEffectPoint,
    WorktreeSite,
};
use crate::topology::events::{
    AttemptNumber, IncarnationId, LeaseGrant, RungBinding, TaskDispatched, TopologyEvent,
};
use crate::topology::events::{AttemptStarted4, RunStarted4, TopologyLimits};
use crate::topology::fold::{FrozenInputs, TopologyFold};
use crate::topology::paths::{GitPath, PathGrammar, PathPolicy, PathPolicyVersion};
use crate::topology::registry::TaskRegistry;
use crate::topology::schema::TOPOLOGY_SCHEMA;
use crate::util::DurabilityLedger;
use crate::workspace_manager::{
    EffectHooks, HarnessEffects, ObjectId, SnapshotInput, SnapshotName, unreachable_objects,
};

const RUN_ID: &str = "01KZCAND00000000000000000G";
const INCARNATION: &str = "01KZCANDINC0000000000000AG";
const ALPHA: TaskKey = TaskKey(0);
const GENERATION: GenerationId = GenerationId(0);
const FIXED_TS: &str = "2026-08-23T11:22:33Z";
const NORMALIZED_DIGEST: &str =
    "sha256:7777777777777777777777777777777777777777777777777777777777777777";

const ENV_BASE: &str = "UPSTROKE_TEST_CAND_BASE";
const ENV_PRIVATE: &str = "UPSTROKE_TEST_CAND_PRIVATE";
const ENV_SITE: &str = "UPSTROKE_TEST_CAND_SITE";

fn make_dir(path: &Path) {
    crate::rundir::create_public_dir(path, &mut crate::rundir::NoHooks)
        .expect("the scratch directory");
}

struct Fixture {
    /// The guard over the root [`Fixture::new`] acquired, kept for the
    /// fixture's whole life so the tree is reclaimed when it drops -- on a
    /// panicking assertion as much as on a normal return. `None` when the
    /// caller supplied a root it guards itself ([`Fixture::at`]).
    _tree: Option<crate::rundir::scratch_tree::ScratchTree>,
    root: PathBuf,
    base: PathBuf,
    private: PathBuf,
    manager: WorkspaceManager,
    base_sha: CommitSha,
    task: Slot,
    tree_sha: CommitSha,
}

impl Fixture {
    fn at(root: PathBuf) -> Self {
        let base = root.join("repo");
        let private = root.join("private");
        make_dir(&private);
        let (head, _previous) = git_fixtures::repository(&base);
        // The run's public directory, where every ref write's Git child holds
        // the run's cleanup lease (`rundir::hold_cleanup_lease_for_child`);
        // a coordinator would have created it before its first ref write.
        make_dir(&crate::rundir::public_dir(&base, RUN_ID));

        let manager = WorkspaceManager::derive(&base, &private, RUN_ID, INCARNATION)
            .expect("derive the manager");
        manager
            .create_execution_root(&mut crate::workspace_manager::NoHooks)
            .expect("create the execution root");

        let task = Slot::Task {
            key: "alpha".to_owned(),
            generation: GENERATION.0,
        };
        manager
            .write_intent(&mut crate::workspace_manager::NoHooks, &task)
            .expect("the task intent");
        let worktree = manager
            .add_worktree(&mut crate::workspace_manager::NoHooks, &task, &head)
            .expect("the task worktree");

        let blob = git_fixtures::git_ok(
            &worktree,
            &["hash-object", "-w", "--stdin", "--path", "worker.txt"],
        );
        git_fixtures::git_ok(
            &worktree,
            &[
                "update-index",
                "--add",
                "--cacheinfo",
                &format!("100644,{blob},worker.txt"),
            ],
        );
        let tree = manager
            .candidate_write_tree(&mut crate::workspace_manager::NoHooks, &task)
            .expect("write-tree");

        Self {
            // `at` is handed a root the caller guards; `new` puts its own
            // guard in immediately after this returns.
            _tree: None,
            root,
            base,
            private,
            manager,
            base_sha: CommitSha(head),
            task,
            tree_sha: CommitSha(tree),
        }
    }

    fn new(tag: &str) -> Self {
        let tree = git_fixtures::scratch(&format!("cand-{tag}"));
        let mut fixture = Self::at(tree.path().to_path_buf());
        fixture._tree = Some(tree);
        fixture
    }

    fn judged(&self) -> JudgedTree {
        JudgedTree {
            key: ALPHA,
            generation: GENERATION,
            attempt: Box::new(attempt_record()),
            base_sha: self.base_sha.clone(),
            tree_sha: self.tree_sha.clone(),
            message: "alpha: the judged tree".to_owned(),
            actual_paths: region(),
            lease_effect: CandidateLeaseEffect::ReplacesPredicted { paths: region() },
        }
    }

    fn divergent_tree_commit(&self, hooks: &mut Hooks) -> (CommitSha, CommitSha) {
        let worktree = self.manager.slot_path(&self.task);
        let blob = git_fixtures::git_ok(
            &worktree,
            &["hash-object", "-w", "--stdin", "--path", "smuggled.txt"],
        );
        let blob = blob.trim().to_owned();
        git_fixtures::git_ok(
            &worktree,
            &[
                "update-index",
                "--add",
                "--cacheinfo",
                &format!("100644,{blob},smuggled.txt"),
            ],
        );
        let tree = self
            .manager
            .candidate_write_tree(&mut crate::workspace_manager::NoHooks, &self.task)
            .expect("write-tree");
        assert_ne!(
            tree, self.tree_sha.0,
            "the fixture wrote the same tree twice, so this commit is not divergent"
        );
        let judged = JudgedTree {
            message: "alpha: a tree nobody judged".to_owned(),
            tree_sha: CommitSha(tree.clone()),
            ..self.judged()
        };
        let commit = write_candidate_commit(&self.manager, hooks, RUN_ID, judged)
            .expect("commit-tree")
            .commit_sha()
            .clone();
        (commit, CommitSha(tree))
    }

    fn sibling_commit(&self, hooks: &mut Hooks) -> CommitSha {
        let judged = JudgedTree {
            message: "alpha: a sibling of the judged tree".to_owned(),
            ..self.judged()
        };
        write_candidate_commit(&self.manager, hooks, RUN_ID, judged)
            .expect("commit-tree")
            .commit_sha()
            .clone()
    }

    fn unreachable(&self) -> Vec<String> {
        unreachable_objects(&self.base).expect("fsck")
    }

    fn is_unreachable(&self, object: &str) -> bool {
        self.unreachable().iter().any(|id| id == object)
    }

    fn unreachable_commits(&self) -> Vec<String> {
        self.unreachable()
            .into_iter()
            .filter(|id| {
                git_fixtures::git_ok(&self.base, &["cat-file", "-t", id]).trim() == "commit"
            })
            .collect()
    }

    fn object_present(&self, object: &str) -> bool {
        git_fixtures::git(
            &self.base,
            &["cat-file", "-e", &format!("{object}^{{commit}}")],
        )
        .code
            == Some(0)
    }

    fn run_refs(&self) -> Vec<(String, String)> {
        self.manager
            .refs_under(&run_namespace(RUN_ID))
            .expect("for-each-ref")
    }

    fn journal(&self, hooks: &Hooks) -> Journal {
        Journal::open(&self.private, self.base_sha.clone(), hooks)
    }

    fn task_admin_dir(&self) -> PathBuf {
        self.manager.common_git_dir().join("worktrees").join(
            self.manager
                .slot_path(&self.task)
                .file_name()
                .expect("an instance path has a final component"),
        )
    }
}

struct Journal {
    log: EventLog,
    fold: TopologyFold,
    path: PathBuf,
    hooks: TracedEvents,
}

impl Journal {
    fn open(private: &Path, base_sha: CommitSha, hooks: &Hooks) -> Self {
        let path = private.join("events.jsonl");
        let mut warnings = Vec::new();
        let log = EventLog::open(EventSite::OpenLog, &path, &mut warnings)
            .expect("open the schema-4 log");
        assert!(warnings.is_empty(), "a fresh log warns about nothing");
        let mut journal = Self {
            log,
            fold: TopologyFold::new(inputs()),
            path,
            hooks: hooks.events.clone(),
        };
        journal
            .emit(TopologyEventBody::RunStarted {
                data: Box::new(run_started(base_sha.clone())),
            })
            .expect("run_started");
        journal
            .emit(TopologyEventBody::TaskDispatched {
                data: TaskDispatched {
                    key: ALPHA,
                    generation: GENERATION,
                    base_sha,
                    worktree_path: "tasks/kalpha-g0".to_owned(),
                    lease: LeaseGrant::Predicted { paths: region() },
                    source_candidate: None,
                },
            })
            .expect("task_dispatched");
        let binding = journal.binding();
        journal
            .emit(TopologyEventBody::AttemptStarted {
                data: AttemptStarted4 {
                    key: ALPHA,
                    generation: GENERATION,
                    attempt: AttemptNumber(1),
                    rung: 0,
                    binding,
                    pool: None,
                    resume_session: None,
                    materialization_observed: None,
                },
            })
            .expect("attempt_started");
        journal
    }

    fn resume(private: &Path, hooks: &Hooks) -> Self {
        let path = private.join("events.jsonl");
        let bytes = std::fs::read(&path).expect("the log the dead run left");
        let events = TopologyFold::parse_log(&bytes).expect("the log parses");
        let fold = TopologyFold::replay(inputs(), &events).expect("the log replays");
        let mut warnings = Vec::new();
        let log = EventLog::open(EventSite::OpenLog, &path, &mut warnings)
            .expect("reopen the schema-4 log");
        Self {
            log,
            fold,
            path,
            hooks: hooks.events.clone(),
        }
    }

    fn binding(&self) -> RungBinding {
        let registry = self.fold.registry().expect("the run has started");
        let entry = registry.get(ALPHA).expect("alpha is registered");
        let frozen = &entry.ladder.rungs[0];
        RungBinding::from_frozen(frozen, entry.ladder.effort.implementation_for(frozen.tier))
    }

    fn count(&self, kind: &str) -> usize {
        let bytes = std::fs::read(&self.path).expect("the log");
        TopologyFold::parse_log(&bytes)
            .expect("the log parses")
            .iter()
            .filter(|event| event.body.kind() == kind)
            .count()
    }

    fn generation_class(&self) -> Option<GenerationClass> {
        self.fold
            .task(ALPHA)
            .and_then(|task| task.generations.first())
            .map(|generation| generation.class.clone())
    }

    fn replay_twice_equal(&self) {
        let bytes = std::fs::read(&self.path).expect("the log");
        let events = TopologyFold::parse_log(&bytes).expect("the log parses");
        let first = TopologyFold::replay(inputs(), &events).expect("the log replays");
        let second = TopologyFold::replay(inputs(), &events).expect("the log replays again");
        assert_eq!(first.state(), second.state(), "two replays disagree");
        assert_eq!(
            self.fold.state(),
            first.state(),
            "the live fold and a replay of its own log disagree"
        );
    }
}

impl CandidateJournal for Journal {
    fn emit(&mut self, body: TopologyEventBody) -> Result<(), UpstrokeError> {
        let event = TopologyEvent {
            ts: FIXED_TS.to_owned(),
            body,
        };
        let (line, checked) = TopologyLine::round_trip(&event)?;
        let delta =
            self.fold
                .plan_transition(&checked)
                .map_err(|error| UpstrokeError::Refused {
                    message: error.to_string(),
                })?;
        self.log
            .append_topology_hooked(site_for(&checked.body), &line, &mut self.hooks)?;
        self.fold.apply_delta(delta);
        Ok(())
    }

    fn fold(&self) -> &TopologyFold {
        &self.fold
    }
}

#[derive(Debug, Clone)]
struct ArmedEffects {
    inner: HarnessEffects,
    armed: Vec<(EffectSiteId, HookPhase, Injection)>,
    trace: Trace,
}

impl EffectHooks for ArmedEffects {
    fn phase(&mut self, site: EffectSiteId, phase: HookPhase) -> Injection {
        let answered = self.inner.phase(site, phase);
        self.trace.push(site, phase);
        self.armed
            .iter()
            .find(|(armed, at, _)| *armed == site && *at == phase)
            .map_or(answered, |(_, _, injection)| *injection)
    }

    fn durability_ledger(&self) -> DurabilityLedger {
        self.inner.durability_ledger()
    }

    fn refusal_cause(&self) -> Option<String> {
        self.inner.refusal_cause()
    }
}

#[derive(Debug, Clone, Default)]
struct Trace(Arc<Mutex<Vec<String>>>);

impl Trace {
    fn push(&self, site: EffectSiteId, phase: HookPhase) {
        if phase != HookPhase::Before {
            return;
        }
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(site.to_string());
    }

    fn reset(&self) {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clear();
    }

    fn order(&self, of_interest: &[EffectSiteId]) -> Vec<String> {
        let wanted: Vec<String> = of_interest.iter().map(ToString::to_string).collect();
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .filter(|seen| wanted.contains(seen))
            .cloned()
            .collect()
    }
}

#[derive(Debug, Clone)]
struct TracedEvents {
    inner: crate::events::log::HarnessEventHooks,
    trace: Trace,
}

impl crate::events::log::EventHooks for TracedEvents {
    fn phase(&mut self, site: EventSite, phase: HookPhase) {
        self.inner.phase(site, phase);
        self.trace.push(EffectSiteId::Event(site), phase);
    }
}

struct Hooks {
    effects: ArmedEffects,
    events: TracedEvents,
    rest: crate::engine::topology::seams::HarnessTopologyHooks,
    harness: Arc<Mutex<HookHarness>>,
    trace: Trace,
}

impl Hooks {
    fn new() -> Self {
        let harness = Arc::new(Mutex::new(HookHarness::new()));
        let trace = Trace::default();
        Self {
            effects: ArmedEffects {
                inner: HarnessEffects::new(Arc::clone(&harness)),
                armed: Vec::new(),
                trace: trace.clone(),
            },
            events: TracedEvents {
                inner: crate::events::log::HarnessEventHooks::new(Arc::clone(&harness)),
                trace: trace.clone(),
            },
            rest: crate::engine::topology::seams::HarnessTopologyHooks::new(Arc::clone(&harness)),
            harness,
            trace,
        }
    }

    fn arm_phase(&mut self, site: EffectSiteId, phase: HookPhase, injection: Injection) {
        self.effects.armed.push((site, phase, injection));
    }

    fn arm_point(&mut self, site: EffectSiteId, point: SubEffectPoint, mode: InjectionMode) {
        self.harness
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .arm(site, point, mode)
            .expect("the site exposes that point in that mode");
    }

    fn observed(&self, site: EffectSiteId, phase: HookPhase) -> bool {
        self.harness
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .observed(site, phase)
    }
}

impl TopologyHooks for Hooks {
    fn effects(&mut self) -> &mut dyn EffectHooks {
        &mut self.effects
    }

    fn rundir(&mut self) -> &mut dyn crate::rundir::RunDirHooks {
        self.rest.rundir()
    }

    fn events(&mut self) -> &mut dyn crate::events::log::EventHooks {
        &mut self.events
    }

    fn container(&mut self) -> &mut dyn crate::runner::container::ContainerHooks {
        self.rest.container()
    }

    fn spawn(&mut self) -> &mut dyn crate::agent::proc::SpawnHooks {
        self.rest.spawn()
    }
}

fn region() -> PathSet {
    PathSet::Prefixes {
        paths: vec![GitPath::from("worker.txt")],
    }
}

fn plan() -> Plan {
    Plan {
        source: PlanSource {
            adapter: "markdown".to_owned(),
            hash: "candidate-frozen-hash".to_owned(),
        },
        tasks: vec![Task {
            id: TaskId::from("alpha"),
            kind: TaskKind::Refactor,
            title: "  alpha — Ünicode title  ".to_owned(),
            body: "alpha body".to_owned(),
            depends_on: Vec::new(),
            acceptance: vec!["alpha holds".to_owned()],
            path_hints: vec!["worker.txt".to_owned()],
            suggested_tier: Some(Tier::Mid),
            min_tier: None,
            artifacts_in: Vec::new(),
            artifacts_out: Vec::new(),
        }],
        artifacts: Vec::new(),
    }
}

fn inputs() -> FrozenInputs {
    FrozenInputs {
        plan: plan(),
        normalized_plan_digest: NORMALIZED_DIGEST.to_owned(),
    }
}

fn chain() -> ChainSummary {
    ChainSummary {
        task: "alpha".to_owned(),
        attempts_per: 1,
        bindings: Some(vec![BindingSummary {
            tier: Tier::Mid,
            agent: "alpha-agent".to_owned(),
            model: "alpha-model".to_owned(),
            pinned: false,
        }]),
        tiers: vec![Tier::Mid],
    }
}

fn run_started(base_sha: CommitSha) -> RunStarted4 {
    let started = RunStarted4 {
        schema: TOPOLOGY_SCHEMA,
        upstroke_version: "0.2.0-candidate".to_owned(),
        run_id: RUN_ID.to_owned(),
        incarnation: IncarnationId(INCARNATION.to_owned()),
        runner: crate::runner::policy::host_policy(),
        probed_agents: vec!["alpha-agent".to_owned()],
        shell: ShellKind::Bash,
        branch: format!("upstroke/run-{RUN_ID}"),
        integration_ref: GitRef(format!("refs/heads/upstroke/run-{RUN_ID}")),
        base_sha,
        execution_root: "/var/lib/upstroke/candidate roots".to_owned(),
        private_dir: "/var/lib/upstroke/candidate private".to_owned(),
        plan_path: "docs/Candidate Plan.md".to_owned(),
        config_path: None,
        plan_hash: "candidate-frozen-hash".to_owned(),
        normalized_plan_digest: NORMALIZED_DIGEST.to_owned(),
        registry_digest: String::new(),
        path_policy: PathPolicy {
            version: PathPolicyVersion::V2,
            case_fold: true,
            grammar: PathGrammar::Globset,
        },
        limits: TopologyLimits {
            max_parallel: 3,
            max_defers: 2,
            max_merge_repairs: 1,
        },
        gates: vec!["fmt".to_owned()],
        gates_from_config: false,
        gate_cmds: vec![GateSummary {
            name: "fmt".to_owned(),
            cmd: "cargo fmt --check".to_owned(),
            timeout: Duration::from_secs(451),
            shell: ShellKind::Bash,
        }],
        interaction_mode: "never".to_owned(),
        chains: vec![chain()],
        effort_policy: ResolvedEffortPolicy {
            small: Effort::Low,
            mid: Effort::High,
            frontier: Effort::Max,
            review: Effort::Medium,
        },
        reviews: ReviewPlan {
            enabled: Some(true),
            alternative_available: Some(false),
            pass_timeout_secs: Some(97),
            primary: Some(PassBinding::new("alpha-agent", "alpha-model")),
            alternative: None,
            second_opinion: vec![None],
        },
    };
    let digest = TaskRegistry::originals_with_agents(
        &plan(),
        &started.registry_record(),
        &started.probed_agents,
    )
    .expect("the fixture derives a registry")
    .digest();
    RunStarted4 {
        registry_digest: digest,
        ..started
    }
}

#[test]
#[ignore = "spawned as a subprocess by the T-CAND-OBJ kill tests"]
fn candidate_kill_child() {
    let base = PathBuf::from(crate::util::test_ambient::env_var(ENV_BASE).expect("the base"));
    let private =
        PathBuf::from(crate::util::test_ambient::env_var(ENV_PRIVATE).expect("the private root"));
    let which = crate::util::test_ambient::env_var(ENV_SITE).expect("the site");

    let manager = WorkspaceManager::derive(&base, &private, RUN_ID, INCARNATION)
        .expect("the child derives the same manager");
    let task = Slot::Task {
        key: "alpha".to_owned(),
        generation: GENERATION.0,
    };
    let tree = manager
        .candidate_write_tree(&mut crate::workspace_manager::NoHooks, &task)
        .expect("the tree the parent staged");
    let head = git_fixtures::git_ok(&base, &["rev-parse", "HEAD"]);
    let judged = JudgedTree {
        key: ALPHA,
        generation: GENERATION,
        attempt: Box::new(attempt_record()),
        base_sha: CommitSha(head),
        tree_sha: CommitSha(tree),
        message: "alpha: the judged tree".to_owned(),
        actual_paths: region(),
        lease_effect: CandidateLeaseEffect::ReplacesPredicted { paths: region() },
    };

    let mut hooks = Hooks::new();
    let pin = EffectSiteId::Ref(RefSite::PinCandidatePrepared);
    match which.as_str() {
        "id-unread" => {
            hooks.arm_point(
                EffectSiteId::Object(ObjectSite::CandidateCommitTree),
                SubEffectPoint::IdUnread,
                InjectionMode::Kill,
            );
            let _ = write_candidate_commit(&manager, &mut hooks, RUN_ID, judged);
        }
        "before-pin" => {
            let unpinned =
                write_candidate_commit(&manager, &mut hooks, RUN_ID, judged).expect("commit-tree");
            hooks.arm_phase(pin, HookPhase::Before, Injection::Kill);
            let _ = pin_candidate(&manager, &mut hooks, unpinned);
        }
        "after-pin" => {
            let unpinned =
                write_candidate_commit(&manager, &mut hooks, RUN_ID, judged).expect("commit-tree");
            hooks.arm_phase(pin, HookPhase::After, Injection::Kill);
            let _ = pin_candidate(&manager, &mut hooks, unpinned);
        }
        "after-prepared" => {
            let mut journal = Journal::open(&private, judged.base_sha.clone(), &hooks);
            let unpinned =
                write_candidate_commit(&manager, &mut hooks, RUN_ID, judged).expect("commit-tree");
            let pinned = pin_candidate(&manager, &mut hooks, unpinned).expect("pin");
            let promoting =
                append_candidate_prepared(&mut journal, pinned).expect("candidate_prepared");
            hooks.arm_phase(
                EffectSiteId::Ref(RefSite::CreateCandidates),
                HookPhase::Before,
                Injection::Kill,
            );
            let _ = complete_promotion(&manager, &mut hooks, &mut journal, &task, promoting);
        }
        other => panic!("unknown site `{other}`"),
    }
    unreachable!("the kill must have taken this process");
}

fn spawn_kill_child(fixture: &Fixture, which: &str) -> ProcessOutput {
    let exe = std::env::current_exe().expect("the test binary");
    let spec = CommandSpec::new(exe.to_string_lossy().into_owned())
        .arg("--exact")
        .arg("engine::topology::candidate::tests::candidate_kill_child")
        .arg("--ignored")
        .arg("--nocapture")
        .env(ENV_BASE, fixture.base.to_string_lossy().into_owned())
        .env(ENV_PRIVATE, fixture.private.to_string_lossy().into_owned())
        .env(ENV_SITE, which);
    let spec = match crate::util::test_ambient::env_var(crate::observations::OBSERVATIONS_ENV) {
        Ok(dir) => spec.env(crate::observations::OBSERVATIONS_ENV, dir),
        Err(_) => spec,
    };
    HostRunner::new()
        .run_blocking(&gate_request(
            spec,
            fixture.root.clone(),
            Duration::from_secs(120),
            InvocationId::attempt(ALPHA, GENERATION, AttemptNumber(1), AttemptRole::Gate(0), 0),
        ))
        .expect("the child runs through the process funnel")
}

fn assert_killed(output: &ProcessOutput, which: &str) {
    assert!(
        !output.stderr.contains("panicked at"),
        "`{which}`: the child panicked instead of being killed: {}",
        output.stderr
    );
    assert_ne!(
        output.code,
        Some(0),
        "`{which}`: the child must not have exited cleanly"
    );
}

fn commit_body(fixture: &Fixture, object: &str) -> String {
    git_fixtures::git_ok(&fixture.base, &["cat-file", "commit", object])
}

fn run_to_queued(fixture: &Fixture, hooks: &mut Hooks, journal: &mut Journal) -> CommitSha {
    hooks.trace.reset();
    let unpinned = write_candidate_commit(&fixture.manager, hooks, RUN_ID, fixture.judged())
        .expect("commit-tree");
    let commit = unpinned.commit_sha().clone();
    let pinned = pin_candidate(&fixture.manager, hooks, unpinned).expect("pin");
    promote(&fixture.manager, hooks, journal, &fixture.task, pinned).expect("promote");
    commit
}

fn attempt_record() -> AttemptRecord {
    AttemptRecord {
        attempt: 1,
        tier: "mid".to_owned(),
        model: "alpha-model".to_owned(),
        pool: None,
        resumed: false,
        duration: Duration::from_millis(1_234),
        cost_usd: Some(0.5),
        reviews: vec![ReviewRecord {
            pass: "review".to_owned(),
            agent: "claude-code".to_owned(),
            model: "claude-opus-5".to_owned(),
            adapter: Some("claude-code".to_owned()),
            preflight_cli_version: None,
            effort: None,
            pool: None,
            cost_usd: None,
            outcome: ReviewPassOutcome::Passed,
        }],
        session_id: None,
        usage: None,
        failure: None,
    }
}

#[cfg(test)]
mod kill_convergence;
#[cfg(test)]
mod promotion_and_residue;
#[cfg(test)]
mod ref_validation;
