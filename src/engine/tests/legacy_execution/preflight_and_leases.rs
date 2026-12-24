#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

#[test]
fn dirty_tree_is_refused() {
    let (_tree, repo) = temp_engine_repo("dirty");
    fs_write(repo.join("stray.txt"), "uncommitted\n").expect("stray");
    let source = fake(Effect::EditFile);
    let err = run_with(&options(&repo), &source).expect_err("must refuse");
    assert!(err.to_string().contains("not clean"), "got: {err}");
    let branch = git_in(&repo, &["rev-parse", "--abbrev-ref", "HEAD"]);
    assert_eq!(branch.trim(), "main", "no run branch created");
}

#[test]
fn sparse_checkout_preflight_refusal_leaves_worktree_clean() {
    let (_tree, repo) = temp_engine_repo("sparse-worker-preflight");
    git_in(&repo, &["update-index", "--skip-worktree", "README.md"]);
    let source = fake(Effect::EditFile);

    let error = run_with(&options(&repo), &source)
        .expect_err("incomplete materialization must be refused")
        .to_string();
    assert!(error.contains("sparse checkout is active"), "{error}");
    assert!(
        source.adapter.runs().is_empty(),
        "a worker was dispatched before sparse-checkout refusal"
    );
    assert_eq!(
        git_in(&repo, &["rev-parse", "--abbrev-ref", "HEAD"]).trim(),
        "main",
        "preflight refusal must not create or switch a run branch"
    );
    git_in(&repo, &["update-index", "--no-skip-worktree", "README.md"]);
    let worktree_git_dir = Workspace::open(&repo)
        .expect("open worktree")
        .worktree_git_dir()
        .expect("resolve private git dir");
    assert!(
        worktree_git_dir.join("upstroke-worktree.lock").exists(),
        "the regression must exercise acquisition of the private worktree lease"
    );
    assert!(
        !repo.join(".upstroke").exists(),
        "a refused preflight must not create working-tree coordinator state"
    );
    assert!(
        git_in(&repo, &["status", "--porcelain", "--untracked-files=all"])
            .trim()
            .is_empty(),
        "a refused preflight left coordinator state visible to Git"
    );
}

#[test]
fn unresolvable_gate_refuses_at_preflight() {
    let (_tree, repo) = temp_engine_repo("gateresolve");
    seed(
        &repo,
        "## Implement the widget\n<!-- upstroke: id=t1 depends= -->\n",
        Some("[[gates]]\nname = \"ghost\"\ncmd = \"definitely-not-a-real-tool-xyz build\"\n"),
    );

    let mut opts = options(&repo);
    opts.config_path = Some(repo.join("upstroke.toml"));
    let source = fake(Effect::EditFile);
    let err = run_with(&opts, &source).expect_err("must refuse");
    assert!(err.to_string().contains("not found on PATH"), "got: {err}");
    let branch = git_in(&repo, &["rev-parse", "--abbrev-ref", "HEAD"]);
    assert_eq!(branch.trim(), "main", "refused before branching");
}

#[test]
fn max_parallel_above_one_refuses_before_the_run_touches_the_workspace() {
    let (_tree, repo) = temp_engine_repo("maxparallelrefusal");
    seed(
        &repo,
        "## Doomed\n<!-- upstroke: id=t1 kind=implement depends= -->\n",
        Some(
            "[engine]\nmax_parallel = 3\n\n\
             [routing]\nimplement = { chain = [\"small\"], attempts_per = 1 }\n",
        ),
    );
    let head_before = git_in(&repo, &["rev-parse", "HEAD"]);
    let mut opts = options(&repo);
    opts.config_path = Some(repo.join("upstroke.toml"));
    let source = fake(Effect::EditFile);

    let error = run_with(&opts, &source).expect_err("a refused ceiling must not start a run");
    assert!(error.to_string().contains("max_parallel = 3"), "{error}");

    assert!(
        source.adapter.runs().is_empty(),
        "nothing may be spawned, let alone paid for"
    );
    assert!(
        rundir::list_runs(&repo).is_empty(),
        "no run directory: {:?}",
        rundir::list_runs(&repo)
    );
    assert_eq!(
        git_in(&repo, &["branch", "--list", "upstroke/run-*"]),
        "",
        "no run branch"
    );
    assert_eq!(git_in(&repo, &["rev-parse", "HEAD"]), head_before);
    assert_eq!(
        git_in(&repo, &["status", "--porcelain"]),
        "",
        "working tree untouched"
    );
}

