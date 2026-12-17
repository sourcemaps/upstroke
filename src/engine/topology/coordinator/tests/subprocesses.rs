#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

pub(in super::super) const INC_A: &str = "01KZP5CONTAINERSA000000001";

pub(in super::super) type InventoryAt = (Vec<String>, Vec<String>, Vec<String>, Vec<String>);

pub(in super::super) fn container_names_of(
    wide: &Wide,
    incarnation: &str,
    invocations: &[InvocationId],
) -> Vec<String> {
    let identity = wide.env.identity(incarnation);
    let mut names: Vec<String> = invocations
        .iter()
        .map(|invocation| {
            crate::runner::container::container_name_for(
                &identity.repo_key,
                &identity.run_id,
                &identity.incarnation,
                invocation,
            )
        })
        .collect();
    names.sort();
    names
}

pub(in super::super) fn intents_under(root: &std::path::Path) -> Vec<String> {
    crate::runner::container::list_intents(root)
        .expect("list the container namespace")
        .into_iter()
        .map(|found| found.name.as_str().to_owned())
        .collect()
}

pub(in super::super) fn views_under(root: &std::path::Path) -> Vec<String> {
    let mut views: Vec<String> =
        match std::fs::read_dir(root.join(crate::runner::container::census::VIEWS_DIR)) {
            Ok(entries) => entries
                .map(|entry| {
                    entry
                        .expect("a views entry")
                        .file_name()
                        .to_string_lossy()
                        .into_owned()
                })
                .collect(),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(error) => panic!("read the views directory: {error}"),
        };
    views.sort();
    views
}

pub(in super::super) fn running_in(host: &crate::runner::container::FakeRuntime) -> Vec<String> {
    host.container_names()
        .into_iter()
        .filter(|name| {
            host.container(name).is_some_and(|container| {
                container.state == crate::runner::container::runtime::Liveness::Running
            })
        })
        .collect()
}

pub(in super::super) const INC_1: &str = "01KZP5CONTAINERS1000000001";

pub(in super::super) const INC_2: &str = "01KZP5CONTAINERS2000000002";

pub(in super::super) const INC_3: &str = "01KZP5CONTAINERS3000000003";

pub(in super::super) const INC_FOREIGN: &str = "01KZP5CONTAINERSF00000000F";

pub(in super::super) const RUN_FOREIGN: &str = "01KZP5FOREIGNRUN0000000001";

const RUN_NOBODY: &str = "01KZP5NOSUCHRUN00000000001";

const CONTAINER_CHILD: &str = "engine::topology::coordinator::tests::container_coordinator_child";

pub(in super::super) fn child_env(key: &str) -> String {
    std::env::var(key).unwrap_or_else(|_| panic!("the parent names `{key}`"))
}

fn probe_request(
    workspace: &std::path::Path,
    target: crate::runner::ProbeTarget,
) -> crate::runner::RunnerRequest {
    let (invocation, agent) = match &target {
        crate::runner::ProbeTarget::Shell => (
            crate::engine::topology::identity::PreflightIdentities::shell(0),
            None,
        ),
        crate::runner::ProbeTarget::Agent(agent) => (
            crate::engine::topology::identity::PreflightIdentities::agent(agent.as_str(), 0),
            Some(agent.clone()),
        ),
    };
    crate::runner::RunnerRequest {
        command: crate::runner::CommandSpec::new("sh")
            .arg("-c")
            .arg("exit 0"),
        workspace: workspace.to_path_buf(),
        role: crate::runner::ExecutionRole::Probe(target),
        timeout: Duration::from_secs(600),
        agent,
        invocation: invocation.expect("a probe identity"),
        credential_profile: None,
    }
}

fn agent_probe(workspace: &std::path::Path) -> crate::runner::RunnerRequest {
    probe_request(
        workspace,
        crate::runner::ProbeTarget::Agent(crate::runner::AgentId::new(
            crate::engine::topology::scaffold::AGENT,
        )),
    )
}

fn run_held(
    parent: &crate::engine::topology::scaffold::ParentSide,
    wide: &mut Wide,
    incarnation: &str,
) -> ! {
    let runner: std::sync::Arc<dyn crate::runner::Runner> =
        std::sync::Arc::new(crate::engine::topology::scaffold::container_runner(
            wide.env.identity(incarnation),
            &wide.env.fixture.base,
            Box::new(parent.runtime()),
            Duration::from_millis(10),
        ));
    let pipelines = wide.env.pipelines_over(std::sync::Arc::clone(&runner));
    let mut hooks = wide.env.hooks();
    let ended =
        wide.run
            .run_concurrently(&wide.env.seams_over(&*runner), &pipelines, &mut hooks, None);
    panic!("the parent kills this coordinator while its containers run; it ended {ended:?}");
}

pub(in super::super) fn fresh_child(parent: &crate::engine::topology::scaffold::ParentSide) {
    let incarnation = child_env("UPSTROKE_TEST_CHILD_INCARNATION");
    let tasks = three();
    let mut wide = Wide::durable_contained(
        "coord-child",
        &tasks,
        3,
        WidePlans::default(),
        RecordingRunner::new(),
        &incarnation,
    );
    parent.event(&serde_json::json!({
        "root": wide.env.fixture.root.to_string_lossy(),
    }));
    run_held(parent, &mut wide, &incarnation);
}

pub(in super::super) fn resume_child(parent: &crate::engine::topology::scaffold::ParentSide) {
    let root = std::path::PathBuf::from(child_env("UPSTROKE_TEST_CHILD_ROOT"));
    let incarnation = child_env("UPSTROKE_TEST_CHILD_INCARNATION");
    let tasks = three();
    let env =
        crate::engine::topology::scaffold::WideEnv::adopted(root, &tasks, 3, WidePlans::default());
    let adapters = std::sync::Arc::clone(&env.adapters);
    let base = env.fixture.base.clone();
    let probes = crate::engine::topology::scaffold::container_runner(
        env.identity(&incarnation),
        &base,
        Box::new(parent.runtime()),
        Duration::from_millis(10),
    );
    let preflight = crate::engine::topology::preflight::RunPreflight::new(
        &probes,
        &*adapters,
        crate::gates::ShellKind::Sh,
        &base,
        Vec::new(),
    );
    let runtime = parent.runtime();
    let mut hooks = env.hooks();
    let (recovered, mut wide) = env
        .resume_over(
            &incarnation,
            RecordingRunner::new(),
            crate::engine::topology::select::Ceiling::unlimited(),
            &crate::engine::topology::scaffold::ResumingOver {
                runtime: &runtime,
                liveness: &crate::runner::container::runtime::LockProbe,
                preflight: &preflight,
                awaits_release: true,
            },
            &mut hooks,
        )
        .unwrap_or_else(|error| panic!("the resuming child's recovery order: {error}"));
    parent.event(&serde_json::json!({"interrupted": recovered.interrupted}));
    run_held(parent, &mut wide, &incarnation);
}

