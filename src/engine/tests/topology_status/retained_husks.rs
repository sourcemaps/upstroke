#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::super::*;
use super::{ExclusionState, public_snapshot_in, put_exclusion};

const RETAINED_HUSK_PRODUCER: &str = "engine::topology::create::tests::create_kill_child";

fn retained_p5b_husk(root: &Path) -> String {
    let exe = std::env::current_exe().expect("the test binary");
    let mut command = CommandSpec::new(exe.to_string_lossy().into_owned());
    command.args = [
        "--exact",
        RETAINED_HUSK_PRODUCER,
        "--ignored",
        "--nocapture",
        "--test-threads",
        "1",
    ]
    .map(str::to_owned)
    .to_vec();
    command.env = vec![
        (
            "UPSTROKE_TEST_KILL_DIR".to_owned(),
            root.to_string_lossy().into_owned(),
        ),
        ("UPSTROKE_TEST_KILL_SITE".to_owned(), "p5b".to_owned()),
    ];
    let request = crate::runner::gate_request(
        command,
        root.to_path_buf(),
        Duration::from_secs(120),
        crate::runner::InvocationId::attempt(
            crate::topology::registry::TaskKey(0),
            crate::topology::events::GenerationId(0),
            crate::topology::events::AttemptNumber(1),
            crate::runner::invocation::AttemptRole::Gate(0),
            0,
        ),
    );
    let output =
        crate::runner::Runner::run_blocking(&crate::runner::host::HostRunner::new(), &request)
            .expect("the producer starts");
    assert!(
        !output.timed_out,
        "the producer outlived its bound: {output:?}"
    );
    assert_ne!(
        output.code,
        Some(0),
        "the producer must have died at P5b: {output:?}"
    );

    let repo = root.join("repo");
    let [husk]: [String; 1] =
        rundir::run_dir_names(&repo)
            .try_into()
            .unwrap_or_else(|names: Vec<String>| {
                panic!("the producer made one run directory: {names:?}")
            });
    let public = rundir::public_dir(&repo, &husk);
    let private = fs::canonicalize(root.join("private"))
        .expect("the creation private root")
        .join("runs")
        .join(&husk);
    assert!(
        private.join(rundir::COMMIT_RECORD).is_file(),
        "the commit record is what makes this the P5b prefix"
    );
    assert!(
        fs::read(public.join(rundir::EVENT_LOG))
            .expect("the log exists")
            .is_empty(),
        "nothing was appended"
    );
    assert_eq!(rundir::classify_run_dir(&public), rundir::RunDirClass::Husk);
    let report = rundir::husk_report(
        &repo,
        &husk,
        &rundir::RepoKey::v1(&root.join("git-dir")),
        &root.join("private"),
    );
    assert!(
        matches!(
            report.disposition,
            rundir::HuskDisposition::Retained(rundir::RetainReason::PossiblyCommitted)
        ),
        "{:?}",
        report.disposition
    );
    husk
}

const WORKTREE_LEASE_CONTENDER: &str = "engine::tests::topology_status::worktree_lease_contender";

const CONTENDER_REPO: &str = "UPSTROKE_TEST_CONTENDER_REPO";

const CONTENDER_GIT_DIR: &str = "UPSTROKE_TEST_CONTENDER_GIT_DIR";

const CONTENDER_TOOK: &str = "worktree lease contender: took the lease and gave it back";

const CONTENDER_REFUSED: &str = "worktree lease contender: refused: ";

#[derive(Debug, PartialEq, Eq)]
enum Contended {
    Took,
    Refused(String),
}

