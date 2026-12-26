use super::*;
use crate::events::{BindingSummary, ChainSummary, GateSummary};
use crate::ir::Tier;
use crate::workspace_manager::EffectHooks;

#[test]
fn the_fake_refs_refuse_a_null_new_value_as_the_real_primitive_does() {
    let refs = FakeRefs::empty();
    let mut hooks = TestHooks::new();
    let null = "0".repeat(40);
    let error = refs
        .create_zero_old(hooks.effects(), "refs/heads/upstroke/run-1", &null)
        .expect_err("the double refuses a null new value");
    assert!(
        error.to_string().contains("null object id"),
        "the refusal must name its reason: {error}"
    );
    assert_eq!(refs.created(), Vec::<(String, String)>::new());
    assert_eq!(
        refs.direct_target("refs/heads/upstroke/run-1")
            .expect("read"),
        None
    );
}

#[test]
fn ensure_integration_ref_refuses_a_null_base_whether_the_ref_is_absent_or_at_it() {
    let null = "0".repeat(40);
    let refname = "refs/heads/upstroke/run-1";
    let mut hooks = TestHooks::new();

    let refs = FakeRefs::empty();
    let error = ensure_integration_ref(&refs, hooks.effects(), refname, &null)
        .expect_err("a null base is refused on an absent ref");
    assert!(
        error.to_string().contains("null object id"),
        "the refusal must name its reason: {error}"
    );
    assert_eq!(refs.created(), Vec::<(String, String)>::new());
    assert_eq!(refs.direct_target(refname).expect("read"), None);

    let refs = FakeRefs::at(&null);
    let error = ensure_integration_ref(&refs, hooks.effects(), refname, &null)
        .expect_err("a ref at the null id is not adopted as the base");
    assert!(
        error.to_string().contains("null object id"),
        "the refusal must name its reason: {error}"
    );
    assert_eq!(refs.created(), Vec::<(String, String)>::new());
}

#[test]
fn the_publication_prefixes_run_in_the_packets_order() {
    let fixture = Fixture::new("happy");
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

    assert_eq!(started.run_id(), RUN_ID);
    let calls = probes.calls();
    assert_eq!(calls.len(), 2, "{calls:?}");
    assert!(calls[0].starts_with("shell "), "{calls:?}");
    assert_eq!(calls[1], format!("agent {AGENT}"));
    assert_eq!(
        started.run_started().probed_agents,
        agents(),
        "`run_started` records the agents pre-flight actually probed"
    );

    assert!(fixture.public().join(PLAN).is_file(), "P5 wrote the plan");
    assert!(
        fixture.private().join(COMMIT_RECORD).is_file(),
        "P5b published the commit record"
    );
    assert_eq!(
        crate::rundir::classify_run_dir(&fixture.public()),
        crate::rundir::RunDirClass::Committed,
        "P6 made `run_started` durable"
    );
    assert!(
        !fixture.public().join(MARKER).exists(),
        "P7 removed the marker"
    );
    assert_eq!(
        refs.created(),
        vec![(INTEGRATION_REF.to_owned(), BASE_SHA.to_owned())],
        "P8 created the integration ref zero-old at the recorded base"
    );

    let private = names_in(&fixture.private());
    assert!(private.contains(&OWNER_RECORD.to_owned()), "{private:?}");
    for name in [
        "transcripts",
        "reviews",
        "settings",
        "gates",
        "gate-worktrees",
    ] {
        assert!(private.contains(&name.to_owned()), "{private:?}");
    }

    assert_eq!(
        started.event().body.kind(),
        "run_started",
        "the event the fold applied is the one P6 appended"
    );
    assert_eq!(
        started.paths().public,
        fixture.public(),
        "both halves are the ones the witness carried"
    );
    assert_eq!(started.paths().private, fixture.private());
    assert!(
        !started.fold().is_poisoned(),
        "a run that started must not hand back a poisoned fold"
    );

    const PUBLICATION_ORDER: &[EffectSiteId] = &[
        EffectSiteId::RunDir(RunDirSite::CreatePublicDir),
        EffectSiteId::RunDir(RunDirSite::StageMarker),
        EffectSiteId::RunDir(RunDirSite::PublishMarker),
        EffectSiteId::Lock(LockSite::AcquireRun),
        EffectSiteId::RunDir(RunDirSite::CreatePrivateDir),
        EffectSiteId::RunDir(RunDirSite::StageOwnerRecord),
        EffectSiteId::RunDir(RunDirSite::PublishOwnerRecord),
        EffectSiteId::RunDir(RunDirSite::WritePlan),
        EffectSiteId::Event(EventSite::OpenLog),
        EffectSiteId::RunDir(RunDirSite::StageCommitRecord),
        EffectSiteId::RunDir(RunDirSite::PublishCommitRecord),
        EffectSiteId::Event(EventSite::AppendFirst),
        EffectSiteId::RunDir(RunDirSite::RemoveMarker),
    ];
    assert_eq!(
        hooks.first_execution_order(PUBLICATION_ORDER),
        PUBLICATION_ORDER,
        "the publication sites did not execute in `run_creation`'s order"
    );

    let mut started = started;
    assert_eq!(
        started.log().opened_at(),
        EventSite::OpenLog,
        "the append handle is the schema-4 one P5 opened, not a legacy handle"
    );
    let (paths, lock, log, fold, event) = started.into_parts();
    assert_eq!(paths.public, fixture.public());
    assert_eq!(log.path(), fixture.public().join(EVENT_LOG));
    assert!(!fold.is_poisoned());
    assert_eq!(event.body.kind(), "run_started");
    drop(lock);
}