pub(in super::super) fn census_child(parent: &crate::engine::topology::scaffold::ParentSide) {
    let repo = std::path::PathBuf::from(child_env("UPSTROKE_TEST_CHILD_REPO"));
    let private = std::path::PathBuf::from(child_env("UPSTROKE_TEST_CHILD_PRIVATE"));
    let incarnation = child_env("UPSTROKE_TEST_CHILD_INCARNATION");
    let refused = crate::engine::topology::recover::chain::RootDerived::derive_with(
        &repo,
        RUN_NOBODY,
        None,
        crate::topology::schema::TOPOLOGY_SCHEMA,
    )
    .is_err();
    let git_dir = repo.join(".git");
    let lock = crate::rundir::WorktreeLock::acquire_in(&repo, &git_dir)
        .expect("the worktree lock, which the refusal before it left untaken");
    let repo_key = crate::rundir::RepoKey::v1(
        &std::fs::canonicalize(&git_dir).expect("the second repository's git dir"),
    );
    let runtime = parent.runtime();
    let view = crate::runner::container::DisposableDirView::new(
        crate::runner::container::runtime::ContainerTrace::off(),
    );
    let mut hooks = crate::engine::topology::seams::NoTopologyHooks::new();
    let censused = crate::engine::topology::startup::startup_census(
        crate::engine::topology::startup::WorktreeLocked::from(lock),
        &mut hooks,
        &crate::engine::topology::startup::CensusInputs {
            repo_root: &repo,
            repo_key: &repo_key,
            authorized_root: &private,
            incarnation: &incarnation,
            runtime: &runtime,
            liveness: &crate::runner::container::runtime::LockProbe,
            view: &view,
        },
    );
    let report = match &censused {
        Ok(done) => {
            let report = done.census().containers().report();
            serde_json::json!({
                "census": "complete",
                "reclaimed": report
                    .reclaimed
                    .iter()
                    .map(|reclaimed| serde_json::json!({
                        "name": reclaimed.name.as_str(),
                        "ownership": reclaimed.ownership.name(),
                    }))
                    .collect::<Vec<_>>(),
                "untouched": report
                    .untouched
                    .iter()
                    .map(|untouched| serde_json::json!({
                        "name": untouched.name.as_str(),
                        "ownership": untouched.ownership.name(),
                    }))
                    .collect::<Vec<_>>(),
            })
        }
        Err(error) => serde_json::json!({"census": "refused", "error": error.to_string()}),
    };
    parent.event(&serde_json::json!({"prelock_refused": refused, "report": report}));
    if std::env::var_os("UPSTROKE_TEST_CHILD_USES_VOLUME").is_some() && censused.is_ok() {
        let run_dir = crate::rundir::public_dir(&repo, RUN_FOREIGN);
        crate::workspace_manager::fixture::write_file(&run_dir.join("created"), b"\n");
        let run_lock = crate::rundir::RunLock::acquire(&run_dir).expect("its own run lock");
        let identity = crate::runner::container::exec::RunIdentity {
            private_root: private.clone(),
            run_id: RUN_FOREIGN.to_owned(),
            run_dir: run_dir.clone(),
            incarnation: incarnation.clone(),
            repo_key: repo_key.as_str().to_owned(),
        };
        let runner = crate::engine::topology::scaffold::container_runner(
            identity,
            &repo,
            Box::new(parent.runtime()),
            Duration::from_millis(10),
        );
        let request = agent_probe(&run_dir);
        let used = crate::runner::container::container_name_for(
            repo_key.as_str(),
            RUN_FOREIGN,
            &incarnation,
            &request.invocation,
        );
        let ran = crate::runner::Runner::run_blocking(&runner, &request);
        parent.event(&serde_json::json!({
            "used": used,
            "ran": ran.as_ref().map(|output| output.code).map_err(ToString::to_string),
        }));
        drop(run_lock);
    }
    drop(censused);
}

pub(in super::super) fn owner_child(parent: &crate::engine::topology::scaffold::ParentSide) {
    let run_dir = std::path::PathBuf::from(child_env("UPSTROKE_TEST_CHILD_RUN_DIR"));
    let identity = crate::runner::container::exec::RunIdentity {
        private_root: std::path::PathBuf::from(child_env("UPSTROKE_TEST_CHILD_PRIVATE")),
        run_id: child_env("UPSTROKE_TEST_CHILD_RUN"),
        run_dir: run_dir.clone(),
        incarnation: child_env("UPSTROKE_TEST_CHILD_INCARNATION"),
        repo_key: child_env("UPSTROKE_TEST_CHILD_REPO_KEY"),
    };
    let _run_lock = crate::rundir::RunLock::acquire(&run_dir).expect("the owner's run lock");
    let runner = std::sync::Arc::new(crate::engine::topology::scaffold::container_runner(
        identity,
        &run_dir,
        Box::new(parent.runtime()),
        Duration::from_millis(10),
    ));
    let requests = vec![
        probe_request(&run_dir, crate::runner::ProbeTarget::Shell),
        agent_probe(&run_dir),
    ];
    let threads: Vec<std::thread::JoinHandle<()>> = requests
        .into_iter()
        .map(|request| {
            let runner = std::sync::Arc::clone(&runner);
            std::thread::spawn(move || {
                let ended = crate::runner::Runner::run_blocking(&*runner, &request);
                panic!("the owner's container ended before the kill: {ended:?}");
            })
        })
        .collect();
    for thread in threads {
        let _ = thread.join();
    }
    panic!("the parent kills this owner while its containers run");
}

pub(in super::super) fn by(
    journal: &[crate::runner::container::Journaled],
    actor: &str,
    op: crate::runner::container::runtime::RuntimeOp,
) -> Vec<String> {
    journal
        .iter()
        .filter(|entry| entry.actor == actor && entry.op == op)
        .map(|entry| entry.target.clone())
        .collect()
}

