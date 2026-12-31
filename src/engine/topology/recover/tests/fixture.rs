#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::cell::Cell;

use super::*;
use crate::engine::topology::seams::TimeSource;
use crate::ir::Plan;
use crate::rundir::{CommitRecord, CreatingMarker};
use crate::topology::events::RunStarted4;

pub(super) const RUN_ID: &str = "01KZTPR7E00000000000000001";

pub(super) const CREATOR: &str = "01KZTAAAAAAAAAAAAAAAAAAAAA";

pub(super) const RESUMER: &str = "01KZTBBBBBBBBBBBBBBBBBBBBB";

pub(super) const TS: &str = "2026-08-23T09:41:02Z";

pub(super) const IMAGE_REF: &str = "ghcr.io/example/upstroke-runner:1.4";

pub(super) const IMAGE_ID: &str =
    "sha256:1111111111111111111111111111111111111111111111111111111111111111";

pub(super) const VOLUME: &str = "upstroke-creds-claude";

pub(super) const AGENT: &str = "claude-code";

pub(super) const CREATOR_PID: u32 = 4242;

#[derive(Debug, Clone, Copy)]
pub(super) struct Frozen;

impl TimeSource for Frozen {
    fn now_rfc3339(&self) -> String {
        TS.to_owned()
    }
}

pub(super) fn fixture_tree(tag: &str) -> crate::rundir::scratch_tree::ScratchTree {
    let parent = std::env::temp_dir();
    match crate::rundir::scratch_tree::acquire(&parent, tag) {
        Ok(tree) => tree,
        Err(refusal) => panic!(
            "a scratch tree for `{tag}` under {}: {refusal:?}",
            parent.display()
        ),
    }
}

pub(super) fn mkdir(path: &Path) {
    rundir::create_public_dir(path, &mut NoHooks).expect("the run-directory funnel creates a dir");
}

pub(super) struct Fixture {
    pub(super) root: PathBuf,
    pub(super) base_sha: CommitSha,
    pub(super) repo_root: PathBuf,
    pub(super) git_dir: PathBuf,
    pub(super) private_root: PathBuf,
    pub(super) repo_key: RepoKey,
    pub(super) started: RunStarted4,
    pub(super) first_line: Vec<u8>,
    pub(super) plan: Plan,
    pub(super) resume_attempts: Cell<u32>,
    pub(super) release_bound: Cell<Duration>,
    pub(super) hold_past_bound: Cell<Option<CleanupHoldPastBound>>,
    #[cfg(unix)]
    pub(super) release_once_held: RefCell<Option<crate::workspace_manager::fixture::ParkedFork>>,
    #[cfg(unix)]
    pub(super) holder_released: Cell<Option<(u32, std::process::ExitStatus)>>,
    _tree: Option<crate::rundir::scratch_tree::ScratchTree>,
}

#[derive(Default)]
pub(super) struct Damage {
    pub(super) no_private_half: bool,
    pub(super) no_owner_record: bool,
    pub(super) owner: Option<fn(&mut OwnerRecord)>,
    pub(super) commit: Option<fn(&mut CommitRecord)>,
    pub(super) locator: Option<String>,
    pub(super) host_runner: bool,
    pub(super) extra: Vec<TopologyEventBody>,
    pub(super) open_generation: bool,
    pub(super) two_tasks: bool,
    pub(super) two_tier: bool,
    pub(super) deep_ladder: bool,
    pub(super) alternative_reviewer: bool,
    pub(super) integration_second_opinion: bool,
    pub(super) no_automatic_repairs: bool,
    pub(super) alpha_kind: Option<TaskKind>,
    pub(super) host_gate: Option<&'static str>,
    pub(super) beta_depends_on_alpha: bool,
    /// Every task's chain is the one Small rung: a merge repair's Mid floor
    /// then intersects it empty, and the repair is admitted `HumanBinding`.
    pub(super) small_only: bool,
    /// The first rung of every task and the reviewers are Codex models: [`CODEX_RUNG`],
    /// [`CODEX_PRIMARY`], [`CODEX_ALTERNATIVE`], and [`CODEX_SECOND_OPINION`] for alpha alone.
    pub(super) codex_bindings: bool,
    /// The run has probed [`CODEX`], so a question can offer it. Nothing is bound to it.
    pub(super) codex_probed: bool,
    /// The mounts the container runner records, in both records.
    pub(super) recorded_mounts: Vec<crate::topology::events::RecordedMount>,
}