#[test]
fn run_started_records_runner_policy_resolved_before_worktree_lock() {
    let fixture = Fixture::new("policy");
    let resolved = crate::runner::policy::host_policy();
    let digest = crate::runner::policy::runner_policy_sha256(&resolved);
    let probes = RecordingProbes::new(&digest);
    let refs = FakeRefs::empty();
    let mut hooks = TestHooks::new();
    let mut driver = Driver::new(&fixture, &probes, &refs);
    driver.runner = container_policy();
    assert_ne!(driver.runner, resolved);

    hooks.faults().arm_phase(
        EffectSiteId::RunDir(RunDirSite::RemoveMarker),
        HookPhase::Before,
        Injection::Error,
    );
    let refused = driver.run(&mut hooks).expect_err("P7 was made to fail");
    assert_eq!(refused.reached, Prefix::P6);

    let marker = marker_of(&fixture.public());
    assert_eq!(
        marker.runner_policy_sha256, digest,
        "P1's marker carries the digest of the policy resolved before the lock"
    );
    let owner = owner_of(&fixture.private());
    assert_eq!(owner.runner, resolved, "P3b records it in full");
    let event = committed_first_line(&fixture.public()).expect("run_started is committed");
    let TopologyEventBody::RunStarted { data } = event.body else {
        panic!("the first line is not `run_started`");
    };
    assert_eq!(data.runner, resolved, "P6 records the same record");
    assert_eq!(
        crate::runner::policy::runner_policy_sha256(&data.runner),
        marker.runner_policy_sha256,
        "and the marker's digest is that record's"
    );
    assert_eq!(data.incarnation.0, INCARNATION);
    assert_eq!(data.run_id, RUN_ID);
    assert_eq!(
        data.private_dir,
        fixture.private().to_string_lossy(),
        "the recorded locator is the authorized one, not the caller's"
    );
}

#[cfg(unix)]
#[test]
fn a_run_with_configured_mounts_records_one_runner_in_its_marker_owner_record_and_run_started() {
    use crate::runner::container::resolve::MountContext;
    use crate::runner::policy::{canonical_bytes, runner_policy_sha256};

    let fixture = Fixture::new("mounted-record");
    create_private_dir(&fixture.repo.join(".git"), &mut NoRunDirHooks)
        .expect("the repository's .git");
    let shared = fixture.root.join("operator-shared");
    create_private_dir(&shared, &mut NoRunDirHooks).expect("an operator directory");
    let selection = crate::config::RunnerSelection {
        mounts: vec![crate::config::RunnerMount {
            source: shared.clone(),
            target: "/data".to_owned(),
            read_only: true,
        }],
        ..container_selection()
    };
    let runtime = container_runtime();
    let context = MountContext::bind_with(
        &fixture.repo,
        crate::runner::container::resolve::fixtures::plain_checkout(&fixture.repo.join(".git")),
        &fixture.private_root,
        &[],
    )
    .expect("the fixture binds a mount context");
    let checked = super::super::super::prelock::check(&super::super::super::prelock::PreLock {
        selection: &selection,
        runtime: Some(&runtime),
        private_root: &fixture.private_root,
        ids: &Fixed::default(),
        mounts: &context,
    })
    .expect("the mounted container policy resolves before the lock");
    let policy = checked.runner_policy().clone();
    assert_eq!(
        policy
            .mounts
            .iter()
            .map(|mount| (mount.source.clone(), mount.target.as_str(), mount.read_only))
            .collect::<Vec<_>>(),
        vec![(
            std::fs::canonicalize(&shared)
                .expect("canonical")
                .to_str()
                .expect("utf-8")
                .to_owned(),
            "/data",
            true
        )]
    );
    let digest = runner_policy_sha256(&policy);
    assert_eq!(checked.runner_policy_sha256(), digest);
    assert!(canonical_bytes(&policy).starts_with(b"25:upstroke.runner-policy.v2;"));

    let probes = RecordingProbes::new(&digest);
    let refs = FakeRefs::empty();
    let mut hooks = TestHooks::new();
    hooks.faults().arm_phase(
        EffectSiteId::RunDir(RunDirSite::RemoveMarker),
        HookPhase::Before,
        Injection::Error,
    );
    let execution = RecordingRunner::default();
    let ledger = std::sync::Mutex::new(InvocationLedger::new());
    let plan_bytes = normalized_plan();
    let clock = Fixed::default();
    let agents = agents();
    let no_root = fixture.no_root();
    let request = Request {
        repo_root: &fixture.repo,
        repo_key: fixture.repo_key.clone(),
        normalized_plan: &plan_bytes,
        inputs: inputs(),
        record: record(&agents, policy.clone()),
        root: &no_root,
        agents: &agents,
        probes: &probes,
        refs: &refs,
        clock: &clock,
        runner: &execution,
        pair: ProbePair::grant(&ledger),
    };
    let mut warnings = Vec::new();
    let refused =
        create_run(checked, request, &mut hooks, &mut warnings).expect_err("P7 was made to fail");
    assert_eq!(refused.reached, Prefix::P6);

    let marker = marker_of(&fixture.public());
    assert_eq!(
        marker.runner_policy_sha256, digest,
        "the marker carries the v2 digest of the mounted record"
    );
    let owner = owner_of(&fixture.private());
    assert_eq!(owner.runner, policy, "owner.json records the mounts");
    let event = committed_first_line(&fixture.public()).expect("run_started is committed");
    let TopologyEventBody::RunStarted { data } = event.body else {
        panic!("the first line is not `run_started`");
    };
    assert_eq!(data.runner, policy, "run_started records the same mounts");
    assert_eq!(
        runner_policy_sha256(&data.runner),
        marker.runner_policy_sha256,
        "and the marker's digest is that record's"
    );
}

