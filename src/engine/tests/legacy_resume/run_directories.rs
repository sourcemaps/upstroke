#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

pub(super) fn run_transcripts_live_outside_the_workspace_and_survive_a_rollback() {
    let (_tree, repo) = temp_engine_repo("private");
    seed(
        &repo,
        "## Implement the widget\n<!-- upstroke: id=t1 kind=implement depends= -->\n",
        Some("[routing]\nimplement = { chain = [\"small\"], attempts_per = 2 }\n"),
    );
    let mut opts = options(&repo);
    opts.config_path = Some(repo.join("upstroke.toml"));

    let adapters = source(
        vec![Effect::NoEdit, Effect::EditFile],
        vec![ReviewBehavior::Pass],
    );
    let report = run_with(&opts, &adapters).expect("run");
    let paths = paths_of(&repo, &report.run_id);

    for private in [paths.transcripts(), paths.reviews(), paths.settings()] {
        assert!(
            !private.starts_with(&repo),
            "{} must be outside the workspace",
            private.display()
        );
        assert!(
            fs::read_dir(&private).into_iter().flatten().count() > 0,
            "{} kept its contents across the rollback",
            private.display()
        );
    }

    assert!(paths.events().starts_with(&repo));
    assert!(paths.questions().starts_with(&repo));

    let in_repo = repo.join(".upstroke").join("runs").join(&report.run_id);
    for leaked in ["transcripts", "reviews", "settings", "gates"] {
        assert!(
            !in_repo.join(leaked).exists(),
            "{leaked}/ must not exist inside the workspace"
        );
    }
}

pub(super) fn run_resume_writes_where_the_run_recorded_not_where_defaults_point() {
    let (_tree, repo) = temp_engine_repo("privatedir");
    seed(
        &repo,
        "## Implement the widget\n<!-- upstroke: id=t1 kind=implement depends= -->\n",
        Some("[routing]\nimplement = { chain = [\"small\"], attempts_per = 1 }\n"),
    );
    let mut opts = options(&repo);
    opts.config_path = Some(repo.join("upstroke.toml"));
    let report = run_with(&opts, &fake(Effect::EditFile)).expect("run");
    let run_id = report.run_id.clone();
    let recorded = paths_of(&repo, &run_id);

    truncate_log_before(&recorded, "attempt_finished");
    git_in(&repo, &["reset", "-q", "--hard", "HEAD~1"]);

    let mut resume = resume_options(&repo, &run_id);
    resume.private_root = None;
    let source = fake(Effect::EditFile);
    let resumed = resume_harness(
        &resume,
        &Harness {
            adapters: &source,
            answers: None,
            sleeper: None,
        },
    )
    .expect("resume");
    assert_eq!(resumed.outcome(), RunOutcome::Complete, "{resumed:?}");
    assert!(
        recorded.transcripts().join("00-t1-2.json").is_file(),
        "the resumed attempt wrote under {}",
        recorded.transcripts().display()
    );
}

pub(super) fn run_an_older_run_goes_on_only_in_the_private_folder_its_log_records() {
    let (tree, repo) = temp_engine_repo("recordeddir");
    seed(
        &repo,
        "## Implement the widget\n<!-- upstroke: id=t1 kind=implement depends= -->\n",
        Some("[routing]\nimplement = { chain = [\"small\"], attempts_per = 1 }\n"),
    );
    let mut opts = options(&repo);
    opts.config_path = Some(repo.join("upstroke.toml"));
    let report = run_with(&opts, &fake(Effect::EditFile)).expect("run");
    let run_id = report.run_id.clone();
    until_released(&repo, &run_id);
    let recorded = paths_of(&repo, &run_id);

    truncate_log_before(&recorded, "attempt_finished");
    git_in(&repo, &["reset", "-q", "--hard", "HEAD~1"]);
    assert!(
        recorded.transcripts().join("00-t1-1.json").is_file(),
        "the premise: the unfinished run left files under {}",
        recorded.private.display()
    );

    let other = tree.path().join("other");
    fs_create_dir(&other).expect("another folder of the scratch tree");
    let private_before = private_snapshot(&recorded.private);
    let log_before = fs::read(recorded.events()).expect("the log before the resume");
    let source = fake(Effect::EditFile);

    let mut resume = resume_options(&repo, &run_id);
    resume.private_root = Some(other.clone());
    // `resume_with` compares the given root before it locks anything and would refuse it there.
    // `resume_harness_inner` starts behind that comparison, so the check under the locks answers.
    let refused = resume_harness_inner(&resume, &Harness::new(&source))
        .expect_err("the log records another private folder than the one given");
    assert_eq!(
        refused.to_string(),
        format!(
            "cannot resume run `{run_id}`: this run's opening record names `{}` as its private \
             folder, and this resume was to go on in `{}`. Either the record changed while the \
             resume was waiting for the worktree lease, or the caller named another private root. \
             No agent was started and no event was written. Preserve this log for recovery and \
             start a new run.",
            recorded.private.display(),
            other.join("runs").join(&run_id).display()
        )
    );
    assert_eq!(
        (source.adapter.runs().len(), source.adapter.reviews_run()),
        (0, 0),
        "the refused resume asked an adapter to build a command"
    );
    let moved = moved_entries(&private_before, &private_snapshot(&recorded.private));
    assert!(
        moved.is_empty(),
        "the refused resume wrote in the recorded private folder: {moved:?}"
    );
    assert!(
        fs::read(recorded.events()).expect("the log after the resume") == log_before,
        "the refused resume wrote in the log"
    );

    // The control: the same resume, given the recorded root.
    resume.private_root = Some(private_root_for(&repo));
    let resumed = resume_with(&resume, &source).expect("the resume under the recorded root");
    assert_eq!(resumed.outcome(), RunOutcome::Complete, "{resumed:?}");
    assert_eq!(
        source.adapter.runs().len(),
        1,
        "the control asked the adapter for the one attempt that was left"
    );
    assert!(
        recorded.transcripts().join("00-t1-2.json").is_file(),
        "the resumed attempt wrote under {}",
        recorded.transcripts().display()
    );
}