pub(in super::super) fn await_starts(
    host: &crate::runner::container::FakeRuntime,
    actor: &str,
    count: usize,
) {
    assert!(
        host.await_journal(BOUND, |journal| {
            journal
                .iter()
                .filter(|entry| {
                    entry.actor == actor
                        && entry.op == crate::runner::container::runtime::RuntimeOp::Start
                })
                .count()
                >= count
        }),
        "`{actor}` did not start {count} container(s) within {BOUND:?}: {:?}",
        host.journal()
            .iter()
            .filter(|entry| entry.actor == actor)
            .collect::<Vec<_>>()
    );
}

pub(in super::super) fn holds_nothing(
    run_dir: &std::path::Path,
    repo: &std::path::Path,
) -> Result<(), String> {
    let started = std::time::Instant::now();
    while crate::rundir::observe_cleanup_hold(run_dir, &mut crate::rundir::NoHooks)
        && started.elapsed() < BOUND
    {
        crate::workspace_manager::fixture::rest_within(
            Duration::from_millis(20),
            BOUND.saturating_sub(started.elapsed()),
        );
    }
    if crate::rundir::is_running(run_dir) {
        return Err(format!("{} is held", run_dir.display()));
    }
    crate::rundir::WorktreeLock::acquire_in(repo, &repo.join(".git"))
        .map(drop)
        .map_err(|error| format!("the worktree lock of {}: {error}", repo.display()))
}

pub(in super::super) fn broker_is_empty(run: &mut TopologyRun) -> Result<(), String> {
    let (held, cancelled, peak) = (
        run.entitlements_held(),
        run.reservations_cancelled(),
        run.reservations_peak(),
    );
    let duplicates = run.broker_duplicates();
    let ledger = run.broker_mut().invocations();
    if ledger.registered() != 0
        || !ledger.running().is_empty()
        || !ledger.pending().is_empty()
        || !ledger.slots().holders().is_empty()
        || !ledger.slots().pending().is_empty()
        || held != 0
        || cancelled != 0
        || peak != 0
        || duplicates != 0
    {
        return Err(format!(
            "registered {}, running {:?}, pending {:?}, pair holders {:?}, entitlements held \
             {held}, reservations cancelled {cancelled}, peak {peak}, duplicates {duplicates}",
            ledger.registered(),
            ledger.running(),
            ledger.pending(),
            ledger.slots().holders()
        ));
    }
    Ok(())
}

pub(in super::super) fn served(
    logs: &std::path::Path,
    name: &str,
    env: &[(&str, &std::ffi::OsStr)],
    runtime: crate::runner::container::FakeRuntime,
) -> crate::engine::topology::scaffold::Served {
    let mut environment = env.to_vec();
    environment.extend(crate::engine::topology::scaffold::child_temporary_of(logs));
    crate::engine::topology::scaffold::Served::spawn(
        CONTAINER_CHILD,
        &environment,
        &logs.join(format!("{name}.stderr")),
        runtime,
    )
}

pub(in super::super) fn sorted(mut names: Vec<String>) -> Vec<String> {
    names.sort();
    names
}

pub(in super::super) const F_HOSTED_ROOT: &str = "UPSTROKE_TEST_F_HOSTED_ROOT";

pub(in super::super) const F_HOSTED_BASE: &str = "UPSTROKE_TEST_F_HOSTED_BASE";

#[cfg(unix)]
pub(in super::super) const F_HOSTED_AGENT: &str = r#"#!/bin/sh
printf '%s %s\n' "$1" "$(pwd -P)" >> "$UPSTROKE_TEST_F_ROLE_LOG"
if [ "$1" = --implement ]; then
  if [ "$2" = alpha ] && [ ! -e "$UPSTROKE_TEST_F_WORKER_MARKER" ]; then
: > "$UPSTROKE_TEST_F_WORKER_MARKER"
exit 0
  fi
  mkdir -p "src/$2" && printf '%s worked\n' "$2" > "src/$2/work.txt"
fi
if [ "$1" = --prompt ]; then
  printf '%s\n' "$UPSTROKE_TEST_F_VERDICT"
fi
"#;

#[cfg(unix)]
pub(in super::super) const F_HOSTED_GATE: &str = r#"#!/bin/sh
printf 'gate %s\n' "$(pwd -P)" >> "$UPSTROKE_TEST_F_ROLE_LOG"
common=$(git rev-parse --git-common-dir) || exit 2
real=$(cd "$common" && pwd -P) || exit 3
[ "$real" = "$UPSTROKE_TEST_F_RUN_COMMON" ] || exit 4
git cat-file -e 'HEAD^{tree}'
"#;

/// The role a Windows stand-in for the scripts above plays, which its
/// shim sets from its first argument, or as `gate`; and the worker's task,
/// its second. The scripts read both from their own arguments.
#[cfg(windows)]
pub(in super::super) const F_HOSTED_ROLE: &str = "UPSTROKE_TEST_F_ROLE";

#[cfg(windows)]
pub(in super::super) const F_HOSTED_TASK: &str = "UPSTROKE_TEST_F_TASK";

/// The integration T-ENV-TOPO's run verifies: its second, whose
/// candidate's base is no longer the head once the first has merged.
pub(in super::super) const F_HOSTED_VERIFIED: SequenceId = SequenceId(1);

/// T-ENV-TOPO's two tasks, writing disjoint paths. At width two the
/// coordinator's first admission dispatches both before it reads any
/// message, so both generations take the start head as their base, and
/// whichever merges second is stale.
pub(in super::super) fn f_hosted_tasks() -> [WideTask; 2] {
    [
        WideTask::independent("alpha"),
        WideTask::independent("beta"),
    ]
}

