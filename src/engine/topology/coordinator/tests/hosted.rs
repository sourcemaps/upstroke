use super::*;

fn f_hosted_linked_registry(sequence: &str, child: &str, completes: bool) {
    let tasks = f_hosted_tasks();
    let below = std::path::Path::new(if sequence == "C5" {
        crate::workspace_manager::fixture::EQUAL_DEPTH_BASE
    } else {
        "repo"
    });
    let Wide { run, env } = if sequence == "C5" {
        Wide::durable_based(
            "f-hosted-c5",
            below,
            &tasks,
            2,
            WidePlans::default(),
            RecordingRunner::new(),
        )
    } else {
        Wide::durable(
            "f-hosted-c4",
            &tasks,
            2,
            WidePlans::default(),
            RecordingRunner::new(),
        )
    };
    drop(run);
    // Canonical as the manager spells paths, so the paths this resolves
    // compare with those the manager derived: on Windows `fs::canonicalize`
    // alone adds the verbatim prefix the manager strips.
    let root = crate::workspace_manager::fixture::canonical(&env.fixture.root);
    let base = crate::workspace_manager::fixture::canonical(&env.fixture.base);
    let common = env.fixture.manager.common_git_dir().to_path_buf();
    assert_eq!(
        crate::workspace_manager::fixture::canonical(&base.join(".git")),
        common,
        "the run's common directory is the base's own"
    );
    assert!(
        root.parent().is_some(),
        "the scratch root is not the filesystem root"
    );
    let other = env.fixture.root.join("other");
    crate::workspace_manager::fixture::create_dir(&other);
    crate::workspace_manager::fixture::git(&other, &["init", "-q", "-b", "main"]);
    let elsewhere = other.join(".git").join("worktrees");
    crate::workspace_manager::fixture::create_dir(&elsewhere);
    crate::workspace_manager::fixture::link_directory(
        &elsewhere,
        &env.fixture.base.join(".git").join("worktrees"),
    );
    let value = if sequence == "C5" {
        let depth = base
            .strip_prefix(&root)
            .expect("the base is below the root")
            .components()
            .count();
        let named = common
            .strip_prefix(&root)
            .expect("the common directory is below the root");
        let mut relative = std::path::PathBuf::new();
        for _ in 0..depth {
            relative.push("..");
        }
        relative.push(named);
        let work_trees: Vec<std::path::PathBuf> = f_hosted_placements()
            .into_iter()
            .map(|(_, slot, _)| slot)
            .chain(std::iter::once(
                crate::engine::topology::integrate::staging_slot(F_HOSTED_VERIFIED),
            ))
            .map(|slot| env.fixture.manager.slot_path(&slot))
            .collect();
        for from in std::iter::once(&base).chain(&work_trees) {
            assert_eq!(
                from.ancestors().nth(depth).map(|top| top.join(named)),
                Some(common.clone()),
                "`{}` from {} names the run's common directory, climbing to the scratch \
                 root and no further",
                relative.display(),
                from.display()
            );
        }
        relative.into_os_string()
    } else {
        common.clone().into_os_string()
    };
    let bin = env.fixture.root.join("bin");
    #[cfg(unix)]
    for (name, script) in [
        (crate::engine::topology::scaffold::AGENT, F_HOSTED_AGENT),
        (
            crate::engine::topology::scaffold::REVIEW_AGENT,
            F_HOSTED_AGENT,
        ),
        ("gate", F_HOSTED_GATE),
    ] {
        let path = bin.join(name);
        crate::workspace_manager::fixture::write_file(&path, script.as_bytes());
        crate::workspace_manager::fixture::set_mode(&path, 0o755);
    }
    // On Windows each role is a batch shim, as `npm` installs an agent's
    // command-line program there: the host runner resolves it through
    // `PATHEXT`, and `cmd` finds the gate's `gate --check` the same way.
    // Each runs this binary's stand-in for the script (`f_hosted_shim`).
    #[cfg(windows)]
    for (name, role) in [
        (crate::engine::topology::scaffold::AGENT, "%~1"),
        (crate::engine::topology::scaffold::REVIEW_AGENT, "%~1"),
        ("gate", "gate"),
    ] {
        crate::workspace_manager::fixture::write_file(
            &bin.join(format!("{name}.cmd")),
            f_hosted_shim(role).as_bytes(),
        );
    }
    let path = std::env::join_paths(std::iter::once(bin).chain(std::env::split_paths(
        &std::env::var_os("PATH").unwrap_or_default(),
    )))
    .expect("a PATH that holds the scripts' directory");
    let marker = env.fixture.root.join("worker-wrote-nothing");
    let log = env.fixture.root.join("roles.log");
    let test = format!("engine::topology::coordinator::tests::{child}");
    let vars = [
        ("GIT_COMMON_DIR", value.as_os_str()),
        ("PATH", path.as_os_str()),
        (F_HOSTED_ROOT, env.fixture.root.as_os_str()),
        (F_HOSTED_BASE, below.as_os_str()),
        ("UPSTROKE_TEST_F_RUN_COMMON", common.as_os_str()),
        ("UPSTROKE_TEST_F_WORKER_MARKER", marker.as_os_str()),
        ("UPSTROKE_TEST_F_ROLE_LOG", log.as_os_str()),
        (
            "UPSTROKE_TEST_F_VERDICT",
            std::ffi::OsStr::new(crate::engine::topology::scaffold::PASSING_VERDICT),
        ),
    ];
    #[cfg(unix)]
    let ended =
        crate::agent::proc::test_support::run_test_isolated(&test, &vars, Duration::from_secs(300));
    #[cfg(windows)]
    let ended = f_hosted_isolated(
        &test,
        &vars,
        &env.fixture.root.join("child.stderr"),
        Duration::from_secs(300),
    );
    assert!(
        ended.status.is_some_and(|status| status.success()) && ended.stdout.contains("1 passed"),
        "{sequence}'s layout under a run over the host runner: {ended}"
    );
    let store = env.fixture.base.join(".git").join("worktrees");
    assert!(
        std::fs::symlink_metadata(&store).is_ok_and(|metadata| metadata.file_type().is_symlink()),
        "{sequence}: the run's store is still the link it started under"
    );
    assert_eq!(
        std::fs::canonicalize(&store).expect("the store resolves"),
        std::fs::canonicalize(&elsewhere).expect("the link's target"),
        "{sequence}: and the link still names the same target"
    );
    if !completes {
        assert_eq!(
            crate::workspace_manager::fixture::git(&other, &["for-each-ref"]),
            "",
            "{sequence}: the other repository's refs are untouched"
        );
        return;
    }
    let left: Vec<std::path::PathBuf> = std::fs::read_dir(&elsewhere)
        .expect("the link's target is kept")
        .map(|entry| entry.expect("an entry of the target").path())
        .collect();
    assert!(
        left.is_empty(),
        "{sequence}: finalization removed every registration the run made, below the pinned \
         target, and kept the target: {left:?}"
    );
    let base = &env.fixture.base;
    assert_eq!(
        crate::workspace_manager::fixture::git(
            base,
            &["for-each-ref", "--format=%(refname)", "refs/upstroke/runs/"]
        ),
        "",
        "{sequence}: the completed run's prepared, candidate and candidates refs were deleted \
         at finalization"
    );
    let branches = crate::workspace_manager::fixture::git(
        base,
        &[
            "for-each-ref",
            "--format=%(refname)",
            "refs/heads/upstroke/",
        ],
    );
    let mut named = branches.lines();
    let (Some(branch), None) = (named.next(), named.next()) else {
        panic!("{sequence}: the run's one integration branch: {branches:?}");
    };
    assert_eq!(
        crate::workspace_manager::fixture::git(base, &["diff", "--name-only", "main", branch]),
        "src/alpha/work.txt\nsrc/beta/work.txt",
        "{sequence}: the run's output on {branch} is both tasks' work"
    );
    for id in ["alpha", "beta"] {
        assert_eq!(
            crate::workspace_manager::fixture::git(
                base,
                &["show", &format!("{branch}:src/{id}/work.txt")]
            ),
            format!("{id} worked"),
            "{sequence}: with the bytes {id}'s worker wrote"
        );
    }
    assert_eq!(
        crate::workspace_manager::fixture::git(&other, &["for-each-ref"]),
        "",
        "{sequence}: the other repository's refs are untouched"
    );
}