#[test]
fn a_refused_ceiling_beats_the_lease_rather_than_racing_it() {
    let (_tree, repo) = temp_engine_repo("ceilingbeforelease");
    seed(
        &repo,
        "## Doomed\n<!-- upstroke: id=t1 kind=implement depends= -->\n",
        Some(
            "[engine]\nmax_parallel = 3\n\n\
             [routing]\nimplement = { chain = [\"small\"], attempts_per = 1 }\n",
        ),
    );
    let lease = worktree_lock_path(&repo);
    assert!(
        !lease.exists(),
        "the fixture has never taken the lease, so the file cannot exist yet"
    );
    let mut opts = options(&repo);
    opts.config_path = Some(repo.join("upstroke.toml"));

    let source = fake(Effect::EditFile);
    let refused = run_with(&opts, &source)
        .expect_err("a ceiling this engine cannot honour must not start a run")
        .to_string();
    assert!(refused.contains("max_parallel = 3"), "{refused}");
    assert!(
        !lease.exists(),
        "the worktree lock file at {} was created before the config was read",
        lease.display()
    );

    let competitor = WorktreeLock::acquire(&repo).expect("a competing holder takes the lease");
    assert!(
        lease.exists(),
        "the competing holder is what creates the file, which is how (a) means anything"
    );
    let contended = run_with(&opts, &source)
        .expect_err("a refused ceiling still refuses while somebody holds the lease")
        .to_string();
    assert!(
        contended.contains("max_parallel = 3"),
        "the config error must win the race it never needed to enter: {contended}"
    );
    assert!(
        !contended.contains("another upstroke process"),
        "lock contention must not be the diagnosis for a config error: {contended}"
    );
    drop(competitor);

    assert!(
        source.adapter.runs().is_empty(),
        "nothing may be spawned, let alone paid for"
    );
    assert!(
        rundir::list_runs(&repo).is_empty(),
        "and no run directory: {:?}",
        rundir::list_runs(&repo)
    );
}

/// Calls `resume` for a run of schemas 1 to 3 and says what it did other than refuse the run: what
/// moved under `top`, a containment, or another answer.
fn beside_the_refusal(
    top: &Path,
    opts: &ResumeOptions,
    resume: impl FnOnce() -> Result<RunReport, UpstrokeError>,
) -> Vec<String> {
    let log = rundir::public_dir(&opts.repo_root, &opts.run_id).join(rundir::EVENT_LOG);
    let refusal = format!(
        "`{}` isn't the log of a schema 4 run. It is from an older build (event schema 1 to 3), and \
         this version doesn't resume such a run. Start a new run. If you started this one yourself, \
         the build that wrote it can finish it. This command started no worker and wrote nothing.",
        log.display()
    );
    let before = private_snapshot(top);
    let contained = crate::runner::host::containment_establishments();
    let answered = resume();
    let mut found = moved_entries(&before, &private_snapshot(top));
    if crate::runner::host::containment_establishments() != contained {
        found.push("a containment was established".to_owned());
    }
    match answered {
        Err(UpstrokeError::Refused { message }) if message == refusal => {}
        other => found.push(format!("the answer: {other:?}")),
    }
    found
}

/// A repository can commit a run of schemas 1 to 3, so no way in goes on with one. The next test
/// shows what such a run reached. Both go with the engine that drove those runs.
#[test]
fn a_resume_refuses_a_run_of_schemas_1_to_3_and_changes_nothing() {
    for schema in 1..=3 {
        let (tree, repo, run_id) = parked_run("old-run-refused");
        until_released(&repo, &run_id);
        let paths = paths_of(&repo, &run_id);
        match schema {
            1 => rewrite_run_started_as_schema_one(&paths, &[]),
            2 => rewrite_run_started_as_schema_two(&paths),
            _ => {}
        }
        let log = fs::read(paths.events()).expect("the log");
        let header = crate::topology::schema::probe_header(&log).expect("its first line");
        assert_eq!(header.schema, schema);
        for lock in [worktree_lock_path(&repo), paths.lock_file()] {
            fs_remove_file(lock).expect("a lock file of the fixture's run");
        }
        put_include(&private_root_for(&repo), IncludeState::Absent);
        let mut opts = resume_options(&repo, &run_id);
        opts.legacy_resume = false;
        let workers = fake(Effect::EditFile);

        let found = beside_the_refusal(tree.path(), &opts, || resume_with(&opts, &workers));
        assert!(found.is_empty(), "schema {schema}, resume_with: {found:#?}");
        let found = beside_the_refusal(tree.path(), &opts, || {
            resume_harness(&opts, &Harness::new(&workers))
        });
        assert!(
            found.is_empty(),
            "schema {schema}, resume_harness: {found:#?}"
        );
        assert!(
            workers.adapter.runs().is_empty(),
            "schema {schema}: a worker ran"
        );
        // Without the plan, a resume that goes on after all stops before it starts a real agent.
        fs_remove_file(repo.join("plan.md")).expect("the plan");
        let found = beside_the_refusal(tree.path(), &opts, || resume(&opts));
        assert!(found.is_empty(), "schema {schema}, resume: {found:#?}");
    }

    let (_tree, repo, run_id) = parked_run("old-run-control");
    let report = resume_answering(&repo, &run_id, Effect::EditFile);
    assert_eq!(report.outcome(), RunOutcome::Complete, "{report:#?}");
}