/// An execution root at `path`, where `folds` says whether case folds. Only if `made` says so does
/// `create` make the folder and `remove` take it away again, as a real run does.
struct RootAt {
    path: PathBuf,
    folds: bool,
    made: bool,
}

impl UnpublishedRoot for RootAt {
    fn path(&self) -> &Path {
        &self.path
    }

    fn remove(&self, _hooks: &mut dyn EffectHooks) -> Result<bool, UpstrokeError> {
        if self.made {
            crate::workspace_manager::fixture::remove_dir(&self.path);
        }
        Ok(self.made)
    }
}

impl RootCreation for RootAt {
    fn create(&self, _hooks: &mut dyn EffectHooks) -> Result<(), FreshRootFailure> {
        if self.made {
            crate::workspace_manager::fixture::create_dir(&self.path);
        }
        Ok(())
    }

    fn case_fold(&self, _warnings: &mut Vec<String>) -> bool {
        self.folds
    }
}

/// A folder that no Antigravity worker's settings close. Nothing need be there.
fn open_folder() -> PathBuf {
    PathBuf::from(if cfg!(windows) {
        r"C:\upstroke\runs"
    } else {
        "/upstroke/runs"
    })
}

/// A new folder in the system's temporary folder, whose path is spelled as the system spells it,
/// links and short names included. The guard removes it, also when an assertion fails.
fn temporary_folder() -> crate::rundir::scratch_tree::ScratchTree {
    crate::rundir::scratch_tree::acquire(&std::env::temp_dir(), "worker-checkouts")
        .expect("a folder in the temporary folder")
}

/// A gate that runs `cmd`.
fn gate(cmd: &str) -> GateSummary {
    GateSummary {
        name: "checks".to_owned(),
        cmd: cmd.to_owned(),
        timeout: std::time::Duration::from_secs(60),
        shell: crate::gates::ShellKind::native(),
    }
}

#[test]
fn a_run_is_refused_early_only_if_a_task_could_go_to_an_antigravity_worker_that_could_not_edit() {
    let chain = |task: &str, agents: Option<&[&str]>| {
        let tiers = [Tier::Small, Tier::Mid, Tier::Frontier];
        let bindings = agents.map(|agents| {
            let bound = tiers
                .iter()
                .zip(agents)
                .map(|(tier, agent)| BindingSummary {
                    tier: *tier,
                    agent: (*agent).to_owned(),
                    model: "a-model".to_owned(),
                    pinned: false,
                });
            bound.collect()
        });
        ChainSummary {
            task: task.to_owned(),
            tiers: tiers.to_vec(),
            attempts_per: 1,
            bindings,
        }
    };
    let (open, temporary) = (open_folder(), temporary_folder());
    let spelled = "another spelling, such as `.Agents`, may name a folder";
    let around = "its checkout would lie in `";
    let unnamed = "no rule can name that path, because it is not absolute or not UTF-8";
    let unruled = "cannot be allowed to an antigravity agent: a blank one, or one that holds";
    for (chains, worker) in [
        (
            vec![chain("alpha", Some(&["antigravity", AGENT]))],
            Some("task `alpha` cannot run at tier `small`: "),
        ),
        (
            vec![
                chain("alpha", Some(&[AGENT])),
                chain("beta", Some(&[AGENT, SECOND_AGENT, "antigravity"])),
            ],
            Some("task `beta` cannot run at tier `frontier`: "),
        ),
        (vec![chain("alpha", Some(&[AGENT, SECOND_AGENT]))], None),
        (vec![chain("alpha", None)], None),
        (Vec::new(), None),
    ] {
        for (spellings, checkouts, on_the_host, last_gate, closed) in [
            (true, &*open, false, "make lint", Some(spelled)),
            (true, &*open, true, "make lint", Some(spelled)),
            (false, temporary.path(), true, "make lint", Some(around)),
            (false, temporary.path(), false, "make lint", None),
            (false, &*open, true, "make lint", None),
            (false, &*open, false, "make lint", None),
            (false, Path::new("runs"), true, "make lint", Some(unnamed)),
            (false, Path::new("runs"), false, "make lint", Some(unnamed)),
            (false, &*open, true, " ", Some(unruled)),
            (false, &*open, false, "cargo *", Some(unruled)),
            (false, &*open, true, "echo )", Some(unruled)),
            (false, &*open, false, "make\nlint", Some(unruled)),
            (false, &*open, true, "make\rlint", Some(unruled)),
        ] {
            let answer = provision::refuse_antigravity_workers(
                &chains,
                &[gate("cargo test"), gate(last_gate)],
                spellings,
                checkouts,
                on_the_host,
            );
            match (worker, closed, answer) {
                (Some(worker), Some(closed), Err(UpstrokeError::Refused { message })) => {
                    let why = message.strip_prefix(worker);
                    assert!(why.is_some_and(|why| why.contains(closed)), "{message}");
                }
                (None, _, Ok(())) | (_, None, Ok(())) => {}
                (_, _, answer) => panic!("{worker:?}, {closed:?}: {answer:?}"),
            }
        }
    }
}