#[test]
fn a_hosted_run_under_a_linked_registry_and_an_inherited_absolute_common_dir_completes() {
    f_hosted_linked_registry("C4", "hosted_linked_registry_child", true);
}

#[test]
fn a_hosted_run_under_a_linked_registry_and_an_inherited_relative_common_dir_at_equal_depth_completes()
 {
    f_hosted_linked_registry("C5", "hosted_linked_registry_child", true);
}

/// A Windows stand-in for one of the role scripts above, as a batch shim.
/// It sets the role (`%~1`, its first argument, for the agents, or `gate`)
/// and the task (`%~2`), runs this test binary's
/// `hosted_linked_registry_role_child`, and exits as that child exits.
#[cfg(windows)]
fn f_hosted_shim(role: &str) -> String {
    let exe = std::env::current_exe().expect("this test binary");
    format!(
        "@echo off\r\n\
         set \"{F_HOSTED_ROLE}={role}\"\r\n\
         set \"{F_HOSTED_TASK}=%~2\"\r\n\
         \"{exe}\" --exact engine::topology::coordinator::tests::hosted_linked_registry_role_child --ignored --nocapture --test-threads=1\r\n\
         exit /b %ERRORLEVEL%\r\n",
        exe = exe.display()
    )
}

/// The Windows counterpart of `run_test_isolated`, which is Unix's: it
/// starts its child in a process group of its own. T-ENV-TOPO's parent runs
/// its child here through the fixture's `LinkedChild`, which starts it as
/// `run_test_isolated` does: this test binary, `--exact --ignored
/// --nocapture --test-threads=1`, with `vars` set. Its stderr goes to
/// `stderr`. A child that ends within `bound` is answered for. One still
/// running then is killed and reported with no status, as
/// `run_test_isolated` reports a child it killed. Its output is every line
/// it wrote, read until its output closes, or until ten seconds pass with
/// no line.
#[cfg(windows)]
fn f_hosted_isolated(
    test: &str,
    vars: &[(&str, &std::ffi::OsStr)],
    stderr: &std::path::Path,
    bound: Duration,
) -> FHostedEnded {
    let (child, lines) = crate::workspace_manager::fixture::LinkedChild::spawn(test, vars, stderr);
    let status = child.wait_within(bound);
    if status.is_none() {
        child.kill();
    }
    let mut stdout = String::new();
    while let Ok(line) = lines.recv_timeout(Duration::from_secs(10)) {
        stdout.push_str(&line);
        stdout.push('\n');
    }
    drop(child);
    FHostedEnded {
        status,
        stdout,
        stderr: std::fs::read_to_string(stderr).unwrap_or_default(),
    }
}

