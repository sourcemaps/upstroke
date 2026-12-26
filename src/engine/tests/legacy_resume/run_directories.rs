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

/// The accepted id is the full id of a run. Here the run it was accepted for has no folder any
/// more, and the id is the beginning of another run's, whose log records its own folder under the
/// same private root.
pub(super) fn run_a_resume_whose_accepted_id_now_leads_to_another_run_is_refused() {
    let (_tree, repo) = temp_engine_repo("acceptedid");
    let (other, recorded) = unfinished_older_run(&repo, &private_root_for(&repo));
    let accepted = other.get(..other.len() - 1).expect("a run id is ASCII");
    let private_before = private_snapshot(&recorded.private);
    let log_before = fs::read(recorded.events()).expect("the log before the resume");
    let source = fake(Effect::EditFile);

    let refused = resume_harness_inner(&resume_options(&repo, accepted), &Harness::new(&source))
        .expect_err("the accepted id is not the full id of the run it leads to");
    assert_eq!(
        refused.to_string(),
        format!(
            "cannot resume run `{accepted}`: the folder of this run is gone since this resume \
             checked it, and the id now leads to the run `{other}`. No agent was started and no \
             event was written. To go on with that run, resume it by its full id."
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
        "the refused resume wrote in the other run's private folder: {moved:?}"
    );
    assert!(
        fs::read(recorded.events()).expect("the log after the resume") == log_before,
        "the refused resume wrote in the other run's log"
    );
}

/// What the refusal of an older run says of the log it names.
fn is_called_an_older_run(log: &Path) -> String {
    format!(
        "`{}` isn't the log of a schema 4 run. It is from an older build",
        log.display()
    )
}

/// A second run whose id begins alike stands in the checkout by the time the first one's log is
/// read, as a switch to another branch can bring it.
pub(super) fn run_a_short_id_of_an_older_run_is_looked_up_once_and_the_refusal_names_that_run() {
    let (_tree, repo) = temp_engine_repo("onelookup");
    let (run_id, recorded) = unfinished_older_run(&repo, &private_root_for(&repo));
    let log = recorded.events();
    let typed = run_id.get(..10).expect("a run id is longer than that");
    let second = rundir::public_dir(&repo, &format!("{typed}{}", "0".repeat(16)));
    let first_log = fs::read(&log).expect("the log of the first run");
    let arriving = second.clone();
    let _change =
        crate::engine::topology::entry::initial_log_read_fault::arm_to_change(&log, move || {
            fs_create_dir(&arriving).expect("the second run's folder");
            fs_write(arriving.join(rundir::EVENT_LOG), first_log).expect("the second run's log");
        });
    let mut opts = resume_options(&repo, typed);
    opts.legacy_resume = false;

    let refused = public_resume_with(&opts, &fake(Effect::EditFile))
        .expect_err("an older run is refused")
        .to_string();
    assert!(
        second.is_dir() && rundir::resolve_run_id(&repo, typed).is_err(),
        "the premise: the short id names two runs now"
    );
    assert!(refused.contains(&is_called_an_older_run(&log)), "{refused}");
}

/// The folder of the run is gone since its log was read, and its id is the beginning of another
/// run's.
pub(super) fn run_the_refusal_of_an_older_run_names_the_log_that_was_read() {
    let (_tree, repo) = temp_engine_repo("readlog");
    let (other, recorded) = unfinished_older_run(&repo, &private_root_for(&repo));
    let read = other.get(..other.len() - 1).expect("a run id is ASCII");
    let mut opts = resume_options(&repo, read);
    opts.legacy_resume = false;

    let refused = super::super::super::resume::resume_from_an_older_log(
        &opts,
        &Harness::new(&fake(Effect::EditFile)),
    )
    .expect_err("an older run is refused")
    .to_string();
    let log = rundir::public_dir(&repo, read).join(rundir::EVENT_LOG);
    assert!(
        refused.contains(&is_called_an_older_run(&log)),
        "the log of `{read}` was read, not {}: {refused}",
        recorded.events().display()
    );
}

pub(super) fn run_a_log_whose_first_line_cannot_be_read_any_more_is_not_called_an_older_run() {
    let (_tree, repo) = temp_engine_repo("firstline");
    let (run_id, recorded) = unfinished_older_run(&repo, &private_root_for(&repo));
    let log = recorded.events();
    let changed = log.clone();
    let _change =
        crate::engine::topology::entry::initial_log_read_fault::arm_to_change(&log, move || {
            fs_write(&changed, "no event\n").expect("the changed log")
        });
    let mut opts = resume_options(&repo, &run_id);
    opts.legacy_resume = false;

    let refused = public_resume_with(&opts, &fake(Effect::EditFile))
        .expect_err("a log without an opening record is refused")
        .to_string();
    assert!(
        refused.contains(&log.display().to_string()) && !refused.contains("older build"),
        "{refused}"
    );
}

/// A run of the sequential engine that started under `private_root` and stopped before its first
/// attempt was settled: its full id and its two folders.
fn unfinished_older_run(repo: &Path, private_root: &Path) -> (String, RunPaths) {
    seed(
        repo,
        "## Implement the widget\n<!-- upstroke: id=t1 kind=implement depends= -->\n",
        Some("[routing]\nimplement = { chain = [\"small\"], attempts_per = 1 }\n"),
    );
    let mut opts = options(repo);
    opts.config_path = Some(repo.join("upstroke.toml"));
    opts.private_root = Some(private_root.to_path_buf());
    let report = run_with(&opts, &fake(Effect::EditFile)).expect("run");
    let run_id = report.run_id.clone();
    until_released(repo, &run_id);
    let recorded = RunPaths::with_private_root(repo, &run_id, private_root);

    truncate_log_before(&recorded, "attempt_finished");
    git_in(repo, &["reset", "-q", "--hard", "HEAD~1"]);
    assert!(
        recorded.transcripts().join("00-t1-1.json").is_file(),
        "the premise: the unfinished run left files under {}",
        recorded.private.display()
    );
    (run_id, recorded)
}

pub(super) fn run_a_wrong_private_root_given_for_an_older_run_leaves_nothing_behind() {
    let (tree, repo) = temp_engine_repo("wronggiven");
    let own = private_root_for(&repo);
    let (run_id, _) = unfinished_older_run(&repo, &own);
    let other = tree.path().join("other");
    fs_create_dir(&other).expect("another folder of the scratch tree");
    assert!(
        repo.join(".git").join("upstroke-worktree.lock").is_file(),
        "the premise: the run left the lease's file, so the lease taken below creates nothing"
    );
    let source = fake(Effect::EditFile);
    let mut opts = resume_options(&repo, &run_id);
    opts.private_root = Some(other.clone());

    // The lease's file is in the tree, and on Windows nobody can read it while the lease is
    // held. So both snapshots are taken without the lease, and both resumes run under it.
    let before = private_snapshot(tree.path());
    // The first lock a resume takes: one that asks for it before it compares is refused for it.
    let lease = WorktreeLock::acquire(&repo).expect("the test's lease");
    let answers = [
        ("resume", resume(&opts)),
        ("resume_with", resume_with(&opts, &source)),
    ];
    drop(lease);
    let moved = moved_entries(&before, &private_snapshot(tree.path()));

    for (what, answer) in answers {
        match answer {
            Err(UpstrokeError::Refused { message }) => assert_eq!(
                message,
                format!(
                    "run `{run_id}` records its private folder under `{}`, and the private root \
                     given is `{}`. A run goes on only in the folder it recorded. That path is \
                     compared as it is written, and no link on it is followed. No lock is \
                     held, and nothing was created or changed.",
                    own.display(),
                    other.display()
                ),
                "`{what}`: the refusal names both folders"
            ),
            Err(error) => panic!("`{what}`: failed for another reason: {error}"),
            Ok(report) => panic!("`{what}`: went on under another private root: {report:?}"),
        }
    }
    assert!(
        moved.is_empty(),
        "the refused resumes wrote in the scratch tree: {moved:?}"
    );
    assert_eq!(
        (source.adapter.runs().len(), source.adapter.reviews_run()),
        (0, 0),
        "a refused resume asked an adapter to build a command"
    );
}

/// `log` with another text in the field `field` of its opening record.
fn with_opening_field(log: &str, field: &str, text: &str) -> String {
    let (first, rest) = log.split_once('\n').expect("a committed first line");
    let mut opening: serde_json::Value =
        serde_json::from_str(first).expect("the first line is an event");
    let value = opening["data"]
        .get_mut(field)
        .unwrap_or_else(|| panic!("the opening record has no `{field}`"));
    assert_ne!(value.as_str(), Some(text), "the premise: `{field}` changes");
    *value = serde_json::Value::from(text);
    format!("{opening}\n{rest}")
}

/// The log lies in the checkout, so its opening record can change after the reading that accepted
/// the run's folder, and an older log has no digest that would tell.
pub(super) fn run_an_older_run_whose_opening_record_changed_after_it_was_accepted_is_refused() {
    let (_tree, repo) = temp_engine_repo("openingmoved");
    // The run's commit holds a second plan with the same text and a second config with another
    // budget. A resume that went on with either of them would find nothing else to refuse.
    fs_write(
        repo.join("other-plan.md"),
        "## Implement the widget\n<!-- upstroke: id=t1 kind=implement depends= -->\n",
    )
    .expect("a second plan");
    fs_write(
        repo.join("other.toml"),
        "[routing]\nimplement = { chain = [\"small\"], attempts_per = 1 }\n\n\
         [budgets]\nrun_usd = 1.5\n",
    )
    .expect("a second config");
    let own = private_root_for(&repo);
    let (run_id, recorded) = unfinished_older_run(&repo, &own);
    let accepted = crate::engine::topology::prelock::older_run_under_given_root(
        &resume_options(&repo, &run_id),
        &own,
    )
    .expect("the run recorded this root");
    let first_log = fs::read_to_string(recorded.events()).expect("the log that was accepted");
    let private_before = private_snapshot(&recorded.private);
    let source = fake(Effect::EditFile);

    for (field, text) in [
        ("plan_path", "other-plan.md"),
        ("config_path", "other.toml"),
        ("run_id", "01KZTPR7B00000000000000002"),
        ("base_sha", "0000000000000000000000000000000000000000"),
    ] {
        let moved_log = with_opening_field(&first_log, field, text);
        fs_write(recorded.events(), &moved_log).expect("the log with another opening record");
        match resume_harness_inner(&accepted, &Harness::new(&source)) {
            Err(error) => assert_eq!(
                error.to_string(),
                format!(
                    "cannot resume run `{run_id}`: this run's opening record changed after this \
                     resume first read it. No agent was started and no event was written. \
                     Preserve this log for recovery and start a new run rather than continuing \
                     against a record that moved."
                ),
                "`{field}`: the refusal says that the record changed"
            ),
            Ok((report, _)) => panic!("`{field}`: the resume went on: {report:?}"),
        }
        assert!(
            fs::read_to_string(recorded.events()).expect("the log after the resume") == moved_log,
            "`{field}`: the refused resume wrote in the log"
        );
        assert_eq!(
            (source.adapter.runs().len(), source.adapter.reviews_run()),
            (0, 0),
            "`{field}`: the refused resume asked an adapter to build a command"
        );
    }
    let moved = moved_entries(&private_before, &private_snapshot(&recorded.private));
    assert!(
        moved.is_empty(),
        "a refused resume wrote in the run's private folder: {moved:?}"
    );

    fs_write(recorded.events(), &first_log).expect("the log that was accepted is back");
    let (resumed, _) = resume_harness_inner(&accepted, &Harness::new(&source))
        .expect("the resume with the record it accepted");
    assert_eq!(resumed.outcome(), RunOutcome::Complete, "{resumed:?}");
    assert_eq!(
        source.adapter.runs().len(),
        1,
        "the control asked the adapter for the one attempt that was left"
    );
}

/// The folder keeps the run's id, and the opening record in it names another run.
pub(super) fn run_an_older_run_whose_record_names_another_run_is_refused_and_changes_nothing() {
    let (tree, repo) = temp_engine_repo("otherrecord");
    let (run_id, recorded) = unfinished_older_run(&repo, &private_root_for(&repo));
    let other = "01KZTPR7B00000000000000002";
    let log = fs::read_to_string(recorded.events()).expect("the log of the run");
    fs_write(recorded.events(), with_opening_field(&log, "run_id", other))
        .expect("the log with another run's id");
    let source = fake(Effect::EditFile);
    let before = private_snapshot(tree.path());

    let answer = resume_with(&resume_options(&repo, &run_id), &source);

    let moved = moved_entries(&before, &private_snapshot(tree.path()));
    match answer {
        Err(UpstrokeError::EventLog { path, message }) => {
            assert_eq!(path, recorded.events(), "the error names the log");
            assert_eq!(
                message,
                format!("run_started id `{other}` does not match directory `{run_id}`"),
                "the error names both ids"
            );
        }
        Err(error) => panic!("failed for another reason: {error}"),
        Ok(report) => panic!("went on with another run's record: {report:?}"),
    }
    assert!(
        moved.is_empty(),
        "the refused resume wrote in the scratch tree: {moved:?}"
    );
    assert_eq!(
        (source.adapter.runs().len(), source.adapter.reviews_run()),
        (0, 0),
        "the refused resume asked an adapter to build a command"
    );
}

#[cfg(unix)]
pub(super) fn run_an_older_run_goes_on_under_a_private_root_that_is_a_link_to_its_own() {
    let (tree, repo) = temp_engine_repo("linkgiven");
    // The folder for temporary files lies behind a link on macOS, and the run has to record a
    // path without one.
    let own = fs::canonicalize(tree.path())
        .expect("the scratch tree resolves")
        .join("own");
    let (run_id, recorded) = unfinished_older_run(&repo, &own);
    let link = tree.path().join("link");
    fs_symlink(&own, &link).expect("a link to the recorded folder");

    let source = fake(Effect::EditFile);
    let mut opts = resume_options(&repo, &run_id);
    opts.private_root = Some(link);
    let resumed = resume_with(&opts, &source).expect("the resume under a link to its own root");
    assert_eq!(resumed.outcome(), RunOutcome::Complete, "{resumed:?}");
    assert_eq!(
        source.adapter.runs().len(),
        1,
        "the resume asked the adapter for the one attempt that was left"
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
        rundir::scratch_tree::proves_absent(&opts.paths(RUN_ID).expect("a private root").public),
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