/// Creates a run whose only task goes to an Antigravity worker, with its execution root at `root`
/// and one gate, `gate_cmd`, up to the shell's probe, which refuses. Returns that refusal and the
/// probes that were asked for.
fn created_for_an_antigravity_worker(
    fixture: &Fixture,
    checked: PreLockChecked,
    root: &RootAt,
    gate_cmd: &str,
) -> (Refused, Vec<String>) {
    let policy = checked.runner_policy().clone();
    let mut probes = RecordingProbes::new(checked.runner_policy_sha256());
    probes.refuse_shell = true;
    let refs = FakeRefs::empty();
    let mut hooks = TestHooks::new();
    let execution = RecordingRunner::default();
    let ledger = std::sync::Mutex::new(InvocationLedger::new());
    let plan_bytes = normalized_plan();
    let clock = Fixed::default();
    let agents = agents();
    let mut record = record(&agents, policy);
    for binding in record.chains[0].bindings.iter_mut().flatten() {
        "antigravity".clone_into(&mut binding.agent);
    }
    record.gate_cmds = vec![gate(gate_cmd)];
    let request = Request {
        repo_root: &fixture.repo,
        repo_key: fixture.repo_key.clone(),
        normalized_plan: &plan_bytes,
        inputs: inputs(),
        record,
        root,
        agents: &agents,
        probes: &probes,
        refs: &refs,
        clock: &clock,
        runner: &execution,
        pair: ProbePair::grant(&ledger),
    };
    let refused = create_run(checked, request, &mut hooks, &mut Vec::new())
        .expect_err("the shell's probe refuses at the latest");
    assert!(
        matches!(*refused.disposition, Disposition::BothHalvesRemoved { .. }),
        "{:?}",
        refused.disposition
    );
    assert!(!fixture.private().exists() && !fixture.public().exists());
    assert_eq!(refs.created(), Vec::<(String, String)>::new());
    (refused, probes.calls())
}

#[test]
fn a_run_whose_antigravity_worker_could_not_edit_is_refused_before_any_probe() {
    let temporary = temporary_folder();
    for (tag, path, folds, gate_cmd, why) in [
        (
            "worker-in-temporary",
            temporary.path().join("runs"),
            false,
            "cargo test",
            Some("its checkout would lie in `"),
        ),
        (
            "worker-where-case-folds",
            open_folder(),
            true,
            "cargo test",
            Some("another spelling, such as `.Agents`, may name a folder"),
        ),
        (
            "worker-with-a-gate-no-rule-allows",
            open_folder(),
            false,
            "cargo *",
            Some("the gate command \"cargo *\" cannot be allowed to an antigravity agent"),
        ),
        (
            "worker-that-can-edit",
            open_folder(),
            false,
            "cargo test",
            None,
        ),
    ] {
        let why = if cfg!(windows) {
            Some("another spelling, such as `.Agents`, may name a folder")
        } else {
            why
        };
        let fixture = Fixture::new(tag);
        let made = path.starts_with(temporary.path());
        let root = RootAt { path, folds, made };
        let (refused, probes) =
            created_for_an_antigravity_worker(&fixture, fixture.checked(), &root, gate_cmd);
        let reached = refused.reached;
        let message = refused.into_error().to_string();
        if let Some(why) = why {
            assert_eq!(
                (reached, probes.len()),
                (Prefix::P3c, 0),
                "{tag}: {message}"
            );
            assert!(
                message.contains("task `alpha` cannot run at tier `small`: ")
                    && message.contains(why),
                "{tag}: {message}"
            );
        } else {
            assert_eq!(probes.len(), 1, "{tag}: {message}");
        }
    }
}