/// Where T-ENV-TOPO's run places each role, and how many times. Alpha's
/// worker runs twice in its generation's slot, its first attempt leaving
/// the slot as it was, and beta's once. Each attempt that worked is gated
/// and reviewed in its own snapshots. The stale integration's gate and
/// review run in its integration snapshot and its review snapshot.
pub(in super::super) fn f_hosted_placements()
-> [(&'static str, crate::workspace_manager::Slot, usize); 8] {
    use crate::workspace_manager::{Slot, SnapshotName};
    let task = |key| crate::engine::topology::dispatch::task_slot(TaskKey(key), GenerationId(0));
    let snapshot = |name| Slot::Snapshot { name };
    let verified = u64::from(F_HOSTED_VERIFIED.0);
    [
        ("--implement", task(0), 2),
        ("--implement", task(1), 1),
        ("gate", snapshot(SnapshotName::gates(0, 0, 2)), 1),
        ("--prompt", snapshot(SnapshotName::review(0, 0, 2, 0)), 1),
        ("gate", snapshot(SnapshotName::gates(1, 0, 1)), 1),
        ("--prompt", snapshot(SnapshotName::review(1, 0, 1, 0)), 1),
        ("gate", snapshot(SnapshotName::integration(verified)), 1),
        (
            "--prompt",
            snapshot(SnapshotName::integration_review(verified, 0)),
            1,
        ),
    ]
}

/// A slot instance's directory as `<namespace>/<component>_<tag>`.
fn f_hosted_instance(path: &std::path::Path) -> Option<std::path::PathBuf> {
    let instance = path.file_name()?;
    let namespace = path.parent()?.file_name()?;
    Some(std::path::Path::new(namespace).join(instance))
}

/// The host runner T-ENV-TOPO's and T-NOREQ's children start their roles
/// on. Under C4's absolute value it is `HostRunner::new()`. Under C5's
/// relative value it holds the run's repository, its include written at
/// `<root>/recorded-objects.gitconfig`: under option (C) a role in a work
/// tree the engine made is given the common directory its runner holds in
/// place of an inherited relative value, and a runner that holds none
/// refuses that role before it starts.
fn f_hosted_runner(
    root: &std::path::Path,
    common: &std::path::Path,
    relative: bool,
) -> crate::runner::host::HostRunner {
    if relative {
        let include = root.join("recorded-objects.gitconfig");
        crate::workspace_manager::fixture::write_file(
            &include,
            crate::runner::host::RECORDED_OBJECTS_INCLUDE,
        );
        crate::runner::host::HostRunner::new().with_environment(
            crate::runner::host::HostEnvironment::from_process().reading(
                crate::runner::host::ObjectGraph::RecordedIn(
                    crate::runner::host::ManagedRepository::new(
                        common,
                        &include,
                        crate::runner::host::GitdirRule::native(),
                    )
                    .expect("the run's repository, for the host runner to hold"),
                ),
            ),
        )
    } else {
        crate::runner::host::HostRunner::new()
    }
}

pub(in super::super) fn run_hosted_linked_registry_child() {
    let Some(root) = std::env::var_os(F_HOSTED_ROOT).map(std::path::PathBuf::from) else {
        return;
    };
    let below =
        std::path::PathBuf::from(std::env::var_os(F_HOSTED_BASE).expect("the base below the root"));
    let tasks = f_hosted_tasks();
    let env = crate::engine::topology::scaffold::WideEnv::adopted_over(
        crate::workspace_manager::fixture::Fixture::adopt_based(root.clone(), &below),
        &tasks,
        2,
        WidePlans::default(),
    );
    let (_, mut resumed) = env
        .resume(
            "inc-2",
            RecordingRunner::new(),
            crate::engine::topology::select::Ceiling::unlimited(),
        )
        .expect("the run resumes under the linked registry");
    let common = crate::workspace_manager::fixture::canonical(&root.join(&below).join(".git"));
    let relative = std::env::var_os("GIT_COMMON_DIR")
        .is_some_and(|value| std::path::Path::new(&value).is_relative());
    let runner = f_hosted_runner(&root, &common, relative);
    let host: std::sync::Arc<dyn crate::runner::Runner> = std::sync::Arc::new(runner);
    let pipelines = resumed.env.pipelines_over(std::sync::Arc::clone(&host));
    let seams = resumed.env.seams_over(&*host);
    // On Windows the roles are batch shims, so the agents' adapters leave
    // a review's prompt to its stdin alone (`FHostedStdinPrompt`).
    #[cfg(windows)]
    let adapters = std::sync::Arc::new(FHostedStdinPromptAdapters::new());
    #[cfg(windows)]
    let pipelines = PipelineSeams {
        adapters: std::sync::Arc::clone(&adapters)
            as std::sync::Arc<dyn crate::agent::AdapterSource + Send + Sync>,
        ..pipelines
    };
    #[cfg(windows)]
    let seams = crate::engine::topology::run::RunSeams {
        adapters: &*adapters,
        ..seams
    };
    let mut hooks = resumed.env.hooks();
    let progress = resumed
        .run
        .run_concurrently(&seams, &pipelines, &mut hooks, None)
        .expect("the run over the host runner completes");
    assert_eq!(outcome_of(&progress), RunOutcome::Complete);
    assert!(
        matches!(
            progress,
            Progress::Finished {
                execution_root_removed: true,
                ..
            }
        ),
        "finalization removed the execution root, every worktree and registration first"
    );
    assert!(
        root.join("worker-wrote-nothing").exists(),
        "alpha's first attempt's worker left its slot as it was, so its failure was assessed"
    );
    let events = resumed.env.durable_events();
    let kinds = kinds_of(&events);
    let started: Vec<&crate::topology::events::MergeVerificationStarted> = events
        .iter()
        .filter_map(|event| match &event.body {
            TopologyEventBody::MergeVerificationStarted { data } => Some(data),
            _ => None,
        })
        .collect();
    let [verification] = started.as_slice() else {
        panic!("exactly one integration opened a verification: {kinds:?}");
    };
    assert!(
        verification.sequence == F_HOSTED_VERIFIED
            && matches!(
                verification.basis,
                crate::topology::events::VerificationBasis::StaleClean { .. }
            ),
        "the second integration's candidate was stale, and cherry-picked clean: \
         {verification:?}"
    );
    let prepared: Vec<&crate::topology::events::MergePrepared> = events
        .iter()
        .filter_map(|event| match &event.body {
            TopologyEventBody::MergePrepared { data } => Some(&**data),
            _ => None,
        })
        .collect();
    let [fast, stale] = prepared.as_slice() else {
        panic!("both tasks' merges were prepared: {kinds:?}");
    };
    assert!(
        fast.sequence == SequenceId(0)
            && fast.disposition == crate::topology::events::PreparedDisposition::Fast
            && fast.verification.is_none(),
        "the first merge was fast, and verified nothing: {fast:?}"
    );
    assert!(
        stale.sequence == F_HOSTED_VERIFIED
            && stale.key == verification.candidate.key
            && stale.disposition == crate::topology::events::PreparedDisposition::StaleClean
            && stale.verification.as_ref().is_some_and(|record| {
                record.passed() && record.gates_passed && record.reviews.len() == 1
            }),
        "the stale merge was prepared on its passing verification, one gate set and one \
         review: {stale:?}"
    );
    assert_eq!(
        std::collections::BTreeSet::from([fast.key, stale.key]),
        std::collections::BTreeSet::from([TaskKey(0), TaskKey(1)]),
        "one merge of each task: {kinds:?}"
    );
    assert_eq!(count(&events, "task_merged"), 2, "{kinds:?}");
    let canonical_root = crate::workspace_manager::fixture::canonical(&root);
    let depth = below.components().count();
    let named = common
        .strip_prefix(&canonical_root)
        .expect("the common directory is below the root")
        .to_path_buf();
    let log = String::from_utf8(std::fs::read(root.join("roles.log")).expect("the roles' log"))
        .expect("a UTF-8 log");
    let mut placed: BTreeMap<(&str, std::path::PathBuf), usize> = BTreeMap::new();
    for line in log.lines() {
        let (role, cwd) = line.split_once(' ').expect("a role and its directory");
        let instance = f_hosted_instance(std::path::Path::new(cwd))
            .unwrap_or_else(|| panic!("{role} ran in a slot instance: {cwd}"));
        *placed.entry((role, instance)).or_insert(0) += 1;
        if relative {
            assert_eq!(
                std::path::Path::new(cwd)
                    .ancestors()
                    .nth(depth)
                    .map(|top| top.join(&named)),
                Some(common.clone()),
                "the relative `GIT_COMMON_DIR` from {role}'s directory {cwd} names the run's \
                 common directory"
            );
        }
    }
    let manager = &resumed.env.fixture.manager;
    let expected: BTreeMap<(&str, std::path::PathBuf), usize> = f_hosted_placements()
        .into_iter()
        .map(|(role, slot, times)| {
            let instance =
                f_hosted_instance(&manager.slot_path(&slot)).expect("a slot instance's directory");
            ((role, instance), times)
        })
        .collect();
    assert_eq!(
        placed, expected,
        "each role ran over the host runner, in this incarnation's instance of the slot its \
         phase places it in: alpha's worker twice and beta's once, each working attempt's \
         gate and review, and the gate and review of sequence {}'s verification: {log}",
        F_HOSTED_VERIFIED.0
    );
    // The parent owns the tree, and asserts on it after this process
    // exits. The run and every other part of the environment go as usual;
    // only the adopted fixture is forgotten, whose drop would reclaim the
    // parent's root.
    let Wide { run, env } = resumed;
    drop(run);
    let crate::engine::topology::scaffold::WideEnv { fixture, .. } = env;
    std::mem::forget(fixture);
}

#[cfg(windows)]
pub(in super::super) fn run_hosted_linked_registry_role_child() {
    let Some(role) = std::env::var_os(F_HOSTED_ROLE) else {
        return;
    };
    let role = role.to_string_lossy().into_owned();
    let directory = crate::workspace_manager::fixture::canonical(
        &std::env::current_dir().expect("the role's directory"),
    );
    let log = std::path::PathBuf::from(
        std::env::var_os("UPSTROKE_TEST_F_ROLE_LOG").expect("the roles' log"),
    );
    crate::workspace_manager::fixture::append_line(
        &log,
        &format!("{role} {}", directory.display()),
    );
    match role.as_str() {
        "--implement" => {
            let task = std::env::var(F_HOSTED_TASK).expect("the worker's task");
            let marker = std::path::PathBuf::from(
                std::env::var_os("UPSTROKE_TEST_F_WORKER_MARKER")
                    .expect("the first attempt's marker"),
            );
            if task == "alpha" && !marker.exists() {
                crate::workspace_manager::fixture::write_file(&marker, b"");
                return;
            }
            crate::workspace_manager::fixture::write_file(
                &directory.join("src").join(&task).join("work.txt"),
                format!("{task} worked\n").as_bytes(),
            );
        }
        "--prompt" => {}
        "gate" => {
            let named = crate::workspace_manager::fixture::git(
                &directory,
                &["rev-parse", "--git-common-dir"],
            );
            let run = std::path::PathBuf::from(
                std::env::var_os("UPSTROKE_TEST_F_RUN_COMMON").expect("the run's common directory"),
            );
            assert_eq!(
                crate::workspace_manager::fixture::canonical(&directory.join(named)),
                crate::workspace_manager::fixture::canonical(&run),
                "the gate's Git reads the run's common directory"
            );
            crate::workspace_manager::fixture::git(&directory, &["cat-file", "-e", "HEAD^{tree}"]);
        }
        other => panic!("a role no shim sets: {other}"),
    }
}

/// The scaffold's answering adapter with a review's prompt on its stdin
/// alone, for T-ENV-TOPO's child on Windows. `AnsweringAdapter::build`
/// passes the prompt as the argument after `--prompt`, and the review pass
/// sends it on stdin too (`stdin_payload`). There the roles are batch
/// shims, and std refuses to start a batch file with an argument holding a
/// newline, which a prompt holds. Dropping only that argument leaves the
/// prompt where every shipped adapter sends it. The stand-in reads neither,
/// as the script reads neither, and everything else is the answering
/// adapter's own.
#[cfg(windows)]
struct FHostedStdinPrompt(crate::engine::topology::scaffold::AnsweringAdapter);

#[cfg(windows)]
impl crate::agent::AgentAdapter for FHostedStdinPrompt {
    fn id(&self) -> &'static str {
        crate::agent::AgentAdapter::id(&self.0)
    }

    fn probe(
        &self,
        runner: &dyn crate::runner::Runner,
    ) -> Result<crate::agent::Caps, UpstrokeError> {
        crate::agent::AgentAdapter::probe(&self.0, runner)
    }

    fn build(
        &self,
        run: &crate::agent::TaskRun,
    ) -> Result<crate::runner::CommandSpec, UpstrokeError> {
        let mut spec = crate::agent::AgentAdapter::build(&self.0, run)?;
        let mut args = std::mem::take(&mut spec.args).into_iter();
        while let Some(arg) = args.next() {
            let prompt = arg == "--prompt";
            spec.args.push(arg);
            if prompt {
                // The prompt itself, which the review pass sends on stdin.
                let _on_stdin = args.next();
            }
        }
        Ok(spec)
    }

    fn parse(
        &self,
        out: &crate::agent::ProcessOutput,
    ) -> Result<crate::ir::Outcome, UpstrokeError> {
        crate::agent::AgentAdapter::parse(&self.0, out)
    }

    fn materialize_permissions(
        &self,
        profile: &crate::ir::WorkerProfile,
        gate_cmds: &[String],
        dir: &std::path::Path,
        stem: &str,
    ) -> Result<Option<PathBuf>, UpstrokeError> {
        crate::agent::AgentAdapter::materialize_permissions(&self.0, profile, gate_cmds, dir, stem)
    }
}