fn contend_for_the_worktree_lease(
    repo: &Path,
    git_dir: &Path,
    scratch: &Path,
    case: &str,
) -> Contended {
    let exe = std::env::current_exe().expect("the test binary");
    let mut command = CommandSpec::new(exe.to_string_lossy().into_owned());
    command.args = [
        "--exact",
        WORKTREE_LEASE_CONTENDER,
        "--ignored",
        "--nocapture",
        "--test-threads",
        "1",
    ]
    .map(str::to_owned)
    .to_vec();
    command.env = vec![
        (
            CONTENDER_REPO.to_owned(),
            repo.to_string_lossy().into_owned(),
        ),
        (
            CONTENDER_GIT_DIR.to_owned(),
            git_dir.to_string_lossy().into_owned(),
        ),
    ];
    let request = crate::runner::gate_request(
        command,
        scratch.to_path_buf(),
        Duration::from_secs(120),
        crate::runner::InvocationId::attempt(
            crate::topology::registry::TaskKey(0),
            crate::topology::events::GenerationId(0),
            crate::topology::events::AttemptNumber(1),
            crate::runner::invocation::AttemptRole::Gate(0),
            0,
        ),
    );
    let output =
        crate::runner::Runner::run_blocking(&crate::runner::host::HostRunner::new(), &request)
            .unwrap_or_else(|error| panic!("{case}: the lease contender did not run: {error}"));
    assert!(
        !output.timed_out && output.code == Some(0) && output.stdout.contains("1 passed"),
        "{case}: the lease contender did not run to its end: {output:?}"
    );
    if output.stderr.contains(CONTENDER_TOOK) {
        return Contended::Took;
    }
    let refused = output
        .stderr
        .lines()
        .find_map(|line| line.strip_prefix(CONTENDER_REFUSED))
        .unwrap_or_else(|| panic!("{case}: the lease contender said neither: {output:?}"));
    Contended::Refused(refused.to_owned())
}

fn assert_the_lease_is(held: bool, repo: &Path, git_dir: &Path, scratch: &Path, case: &str) {
    let contended = contend_for_the_worktree_lease(repo, git_dir, scratch, case);
    if !held {
        assert_eq!(
            contended,
            Contended::Took,
            "{case}: another process could not take the free worktree lease"
        );
        return;
    }
    let Contended::Refused(refusal) = &contended else {
        panic!("{case}: another process took the worktree lease this test holds");
    };
    assert!(
        refusal.contains("is already driving worktree"),
        "{case}: the contender was refused for another reason: {refusal}"
    );
    if cfg!(unix) {
        let holder = format!("(pid {})", std::process::id());
        assert!(
            refusal.contains(&holder),
            "{case}: the lease's holder is not this process {holder}: {refusal}"
        );
    }
}

pub(super) fn worktree_lease_contender() {
    let (Some(repo), Some(git_dir)) = (
        crate::util::test_ambient::env_var_os(CONTENDER_REPO).map(PathBuf::from),
        crate::util::test_ambient::env_var_os(CONTENDER_GIT_DIR).map(PathBuf::from),
    ) else {
        return;
    };
    match WorktreeLock::acquire_in(&repo, &git_dir) {
        Ok(lease) => {
            drop(lease);
            crate::workspace_manager::fixture::say(CONTENDER_TOOK);
        }
        Err(refused) => {
            crate::workspace_manager::fixture::say(&format!("{CONTENDER_REFUSED}{refused}"));
        }
    }
}

