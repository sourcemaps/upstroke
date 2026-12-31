#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;
use crate::rundir::{EVENT_LOG, HuskDisposition, NoHooks as NoRunDirHooks, Reclaimable};
use crate::topology::effects::{
    EffectSiteId, HookPhase, Injection, InjectionMode, LockSite, RunDirSite, SubEffectPoint,
};
use crate::workspace_manager::EffectHooks;

pub(in super::super) fn plant_husk_with_a_torn_first_line(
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

pub(in super::super) const KILL_PREFIXES: &[(&str, Prefix)] = &[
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

pub(in super::super) fn drive_into_the_kill(which: &str, fixture: &Fixture) -> ! {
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

pub(in super::super) fn spawn_and_wait(
    child: &str,
    root: &Path,
    site: &str,
    ordinal: u32,
) -> Option<i32> {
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

pub(in super::super) fn expected_disposition(prefix: Prefix) -> &'static str {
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

pub(in super::super) fn describe_disposition(disposition: &HuskDisposition) -> &'static str {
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

pub(in super::super) fn write_command_start(
    fixture: &Fixture,
    selection: &crate::config::RunnerSelection,
    git_dir: &Path,
    runtime: &dyn crate::runner::container::runtime::ContainerRuntime,
) -> Result<crate::rundir::WorktreeLock, UpstrokeError> {
    let _checked =
        crate::engine::topology::prelock::check(&crate::engine::topology::prelock::PreLock {
            selection,
            runtime: Some(runtime),
            private_root: &fixture.private_root,
            ids: &Fixed::default(),
            mounts: &crate::runner::container::resolve::MountContext::unbound(),
        })?;
    crate::rundir::WorktreeLock::acquire_in(&fixture.repo, git_dir)
}

pub(in super::super) fn kill_the_creation(root: &Path, site: &str) {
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

pub(in super::super) fn census_of(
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
pub(in super::super) enum Twist {
    None,
    Folding,
    AnotherActorFirst,
    FailAfterClaim,
    ContentAfterClaim,
    RemovalFails,
}

pub(in super::super) struct RealRoot {
    pub(in super::super) manager: WorkspaceManager,
    pub(in super::super) twist: Twist,
}

impl UnpublishedRoot for RealRoot {
    fn path(&self) -> &Path {
        self.manager.execution_root()
    }

    fn remove(&self, hooks: &mut dyn EffectHooks) -> Result<bool, UpstrokeError> {
        if self.twist == Twist::RemovalFails {
            return self.manager.remove_execution_root(
                &mut ErrorAt(
                    EffectSiteId::Worktree(
                        crate::topology::effects::WorktreeSite::RemoveExecutionRoot,
                    ),
                    HookPhase::Before,
                ),
                crate::workspace_manager::RootRemoval::OfAbortedCreation,
            );
        }
        self.manager.remove_execution_root(
            hooks,
            crate::workspace_manager::RootRemoval::OfAbortedCreation,
        )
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

pub(in super::super) fn names_of(dir: &Path) -> Vec<String> {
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

pub(in super::super) fn scaffolding_only(root: &Path) -> bool {
    let mut expected: Vec<String> = SCAFFOLDING.iter().map(|name| (*name).to_owned()).collect();
    expected.sort();
    names_of(root) == expected
        && SCAFFOLDING
            .iter()
            .all(|name| names_of(&root.join(name)).is_empty())
}

pub(in super::super) fn run_over(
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