/// `ScaffoldAdapters::new()`, each adapter a [`FHostedStdinPrompt`].
#[cfg(windows)]
struct FHostedStdinPromptAdapters {
    primary: FHostedStdinPrompt,
    second: FHostedStdinPrompt,
}

#[cfg(windows)]
impl FHostedStdinPromptAdapters {
    const fn new() -> Self {
        Self {
            primary: FHostedStdinPrompt(
                crate::engine::topology::scaffold::AnsweringAdapter::passing(
                    crate::engine::topology::scaffold::AGENT,
                ),
            ),
            second: FHostedStdinPrompt(
                crate::engine::topology::scaffold::AnsweringAdapter::passing(
                    crate::engine::topology::scaffold::REVIEW_AGENT,
                ),
            ),
        }
    }
}

#[cfg(windows)]
impl crate::agent::AdapterSource for FHostedStdinPromptAdapters {
    fn get(&self, id: &str) -> Option<&dyn crate::agent::AgentAdapter> {
        if id == crate::engine::topology::scaffold::AGENT {
            Some(&self.primary)
        } else if id == crate::engine::topology::scaffold::REVIEW_AGENT {
            Some(&self.second)
        } else {
            None
        }
    }
}

#[cfg(unix)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in super::super) enum FNoRequest {
    Outage,
    Damaged,
    Opaque,
}

