use crate::runner::container::runtime::QuestionBound;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};

use super::*;
use crate::agent::proc::SpawnHooks;
use crate::events::log::{EventHooks, SyncRecord, WrittenShape};
use crate::events::{BindingSummary, ChainSummary};
use crate::ir::{
    ArtifactId, Effort, Plan, PlanSource, ResolvedEffortPolicy, Task, TaskId, TaskKind, Tier,
};
use crate::review::ReviewPlan;
use crate::rundir::{
    COMMIT_RECORD, EVENT_LOG, MARKER, MARKER_STAGED, NoHooks as NoRunDirHooks, OWNER_RECORD,
    OWNER_RECORD_STAGED, PLAN, RunDirHooks,
};
#[allow(unused_imports)]
use crate::rundir::{HuskDisposition, Reclaimable};
use crate::runner::container::ContainerHooks;
use crate::runner::container::runtime::{
    ContainerExecution, CreatedContainer, DiscoveredContainer, ImageInspection, Liveness,
    RuntimeError, RuntimeOp, StopMode,
};
use crate::topology::effects::{
    EffectSiteId, HookHarness, HookPhase, Injection, InjectionMode, LockSite, RunDirSite,
    SubEffectPoint,
};
use crate::topology::events::{CommitSha, GitRef, IncarnationId, RunnerPolicy, TopologyLimits};
use crate::topology::paths::{PathGrammar, PathPolicy, PathPolicyVersion};
use crate::topology::registry::TaskRegistry;
use crate::topology::schema::TOPOLOGY_SCHEMA;
use crate::util::DurabilityLedger;
use crate::workspace_manager::EffectHooks;

use super::super::seams::{IdSource, TimeSource};

const RUN_ID: &str = "01KZTPR7BCREATE00000000001";
const INCARNATION: &str = "01KZTINCB0CREATE0000000001";
const NORMALIZED_DIGEST: &str =
    "sha256:9999999999999999999999999999999999999999999999999999999999999999";
const BASE_SHA: &str = "1111111111111111111111111111111111111111";
const OTHER_SHA: &str = "2222222222222222222222222222222222222222";
const INTEGRATION_REF: &str = "refs/heads/upstroke/run-01KZTPR7BCREATE00000000001";
const AGENT: &str = "codex";
const SECOND_AGENT: &str = "claude-code";

#[derive(Debug, Clone)]
struct Fixed {
    run_id: String,
}

impl Default for Fixed {
    fn default() -> Self {
        Self {
            run_id: RUN_ID.to_owned(),
        }
    }
}

impl TimeSource for Fixed {
    fn now_rfc3339(&self) -> String {
        "2026-08-23T09:41:02Z".to_owned()
    }
}

impl IdSource for Fixed {
    fn question_id(&self) -> crate::ir::QuestionId {
        crate::ir::QuestionId("q-fixed".to_owned())
    }

    fn run_id(&self) -> String {
        self.run_id.clone()
    }

    fn incarnation(&self) -> IncarnationId {
        IncarnationId(INCARNATION.to_owned())
    }

    fn pid(&self) -> u32 {
        4242
    }
}

#[derive(Debug, Default)]
struct Armed {
    phases: Vec<(EffectSiteId, HookPhase, Injection)>,
    delayed: Vec<(EventSite, SubEffectPoint, InjectionMode, u32)>,
    torn: Option<EventSite>,
}

#[derive(Debug, Clone, Default)]
struct Faults(Arc<Mutex<Armed>>);

impl Faults {
    fn get(&self) -> std::sync::MutexGuard<'_, Armed> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn arm_phase(&self, site: EffectSiteId, phase: HookPhase, injection: Injection) -> &Self {
        self.get().phases.push((site, phase, injection));
        self
    }

    fn arm_point_after(
        &self,
        site: EventSite,
        point: SubEffectPoint,
        mode: InjectionMode,
        skip: u32,
    ) -> &Self {
        self.get().delayed.push((site, point, mode, skip));
        self
    }

    fn due(&self, site: EventSite, point: SubEffectPoint, mode: InjectionMode) -> bool {
        let mut armed = self.get();
        let Some(entry) = armed
            .delayed
            .iter_mut()
            .find(|(armed_site, at, in_mode, _)| {
                *armed_site == site && *at == point && *in_mode == mode
            })
        else {
            return false;
        };
        if entry.3 == 0 {
            return true;
        }
        entry.3 -= 1;
        false
    }

    fn disarm(&self) {
        self.get().phases.clear();
    }

    fn tear_the_first_line(&self, site: EventSite) -> &Self {
        self.get().torn = Some(site);
        self
    }

    fn phase(&self, site: EffectSiteId, phase: HookPhase) -> Injection {
        self.get()
            .phases
            .iter()
            .find(|(armed, at, _)| *armed == site && *at == phase)
            .map_or(Injection::Proceed, |(_, _, injection)| *injection)
    }
}

#[derive(Debug, Clone)]
struct ArmedRunDir {
    harness: Arc<Mutex<HookHarness>>,
    faults: Faults,
    ledger: DurabilityLedger,
}

impl RunDirHooks for ArmedRunDir {
    fn hook(&mut self, site: EffectSiteId, phase: HookPhase) -> Injection {
        self.harness
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .hook(site, phase);
        self.faults.phase(site, phase)
    }

    fn durability_ledger(&self) -> DurabilityLedger {
        self.ledger.clone()
    }
}

#[derive(Debug, Clone)]
struct ArmedEvents {
    harness: Arc<Mutex<HookHarness>>,
    faults: Faults,
    ledger: DurabilityLedger,
    synced: Arc<Mutex<Vec<SyncRecord>>>,
}

impl EventHooks for ArmedEvents {
    fn phase(&mut self, site: EventSite, phase: HookPhase) {
        self.harness
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .hook(EffectSiteId::Event(site), phase);
    }

    fn point(&mut self, site: EventSite, point: SubEffectPoint, mode: InjectionMode) -> Injection {
        let mut harness = self.harness.lock().unwrap_or_else(PoisonError::into_inner);
        if self.faults.due(site, point, mode) {
            harness
                .arm(EffectSiteId::Event(site), point, mode)
                .expect("the site exposes this point in this mode");
        }
        let injection = harness.hook(EffectSiteId::Event(site), HookPhase::Point { point, mode });
        drop(harness);
        crate::observations::Exported::new(Arc::clone(&self.harness)).carried(injection)
    }

    fn written_kill_shape(&mut self, site: EventSite) -> WrittenShape {
        if self.faults.get().torn == Some(site) {
            WrittenShape::Torn
        } else {
            WrittenShape::Complete
        }
    }

    fn durability_ledger(&self) -> DurabilityLedger {
        self.ledger.clone()
    }

    fn synced(&mut self, record: &SyncRecord) {
        self.synced
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(record.clone());
    }
}

#[derive(Debug, Clone)]
struct ArmedContainer {
    harness: Arc<Mutex<HookHarness>>,
    faults: Faults,
}

impl ContainerHooks for ArmedContainer {
    fn phase(&mut self, site: EffectSiteId, phase: HookPhase) -> Injection {
        self.harness
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .hook(site, phase);
        self.faults.phase(site, phase)
    }
}

struct TestHooks {
    rundir: ArmedRunDir,
    events: ArmedEvents,
    effects: crate::workspace_manager::HarnessEffects,
    container: ArmedContainer,
    spawn: crate::runner::HarnessHooks,
    harness: Arc<Mutex<HookHarness>>,
    faults: Faults,
}

impl TestHooks {
    fn new() -> Self {
        let harness = Arc::new(Mutex::new(HookHarness::new()));
        let faults = Faults::default();
        let ledger = DurabilityLedger::recording();
        Self {
            rundir: ArmedRunDir {
                harness: Arc::clone(&harness),
                faults: faults.clone(),
                ledger: ledger.clone(),
            },
            events: ArmedEvents {
                harness: Arc::clone(&harness),
                faults: faults.clone(),
                ledger,
                synced: Arc::new(Mutex::new(Vec::new())),
            },
            effects: crate::workspace_manager::HarnessEffects::new(Arc::clone(&harness)),
            container: ArmedContainer {
                harness: Arc::clone(&harness),
                faults: faults.clone(),
            },
            spawn: crate::runner::HarnessHooks::new(Arc::clone(&harness)),
            harness,
            faults,
        }
    }

    fn faults(&self) -> Faults {
        self.faults.clone()
    }

    fn container_double(&self) -> ArmedContainer {
        self.container.clone()
    }

    fn arm(&self, site: EventSite, point: SubEffectPoint, mode: InjectionMode) {
        self.harness
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .arm(EffectSiteId::Event(site), point, mode)
            .expect("the site exposes this point in this mode");
    }

    fn observed(&self, site: EffectSiteId, phase: HookPhase) -> bool {
        self.harness
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .observed(site, phase)
    }

    fn first_execution_order(&self, of_interest: &[EffectSiteId]) -> Vec<EffectSiteId> {
        let harness = self.harness.lock().unwrap_or_else(PoisonError::into_inner);
        let mut order: Vec<EffectSiteId> = Vec::new();
        for seen in harness.coverage() {
            if seen.phase == HookPhase::Before
                && of_interest.contains(&seen.site)
                && !order.contains(&seen.site)
            {
                order.push(seen.site);
            }
        }
        order
    }
}

impl TopologyHooks for TestHooks {
    fn effects(&mut self) -> &mut dyn EffectHooks {
        &mut self.effects
    }

    fn rundir(&mut self) -> &mut dyn RunDirHooks {
        &mut self.rundir
    }

    fn events(&mut self) -> &mut dyn EventHooks {
        &mut self.events
    }

    fn container(&mut self) -> &mut dyn ContainerHooks {
        &mut self.container
    }

    fn spawn(&mut self) -> &mut dyn SpawnHooks {
        &mut self.spawn
    }
}

#[derive(Debug)]
struct RecordingProbes {
    digest: String,
    calls: Mutex<Vec<String>>,
    refuse_shell: bool,
    refuse_agent: Option<String>,
    kill_shell: bool,
    kill_agent: bool,
}

impl RecordingProbes {
    fn new(digest: &str) -> Self {
        Self {
            digest: digest.to_owned(),
            calls: Mutex::new(Vec::new()),
            refuse_shell: false,
            refuse_agent: None,
            kill_shell: false,
            kill_agent: false,
        }
    }