/// How [`f_hosted_isolated`]'s child ended, as `run_test_isolated`'s
/// `Isolated` reports it.
#[cfg(windows)]
struct FHostedEnded {
    status: Option<std::process::ExitStatus>,
    stdout: String,
    stderr: String,
}

#[cfg(windows)]
impl std::fmt::Display for FHostedEnded {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "status {:?}\nstdout:\n{}\nstderr:\n{}",
            self.status, self.stdout, self.stderr
        )
    }
}

#[cfg(unix)]
#[test]
fn a_hosted_review_with_no_request_under_c4_is_deferred_and_the_run_completes() {
    f_hosted_linked_registry("C4", "hosted_no_request_outage_child", true);
}

#[cfg(unix)]
#[test]
fn a_hosted_review_with_no_request_under_c5_is_deferred_and_the_run_completes() {
    f_hosted_linked_registry("C5", "hosted_no_request_outage_child", true);
}

#[cfg(unix)]
#[test]
fn a_hosted_review_with_no_request_over_a_damaged_registration_is_refused() {
    f_hosted_linked_registry("C4", "hosted_no_request_damaged_child", false);
}

#[cfg(unix)]
#[test]
fn a_hosted_review_request_whose_runner_reports_nothing_is_refused() {
    f_hosted_linked_registry("C4", "hosted_no_request_opaque_child", false);
}