#[cfg(unix)]
struct FPermitted {
    answering: crate::engine::topology::scaffold::AnsweringAdapter,
    production: &'static dyn crate::agent::AgentAdapter,
}

#[cfg(unix)]
impl crate::agent::AgentAdapter for FPermitted {
    fn id(&self) -> &'static str {
        crate::agent::AgentAdapter::id(&self.answering)
    }

    fn probe(
        &self,
        runner: &dyn crate::runner::Runner,
    ) -> Result<crate::agent::Caps, UpstrokeError> {
        crate::agent::AgentAdapter::probe(&self.answering, runner)
    }

    fn build(
        &self,
        run: &crate::agent::TaskRun,
    ) -> Result<crate::runner::CommandSpec, UpstrokeError> {
        crate::agent::AgentAdapter::build(&self.answering, run)
    }

    fn parse(
        &self,
        out: &crate::agent::ProcessOutput,
    ) -> Result<crate::ir::Outcome, UpstrokeError> {
        crate::agent::AgentAdapter::parse(&self.answering, out)
    }

    fn materialize_permissions(
        &self,
        profile: &crate::ir::WorkerProfile,
        gate_cmds: &[String],
        dir: &std::path::Path,
        stem: &str,
    ) -> Result<Option<PathBuf>, UpstrokeError> {
        crate::agent::AgentAdapter::materialize_permissions(
            self.production,
            profile,
            gate_cmds,
            dir,
            stem,
        )
    }
}

#[cfg(unix)]
struct FPermittedAdapters {
    primary: FPermitted,
    second: FPermitted,
}

#[cfg(unix)]
impl FPermittedAdapters {
    fn new() -> Self {
        Self {
            primary: FPermitted {
                answering: crate::engine::topology::scaffold::AnsweringAdapter::passing(
                    crate::engine::topology::scaffold::AGENT,
                ),
                production: &crate::agent::claude::ClaudeCodeAdapter,
            },
            second: FPermitted {
                answering: crate::engine::topology::scaffold::AnsweringAdapter::passing(
                    crate::engine::topology::scaffold::REVIEW_AGENT,
                ),
                production: &crate::agent::copilot::CopilotAdapter,
            },
        }
    }
}

#[cfg(unix)]
impl crate::agent::AdapterSource for FPermittedAdapters {
    fn get(&self, id: &str) -> Option<&dyn crate::agent::AgentAdapter> {
        if id == crate::engine::topology::scaffold::AGENT {
            Some(&self.primary)
        } else if id == crate::engine::topology::scaffold::REVIEW_AGENT {
            Some(&self.second)
        } else {
            None
        }
    }
}

#[cfg(unix)]
struct FDamagingReviews;

#[cfg(unix)]
impl crate::engine::topology::attempt::ReviewPasses for FDamagingReviews {
    fn run(
        &self,
        cx: &crate::review::ReviewCx<'_>,
        runner: &dyn crate::runner::Runner,
        invocations: &crate::review::ReviewInvocations,
    ) -> Result<crate::review::ReviewOutcome, UpstrokeError> {
        if matches!(
            &invocations.pass,
            InvocationId::Sequence {
                sequence,
                role: crate::runner::invocation::SequenceRole::ReviewPass(0),
                ..
            } if *sequence == F_HOSTED_VERIFIED
        ) {
            crate::workspace_manager::fixture::remove_file(&f_entry_of(cx.workspace).join("HEAD"));
        }
        crate::engine::topology::attempt::ReviewPasses::run(
            &crate::engine::attempt::LegacyReviewPasses,
            cx,
            runner,
            invocations,
        )
    }
}

#[cfg(unix)]
struct FOpaqueReviewer {
    host: crate::runner::host::HostRunner,
}

#[cfg(unix)]
impl crate::runner::Runner for FOpaqueReviewer {
    fn run<'a>(
        &'a self,
        request: &'a crate::runner::RunnerRequest,
        call: crate::runner::RunnerCall<'a>,
    ) -> crate::runner::RunFuture<'a> {
        if !matches!(request.role, crate::runner::ExecutionRole::Review) {
            return self.host.run(request, call);
        }
        let never: Result<crate::agent::ProcessOutput, crate::runner::RunnerError> =
            Err(crate::runner::RunnerError::never_started(
                &request.invocation,
                UpstrokeError::Agent {
                    message: "the opaque reviewer starts no process".to_owned(),
                },
            ));
        Box::pin(async move { never })
    }

    fn composed_common_dir(
        &self,
        request: &crate::runner::RunnerRequest,
    ) -> crate::workspace_manager::ComposedCommonDir {
        if matches!(request.role, crate::runner::ExecutionRole::Review) {
            crate::workspace_manager::ComposedCommonDir::Unknown
        } else {
            self.host.composed_common_dir(request)
        }
    }
}

