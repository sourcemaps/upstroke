#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::sync::{Mutex, PoisonError};

use super::*;
use crate::agent::{Caps, ListedModel};
use crate::engine::topology::seams::{IdSource, TimeSource};
use crate::events::{BindingSummary, ChainSummary};
use crate::ir::{
    ArtifactId, Effort, Plan, PlanSource, ResolvedEffortPolicy, Task, TaskId, TaskKind, Tier,
};
use crate::review::ReviewPlan;
use crate::rundir::{EVENT_LOG, MARKER, NoHooks as NoRunDirHooks, OWNER_RECORD};
use crate::topology::events::{CommitSha, GitRef, IncarnationId, RunnerPolicy, TopologyLimits};
use crate::topology::paths::{PathGrammar, PathPolicy, PathPolicyVersion};
use crate::topology::registry::TaskRegistry;
use crate::topology::schema::TOPOLOGY_SCHEMA;
use crate::workspace_manager::EffectHooks;

pub(in super::super) const RUN_ID: &str = "01KZTPR7BCREATE00000000001";
pub(in super::super) const INCARNATION: &str = "01KZTINCB0CREATE0000000001";
pub(in super::super) const NORMALIZED_DIGEST: &str =
    "sha256:9999999999999999999999999999999999999999999999999999999999999999";
pub(in super::super) const BASE_SHA: &str = "1111111111111111111111111111111111111111";
pub(in super::super) const OTHER_SHA: &str = "2222222222222222222222222222222222222222";
pub(in super::super) const INTEGRATION_REF: &str =
    "refs/heads/upstroke/run-01KZTPR7BCREATE00000000001";
pub(in super::super) const AGENT: &str = "codex";
pub(in super::super) const SECOND_AGENT: &str = "claude-code";
/// The model of the one rung that [`record`] binds, at tier `small`.
pub(in super::super) const RUNG_MODEL: &str = "gpt-5-codex";

#[derive(Debug, Clone)]
pub(in super::super) struct Fixed {
    pub(in super::super) run_id: String,
    /// The time that the clock shows.
    pub(in super::super) now: String,
}

impl Default for Fixed {
    fn default() -> Self {
        Self {
            run_id: RUN_ID.to_owned(),
            now: "2026-08-23T09:41:02Z".to_owned(),
        }
    }
}

