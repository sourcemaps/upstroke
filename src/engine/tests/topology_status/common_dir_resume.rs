#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

#[cfg(unix)]
use super::super::*;
#[cfg(unix)]
use super::{ExclusionState, assert_admitted_and_published, public_snapshot, put_exclusion};

#[cfg(unix)]
fn manager_today(repo: &Path, run_id: &str) -> crate::workspace_manager::WorkspaceManager {
    let root = crate::engine::topology::recover::chain::RootDerived::derive(repo, run_id, None)
        .expect("the run's recorded root");
    let first = first_line_of_the_log(repo, run_id);
    let incarnation = first["data"]["incarnation"]
        .as_str()
        .expect("the run records its incarnation");
    crate::workspace_manager::WorkspaceManager::derive(
        repo,
        root.private_root(),
        run_id,
        incarnation,
    )
    .expect("the run's workspace manager")
}

#[cfg(unix)]
fn retain_execution_root(repo: &Path, run_id: &str) {
    let manager = manager_today(repo, run_id);
    assert_eq!(
        manager.execution_root(),
        recorded_execution_root(repo, run_id),
        "the premise: the run's own namespace derives the root it recorded"
    );
    manager
        .create_execution_root(&mut crate::workspace_manager::NoHooks)
        .expect("the retained scaffolding");
}

#[cfg(unix)]
fn copy_common_dir(from: &Path, to: &Path) {
    let mut pending = vec![(from.to_path_buf(), to.to_path_buf())];
    while let Some((source, target)) = pending.pop() {
        fs_create_dir(&target).expect("a directory of the copy");
        for entry in fs::read_dir(&source).expect("a directory of the common directory") {
            let entry = entry.expect("a directory entry");
            let name = entry.file_name();
            if source == from && (name == "worktrees" || name == "upstroke-worktree.lock") {
                continue;
            }
            let kind = entry.file_type().expect("the entry's type");
            if kind.is_dir() {
                pending.push((entry.path(), target.join(&name)));
            } else if kind.is_file() {
                fs_copy(entry.path(), target.join(&name)).expect("a file of the copy");
            } else {
                panic!(
                    "{} is neither a file nor a directory",
                    entry.path().display()
                );
            }
        }
    }
}

#[cfg(unix)]
type Places = Vec<(
    &'static str,
    std::collections::BTreeMap<PathBuf, PrivateEntry>,
)>;

#[cfg(unix)]
fn common_dir_fixture(repo: &Path, other: &Path) -> Places {
    vec![
        ("in the checkout", public_snapshot(repo)),
        (
            "in the checkout's Git directory",
            private_snapshot(&repo.join(".git")),
        ),
        (
            "under the private root",
            private_snapshot(&private_root_for(repo)),
        ),
        ("in the other common directory", private_snapshot(other)),
    ]
}

#[cfg(unix)]
fn moved_in(before: &Places, after: &Places) -> Vec<String> {
    before
        .iter()
        .zip(after)
        .flat_map(|((place, earlier), (_, later))| {
            moved_entries(earlier, later)
                .into_iter()
                .map(move |moved| format!("{place}: {moved}"))
        })
        .collect()
}

#[cfg(unix)]
fn assert_admitted_at_the_recorded_roots(repo: &Path, open: &str, finished: &str) {
    for run_id in [open, finished] {
        assert_eq!(
            manager_today(repo, run_id).execution_root(),
            recorded_execution_root(repo, run_id),
            "the premise: this Git environment derives the root `{run_id}` recorded"
        );
    }
    let namespaces = execution_namespaces(repo);
    let stub = ObservedStub::new(0);
    let source = BorrowedObserved(&stub);

    let mut resume = resume_options(repo, open);
    resume.private_root = None;
    let report = assert_admitted_and_published(repo, || resume_with(&resume, &source));
    assert_eq!(report.run_id, open);

    let residue = recorded_execution_root(repo, finished);
    assert!(
        residue.is_dir(),
        "the premise: the finished run's root is retained"
    );
    let mut resume = resume_options(repo, finished);
    resume.private_root = None;
    let refused = resume_with(&resume, &source).expect_err("a finished run does not continue");
    assert!(
        refused.to_string().contains("already finished"),
        "the finished run was finalized: {refused}"
    );
    assert!(
        fs::symlink_metadata(&residue).is_err(),
        "finalization reclaimed the root the run recorded: {refused}"
    );
    assert_eq!(
        execution_namespaces(repo),
        namespaces,
        "the admitted resumes made no other namespace"
    );
}

