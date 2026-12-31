#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use crate::workspace_manager::fixture::{link_directory, unlink_directory};

use super::super::super::run_exclusion::{
    make_missing_run_exclusion, refuse_a_private_folder_in_the_checkout,
};
use super::super::*;
use super::{ExclusionState, assert_admitted_and_published, public_snapshot, put_exclusion};

pub(super) fn a_fresh_schema_4_run_refuses_a_staged_an_unstaged_or_an_untracked_change_before_any_worker_or_log()
 {
    for dirt in ["staged", "unstaged", "untracked"] {
        let (_tree, repo) = temp_engine_repo(&format!("topology-dirty-{dirt}"));
        match dirt {
            "staged" => {
                fs_write(repo.join("README.md"), "a staged edit\n").expect("an edit");
                git_in(&repo, &["add", "README.md"]);
            }
            "unstaged" => fs_write(repo.join("README.md"), "an unstaged edit\n").expect("an edit"),
            _ => fs_write(repo.join("notes.txt"), "an untracked file\n").expect("a new file"),
        }
        let stub = ObservedStub::new(0);
        let refused = run_with(&topology_options(&repo), &BorrowedObserved(&stub))
            .expect_err("a dirty tree is refused");
        assert!(
            refused.to_string().contains("working tree is not clean"),
            "{dirt}: {refused}"
        );
        assert!(
            stub.built().is_empty(),
            "{dirt}: no worker or reviewer was built"
        );
        assert!(
            rundir::run_dir_names(&repo).is_empty(),
            "{dirt}: no run directory, so no run log, exists"
        );
        let kept = match dirt {
            "staged" => git_in(&repo, &["diff", "--cached", "--name-only"]).contains("README.md"),
            "unstaged" => {
                fs::read_to_string(repo.join("README.md")).expect("README.md")
                    == "an unstaged edit\n"
            }
            _ => repo.join("notes.txt").exists(),
        };
        assert!(
            kept,
            "{dirt}: the change is the operator's and is untouched"
        );
    }

    let (_tree, repo) = temp_engine_repo("topology-clean-twice");
    for run in ["first", "second"] {
        let stub = ObservedStub::new(0);
        let report = run_with(&topology_options(&repo), &BorrowedObserved(&stub))
            .unwrap_or_else(|error| panic!("the {run} run of a clean tree is admitted: {error}"));
        assert_eq!(report.outcome(), RunOutcome::Complete, "{run}: {report:#?}");
        assert!(!stub.workers().is_empty(), "{run}: its workers ran");
        until_released(&repo, &report.run_id);
    }
}