impl TimeSource for Fixed {
    fn now_rfc3339(&self) -> String {
        self.now.clone()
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

/// A model as the Codex CLI lists it, with no retirement date.
pub(in super::super) fn listed(model: &str, efforts: &[Effort]) -> ListedModel {
    ListedModel {
        name: model.to_owned(),
        efforts: efforts.to_vec(),
        retirement_at: None,
    }
}

/// The list that supports exactly what [`record`] binds: its one rung, at the effort of its tier.
pub(in super::super) fn bound_models() -> Vec<ListedModel> {
    vec![listed(RUNG_MODEL, &[Effort::Low])]
}

/// What a probe of a Codex CLI that lists `models` reports.
pub(in super::super) fn codex_caps(models: Vec<ListedModel>) -> Caps {
    Caps {
        version: "1.0".to_owned(),
        json_output: true,
        session_resume: false,
        cost_reporting: false,
        read_only_mode: false,
        acp: false,
        model_list: false,
        models: Some(models),
    }
}

/// What a stand-in for [`Probes`] reports so that [`record`] passes the check of its bindings.
pub(in super::super) fn bound_caps() -> Vec<(String, Caps)> {
    vec![(AGENT.to_owned(), codex_caps(bound_models()))]
}

#[derive(Debug)]
pub(in super::super) struct RecordingProbes {
    digest: String,
    calls: Mutex<Vec<String>>,
    /// What [`Probes::reported_caps`] answers: [`bound_caps`] unless a test sets something else.
    pub(in super::super) reported: Vec<(String, Caps)>,
    pub(in super::super) refuse_shell: bool,
    pub(in super::super) refuse_agent: Option<String>,
    pub(in super::super) kill_shell: bool,
    pub(in super::super) kill_agent: bool,
}

impl RecordingProbes {
    pub(in super::super) fn new(digest: &str) -> Self {
        Self {
            digest: digest.to_owned(),
            calls: Mutex::new(Vec::new()),
            reported: bound_caps(),
            refuse_shell: false,
            refuse_agent: None,
            kill_shell: false,
            kill_agent: false,
        }
    }

    pub(in super::super) fn calls(&self) -> Vec<String> {
        self.calls
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

impl crate::engine::topology::create::sealed::Sealed for RecordingProbes {}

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

    fn reported_caps(&self) -> Vec<(String, Caps)> {
        self.reported.clone()
    }
}

#[derive(Debug, Default)]
pub(in super::super) struct FakeRefs {
    pub(in super::super) at: Mutex<Option<String>>,
    pub(in super::super) publishable: bool,
    pub(in super::super) created: Mutex<Vec<(String, String)>>,
    pub(in super::super) kill_on_create: bool,
}

impl FakeRefs {
    pub(in super::super) fn empty() -> Self {
        Self {
            at: Mutex::new(None),
            publishable: true,
            created: Mutex::new(Vec::new()),
            kill_on_create: false,
        }
    }

    pub(in super::super) fn at(sha: &str) -> Self {
        Self {
            at: Mutex::new(Some(sha.to_owned())),
            ..Self::empty()
        }
    }

    pub(in super::super) fn created(&self) -> Vec<(String, String)> {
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

pub(in super::super) struct Fixture {
    /// The guard over the root [`Fixture::new`] acquired, kept for the
    /// fixture's whole life so the tree is reclaimed when it drops -- on a
    /// panicking assertion as much as on a normal return. `None` when the
    /// caller supplied a root it guards itself ([`Fixture::at`]).
    ///
    /// The root was `temp_dir()/upstroke-create-<tag>-<ulid>`, created and
    /// never removed: `PR7-SCRATCH-FIXTURE-LEAK`, measured at 58 of these
    /// surviving one green suite run.
    _tree: Option<crate::rundir::scratch_tree::ScratchTree>,
    pub(in super::super) root: PathBuf,
    pub(in super::super) repo: PathBuf,
    pub(in super::super) private_root: PathBuf,
    pub(in super::super) repo_key: RepoKey,
}

impl Fixture {
    pub(in super::super) fn new(tag: &str) -> Self {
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

    pub(in super::super) fn at(root: &Path) -> Self {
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

    pub(in super::super) fn checked(&self) -> PreLockChecked {
        let selection = crate::config::RunnerSelection::host_default();
        crate::engine::topology::prelock::check(&crate::engine::topology::prelock::PreLock {
            selection: &selection,
            runtime: None,
            private_root: &self.private_root,
            ids: &Fixed::default(),
            mounts: &crate::runner::container::resolve::MountContext::unbound(),
        })
        .expect("the host runner resolves")
    }

    pub(in super::super) fn public(&self) -> PathBuf {
        crate::rundir::public_dir(&self.repo, RUN_ID)
    }

    pub(in super::super) fn private(&self) -> PathBuf {
        std::fs::canonicalize(&self.private_root)
            .expect("the private root canonicalizes")
            .join("runs")
            .join(RUN_ID)
    }

    pub(in super::super) fn private_root_canonical(&self) -> PathBuf {
        std::fs::canonicalize(&self.private_root).expect("the private root canonicalizes")
    }

    pub(in super::super) fn husk(&self) -> crate::rundir::HuskReport {
        crate::rundir::husk_report(&self.repo, RUN_ID, &self.repo_key, &self.private_root)
    }

    pub(in super::super) fn no_root(&self) -> NoRoot {
        NoRoot(self.root.join("no-execution-root").join(RUN_ID))
    }

    pub(in super::super) fn manager(&self) -> WorkspaceManager {
        crate::workspace_manager::fixture::git(&self.repo, &["init", "-q", "-b", "main"]);
        WorkspaceManager::derive(&self.repo, &self.private_root, RUN_ID, INCARNATION)
            .expect("a manager for the fixture's run")
    }
}

pub(in super::super) struct NoRoot(PathBuf);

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

pub(in super::super) fn plan() -> Plan {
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

pub(in super::super) fn inputs() -> FrozenInputs {
    FrozenInputs {
        plan: plan(),
        normalized_plan_digest: NORMALIZED_DIGEST.to_owned(),
    }
}

pub(in super::super) fn normalized_plan() -> Vec<u8> {
    b"{\"tasks\":[\"alpha\"]}\n".to_vec()
}

pub(in super::super) fn record(agents: &[String], runner: RunnerPolicy) -> RunStarted4 {
    let plan = plan();
    with_its_registry(RunStarted4 {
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
                model: RUNG_MODEL.to_owned(),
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
    })
}

/// `record` with the digest of the registry that it and [`plan`] derive, as a run must record it.
pub(in super::super) fn with_its_registry(record: RunStarted4) -> RunStarted4 {
    let registry_digest = TaskRegistry::originals_with_agents(
        &plan(),
        &record.registry_record(),
        &record.probed_agents,
    )
    .expect("the fixture record derives a registry")
    .digest();
    RunStarted4 {
        registry_digest,
        ..record
    }
}

pub(in super::super) fn agents() -> Vec<String> {
    vec![AGENT.to_owned()]
}

pub(in super::super) struct Driver<'a> {
    fixture: &'a Fixture,
    probes: &'a dyn Probes,
    refs: &'a dyn IntegrationRefs,
    pub(in super::super) root: Option<&'a dyn RootCreation>,
    pub(in super::super) agents: Vec<String>,
    pub(in super::super) runner: RunnerPolicy,
    /// The record to create from, or `None` for [`record`] over `agents` and `runner`.
    pub(in super::super) record: Option<RunStarted4>,
    pub(in super::super) clock: Fixed,
    pub(in super::super) execution: RecordingRunner,
    pub(in super::super) ledger: std::sync::Mutex<InvocationLedger>,
    pub(in super::super) warnings: Vec<String>,
}

impl<'a> Driver<'a> {
    pub(in super::super) fn new(
        fixture: &'a Fixture,
        probes: &'a dyn Probes,
        refs: &'a dyn IntegrationRefs,
    ) -> Self {
        Self {
            fixture,
            probes,
            refs,
            root: None,
            agents: agents(),
            runner: crate::runner::policy::host_policy(),
            record: None,
            clock: Fixed::default(),
            execution: RecordingRunner::default(),
            ledger: std::sync::Mutex::new(InvocationLedger::new()),
            warnings: Vec::new(),
        }
    }

    pub(in super::super) fn leak_into_the_pair(&self) {
        let id = PreflightIdentities::shell(7).expect("a probe identity");
        self.ledger
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .register(&id)
            .expect("the fixture's stray registration");
    }

    pub(in super::super) fn run(&mut self, hooks: &mut TestHooks) -> Result<Started, Refused> {
        let plan_bytes = normalized_plan();
        let no_root = self.fixture.no_root();
        let record = self
            .record
            .clone()
            .unwrap_or_else(|| record(&self.agents, self.runner.clone()));
        let request = Request {
            repo_root: &self.fixture.repo,
            repo_key: self.fixture.repo_key.clone(),
            normalized_plan: &plan_bytes,
            inputs: inputs(),
            record,
            root: self.root.unwrap_or(&no_root),
            agents: &self.agents,
            probes: self.probes,
            refs: self.refs,
            clock: &self.clock,
            runner: &self.execution,
            pair: ProbePair::grant(&self.ledger),
        };
        create_run(self.fixture.checked(), request, hooks, &mut self.warnings)
    }
}

pub(in super::super) fn names_in(dir: &Path) -> Vec<String> {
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

pub(in super::super) fn committed_first_line(public: &Path) -> Option<TopologyEvent> {
    let bytes = std::fs::read(public.join(EVENT_LOG)).ok()?;
    let end = bytes.iter().position(|byte| *byte == b'\n')?;
    serde_json::from_slice(&bytes[..end]).ok()
}

#[track_caller]
pub(in super::super) fn assert_replays_twice_to_the_next_open(fixture: &Fixture) {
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

pub(in super::super) fn marker_of(public: &Path) -> CreatingMarker {
    let text = std::fs::read_to_string(public.join(MARKER)).expect("the marker is published");
    serde_json::from_str(&text).expect("the marker parses")
}

pub(in super::super) fn owner_of(private: &Path) -> OwnerRecord {
    let text =
        std::fs::read_to_string(private.join(OWNER_RECORD)).expect("the owner record exists");
    serde_json::from_str(&text).expect("the owner record parses")
}

pub(in super::super) fn host_digest() -> String {
    crate::runner::policy::runner_policy_sha256(&crate::runner::policy::host_policy())
}

pub(in super::super) fn container_policy() -> RunnerPolicy {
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
