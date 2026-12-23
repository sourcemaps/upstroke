#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::super::super::run_exclusion::make_missing_run_exclusion;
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
#[cfg(unix)]
const NOTES: &str = "notes nobody else has\n";

#[cfg(unix)]
fn commit_all(repo: &Path) {
    git_in(repo, &["add", "-A", "-f"]);
    git_in(repo, &["commit", "-q", "-m", "the ignore file"]);
}

/// RUN-EXCLUSION-WRITES-THROUGH-A-COMMITTED-LINK, the fresh run: a repository that commits a link
/// at `.upstroke/.gitignore` gets no byte written where the link leads. Repaired as the refusal says,
/// the repository runs.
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
            refused.contains("Remove it, or add a line `*` if the file is yours, and commit that change if Git tracks the file."),
            "{shape}: {refused}"
        );
        fs_remove_file(&exclusion).expect("the link, removed as the refusal says");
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

/// The same defect through a schema-4 resume, with the link put there while the run was parked, and
/// perhaps committed. Once the link is moved out, as the refusal says, the same resume completes
/// the run, also when nobody commits that.
#[cfg(unix)]
pub(super) fn a_schema_4_resume_refuses_a_link_put_at_the_ignore_file_while_the_run_was_parked() {
    for tracked in [false, true] {
        let (tree, repo) = temp_engine_repo("topology-resume-ignore-link");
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
        let target = tree.path().join("notes.txt");
        fs_write(&target, NOTES).expect("the user's file");
        let exclusion = repo.join(".upstroke").join(".gitignore");
        fs_remove_file(&exclusion).expect("the fresh run made the exclusion");
        fs_symlink(&target, &exclusion).expect("the link");
        if tracked {
            git_in(&repo, &["add", "-f", ".upstroke/.gitignore"]);
            git_in(&repo, &["commit", "-q", "-m", "a link"]);
        }

        let mut resume = resume_options(&repo, &parked.run_id);
        resume.private_root = None;
        let refused = resume_with(&resume, &source)
            .expect_err("a link at the ignore file is refused")
            .to_string();
        assert!(refused.contains("it is a link"), "{refused}");
        assert!(
            refused.contains("Move it out of the checkout, or add a line `*` if the file is yours, then resume again."),
            "{refused}"
        );
        assert_eq!(
            fs::read_to_string(&target).expect("the user's file"),
            NOTES,
            "the resume wrote through the link"
        );

        until_released(&repo, &parked.run_id);
        fs_rename(&exclusion, tree.path().join("moved")).expect("the link, moved out");
        let report = resume_with(&resume, &source).expect("the resume completes the run");
        assert_eq!(report.outcome(), RunOutcome::Complete, "{report:#?}");
        until_released(&repo, &parked.run_id);
    }
}

/// A repository may commit `.upstroke` itself as a link, and a run works through it. An ignore
/// file without `*` in the folder it leads to is somebody's own, so the run refuses instead of
/// replacing it.
#[cfg(unix)]
pub(super) fn a_run_through_a_committed_upstroke_link_keeps_the_ignore_file_it_finds_there() {
    let (tree, repo) = temp_engine_repo("topology-upstroke-link");
    let folder = tree.path().join("elsewhere");
    let found = folder.join(".gitignore");
    fs_create_dir(&folder).expect("the user's folder");
    fs_write(&found, "target/\n").expect("the user's ignore file");
    fs_symlink(&folder, repo.join(".upstroke")).expect("the link");
    commit_all(&repo);

    let stub = ObservedStub::new(0);
    let refused = run_with(&topology_options(&repo), &BorrowedObserved(&stub))
        .expect_err("an ignore file without `*` is refused")
        .to_string();
    assert!(refused.contains("it holds no `*`"), "{refused}");
    assert_eq!(
        fs::read_to_string(&found).expect("the user's ignore file"),
        "target/\n",
        "the run replaced it"
    );
    assert!(stub.built().is_empty(), "no worker was built");

    fs_remove_file(&found).expect("the user's ignore file, removed");
    let report = run_with(&topology_options(&repo), &BorrowedObserved(&stub))
        .expect("without one the run goes through the link");
    assert_eq!(report.outcome(), RunOutcome::Complete, "{report:#?}");
    assert_eq!(
        fs::read_to_string(&found).expect("the ignore file the run made"),
        "*\n"
    );
    until_released(&repo, &report.run_id);
}

/// The look itself, for everything that can stand at the ignore file: whether it has the file made.
/// It must not where the file serves, because the maker reads it again and replaces it when that
/// read fails. The look writes nothing in any case, and it answers at a named pipe, where a read
/// would wait for ever.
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
            let answered = make_missing_run_exclusion(&workspace, "Do this.", || {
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
    for usable in ["*\n", "# mine\ntarget/\n*\n"] {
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
            "`{}` can't serve as upstroke's ignore file: it holds no `*`. upstroke keeps a run's \
             files out of Git with a plain file there that holds `*`, and never replaces what it \
             finds. Do this. This command started no worker and left that file as it was.",
            path.display()
        ))
    );

    let refused = |what: &str, says: &str| {
        let refusal = look(what).expect_err(what);
        assert!(refusal.contains(says), "{what}: {refusal}");
    };
    fs_write(&exclusion, b"*\n\xff\n").expect("a file that is not UTF-8");
    refused("not UTF-8", "ignore file: it can't be read: ");
    fs_remove_file(&exclusion).expect("the file, removed");
    fs_create_dir(&exclusion).expect("a folder");
    refused("a folder", "ignore file: it is not a plain file.");
    fs_remove_dir(&exclusion).expect("the folder, removed");
    #[cfg(unix)]
    {
        let made = TestCommand::new("mkfifo")
            .arg(&exclusion)
            .status()
            .expect("mkfifo");
        assert!(made.success(), "prerequisite not met: mkfifo failed");
        // No snapshot around this one: it reads every file, and would itself wait at the pipe.
        let refusal = answer("a named pipe").expect_err("a named pipe");
        assert!(
            refusal.contains("ignore file: it is not a plain file."),
            "a named pipe: {refusal}"
        );
        fs_remove_file(&exclusion).expect("the named pipe, removed");
        let starred = tree.path().join("starred");
        fs_write(&starred, "*\n").expect("a file with `*`");
        fs_symlink(&starred, &exclusion).expect("a link");
        refused("a link to a file with `*`", "ignore file: it is a link.");
        fs_remove_file(&exclusion).expect("the link, removed");
        fs_remove_dir(&namespace).expect("the namespace, removed");
        fs_write(&namespace, "a file\n").expect("a file as the namespace");
        refused("a file as the namespace", "ignore file: it can't be read: ");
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
    let Some(repo) = std::env::var_os(DEFAULT_ROOT_LEASE_REPO).map(PathBuf::from) else {
        return;
    };
    let home = PathBuf::from(std::env::var_os("HOME").expect("the parent names the home"));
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