#[cfg(unix)]
const COMMON_DIR_REPO: &str = "UPSTROKE_COMMON_DIR_REPO";

#[cfg(unix)]
const COMMON_DIR_OPEN_RUN: &str = "UPSTROKE_COMMON_DIR_OPEN_RUN";

#[cfg(unix)]
const COMMON_DIR_FINISHED_RUN: &str = "UPSTROKE_COMMON_DIR_FINISHED_RUN";

#[cfg(unix)]
const COMMON_DIR_REFUSED: &str =
    "common-dir resume: both runs refused under another common directory, nothing changed";

#[cfg(unix)]
const COMMON_DIR_ADMITTED: &str =
    "common-dir resume: admitted and finalized at the roots the runs recorded";

#[cfg(unix)]
pub(super) fn a_schema_4_resume_under_another_effective_common_directory_refuses_before_any_effect()
{
    let (tree, repo) = temp_engine_repo("topology-common-dir");
    let park = || {
        let stub = ObservedStub::new(1);
        let parked =
            run_with(&topology_options(&repo), &BorrowedObserved(&stub)).expect("the run parks");
        assert_eq!(parked.outcome(), RunOutcome::Parked, "{parked:#?}");
        until_released(&repo, &parked.run_id);
        parked.run_id
    };
    let open = park();
    let open_absolute = park();
    let open_relative = park();
    let open_unchanged = park();
    let finished = {
        let stub = ObservedStub::new(0);
        let report = run_with(&topology_options(&repo), &BorrowedObserved(&stub))
            .expect("the run completes");
        assert_eq!(report.outcome(), RunOutcome::Complete, "{report:#?}");
        until_released(&repo, &report.run_id);
        report.run_id
    };
    assert!(
        fs::symlink_metadata(recorded_execution_root(&repo, &finished)).is_err(),
        "the premise: finalization pruned the finished run's root"
    );
    retain_execution_root(&repo, &finished);
    let isolated = |test: &str, common: &std::ffi::OsStr, open: &str| {
        crate::agent::proc::test_support::run_test_isolated(
            test,
            &[
                ("GIT_COMMON_DIR", common),
                (COMMON_DIR_REPO, repo.as_os_str()),
                (COMMON_DIR_OPEN_RUN, std::ffi::OsStr::new(open)),
                (
                    COMMON_DIR_FINISHED_RUN,
                    std::ffi::OsStr::new(finished.as_str()),
                ),
            ],
            Duration::from_secs(300),
        )
    };

    let checkout_common =
        fs::canonicalize(repo.join(".git")).expect("the checkout's common directory");
    for (spelling, value, run_id) in [
        ("absolute", checkout_common.as_os_str(), &open_absolute),
        ("relative", std::ffi::OsStr::new(".git"), &open_relative),
    ] {
        let admitted = isolated(
            "engine::tests::topology_status::common_dir_admitted_resume_child",
            value,
            run_id,
        );
        assert!(
            admitted.status.is_some_and(|status| status.success())
                && admitted.stdout.contains("1 passed")
                && admitted.stderr.contains(COMMON_DIR_ADMITTED),
            "the control: the checkout's own common directory, spelled {spelling}: {admitted}"
        );
        retain_execution_root(&repo, &finished);
    }
    assert_admitted_at_the_recorded_roots(&repo, &open_unchanged, &finished);
    retain_execution_root(&repo, &finished);

    let other = tree.path().join("common-b");
    copy_common_dir(&repo.join(".git"), &other);
    let other = fs::canonicalize(&other).expect("the other common directory");
    let refused = isolated(
        "engine::tests::topology_status::common_dir_refused_resume_child",
        other.as_os_str(),
        &open,
    );
    assert!(
        refused.status.is_some_and(|status| status.success())
            && refused.stdout.contains("1 passed")
            && refused.stderr.contains(COMMON_DIR_REFUSED),
        "under another common directory both resumes refuse before any effect: {refused}"
    );
}