impl Fixture {
    pub(super) fn manager(&self) -> crate::workspace_manager::WorkspaceManager {
        crate::workspace_manager::WorkspaceManager::derive(
            &self.repo_root,
            &self.private_root,
            &self.started.run_id,
            &self.started.incarnation.0,
        )
        .expect("the fixture's repository and private root are real directories")
    }

    pub(super) fn build(tag: &str, damage: Damage) -> Self {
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

    pub(super) fn healthy(tag: &str) -> Self {
        Self::build(tag, Damage::default())
    }

    pub(super) fn two_tasks(tag: &str) -> Self {
        Self::build(
            tag,
            Damage {
                two_tasks: true,
                ..Damage::default()
            },
        )
    }

    pub(super) fn public(&self) -> PathBuf {
        rundir::public_dir(&self.repo_root, RUN_ID)
    }

    pub(super) fn private(&self) -> PathBuf {
        self.private_root.join("runs").join(RUN_ID)
    }

    pub(super) fn log(&self) -> PathBuf {
        self.public().join(rundir::EVENT_LOG)
    }

    pub(super) fn log_bytes(&self) -> Vec<u8> {
        crate::util::read_file_bounded(&self.log()).unwrap_or_default()
    }

    pub(super) fn inputs(&self) -> FrozenInputs {
        FrozenInputs {
            plan: self.plan.clone(),
            normalized_plan_digest: self.started.normalized_plan_digest.clone(),
        }
    }

    pub(super) fn worktree_lock_file(&self) -> PathBuf {
        self.git_dir.join("upstroke-worktree.lock")
    }

    pub(super) fn derive(&self, explicit: Option<&Path>) -> Result<RootDerived, UpstrokeError> {
        RootDerived::derive_with(&self.repo_root, RUN_ID, explicit, TOPOLOGY_SCHEMA)
    }

    #[cfg(unix)]
    pub(super) fn holder_observed(&self, observation: u32) {
        crate::workspace_manager::fixture::a_wait_read_the_lease_held();
        if let Some(parked) = self.release_once_held.borrow_mut().take() {
            let status = parked.release();
            self.holder_released.set(Some((observation, status)));
        }
    }

    #[cfg(not(unix))]
    pub(super) fn holder_observed(&self, _observation: u32) {}
}

impl Fixture {
    pub(super) fn adopted_by_a_kill_child(
        root: PathBuf,
        plan: Plan,
    ) -> std::mem::ManuallyDrop<Self> {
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

pub(super) struct Predecessor {
    pub(super) root: PathBuf,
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

pub(super) struct PlantedHusk {
    pub(super) public: PathBuf,
    pub(super) private: PathBuf,
}

pub(super) fn plant_husk(fixture: &Fixture, run_id: &str, committed: bool) -> PlantedHusk {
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

pub(super) fn tree_bytes(root: &Path) -> std::collections::BTreeMap<PathBuf, Vec<u8>> {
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

pub(super) fn event_kinds(log: &[u8]) -> Vec<String> {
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

pub(super) fn canonical(path: &Path) -> String {
    std::fs::canonicalize(path)
        .unwrap_or_else(|_| path.to_path_buf())
        .display()
        .to_string()
}

pub(super) fn event(body: TopologyEventBody) -> TopologyEvent {
    TopologyEvent {
        ts: TS.to_owned(),
        body,
    }
}

pub(super) fn observation_export_env() -> Vec<(String, String)> {
    crate::util::test_ambient::env_var(crate::observations::OBSERVATIONS_ENV)
        .ok()
        .map(|dir| vec![(crate::observations::OBSERVATIONS_ENV.to_owned(), dir)])
        .unwrap_or_default()
}