/// L4 (regression review 3, finding 4). A completed production run in a repository with no
/// `.upstroke` exclusion leaves its generated public files (its log, frozen plan, report and
/// locks) where Git ignores them: `git status` lists nothing, and an ordinary `git add -A`
/// stages nothing.
pub(super) fn a_completed_schema_4_run_leaves_no_generated_file_for_an_ordinary_git_add_to_take() {
    let (_tree, repo) = temp_engine_repo("topology-run-exclusion");
    assert!(
        !repo.join(".upstroke").exists(),
        "the premise: the repository has no exclusion before its first run"
    );
    let source = SharedTopologyStubs(std::sync::Arc::new(TopologyStub::new(
        TOPOLOGY_STUB_EDIT,
        0,
    )));
    let report = run_with(&topology_options(&repo), &source).expect("the schema-4 run completes");
    assert_eq!(report.outcome(), RunOutcome::Complete, "{report:#?}");
    until_released(&repo, &report.run_id);
    let generated: Vec<String> = fs::read_dir(rundir::public_dir(&repo, &report.run_id))
        .expect("the run's public directory")
        .map(|entry| {
            entry
                .expect("a public entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    assert!(
        ["events.jsonl", "report.json"]
            .iter()
            .all(|name| generated.iter().any(|file| file == name)),
        "the premise: the run generated its public files: {generated:?}"
    );
    let listed = status_of(&repo);
    assert!(
        listed.trim().is_empty(),
        "`git status` lists none of the run's files: {listed}"
    );
    git_in(&repo, &["add", "-A"]);
    let staged = git_in(&repo, &["diff", "--cached", "--name-only"]);
    assert!(
        staged.trim().is_empty(),
        "an ordinary `git add -A` stages none of them: {staged}"
    );
}

/// L4, the resume. A schema-4 resume makes the run exclusion, as the sequential resume does, so
/// a run whose `.upstroke/.gitignore` went missing while it was parked is ignored by Git again
/// once it is resumed.
pub(super) fn a_schema_4_resume_restores_a_missing_run_exclusion() {
    let (_tree, repo) = temp_engine_repo("topology-resume-exclusion");
    let source = SharedTopologyStubs(std::sync::Arc::new(TopologyStub::new(
        TOPOLOGY_STUB_EDIT,
        1,
    )));
    let parked = run_with(&topology_options(&repo), &source).expect("the run parks");
    assert_eq!(parked.outcome(), RunOutcome::Parked, "{parked:#?}");
    until_released(&repo, &parked.run_id);
    let [asked] = parked.questions.as_slice() else {
        panic!("one question: {parked:#?}");
    };
    submit_answer(
        &repo,
        &asked.question.id.to_string(),
        crate::answer::Reply::Text("the first".to_owned()),
    )
    .expect("the answer is recorded");
    let exclusion = repo.join(".upstroke").join(".gitignore");
    fs_remove_file(&exclusion).expect("the fresh run made the exclusion");
    let exposed = status_of(&repo);
    assert!(
        exposed.contains(".upstroke/"),
        "the premise: without the exclusion the run's files are exposed: {exposed}"
    );

    let mut resume = resume_options(&repo, &parked.run_id);
    resume.private_root = None;
    let report = resume_with(&resume, &source).expect("the resume completes the run");
    assert_eq!(report.outcome(), RunOutcome::Complete, "{report:#?}");
    until_released(&repo, &parked.run_id);
    assert!(exclusion.exists(), "the resume made the exclusion again");
    let listed = status_of(&repo);
    assert!(
        listed.trim().is_empty(),
        "`git status` lists none of the run's files after the resume: {listed}"
    );
}

/// What a user keeps in a file that a repository's link leads to.
const NOTES: &str = "notes nobody else has\n";

#[cfg(unix)]
fn commit_all(repo: &Path) {
    git_in(repo, &["add", "-A", "-f"]);
    git_in(repo, &["commit", "-q", "-m", "the ignore file"]);
}

/// RUN-EXCLUSION-WRITES-THROUGH-A-COMMITTED-LINK, the fresh run: A committed ignore-file symlink is
/// refused. The existing targets retain their bytes, and the dangling target yields no readable
/// contents. The run completes after the link is removed.
#[cfg(unix)]
pub(super) fn a_run_refuses_a_committed_link_at_its_ignore_file_and_leaves_what_it_leads_to() {
    for shape in ["relative", "absolute", "leading nowhere"] {
        let (tree, repo) = temp_engine_repo("topology-ignore-link");
        let target = tree.path().join("notes.txt");
        let kept = (shape != "leading nowhere").then_some(NOTES);
        if let Some(notes) = kept {
            fs_write(&target, notes).expect("the user's file");
        }
        let link = match shape {
            "relative" => Path::new("..").join("..").join("notes.txt"),
            _ => target.clone(),
        };
        let exclusion = repo.join(".upstroke").join(".gitignore");
        fs_create_dir(repo.join(".upstroke")).expect("the namespace");
        fs_symlink(&link, &exclusion).expect("the link");
        commit_all(&repo);

        let stub = ObservedStub::new(0);
        let refused = run_with(&topology_options(&repo), &BorrowedObserved(&stub))
            .expect_err("a link at the ignore file is refused")
            .to_string();
        assert!(refused.contains("it is a link"), "{shape}: {refused}");
        assert_eq!(
            fs::read_to_string(&target).ok().as_deref(),
            kept,
            "{shape}: what the link leads to is as it was"
        );
        assert_eq!(
            fs::read_link(&exclusion).expect("the link"),
            link,
            "{shape}: the link still stands"
        );
        assert!(stub.built().is_empty(), "{shape}: no worker was built");
        assert!(
            rundir::run_dir_names(&repo).is_empty(),
            "{shape}: no run directory was made"
        );

        assert!(
            refused.contains(
                "` is unusable (it is a link). A missing entry, an empty readable regular file, or \
                 an entry that is not found when its contents are read triggers a write attempt. \
                 Any other entry passes only if the entry itself is a readable regular UTF-8 file \
                 containing `*`"
            ),
            "{shape}: {refused}"
        );
        fs_rename(&exclusion, tree.path().join("moved")).expect("the link, moved out");
        commit_all(&repo);
        let report = run_with(&topology_options(&repo), &BorrowedObserved(&stub))
            .expect("the repaired repository runs");
        assert_eq!(
            report.outcome(),
            RunOutcome::Complete,
            "{shape}: {report:#?}"
        );
        until_released(&repo, &report.run_id);
    }
}

/// Starts a schema-4 run that parks on its first question, answers that, and gives back the run's id.
fn parked_and_answered(opts: &RunOptions, source: &SharedTopologyStubs) -> String {
    let parked = run_with(opts, source).expect("the run parks");
    assert_eq!(parked.outcome(), RunOutcome::Parked, "{parked:#?}");
    until_released(&opts.repo_root, &parked.run_id);
    let [asked] = parked.questions.as_slice() else {
        panic!("one question: {parked:#?}");
    };
    submit_answer(
        &opts.repo_root,
        &asked.question.id.to_string(),
        crate::answer::Reply::Text("the first".to_owned()),
    )
    .expect("the answer is recorded");
    parked.run_id
}

/// A schema-4 run that parked on a question, answered since.
#[cfg(unix)]
fn answered_schema_4_run(tag: &str) -> (ScratchTree, PathBuf, SharedTopologyStubs, String) {
    let (tree, repo) = temp_engine_repo(tag);
    let source = SharedTopologyStubs(std::sync::Arc::new(TopologyStub::new(
        TOPOLOGY_STUB_EDIT,
        1,
    )));
    let run_id = parked_and_answered(&topology_options(&repo), &source);
    (tree, repo, source, run_id)
}

/// The same defect through a schema-4 resume, with the link put there while the run was parked, and
/// perhaps committed. Once the link is gone, the same resume completes the run, also when nobody
/// commits that.
#[cfg(unix)]
pub(super) fn a_schema_4_resume_refuses_a_link_put_at_the_ignore_file_while_the_run_was_parked() {
    for tracked in [false, true] {
        let (tree, repo, source, run_id) = answered_schema_4_run("topology-resume-ignore-link");
        let target = tree.path().join("notes.txt");
        fs_write(&target, NOTES).expect("the user's file");
        let exclusion = repo.join(".upstroke").join(".gitignore");
        fs_remove_file(&exclusion).expect("the fresh run made the exclusion");
        fs_symlink(&target, &exclusion).expect("the link");
        if tracked {
            git_in(&repo, &["add", "-f", ".upstroke/.gitignore"]);
            git_in(&repo, &["commit", "-q", "-m", "a link"]);
        }

        let mut resume = resume_options(&repo, &run_id);
        resume.private_root = None;
        let refused = resume_with(&resume, &source)
            .expect_err("a link at the ignore file is refused")
            .to_string();
        assert!(refused.contains("it is a link"), "{refused}");
        assert!(
            refused.contains(
                "` is unusable (it is a link). A missing entry, an empty readable regular file, or \
                 an entry that is not found when its contents are read triggers a write attempt. \
                 Any other entry passes only if the entry itself is a readable regular UTF-8 file \
                 containing `*`"
            ),
            "{refused}"
        );
        assert_eq!(
            fs::read_to_string(&target).expect("the user's file"),
            NOTES,
            "the resume wrote through the link"
        );

        until_released(&repo, &run_id);
        fs_rename(&exclusion, tree.path().join("moved")).expect("the link, moved out");
        let report = resume_with(&resume, &source).expect("the resume completes the run");
        assert_eq!(report.outcome(), RunOutcome::Complete, "{report:#?}");
        until_released(&repo, &run_id);
    }
}

/// PR819-UPSTROKE-LINK-OVERWRITES-EMPTY-GITIGNORE and PR819-UPSTROKE-RUNS-LINK-CENSUS-DELETION: A
/// link at the root `.upstroke` can redirect the ignore write, and a directory link on the census
/// path can redirect cleanup. The folder behind each link holds an empty ignore file and
/// directories, and its snapshot stays unchanged.
#[cfg(unix)]
pub(super) fn a_run_refuses_a_committed_link_at_a_folder_of_its_files_and_changes_nothing_there() {
    a_run_refuses_these_links(None, &[".upstroke", ".upstroke/runs"]);
}

/// The same for a command started below the root: the public files are below the starting directory,
/// and the ignore file is at the Git root.
#[cfg(unix)]
pub(super) fn a_run_started_below_the_root_refuses_a_committed_link_there_and_at_the_root() {
    a_run_refuses_these_links(Some("below"), &["below/.upstroke", ".upstroke"]);
}

/// Commits a link at each of `links` in turn, starts a run in `below`, and once more without it.
#[cfg(unix)]
fn a_run_refuses_these_links(below: Option<&str>, links: &[&str]) {
    for at in links {
        let (tree, repo) = temp_engine_repo("topology-folder-link");
        let mut opts = topology_options(&repo);
        if let Some(below) = below {
            opts.repo_root = repo.join(below);
            opts.plan_path = opts.repo_root.join("plan.md");
            fs_create_dir(&opts.repo_root).expect("a folder below the root");
            fs_rename(repo.join("plan.md"), &opts.plan_path).expect("the plan, moved there");
        }
        let elsewhere = tree.path().join("elsewhere");
        for runs in [elsewhere.clone(), elsewhere.join("runs")] {
            fs_create_dir_all(runs.join("empty")).expect("an empty folder of the user's");
            fs_create_dir(runs.join("staged")).expect("another folder of the user's");
            fs_write(runs.join("staged").join(rundir::MARKER_STAGED), "").expect("its one file");
        }
        fs_write(elsewhere.join(".gitignore"), "").expect("the user's empty ignore file");
        let link = repo.join(at);
        fs_create_dir_all(link.parent().expect("a parent")).expect("the namespace");
        fs_symlink(&elsewhere, &link).expect("the link");
        commit_all(&repo);

        let before = private_snapshot(&elsewhere);
        let stub = ObservedStub::new(0);
        let answered = run_with(&opts, &BorrowedObserved(&stub));
        let moved = moved_entries(&before, &private_snapshot(&elsewhere));
        assert!(moved.is_empty(), "{at}: behind the link: {moved:?}");
        let refused = answered.expect_err("the link is refused").to_string();
        assert!(
            refused.contains(&format!(
                "{at}` is a symbolic link at Upstroke's public directory boundary. A repository \
                 can commit links that redirect run file operations. Resume compares the public \
                 folder's path with the recorded one. This command started no worker"
            )),
            "{at}: {refused}"
        );
        assert!(stub.built().is_empty(), "{at}: no worker was built");

        fs_rename(&link, tree.path().join("moved")).expect("the link, moved out");
        commit_all(&repo);
        let report =
            run_with(&opts, &BorrowedObserved(&stub)).expect("the repaired repository runs");
        assert_eq!(report.outcome(), RunOutcome::Complete, "{report:#?}");
        until_released(&opts.repo_root, &report.run_id);
        // The ignore file stands at the root and hides nothing outside the root's `.upstroke`.
        let listed = status_of(&repo);
        assert_eq!(
            listed.contains("below/.upstroke/"),
            below.is_some(),
            "{at}: {listed}"
        );
    }
}

/// PR819-RESUME-WRITES-THROUGH-ROOT-LINK-BEFORE-REFUSAL: The root scan refuses after resume has
/// recreated both lock files in the selected public folder.
#[cfg(unix)]
pub(super) fn a_schema_4_resume_started_below_the_root_refuses_a_link_at_the_root() {
    let (_tree, repo) = temp_engine_repo("topology-resume-root-link");
    let mut opts = topology_options(&repo);
    opts.repo_root = repo.join("real").join("sub");
    opts.plan_path = opts.repo_root.join("plan.md");
    fs_create_dir_all(&opts.repo_root).expect("a folder below the root");
    fs_rename(repo.join("plan.md"), &opts.plan_path).expect("the plan, moved there");
    commit_all(&repo);
    let stub = TopologyStub::new(TOPOLOGY_STUB_EDIT, 1);
    let source = SharedTopologyStubs(std::sync::Arc::new(stub));
    let run_id = parked_and_answered(&opts, &source);
    let public = rundir::public_dir(&opts.repo_root, &run_id);
    let locks = ["cleanup.lock", "run.lock"].map(|name| public.join(name));
    for lock in &locks {
        fs_remove_file(lock).expect("a lock file of the parked run");
    }
    fs_rename(repo.join(".upstroke"), repo.join("moved")).expect("the root's own folder");
    fs_symlink("real", repo.join(".upstroke")).expect("the link");

    let before = private_snapshot(&repo);
    let mut resume = resume_options(&opts.repo_root, &run_id);
    resume.private_root = None;
    let refused = resume_with(&resume, &source)
        .expect_err("the link is refused")
        .to_string();
    assert!(
        refused.ends_with(
            "/.upstroke` is a symbolic link at Upstroke's public directory boundary. A repository \
             can commit links that redirect run file operations. Resume compares the public \
             folder's path with the recorded one. This command started no worker"
        ),
        "{refused}"
    );
    let made = locks.map(|lock| {
        let place = lock.strip_prefix(&repo).expect("in the checkout");
        format!("created {}", place.display())
    });
    assert_eq!(moved_entries(&before, &private_snapshot(&repo)), made);
}

/// PR819-RUN-LOCK-SYMLINK-CREATE and PR819-SCHEMA4-LINK-REFUSAL-CITES-RUN-BRANCH, the resume of a
/// schema-4 run: files in its folder, two links at once, and the folder itself, as links. Each
/// refusal names one link. Once all are gone, and the real folder is back, the same resume completes
/// the run. The second case refuses the alias from the subdirectory and resumes from the original
/// directory.
#[cfg(unix)]
pub(super) fn a_schema_4_resume_refuses_a_link_in_the_runs_folder_and_writes_nothing_through_it() {
    let says = |link: &Path| {
        format!(
            "`{}` is a symbolic link at or inside the selected public run folder. A repository can \
             commit links that redirect run file operations. Resume compares the public folder's \
             path with the recorded one. This command started no worker",
            link.display()
        )
    };
    let cases: [&[&str]; 5] = [
        &["run.lock"],
        &["cleanup.lock"],
        &["answers/planted.json"],
        &["run.lock", "answers/planted.json"],
        &[""],
    ];
    for at in cases {
        let (tree, repo, source, run_id) = answered_schema_4_run("topology-lock-link");
        let public = rundir::public_dir(&repo, &run_id);
        let outside = tree.path().join("outside");
        let folder = at.contains(&"");
        let mut left: Vec<PathBuf> = if folder {
            fs_rename(&public, &outside).expect("the run's folder, moved");
            vec![public.clone()]
        } else {
            at.iter().map(|name| public.join(name)).collect()
        };
        for link in &left {
            if link.exists() {
                fs_remove_file(link).expect("the run's lock file");
            }
            fs_symlink(&outside, link).expect("the link");
        }
        let behind = || match fs::symlink_metadata(&outside) {
            Ok(found) if found.is_dir() => (true, private_snapshot(&outside)),
            found => (found.is_ok(), std::collections::BTreeMap::new()),
        };

        let before = behind();
        let mut resume = resume_options(&repo, &run_id);
        resume.private_root = None;
        while !left.is_empty() {
            let answered = resume_with(&resume, &source);
            assert_eq!(behind(), before, "{at:?}: the resume wrote through a link");
            let refused = answered.expect_err("a link is refused").to_string();
            let named = left
                .iter()
                .position(|link| refused.contains(&says(link)))
                .unwrap_or_else(|| panic!("{at:?}: {refused}"));
            fs_remove_file(left.remove(named)).expect("the link, moved out");
        }
        if folder {
            fs_rename(&outside, &public).expect("the run's folder, back");
        }
        let report = resume_with(&resume, &source).expect("the resume completes the run");
        assert_eq!(report.outcome(), RunOutcome::Complete, "{report:#?}");
        until_released(&repo, &run_id);
    }

    let (_tree, repo, source, run_id) = answered_schema_4_run("topology-lock-link");
    let below = repo.join("below");
    let link = rundir::public_dir(&below, &run_id);
    fs_create_dir_all(rundir::runs_root(&below)).expect("run folders below the root");
    fs_symlink(rundir::public_dir(&repo, &run_id), &link).expect("the link");
    let mut resume = resume_options(&below, &run_id);
    resume.private_root = None;
    let refused = resume_with(&resume, &source)
        .expect_err("the link is refused")
        .to_string();
    assert!(refused.contains(&says(&link)), "{refused}");
    let mut resume = resume_options(&repo, &run_id);
    resume.private_root = None;
    let report = resume_with(&resume, &source).expect("the run goes on where it was made");
    assert_eq!(report.outcome(), RunOutcome::Complete, "{report:#?}");
    until_released(&repo, &run_id);
}

/// PR819-LINK-AMONG-RUN-FOLDERS-CENSUS-DELETION: a link among the run folders, and a marker where it
/// leads that names the link and this repository's key. The run is refused and no path disappears
/// from the fixture snapshot.
#[cfg(unix)]
pub(super) fn a_run_refuses_a_committed_link_among_the_run_folders_and_removes_nothing_there() {
    for leads_nowhere in [false, true] {
        let (tree, repo) = temp_engine_repo("topology-run-folder-link");
        let (link, elsewhere) = link_among_the_run_folders(tree.path(), &repo);
        if leads_nowhere {
            fs_rename(&elsewhere, tree.path().join("moved")).expect("the folder, moved away");
        }
        commit_all(&repo);

        let before = private_snapshot(tree.path());
        let stub = ObservedStub::new(0);
        let opts = topology_options(&repo);
        let answered = run_with(&opts, &BorrowedObserved(&stub));
        if !leads_nowhere {
            let kept = fs::read_to_string(elsewhere.join("notes.txt")).ok();
            assert_eq!(kept.as_deref(), Some(NOTES), "the user's file is as it was");
        }
        let refused = answered.expect_err("the link is refused").to_string();
        assert!(
            refused.contains(&refused_among_the_run_folders(&link)),
            "{refused}"
        );
        let moved = moved_entries(&before, &private_snapshot(tree.path()));
        assert!(
            !moved.iter().any(|what| what.starts_with("removed ")),
            "leads nowhere: {leads_nowhere}: {moved:?}"
        );
        assert!(stub.built().is_empty(), "no worker was built");

        fs_rename(&link, tree.path().join("the link")).expect("the link, moved out");
        commit_all(&repo);
        let report =
            run_with(&opts, &BorrowedObserved(&stub)).expect("the repaired repository runs");
        assert_eq!(report.outcome(), RunOutcome::Complete, "{report:#?}");
        until_released(&repo, &report.run_id);
    }
}

/// The same through the resume of another run. A link that Git tracks is moved out like any other, and
/// the resume goes on with that change left uncommitted.
#[cfg(unix)]
pub(super) fn a_schema_4_resume_refuses_a_link_among_the_run_folders_and_removes_nothing_there() {
    for tracked in [false, true] {
        let (tree, repo, source, run_id) = answered_schema_4_run("topology-resume-run-folder-link");
        let (link, elsewhere) = link_among_the_run_folders(tree.path(), &repo);
        if tracked {
            git_in(&repo, &["add", "-f", ".upstroke/runs/x"]);
            git_in(&repo, &["commit", "-q", "-m", "a link"]);
        }

        let before = private_snapshot(&elsewhere);
        let mut resume = resume_options(&repo, &run_id);
        resume.private_root = None;
        let answered = resume_with(&resume, &source);
        let moved = moved_entries(&before, &private_snapshot(&elsewhere));
        assert!(moved.is_empty(), "behind the link: {moved:?}");
        let refused = answered.expect_err("the link is refused").to_string();
        assert!(
            refused.contains(&refused_among_the_run_folders(&link)),
            "{refused}"
        );

        fs_rename(&link, tree.path().join("moved")).expect("the link, moved out");
        assert_eq!(
            status_of(&repo).is_empty(),
            !tracked,
            "a tracked link leaves a change, and nobody commits it"
        );
        let report = resume_with(&resume, &source).expect("the resume completes the run");
        assert_eq!(report.outcome(), RunOutcome::Complete, "{report:#?}");
        until_released(&repo, &run_id);
    }
}

/// The refusal of a link directly under `.upstroke/runs`.
fn refused_among_the_run_folders(link: &Path) -> String {
    format!(
        "`{}` is a symbolic link directly under `.upstroke/runs`. A repository can commit links \
         that redirect run file operations. Resume compares the public folder's path with the \
         recorded one. This command started no worker",
        link.display()
    )
}

/// Puts a link `x` among the run folders of `repo`, and gives back that link and the folder it leads
/// to. The folder holds a file of the user's and the marker of a start of `x` that stopped early.
fn link_among_the_run_folders(tree: &Path, repo: &Path) -> (PathBuf, PathBuf) {
    let elsewhere = tree.join("elsewhere");
    fs_create_dir(&elsewhere).expect("a folder of the user's");
    fs_write(elsewhere.join("notes.txt"), NOTES).expect("the user's file");
    let key = rundir::RepoKey::for_repo(repo).expect("the repository's key");
    let marker = rundir::CreatingMarker {
        run_id: "x".to_owned(),
        repo_key: key.as_str().to_owned(),
        private_dir: tree.join("gone").to_string_lossy().into_owned(),
        incarnation: "01INC".to_owned(),
        pid: 4242,
        runner_policy_sha256: "sha256:00".to_owned(),
    };
    let marker = serde_json::to_vec(&marker).expect("the marker");
    fs_write(elsewhere.join(rundir::MARKER), marker).expect("the marker");
    let link = rundir::runs_root(repo).join("x");
    fs_create_dir_all(rundir::runs_root(repo)).expect("the run folders");
    link_directory(&elsewhere, &link);
    (link, elsewhere)
}

/// PR819-LINK-AMONG-RUN-FOLDERS-CENSUS-DELETION, a Windows junction directly under
/// `.upstroke/runs`: the run is refused, and the snapshot of the folder it leads to is unchanged.
#[cfg(windows)]
pub(super) fn a_run_refuses_a_junction_among_the_run_folders_and_keeps_its_target() {
    let (tree, repo) = temp_engine_repo("topology-run-folder-junction");
    let (link, elsewhere) = link_among_the_run_folders(tree.path(), &repo);

    let before = private_snapshot(&elsewhere);
    let stub = ObservedStub::new(0);
    let answered = run_with(&topology_options(&repo), &BorrowedObserved(&stub));
    let moved = moved_entries(&before, &private_snapshot(&elsewhere));
    assert!(moved.is_empty(), "behind the junction: {moved:?}");
    let refused = answered.expect_err("the junction is refused").to_string();
    assert!(
        refused.contains(&refused_among_the_run_folders(&link)),
        "{refused}"
    );
    assert!(stub.built().is_empty(), "no worker was built");
    unlink_directory(&link);
}

/// PR819-LINK-IN-A-RUN-FOLDER-DROPS-THE-LEASE: On Unix the worktree lease acquisition probes cleanup
/// locks in the run directories it enumerates. A link directly in another run's folder is refused
/// before a fresh run makes the lease file, and a refused resume leaves its log as it was.
#[cfg(unix)]
pub(super) fn a_link_in_another_runs_folder_is_refused_before_the_checkout_is_leased() {
    let refusal = |name: &str| {
        format!(
            "/.upstroke/runs/x/{name}` is a symbolic link directly inside a public run folder. \
             A repository can commit links that redirect run file operations. Resume compares the \
             public folder's path with the recorded one. This command started no worker"
        )
    };
    let put = |repo: &Path, name: &str| {
        let folder = rundir::public_dir(repo, "x");
        fs_create_dir_all(&folder).expect("another run's folder");
        let link = folder.join(name);
        fs_symlink("../../../.git/upstroke-worktree.lock", &link).expect("the link");
        link
    };
    for name in ["cleanup.lock", "run.lock", rundir::MARKER] {
        let (tree, repo) = temp_engine_repo("topology-lease-link");
        let link = put(&repo, name);
        commit_all(&repo);

        let stub = ObservedStub::new(0);
        let opts = topology_options(&repo);
        let refused = run_with(&opts, &BorrowedObserved(&stub))
            .expect_err("the link is refused")
            .to_string();
        assert!(refused.contains(&refusal(name)), "{refused}");
        assert!(stub.built().is_empty(), "{name}: no worker was built");
        assert!(
            !worktree_lock_path(&repo).exists(),
            "{name}: the refusal comes before the lock on the checkout"
        );

        fs_rename(&link, tree.path().join("moved")).expect("the link, moved out");
        fs_write(rundir::runs_root(&repo).join(".DS_Store"), "").expect("a stray file");
        commit_all(&repo);
        let report =
            run_with(&opts, &BorrowedObserved(&stub)).expect("the repaired repository runs");
        assert_eq!(report.outcome(), RunOutcome::Complete, "{report:#?}");
        until_released(&repo, &report.run_id);
    }

    let (tree, repo, source, run_id) = answered_schema_4_run("topology-resume-lease-link");
    let link = put(&repo, "cleanup.lock");
    let log = rundir::public_dir(&repo, &run_id).join(rundir::EVENT_LOG);
    let before = fs::read(&log).expect("the run's log");
    let mut resume = resume_options(&repo, &run_id);
    resume.private_root = None;
    let refused = resume_with(&resume, &source)
        .expect_err("the link is refused")
        .to_string();
    assert!(refused.contains(&refusal("cleanup.lock")), "{refused}");
    assert_eq!(fs::read(&log).expect("the run's log"), before, "no worker");
    fs_rename(&link, tree.path().join("moved")).expect("the link, moved out");
    let report = resume_with(&resume, &source).expect("the resume completes the run");
    assert_eq!(report.outcome(), RunOutcome::Complete, "{report:#?}");
    until_released(&repo, &run_id);
}

/// PR819-SETTINGS-LINK-DROPS-THE-LEASE: settings that match the worktree lease under either name are
/// refused before a run folder is made.
#[cfg(unix)]
pub(super) fn a_run_refuses_settings_that_lead_to_the_checkouts_lease() {
    for shape in ["a link", "a second name"] {
        let (_tree, repo) = temp_engine_repo("topology-lease-settings");
        drop(WorktreeLock::acquire(&repo).expect("the lock file of an earlier command"));
        let settings = repo.join("upstroke.toml");
        if shape == "a link" {
            fs_symlink(".git/upstroke-worktree.lock", &settings).expect("the link");
        } else {
            // The hard link names the same inode through a different canonical pathname.
            fs_hard_link(repo.join(".git/upstroke-worktree.lock"), &settings).expect("the name");
        }
        commit_all(&repo);

        let stub = ObservedStub::new(0);
        let opts = topology_options(&repo);
        let refused = run_with(&opts, &BorrowedObserved(&stub))
            .expect_err("what leads to the lock file is refused")
            .to_string();
        assert!(
            refused.contains("/upstroke.toml` matches the worktree lease at `"),
            "{shape}: {refused}"
        );
        assert!(
            refused.contains(
                "/.git/upstroke-worktree.lock` under this platform's comparison. On Unix, reading \
                 it can release the lock this command holds. The input and lease must compare as \
                 distinct on this platform. This command started no worker and made no run folder"
            ),
            "{shape}: {refused}"
        );
        assert!(stub.built().is_empty(), "{shape}: no worker was built");
        assert!(
            rundir::run_dir_names(&repo).is_empty(),
            "{shape}: no run folder"
        );

        fs_remove_file(&settings).expect("the name, removed");
        commit_all(&repo);
        let report =
            run_with(&opts, &BorrowedObserved(&stub)).expect("the repaired repository runs");
        assert_eq!(
            report.outcome(),
            RunOutcome::Complete,
            "{shape}: {report:#?}"
        );
        until_released(&repo, &report.run_id);
    }

    // The lookup of these three manifests fails: a loop, a way through a file and a name that is too
    // long. The run completes.
    let (_tree, repo) = temp_engine_repo("topology-lease-unopened");
    let too_long = "x".repeat(300);
    for (name, target) in [
        ("Cargo.toml", "Cargo.toml"),
        ("go.mod", "README.md/x"),
        ("package.json", too_long.as_str()),
    ] {
        fs_symlink(target, repo.join(name)).expect("the link");
    }
    commit_all(&repo);
    let stub = ObservedStub::new(0);
    let report = run_with(&topology_options(&repo), &BorrowedObserved(&stub))
        .expect("these manifests stop no run");
    assert_eq!(report.outcome(), RunOutcome::Complete, "{report:#?}");
    until_released(&repo, &report.run_id);
}

/// PR819-RESUME-PRIVATE-FOLDER-IN-THE-CHECKOUT: the checkout is itself the folder `runs` of the
/// private root. The resume is refused, and the private folder's snapshot is preserved.
pub(super) fn a_schema_4_resume_refuses_a_private_folder_in_the_checkout_and_writes_nothing_there()
{
    let (tree, seeded) = temp_engine_repo("topology-private-in-checkout");
    let repo = tree.path().join("runs");
    fs_rename(&seeded, &repo).expect("the checkout, renamed");
    let source = SharedTopologyStubs(std::sync::Arc::new(TopologyStub::new(
        TOPOLOGY_STUB_EDIT,
        1,
    )));
    let mut opts = topology_options(&repo);
    opts.private_root = Some(tree.path().to_path_buf());
    let run_id = parked_and_answered(&opts, &source);
    let private = repo.join(&run_id);
    let before = private_snapshot(&private);
    assert!(!before.is_empty(), "the premise: it lies in the checkout");

    let mut resume = resume_options(&repo, &run_id);
    resume.private_root = Some(tree.path().to_path_buf());
    let answered = public_resume_with(&resume, &source);
    let moved = moved_entries(&before, &private_snapshot(&private));
    assert!(moved.is_empty(), "in the private folder: {moved:?}");
    let refused = answered.expect_err("the folder is refused").to_string();
    assert!(refused.contains("private run folder `"), "{refused}");
    assert!(
        refused.contains(&format!("{run_id}` resolves inside checkout `"))
            && refused.ends_with(
                "`. A repository can commit such a folder together with the log that names it, so \
                 a resume accepts a private run folder only outside the checkout. This command \
                 started no worker"
            ),
        "{refused}"
    );
}

/// PR819-START-FOLDER-SYMLINK-ESCAPE: calls the containment helper directly, with the workspace opened
/// at the checkout itself.
pub(super) fn a_start_folder_that_leads_out_of_the_checkout_is_refused() {
    let (tree, repo) = temp_engine_repo("topology-start-link");
    let outside = tree.path().join("outside");
    let inside = repo.join("inside");
    let alias = tree.path().join("alias");
    for folder in [&outside, &inside] {
        fs_create_dir_all(folder.join("sub")).expect("a folder with one below it");
    }
    link_directory(&outside, &repo.join("out"));
    link_directory(&inside, &repo.join("in"));
    link_directory(&repo, &alias);
    let workspace = Workspace::open(&repo).expect("the workspace");
    let looked = |folder: &Path| {
        let made = std::cell::Cell::new(false);
        make_missing_run_exclusion(&workspace, folder, || {
            made.set(true);
            Ok(())
        })
        .map(|()| made.get())
        .map_err(|error| error.to_string())
    };

    for folder in [
        repo.clone(),
        inside.join("sub"),
        repo.join("in"),
        repo.join("in").join("sub"),
        alias,
    ] {
        assert_eq!(looked(&folder), Ok(true), "{}", folder.display());
    }
    for folder in [repo.join("out"), repo.join("out").join("sub"), outside] {
        assert_eq!(
            looked(&folder),
            Err(format!(
                "starting directory `{}` compares outside Git's checkout at `{}`",
                folder.display(),
                workspace.root().display()
            ))
        );
    }
}

/// PR819-SECOND-WORKTREE-PRIVATE-FOLDER and PR819-PRIVATE-ROOT-BESIDE-ANOTHER-CHECKOUT: the marker
/// stands in a worktree called `runs`, or in a clone that a link at `runs` leads into. The refused
/// cases preserve the private run folder and the private Git settings. With the marker at the
/// authorized root itself the resume completes the run.
pub(super) fn a_schema_4_resume_refuses_private_checkout_markers_and_preserves_private_files() {
    for layout in [
        "a worktree called runs",
        "runs leads into a clone",
        "the root is a clone",
    ] {
        let (tree, repo) = temp_engine_repo("topology-private-elsewhere");
        let beside = tree.path();
        let other = beside.join("other");
        let (checkout, root, kept) = match layout {
            "a worktree called runs" => (Some(beside.join("runs")), beside.to_path_buf(), None),
            "runs leads into a clone" => (
                Some(other.clone()),
                beside.join("plain"),
                Some(other.join("a").join("b").join("kept")),
            ),
            _ => (None, other.clone(), None),
        };
        if layout == "a worktree called runs" {
            git_in(&repo, &["worktree", "add", "-q", "--detach", "../runs"]);
        } else {
            git_in(&repo, &["clone", "-q", ".", "../other"]);
        }
        fs_create_dir_all(&root).expect("the private root");
        let source = SharedTopologyStubs(std::sync::Arc::new(TopologyStub::new(
            TOPOLOGY_STUB_EDIT,
            1,
        )));
        let mut opts = topology_options(&repo);
        opts.private_root = Some(root.clone());
        let run_id = parked_and_answered(&opts, &source);
        if let Some(kept) = kept {
            let runs = root.join("runs");
            fs_create_dir_all(kept.parent().expect("a folder in the clone"))
                .expect("folders in the clone");
            fs_rename(&runs, &kept).expect("the run folders, moved");
            link_directory(&kept, &runs);
        }
        let private = private_dir_of(&repo, &run_id);
        let settings = root.join("git");
        fs_write(settings.join("recorded-objects.gitconfig"), "[user]\n")
            .expect("a file of the user's");
        let before = [private_snapshot(&private), private_snapshot(&settings)];

        let mut resume = resume_options(&repo, &run_id);
        resume.private_root = Some(root.clone());
        let answered = public_resume_with(&resume, &source);
        let Some(checkout) = checkout else {
            let report = answered.expect("the resume completes the run");
            assert_eq!(
                report.outcome(),
                RunOutcome::Complete,
                "{layout}: {report:#?}"
            );
            until_released(&repo, &run_id);
            continue;
        };
        let after = [private_snapshot(&private), private_snapshot(&settings)];
        for (before, after) in before.iter().zip(&after) {
            let moved = moved_entries(before, after);
            assert!(moved.is_empty(), "{layout}: {moved:?}");
        }
        let refused = answered.expect_err("the folder is refused").to_string();
        let checkout = fs::canonicalize(&checkout).expect("the second checkout");
        assert!(
            refused.contains(&format!(
                "private run folder `{}` has a Git checkout marker at `{}` along its resolved \
                 ancestry. A repository can commit such a folder together with the log that names \
                 it, so a resume stops at this marker. This command started no worker",
                private.display(),
                checkout.join(".git").display()
            )),
            "{layout}: {refused}"
        );
    }
}

/// Asks the check directly which entries at `.git` are checkout markers, a stale gitfile among them.
pub(super) fn private_checkout_check_uses_git_markers() {
    let (tree, repo) = temp_engine_repo("topology-checkout-forms");
    let workspace = Workspace::open(&repo).expect("the workspace");
    let root = tree.path().join("root");
    let private = root.join("runs").join("x");
    fs_create_dir_all(&private).expect("the private folder");
    let git = root.join("runs").join(".git");
    let aside = tree.path().join("aside");
    let looked = || {
        refuse_a_private_folder_in_the_checkout(&workspace, &private)
            .map_err(|error| error.to_string())
    };
    let counts = |what: &str| {
        let refusal = looked().expect_err(what);
        assert!(
            refusal.contains("` has a Git checkout marker at `"),
            "{what}: {refusal}"
        );
    };

    assert_eq!(looked(), Ok(()), "nothing");
    fs_create_dir(&git).expect("an empty folder");
    assert_eq!(looked(), Ok(()), "an empty folder");
    fs_write(git.join("HEAD"), "ref: refs/heads/main\n").expect("its HEAD");
    counts("a folder with a HEAD");
    fs_rename(&git, &aside).expect("the folder, moved");
    link_directory(&aside, &git);
    counts("a link to a folder with a HEAD");
    fs_remove_file(aside.join("HEAD")).expect("its HEAD, removed");
    assert_eq!(looked(), Ok(()), "a link to an empty folder");
    unlink_directory(&git);
    fs_write(&git, "gitdir: elsewhere\n").expect("a stale gitfile");
    counts("a stale gitfile");

    #[cfg(unix)]
    {
        let file = tree.path().join("file");
        fs_rename(&git, &file).expect("the file, moved");
        fs_symlink(&file, &git).expect("a link to it");
        counts("a link to a file");
        fs_remove_file(&file).expect("the file, removed");
        assert_eq!(looked(), Ok(()), "a link that leads nowhere");
        fs_remove_file(&git).expect("the link, removed");
        fs_create_dir(&git).expect("a folder");
        fs_symlink("refs/heads/main", git.join("HEAD")).expect("a HEAD that is a link");
        counts("a folder whose HEAD is a link");
        fs_remove_file(git.join("HEAD")).expect("the HEAD, removed");
        fs_remove_dir(&git).expect("the folder, removed");
        fs_symlink(&git, &git).expect("a link to itself");
        let marker = fs::canonicalize(root.join("runs"))
            .expect("the run folders")
            .join(".git");
        let says = |looked_up: &Path, error: &std::io::Error| {
            format!(
                "could not inspect Git checkout marker `{}` ({error})",
                looked_up.display()
            )
        };
        let refusal = looked().expect_err("a link to itself");
        let error = fs::metadata(&git).expect_err("a link to itself");
        assert!(refusal.ends_with(&says(&marker, &error)), "{refusal}");

        use std::os::unix::fs::PermissionsExt as _;
        fs_remove_file(&git).expect("the link, removed");
        fs_create_dir(&git).expect("a folder");
        fs_set_permissions(&git, fs::Permissions::from_mode(0o600)).expect("search removed");
        let head = git.join("HEAD");
        let error = fs::symlink_metadata(&head).expect_err("no HEAD");
        let answered = looked();
        fs_set_permissions(&git, fs::Permissions::from_mode(0o700)).expect("search given back");
        assert_eq!(
            error.kind(),
            std::io::ErrorKind::PermissionDenied,
            "prerequisite not met: the mode bit did not bind (running as root or with \
             CAP_DAC_OVERRIDE); this test needs an unprivileged user"
        );
        let refusal = answered.expect_err("a HEAD that can't be looked at");
        let says = says(&marker.join("HEAD"), &error);
        assert!(refusal.ends_with(&says), "{refusal}");
    }
}

/// PR819-LOG-NAMED-COMMIT-ID-IS-A-GIT-OPTION, the whole way: a log holds `--output=<file>` as the base
/// of a queued candidate. The resume refuses it, and the file keeps its bytes. The log is a real run's,
/// cut before the second candidate's verification, with the branch put back to where it stood then.
#[cfg(unix)]
pub(super) fn a_schema_4_resume_stops_at_an_option_where_a_candidates_base_belongs() {
    let (tree, repo) = temp_engine_repo("topology-option-base");
    seed(
        &repo,
        TWO_INDEPENDENT_TASKS,
        Some("[engine]\nmax_parallel = 2\n"),
    );
    let mut opts = topology_options(&repo);
    opts.pools_path = Some(stub_pool_file(&tree));
    let source = SharedTopologyStubs(std::sync::Arc::new(TopologyStub::new(
        "printf 'edited by the topology stub\\n' > \"out.$$.txt\"",
        0,
    )));
    let report = run_with(&opts, &source).expect("the run completes");
    assert_eq!(report.outcome(), RunOutcome::Complete, "{report:#?}");
    let run_id = report.run_id.clone();
    until_released(&repo, &run_id);

    let log = rundir::public_dir(&repo, &run_id).join("events.jsonl");
    let text = fs::read_to_string(&log).expect("the log");
    let mut kept: Vec<String> = Vec::new();
    let mut stale = None;
    for line in text.lines() {
        let event: serde_json::Value = serde_json::from_str(line).expect("an event");
        if event["event"] == "merge_verification_started" {
            stale = Some(event);
            break;
        }
        kept.push(line.to_owned());
    }
    let stale = stale.expect("the premise: one merge was stale");
    let candidate = &stale["data"]["candidate"];
    let commit = candidate["commit_sha"].as_str().expect("its commit");
    let head = stale["data"]["expected_head"]
        .as_str()
        .expect("the branch's commit then");
    let branch = format!("refs/heads/upstroke/run-{run_id}");
    git_in(&repo, &["update-ref", &branch, head]);

    let notes = tree.path().join("notes-of-the-user.txt");
    fs_write(&notes, "one\ntwo\n").expect("the user's file");
    let option = format!("--output={}", notes.display());
    let mut planted = 0;
    for line in &mut kept {
        let event: serde_json::Value = serde_json::from_str(line).expect("an event");
        let data = &event["data"];
        if data["key"] != candidate["key"] && data["candidate"]["key"] != candidate["key"] {
            continue;
        }
        for field in ["base_sha", "parent_sha"] {
            if let Some(base) = data[field].as_str() {
                *line = line.replace(
                    &format!("\"{field}\":\"{base}\""),
                    &format!("\"{field}\":\"{option}\""),
                );
                planted += 1;
            }
        }
        *line = line.replace(commit, head);
    }
    assert!(planted > 0, "the premise: the log holds the option");
    fs_write(&log, format!("{}\n", kept.join("\n"))).expect("the log, changed");

    let mut resume = resume_options(&repo, &run_id);
    resume.private_root = None;
    let answered = resume_with(&resume, &source);
    assert_eq!(
        fs::read_to_string(&notes).expect("the user's file"),
        "one\ntwo\n",
        "the resume left the user's file alone"
    );
    let refused = answered.expect_err("the base is refused").to_string();
    assert!(
        refused.contains(&format!(
            "refusing `{option}` as the `parent` of `candidate_diff`: "
        )),
        "{refused}"
    );
    until_released(&repo, &run_id);
}

#[cfg(unix)]
const PLANTED: &str = "refs/heads/planted";

/// Cuts the log of a finished run after its first event `kind`, with [`PLANTED`] for the ref that
/// event gives at `name`, puts the run's branch back to `head`, and resumes under the run's own
/// private root. With `stands` the user has that branch, at `commit`. It has to be as it was.
#[cfg(unix)]
fn a_planted_ref_name_is_refused(
    kind: &str,
    [name, head, commit]: [&str; 3],
    stands: bool,
    says: &str,
) {
    let (tree, repo) = temp_engine_repo("topology-planted-ref");
    let config = "[engine]\nmax_parallel = 2\n";
    seed(&repo, TWO_INDEPENDENT_TASKS, Some(config));
    let mut opts = topology_options(&repo);
    opts.pools_path = Some(stub_pool_file(&tree));
    let source = SharedTopologyStubs(std::sync::Arc::new(TopologyStub::new(
        "printf 'edited by the topology stub\\n' > \"out.$$.txt\"",
        0,
    )));
    let report = run_with(&opts, &source).expect("the run completes");
    assert_eq!(report.outcome(), RunOutcome::Complete, "{report:#?}");
    let run_id = report.run_id.clone();
    until_released(&repo, &run_id);

    let log = rundir::public_dir(&repo, &run_id).join(rundir::EVENT_LOG);
    let text = fs::read_to_string(&log).expect("the log");
    let mut kept: Vec<String> = Vec::new();
    let mut found = None;
    for line in text.lines() {
        kept.push(line.to_owned());
        let event: serde_json::Value = serde_json::from_str(line).expect("an event");
        if event["event"] == kind {
            found = Some(event);
            break;
        }
    }
    let event = found.expect("the premise: the log holds that event");
    let field = |at: &str| {
        event
            .pointer(at)
            .and_then(serde_json::Value::as_str)
            .unwrap_or_else(|| panic!("the premise: {kind} has {at}"))
    };
    let own = field(name);
    let last = kept.pop().expect("its line").replace(own, PLANTED);
    kept.push(last);
    fs_write(&log, format!("{}\n", kept.join("\n"))).expect("the log, changed");
    let branch = format!("refs/heads/upstroke/run-{run_id}");
    git_in(&repo, &["update-ref", &branch, field(head)]);
    if stands {
        git_in(&repo, &["update-ref", PLANTED, field(commit)]);
    }

    let before = git_in(&repo, &["for-each-ref", PLANTED]);
    let answered = public_resume_with(&resume_options(&repo, &run_id), &source);
    let after = git_in(&repo, &["for-each-ref", PLANTED]);
    assert_eq!(after, before, "the resume acted on the planted name");
    let refused = answered.expect_err("the name is refused").to_string();
    assert!(
        refused.contains(says)
            && refused.ends_with(&format!("`refs/heads/planted`. Expected `{own}`")),
        "{refused}"
    );
    until_released(&repo, &run_id);
}

/// PR819-LOG-NAMED-PIN-DELETES-A-BRANCH: a later line of the log names a branch as a verification's
/// pin. The resume refuses it, and the branch stays as it was.
#[cfg(unix)]
pub(super) fn a_schema_4_resume_takes_no_pin_that_is_not_the_runs_own() {
    a_planted_ref_name_is_refused(
        "merge_verification_started",
        [
            "/data/basis/prepared_ref",
            "/data/expected_head",
            "/data/proposed_sha",
        ],
        true,
        "` records pin `refs/heads/planted`. ",
    );
}

/// The same for a candidate's ref, and no branch of that name is made.
#[cfg(unix)]
pub(super) fn a_schema_4_resume_takes_no_candidate_ref_that_is_not_the_runs_own() {
    a_planted_ref_name_is_refused(
        "candidate_prepared",
        ["/data/candidate_ref", "/data/base_sha", "/data/commit_sha"],
        false,
        "` records candidate ref `refs/heads/planted`. ",
    );
}

pub(super) fn rules_that_reach_the_ignore_file_after_the_check_are_kept() {
    let (_tree, repo) = temp_engine_repo("topology-ignore-late");
    let namespace = repo.join(".upstroke");
    let exclusion = namespace.join(".gitignore");
    fs_create_dir(&namespace).expect("the namespace");
    let workspace = Workspace::open(&repo).expect("the workspace");
    make_missing_run_exclusion(&workspace, &repo, || {
        fs_write(&exclusion, "target/").expect("rules without a final newline");
        workspace_ensure_run_exclusions(&workspace)
    })
    .expect("the ignore file");
    assert_eq!(
        fs::read_to_string(&exclusion).expect("the ignore file"),
        "target/\n*\n"
    );
}

/// Checks the ignore-file cases below with a recording maker, including a Unix named pipe and a
/// run-entry metadata error.
pub(super) fn only_a_missing_an_empty_or_a_starred_plain_file_can_be_the_ignore_file() {
    let (tree, repo) = temp_engine_repo("topology-ignore-look");
    let namespace = repo.join(".upstroke");
    let exclusion = namespace.join(".gitignore");
    let answer = |what: &str| {
        let (sender, receiver) = std::sync::mpsc::channel();
        let root = repo.clone();
        std::thread::spawn(move || {
            let workspace = Workspace::open(&root).expect("the workspace");
            let made = std::cell::Cell::new(false);
            let answered = make_missing_run_exclusion(&workspace, &root, || {
                made.set(true);
                Ok(())
            });
            assert!(answered.is_ok() || !made.get(), "refused and made");
            let _ = sender.send(answered.map(|()| made.get()));
        });
        receiver
            .recv_timeout(Duration::from_secs(60))
            .unwrap_or_else(|error| panic!("{what}: no answer: {error}"))
            .map_err(|error| error.to_string())
    };
    let look = |what: &str| {
        let before = public_snapshot(&repo);
        let answered = answer(what);
        let moved = moved_entries(&before, &public_snapshot(&repo));
        assert!(moved.is_empty(), "{what}: the look wrote: {moved:?}");
        answered
    };

    assert_eq!(look("no namespace"), Ok(true));
    fs_create_dir(&namespace).expect("the namespace");
    assert_eq!(look("no file"), Ok(true));
    fs_write(&exclusion, "").expect("an empty file");
    assert_eq!(look("an empty file"), Ok(true));
    for usable in ["*\n", "# mine\ntarget/\n*\n", "*.tmp\n"] {
        fs_write(&exclusion, usable).expect("a usable file");
        assert_eq!(look(usable), Ok(false));
    }

    fs_write(&exclusion, "target/\n").expect("a file without `*`");
    let path = Workspace::open(&repo)
        .expect("the workspace")
        .root()
        .join(".upstroke")
        .join(".gitignore");
    assert_eq!(
        look("no star"),
        Err(format!(
            "Upstroke's ignore file `{}` is unusable (it holds no `*`). A missing entry, an empty \
             readable regular file, or an entry that is not found when its contents are read \
             triggers a write attempt. Any other entry passes only if the entry itself is a \
             readable regular UTF-8 file containing `*`",
            path.display()
        ))
    );

    let refused = |what: &str, says: &str| {
        let refusal = look(what).expect_err(what);
        assert!(refusal.contains(says), "{what}: {refusal}");
    };
    fs_write(&exclusion, b"*\n\xff\n").expect("a file that is not UTF-8");
    refused("not UTF-8", "is unusable (reading it as UTF-8 failed (");
    fs_remove_file(&exclusion).expect("the file, removed");
    fs_create_dir(&exclusion).expect("a folder");
    refused("a folder", "is unusable (it is not a plain file).");
    fs_remove_dir(&exclusion).expect("the folder, removed");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;

        let made = TestCommand::new("mkfifo")
            .arg(&exclusion)
            .status()
            .expect("mkfifo");
        assert!(made.success(), "prerequisite not met: mkfifo failed");
        // No snapshot around this one: it reads every file, and would itself wait at the pipe.
        let refusal = answer("a named pipe").expect_err("a named pipe");
        assert!(
            refusal.contains("is unusable (it is not a plain file)."),
            "a named pipe: {refusal}"
        );
        fs_remove_file(&exclusion).expect("the named pipe, removed");
        let starred = tree.path().join("starred");
        fs_write(&starred, "*\n").expect("a file with `*`");
        fs_symlink(&starred, &exclusion).expect("a link");
        refused("a link to a file with `*`", "is unusable (it is a link).");
        fs_remove_file(&exclusion).expect("the link, removed");
        fs_remove_dir(&namespace).expect("the namespace, removed");
        fs_write(&namespace, "a file\n").expect("a file as the namespace");
        let refusal = look("a file as the namespace").expect_err("a file as the namespace");
        assert!(
            refusal.contains("could not inspect `")
                && refusal.ends_with(&format!(
                    "runs` during startup ({})",
                    fs::symlink_metadata(rundir::runs_root(&repo)).expect_err("below a file")
                )),
            "a file as the namespace: {refusal}"
        );
        fs_remove_file(&namespace).expect("the file, removed");
        let runs = rundir::runs_root(&repo);
        fs_create_dir_all(runs.join("closed")).expect("a run's folder");
        // Remove search permission, then check whether the owner can still stat `closed`.
        fs_set_permissions(&runs, fs::Permissions::from_mode(0o600)).expect("search removed");
        let bound = fs::symlink_metadata(runs.join("closed")).is_err();
        // No snapshot around this one either: it could not look in there.
        let answered = answer("a run's folder that can't be looked at");
        fs_set_permissions(&runs, fs::Permissions::from_mode(0o700)).expect("search given back");
        assert!(
            bound,
            "prerequisite not met: the mode bit did not bind (running as root or with \
             CAP_DAC_OVERRIDE); this test needs an unprivileged user"
        );
        let refusal = answered.expect_err("a run's folder that can't be looked at");
        assert!(
            refusal.ends_with(&format!(
                "closed` during startup ({})",
                std::io::Error::from_raw_os_error(libc::EACCES)
            )),
            "a run's folder that can't be looked at: {refusal}"
        );
    }
    drop(tree);
}

pub(super) fn a_schema_4_run_and_its_resume_leave_the_checkout_and_print_no_way_back_from_it() {
    let checkout = |repo: &Path| {
        (
            git_in(repo, &["symbolic-ref", "HEAD"]).trim().to_owned(),
            git_in(repo, &["rev-parse", "HEAD"]).trim().to_owned(),
        )
    };
    let names_the_branch_alone = |summary: &str, branch: &str, when: &str| {
        assert!(
            summary
                .lines()
                .any(|line| line == format!("branch: {branch}")),
            "{when}: the summary names the run's branch: {summary}"
        );
        assert!(
            !summary.contains("return with") && !summary.contains("git switch"),
            "{when}: nothing switched the checkout, so nothing is returned from: {summary}"
        );
    };

    let (_tree, repo) = temp_engine_repo("topology-no-return");
    let before = checkout(&repo);
    assert_eq!(
        before.0, "refs/heads/main",
        "the premise: the operator is on `main`"
    );
    let source = SharedTopologyStubs(std::sync::Arc::new(TopologyStub::new(
        TOPOLOGY_STUB_EDIT,
        1,
    )));
    let parked = run_with(&topology_options(&repo), &source).expect("the run parks");
    assert_eq!(parked.outcome(), RunOutcome::Parked, "{parked:#?}");
    assert_eq!(
        checkout(&repo),
        before,
        "the fresh run left the checkout where it was"
    );
    names_the_branch_alone(&parked.render(), &parked.branch, "fresh");

    until_released(&repo, &parked.run_id);
    let [asked] = parked.questions.as_slice() else {
        panic!("one question: {parked:#?}");
    };
    submit_answer(
        &repo,
        &asked.question.id.to_string(),
        crate::answer::Reply::Text("the first".to_owned()),
    )
    .expect("the answer is recorded");
    let mut resume = resume_options(&repo, &parked.run_id);
    resume.private_root = None;
    let resumed = resume_with(&resume, &source).expect("the resume completes the run");
    assert_eq!(resumed.outcome(), RunOutcome::Complete, "{resumed:#?}");
    assert_eq!(
        checkout(&repo),
        before,
        "the resume left the checkout where it was"
    );
    names_the_branch_alone(&resumed.render(), &resumed.branch, "resumed");
    assert_merged_on_the_integration_branch(&repo, &resumed);

    let (_legacy_tree, legacy) = temp_engine_repo("legacy-return-hint");
    let report =
        run_with(&options(&legacy), &fake(Effect::EditFile)).expect("the legacy run completes");
    assert_eq!(report.outcome(), RunOutcome::Complete, "{report:#?}");
    assert_eq!(
        git_in(&legacy, &["rev-parse", "--abbrev-ref", "HEAD"]).trim(),
        report.branch,
        "the control: a legacy run checks its branch out"
    );
    let summary = report.render();
    assert!(
        summary
            .lines()
            .any(|line| line == format!("branch: {} (return with: git switch -)", report.branch)),
        "{summary}"
    );
    git_in(&legacy, &["switch", "-"]);
    assert_eq!(
        git_in(&legacy, &["rev-parse", "--abbrev-ref", "HEAD"]).trim(),
        "main",
        "and the instruction it prints takes the operator back to where the run began"
    );
}

/// Runs `command` once for each exclusion and include state while `hold` keeps the checkout's
/// worktree lease from it. Each run must be refused with `says`, build no worker or reviewer,
/// and leave the checkout outside `.git`, the private root and every ref exactly as they were:
/// every path, kind, mode and byte. Both snapshots are taken while the hold is held, so whatever
/// taking it creates is in both.
fn assert_refused_under_a_held_lease<H>(
    repo: &Path,
    what: &str,
    says: &str,
    hold: impl Fn() -> H,
    command: impl Fn() -> Result<RunReport, UpstrokeError>,
    built: impl Fn() -> usize,
) {
    let home = private_root_for(repo);
    for exclusion in [ExclusionState::Absent, ExclusionState::Changed] {
        for include in [IncludeState::Absent, IncludeState::Changed] {
            put_exclusion(repo, exclusion);
            put_include(&home, include);
            let held = hold();
            let public = public_snapshot(repo);
            let private = private_snapshot(&home);
            let refs = every_ref(repo);
            let calls = built();
            let refused = command().expect_err("the lease is held, so the command is refused");
            let public_after = public_snapshot(repo);
            let private_after = private_snapshot(&home);
            let refs_after = every_ref(repo);
            drop(held);
            let case = format!("{what}, exclusion {exclusion:?}, include {include:?}");
            assert!(refused.to_string().contains(says), "{case}: {refused}");
            assert_eq!(built(), calls, "{case}: a worker or reviewer was built");
            let moved = moved_entries(&public, &public_after);
            assert!(
                moved.is_empty(),
                "{case}: the refused command wrote in the checkout: {moved:?}"
            );
            let moved = moved_entries(&private, &private_after);
            assert!(
                moved.is_empty(),
                "{case}: the refused command wrote under the private root: {moved:?}"
            );
            assert_eq!(refs_after, refs, "{case}: the refs moved");
        }
    }
}

/// A surviving reaper's shared hold on `public`'s cleanup lease (R28): the suite's own holder,
/// `rundir::tests::cleanup_hold_child`, in a child this test owns, which is killed and reaped
/// when the returned value drops.
#[cfg(unix)]
fn a_surviving_reaper_holding(
    public: &Path,
) -> crate::agent::proc::test_support::readiness::Producer {
    let mut reaper = crate::workspace_manager::fixture::spawn_ready_helper(
        "rundir::tests::cleanup_hold_child",
        &[("UPSTROKE_TEST_CLEANUP_DIR", public.as_os_str())],
    );
    reaper
        .await_line("held", Duration::from_secs(30))
        .or_fail("the surviving reaper never took its hold");
    assert!(
        rundir::observe_cleanup_hold(public, &mut rundir::NoHooks),
        "the premise: a surviving reaper holds the run's cleanup lease"
    );
    reaper
}

/// PR12-R9-PUBLIC-PUBLICATION-BEFORE-WORKTREE-LOCK, PR12-REG7-PRELOCK-WRITES and
/// PR12-N4-PRELOCK-PUBLICATION, one defect, the fresh half: through `run_with`, a fresh schema-4
/// run that loses the worktree lease publishes nothing first, and the same run admitted makes
/// both the exclusion and the include.
pub(super) fn a_fresh_schema_4_run_that_loses_the_worktree_lease_publishes_no_exclusion_and_no_include()
 {
    let (_tree, repo) = temp_engine_repo("topology-fresh-lease-first");
    let opts = topology_options(&repo);
    assert!(
        !repo.join(".upstroke").exists(),
        "the premise: the checkout has no `.upstroke` before its first run"
    );
    let stub = ObservedStub::new(0);
    let source = BorrowedObserved(&stub);
    assert_refused_under_a_held_lease(
        &repo,
        "a fresh run under another conductor's lease",
        "is already driving worktree",
        || WorktreeLock::acquire(&repo).expect("the test's lease"),
        || run_with(&opts, &source),
        || stub.built().len(),
    );
    let first = assert_admitted_and_published(&repo, || run_with(&opts, &source));
    assert_eq!(first.outcome(), RunOutcome::Complete, "{first:#?}");
    #[cfg(unix)]
    {
        let public = rundir::public_dir(&repo, &first.run_id);
        assert_refused_under_a_held_lease(
            &repo,
            "a fresh run beside a surviving reaper of the first",
            "still has a process of its own alive",
            || a_surviving_reaper_holding(&public),
            || run_with(&opts, &source),
            || stub.built().len(),
        );
        let second = assert_admitted_and_published(&repo, || run_with(&opts, &source));
        assert_eq!(second.outcome(), RunOutcome::Complete, "{second:#?}");
    }
}

/// The same defect, the resume half: through `resume_with`, a parked schema-4 run's resume that
/// loses the worktree lease restores no exclusion and writes no include, its log and refs
/// unmoved, and the same resume admitted makes both.
pub(super) fn a_schema_4_resume_that_loses_the_worktree_lease_restores_no_exclusion_and_writes_no_include()
 {
    let (_tree, repo) = temp_engine_repo("topology-resume-lease-first");
    let stub = ObservedStub::new(1);
    let source = BorrowedObserved(&stub);
    let parked = run_with(&topology_options(&repo), &source).expect("the run parks");
    assert_eq!(parked.outcome(), RunOutcome::Parked, "{parked:#?}");
    until_released(&repo, &parked.run_id);
    let mut resume = resume_options(&repo, &parked.run_id);
    resume.private_root = None;
    let log = rundir::public_dir(&repo, &parked.run_id).join(rundir::EVENT_LOG);
    let committed = fs::read(&log).expect("the parked run's log");

    assert_refused_under_a_held_lease(
        &repo,
        "a resume under another conductor's lease",
        "is already driving worktree",
        || WorktreeLock::acquire(&repo).expect("the test's lease"),
        || resume_with(&resume, &source),
        || stub.built().len(),
    );
    #[cfg(unix)]
    {
        let public = rundir::public_dir(&repo, &parked.run_id);
        assert_refused_under_a_held_lease(
            &repo,
            "a resume beside its run's surviving reaper",
            "still has a process of its own alive",
            || a_surviving_reaper_holding(&public),
            || resume_with(&resume, &source),
            || stub.built().len(),
        );
    }
    assert!(
        fs::read(&log).expect("the log") == committed,
        "the refused resumes wrote the log"
    );

    let resumed = || {
        event_kinds(&repo, &parked.run_id)
            .iter()
            .filter(|kind| *kind == "run_resumed")
            .count()
    };
    let before = resumed();
    let report = assert_admitted_and_published(&repo, || resume_with(&resume, &source));
    assert_eq!(report.run_id, parked.run_id);
    assert_eq!(
        resumed(),
        before + 1,
        "the admitted resume appended `run_resumed`"
    );
}

#[cfg(unix)]
const DEFAULT_ROOT_LEASE_REPO: &str = "UPSTROKE_DEFAULT_ROOT_LEASE_REPO";

/// The same defect over the default private root, which only the include's publication creates:
/// in a child whose home is a directory of this fixture, so the default root it resolves is the
/// fixture's and nobody else's.
#[cfg(unix)]
pub(super) fn a_fresh_schema_4_run_over_the_default_root_that_loses_the_worktree_lease_creates_nothing_under_home()
 {
    let (tree, repo) = temp_engine_repo("topology-default-root-lease");
    let home = tree.path().join("child-home");
    fs_create_dir(&home).expect("the child's home");
    let ended = crate::agent::proc::test_support::run_test_isolated(
        "engine::tests::topology_status::default_root_lease_child",
        &[
            ("HOME", home.as_os_str()),
            ("USERPROFILE", home.as_os_str()),
            (DEFAULT_ROOT_LEASE_REPO, repo.as_os_str()),
        ],
        Duration::from_secs(300),
    );
    assert!(
        ended.status.is_some_and(|status| status.success()) && ended.stdout.contains("1 passed"),
        "the default-root run, refused under a held lease and then admitted: {ended}"
    );
}

#[cfg(unix)]
pub(super) fn default_root_lease_child() {
    let Some(repo) =
        crate::util::test_ambient::env_var_os(DEFAULT_ROOT_LEASE_REPO).map(PathBuf::from)
    else {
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
    let mut opts = options(&repo);
    opts.legacy_writer = false;
    opts.private_root = None;
    let stub = ObservedStub::new(0);
    let source = BorrowedObserved(&stub);

    let lease = WorktreeLock::acquire(&repo).expect("the test's lease");
    let checkout = public_snapshot(&repo);
    let homes = private_snapshot(&home);
    let refs = every_ref(&repo);
    let refused = run_with(&opts, &source).expect_err("the lease is held");
    let checkout_after = public_snapshot(&repo);
    let homes_after = private_snapshot(&home);
    let refs_after = every_ref(&repo);
    drop(lease);
    assert!(
        refused.to_string().contains("is already driving worktree"),
        "{refused}"
    );
    assert!(stub.built().is_empty(), "no worker or reviewer was built");
    let moved = moved_entries(&homes, &homes_after);
    assert!(
        moved.is_empty(),
        "the refused run created under the home: {moved:?}"
    );
    let moved = moved_entries(&checkout, &checkout_after);
    assert!(
        moved.is_empty(),
        "the refused run wrote in the checkout: {moved:?}"
    );
    assert_eq!(refs_after, refs, "the refs moved");

    let report = run_with(&opts, &source).expect("with the lease free the run is admitted");
    until_released(&repo, &report.run_id);
    assert_eq!(report.outcome(), RunOutcome::Complete, "{report:#?}");
    assert_eq!(
        fs::read(root.join("git").join("recorded-objects.gitconfig")).expect("the include"),
        crate::runner::host::RECORDED_OBJECTS_INCLUDE,
        "the admitted run created the default root through the include's publication"
    );
    assert_eq!(
        private_dir_of(&repo, &report.run_id),
        fs::canonicalize(&root)
            .expect("the default root, created")
            .join("runs")
            .join(&report.run_id),
        "the run's private half is under the default root it authorized once it existed"
    );
    assert_eq!(
        fs::read(repo.join(".upstroke").join(".gitignore")).expect("the run exclusion"),
        b"*\n"
    );
}

#[cfg(unix)]
const ENGINE_RESUME_REPO: &str = "UPSTROKE_ENGINE_RESUME_REPO";
#[cfg(unix)]
const ENGINE_RESUME_RUN: &str = "UPSTROKE_ENGINE_RESUME_RUN";
#[cfg(unix)]
const ENGINE_RESUME_SAYS: &str = "UPSTROKE_ENGINE_RESUME_SAYS";

/// Asks `engine::resume`, which the command line calls, to go on with the run in a child whose home
/// folder is `home`, and expects a refusal that holds `says`.
#[cfg(unix)]
fn engine_resume_is_refused(home: &Path, repo: &Path, run_id: &str, says: &str) {
    let ended = crate::agent::proc::test_support::run_test_isolated(
        "engine::tests::topology_status::engine_resume_child",
        &[
            ("HOME", home.as_os_str()),
            ("USERPROFILE", home.as_os_str()),
            (ENGINE_RESUME_REPO, repo.as_os_str()),
            (ENGINE_RESUME_RUN, std::ffi::OsStr::new(run_id)),
            (ENGINE_RESUME_SAYS, std::ffi::OsStr::new(says)),
        ],
        Duration::from_secs(300),
    );
    assert!(
        ended.status.is_some_and(|status| status.success()) && ended.stdout.contains("1 passed"),
        "the resume refused with `{says}`: {ended}"
    );
}

/// Holds the worktree's lease meanwhile: a resume that gets past every look stops there, before it
/// starts one of the real agents that `engine::resume` uses.
#[cfg(unix)]
pub(super) fn engine_resume_child() {
    let (Some(repo), Ok(run_id), Ok(says)) = (
        crate::util::test_ambient::env_var_os(ENGINE_RESUME_REPO).map(PathBuf::from),
        crate::util::test_ambient::env_var(ENGINE_RESUME_RUN),
        crate::util::test_ambient::env_var(ENGINE_RESUME_SAYS),
    ) else {
        return;
    };
    let mut opts = resume_options(&repo, &run_id);
    opts.private_root = None;
    opts.legacy_resume = false;
    let lease = WorktreeLock::acquire(&repo).expect("the test's lease");
    let answered = resume(&opts);
    drop(lease);
    let refused = answered.expect_err("the resume is refused").to_string();
    assert!(refused.contains(&says), "{refused}");
}

/// A home folder in the scratch tree, and the private folder of Upstroke in it.
#[cfg(unix)]
fn a_home_folder(tree: &ScratchTree, name: &str) -> (PathBuf, PathBuf) {
    let home = tree.path().join(name);
    let private = home.join(".upstroke");
    for folder in [&home, &private] {
        fs_create_dir(folder).expect("a folder of the scratch tree");
    }
    (home, private)
}

/// A run of schemas 1 to 3 whose log records the very folder that today's home gives is refused all
/// the same, because a repository can commit such a log for a home it can guess.
#[cfg(unix)]
pub(super) fn engine_resume_refuses_an_older_run_recorded_under_todays_home_and_changes_nothing() {
    let (tree, repo) = temp_engine_repo("topology-home-older-run");
    seed(
        &repo,
        "## Doomed\n<!-- upstroke: id=t1 kind=implement depends= -->\n",
        Some(PARKED_RUN_CONFIG),
    );
    let (home, private) = a_home_folder(&tree, "today");
    let mut opts = options(&repo);
    opts.config_path = Some(repo.join("upstroke.toml"));
    opts.private_root = Some(private.clone());
    let parked = run_with(&opts, &fake(Effect::NoEdit)).expect("the older run parks");
    assert_eq!(parked.outcome(), RunOutcome::Parked, "{parked:#?}");
    until_released(&repo, &parked.run_id);
    assert_eq!(
        private_dir_of(&repo, &parked.run_id),
        private.join("runs").join(&parked.run_id),
        "the premise: the log records the folder that this home gives"
    );

    let before = private_snapshot(tree.path());
    engine_resume_is_refused(
        &home,
        &repo,
        &parked.run_id,
        "isn't the log of a schema 4 run",
    );
    let moved = moved_entries(&before, &private_snapshot(tree.path()));
    assert!(moved.is_empty(), "the refused resume wrote: {moved:?}");
}