#[cfg(unix)]
pub(in super::super) fn f_hosted_no_request_child(case: FNoRequest) {
    use crate::topology::events::{
        InfrastructureKind, MergePrepared, MergeVerificationStarted, MergeVerificationUnavailable,
        PreparedDisposition, UnavailableCause, UnavailableOutcome, VerificationBasis,
    };
    use crate::workspace_manager::{Slot, SnapshotName};

    let Some(root) = std::env::var_os(F_HOSTED_ROOT).map(std::path::PathBuf::from) else {
        return;
    };
    let below =
        std::path::PathBuf::from(std::env::var_os(F_HOSTED_BASE).expect("the base below the root"));
    let tasks = f_hosted_tasks();
    let env = crate::engine::topology::scaffold::WideEnv::adopted_over(
        crate::workspace_manager::fixture::Fixture::adopt_based(root.clone(), &below),
        &tasks,
        2,
        WidePlans::default(),
    );
    let (_, mut resumed) = env
        .resume(
            "inc-2",
            RecordingRunner::new(),
            crate::engine::topology::select::Ceiling::unlimited(),
        )
        .expect("the run resumes under the linked registry");
    let obstructed = resumed
        .env
        .paths
        .settings()
        .join(format!("integration-s{}-review.json", F_HOSTED_VERIFIED.0));
    crate::workspace_manager::fixture::create_dir(&obstructed);
    let common =
        std::fs::canonicalize(root.join(&below).join(".git")).expect("the run's common directory");
    let relative = std::env::var_os("GIT_COMMON_DIR")
        .is_some_and(|value| std::path::Path::new(&value).is_relative());
    let host = f_hosted_runner(&root, &common, relative);
    let runner: Arc<dyn crate::runner::Runner> = if case == FNoRequest::Opaque {
        Arc::new(FOpaqueReviewer { host })
    } else {
        Arc::new(host)
    };
    let adapters = Arc::new(FPermittedAdapters::new());
    let damaging = case == FNoRequest::Damaged;
    let mut pipelines = resumed.env.pipelines_over(Arc::clone(&runner));
    pipelines.adapters =
        Arc::clone(&adapters) as Arc<dyn crate::agent::AdapterSource + Send + Sync>;
    if damaging {
        pipelines.reviews = Arc::new(FDamagingReviews);
    }
    let seams = crate::engine::topology::run::RunSeams {
        adapters: &*adapters,
        reviews: if damaging {
            &FDamagingReviews
        } else {
            &crate::engine::attempt::LegacyReviewPasses
        },
        ..resumed.env.seams_over(&*runner)
    };
    let mut hooks = resumed.env.hooks();
    let result = resumed
        .run
        .run_concurrently(&seams, &pipelines, &mut hooks, None);
    drop(hooks);
    assert!(
        obstructed.is_dir(),
        "the permission file's path is still the directory planted there"
    );
    let events = resumed.env.durable_events();
    let kinds = kinds_of(&events);
    let canonical_root = std::fs::canonicalize(&root).expect("the canonical scratch root");
    let depth = below.components().count();
    let named = common
        .strip_prefix(&canonical_root)
        .expect("the common directory is below the root")
        .to_path_buf();
    let log = String::from_utf8(std::fs::read(root.join("roles.log")).expect("the roles' log"))
        .expect("a UTF-8 log");
    let mut placed: BTreeMap<(&str, std::path::PathBuf), usize> = BTreeMap::new();
    for line in log.lines() {
        let (role, cwd) = line.split_once(' ').expect("a role and its directory");
        let instance = f_hosted_instance(std::path::Path::new(cwd))
            .unwrap_or_else(|| panic!("{role} ran in a slot instance: {cwd}"));
        *placed.entry((role, instance)).or_insert(0) += 1;
        if relative {
            assert_eq!(
                std::path::Path::new(cwd)
                    .ancestors()
                    .nth(depth)
                    .map(|top| top.join(&named)),
                Some(common.clone()),
                "the relative `GIT_COMMON_DIR` from {role}'s directory {cwd} names the run's \
                 common directory"
            );
        }
    }
    let manager = &resumed.env.fixture.manager;
    let verified = u64::from(F_HOSTED_VERIFIED.0);
    let snapshot = |name| Slot::Snapshot { name };
    let instance_of = |slot: &Slot| {
        f_hosted_instance(&manager.slot_path(slot)).expect("a slot instance's directory")
    };
    let unheard = instance_of(&snapshot(SnapshotName::integration_review(verified, 0)));
    match case {
        FNoRequest::Outage => {
            let progress = result.expect("the run over the host runner completes");
            assert_eq!(outcome_of(&progress), RunOutcome::Complete);
            assert!(
                matches!(
                    progress,
                    Progress::Finished {
                        execution_root_removed: true,
                        ..
                    }
                ),
                "finalization removed every worktree and registration, then the execution root"
            );
            let unavailable: Vec<&MergeVerificationUnavailable> = events
                .iter()
                .filter_map(|event| match &event.body {
                    TopologyEventBody::MergeVerificationUnavailable { data } => Some(data),
                    _ => None,
                })
                .collect();
            let [deferred] = unavailable.as_slice() else {
                panic!("exactly one verification was unavailable: {kinds:?}");
            };
            assert!(
                deferred.sequence == F_HOSTED_VERIFIED
                    && matches!(
                        deferred.cause,
                        UnavailableCause::Infrastructure {
                            kind: InfrastructureKind::ReviewUnavailable,
                        }
                    )
                    && matches!(deferred.outcome, UnavailableOutcome::Deferred { defers: 1 }),
                "sequence 1's reviewer outage took the ordinary unavailable route, deferred \
                 once: {deferred:?}"
            );
            let [charged] = deferred.reviews.as_slice() else {
                panic!("the outage's one review pass was charged: {deferred:?}");
            };
            assert!(
                matches!(
                    charged.outcome,
                    crate::events::ReviewPassOutcome::Unavailable
                ) && charged.cost_usd.is_none(),
                "charged as unavailable, with no cost: {charged:?}"
            );
            let started: Vec<&MergeVerificationStarted> = events
                .iter()
                .filter_map(|event| match &event.body {
                    TopologyEventBody::MergeVerificationStarted { data } => Some(data),
                    _ => None,
                })
                .collect();
            let [first, again] = started.as_slice() else {
                panic!("the deferred integration was verified again: {kinds:?}");
            };
            assert!(
                first.sequence == F_HOSTED_VERIFIED
                    && again.sequence != F_HOSTED_VERIFIED
                    && again.candidate.key == first.candidate.key
                    && matches!(first.basis, VerificationBasis::StaleClean { .. })
                    && matches!(again.basis, VerificationBasis::StaleClean { .. }),
                "one candidate's stale integration, verified at sequence 1 and again: \
                 {started:?}"
            );
            let outage = kinds
                .iter()
                .position(|seen| *seen == "merge_verification_unavailable");
            let waited = kinds.iter().position(|seen| *seen == "defer_wait_elapsed");
            let verified_again = kinds
                .iter()
                .rposition(|seen| *seen == "merge_verification_started");
            assert!(
                outage.is_some() && outage < waited && waited < verified_again,
                "the outage, then the backoff's wait, then the verification again: {kinds:?}"
            );
            let prepared: Vec<&MergePrepared> = events
                .iter()
                .filter_map(|event| match &event.body {
                    TopologyEventBody::MergePrepared { data } => Some(&**data),
                    _ => None,
                })
                .collect();
            let [fast, stale] = prepared.as_slice() else {
                panic!("both tasks' merges were prepared: {kinds:?}");
            };
            assert!(
                fast.sequence == SequenceId(0)
                    && fast.disposition == PreparedDisposition::Fast
                    && stale.sequence == again.sequence
                    && stale.key == first.candidate.key
                    && stale.disposition == PreparedDisposition::StaleClean
                    && stale.verification.as_ref().is_some_and(|record| {
                        record.passed() && record.gates_passed && record.reviews.len() == 1
                    }),
                "the first merge was fast, and the deferred candidate's was prepared on its \
                 passing verification when verified again: {prepared:?}"
            );
            assert_eq!(count(&events, "task_merged"), 2, "{kinds:?}");
            assert!(
                resumed.run.invocations_balance(),
                "every request the run admitted was ended"
            );
            let retried = u64::from(again.sequence.0);
            let expected: BTreeMap<(&str, std::path::PathBuf), usize> = f_hosted_placements()
                .into_iter()
                .filter(|(_, slot, _)| instance_of(slot) != unheard)
                .chain([
                    ("gate", snapshot(SnapshotName::integration(retried)), 1),
                    (
                        "--prompt",
                        snapshot(SnapshotName::integration_review(retried, 0)),
                        1,
                    ),
                ])
                .map(|(role, slot, times)| ((role, instance_of(&slot)), times))
                .collect();
            assert_eq!(
                placed, expected,
                "each role ran over the host runner in its phase's slot, sequence 1's review \
                 pass ran no process, and the verification again ran its gate and review: {log}"
            );
        }
        FNoRequest::Damaged => {
            let message = match result {
                Err(UpstrokeError::RegistryRefused { message }) => message,
                other => panic!("the damaged registration is refused: {other:?}: {kinds:?}"),
            };
            assert!(
                message.contains("the verdict of review pass 0")
                    && message.contains("HEAD cannot be read"),
                "the refusal names the pass and the damage: {message}"
            );
            assert_eq!(
                count(&events, "merge_verification_unavailable"),
                0,
                "{kinds:?}"
            );
            assert!(
                events.iter().any(|event| matches!(
                    &event.body,
                    TopologyEventBody::MergeVerificationStarted { data }
                        if data.sequence == F_HOSTED_VERIFIED
                )),
                "sequence 1's verification began: {kinds:?}"
            );
            let gated = instance_of(&snapshot(SnapshotName::integration(verified)));
            assert_eq!(
                placed.get(&("gate", gated)),
                Some(&1),
                "the verification's gate ran: {log}"
            );
            assert!(
                !placed.keys().any(|(_, instance)| *instance == unheard),
                "the review pass handed its runner no request: {log}"
            );
        }
        FNoRequest::Opaque => {
            let message = match result {
                Err(UpstrokeError::RegistryRefused { message }) => message,
                other => panic!("the opaque reviewer's pass is refused: {other:?}: {kinds:?}"),
            };
            assert!(
                message.contains("the verdict of review pass 0")
                    && message.contains("which is not this repository's common git dir"),
                "an admitted request whose runner reported nothing keeps the original rule: \
                 {message}"
            );
            assert!(
                !placed.keys().any(|(role, _)| *role == "--prompt"),
                "no review process started: {log}"
            );
        }
    }
    let Wide { run, env } = resumed;
    drop(run);
    let crate::engine::topology::scaffold::WideEnv { fixture, .. } = env;
    std::mem::forget(fixture);
}