#[cfg(unix)]
pub(super) fn common_dir_refused_resume_child() {
    let (Some(repo), Some(open), Some(finished), Some(other)) = (
        crate::util::test_ambient::env_var_os(COMMON_DIR_REPO).map(PathBuf::from),
        crate::util::test_ambient::env_var(COMMON_DIR_OPEN_RUN).ok(),
        crate::util::test_ambient::env_var(COMMON_DIR_FINISHED_RUN).ok(),
        crate::util::test_ambient::env_var_os("GIT_COMMON_DIR").map(PathBuf::from),
    ) else {
        return;
    };
    assert!(
        other.is_absolute() && !other.starts_with(&repo),
        "the premise: this process's Git environment names another common directory, absolute \
         and outside the checkout: {}",
        other.display()
    );
    let git_dir = Workspace::open(&repo)
        .expect("the checkout")
        .worktree_git_dir()
        .expect("its Git directory");
    let physical = rundir::RepoKey::for_worktree_git_dir(&git_dir)
        .expect("the checkout's physical repository key");
    assert!(
        recorded_execution_root(&repo, &finished).is_dir(),
        "the premise: the finished run's root is retained"
    );
    let stub = ObservedStub::new(0);
    let source = BorrowedObserved(&stub);

    for (what, run_id) in [("the open run", &open), ("the finished run", &finished)] {
        let owner: serde_json::Value = serde_json::from_slice(
            &fs::read(private_dir_of(&repo, run_id).join(rundir::OWNER_RECORD))
                .expect("the owner record"),
        )
        .expect("an owner record");
        assert_eq!(
            owner["repo_key"].as_str(),
            Some(physical.as_str()),
            "the premise: {what}'s owner record names the checkout's physical key"
        );
        let recorded = recorded_execution_root(&repo, run_id);
        let manager = manager_today(&repo, run_id);
        assert_eq!(
            manager.common_git_dir(),
            other.as_path(),
            "the premise: today's manager of {what} takes the other common directory"
        );
        assert_ne!(
            manager.execution_root(),
            recorded.as_path(),
            "the premise: and derives another execution root than {what} recorded"
        );
        let mut resume = resume_options(&repo, run_id);
        resume.private_root = None;
        for exclusion in [ExclusionState::Absent, ExclusionState::Changed] {
            for include in [IncludeState::Absent, IncludeState::Changed] {
                put_exclusion(&repo, exclusion);
                put_include(&private_root_for(&repo), include);
                let before = common_dir_fixture(&repo, &other);
                let refused = resume_with(&resume, &source);
                let after = common_dir_fixture(&repo, &other);
                let case = format!("{what}, exclusion {exclusion:?}, include {include:?}");
                let moved = moved_in(&before, &after);
                assert!(
                    moved.is_empty(),
                    "{case}: the resume under another common directory wrote {moved:?}"
                );
                assert!(
                    stub.built().is_empty(),
                    "{case}: a worker or reviewer was built"
                );
                let refused = refused
                    .expect_err("a resume never adopts another root")
                    .to_string();
                for named in [
                    format!(
                        "run `{run_id}` records its execution root as {}",
                        recorded.display()
                    ),
                    format!(
                        "derives {} for it today",
                        manager.execution_root().display()
                    ),
                    format!(
                        "canonical private root {}",
                        manager.private_root().display()
                    ),
                    format!(
                        "effective common directory {}",
                        manager.common_git_dir().display()
                    ),
                ] {
                    assert!(
                        refused.contains(&named),
                        "{case}: the refusal names `{named}`: {refused}"
                    );
                }
            }
        }
    }
    crate::workspace_manager::fixture::say(COMMON_DIR_REFUSED);
}

#[cfg(unix)]
pub(super) fn common_dir_admitted_resume_child() {
    let (Some(repo), Some(open), Some(finished)) = (
        crate::util::test_ambient::env_var_os(COMMON_DIR_REPO).map(PathBuf::from),
        crate::util::test_ambient::env_var(COMMON_DIR_OPEN_RUN).ok(),
        crate::util::test_ambient::env_var(COMMON_DIR_FINISHED_RUN).ok(),
    ) else {
        return;
    };
    assert!(
        crate::util::test_ambient::env_var_os("GIT_COMMON_DIR").is_some(),
        "the premise: this process's Git environment names a common directory"
    );
    assert_admitted_at_the_recorded_roots(&repo, &open, &finished);
    crate::workspace_manager::fixture::say(COMMON_DIR_ADMITTED);
}