pub(super) fn run_a_private_run_collision_refuses_before_early_error_cleanup() {
    let root =
        rundir::scratch_tree::acquire(&std::env::temp_dir(), "coordinator-private-collision")
            .expect("owned regression fixture");
    let repo = root.path().join("second-repo");
    fs_create_dir(&repo).expect("create the second repository");
    git_in(&repo, &["init", "-q", "-b", "main"]);
    git_in(&repo, &["config", "user.email", "test@upstroke.local"]);
    git_in(&repo, &["config", "user.name", "upstroke tests"]);
    seed(
        &repo,
        "## Implement the widget\n<!-- upstroke: id=t1 kind=implement depends= -->\n",
        Some("[routing]\nimplement = { chain = [\"small\"], attempts_per = 1 }\n"),
    );
    // If the coordinator mistakenly adopts the occupied private root, this
    // branch conflict sends it through the destructive early-error arm.
    git_in(&repo, &["branch", "upstroke"]);

    const RUN_ID: &str = "01M191Y2PSVX78RNEP31D23K02";
    let private_root = root.path().join("shared-home");
    let first =
        rundir::RunPaths::with_private_root(&root.path().join("first-repo"), RUN_ID, &private_root);
    first
        .create_fresh()
        .expect("the first run reserves its private half");
    let transcript = first.transcripts().join("t1-1.json");
    fs_write(&transcript, b"first run evidence").expect("first run transcript");
    let mut opts = options(&repo);
    opts.private_root = Some(private_root);
    let source = fake(Effect::EditFile);
    let harness = Harness::new(&source);
    let contained = crate::runner::host::contain_write_command(&mut crate::agent::proc::NoHooks)
        .expect("the test coordinator is contained");
    let error = run_harness_inner_with_id(
        &opts,
        &harness,
        &crate::runner::host::HostRunner::new(),
        &contained,
        || RUN_ID.to_owned(),
    )
    .expect_err("the second run refuses the occupied private half");
    assert_eq!(
        fs::read(&transcript).expect("early-error cleanup did not delete the first run"),
        b"first run evidence"
    );
    assert!(
        error
            .to_string()
            .contains("reserve fresh private run directory"),
        "the allocation boundary must refuse before branch creation: {error}"
    );
    assert!(
        rundir::scratch_tree::proves_absent(&opts.paths(RUN_ID).public),
        "the refused coordinator leaves no public run directory"
    );
}

pub(super) fn run_a_run_that_never_started_leaves_no_directory_behind() {
    let (_tree, repo) = temp_engine_repo("husk");
    seed(
        &repo,
        "## Implement the widget\n<!-- upstroke: id=t1 kind=implement depends= -->\n",
        Some("[routing]\nimplement = { chain = [\"small\"], attempts_per = 1 }\n"),
    );

    git_in(&repo, &["branch", "upstroke"]);

    let mut opts = options(&repo);
    opts.config_path = Some(repo.join("upstroke.toml"));
    let source = fake(Effect::EditFile);
    run_with(&opts, &source).expect_err("the run branch cannot be created");

    assert_eq!(
        rundir::latest_run(&repo),
        None,
        "no husk left behind to shadow the next run"
    );
}