#[cfg(unix)]
struct HostHeld {
    host: crate::runner::host::HostRunner,
    pids: std::path::PathBuf,
}

#[cfg(unix)]
impl crate::runner::Runner for HostHeld {
    fn run<'a>(
        &'a self,
        request: &'a crate::runner::RunnerRequest,
        call: crate::runner::RunnerCall<'a>,
    ) -> crate::runner::RunFuture<'a> {
        let pidfile = self
            .pids
            .join(format!("{}.pid", request.invocation.render()));
        let held = crate::runner::RunnerRequest {
            command: crate::runner::CommandSpec::new("sh")
                .arg("-c")
                .arg("echo $$ > \"$1\"; exec sleep 600")
                .arg("held")
                .arg(pidfile.to_string_lossy()),
            timeout: Duration::from_secs(900),
            ..request.clone()
        };
        let parts = call.into_parts();
        Box::pin(async move {
            let call = crate::runner::RunnerCall::new(parts.cancellation)
                .holding_cleanup_leases(parts.leases);
            self.host.run(&held, call).await
        })
    }
}

#[cfg(unix)]
pub(in super::super) fn hosted_child(parent: &crate::engine::topology::scaffold::ParentSide) {
    let pids = std::path::PathBuf::from(child_env("UPSTROKE_TEST_CHILD_PIDS"));
    let tasks = three();
    let mut wide = Wide::durable(
        "coordinator-child-host",
        &tasks,
        3,
        WidePlans::default(),
        RecordingRunner::new(),
    );
    parent.event(&serde_json::json!({
        "root": wide.env.fixture.root.to_string_lossy(),
    }));
    let runner: std::sync::Arc<dyn crate::runner::Runner> = std::sync::Arc::new(HostHeld {
        host: crate::runner::host::HostRunner::new(),
        pids,
    });
    let pipelines = wide.env.pipelines_over(std::sync::Arc::clone(&runner));
    let mut hooks = wide.env.hooks();
    let ended =
        wide.run
            .run_concurrently(&wide.env.seams_over(&*runner), &pipelines, &mut hooks, None);
    panic!("the parent kills this coordinator while its processes run; it ended {ended:?}");
}

pub(in super::super) fn within(bound: Duration, what: &str, done: impl Fn() -> bool) {
    let started = std::time::Instant::now();
    while !done() {
        assert!(started.elapsed() < bound, "{what} within {bound:?}");
        crate::workspace_manager::fixture::rest_within(
            Duration::from_millis(20),
            bound.saturating_sub(started.elapsed()),
        );
    }
}

#[cfg(unix)]
pub(in super::super) fn censused(host: &crate::runner::container::FakeRuntime) -> usize {
    host.journal()
        .iter()
        .filter(|entry| entry.op == crate::runner::container::runtime::RuntimeOp::ListByLabel)
        .count()
}