/// PR819-OLDER-RESUME-DISCARD-DELETES-RUN-LOGS, PR819-SEQUENTIAL-RESUME-PRIVATE-FOLDER-FROM-THE-LOG,
/// PR819-RUN-LOCK-SYMLINK-CREATE and PR819-QUESTION-PAYLOAD-SYMLINK-OVERWRITE, in this order: each is
/// a run that a repository can commit, and a resume that goes on writes or removes other files.
#[cfg(unix)]
#[test]
fn a_refused_old_run_leaves_every_place_its_log_and_links_name_as_it_was() {
    let mut found = Vec::new();
    for shape in [
        "empty ignore file",
        "private folder",
        "run.lock",
        "question",
    ] {
        let (tree, repo, run_id) = parked_run("old-run-shape");
        until_released(&repo, &run_id);
        let paths = paths_of(&repo, &run_id);
        let mut opts = resume_options(&repo, &run_id);
        opts.legacy_resume = false;
        match shape {
            "empty ignore file" => {
                let ignored = repo.join(".upstroke").join(".gitignore");
                fs_write(&ignored, "").expect("the empty ignore file");
                commit_as_the_runs_last(&repo, &paths, &ignored);
            }
            "private folder" => {
                let elsewhere = tree.path().join("elsewhere");
                let runs = Path::new("runs").join(&run_id);
                let store = elsewhere.join(&runs).join(rundir::GATE_WORKTREES_DIR);
                let (intents, snapshots) = (store.join("intents"), store.join("worktrees"));
                fs_create_dir_all(&intents).expect("the intents");
                fs_create_dir_all(snapshots.join("upstroke-gates-1")).expect("a snapshot");
                fs_write(intents.join("upstroke-gates-1.intent"), "").expect("its intent");
                let link = repo.join("elsewhere");
                fs_symlink(&elsewhere, &link).expect("the link");
                commit_as_the_runs_last(&repo, &paths, &link);
                let recorded = link.join(&runs);
                let recorded = recorded.to_str().expect("a path in UTF-8");
                set_in_run_started(&paths, "private_dir", recorded);
                opts.private_root = None;
            }
            "run.lock" => {
                fs_remove_file(paths.lock_file()).expect("the run's lock file");
                fs_symlink(tree.path().join("nowhere"), paths.lock_file()).expect("the link");
            }
            _ => {
                let mut asked = fs::read_dir(paths.questions()).expect("the run's questions");
                let file = asked
                    .next()
                    .expect("one question")
                    .expect("its entry")
                    .path();
                let own = fs::read(&file).expect("the question");
                let target = tree.path().join("notes.txt");
                fs_write(&target, "notes nobody else has").expect("the user's file");
                fs_remove_file(&file).expect("the question, away");
                fs_symlink(&target, &file).expect("the link");
                commit_as_the_runs_last(&repo, &paths, &file);
                git_in(&repo, &["checkout", "-q", "main"]);
                fs_create_dir_all(paths.questions()).expect("the questions' folder");
                fs_write(&file, own).expect("the question, back");
            }
        }

        let workers = fake(Effect::EditFile);
        let here = beside_the_refusal(tree.path(), &opts, || resume_with(&opts, &workers));
        found.extend(here.into_iter().map(|what| format!("{shape}: {what}")));
        if !workers.adapter.runs().is_empty() {
            found.push(format!("{shape}: a worker ran"));
        }
    }
    assert!(found.is_empty(), "{found:#?}");
}

/// Commits `path` on the run's branch, which is checked out, and has the log name that commit.
#[cfg(unix)]
fn commit_as_the_runs_last(repo: &Path, paths: &RunPaths, path: &Path) {
    git_in(
        repo,
        &["add", "-f", path.to_str().expect("a path in UTF-8")],
    );
    git_in(repo, &["commit", "-q", "-m", "a file for the run"]);
    let tip = git_in(repo, &["rev-parse", "HEAD"]);
    set_in_run_started(paths, "base_sha", tip.trim());
}

/// Gives one field of the log's `run_started` record another value.
#[cfg(unix)]
fn set_in_run_started(paths: &RunPaths, field: &str, value: &str) {
    let log = fs::read_to_string(paths.events()).expect("the log");
    let (first, rest) = log.split_once('\n').expect("the log's first line");
    let mut started: serde_json::Value = serde_json::from_str(first).expect("the first event");
    started["data"][field] = value.into();
    fs_write(paths.events(), format!("{started}\n{rest}")).expect("the log");
}