#[cfg(unix)]
#[test]
fn a_killed_coordinators_reapers_settle_its_pipelines_processes_under_r28_before_the_next_one_resumes_at_width_three()
 {
    use std::ffi::OsStr;
    let tasks = three();
    let logs = crate::engine::topology::scaffold::kill_dir("reapers");
    let pids = logs.path().join("the reaper's pids");
    crate::workspace_manager::fixture::write_file(&pids.join("created"), b"\n");
    let child = served(
        logs.path(),
        "hosted",
        &[
            ("UPSTROKE_TEST_CHILD_ROLE", OsStr::new("hosted")),
            ("UPSTROKE_TEST_CHILD_PIDS", pids.as_os_str()),
        ],
        crate::engine::topology::scaffold::container_host(),
    );
    let root = std::path::PathBuf::from(
        child.event("the coordinator's fixture")["root"]
            .as_str()
            .expect("a fixture root"),
    );
    let read_pids = || -> Vec<u32> {
        std::fs::read_dir(&pids)
            .expect("the pid directory")
            .filter_map(|entry| {
                let path = entry.expect("a pid entry").path();
                (path.extension().and_then(OsStr::to_str) == Some("pid"))
                    .then(|| std::fs::read_to_string(&path).ok())
                    .flatten()
                    .and_then(|text| text.trim().parse().ok())
            })
            .collect()
    };
    within(BOUND, "three pipeline processes started", || {
        read_pids().len() == 3
    });
    let started = read_pids();
    let public = crate::rundir::public_dir(
        &root.join("repo"),
        crate::workspace_manager::fixture::RUN_ID,
    );
    assert!(
        crate::rundir::is_running(&public),
        "the coordinator holds its run lock"
    );
    assert!(
        crate::rundir::observe_cleanup_hold(&public, &mut crate::rundir::NoHooks),
        "the reapers of processes spawned from pipeline threads hold the run's cleanup lease"
    );
    for pid in &started {
        assert!(crate::workspace_manager::fixture::process_exists(*pid));
    }
    let died = child.kill();
    assert!(!died.success(), "the coordinator was killed: {died:?}");
    drop(child);
    within(
        BOUND,
        "every pipeline process settled by its reaper",
        || {
            started
                .iter()
                .all(|pid| !crate::workspace_manager::fixture::process_exists(*pid))
        },
    );
    within(
        BOUND,
        "the reapers' holds released once their groups settled",
        || !crate::rundir::observe_cleanup_hold(&public, &mut crate::rundir::NoHooks),
    );
    let env =
        crate::engine::topology::scaffold::WideEnv::adopted(root, &tasks, 3, WidePlans::default());
    holds_nothing(&env.paths.public, &env.fixture.base)
        .expect("the dead coordinator's lock holds went with it");
    let (recovered, mut resumed) = env
        .resume(
            "inc-2",
            RecordingRunner::new().answering(wide_responder(&tasks, &[])),
            crate::engine::topology::select::Ceiling::unlimited(),
        )
        .expect("the next coordinator resumes");
    assert_eq!(recovered.interrupted, 3);
    broker_is_empty(&mut resumed.run).expect("its ledgers start empty");
    let progress = drive(&mut resumed, None).expect("the resumed run completes");
    assert_eq!(outcome_of(&progress), RunOutcome::Complete);
}

fn balanced_at_end(run: &mut TopologyRun) -> Result<(), String> {
    let held = run.entitlements_held();
    let balances = run.invocations_balance();
    let ledger = run.broker_mut().invocations();
    if !balances
        || held != 0
        || !ledger.running().is_empty()
        || !ledger.pending().is_empty()
        || !ledger.slots().holders().is_empty()
        || !ledger.slots().pending().is_empty()
    {
        return Err(format!(
            "balances {balances}, entitlements held {held}, running {:?}, pending {:?}, pair \
             holders {:?}",
            ledger.running(),
            ledger.pending(),
            ledger.slots().holders()
        ));
    }
    Ok(())
}

fn next_start(wide: Wide, tasks: &[WideTask], shape: &str) -> Option<Wide> {
    let Wide { run, env } = wide;
    drop(run);
    holds_nothing(&env.paths.public, &env.fixture.base)
        .unwrap_or_else(|error| panic!("{shape}: {error}"));
    let runtime = crate::runner::container::FakeRuntime::new(
        crate::runner::container::runtime::ContainerTrace::off(),
    );
    let liveness = crate::runner::container::FakeOwnerLiveness::new();
    let mut hooks = env.hooks();
    match env.try_resume_over(
        "inc-2",
        RecordingRunner::new().answering(wide_responder(tasks, &[])),
        crate::engine::topology::select::Ceiling::unlimited(),
        &crate::engine::topology::scaffold::ResumingOver {
            runtime: &runtime,
            liveness: &liveness,
            preflight: &crate::engine::topology::scaffold::Certifying,
            awaits_release: true,
        },
        &mut hooks,
    ) {
        Ok((_, mut resumed)) => {
            broker_is_empty(&mut resumed.run)
                .unwrap_or_else(|error| panic!("{shape}: the next start: {error}"));
            Some(resumed)
        }
        Err(refused) => {
            let (error, env) = *refused;
            holds_nothing(&env.paths.public, &env.fixture.base).unwrap_or_else(|held| {
                panic!("{shape}: the refused next start ({error}) left a hold: {held}")
            });
            None
        }
    }
}