pub(super) fn a_retained_schema_4_husk_is_refused_before_any_root_is_published() {
    use crate::engine::topology::entry::route_resume;

    let (_legacy_tree, legacy_repo, legacy_run) = parked_run("topology-husk-legacy");
    assert!(
        route_resume(&resume_options(&legacy_repo, &legacy_run))
            .expect("a resolved legacy run routes")
            .is_none(),
        "the control: a resolved legacy run routes to the legacy lines"
    );
    put_include(&private_root_for(&legacy_repo), IncludeState::Absent);
    let report = resume_answering(&legacy_repo, &legacy_run, Effect::EditFile);
    assert_eq!(report.outcome(), RunOutcome::Complete, "{report:#?}");
    assert_eq!(
        fs::read(include_for(&legacy_repo)).expect("the include"),
        crate::runner::host::RECORDED_OBJECTS_INCLUDE,
        "the control: the legacy lines published the include as before"
    );

    let (tree, repo) = temp_engine_repo("topology-husk-refusal");
    let husk = retained_p5b_husk(tree.path());
    let creation_root = tree.path().join("private");
    let named = private_root_for(&repo);
    fs_create_dir_all(&named).expect("the root the resume names");
    assert_ne!(
        fs::canonicalize(&creation_root).expect("the creation root"),
        fs::canonicalize(&named).expect("the named root"),
        "the premise: the resume names a root the husk was not created under"
    );
    let says = rundir::resolve_run_id(&repo, &husk)
        .expect_err("the premise: the resolver refuses the husk's exact id")
        .to_string();
    assert!(
        says.contains(&format!("`{husk}` never recorded a committed run_started")),
        "the premise: the resolver's husk sentence names this run: {says}"
    );
    let resume = resume_options(&repo, &husk);
    let stub = ObservedStub::new(0);
    let source = BorrowedObserved(&stub);
    let git_dir = repo.join(".git");
    drop(WorktreeLock::acquire(&repo).expect("the lease, taken once so that its file exists"));
    assert!(
        git_dir.join("upstroke-worktree.lock").is_file(),
        "the premise: the lease's own file exists before the first snapshot of .git, so no lease \
         taken below creates anything there"
    );

    for held in [false, true] {
        for exclusion in [ExclusionState::Absent, ExclusionState::Changed] {
            for include in [IncludeState::Absent, IncludeState::Changed] {
                put_exclusion(&repo, exclusion);
                put_include(&named, include);
                let case =
                    format!("lease held {held}, exclusion {exclusion:?}, include {include:?}");
                let git = private_snapshot_in(&git_dir, &case);
                let lease = held.then(|| WorktreeLock::acquire(&repo).expect("the test's lease"));
                assert_the_lease_is(
                    held,
                    &repo,
                    &git_dir,
                    tree.path(),
                    &format!("{case}, before the resume"),
                );
                let selected = private_snapshot_in(&named, &case);
                let created = private_snapshot_in(&creation_root, &case);
                let checkout = public_snapshot_in(&repo, &case);
                let refused = resume_with(&resume, &source);
                let selected_after = private_snapshot_in(&named, &case);
                let created_after = private_snapshot_in(&creation_root, &case);
                let checkout_after = public_snapshot_in(&repo, &case);
                if held {
                    assert_the_lease_is(
                        true,
                        &repo,
                        &git_dir,
                        tree.path(),
                        &format!("{case}, after the resume and every observation under the lease"),
                    );
                }
                drop(lease);
                let git_after = private_snapshot_in(&git_dir, &case);
                for (place, before, after) in [
                    ("under the root it names", &selected, &selected_after),
                    ("under the husk's creation root", &created, &created_after),
                    ("in the checkout", &checkout, &checkout_after),
                    ("in the checkout's Git directory", &git, &git_after),
                ] {
                    let moved = moved_entries(before, after);
                    assert!(
                        moved.is_empty(),
                        "{case}: the husk's resume wrote {place}: {moved:?}"
                    );
                }
                assert!(
                    stub.built().is_empty(),
                    "{case}: a worker or reviewer was built"
                );
                let refused = refused.expect_err("a husk has no run to open");
                assert_eq!(
                    refused.to_string(),
                    says,
                    "{case}: not the resolver's own refusal"
                );
            }
        }
    }
}

#[cfg(unix)]
const DEFAULT_ROOT_HUSK_REPO: &str = "UPSTROKE_DEFAULT_ROOT_HUSK_REPO";

#[cfg(unix)]
const DEFAULT_ROOT_HUSK_RUN: &str = "UPSTROKE_DEFAULT_ROOT_HUSK_RUN";

#[cfg(unix)]
const DEFAULT_ROOT_HUSK_CREATION_ROOT: &str = "UPSTROKE_DEFAULT_ROOT_HUSK_CREATION_ROOT";

#[cfg(unix)]
const DEFAULT_ROOT_HUSK_DONE: &str =
    "default-root husk resume: refused in both default-root states, the lease free and held";

#[cfg(unix)]
pub(super) fn a_retained_schema_4_husk_resumed_over_the_default_root_creates_nothing_under_home() {
    let (tree, repo) = temp_engine_repo("topology-husk-default-root");
    let husk = retained_p5b_husk(tree.path());
    let creation_root = tree.path().join("private");
    let home = tree.path().join("child-home");
    fs_create_dir(&home).expect("the child's home");
    let ended = crate::agent::proc::test_support::run_test_isolated(
        "engine::tests::topology_status::default_root_husk_resume_child",
        &[
            ("HOME", home.as_os_str()),
            ("USERPROFILE", home.as_os_str()),
            (DEFAULT_ROOT_HUSK_REPO, repo.as_os_str()),
            (DEFAULT_ROOT_HUSK_RUN, std::ffi::OsStr::new(husk.as_str())),
            (DEFAULT_ROOT_HUSK_CREATION_ROOT, creation_root.as_os_str()),
        ],
        Duration::from_secs(300),
    );
    assert!(
        ended.status.is_some_and(|status| status.success())
            && ended.stdout.contains("1 passed")
            && ended.stderr.contains(DEFAULT_ROOT_HUSK_DONE),
        "the default-root husk resume, refused before anything was published: {ended}"
    );
}