/// The checks before the lock of a container run in `fixture`'s repository.
#[cfg(unix)]
fn checked_in_a_container(fixture: &Fixture) -> PreLockChecked {
    use crate::runner::container::resolve::MountContext;

    create_private_dir(&fixture.repo.join(".git"), &mut NoRunDirHooks)
        .expect("the repository's .git");
    let selection = container_selection();
    let runtime = container_runtime();
    let context = MountContext::bind_with(
        &fixture.repo,
        crate::runner::container::resolve::fixtures::plain_checkout(&fixture.repo.join(".git")),
        &fixture.private_root,
        &[],
    )
    .expect("the fixture binds a mount context");
    super::super::super::prelock::check(&super::super::super::prelock::PreLock {
        selection: &selection,
        runtime: Some(&runtime),
        private_root: &fixture.private_root,
        ids: &Fixed::default(),
        mounts: &context,
    })
    .expect("the container policy resolves before the lock")
}

#[cfg(unix)]
#[test]
fn a_container_run_with_an_antigravity_worker_may_keep_its_checkouts_in_a_temporary_folder() {
    let fixture = Fixture::new("worker-in-container");
    let checked = checked_in_a_container(&fixture);
    let temporary = temporary_folder();
    let root = RootAt {
        path: temporary.path().join("runs"),
        folds: false,
        made: true,
    };
    let (refused, probes) =
        created_for_an_antigravity_worker(&fixture, checked, &root, "cargo test");
    assert_eq!(probes.len(), 1, "{:?}", refused.into_error());
}

#[cfg(unix)]
#[test]
fn a_container_run_with_an_antigravity_worker_is_refused_before_any_probe_if_no_rule_can_be_written()
 {
    for (tag, path, gate_cmd, why) in [
        (
            "container-root-without-a-rule",
            PathBuf::from("runs"),
            "cargo test",
            "no rule can name that path",
        ),
        (
            "container-gate-without-a-rule",
            open_folder(),
            "echo )",
            "the gate command \"echo )\" cannot be allowed to an antigravity agent",
        ),
    ] {
        let fixture = Fixture::new(tag);
        let checked = checked_in_a_container(&fixture);
        let root = RootAt {
            path,
            folds: false,
            made: false,
        };
        let (refused, probes) =
            created_for_an_antigravity_worker(&fixture, checked, &root, gate_cmd);
        let reached = refused.reached;
        let message = refused.into_error().to_string();
        assert_eq!(
            (reached, probes.len()),
            (Prefix::P3c, 0),
            "{tag}: {message}"
        );
        assert!(message.contains(why), "{tag}: {message}");
    }
}

#[test]
fn creator_error_before_commit_record_removes_both_halves() {
    for (tag, site, phase) in [
        ("plan", RunDirSite::WritePlan, HookPhase::Before),
        ("stage", RunDirSite::StageCommitRecord, HookPhase::Before),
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
            .expect_err("the step was made to fail");

        assert!(
            matches!(*refused.disposition, Disposition::BothHalvesRemoved { .. }),
            "{tag}: {:?}",
            refused.disposition
        );
        assert!(
            !fixture.private().exists(),
            "{tag}: the private half survived"
        );
        assert!(
            !fixture.public().exists(),
            "{tag}: the public half survived"
        );
        assert!(
            hooks.observed(
                EffectSiteId::RunDir(RunDirSite::RemovePrivateHusk),
                HookPhase::Before
            ),
            "{tag}: the private half was removed outside the proof-token funnel"
        );
        assert!(
            hooks.observed(
                EffectSiteId::RunDir(RunDirSite::RemovePublicHusk),
                HookPhase::Before
            ),
            "{tag}: the public half was removed outside its funnel"
        );
        assert!(
            hooks.observed(EffectSiteId::Lock(LockSite::Release), HookPhase::Before),
            "{tag}: the run lock was not released through `Lock.Release` before the \
             directory holding `run.lock` was removed"
        );
    }
}

#[test]
fn failing_preflight_probe_at_p4_removes_both_halves() {
    let fixture = Fixture::new("probe-agent");
    let mut probes = RecordingProbes::new(&host_digest());
    probes.refuse_agent = Some(AGENT.to_owned());
    let refs = FakeRefs::empty();
    let mut hooks = TestHooks::new();
    let mut driver = Driver::new(&fixture, &probes, &refs);
    let refused = driver.run(&mut hooks).expect_err("the agent probe refused");
    assert!(
        matches!(*refused.disposition, Disposition::BothHalvesRemoved { .. }),
        "{:?}",
        refused.disposition
    );
    assert!(!fixture.private().exists());
    assert!(!fixture.public().exists());
    assert_eq!(probes.calls().len(), 2, "{:?}", probes.calls());

    let fixture = Fixture::new("probe-shell");
    let mut probes = RecordingProbes::new(&host_digest());
    probes.refuse_shell = true;
    let refs = FakeRefs::empty();
    let mut hooks = TestHooks::new();
    let mut driver = Driver::new(&fixture, &probes, &refs);
    let refused = driver.run(&mut hooks).expect_err("the shell probe refused");
    assert!(
        matches!(*refused.disposition, Disposition::BothHalvesRemoved { .. }),
        "{:?}",
        refused.disposition
    );
    assert_eq!(
        probes.calls().len(),
        1,
        "an agent was probed after the shell probe failed: {:?}",
        probes.calls()
    );
    assert!(!fixture.public().exists());
}