    fn calls(&self) -> Vec<String> {
        self.calls
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

impl super::sealed::Sealed for RecordingProbes {}

impl Probes for RecordingProbes {
    fn policy_digest(&self) -> &str {
        &self.digest
    }

    fn shell(
        &self,
        invocation: InvocationId,
        through: &ShellProbe<'_>,
    ) -> Result<(), UpstrokeError> {
        self.calls
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(format!("shell {invocation}"));
        if self.kill_shell {
            std::process::abort();
        }
        if self.refuse_shell {
            return Err(UpstrokeError::Refused {
                message: "pre-flight: the recorded shell did not run `exit 0`".to_owned(),
            });
        }
        through
            .run_blocking(&probe_request_for(invocation, None))
            .map(|_output| ())
            .map_err(UpstrokeError::from)
    }

    fn agent(&self, agent: &str, through: &AgentProbe<'_>) -> Result<(), UpstrokeError> {
        self.calls
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(format!("agent {agent}"));
        if self.kill_agent {
            std::process::abort();
        }
        if self.refuse_agent.as_deref() == Some(agent) {
            return Err(UpstrokeError::Agent {
                message: format!("pre-flight: `{agent}` could not be probed"),
            });
        }
        through
            .run_blocking(&probe_request_for(
                PreflightIdentities::agent(agent, 0)?,
                Some(agent),
            ))
            .map(|_output| ())
            .map_err(UpstrokeError::from)
    }
}

#[derive(Debug, Default)]
struct FakeRefs {
    at: Mutex<Option<String>>,
    publishable: bool,
    created: Mutex<Vec<(String, String)>>,
    kill_on_create: bool,
}

impl FakeRefs {
    fn empty() -> Self {
        Self {
            at: Mutex::new(None),
            publishable: true,
            created: Mutex::new(Vec::new()),
            kill_on_create: false,
        }
    }

    fn at(sha: &str) -> Self {
        Self {
            at: Mutex::new(Some(sha.to_owned())),
            ..Self::empty()
        }
    }

    fn created(&self) -> Vec<(String, String)> {
        self.created
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

impl IntegrationRefs for FakeRefs {
    fn assert_publishable(&self, refname: &str) -> Result<(), UpstrokeError> {
        if self.publishable {
            Ok(())
        } else {
            Err(UpstrokeError::Refused {
                message: format!("`{refname}` is checked out in a worktree"),
            })
        }
    }

    fn direct_target(&self, _refname: &str) -> Result<Option<String>, UpstrokeError> {
        Ok(self
            .at
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone())
    }

    fn create_zero_old(
        &self,
        _hooks: &mut dyn EffectHooks,
        refname: &str,
        new: &str,
    ) -> Result<(), UpstrokeError> {
        crate::workspace_manager::refuse_new(refname, new)?;
        if self.kill_on_create {
            std::process::abort();
        }
        let mut at = self.at.lock().unwrap_or_else(PoisonError::into_inner);
        if at.is_some() {
            return Err(UpstrokeError::Git {
                message: format!("`{refname}` already exists; zero-old refuses"),
            });
        }
        *at = Some(new.to_owned());
        self.created
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((refname.to_owned(), new.to_owned()));
        Ok(())
    }
}

struct Fixture {
    /// The guard over the root [`Fixture::new`] acquired, kept for the
    /// fixture's whole life so the tree is reclaimed when it drops -- on a
    /// panicking assertion as much as on a normal return. `None` when the
    /// caller supplied a root it guards itself ([`Fixture::at`]).
    ///
    /// The root was `temp_dir()/upstroke-create-<tag>-<ulid>`, created and
    /// never removed: `PR7-SCRATCH-FIXTURE-LEAK`, measured at 58 of these
    /// surviving one green suite run.
    _tree: Option<crate::rundir::scratch_tree::ScratchTree>,
    root: PathBuf,
    repo: PathBuf,
    private_root: PathBuf,
    repo_key: RepoKey,
}

impl Fixture {
    fn new(tag: &str) -> Self {
        let parent = std::env::temp_dir();
        let tree = match crate::rundir::scratch_tree::acquire(&parent, tag) {
            Ok(tree) => tree,
            Err(refusal) => panic!(
                "a scratch tree for `{tag}` under {}: {refusal:?}",
                parent.display()
            ),
        };
        let mut fixture = Self::at(tree.path());
        fixture._tree = Some(tree);
        fixture
    }

    fn at(root: &Path) -> Self {
        let repo = root.join("repo");
        let private_root = root.join("private");
        create_private_dir(&repo, &mut NoRunDirHooks).expect("repo root");
        create_private_dir(&private_root, &mut NoRunDirHooks).expect("private root");
        Self {
            // `at` is handed a root the caller guards; `new` puts its own
            // guard in immediately after this returns.
            _tree: None,
            repo,
            private_root,
            repo_key: RepoKey::v1(&root.join("git-dir")),
            root: root.to_path_buf(),
        }
    }

    fn checked(&self) -> PreLockChecked {
        let selection = crate::config::RunnerSelection::host_default();
        super::super::prelock::check(&super::super::prelock::PreLock {
            selection: &selection,
            runtime: None,
            private_root: &self.private_root,
            ids: &Fixed::default(),
            mounts: &crate::runner::container::resolve::MountContext::unbound(),
        })
        .expect("the host runner resolves")
    }

    fn public(&self) -> PathBuf {
        crate::rundir::public_dir(&self.repo, RUN_ID)
    }

    fn private(&self) -> PathBuf {
        std::fs::canonicalize(&self.private_root)
            .expect("the private root canonicalizes")
            .join("runs")
            .join(RUN_ID)
    }

    fn private_root_canonical(&self) -> PathBuf {
        std::fs::canonicalize(&self.private_root).expect("the private root canonicalizes")
    }

    fn husk(&self) -> crate::rundir::HuskReport {
        crate::rundir::husk_report(&self.repo, RUN_ID, &self.repo_key, &self.private_root)
    }

    fn no_root(&self) -> NoRoot {
        NoRoot(self.root.join("no-execution-root").join(RUN_ID))
    }
}

struct NoRoot(PathBuf);

impl UnpublishedRoot for NoRoot {
    fn path(&self) -> &Path {
        &self.0
    }

    fn remove(&self, _hooks: &mut dyn EffectHooks) -> Result<bool, UpstrokeError> {
        Ok(false)
    }
}

impl RootCreation for NoRoot {
    fn create(&self, _hooks: &mut dyn EffectHooks) -> Result<(), FreshRootFailure> {
        Ok(())
    }

    fn case_fold(&self, _warnings: &mut Vec<String>) -> bool {
        false
    }
}

fn plan() -> Plan {
    Plan {
        source: PlanSource {
            adapter: "markdown".to_owned(),
            hash: "frozen-create-hash".to_owned(),
        },
        tasks: vec![Task {
            id: TaskId("alpha".to_owned()),
            kind: TaskKind::Implement,
            title: "Alpha".to_owned(),
            body: "do the thing".to_owned(),
            depends_on: Vec::new(),
            acceptance: vec!["it works".to_owned()],
            path_hints: vec!["src/alpha/".to_owned()],
            suggested_tier: None,
            min_tier: None,
            artifacts_in: Vec::new(),
            artifacts_out: Vec::<ArtifactId>::new(),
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

fn normalized_plan() -> Vec<u8> {
    b"{\"tasks\":[\"alpha\"]}\n".to_vec()
}

fn record(agents: &[String], runner: RunnerPolicy) -> RunStarted4 {
    let plan = plan();
    let unauthenticated = RunStarted4 {
        schema: TOPOLOGY_SCHEMA,
        upstroke_version: "0.2.0".to_owned(),
        run_id: RUN_ID.to_owned(),
        incarnation: IncarnationId(INCARNATION.to_owned()),
        runner,
        probed_agents: agents.to_vec(),
        shell: crate::gates::ShellKind::Sh,
        branch: "main".to_owned(),
        integration_ref: GitRef(INTEGRATION_REF.to_owned()),
        base_sha: CommitSha(BASE_SHA.to_owned()),
        execution_root: "/tmp/upstroke-exec".to_owned(),
        private_dir: "/tmp/upstroke-private".to_owned(),
        plan_path: "docs/plan.md".to_owned(),
        config_path: Some("upstroke.toml".to_owned()),
        plan_hash: plan.source.hash.clone(),
        normalized_plan_digest: NORMALIZED_DIGEST.to_owned(),
        registry_digest: String::new(),
        path_policy: PathPolicy {
            version: PathPolicyVersion::V2,
            case_fold: false,
            grammar: PathGrammar::Globset,
        },
        limits: TopologyLimits {
            max_parallel: 1,
            max_defers: 2,
            max_merge_repairs: 3,
        },
        gates: Vec::new(),
        gates_from_config: false,
        gate_cmds: Vec::new(),
        interaction_mode: "never".to_owned(),
        chains: vec![ChainSummary {
            task: "alpha".to_owned(),
            tiers: vec![Tier::Small],
            attempts_per: 1,
            bindings: Some(vec![BindingSummary {
                tier: Tier::Small,
                agent: AGENT.to_owned(),
                model: "gpt-5-codex".to_owned(),
                pinned: false,
            }]),
        }],
        effort_policy: ResolvedEffortPolicy {
            small: Effort::Low,
            mid: Effort::Medium,
            frontier: Effort::High,
            review: Effort::High,
        },
        reviews: ReviewPlan::default(),
    };
    let registry_digest = TaskRegistry::originals_with_agents(
        &plan,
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

fn agents() -> Vec<String> {
    vec![AGENT.to_owned()]
}

struct Driver<'a> {
    fixture: &'a Fixture,
    probes: &'a dyn Probes,
    refs: &'a dyn IntegrationRefs,
    root: Option<&'a dyn RootCreation>,
    agents: Vec<String>,
    runner: RunnerPolicy,
    execution: RecordingRunner,
    ledger: std::sync::Mutex<InvocationLedger>,
    warnings: Vec<String>,
}

impl<'a> Driver<'a> {
    fn new(fixture: &'a Fixture, probes: &'a dyn Probes, refs: &'a dyn IntegrationRefs) -> Self {
        Self {
            fixture,
            probes,
            refs,
            root: None,
            agents: agents(),
            runner: crate::runner::policy::host_policy(),
            execution: RecordingRunner::default(),
            ledger: std::sync::Mutex::new(InvocationLedger::new()),
            warnings: Vec::new(),
        }
    }

    fn leak_into_the_pair(&self) {
        let id = PreflightIdentities::shell(7).expect("a probe identity");
        self.ledger
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .register(&id)
            .expect("the fixture's stray registration");
    }

    fn run(&mut self, hooks: &mut TestHooks) -> Result<Started, Refused> {
        let plan_bytes = normalized_plan();
        let clock = Fixed::default();
        let no_root = self.fixture.no_root();
        let request = Request {
            repo_root: &self.fixture.repo,
            repo_key: self.fixture.repo_key.clone(),
            normalized_plan: &plan_bytes,
            inputs: inputs(),
            record: record(&self.agents, self.runner.clone()),
            root: self.root.unwrap_or(&no_root),
            agents: &self.agents,
            probes: self.probes,
            refs: self.refs,
            clock: &clock,
            runner: &self.execution,
            pair: ProbePair::grant(&self.ledger),
        };
        create_run(self.fixture.checked(), request, hooks, &mut self.warnings)
    }
}

fn names_in(dir: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

fn committed_first_line(public: &Path) -> Option<TopologyEvent> {
    let bytes = std::fs::read(public.join(EVENT_LOG)).ok()?;
    let end = bytes.iter().position(|byte| *byte == b'\n')?;
    serde_json::from_slice(&bytes[..end]).ok()
}

#[track_caller]
fn assert_replays_twice_to_the_next_open(fixture: &Fixture) {
    let log = fixture.public().join(EVENT_LOG);
    let bytes = std::fs::read(&log).expect("the log is readable");
    let events = TopologyFold::parse_log(&bytes).expect("the log parses");
    let once = TopologyFold::replay(inputs(), &events).expect("the log replays");
    let twice = TopologyFold::replay(inputs(), &events).expect("the log replays again");
    assert_eq!(once.state(), twice.state(), "two replays disagree");
    let mut warnings = Vec::new();
    let recovered = establish_stable_prefix(
        &log,
        inputs(),
        None,
        &mut warnings,
        &mut crate::events::log::NoEventHooks,
    )
    .expect("the next open proves the prefix the append-error protocol left");
    assert_eq!(
        recovered.fold().state(),
        once.state(),
        "the next open's fold and a replay of the log disagree"
    );
}

fn marker_of(public: &Path) -> CreatingMarker {
    let text = std::fs::read_to_string(public.join(MARKER)).expect("the marker is published");
    serde_json::from_str(&text).expect("the marker parses")
}

fn owner_of(private: &Path) -> OwnerRecord {
    let text =
        std::fs::read_to_string(private.join(OWNER_RECORD)).expect("the owner record exists");
    serde_json::from_str(&text).expect("the owner record parses")
}

#[test]
fn a_created_run_hands_itself_to_the_loop() {
    let fixture = Fixture::new("created-drivable");
    let probes = RecordingProbes::new(&crate::runner::policy::runner_policy_sha256(
        &crate::runner::policy::host_policy(),
    ));
    let refs = FakeRefs::empty();
    let mut hooks = TestHooks::new();
    let mut driver = Driver::new(&fixture, &probes, &refs);
    let started = driver
        .run(&mut hooks)
        .map_err(Refused::into_error)
        .expect("P0-P8");

    crate::workspace_manager::fixture::git(&fixture.repo, &["init", "-q", "-b", "main"]);
    let worktree =
        crate::rundir::WorktreeLock::acquire_in(&fixture.repo, &fixture.repo.join(".git"))
            .expect("the fixture's repository locks");
    let handle = started.into_handle(worktree);

    assert!(
        !handle.committed_first_line_sha256.is_empty(),
        "a created run handed the loop no committed digest"
    );

    let run = crate::engine::topology::run::TopologyRun::resumed(
        handle,
        inputs(),
        crate::engine::topology::select::Ceiling::unlimited(),
    );
    assert!(
        !run.fold().is_poisoned(),
        "the loop took over a poisoned fold from a healthy creation"
    );
    assert!(
        run.fold().started().is_some(),
        "the loop's fold has no run, so `run_started` did not survive the handover"
    );
}

#[test]
fn creator_error_at_p3a_retains_both_halves_and_reports_them() {
    for (tag, site, phase, reached, residue) in [
        (
            "p3a-empty",
            RunDirSite::StageOwnerRecord,
            HookPhase::Before,
            Prefix::P3a,
            Vec::new(),
        ),
        (
            "p3a-stage-after",
            RunDirSite::StageOwnerRecord,
            HookPhase::After,
            Prefix::P3aStaged,
            vec![OWNER_RECORD_STAGED.to_owned()],
        ),
        (
            "p3a-staged",
            RunDirSite::PublishOwnerRecord,
            HookPhase::Before,
            Prefix::P3aStaged,
            vec![OWNER_RECORD_STAGED.to_owned()],
        ),
    ] {
        let fixture = Fixture::new(tag);
        let probes = RecordingProbes::new(&host_digest());
        let refs = FakeRefs::empty();
        let mut hooks = TestHooks::new();
        hooks
            .faults()
            .arm_phase(EffectSiteId::RunDir(site), phase, Injection::Error);
        let mut driver = Driver::new(&fixture, &probes, &refs);
        let refused = driver
            .run(&mut hooks)
            .expect_err("{tag}: the step was made to fail");

        assert_eq!(
            refused.reached, reached,
            "{tag}: the prefix reported is not the one the residue is"
        );
        assert!(
            !refused.disposition.removed_anything(),
            "{tag}: {:?}",
            refused.disposition
        );
        assert!(
            matches!(
                *refused.disposition,
                Disposition::Retained {
                    reason: RetainReason::OwnerRecordMissing,
                    ..
                }
            ),
            "{tag}: {:?}",
            refused.disposition
        );
        assert!(
            fixture.public().is_dir(),
            "{tag}: the public half was removed, which would orphan the private one"
        );
        assert!(
            fixture.private().is_dir(),
            "{tag}: the private half is gone"
        );
        assert_eq!(
            names_in(&fixture.private()),
            residue,
            "{tag}: the P3a residue is not what the report claims"
        );
        assert!(
            refused.disposition.describe().contains("retained"),
            "{tag}: the report does not say the halves were retained"
        );
        assert!(
            !hooks.observed(
                EffectSiteId::RunDir(RunDirSite::RemovePublicHusk),
                HookPhase::Before
            ) && !hooks.observed(
                EffectSiteId::RunDir(RunDirSite::RemovePrivateHusk),
                HookPhase::Before
            ),
            "{tag}: a removal funnel was entered for an unprovable husk"
        );
        assert!(
            hooks.observed(EffectSiteId::Lock(LockSite::Release), HookPhase::Before),
            "{tag}: the run lock was not released through `Lock.Release`, so the next \
             census would skip this husk instead of reporting it"
        );

        let husk = fixture.husk();
        assert!(
            matches!(
                husk.disposition,
                HuskDisposition::Retained(RetainReason::OwnerRecordMissing)
            ),
            "{tag}: {:?}",
            husk.disposition
        );
        assert_eq!(
            husk.locator.as_deref(),
            Some(fixture.private().as_path()),
            "{tag}: the report must name the private half it retained"
        );
    }
}

#[test]
fn a_commit_record_stat_that_cannot_answer_retains_both_halves_and_releases_the_lock() {
    let fixture = Fixture::new("stat-unknown");
    let mut hooks = TestHooks::new();
    create_public_dir(&fixture.public(), &mut NoRunDirHooks).expect("the public half");
    let lock =
        RunLock::acquire_hooked(&fixture.public(), hooks.rundir()).expect("the run lock is free");
    let unanswerable = PathBuf::from(std::ffi::OsString::from("private\u{0}runs"));
    assert!(
        matches!(
            crate::rundir::commit_record_after_error(&unanswerable),
            CommitRecordPresence::Unknown(_)
        ),
        "this path no longer produces an unanswerable stat on this platform, so \
         the arm below is not the thing under test"
    );

    let mut aborted = Aborted {
        reached: Prefix::P5,
        paths: RunPaths::from_parts(fixture.public(), unanswerable.clone()),
        lock: Some(lock),
        repo_key: fixture.repo_key.clone(),
        private_root: fixture.private_root_canonical(),
        run_id: RUN_ID.to_owned(),
        root: RootClaim::NotCreated,
        error: UpstrokeError::Refused {
            message: "the step that stopped the run".to_owned(),
        },
    };
    let disposition = stat_after_error(&mut aborted, &fixture.no_root(), &mut hooks);

    let Disposition::PossiblyCommitted {
        ref locator,
        undecidable: Some(ref detail),
    } = disposition
    else {
        panic!("a stat that cannot answer is not `Absent` and is not `Present`: {disposition:?}");
    };
    assert_eq!(locator, &unanswerable);
    assert!(!detail.is_empty(), "the stat's reason was dropped");
    assert!(!disposition.removed_anything());
    assert!(!disposition.removed_the_private_half());
    for site in [RunDirSite::RemovePublicHusk, RunDirSite::RemovePrivateHusk] {
        assert!(
            !hooks.observed(EffectSiteId::RunDir(site), HookPhase::Before),
            "`RunDir.{}` ran for a run the filesystem would not answer about",
            site.name()
        );
    }
    assert!(
        fixture.public().is_dir(),
        "the public half was removed on an undecidable stat"
    );
    assert!(
        hooks.observed(EffectSiteId::Lock(LockSite::Release), HookPhase::Before),
        "the run lock was not released through `Lock.Release`, so the next \
         census would skip this husk instead of reporting it"
    );
    let sentence = disposition.describe();
    assert!(sentence.contains("could not be stat-ed"), "{sentence}");
    assert!(sentence.contains("nothing was deleted"), "{sentence}");
}

#[test]
fn the_p8_report_promises_exactly_the_resume_action_the_resume_performs() {
    let resume = crate::effects::production_code(include_str!("../recover.rs"));
    let residue = crate::effects::production_code(include_str!("../recover/residue.rs"));
    assert!(
        resume.contains("run_recovery_order"),
        "the production region of the resume module is empty, so this test \
         proves nothing"
    );
    let from = resume
        .find("pub fn run_recovery_order")
        .expect("the recovery driver is in the production region");
    let to = resume
        .find("pub fn finalize_if_finished")
        .expect("step (b)'s finalize-then-refuse follows the driver, and bounds its body");
    assert!(
        from < to,
        "the driver no longer precedes step (b)'s finalize-then-refuse"
    );
    let driver = &resume[from..to];
    let performs_it = driver.contains("ensure_recorded_integration_ref");
    assert_eq!(
        performs_it,
        residue.contains("ensure_integration_ref"),
        "the resume calls the P7/P8 step but not P8's shared body, or the other \
         way round: {performs_it}"
    );

    let sentence = Disposition::Committed {
        stale_marker: false,
    }
    .describe();
    for promise in [
        "creates the integration ref",
        "zero-old",
        "at the recorded base",
    ] {
        assert_eq!(
            sentence.contains(promise),
            performs_it,
            "the operator is promised `{promise}` and the resume calls P8's body \
             is `{performs_it}`; the two must agree: {sentence}"
        );
    }
    assert!(
        sentence.contains("integration ref"),
        "the operator is not told which step did not complete: {sentence}"
    );
}

fn plant_husk_with_a_torn_first_line(
    fixture: &Fixture,
    with_commit_record: bool,
    hooks: &mut TestHooks,
) {
    let checked = fixture.checked();
    let public = fixture.public();
    let private = fixture.private();
    let policy = crate::runner::policy::host_policy();
    let marker = CreatingMarker {
        run_id: RUN_ID.to_owned(),
        repo_key: fixture.repo_key.as_str().to_owned(),
        private_dir: checked.private_dir().to_string_lossy().into_owned(),
        incarnation: INCARNATION.to_owned(),
        pid: 4242,
        runner_policy_sha256: host_digest(),
    };
    create_public_dir(&public, hooks.rundir()).expect("P0");
    stage_marker(&public, &marker, hooks.rundir()).expect("P1a");
    publish_marker(&public, hooks.rundir()).expect("P1b");
    create_private_dir(&private, hooks.rundir()).expect("P3a");
    let owner = OwnerRecord {
        run_id: RUN_ID.to_owned(),
        repo_key: fixture.repo_key.as_str().to_owned(),
        public_dir: canonical_string(&public),
        incarnation: INCARNATION.to_owned(),
        runner: policy.clone(),
    };
    stage_owner_record(&private, &owner, hooks.rundir()).expect("P3a stage");
    publish_owner_record(&private, hooks.rundir()).expect("P3b");

    let event = TopologyEvent {
        ts: "2026-08-23T09:41:02Z".to_owned(),
        body: TopologyEventBody::RunStarted {
            data: Box::new(record(&agents(), policy)),
        },
    };
    let (line, _) = TopologyLine::round_trip(&event).expect("the record round-trips");
    if with_commit_record {
        let commit = CommitRecord {
            run_id: RUN_ID.to_owned(),
            repo_key: fixture.repo_key.as_str().to_owned(),
            public_dir: canonical_string(&public),
            incarnation: INCARNATION.to_owned(),
            run_started_sha256: first_line_digest(line.committed_bytes())
                .expect("the line carries a commit marker"),
        };
        stage_commit_record(&private, &commit, hooks.rundir()).expect("P5a");
        publish_commit_record(&private, hooks.rundir()).expect("P5b");
    }

    let mut warnings = Vec::new();
    let mut log = EventLog::open_hooked(
        EventSite::OpenLog,
        &public.join(EVENT_LOG),
        &mut warnings,
        hooks.events(),
    )
    .expect("P5 opens the log");
    hooks.arm(
        EventSite::AppendFirst,
        SubEffectPoint::Written,
        InjectionMode::ErrorReturn,
    );
    log.append_topology_hooked(EventSite::AppendFirst, &line, hooks.events())
        .expect_err("the append was made to tear");
    drop(log);
    let bytes = std::fs::read(public.join(EVENT_LOG)).expect("the log is readable");
    assert!(
        !bytes.is_empty() && bytes.last() != Some(&b'\n'),
        "the fixture did not leave a torn first line: {} byte(s)",
        bytes.len()
    );
}

const KILL_PREFIXES: &[(&str, Prefix)] = &[
    ("p0", Prefix::P0),
    ("p1staged", Prefix::P1Staged),
    ("p1", Prefix::P1),
    ("p2", Prefix::P2),
    ("p3a", Prefix::P3a),
    ("p3astaged", Prefix::P3aStaged),
    ("p3b", Prefix::P3b),
    ("p4", Prefix::P4),
    ("p5", Prefix::P5),
    ("p5b", Prefix::P5b),
    ("p6", Prefix::P6),
    ("p7", Prefix::P7),
    ("p8", Prefix::P8),
];

fn drive_into_the_kill(which: &str, fixture: &Fixture) -> ! {
    let mut hooks = TestHooks::new();
    let mut probes = RecordingProbes::new(&host_digest());
    let mut refs = FakeRefs::empty();
    let kill_before = |site| {
        hooks.faults().arm_phase(
            EffectSiteId::RunDir(site),
            HookPhase::Before,
            Injection::Kill,
        );
    };
    match which {
        "p0" => kill_before(RunDirSite::StageMarker),
        "p1staged" => kill_before(RunDirSite::PublishMarker),
        "p1" => {
            hooks.faults().arm_phase(
                EffectSiteId::Lock(LockSite::AcquireRun),
                HookPhase::Before,
                Injection::Kill,
            );
        }
        "p2" => kill_before(RunDirSite::CreatePrivateDir),
        "p3a" => kill_before(RunDirSite::StageOwnerRecord),
        "p3astaged" => kill_before(RunDirSite::PublishOwnerRecord),
        "p3b" => probes.kill_shell = true,
        "p4" => probes.kill_agent = true,
        "p4plan" => {
            hooks.faults().arm_phase(
                EffectSiteId::RunDir(RunDirSite::WritePlan),
                HookPhase::After,
                Injection::Kill,
            );
        }
        "p5" => kill_before(RunDirSite::StageCommitRecord),
        "p5b" => {
            hooks.faults().arm_phase(
                EffectSiteId::RunDir(RunDirSite::PublishCommitRecord),
                HookPhase::After,
                Injection::Kill,
            );
        }
        "p5btorn" => {
            hooks.faults().tear_the_first_line(EventSite::AppendFirst);
            hooks.arm(
                EventSite::AppendFirst,
                SubEffectPoint::Written,
                InjectionMode::Kill,
            );
        }
        "p6" => kill_before(RunDirSite::RemoveMarker),
        "p6synced" => hooks.arm(
            EventSite::AppendFirst,
            SubEffectPoint::Synced,
            InjectionMode::Kill,
        ),
        "p7" => refs.kill_on_create = true,
        "p8" => {}
        other => panic!("unknown prefix `{other}`"),
    }
    let mut driver = Driver::new(fixture, &probes, &refs);
    let outcome = driver.run(&mut hooks);
    if which == "p8" {
        assert!(outcome.is_ok(), "P8 must have been reached");
        std::process::abort();
    }
    panic!("`{which}`: the creation driver returned past the kill armed for this prefix");
}

#[test]
#[ignore = "spawned as a subprocess by kill_at_each_prefix_p0_to_p8_converges"]
fn create_kill_child() {
    let root = PathBuf::from(std::env::var("UPSTROKE_TEST_KILL_DIR").expect("dir"));
    let which = std::env::var("UPSTROKE_TEST_KILL_SITE").expect("site");
    let fixture = Fixture::at(&root);
    drive_into_the_kill(&which, &fixture);
}

fn spawn_and_wait(child: &str, root: &Path, site: &str, ordinal: u32) -> Option<i32> {
    let exe = std::env::current_exe().expect("the test binary");
    let mut command = crate::runner::CommandSpec::new(exe.to_string_lossy().into_owned());
    command.args = vec![
        "--exact".to_owned(),
        child.to_owned(),
        "--ignored".to_owned(),
        "--nocapture".to_owned(),
        "--test-threads".to_owned(),
        "1".to_owned(),
    ];
    command.env = vec![
        (
            "UPSTROKE_TEST_KILL_DIR".to_owned(),
            root.to_string_lossy().into_owned(),
        ),
        ("UPSTROKE_TEST_KILL_SITE".to_owned(), site.to_owned()),
    ];
    if let Ok(dir) = std::env::var(crate::observations::OBSERVATIONS_ENV) {
        command
            .env
            .push((crate::observations::OBSERVATIONS_ENV.to_owned(), dir));
    }
    let request = crate::runner::gate_request(
        command,
        root.to_path_buf(),
        std::time::Duration::from_secs(120),
        InvocationId::attempt(
            crate::topology::registry::TaskKey(0),
            crate::topology::events::GenerationId(0),
            crate::topology::events::AttemptNumber(1),
            crate::runner::invocation::AttemptRole::Gate(ordinal),
            0,
        ),
    );
    let runner = crate::runner::host::HostRunner::new();
    let output = runner.run_blocking(&request).expect("the child spawns");
    assert!(
        !output.timed_out,
        "the child did not die within the timeout"
    );
    output.code
}

fn expected_disposition(prefix: Prefix) -> &'static str {
    match prefix {
        Prefix::P0 => "public-only:bare",
        Prefix::P1Staged => "public-only:staged",
        Prefix::P1 | Prefix::P2 => "public-only:target-absent",
        Prefix::P3a | Prefix::P3aStaged => "retained:owner-record-missing",
        Prefix::P3b | Prefix::P3c | Prefix::P4 | Prefix::P5 => "both-halves",
        Prefix::P5b => "retained:possibly-committed",
        Prefix::Nothing | Prefix::P6 | Prefix::P7 | Prefix::P8 => "committed",
    }
}

fn describe_disposition(disposition: &HuskDisposition) -> &'static str {
    match disposition {
        HuskDisposition::Unstarted(Reclaimable::BothHalves) => "both-halves",
        HuskDisposition::Unstarted(Reclaimable::PublicOnly(UnboundShape::Bare)) => {
            "public-only:bare"
        }
        HuskDisposition::Unstarted(Reclaimable::PublicOnly(UnboundShape::StagedMarkerOnly)) => {
            "public-only:staged"
        }
        HuskDisposition::Unstarted(Reclaimable::PublicOnly(UnboundShape::TargetAbsent)) => {
            "public-only:target-absent"
        }
        HuskDisposition::Retained(RetainReason::OwnerRecordMissing) => {
            "retained:owner-record-missing"
        }
        HuskDisposition::Retained(RetainReason::PossiblyCommitted) => "retained:possibly-committed",
        HuskDisposition::Retained(_) => "retained:other",
    }
}

#[test]
#[ignore = "spawned as a subprocess by creator_versus_census_serialized_by_worktree_lock"]
fn worktree_lock_child() {
    let root = PathBuf::from(std::env::var("UPSTROKE_TEST_KILL_DIR").expect("dir"));
    let repo = root.join("repo");
    let git_dir = root.join("git-dir");
    let outcome = match crate::rundir::WorktreeLock::acquire_in(&repo, &git_dir) {
        Ok(lock) => {
            drop(lock);
            "acquired"
        }
        Err(_) => "refused",
    };
    create_private_dir(&root.join(outcome), &mut NoRunDirHooks).expect("the answer");
}

fn write_command_start(
    fixture: &Fixture,
    selection: &crate::config::RunnerSelection,
    git_dir: &Path,
    runtime: &dyn crate::runner::container::runtime::ContainerRuntime,
) -> Result<crate::rundir::WorktreeLock, UpstrokeError> {
    let _checked = super::super::prelock::check(&super::super::prelock::PreLock {
        selection,
        runtime: Some(runtime),
        private_root: &fixture.private_root,
        ids: &Fixed::default(),
        mounts: &crate::runner::container::resolve::MountContext::unbound(),
    })?;
    crate::rundir::WorktreeLock::acquire_in(&fixture.repo, git_dir)
}

type ContainerState = BTreeMap<String, (Liveness, BTreeMap<String, String>)>;

#[derive(Debug, Default)]
struct Inventory {
    reachable: bool,
    images: BTreeMap<String, (String, Option<String>)>,
    volumes: Vec<String>,
    state: Mutex<ContainerState>,
    ops: Mutex<Vec<String>>,
}

impl Inventory {
    fn reachable() -> Self {
        Self {
            reachable: true,
            ..Self::default()
        }
    }

    fn with_image(mut self, reference: &str, id: &str, digest: Option<&str>) -> Self {
        self.images.insert(
            reference.to_owned(),
            (id.to_owned(), digest.map(str::to_owned)),
        );
        self
    }

    fn with_volume(mut self, name: &str) -> Self {
        self.volumes.push(name.to_owned());
        self
    }

    fn seed_running(&self, name: &str, labels: BTreeMap<String, String>) {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(name.to_owned(), (Liveness::Running, labels));
    }

    fn ops(&self) -> Vec<String> {
        self.ops
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn note(&self, what: String) {
        self.ops
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(what);
    }
}

impl crate::runner::container::runtime::ContainerRuntime for Inventory {
    fn probe(&self) -> Result<(), RuntimeError> {
        if self.reachable {
            Ok(())
        } else {
            Err(RuntimeError::Unreachable {
                operation: RuntimeOp::Probe,
                detail: "no runtime on this machine".to_owned(),
            })
        }
    }

    fn image_by_reference(&self, reference: &str) -> Result<Option<ImageInspection>, RuntimeError> {
        Ok(self
            .images
            .get(reference)
            .map(|(id, digest)| ImageInspection {
                id: id.clone(),
                digest: digest.clone(),
                references: vec![reference.to_owned()],
            }))
    }

    fn image_by_id(&self, id: &str) -> Result<Option<ImageInspection>, RuntimeError> {
        Ok(self
            .images
            .values()
            .find(|(known, _)| known == id)
            .map(|(known, digest)| ImageInspection {
                id: known.clone(),
                digest: digest.clone(),
                references: Vec::new(),
            }))
    }

    fn volume_present(&self, name: &str) -> Result<bool, RuntimeError> {
        Ok(self.volumes.iter().any(|known| known == name))
    }

    fn containers_with_label(
        &self,
        key: &str,
        value: &str,
    ) -> Result<Vec<DiscoveredContainer>, RuntimeError> {
        Ok(self
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .filter(|(_, (_, labels))| labels.get(key).map(String::as_str) == Some(value))
            .map(|(name, (_, labels))| DiscoveredContainer {
                name: name.clone(),
                labels: labels.clone(),
            })
            .collect())
    }

    fn observe(&self, name: &str, _: QuestionBound<'_>) -> Result<Liveness, RuntimeError> {
        Ok(self
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(name)
            .map_or(Liveness::Gone, |(liveness, _)| *liveness))
    }

    fn collect(&self, _name: &str) -> Result<ContainerExecution, RuntimeError> {
        Ok(ContainerExecution {
            exit_code: Some(0),
            stdout: Vec::new(),
            stderr: Vec::new(),
            output_limited: false,
        })
    }

    fn create(
        &self,
        covered: crate::runner::container::CoveredCreate<'_>,
    ) -> Result<CreatedContainer, RuntimeError> {
        let spec = covered.spec();
        self.note(format!("create {}", spec.name));
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(spec.name.clone(), (Liveness::Exited, spec.labels.clone()));
        Ok(CreatedContainer {
            name: spec.name.clone(),
            reported_image_id: spec.image_id.clone(),
        })
    }

    fn start(
        &self,
        covered: crate::runner::container::CoveredStart<'_>,
    ) -> Result<(), RuntimeError> {
        let name = covered.name();
        self.note(format!("start {name}"));
        Ok(())
    }

    fn stop(
        &self,
        name: &str,
        mode: StopMode,
    ) -> Result<crate::runner::container::runtime::Settled, RuntimeError> {
        self.note(format!("stop {name} {}", mode.name()));
        if let Some(entry) = self
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get_mut(name)
        {
            entry.0 = Liveness::Exited;
        }
        Ok(crate::runner::container::runtime::Settled::ProcessGone)
    }

    fn remove(
        &self,
        name: &str,
    ) -> Result<crate::runner::container::runtime::Settled, RuntimeError> {
        self.note(format!("remove {name}"));
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(name);
        Ok(crate::runner::container::runtime::Settled::ProcessGone)
    }

    fn reaper_program(&self) -> PathBuf {
        PathBuf::from(crate::runner::container::NO_OP_REAPER_PROGRAM)
    }
}

const IMAGE_REFERENCE: &str = "ghcr.io/upstroke/sandbox:1";
const IMAGE_ID: &str = "sha256:cccc111122223333444455556666777788889999aaaabbbbccccddddeeeeffff";
const CREDENTIAL_VOLUME: &str = "upstroke-creds-codex";

fn container_selection() -> crate::config::RunnerSelection {
    crate::config::RunnerSelection {
        kind: crate::topology::events::RunnerKind::Container,
        image: Some(IMAGE_REFERENCE.to_owned()),
        credential_volumes: [(AGENT.to_owned(), CREDENTIAL_VOLUME.to_owned())]
            .into_iter()
            .collect(),
        mounts: Vec::new(),
        from_config: true,
    }
}

fn container_runtime() -> Inventory {
    Inventory::reachable()
        .with_image(IMAGE_REFERENCE, IMAGE_ID, Some("sha256:manifest"))
        .with_volume(CREDENTIAL_VOLUME)
}

fn container_execution(
    fixture: &Fixture,
    checked: &PreLockChecked,
    hooks: ArmedContainer,
) -> crate::runner::container::exec::ContainerRunner {
    let identity = crate::runner::container::exec::RunIdentity {
        private_root: checked.private_root().to_path_buf(),
        run_id: checked.run_id().to_owned(),
        run_dir: fixture.public(),
        incarnation: checked.incarnation().0.clone(),
        repo_key: fixture.repo_key.as_str().to_owned(),
    };
    crate::runner::container::exec::ContainerRunner::new(
        checked.runner_policy().clone(),
        identity,
        &fixture.repo,
        crate::runner::container::resolve::fixtures::plain_checkout(&fixture.repo.join(".git")),
        crate::runner::container::env::ContainerEnvironment::from_image(vec![(
            "PATH".to_owned(),
            "/usr/bin:/bin".to_owned(),
        )]),
        Box::new(container_runtime()),
    )
    .expect("a container runner over the resolved policy")
    .with_hooks(Box::new(hooks))
}

struct ContainerProbes {
    policy_digest: String,
    workspace: PathBuf,
}

impl ContainerProbes {
    fn over(runner: &crate::runner::container::exec::ContainerRunner, fixture: &Fixture) -> Self {
        Self {
            policy_digest: runner.policy_digest().to_owned(),
            workspace: fixture.repo.clone(),
        }
    }
}

impl super::sealed::Sealed for ContainerProbes {}

impl Probes for ContainerProbes {
    fn policy_digest(&self) -> &str {
        &self.policy_digest
    }

    fn shell(
        &self,
        invocation: InvocationId,
        through: &ShellProbe<'_>,
    ) -> Result<(), UpstrokeError> {
        crate::runner::host::run_shell_probe(
            through,
            crate::gates::ShellKind::Sh,
            self.workspace.clone(),
            invocation,
        )
    }

    fn agent(&self, agent: &str, through: &AgentProbe<'_>) -> Result<(), UpstrokeError> {
        through
            .run_blocking(&probe_request_for(
                PreflightIdentities::agent(agent, 0)?,
                Some(agent),
            ))
            .map(|_output| ())
            .map_err(UpstrokeError::from)
    }
}

#[test]
#[ignore = "spawned as a subprocess by the containerized-probe tests"]
fn container_probe_kill_child() {
    let root = PathBuf::from(std::env::var("UPSTROKE_TEST_KILL_DIR").expect("dir"));
    let fixture = Fixture::at(&root);
    let selection = container_selection();
    let runtime = container_runtime();
    let checked = super::super::prelock::check(&super::super::prelock::PreLock {
        selection: &selection,
        runtime: Some(&runtime),
        private_root: &fixture.private_root,
        ids: &Fixed::default(),
        mounts: &crate::runner::container::resolve::MountContext::unbound(),
    })
    .expect("the container policy resolves by inspection");
    let refs = FakeRefs::empty();
    let mut hooks = TestHooks::new();
    let execution = container_execution(&fixture, &checked, hooks.container_double());
    let probes = ContainerProbes::over(&execution, &fixture);
    hooks.faults().arm_phase(
        EffectSiteId::Container(crate::topology::effects::ContainerSite::Start),
        HookPhase::Before,
        Injection::Kill,
    );
    let plan_bytes = normalized_plan();
    let clock = Fixed::default();
    let agents = agents();
    let ledger = std::sync::Mutex::new(InvocationLedger::new());
    let no_root = fixture.no_root();
    let request = Request {
        repo_root: &fixture.repo,
        repo_key: fixture.repo_key.clone(),
        normalized_plan: &plan_bytes,
        inputs: inputs(),
        record: record(&agents, checked.runner_policy().clone()),
        root: &no_root,
        agents: &agents,
        probes: &probes,
        refs: &refs,
        clock: &clock,
        runner: &execution,
        pair: ProbePair::grant(&ledger),
    };
    let mut warnings = Vec::new();
    let _ = create_run(checked, request, &mut hooks, &mut warnings);
    unreachable!("the kill must have taken this process");
}

fn intents(
    private_root: &Path,
) -> Vec<(String, crate::runner::container::intent::ContainerIntent)> {
    let dir = crate::runner::container::intent::containers_dir(private_root);
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.ends_with(".intent") {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(entry.path()) else {
            continue;
        };
        if let Ok(record) = serde_json::from_str(&text) {
            found.push((name, record));
        }
    }
    found.sort_by(|left, right| left.0.cmp(&right.0));
    found
}

#[test]
fn probe_intent_carries_runner_policy_digest_matching_owner_record() {
    let fixture = Fixture::new("intent-digest");
    let code = spawn_and_wait(
        "engine::topology::create::tests::container_probe_kill_child",
        &fixture.root,
        "container",
        70,
    );
    assert_ne!(code, Some(0), "the child must have died");

    let owner = owner_of(&fixture.private());
    let expected = crate::runner::policy::runner_policy_sha256(&owner.runner);
    let found = intents(&fixture.private_root);
    assert!(
        !found.is_empty(),
        "a containerized probe left no intent under {}",
        crate::runner::container::intent::containers_dir(&fixture.private_root).display()
    );
    for (name, intent) in &found {
        assert_eq!(
            intent.runner_policy_sha256, expected,
            "`{name}`'s intent names a boundary the owner record does not describe"
        );
        assert_eq!(intent.run_id, RUN_ID, "`{name}`");
        assert_eq!(intent.incarnation, INCARNATION, "`{name}`");
        assert_eq!(intent.repo_key, fixture.repo_key.as_str(), "`{name}`");
    }
    assert_ne!(
        expected,
        host_digest(),
        "the fixture ran under the host boundary, so the assertion above is trivially true"
    );

    let fixture = Fixture::new("intent-digest-refusal");
    let probes = RecordingProbes::new("sha256:not-this-run");
    let refs = FakeRefs::empty();
    let mut hooks = TestHooks::new();
    let mut driver = Driver::new(&fixture, &probes, &refs);
    let refused = driver
        .run(&mut hooks)
        .expect_err("a foreign boundary refuses");
    assert!(
        probes.calls().is_empty(),
        "a probe ran under a boundary the owner record does not describe"
    );
    assert!(
        matches!(*refused.disposition, Disposition::BothHalvesRemoved { .. }),
        "a P4 refusal is a creator error before P5b: {:?}",
        refused.disposition
    );
}

#[test]
fn kill_during_containerized_probe_before_run_started_reclaims_container_and_husk_and_reports_boundary()
 {
    let fixture = Fixture::new("container-kill");
    let code = spawn_and_wait(
        "engine::topology::create::tests::container_probe_kill_child",
        &fixture.root,
        "container",
        71,
    );
    assert_ne!(code, Some(0), "the child must have died");

    assert_eq!(
        crate::rundir::classify_run_dir(&fixture.public()),
        crate::rundir::RunDirClass::Husk
    );
    let found = intents(&fixture.private_root);
    assert_eq!(found.len(), 1, "{found:?}");
    let (file_name, intent) = &found[0];
    let name = crate::runner::container::intent::ContainerName::from_intent_file_name(file_name)
        .expect("the intent file name parses")
        .expect("it is an intent file");

    let runtime = container_runtime();
    runtime.seed_running(
        name.as_str(),
        intent.labels(&fixture.private_root_canonical()),
    );
    let start = crate::runner::container::census::CensusStart::FreshRun {
        incarnation: "01KZTOTHERINCARNATION00001".to_owned(),
    };
    let view = DiscardOnly;
    let liveness = crate::runner::container::runtime::LockProbe;
    let mut hooks = TestHooks::new();
    let complete = crate::runner::container::census::run_startup_census(
        hooks.container(),
        &crate::runner::container::census::Census {
            private_root: &fixture.private_root_canonical(),
            start: &start,
            runtime: &runtime,
            liveness: &liveness,
            view: &view,
        },
    )
    .expect("the census runs");

    let report = complete.report();
    assert_eq!(report.reclaimed.len(), 1, "{report:?}");
    let reclaimed = &report.reclaimed[0];
    assert_eq!(reclaimed.run_id, RUN_ID);
    assert_eq!(reclaimed.incarnation, INCARNATION);
    assert_eq!(
        reclaimed.boundary.digest(),
        Some(intent.runner_policy_sha256.as_str()),
        "the census does not report the reclaimed container's boundary from its intent"
    );
    assert!(
        runtime.ops().iter().any(|op| op.starts_with("stop ")),
        "the container was not killed: {:?}",
        runtime.ops()
    );
    assert!(
        runtime.ops().iter().any(|op| op.starts_with("remove ")),
        "the container was not removed: {:?}",
        runtime.ops()
    );
    assert!(
        intents(&fixture.private_root).is_empty(),
        "the intent survived its container's reclaim"
    );

    let husk = fixture.husk();
    assert!(
        matches!(
            husk.disposition,
            HuskDisposition::Unstarted(Reclaimable::BothHalves)
        ),
        "{:?}",
        husk.disposition
    );
    let crate::rundir::PrivateHalfOwnership::Proven(token) =
        prove_private_half_ownership(&fixture.public(), &fixture.repo_key, &fixture.private_root)
    else {
        panic!("the bound husk must prove");
    };
    remove_private_husk(token, hooks.rundir()).expect("the token authorises this deletion");
    remove_public_husk(&fixture.public(), hooks.rundir()).expect("then the public half");
    assert!(!fixture.private().exists());
    assert!(!fixture.public().exists());
}

#[derive(Debug)]
struct DiscardOnly;

impl crate::runner::container::GitView for DiscardOnly {
    fn materialize(
        &self,
        request: &crate::runner::container::GitViewRequest,
    ) -> Result<PathBuf, UpstrokeError> {
        Ok(request.path.clone())
    }

    fn discard(&self, _path: &Path) -> Result<(), UpstrokeError> {
        Ok(())
    }
}

fn host_digest() -> String {
    crate::runner::policy::runner_policy_sha256(&crate::runner::policy::host_policy())
}

fn container_policy() -> RunnerPolicy {
    RunnerPolicy {
        kind: crate::topology::events::RunnerKind::Container,
        policy: crate::topology::events::RunnerContract::ContainerV1,
        image: Some(crate::topology::events::ImageIdentity {
            reference: "ghcr.io/upstroke/sandbox:1".to_owned(),
            id: "sha256:".to_owned() + &"a".repeat(64),
            digest: None,
        }),
        credential_volumes: Some(
            [(AGENT.to_owned(), "upstroke-codex".to_owned())]
                .into_iter()
                .collect(),
        ),
        mounts: Vec::new(),
    }
}

#[derive(Debug, Default)]
struct RecordingRunner {
    requests: Mutex<Vec<crate::runner::RunnerRequest>>,
}

impl RecordingRunner {
    fn requests(&self) -> Vec<crate::runner::RunnerRequest> {
        self.requests
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

impl crate::runner::contract::tests::InlineRunner for RecordingRunner {
    fn run_inline(
        &self,
        request: &crate::runner::RunnerRequest,
    ) -> Result<crate::agent::proc::ProcessOutput, crate::runner::RunnerError> {
        self.requests
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(request.clone());
        Ok(crate::agent::proc::ProcessOutput {
            code: Some(0),
            stdout: String::new(),
            stderr: String::new(),
            duration: std::time::Duration::from_millis(1),
            timed_out: false,
            output_limited: false,
        })
    }
}

#[derive(Debug, Default)]
struct FailsTheSecondRequest {
    seen: Mutex<Vec<String>>,
}

impl crate::runner::contract::tests::InlineRunner for FailsTheSecondRequest {
    fn run_inline(
        &self,
        request: &crate::runner::RunnerRequest,
    ) -> Result<crate::agent::proc::ProcessOutput, crate::runner::RunnerError> {
        let mut seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
        seen.push(request.invocation.to_string());
        if seen.len() >= 2 {
            return Err(crate::runner::RunnerError::gone(
                &request.invocation,
                UpstrokeError::Agent {
                    message: "the help probe did not answer".to_owned(),
                },
            ));
        }
        Ok(crate::agent::proc::ProcessOutput {
            code: Some(0),
            stdout: String::new(),
            stderr: String::new(),
            duration: std::time::Duration::from_millis(1),
            timed_out: false,
            output_limited: false,
        })
    }
}

#[derive(Debug, Default)]
struct TwoRequestAdapter;

impl crate::agent::AgentAdapter for TwoRequestAdapter {
    fn id(&self) -> &'static str {
        AGENT
    }

    fn probe(
        &self,
        runner: &dyn crate::runner::Runner,
    ) -> Result<crate::agent::Caps, UpstrokeError> {
        for ordinal in 0..2 {
            let request = crate::agent::probe_request(
                AGENT,
                crate::runner::CommandSpec::new(AGENT),
                ordinal,
                std::time::Duration::from_secs(5),
            )?;
            runner.run_blocking(&request)?;
        }
        Ok(crate::agent::Caps {
            version: "1.0".to_owned(),
            json_output: true,
            session_resume: false,
            cost_reporting: false,
            read_only_mode: false,
            acp: false,
            model_list: false,
        })
    }

    fn build(
        &self,
        _run: &crate::agent::TaskRun,
    ) -> Result<crate::runner::CommandSpec, UpstrokeError> {
        Ok(crate::runner::CommandSpec::new(AGENT))
    }

    fn parse(
        &self,
        _out: &crate::agent::proc::ProcessOutput,
    ) -> Result<crate::ir::Outcome, UpstrokeError> {
        Err(UpstrokeError::Agent {
            message: "this adapter exists to be probed".to_owned(),
        })
    }
}

#[derive(Debug, Default)]
struct TwoRequestSource {
    adapter: TwoRequestAdapter,
}

impl crate::agent::AdapterSource for TwoRequestSource {
    fn get(&self, id: &str) -> Option<&dyn crate::agent::AgentAdapter> {
        (id == AGENT).then_some(&self.adapter as &dyn crate::agent::AgentAdapter)
    }
}

#[derive(Debug, Default)]
struct OneAdapter {
    probed: Mutex<u32>,
}

impl crate::agent::AgentAdapter for OneAdapter {
    fn id(&self) -> &'static str {
        AGENT
    }

    fn probe(
        &self,
        runner: &dyn crate::runner::Runner,
    ) -> Result<crate::agent::Caps, UpstrokeError> {
        *self.probed.lock().unwrap_or_else(PoisonError::into_inner) += 1;
        let request = crate::agent::probe_request(
            AGENT,
            crate::runner::CommandSpec::new(AGENT),
            0,
            std::time::Duration::from_secs(5),
        )?;
        runner.run_blocking(&request)?;
        Ok(crate::agent::Caps {
            version: "1.0".to_owned(),
            json_output: true,
            session_resume: false,
            cost_reporting: false,
            read_only_mode: false,
            acp: false,
            model_list: false,
        })
    }

    fn build(
        &self,
        _run: &crate::agent::TaskRun,
    ) -> Result<crate::runner::CommandSpec, UpstrokeError> {
        Ok(crate::runner::CommandSpec::new(AGENT))
    }

    fn parse(
        &self,
        _out: &crate::agent::proc::ProcessOutput,
    ) -> Result<crate::ir::Outcome, UpstrokeError> {
        Err(UpstrokeError::Agent {
            message: "this adapter exists to be probed".to_owned(),
        })
    }
}

#[derive(Debug, Default)]
struct OneSource {
    adapter: OneAdapter,
}

impl crate::agent::AdapterSource for OneSource {
    fn get(&self, id: &str) -> Option<&dyn crate::agent::AgentAdapter> {
        (id == AGENT).then_some(&self.adapter as &dyn crate::agent::AgentAdapter)
    }
}

struct RunsThroughWhatItIsHanded {
    digest: String,
    shell_result: Mutex<Option<Result<(), String>>>,
    agent_result: Mutex<Option<Result<(), String>>>,
    cross_the_paths: bool,
}

impl RunsThroughWhatItIsHanded {
    fn new(cross_the_paths: bool) -> Self {
        Self {
            digest: host_digest(),
            shell_result: Mutex::new(None),
            agent_result: Mutex::new(None),
            cross_the_paths,
        }
    }

    fn taken(slot: &Mutex<Option<Result<(), String>>>) -> Result<(), String> {
        slot.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
            .expect("the probe ran")
    }
}

fn probe_request_for(id: InvocationId, agent: Option<&str>) -> crate::runner::RunnerRequest {
    crate::runner::RunnerRequest {
        command: crate::runner::CommandSpec {
            program: "true".to_owned(),
            args: Vec::new(),
            env: Vec::new(),
            stdin: Vec::new(),
            settings_file: None,
        },
        workspace: std::env::temp_dir(),
        role: match agent {
            Some(name) => crate::runner::ExecutionRole::Probe(crate::runner::ProbeTarget::Agent(
                crate::runner::AgentId::new(name),
            )),
            None => crate::runner::ExecutionRole::Probe(crate::runner::ProbeTarget::Shell),
        },
        timeout: std::time::Duration::from_secs(1),
        agent: agent.map(crate::runner::AgentId::new),
        invocation: id,
        credential_profile: None,
    }
}

impl super::sealed::Sealed for RunsThroughWhatItIsHanded {}

impl Probes for RunsThroughWhatItIsHanded {
    fn policy_digest(&self) -> &str {
        &self.digest
    }

    fn shell(
        &self,
        invocation: InvocationId,
        through: &ShellProbe<'_>,
    ) -> Result<(), UpstrokeError> {
        let request = if self.cross_the_paths {
            probe_request_for(
                PreflightIdentities::agent(AGENT, 0).expect("an agent identity"),
                Some(AGENT),
            )
        } else {
            probe_request_for(invocation, None)
        };
        let outcome = through
            .run_blocking(&request)
            .map(|_| ())
            .map_err(UpstrokeError::from)
            .map_err(|e| e.to_string());
        *self
            .shell_result
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(outcome.clone());
        outcome.map_err(|message| UpstrokeError::Refused { message })
    }

    fn agent(&self, agent: &str, through: &AgentProbe<'_>) -> Result<(), UpstrokeError> {
        let request = if self.cross_the_paths {
            probe_request_for(
                PreflightIdentities::shell(1).expect("a shell identity"),
                None,
            )
        } else {
            probe_request_for(
                PreflightIdentities::agent(agent, 0).expect("an agent identity"),
                Some(agent),
            )
        };
        let outcome = through
            .run_blocking(&request)
            .map(|_| ())
            .map_err(UpstrokeError::from)
            .map_err(|e| e.to_string());
        *self
            .agent_result
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(outcome.clone());
        outcome.map_err(|message| UpstrokeError::Refused { message })
    }
}

struct IgnoresTheCapability {
    digest: String,
    ignore_shell: bool,
    ignore_agent: Option<Option<String>>,
    elsewhere: RecordingRunner,
}

impl IgnoresTheCapability {
    fn shell_only() -> Self {
        Self {
            digest: host_digest(),
            ignore_shell: true,
            ignore_agent: None,
            elsewhere: RecordingRunner::default(),
        }
    }

    fn agent_only() -> Self {
        Self {
            digest: host_digest(),
            ignore_shell: false,
            ignore_agent: Some(None),
            elsewhere: RecordingRunner::default(),
        }
    }

    fn only_the_agent(agent: &str) -> Self {
        Self {
            digest: host_digest(),
            ignore_shell: false,
            ignore_agent: Some(Some(agent.to_owned())),
            elsewhere: RecordingRunner::default(),
        }
    }

    fn substitutes(&self, agent: &str) -> bool {
        match &self.ignore_agent {
            None => false,
            Some(None) => true,
            Some(Some(named)) => named == agent,
        }
    }
}

impl super::sealed::Sealed for IgnoresTheCapability {}

impl Probes for IgnoresTheCapability {
    fn policy_digest(&self) -> &str {
        &self.digest
    }

    fn shell(
        &self,
        invocation: InvocationId,
        through: &ShellProbe<'_>,
    ) -> Result<(), UpstrokeError> {
        let request = probe_request_for(invocation, None);
        if self.ignore_shell {
            self.elsewhere
                .run_blocking(&request)
                .map(|_| ())
                .map_err(UpstrokeError::from)
        } else {
            through
                .run_blocking(&request)
                .map(|_| ())
                .map_err(UpstrokeError::from)
        }
    }

    fn agent(&self, agent: &str, through: &AgentProbe<'_>) -> Result<(), UpstrokeError> {
        let request = probe_request_for(
            PreflightIdentities::agent(agent, 0).expect("an agent identity"),
            Some(agent),
        );
        if self.substitutes(agent) {
            self.elsewhere
                .run_blocking(&request)
                .map(|_| ())
                .map_err(UpstrokeError::from)
        } else {
            through
                .run_blocking(&request)
                .map(|_| ())
                .map_err(UpstrokeError::from)
        }
    }
}

#[derive(Debug, Default)]
struct RefusesEveryRequest {
    seen: Mutex<usize>,
}

impl crate::runner::contract::tests::InlineRunner for RefusesEveryRequest {
    fn run_inline(
        &self,
        request: &crate::runner::RunnerRequest,
    ) -> Result<crate::agent::proc::ProcessOutput, crate::runner::RunnerError> {
        *self.seen.lock().unwrap_or_else(PoisonError::into_inner) += 1;
        Err(crate::runner::RunnerError::gone(
            &request.invocation,
            UpstrokeError::Agent {
                message: "the probe's process did not answer".to_owned(),
            },
        ))
    }
}

#[test]
fn an_error_after_the_log_is_created_refuses_the_run_resumably_and_the_next_creation_opens_it_again()
 {
    use crate::events::log::SyncTarget;
    use crate::topology::effects::{EntryPhase, ResourceRow};

    let site = EffectSiteId::Event(EventSite::OpenLog);
    let point = SubEffectPoint::Create;
    let mode = InjectionMode::ErrorReturn;
    assert_eq!(
        site.semantics(EntryPhase::Point { point, mode }).rows,
        vec![ResourceRow::R21]
    );
    // Bound before the fixture, so it is reclaimed after everything built in it:
    // the guard owns the fixture's tree until this witness returns or unwinds.
    let tree = crate::rundir::scratch_tree::acquire(&std::env::temp_dir(), "open-log-create-error")
        .expect("a scratch tree for the fixture");
    let fixture = Fixture::at(tree.path());
    let probes = RecordingProbes::new(&host_digest());
    let refs = FakeRefs::empty();

    let mut hooks = TestHooks::new();
    hooks.arm(EventSite::OpenLog, point, mode);
    let mut driver = Driver::new(&fixture, &probes, &refs);
    let refused = driver
        .run(&mut hooks)
        .expect_err("the error after the log's creation refuses the run");
    assert_eq!(refused.reached, Prefix::P4);
    assert!(
        hooks.observed(site, HookPhase::Point { point, mode }),
        "the armed point fired"
    );
    let created = hooks
        .events
        .synced
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .any(|record| {
            record.point == point
                && record.target == SyncTarget::LogDirectory
                && record.path == fixture.public().join(EVENT_LOG)
        });
    assert!(
        created,
        "the refusal came after the log file was created and its directory synced"
    );
    assert!(
        !hooks.observed(
            EffectSiteId::Event(EventSite::AppendFirst),
            HookPhase::Before
        ) && !hooks.observed(
            EffectSiteId::RunDir(RunDirSite::StageCommitRecord),
            HookPhase::Before
        ),
        "nothing past the open ran: no commit record and no `run_started`"
    );
    assert!(
        matches!(*refused.disposition, Disposition::BothHalvesRemoved { .. }),
        "the creator reclaims the husk it can prove its own: {:?}",
        refused.disposition
    );
    let sentence = refused.into_error().to_string();
    assert!(
        sentence.contains(point.name()),
        "the refusal names the point: {sentence}"
    );
    assert!(
        crate::rundir::run_dir_names(&fixture.repo).is_empty(),
        "no run directory is left for the next command to step around"
    );

    let mut hooks = TestHooks::new();
    let mut driver = Driver::new(&fixture, &probes, &refs);
    let started = driver
        .run(&mut hooks)
        .map_err(Refused::into_error)
        .expect("the next creation converges");
    assert!(
        hooks.observed(site, HookPhase::After)
            && hooks
                .events
                .synced
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .iter()
                .any(|record| record.point == point && record.target == SyncTarget::LogDirectory),
        "the next open creates the log and syncs its directory again"
    );
    assert_eq!(
        crate::rundir::classify_run_dir(&fixture.public()),
        crate::rundir::RunDirClass::Committed
    );
    let (_paths, lock, log, fold, _event) = started.into_parts();
    drop(log);
    let bytes = std::fs::read(fixture.public().join(EVENT_LOG)).expect("the log");
    let events = TopologyFold::parse_log(&bytes).expect("the log parses");
    assert_eq!(
        events
            .iter()
            .map(|event| event.body.kind())
            .collect::<Vec<_>>(),
        vec!["run_started"]
    );
    let once = TopologyFold::replay(inputs(), &events).expect("the log replays");
    let twice = TopologyFold::replay(inputs(), &events).expect("the log replays again");
    assert_eq!(once.state(), twice.state(), "replay twice equal");
    assert_eq!(fold.state(), once.state(), "and equal to the live fold");
    drop(lock);
}

fn kill_the_creation(root: &Path, site: &str) {
    use crate::engine::topology::scaffold::KILL_CHILD_BOUND;
    use crate::workspace_manager::fixture::{died_by_abort, run_kill_child_within};

    let status = run_kill_child_within(
        "engine::topology::create::tests::create_kill_child",
        &[
            ("UPSTROKE_TEST_KILL_DIR", root.as_os_str()),
            ("UPSTROKE_TEST_KILL_SITE", std::ffi::OsStr::new(site)),
        ],
        KILL_CHILD_BOUND,
    );
    assert!(
        status.as_ref().is_some_and(died_by_abort),
        "`{site}`: the creation kill child did not die by the armed abort within \
         {KILL_CHILD_BOUND:?}: {status:?} (`None` is a child still running at the bound, killed \
         and reaped there)"
    );
}

fn census_of(
    fixture: &Fixture,
    hooks: &mut TestHooks,
) -> crate::engine::topology::startup::RunDirCensusReport {
    use crate::engine::topology::startup::{CensusInputs, census_run_dirs};

    crate::workspace_manager::fixture::git(&fixture.repo, &["init", "-q", "-b", "main"]);

    let runtime = crate::runner::container::FakeRuntime::new(
        crate::runner::container::runtime::ContainerTrace::default(),
    );
    let liveness = crate::runner::container::FakeOwnerLiveness::new();
    let view = crate::runner::container::DisposableDirView::new(
        crate::runner::container::runtime::ContainerTrace::default(),
    );
    census_run_dirs(
        hooks.rundir(),
        &CensusInputs {
            repo_root: &fixture.repo,
            repo_key: &fixture.repo_key,
            authorized_root: &fixture.private_root,
            incarnation: "01KZTINCB0CREATE0000000002",
            runtime: &runtime,
            liveness: &liveness,
            view: &view,
        },
        None,
    )
    .expect("the census runs")
}

#[cfg(unix)]
fn reaped_p4_host() -> crate::runner::container::FakeRuntime {
    let host = crate::runner::container::FakeRuntime::new(
        crate::runner::container::runtime::ContainerTrace::off(),
    );
    host.add_image(IMAGE_ID, Some("sha256:manifest"));
    host.tag(IMAGE_REFERENCE, IMAGE_ID);
    host.add_volume(CREDENTIAL_VOLUME);
    host
}

#[cfg(unix)]
fn p4_execution(
    fixture: &Fixture,
    checked: &PreLockChecked,
    runtime: Box<dyn crate::runner::container::runtime::ContainerRuntime>,
) -> crate::runner::container::exec::ContainerRunner {
    let identity = crate::runner::container::exec::RunIdentity {
        private_root: checked.private_root().to_path_buf(),
        run_id: checked.run_id().to_owned(),
        run_dir: fixture.public(),
        incarnation: checked.incarnation().0.clone(),
        repo_key: fixture.repo_key.as_str().to_owned(),
    };
    crate::runner::container::exec::ContainerRunner::new(
        checked.runner_policy().clone(),
        identity,
        &fixture.repo,
        crate::runner::container::resolve::fixtures::plain_checkout(&fixture.repo.join(".git")),
        crate::runner::container::env::ContainerEnvironment::from_image(vec![(
            "PATH".to_owned(),
            "/usr/bin:/bin".to_owned(),
        )]),
        runtime,
    )
    .expect("a container runner over the resolved policy")
    .with_view(Box::new(crate::runner::container::DisposableDirView::new(
        crate::runner::container::runtime::ContainerTrace::off(),
    )))
    .with_poll(std::time::Duration::from_millis(5))
}

#[cfg(unix)]
fn create_over_containers(
    fixture: &Fixture,
    runtime: &dyn crate::runner::container::runtime::ContainerRuntime,
    execution_runtime: Box<dyn crate::runner::container::runtime::ContainerRuntime>,
) -> Result<Started, Refused> {
    let selection = container_selection();
    let checked = super::super::prelock::check(&super::super::prelock::PreLock {
        selection: &selection,
        runtime: Some(runtime),
        private_root: &fixture.private_root,
        ids: &Fixed::default(),
        mounts: &crate::runner::container::resolve::MountContext::unbound(),
    })
    .expect("the container policy resolves by inspection");
    let execution = p4_execution(fixture, &checked, execution_runtime);
    let source = OneSource::default();
    let probes = RunnerProbes {
        shell: crate::gates::ShellKind::Sh,
        workspace: fixture.repo.clone(),
        adapters: &source,
        policy_digest: execution.policy_digest().to_owned(),
        probed: Default::default(),
        pools: Vec::new(),
    };
    let refs = FakeRefs::empty();
    let mut hooks = TestHooks::new();
    let plan_bytes = normalized_plan();
    let clock = Fixed::default();
    let agents = agents();
    let ledger = std::sync::Mutex::new(InvocationLedger::new());
    let no_root = fixture.no_root();
    let request = Request {
        repo_root: &fixture.repo,
        repo_key: fixture.repo_key.clone(),
        normalized_plan: &plan_bytes,
        inputs: inputs(),
        record: record(&agents, checked.runner_policy().clone()),
        root: &no_root,
        agents: &agents,
        probes: &probes,
        refs: &refs,
        clock: &clock,
        runner: &execution,
        pair: ProbePair::grant(&ledger),
    };
    create_run(checked, request, &mut hooks, &mut Vec::new())
}

#[cfg(unix)]
#[test]
#[ignore = "spawned by a_fresh_runs_p4_probe_container_is_killed_by_its_reaper_before_run_started"]
fn fresh_p4_probe_child() {
    let parent = crate::engine::topology::scaffold::ParentSide::attach();
    let root = PathBuf::from(std::env::var_os("UPSTROKE_TEST_FRESH_ROOT").expect("the root"));
    let fixture = Fixture::at(&root);
    create_private_dir(&fixture.repo.join(".git"), &mut NoRunDirHooks)
        .expect("the checkout's git directory");
    let _worktree =
        crate::rundir::WorktreeLock::acquire_in(&fixture.repo, &fixture.repo.join(".git"))
            .expect("the worktree lock a fresh run's creator holds");
    let runtime = parent.runtime();
    let created = create_over_containers(&fixture, &runtime, Box::new(parent.runtime()));
    panic!("the parent kills this creator inside its first P4 probe; it returned {created:?}");
}

#[cfg(unix)]
#[test]
fn a_fresh_runs_p4_probe_container_is_killed_by_its_reaper_before_run_started() {
    use crate::runner::container::FakeRuntime;
    use crate::runner::container::intent::{LABEL_INCARNATION, LABEL_PRIVATE_ROOT};
    use crate::runner::container::runtime::{Liveness, RuntimeOp};
    let bound = std::time::Duration::from_secs(120);
    let fixture = Fixture::new("reaper-fresh-p4");
    let host = reaped_p4_host();
    let relay = fixture.root.join("relay");
    host.install_reaper_relay(&relay);
    let mut environment = vec![("UPSTROKE_TEST_FRESH_ROOT", fixture.root.as_os_str())];
    environment.extend(crate::engine::topology::scaffold::child_temporary_of(
        &fixture.root,
    ));
    let child = crate::engine::topology::scaffold::Served::spawn(
        "engine::topology::create::tests::fresh_p4_probe_child",
        &environment,
        &fixture.root.join("child.stderr"),
        host.acting_as(INCARNATION),
    );
    assert!(
        host.await_journal(bound, |journal| journal
            .iter()
            .any(|entry| entry.op == RuntimeOp::Start)),
        "the creator's first P4 probe container starts: {:?}; its stderr {}",
        host.journal(),
        child.stderr()
    );
    let started = std::time::Instant::now();
    let running = loop {
        let running: Vec<String> = host
            .container_names()
            .into_iter()
            .filter(|name| {
                host.container(name)
                    .is_some_and(|container| container.state == Liveness::Running)
            })
            .collect();
        if !running.is_empty() || started.elapsed() > bound {
            break running;
        }
        crate::workspace_manager::fixture::rest_within(
            std::time::Duration::from_millis(10),
            bound.saturating_sub(started.elapsed()),
        );
    };
    assert_eq!(running.len(), 1, "one P4 probe container runs: {running:?}");
    let probe = running[0].clone();
    assert!(
        matches!(
            crate::rundir::classify_run_dir(&fixture.public()),
            crate::rundir::RunDirClass::Husk
        ),
        "the creator is killed before `run_started`: the run directory is still a husk"
    );
    assert!(
        FakeRuntime::reaper_calls(&relay).is_empty(),
        "the reaper acts on nothing while its creator lives"
    );
    host.publish_for_reaper(&relay);
    let censused = |host: &FakeRuntime| {
        host.journal()
            .iter()
            .filter(|entry| entry.op == RuntimeOp::ListByLabel)
            .count()
    };
    let censused_before_the_death = censused(&host);
    let died = child.kill();
    assert!(!died.success(), "the creator was killed: {died:?}");
    drop(child);

    let started = std::time::Instant::now();
    let calls = loop {
        let calls = FakeRuntime::reaper_calls(&relay);
        if (calls.len() >= 4
            && calls
                .last()
                .and_then(|call| call.first())
                .map(String::as_str)
                == Some("ps"))
            || started.elapsed() > bound
        {
            break calls;
        }
        crate::workspace_manager::fixture::rest_within(
            std::time::Duration::from_millis(10),
            bound.saturating_sub(started.elapsed()),
        );
    };
    let labels = host
        .container(&probe)
        .expect("the probe, as the daemon recorded it")
        .labels;
    let filters: Vec<String> = [LABEL_PRIVATE_ROOT, LABEL_INCARNATION]
        .iter()
        .map(|key| {
            format!(
                "label={key}={}",
                labels.get(*key).cloned().unwrap_or_default()
            )
        })
        .collect();
    let verbs: Vec<(String, String)> = calls
        .iter()
        .map(|call| {
            (
                call.first().cloned().unwrap_or_default(),
                call.last().cloned().unwrap_or_default(),
            )
        })
        .collect();
    assert!(
        calls.len() == 4
            && filters.iter().all(|filter| calls[0].contains(filter))
            && verbs[1] == ("kill".to_owned(), probe.clone())
            && verbs[2] == ("rm".to_owned(), probe.clone())
            && calls[3] == calls[0],
        "the creator's reaper listed its P4 probe by the run's private root and this \
         incarnation, killed and removed it, and listed again to find nothing: {calls:?}"
    );
    let delivered = host.deliver_reaper_calls(&relay);
    assert!(
        host.container(&probe).is_none(),
        "the P4 probe container is gone, by its reaper's calls: {delivered:?}"
    );
    assert_eq!(
        censused(&host),
        censused_before_the_death,
        "no census listed the runtime after the creator died"
    );
}

#[cfg(unix)]
#[test]
fn every_container_a_fresh_runs_creation_starts_is_covered_by_an_armed_reaper_with_its_scope() {
    use crate::runner::container::runtime::{ContainerExecution, RuntimeOp};
    let fixture = Fixture::new("reaper-covers-p4");
    let host = reaped_p4_host().starting(Arc::new(|_: &crate::runner::container::Launch<'_>| {
        crate::runner::container::Start::Exit(ContainerExecution {
            exit_code: Some(0),
            stdout: Vec::new(),
            stderr: Vec::new(),
            output_limited: false,
        })
    }));
    host.observing_covers();
    create_over_containers(&fixture, &host, Box::new(host.clone()))
        .expect("the run is created over its P4 probe containers");
    let observed = host.starts_observed();
    let created = host
        .journal()
        .iter()
        .filter(|entry| entry.op == RuntimeOp::Create)
        .count();
    assert!(
        observed.len() >= 2 && observed.len() == created,
        "the shell probe and the agent probe each started in a container under observation: \
         {observed:?}, {created} created"
    );
    assert!(
        observed.iter().all(|(_, covered)| *covered),
        "every P4 probe container started under an armed reaper whose scope selects its labels: \
         {observed:?}"
    );
}

impl Fixture {
    fn manager(&self) -> WorkspaceManager {
        crate::workspace_manager::fixture::git(&self.repo, &["init", "-q", "-b", "main"]);
        WorkspaceManager::derive(&self.repo, &self.private_root, RUN_ID, INCARNATION)
            .expect("a manager for the fixture's run")
    }
}

struct ErrorAt(EffectSiteId, HookPhase);

impl EffectHooks for ErrorAt {
    fn phase(&mut self, site: EffectSiteId, phase: HookPhase) -> Injection {
        if site == self.0 && phase == self.1 {
            Injection::Error
        } else {
            Injection::Proceed
        }
    }

    fn refusal_cause(&self) -> Option<String> {
        None
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Twist {
    None,
    Folding,
    AnotherActorFirst,
    FailAfterClaim,
    ContentAfterClaim,
    RemovalFails,
}

struct RealRoot {
    manager: WorkspaceManager,
    twist: Twist,
}

impl UnpublishedRoot for RealRoot {
    fn path(&self) -> &Path {
        self.manager.execution_root()
    }

    fn remove(&self, hooks: &mut dyn EffectHooks) -> Result<bool, UpstrokeError> {
        if self.twist == Twist::RemovalFails {
            return self.manager.remove_execution_root(&mut ErrorAt(
                EffectSiteId::Worktree(crate::topology::effects::WorktreeSite::RemoveExecutionRoot),
                HookPhase::Before,
            ));
        }
        self.manager.remove_execution_root(hooks)
    }
}

impl RootCreation for RealRoot {
    fn create(&self, hooks: &mut dyn EffectHooks) -> Result<(), FreshRootFailure> {
        let fresh = crate::workspace_manager::FreshExecutionRoot(&self.manager);
        match self.twist {
            Twist::AnotherActorFirst => {
                self.manager
                    .create_execution_root(&mut crate::workspace_manager::NoHooks)
                    .expect("another actor's root, at the claim boundary");
                fresh.create_execution_root(hooks)
            }
            Twist::FailAfterClaim => fresh.create_execution_root(&mut ErrorAt(
                EffectSiteId::Worktree(crate::topology::effects::WorktreeSite::CreateExecutionRoot),
                HookPhase::After,
            )),
            Twist::ContentAfterClaim => {
                fresh.create_execution_root(hooks)?;
                create_private_dir(
                    &self.manager.execution_root().join("theirs"),
                    &mut NoRunDirHooks,
                )
                .expect("content this run did not make");
                Ok(())
            }
            Twist::None | Twist::Folding | Twist::RemovalFails => {
                fresh.create_execution_root(hooks)
            }
        }
    }

    fn case_fold(&self, warnings: &mut Vec<String>) -> bool {
        self.twist == Twist::Folding
            || <WorkspaceManager as RootCreation>::case_fold(&self.manager, warnings)
    }
}

fn names_of(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap_or_else(|error| panic!("list {}: {error}", dir.display()))
        .map(|entry| {
            entry
                .expect("an entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    names.sort();
    names
}

fn scaffolding_only(root: &Path) -> bool {
    let mut expected: Vec<String> = SCAFFOLDING.iter().map(|name| (*name).to_owned()).collect();
    expected.sort();
    names_of(root) == expected
        && SCAFFOLDING
            .iter()
            .all(|name| names_of(&root.join(name)).is_empty())
}

fn run_over(
    fixture: &Fixture,
    root: &RealRoot,
    refuse_shell: bool,
) -> (Result<Started, Refused>, TestHooks) {
    let mut probes = RecordingProbes::new(&host_digest());
    probes.refuse_shell = refuse_shell;
    let refs = FakeRefs::empty();
    let mut hooks = TestHooks::new();
    let mut driver = Driver::new(fixture, &probes, &refs);
    driver.root = Some(root);
    let outcome = driver.run(&mut hooks);
    (outcome, hooks)
}

#[test]
#[ignore = "spawned as a subprocess by a_kill_after_p3c_leaves_a_husk_the_census_keeps_with_its_root"]
fn create_root_kill_child() {
    let root = PathBuf::from(std::env::var("UPSTROKE_TEST_KILL_DIR").expect("dir"));
    let fixture = Fixture::at(&root);
    let real = RealRoot {
        manager: fixture.manager(),
        twist: Twist::None,
    };
    let mut probes = RecordingProbes::new(&host_digest());
    probes.kill_shell = true;
    let refs = FakeRefs::empty();
    let mut hooks = TestHooks::new();
    let mut driver = Driver::new(&fixture, &probes, &refs);
    driver.root = Some(&real);
    let _ = driver.run(&mut hooks);
    panic!("the creation driver returned past the kill armed in the shell probe");
}

#[cfg(test)]
mod append;
#[cfg(test)]
mod errors;
#[cfg(test)]
mod probes;
#[cfg(test)]
mod roots;