#[cfg(unix)]
pub(super) fn default_root_husk_resume_child() {
    let (Some(repo), Some(run_id), Some(creation_root)) = (
        crate::util::test_ambient::env_var_os(DEFAULT_ROOT_HUSK_REPO).map(PathBuf::from),
        crate::util::test_ambient::env_var(DEFAULT_ROOT_HUSK_RUN).ok(),
        crate::util::test_ambient::env_var_os(DEFAULT_ROOT_HUSK_CREATION_ROOT).map(PathBuf::from),
    ) else {
        return;
    };
    let home = PathBuf::from(
        crate::util::test_ambient::env_var_os("HOME").expect("the parent names the home"),
    );
    let root = rundir::default_private_root();
    assert_eq!(
        root,
        home.join(".upstroke"),
        "the premise: the default root hangs from this home"
    );
    assert!(
        fs::symlink_metadata(&root).is_err(),
        "the premise: no default root exists yet"
    );
    assert!(
        !creation_root.starts_with(&home),
        "the premise: the husk was created under a root outside this home"
    );
    let says = rundir::resolve_run_id(&repo, &run_id)
        .expect_err("the premise: the resolver refuses the husk's exact id")
        .to_string();
    let mut resume = resume_options(&repo, &run_id);
    resume.private_root = None;
    let stub = ObservedStub::new(0);
    let source = BorrowedObserved(&stub);
    let git_dir = repo.join(".git");
    let scratch = repo.parent().expect("the checkout's fixture tree");
    drop(WorktreeLock::acquire(&repo).expect("the lease, taken once so that its file exists"));
    assert!(
        git_dir.join("upstroke-worktree.lock").is_file(),
        "the premise: the lease's own file exists before the first snapshot of .git, so no lease \
         taken below creates anything there"
    );

    for state in ["no default root", "a default root holding another include"] {
        if state != "no default root" {
            put_include(&root, IncludeState::Changed);
        }
        for held in [false, true] {
            let case = format!("{state}, lease held {held}");
            let git = private_snapshot_in(&git_dir, &case);
            let lease = held.then(|| WorktreeLock::acquire(&repo).expect("the test's lease"));
            assert_the_lease_is(
                held,
                &repo,
                &git_dir,
                scratch,
                &format!("{case}, before the resume"),
            );
            let homes = private_snapshot_in(&home, &case);
            let created = private_snapshot_in(&creation_root, &case);
            let checkout = public_snapshot_in(&repo, &case);
            let refused = resume_with(&resume, &source);
            let homes_after = private_snapshot_in(&home, &case);
            let created_after = private_snapshot_in(&creation_root, &case);
            let checkout_after = public_snapshot_in(&repo, &case);
            if held {
                assert_the_lease_is(
                    true,
                    &repo,
                    &git_dir,
                    scratch,
                    &format!("{case}, after the resume and every observation under the lease"),
                );
            }
            drop(lease);
            let git_after = private_snapshot_in(&git_dir, &case);
            for (place, before, after) in [
                ("under the home", &homes, &homes_after),
                ("under the husk's creation root", &created, &created_after),
                ("in the checkout", &checkout, &checkout_after),
                ("in the checkout's Git directory", &git, &git_after),
            ] {
                let moved = moved_entries(before, after);
                assert!(
                    moved.is_empty(),
                    "{case}: the husk's resume wrote {place}: {moved:?}"
                );
            }
            assert!(
                stub.built().is_empty(),
                "{case}: a worker or reviewer was built"
            );
            let refused = refused.expect_err("a husk has no run to open");
            assert_eq!(
                refused.to_string(),
                says,
                "{case}: not the resolver's own refusal"
            );
        }
    }
    crate::workspace_manager::fixture::say(DEFAULT_ROOT_HUSK_DONE);
}