#[test]
fn commit_record_rename_error_with_record_absent_removes_both_halves() {
    let fixture = Fixture::new("p5b-absent");
    let probes = RecordingProbes::new(&host_digest());
    let refs = FakeRefs::empty();
    let mut hooks = TestHooks::new();
    hooks.faults().arm_phase(
        EffectSiteId::RunDir(RunDirSite::PublishCommitRecord),
        HookPhase::Before,
        Injection::Error,
    );
    let mut driver = Driver::new(&fixture, &probes, &refs);
    let refused = driver.run(&mut hooks).expect_err("P5b was made to fail");

    assert!(
        matches!(*refused.disposition, Disposition::BothHalvesRemoved { .. }),
        "{:?}",
        refused.disposition
    );
    assert!(!fixture.private().exists());
    assert!(!fixture.public().exists());
}

#[test]
fn commit_record_rename_error_with_record_present_treated_as_published_removes_nothing() {
    let fixture = Fixture::new("p5b-present");
    let probes = RecordingProbes::new(&host_digest());
    let refs = FakeRefs::empty();
    let mut hooks = TestHooks::new();
    hooks.faults().arm_phase(
        EffectSiteId::RunDir(RunDirSite::PublishCommitRecord),
        HookPhase::After,
        Injection::Error,
    );
    let mut driver = Driver::new(&fixture, &probes, &refs);
    let refused = driver
        .run(&mut hooks)
        .expect_err("P5b was made to fail after the rename");

    assert!(
        fixture.private().join(COMMIT_RECORD).is_file(),
        "the rename landed, which is what `After` means"
    );
    assert!(
        matches!(
            *refused.disposition,
            Disposition::PossiblyCommitted {
                undecidable: None,
                ..
            }
        ),
        "the stat found the record, so `undecidable` must be `None`: {:?}",
        refused.disposition
    );
    assert!(!refused.disposition.removed_anything());
    assert!(fixture.private().is_dir(), "the private half was deleted");
    assert!(fixture.public().is_dir(), "the public half was deleted");
    assert!(
        !hooks.observed(
            EffectSiteId::RunDir(RunDirSite::RemovePrivateHusk),
            HookPhase::Before
        ),
        "the private-half removal funnel was entered past the deletion boundary"
    );
    assert!(
        hooks.observed(EffectSiteId::Lock(LockSite::Release), HookPhase::Before),
        "the run lock was not released through `Lock.Release` on the possibly \
         committed answer — the answer whose whole point is a husk the next \
         census reports rather than skips"
    );
}

#[test]
fn creator_error_after_commit_record_present_removes_nothing_and_reports_possibly_committed() {
    let fixture = Fixture::new("p5b-report");
    let probes = RecordingProbes::new(&host_digest());
    let refs = FakeRefs::empty();
    let mut hooks = TestHooks::new();
    hooks.faults().arm_phase(
        EffectSiteId::RunDir(RunDirSite::PublishCommitRecord),
        HookPhase::After,
        Injection::Error,
    );
    let mut driver = Driver::new(&fixture, &probes, &refs);
    let refused = driver
        .run(&mut hooks)
        .expect_err("P5b was made to fail after the rename");
    let reached = refused.reached;
    let sentence = refused.into_error().to_string();

    assert_eq!(reached, Prefix::P5);
    assert!(
        sentence.contains("possibly") || sentence.contains("may have committed"),
        "the operator is not told the run may have committed: {sentence}"
    );
    assert!(
        sentence.contains("nothing was deleted"),
        "the operator is not told nothing was deleted: {sentence}"
    );

    let husk = fixture.husk();
    assert!(
        matches!(
            husk.disposition,
            HuskDisposition::Retained(RetainReason::PossiblyCommitted)
        ),
        "the census disagrees with the creator: {:?}",
        husk.disposition
    );
}