#[test]
fn the_broker_ledgers_balance_at_every_end_and_start_empty_at_every_next_start_at_width_three() {
    use crate::topology::effects::SubEffectPoint;
    let tasks = three();
    let answering = || RecordingRunner::new().answering(wide_responder(&tasks, &[]));

    let mut complete = Wide::durable(
        "coordinator-ledgers-complete",
        &tasks,
        3,
        WidePlans::default(),
        answering(),
    );
    let progress = drive(&mut complete, None).expect("the run completes");
    assert_eq!(outcome_of(&progress), RunOutcome::Complete);
    balanced_at_end(&mut complete.run).expect("Complete");
    assert!(
        next_start(complete, &tasks, "Complete").is_none(),
        "a complete run is finalized and refused at the next start"
    );

    let mut parked =
        Wide::durable(
            "coordinator-ledgers-parked",
            &tasks,
            3,
            WidePlans::default(),
            RecordingRunner::new().answering(
                crate::engine::topology::scaffold::wide_responder_asking(&tasks, &[], &[0, 1, 2]),
            ),
        );
    let progress = drive(&mut parked, None).expect("the run parks");
    assert_eq!(outcome_of(&progress), RunOutcome::Parked);
    balanced_at_end(&mut parked.run).expect("Parked");
    assert!(next_start(parked, &tasks, "Parked").is_some());

    let mut halted = durable_halting_on_gamma("coordinator-ledgers-halted");
    let runner = std::sync::Arc::clone(&halted.env.runner);
    let mut scheduler = gamma_first(&runner);
    let progress = drive(&mut halted, Some(&mut scheduler)).expect("the run halts");
    drop(scheduler);
    assert_eq!(outcome_of(&progress), RunOutcome::Halted);
    balanced_at_end(&mut halted.run).expect("Halted");
    assert!(next_start(halted, &tasks, "Halted").is_none());

    let wider = four();
    let mut budget = Wide::durable_under(
        "coordinator-ledgers-budget",
        &wider,
        3,
        WidePlans::default(),
        holding(&wider, &[]),
        TIGHT,
    );
    let runner = std::sync::Arc::clone(&budget.env.runner);
    let mut scheduler = Scheduler::scripted(
        &runner,
        Box::new(|view: &Quiescent<'_>| {
            released(view, |invocation| attempt_key(invocation) == Some(0))
        }),
    );
    let progress = drive(&mut budget, Some(&mut scheduler)).expect("the budget stop ends it");
    drop(scheduler);
    assert_eq!(outcome_of(&progress), RunOutcome::BudgetExceeded);
    balanced_at_end(&mut budget.run).expect("BudgetExceeded");
    assert!(next_start(budget, &wider, "BudgetExceeded").is_some());

    let mut failed = Wide::durable(
        "coordinator-ledgers-append-error",
        &tasks,
        3,
        WidePlans::default(),
        holding(&tasks, &[]),
    );
    let runner = std::sync::Arc::clone(&failed.env.runner);
    let harness = std::sync::Arc::clone(&failed.env.harness);
    let mut scheduler = arming_on(&runner, harness, SubEffectPoint::Synced);
    drive(&mut failed, Some(&mut scheduler)).expect_err("the append error ends the command");
    drop(scheduler);
    balanced_at_end(&mut failed.run).expect("an append error");
    assert!(next_start(failed, &tasks, "an append error").is_some());

    let mut shut = Wide::durable(
        "coordinator-ledgers-shutdown",
        &tasks,
        3,
        WidePlans::default(),
        holding(&tasks, &[]),
    );
    let runner = std::sync::Arc::clone(&shut.env.runner);
    let mut scheduler = shutdown_at_first_point(&runner);
    drive(&mut shut, Some(&mut scheduler)).expect_err("a shutdown ends the command");
    drop(scheduler);
    balanced_at_end(&mut shut.run).expect("a shutdown");
    assert!(next_start(shut, &tasks, "a shutdown").is_some());
}