#[test]
fn a_refused_ceiling_beats_both_locks_on_resume() {
    let (_tree, repo, run_id) = parked_run("resumeceilingbeforelocks");
    let paths = paths_of(&repo, &run_id);
    rewrite_run_started_as_schema_two(&paths);
    fs_write(
        repo.join("upstroke.toml"),
        format!("{PARKED_RUN_CONFIG}\n[engine]\nmax_per_agent = 0\n"),
    )
    .expect("today's config");

    let lease = worktree_lock_path(&repo);
    let run_lock = rundir::lock_file(&paths.public);
    for path in [&lease, &run_lock] {
        fs_remove_file(path).unwrap_or_else(|error| {
            panic!("the fixture run left {}: {error}", path.display());
        });
    }

    let refused = resume_err(&repo, &run_id);
    assert!(refused.contains("max_per_agent"), "{refused}");
    assert!(
        !lease.exists(),
        "the worktree lease was taken before the config was read"
    );
    assert!(
        !run_lock.exists(),
        "the run lock was taken before the config was read"
    );

    let competitor = WorktreeLock::acquire(&repo).expect("a competing holder takes the lease");
    let contended = resume_err(&repo, &run_id);
    assert!(
        contended.contains("max_per_agent"),
        "the config error must win the race it never needed to enter: {contended}"
    );
    assert!(
        !contended.contains("another upstroke process"),
        "lock contention must not be the diagnosis for a config error: {contended}"
    );
    drop(competitor);
    assert!(
        !run_lock.exists(),
        "and the run lock stays untaken either way"
    );
}

fn config_with_repairs(repairs: u32) -> String {
    format!(
        "[engine]\nmax_merge_repairs = {repairs}\n\n\
         [routing]\nimplement = {{ chain = [\"small\"], attempts_per = 1 }}\n"
    )
}

#[test]
fn the_analysis_adopted_under_the_lease_is_the_one_its_own_bytes_were_validated_from() {
    let (_tree, repo) = temp_engine_repo("confirmunderlease");
    let config = repo.join("upstroke.toml");
    let mut opts = options(&repo);
    opts.config_path = Some(config.clone());

    fs_write(&config, config_with_repairs(5)).expect("the config before the lease");
    let validated = validate_inputs(&opts, config::EngineLimits::Fresh).expect("pre-lock check");
    fs_write(&config, config_with_repairs(7)).expect("the config at the lease");
    let analysis = validated
        .confirm_under_lease(&opts, config::EngineLimits::Fresh)
        .expect("a valid config is still valid");
    assert_eq!(
        analysis.config.max_merge_repairs, 7,
        "the adopted analysis must describe the bytes the run is holding"
    );

    fs_write(&config, config_with_repairs(5)).expect("the config before the lease");
    let validated = validate_inputs(&opts, config::EngineLimits::Fresh).expect("pre-lock check");
    fs_write(
        &config,
        "[engine]\nmax_parallel = 3\n\n\
         [routing]\nimplement = { chain = [\"small\"], attempts_per = 1 }\n",
    )
    .expect("a ceiling this engine cannot honour");
    let refused = validated
        .confirm_under_lease(&opts, config::EngineLimits::Fresh)
        .expect_err("an unhonourable ceiling must not be adopted because an older file was fine")
        .to_string();
    assert!(refused.contains("max_parallel = 3"), "{refused}");

    fs_write(&config, config_with_repairs(5)).expect("A");
    let validated = validate_inputs(&opts, config::EngineLimits::Fresh).expect("pre-lock check");
    fs_write(&config, config_with_repairs(9)).expect("B");
    fs_write(&config, config_with_repairs(5)).expect("A again");
    let analysis = validated
        .confirm_under_lease(&opts, config::EngineLimits::Fresh)
        .expect("A is what was captured and A is what is there");
    assert_eq!(
        analysis.config.max_merge_repairs, 5,
        "B was adopted from an excursion neither capture can see"
    );
}

#[test]
fn the_gate_derivation_is_taken_under_the_lease_not_carried_over_it() {
    let (_tree, repo) = temp_engine_repo("gatesunderlease");
    let mut opts = options(&repo);
    opts.config_path = Some(repo.join("upstroke.toml"));
    fs_write(opts.config_path.as_ref().expect("config path"), "").expect("an empty config");

    let validated = validate_inputs(&opts, config::EngineLimits::Fresh).expect("pre-lock check");

    fs_write(repo.join("Cargo.toml"), "[package]\nname = \"x\"\n").expect("a rust repo now");
    let analysis = validated
        .confirm_under_lease(&opts, config::EngineLimits::Fresh)
        .expect("a shape change is not a refusal");
    assert_eq!(
        analysis
            .gates
            .iter()
            .map(|gate| gate.name.clone())
            .collect::<Vec<_>>(),
        vec!["check".to_owned(), "test".to_owned()],
        "the gates a run is held to must be derived from the worktree it holds"
    );
}