#[test]
fn a_failed_private_half_removal_keeps_the_public_half_that_names_it() {
    for (tag, phase, private_survives, plant_partial, census) in [
        (
            "rm-private-before",
            HookPhase::Before,
            true,
            false,
            "both-halves",
        ),
        (
            "rm-private-after",
            HookPhase::After,
            false,
            false,
            "public-only:target-absent",
        ),
        (
            "rm-private-partial",
            HookPhase::After,
            false,
            true,
            "retained:owner-record-missing",
        ),
    ] {
        let fixture = Fixture::new(tag);
        let probes = RecordingProbes::new(&host_digest());
        let refs = FakeRefs::empty();
        let mut hooks = TestHooks::new();
        hooks
            .faults()
            .arm_phase(
                EffectSiteId::RunDir(RunDirSite::WritePlan),
                HookPhase::Before,
                Injection::Error,
            )
            .arm_phase(
                EffectSiteId::RunDir(RunDirSite::RemovePrivateHusk),
                phase,
                Injection::Error,
            );
        let mut driver = Driver::new(&fixture, &probes, &refs);
        let refused = driver.run(&mut hooks).expect_err("P5 was made to fail");
        assert_eq!(refused.reached, Prefix::P4, "{tag}");

        assert!(
            hooks.observed(
                EffectSiteId::RunDir(RunDirSite::RemovePrivateHusk),
                HookPhase::Before
            ),
            "{tag}: the proof-token funnel was never entered, so the arming \
             tested nothing"
        );
        assert!(
            !hooks.observed(
                EffectSiteId::RunDir(RunDirSite::RemovePublicHusk),
                HookPhase::Before
            ),
            "{tag}: the public half was removed after the private removal \
             failed, which orphans the private half permanently"
        );
        assert!(fixture.public().is_dir(), "{tag}: the public half is gone");
        assert!(
            fixture.public().join(MARKER).is_file(),
            "{tag}: the marker that is the private half's only locator is gone"
        );
        assert_eq!(
            fixture.private().is_dir(),
            private_survives,
            "{tag}: the private half is not in the state this window leaves it in"
        );
        assert!(
            hooks.observed(EffectSiteId::Lock(LockSite::Release), HookPhase::Before),
            "{tag}: the run lock was not released through `Lock.Release`"
        );

        let Disposition::PrivateHalfRemovalFailed {
            ref private,
            ref public,
            ref detail,
        } = *refused.disposition
        else {
            panic!("{tag}: {:?}", refused.disposition);
        };
        assert_eq!(private, &fixture.private(), "{tag}");
        assert_eq!(public, &fixture.public(), "{tag}");
        assert!(!detail.is_empty(), "{tag}: the removal error was dropped");
        assert!(
            !refused.disposition.removed_anything(),
            "{tag}: a removal that returned an error claims a reclaim completed"
        );
        assert!(
            !refused.disposition.removed_the_private_half(),
            "{tag}: a removal that returned an error claims the half is gone"
        );
        assert!(
            refused.disposition.may_have_removed_the_private_half(),
            "{tag}: a removal that may have emptied the tree reports it untouched"
        );
        let public_only = Disposition::PublicHalfRemoved(UnboundShape::Bare);
        assert_ne!(
            (
                refused.disposition.removed_anything(),
                refused.disposition.removed_the_private_half(),
                refused.disposition.may_have_removed_the_private_half(),
            ),
            (
                public_only.removed_anything(),
                public_only.removed_the_private_half(),
                public_only.may_have_removed_the_private_half(),
            ),
            "{tag}: the arm whose public half is deliberately on disk answers \
             every predicate exactly as the arm whose public half is gone"
        );
        let sentence = refused.disposition.describe();
        assert!(
            sentence.contains("could not be removed"),
            "{tag}: {sentence}"
        );
        assert!(
            !sentence.contains("owner record"),
            "{tag}: the report names a condition nobody observed: {sentence}"
        );
        assert!(
            !sentence.contains("both halves are retained"),
            "{tag}: the report claims a retention that removed something: {sentence}"
        );
        if private_survives {
            assert!(
                fixture.private().join(OWNER_RECORD).is_file(),
                "{tag}: the owner record the proof read is missing, which would \
                 make `OwnerRecordMissing` true after all"
            );
        }

        if plant_partial {
            create_private_dir(&fixture.private(), &mut NoRunDirHooks)
                .expect("the partially-removed private directory");
            assert!(
                !fixture.private().join(OWNER_RECORD).exists(),
                "{tag}: the planted shape must have lost its records, or it is \
                 the first window with extra steps"
            );
            assert_eq!(
                std::fs::read_dir(fixture.private())
                    .expect("the planted directory reads")
                    .count(),
                0,
                "{tag}: the planted directory is not empty"
            );
        }

        assert_eq!(
            describe_disposition(&fixture.husk().disposition),
            census,
            "{tag}: the shape left behind is not one the next census finishes \
             ({:?})",
            fixture.husk().disposition
        );
        assert!(
            fixture.public().join(MARKER).is_file(),
            "{tag}: the locator the next census needs is gone"
        );
    }
}

#[test]
fn a_failed_public_half_removal_is_best_effort_and_converges() {
    for (tag, phase, public_survives) in [
        ("rm-public-after", HookPhase::After, false),
        ("rm-public-before", HookPhase::Before, true),
    ] {
        let fixture = Fixture::new(tag);
        let probes = RecordingProbes::new(&host_digest());
        let refs = FakeRefs::empty();
        let mut hooks = TestHooks::new();
        hooks
            .faults()
            .arm_phase(
                EffectSiteId::RunDir(RunDirSite::WritePlan),
                HookPhase::Before,
                Injection::Error,
            )
            .arm_phase(
                EffectSiteId::RunDir(RunDirSite::RemovePublicHusk),
                phase,
                Injection::Error,
            );
        let mut driver = Driver::new(&fixture, &probes, &refs);
        let refused = driver.run(&mut hooks).expect_err("P5 was made to fail");

        assert!(
            hooks.observed(
                EffectSiteId::RunDir(RunDirSite::RemovePublicHusk),
                HookPhase::Before
            ),
            "{tag}: the public removal funnel was never entered"
        );
        assert!(
            !fixture.private().exists(),
            "{tag}: the private half survived a removal that succeeded"
        );
        assert_eq!(
            fixture.public().is_dir(),
            public_survives,
            "{tag}: the public half is not in the state this window leaves it in"
        );
        assert!(
            matches!(*refused.disposition, Disposition::BothHalvesRemoved { .. }),
            "{tag}: {:?}",
            refused.disposition
        );
        let sentence = refused.into_error().to_string();
        assert!(
            sentence.contains(RunDirSite::WritePlan.name()),
            "{tag}: the refusal does not name the step that stopped the run: \
             {sentence}"
        );
        assert!(
            !sentence.contains(RunDirSite::RemovePublicHusk.name()),
            "{tag}: a best-effort cleanup's error was reported over the error \
             that stopped the run: {sentence}"
        );
        let enumerated = crate::rundir::run_dir_names(&fixture.repo);
        if public_survives {
            assert_eq!(
                enumerated,
                vec![RUN_ID.to_owned()],
                "{tag}: the surviving husk is invisible to the census's own walk"
            );
            assert_eq!(
                describe_disposition(&fixture.husk().disposition),
                "public-only:target-absent",
                "{tag}: {:?}",
                fixture.husk().disposition
            );
        } else {
            assert!(
                enumerated.is_empty(),
                "{tag}: the public half survived a removal that succeeded: \
                 {enumerated:?}"
            );
        }
    }
}

#[test]
fn create_public_dir_failing_creates_no_run_directory_and_removes_nothing() {
    let fixture = Fixture::new("p0-none");
    let probes = RecordingProbes::new(&host_digest());
    let refs = FakeRefs::empty();
    let mut hooks = TestHooks::new();
    hooks.faults().arm_phase(
        EffectSiteId::RunDir(RunDirSite::CreatePublicDir),
        HookPhase::Before,
        Injection::Error,
    );
    let mut driver = Driver::new(&fixture, &probes, &refs);
    let refused = driver.run(&mut hooks).expect_err("P0 was made to fail");

    assert_eq!(refused.reached, Prefix::Nothing);
    assert!(
        matches!(*refused.disposition, Disposition::NothingCreated),
        "{:?}",
        refused.disposition
    );
    assert!(!refused.disposition.removed_anything());
    assert!(!refused.disposition.removed_the_private_half());
    assert!(
        !fixture.public().exists(),
        "P0 was made to fail and a run directory exists anyway"
    );
    assert!(
        !fixture.private().exists(),
        "nothing private is created before P3a"
    );
    for site in [
        RunDirSite::RemovePublicHusk,
        RunDirSite::RemovePrivateHusk,
        RunDirSite::StageMarker,
    ] {
        assert!(
            !hooks.observed(EffectSiteId::RunDir(site), HookPhase::Before),
            "`RunDir.{}` ran for a run whose directory was never created",
            site.name()
        );
    }
    assert!(
        !hooks.observed(EffectSiteId::Lock(LockSite::AcquireRun), HookPhase::Before),
        "P2 took a lock inside a directory that does not exist"
    );
    let sentence = refused.into_error().to_string();
    assert!(
        sentence.contains("no run directory was created"),
        "{sentence}"
    );
    assert!(
        sentence.contains(Prefix::Nothing.name()),
        "the report does not name the prefix: {sentence}"
    );
}

#[test]
fn the_p1_staging_label_names_the_residue_the_stat_finds() {
    for (tag, phase, reached, shape) in [
        (
            "marker-none",
            HookPhase::Before,
            Prefix::P0,
            UnboundShape::Bare,
        ),
        (
            "marker-staged",
            HookPhase::After,
            Prefix::P1Staged,
            UnboundShape::StagedMarkerOnly,
        ),
    ] {
        let fixture = Fixture::new(tag);
        let probes = RecordingProbes::new(&host_digest());
        let refs = FakeRefs::empty();
        let mut hooks = TestHooks::new();
        hooks.faults().arm_phase(
            EffectSiteId::RunDir(RunDirSite::StageMarker),
            phase,
            Injection::Error,
        );
        let mut driver = Driver::new(&fixture, &probes, &refs);
        let refused = driver.run(&mut hooks).expect_err("P1a was made to fail");

        assert_eq!(
            refused.reached, reached,
            "{tag}: the prefix reported is not the one the residue is"
        );
        assert!(
            matches!(*refused.disposition, Disposition::PublicHalfRemoved(seen) if seen == shape),
            "{tag}: the tree the proof saw disagrees with the prefix reported: {:?}",
            refused.disposition
        );
        assert!(
            !fixture.public().exists(),
            "{tag}: nothing private is bound, so the public half is reclaimed"
        );
        let sentence = refused.into_error().to_string();
        assert!(sentence.contains(reached.name()), "{tag}: {sentence}");
    }
}
