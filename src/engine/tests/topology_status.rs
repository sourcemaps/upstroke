#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

// ---------------------------------------------------------------------------
// PR12 S10: the read commands over a schema-4 log (D1, D3, D10)
// ---------------------------------------------------------------------------

/// P12-W12. `status` on a schema-4 run reads the committed prefix only: its
/// projection equals the barrier's replay and the run's own `report.json`; with
/// a writer holding the run and a torn tail at the end of the log, it reports
/// both, names the runner identity, and leaves the log's bytes and mtime as it
/// found them; `--follow` prints the run's events and stops once it finished.
#[test]
fn a_schema_4_status_reads_the_committed_prefix_and_leaves_the_log_as_it_found_it() {
    let (_tree, repo) = temp_engine_repo("topology-status");
    let source = SharedTopologyStubs(std::sync::Arc::new(TopologyStub::new(
        TOPOLOGY_STUB_EDIT,
        0,
    )));
    let report = run_with(&topology_options(&repo), &source).expect("the schema-4 run completes");
    until_released(&repo, &report.run_id);
    let public = rundir::public_dir(&repo, &report.run_id);
    let log = public.join("events.jsonl");

    let projected = crate::engine::topology::observe::observe(&repo, &report.run_id)
        .expect("the observer reads the run")
        .expect("a schema-4 log")
        .report()
        .expect("the projection derives");
    let written: crate::engine::topology::report::TopologyReport =
        serde_json::from_slice(&fs::read(public.join("report.json")).expect("report.json"))
            .expect("report.json is a topology report");
    assert_eq!(
        projected, written,
        "status's projection is the one the live run wrote at its finish"
    );
    let plan_bytes = fs::read(public.join("plan.normalized.json")).expect("the frozen plan");
    let inputs = crate::topology::fold::FrozenInputs {
        plan: serde_json::from_slice(&plan_bytes).expect("the frozen plan parses"),
        normalized_plan_digest: events::normalized_plan_digest(&plan_bytes),
    };
    let mut warnings = Vec::new();
    let barrier = crate::events::log::establish_stable_prefix(
        &log,
        inputs,
        None,
        &mut warnings,
        &mut crate::events::log::NoEventHooks,
    )
    .expect("the barrier proves the finished run's prefix");
    assert_eq!(
        crate::engine::topology::report::topology_status(&report.run_id, &barrier)
            .expect("the barrier's replay projects"),
        projected,
        "and the one the barrier's replay derives"
    );
    drop(barrier);

    let mut torn = fs::read(&log).expect("the log");
    torn.extend_from_slice(b"{\"ts\":\"2026-11-02T09:00:00Z\",\"event\":\"capacity_snap");
    fs_write(&log, &torn).expect("a writer interrupted mid-line");
    let mtime = fs::metadata(&log)
        .and_then(|metadata| metadata.modified())
        .expect("the log's mtime");
    let held = RunLock::acquire(&public).expect("a live writer's lock");
    let status = crate::status::load(&repo, Some(&report.run_id)).expect("status reads a held run");
    let rendered = crate::status::render(&status);
    drop(held);
    for expected in [
        format!("run {}: complete", report.run_id),
        "runner: host (host-v1)".to_owned(),
        "log: schema 4".to_owned(),
        "state: running now".to_owned(),
        "byte(s) after its last commit marker".to_owned(),
    ] {
        assert!(rendered.contains(&expected), "`{expected}` in:\n{rendered}");
    }
    assert_eq!(
        fs::read(&log).expect("the log"),
        torn,
        "status changed the log's bytes"
    );
    assert_eq!(
        fs::metadata(&log)
            .and_then(|metadata| metadata.modified())
            .expect("the log's mtime"),
        mtime,
        "status changed the log's mtime"
    );
    assert_eq!(
        crate::engine::topology::observe::observe(&repo, &report.run_id)
            .expect("observes")
            .expect("a schema-4 log")
            .report()
            .expect("projects"),
        projected,
        "a torn tail is not part of the projection"
    );

    let sleeper = RecordingSleeper::default();
    let mut out: Vec<u8> = Vec::new();
    crate::status::follow(&status, &sleeper, Duration::ZERO, 2, &mut out).expect("follow");
    let followed = String::from_utf8(out).expect("utf8");
    let first = followed.lines().next().unwrap_or_default();
    assert!(first.contains("run_started"), "{followed}");
    assert!(
        followed
            .lines()
            .last()
            .is_some_and(|last| last.contains("run_finished complete")),
        "{followed}"
    );
}

#[test]
fn a_schema_4_follow_prints_one_line_per_event_and_no_raw_control_whatever_the_plan_or_the_record_holds()
 {
    let (_tree, repo) = temp_engine_repo("topology-follow-controls");
    seed(
        &repo,
        "## One\n<!-- upstroke: id=t1\u{1b}[2J kind=implement depends= -->\nMake it.\n",
        None,
    );
    let source = SharedTopologyStubs(std::sync::Arc::new(TopologyStub::new(
        TOPOLOGY_STUB_EDIT,
        0,
    )));
    let report = run_with(&topology_options(&repo), &source).expect("the run completes");
    assert_eq!(report.outcome(), RunOutcome::Complete, "{report:#?}");
    until_released(&repo, &report.run_id);
    let committed = log_events(&repo, &report.run_id);

    let loaded = crate::status::load(&repo, Some(&report.run_id)).expect("status reads the run");
    let mut out: Vec<u8> = Vec::new();
    crate::status::follow(
        &loaded,
        &RecordingSleeper::default(),
        Duration::ZERO,
        2,
        &mut out,
    )
    .expect("follow");
    let followed = String::from_utf8(out).expect("utf8");
    assert_eq!(
        followed.lines().count(),
        committed.len(),
        "one physical line per committed event:\n{followed}"
    );
    assert!(
        !followed.chars().any(|c| c.is_control() && c != '\n'),
        "no raw control reaches the terminal: {followed:?}"
    );
    for kind in ["attempt_started", "task_merged"] {
        assert!(
            followed
                .lines()
                .any(|line| line.contains(kind) && line.contains("t1\\u{1b}[2J")),
            "the `{kind}` line names the task with its control made visible:\n{followed}"
        );
    }

    let observed = crate::engine::topology::observe::observe(&repo, &report.run_id)
        .expect("observes")
        .expect("a schema-4 log");
    let mut hostile = observed
        .events()
        .iter()
        .find(|event| event.body.kind() == "attempt_started")
        .expect("the run started an attempt")
        .clone();
    hostile.ts = "2026-11-04T00:00:00Z\r\u{1b}[2K".to_owned();
    if let crate::topology::events::TopologyEventBody::AttemptStarted { data } = &mut hostile.body {
        data.binding.agent = "agent\n\u{1b}[31m".to_owned();
        data.binding.model = "model\t\u{7}".to_owned();
    }
    let line = observed.describe(&hostile);
    assert!(
        !line.chars().any(char::is_control),
        "a recorded field's controls never reach the line: {line:?}"
    );
    assert!(
        line.contains("agent \\u{1b}[31m") && line.contains("model \\u{7}"),
        "{line:?}"
    );
}

#[test]
fn a_fresh_schema_4_run_refuses_a_staged_an_unstaged_or_an_untracked_change_before_any_worker_or_log()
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

fn cut_log_after(
    repo: &Path,
    run_id: &str,
    kind: &str,
    matches: impl Fn(&serde_json::Value) -> bool,
) {
    let log = rundir::public_dir(repo, run_id).join("events.jsonl");
    let text = fs::read_to_string(&log).expect("the run's event log");
    let mut kept = String::new();
    for line in text.split_inclusive('\n') {
        kept.push_str(line);
        let event: serde_json::Value =
            serde_json::from_str(line.trim_end()).expect("a committed event");
        if event["event"] == kind && matches(&event) {
            fs_write(&log, kept).expect("the log, cut where its coordinator died");
            return;
        }
    }
    panic!("the premise: the log commits a matching `{kind}`:\n{text}");
}

/// The `status` a reader gets for `run_id`, through the public load and render.
fn upstroke_status(repo: &Path, run_id: &str) -> String {
    crate::status::render(&crate::status::load(repo, Some(run_id)).expect("status reads the run"))
}

/// The ledger row `status` prints for task `id`, split into its cells.
fn ledger_cells(status: &str, id: &str) -> Vec<String> {
    let ledger = status
        .split_once("\nledger:\n")
        .map(|(_, ledger)| ledger)
        .unwrap_or_else(|| panic!("status prints a ledger:\n{status}"));
    ledger
        .lines()
        .find(|line| line.split_whitespace().next() == Some(id))
        .unwrap_or_else(|| panic!("the ledger has a row for `{id}`:\n{status}"))
        .split_whitespace()
        .map(str::to_owned)
        .collect()
}

/// L3 (regression review 3, finding 3; DESIGN §18, "the report and its ledger (§13)"). A
/// schema-4 `status` prints the accounting projection `run` reports: the task ledger, the
/// known total, its floors and the per-pool drain. A completed run of two tasks on one pool
/// prints, byte for byte, the ledger the run itself returned, and its two fast merges say
/// they spent nothing on review. The same log cut just after the second task's
/// `attempt_started`, as a coordinator that died there leaves it, prints the first task's
/// known spend and marks everything the cut-off attempt reaches as a floor: its row, the
/// total and the pool, with the legend that says what `?` means.
#[test]
fn a_schema_4_status_prints_the_ledger_run_reports_for_a_completed_and_an_interrupted_run() {
    let (tree, repo) = temp_engine_repo("topology-status-ledger");
    let mut opts = topology_options(&repo);
    opts.pools_path = Some(stub_pool_file(&tree));
    let source = SharedTopologyStubs(std::sync::Arc::new(TopologyStub::new(
        TOPOLOGY_STUB_EDIT,
        0,
    )));
    let report = run_with(&opts, &source).expect("the schema-4 run completes");
    assert_eq!(report.outcome(), RunOutcome::Complete, "{report:#?}");
    until_released(&repo, &report.run_id);
    let ledger = report.render_ledger();
    assert!(
        !report.total_is_floor() && report.total_cost_usd > 0.0 && ledger.contains("claude-max"),
        "the premise: every amount is known and the pool paid for it:\n{ledger}"
    );

    let status = upstroke_status(&repo, &report.run_id);
    assert!(
        status.contains(&ledger),
        "status prints the ledger the run reported:\n{status}\n--- the run's ledger:\n{ledger}"
    );
    let fast: Vec<&str> = status
        .lines()
        .filter(|line| line.contains(" fast expected "))
        .collect();
    assert_eq!(
        fast.len(),
        2,
        "the premise: both merges were fast:\n{status}"
    );
    assert!(
        fast.iter()
            .all(|line| line.ends_with("(0 review(s), cost none)")),
        "a fast merge runs no review, so its spend is known to be none:\n{status}"
    );

    let first = task(&report, "t1")
        .total_cost_usd()
        .expect("the first task's spend is known");
    let second = crate::engine::topology::observe::observe(&repo, &report.run_id)
        .expect("observes")
        .expect("a schema-4 log")
        .registry()
        .and_then(|registry| {
            registry
                .entries()
                .iter()
                .find(|entry| entry.display_id.as_str() == "t2")
        })
        .map(|entry| entry.key.0)
        .expect("t2 is registered");
    cut_log_after(&repo, &report.run_id, "attempt_started", |event| {
        event["data"]["key"] == second
    });
    let status = upstroke_status(&repo, &report.run_id);
    assert!(status.contains("state: interrupted"), "{status}");
    let known = ledger_cells(&status, "t1");
    assert_eq!(
        known.last().map(String::as_str),
        Some(format!("${first:.4}").as_str()),
        "the first task's spend is known and exact: {known:?}\n{status}"
    );
    let cut = ledger_cells(&status, "t2");
    assert!(
        cut.get(1).map(String::as_str) == Some("1")
            && cut.len() > 3
            && cut.iter().rev().take(3).all(|cell| cell == "—"),
        "the cut-off attempt is counted, and nothing it spent is known: {cut:?}\n{status}"
    );
    for floor in [
        format!("  total ${first:.4}? (api-equivalent"),
        "  `?` marks a figure missing an attempt".to_owned(),
        format!("    claude-max: 3 attempt(s), ${first:.4}?"),
    ] {
        assert!(
            status.contains(&floor),
            "the known spend is a floor, not a total: no `{floor}` in\n{status}"
        );
    }
}

/// L3, the integration reviews. Two independent tasks at width 2 make the second merge a stale
/// candidate's re-verification, whose review pass is paid for by the verified task. A completed
/// run's `status` prints the ledger the run reported, that pass's cost on the integration row
/// and "none" on the fast one. The same log cut just after `merge_verification_started` leaves
/// the verification in flight: the verified task's review is a floor, and so is the total.
#[cfg(unix)]
#[test]
fn a_schema_4_status_prints_the_integration_review_spend_run_reports_and_its_floor_once_cut_off() {
    let (tree, repo) = temp_engine_repo("topology-status-integration");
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
    let report = run_with(&opts, &source).expect("the schema-4 run completes");
    assert_eq!(report.outcome(), RunOutcome::Complete, "{report:#?}");
    until_released(&repo, &report.run_id);
    let observed = crate::engine::topology::observe::observe(&repo, &report.run_id)
        .expect("observes")
        .expect("a schema-4 log");
    let projected = observed.report().expect("projects");
    let stale = projected
        .integration_ledger
        .iter()
        .find(|row| row.basis == "stale_clean")
        .unwrap_or_else(|| {
            panic!(
                "the premise: one merge was a stale candidate's re-verification: {:#?}",
                projected.integration_ledger
            )
        });
    let paid = match (stale.reviews, stale.review_cost_usd) {
        (1.., Some(cost)) if !stale.review_cost_incomplete => cost,
        _ => panic!("the premise: the re-verification ran a priced review pass: {stale:#?}"),
    };
    let verified = observed.display_id(stale.candidate.key);

    let ledger = report.render_ledger();
    let status = upstroke_status(&repo, &report.run_id);
    assert!(
        status.contains(&ledger),
        "status prints the ledger the run reported:\n{status}\n--- the run's ledger:\n{ledger}"
    );
    for (basis, cost) in [
        (
            "stale_clean",
            format!("({} review(s), cost ${paid:.4})", stale.reviews),
        ),
        ("fast", "(0 review(s), cost none)".to_owned()),
    ] {
        assert!(
            status
                .lines()
                .any(|line| line.contains(&format!(" {basis} expected ")) && line.ends_with(&cost)),
            "the {basis} integration row ends `{cost}`:\n{status}"
        );
    }

    cut_log_after(&repo, &report.run_id, "merge_verification_started", |_| {
        true
    });
    let status = upstroke_status(&repo, &report.run_id);
    assert!(status.contains("state: interrupted"), "{status}");
    let cells = ledger_cells(&status, &verified);
    let review = cells
        .get(cells.len().saturating_sub(2))
        .map_or("", String::as_str);
    assert!(
        review.starts_with('$') && review.ends_with('?'),
        "the verified task's review is what its attempt's pass cost, and a floor: {cells:?}\n{status}"
    );
    assert!(
        status
            .lines()
            .any(|line| line.trim_start().starts_with("total $")
                && line.contains("? (api-equivalent")),
        "the run's total is a floor:\n{status}"
    );
    assert!(
        status
            .lines()
            .any(|line| line.contains(" -> open ")
                && line.ends_with("(0 review(s), cost ? (unknown))")),
        "the verification in flight is unknown on its integration row:\n{status}"
    );
}

/// L4 (regression review 3, finding 4). A completed production run in a repository with no
/// `.upstroke` exclusion leaves its generated public files (its log, frozen plan, report and
/// locks) where Git ignores them: `git status` lists nothing, and an ordinary `git add -A`
/// stages nothing.
#[test]
fn a_completed_schema_4_run_leaves_no_generated_file_for_an_ordinary_git_add_to_take() {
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
#[test]
fn a_schema_4_resume_restores_a_missing_run_exclusion() {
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

#[derive(Debug, Clone, Copy)]
enum ExclusionState {
    Absent,
    Changed,
}

/// Leaves the checkout's run exclusion absent — `.upstroke` itself gone when nothing else is in
/// it — or holding bytes that exclude nothing, so that making it is visible in every path and
/// byte it touches.
fn put_exclusion(repo: &Path, state: ExclusionState) {
    let namespace = repo.join(".upstroke");
    let exclusion = namespace.join(".gitignore");
    match state {
        ExclusionState::Absent => {
            if exclusion.exists() {
                fs_remove_file(&exclusion).expect("the exclusion, removed");
            }
            if namespace.exists()
                && fs::read_dir(&namespace)
                    .expect("the namespace")
                    .next()
                    .is_none()
            {
                fs_remove_dir(&namespace).expect("the empty namespace, removed");
            }
        }
        ExclusionState::Changed => {
            fs_create_dir_all(&namespace).expect("the namespace");
            fs_write(&exclusion, "# excludes nothing\n").expect("an exclusion of other bytes");
        }
    }
}

/// Everything persistent in the checkout but its Git directory, the checkout itself included,
/// by path relative to it: the operator's files and the engine's `.upstroke` namespace, its
/// exclusion and every run's public half with its log. [`private_snapshot`]'s walk, without
/// `.git`, whose refs [`every_ref`] reads and whose lease file belongs to the lease's holder.
fn public_snapshot(repo: &Path) -> std::collections::BTreeMap<PathBuf, PrivateEntry> {
    snapshot_under(repo, true, "")
}

fn public_snapshot_in(
    repo: &Path,
    case: &str,
) -> std::collections::BTreeMap<PathBuf, PrivateEntry> {
    snapshot_under(repo, true, case)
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

/// With nothing holding the lease, `command` is admitted and makes the run exclusion and the
/// include from their absent states: the exclusion's fixed `*`, the include's fixed bytes, and
/// on Unix the include's directory at `0700`.
fn assert_admitted_and_published(
    repo: &Path,
    command: impl Fn() -> Result<RunReport, UpstrokeError>,
) -> RunReport {
    let home = private_root_for(repo);
    put_exclusion(repo, ExclusionState::Absent);
    put_include(&home, IncludeState::Absent);
    let report = command().expect("with the lease free the command is admitted");
    until_released(repo, &report.run_id);
    assert_eq!(
        fs::read(repo.join(".upstroke").join(".gitignore")).expect("the run exclusion"),
        b"*\n",
        "the admitted command made the run exclusion"
    );
    assert_eq!(
        fs::read(include_for(repo)).expect("the include"),
        crate::runner::host::RECORDED_OBJECTS_INCLUDE,
        "the admitted command published the include"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = fs::metadata(home.join("git"))
            .expect("the include's directory")
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o700, "{mode:o}");
    }
    report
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
#[test]
fn a_fresh_schema_4_run_that_loses_the_worktree_lease_publishes_no_exclusion_and_no_include() {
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
#[test]
fn a_schema_4_resume_that_loses_the_worktree_lease_restores_no_exclusion_and_writes_no_include() {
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
#[test]
fn a_fresh_schema_4_run_over_the_default_root_that_loses_the_worktree_lease_creates_nothing_under_home()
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
#[test]
#[ignore = "subprocess helper"]
fn default_root_lease_child() {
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

fn with_initial_read_failing<T>(log: &Path, call: impl FnOnce() -> T) -> (T, usize) {
    let fault = crate::engine::topology::entry::initial_log_read_fault::arm(log);
    let result = call();
    (result, fault.hits())
}

fn assert_the_initial_read_refused(refused: Option<UpstrokeError>, log: &Path, case: &str) {
    match refused {
        Some(UpstrokeError::Io { path, source }) => {
            assert_eq!(path, log, "{case}: the refusal names another path");
            assert_eq!(
                source.to_string(),
                crate::engine::topology::entry::initial_log_read_fault::INJECTED,
                "{case}: the refusal is not the failed read's own"
            );
        }
        other => panic!("{case}: not the failed initial read's own refusal: {other:?}"),
    }
}

#[test]
fn a_schema_4_resume_whose_router_cannot_read_its_log_refuses_before_publishing_anything() {
    use crate::engine::topology::entry::route_resume;

    let (_tree, repo) = temp_engine_repo("topology-resume-unread-route");
    let stub = ObservedStub::new(1);
    let source = BorrowedObserved(&stub);
    let parked = run_with(&topology_options(&repo), &source).expect("the run parks");
    assert_eq!(parked.outcome(), RunOutcome::Parked, "{parked:#?}");
    until_released(&repo, &parked.run_id);
    let public = rundir::public_dir(&repo, &parked.run_id);
    let log = public.join(rundir::EVENT_LOG);
    let committed = fs::read(&log).expect("the parked run's log");
    let home = private_root_for(&repo);
    let resume = resume_options(&repo, &parked.run_id);
    assert_eq!(
        rundir::classify_run_dir(&public),
        rundir::RunDirClass::Committed,
        "the premise: the census classifies the run's committed header"
    );
    assert_eq!(
        rundir::resolve_run_id(&repo, &parked.run_id)
            .ok()
            .as_deref(),
        Some(parked.run_id.as_str()),
        "the premise: the run's id resolves"
    );
    assert!(
        route_resume(&resume)
            .expect("a readable schema-4 log routes")
            .is_some(),
        "the control: read, its header routes the resume to the topology"
    );

    for exclusion in [ExclusionState::Absent, ExclusionState::Changed] {
        for include in [IncludeState::Absent, IncludeState::Changed] {
            put_exclusion(&repo, exclusion);
            put_include(&home, include);
            let lease = WorktreeLock::acquire(&repo).expect("the test's lease");
            let checkout = public_snapshot(&repo);
            let private = private_snapshot(&home);
            let refs = every_ref(&repo);
            let calls = stub.built().len();
            let (refused, reads) =
                with_initial_read_failing(&log, || resume_with(&resume, &source));
            let checkout_after = public_snapshot(&repo);
            let private_after = private_snapshot(&home);
            let refs_after = every_ref(&repo);
            drop(lease);
            let case = format!("exclusion {exclusion:?}, include {include:?}");
            let moved = moved_entries(&private, &private_after);
            assert!(
                moved.is_empty(),
                "{case}: the unread resume wrote under the private root: {moved:?}"
            );
            let moved = moved_entries(&checkout, &checkout_after);
            assert!(
                moved.is_empty(),
                "{case}: the unread resume wrote in the checkout: {moved:?}"
            );
            assert_eq!(refs_after, refs, "{case}: the refs moved");
            assert_eq!(
                stub.built().len(),
                calls,
                "{case}: a worker or reviewer was built"
            );
            assert_eq!(reads, 1, "{case}: the router's initial read failed once");
            assert_the_initial_read_refused(refused.err(), &log, &case);
        }
    }

    let private_dir = private_dir_of(&repo, &parked.run_id);
    let owner_path = private_dir.join(rundir::OWNER_RECORD);
    let commit_path = private_dir.join(rundir::COMMIT_RECORD);
    let owner = fs::read(&owner_path).expect("owner.json");
    let commit = fs::read(&commit_path).expect("committed.json");
    let with_field = |record: &[u8], field: &str, value: &str| {
        let mut parsed: serde_json::Value = serde_json::from_slice(record).expect("a record");
        parsed[field] = serde_json::Value::from(value);
        serde_json::to_vec(&parsed).expect("the damaged record")
    };
    for (what, path, original, damaged, says) in [
        (
            "another run's owner record",
            &owner_path,
            &owner,
            with_field(&owner, "run_id", "01FOREIGNRUN00000000000000"),
            "records run id",
        ),
        (
            "a commit record of another first line",
            &commit_path,
            &commit,
            with_field(
                &commit,
                "run_started_sha256",
                "sha256:0000000000000000000000000000000000000000000000000000000000000000",
            ),
            "says the committed first line digests",
        ),
    ] {
        fs_write(path, &damaged).expect("the record, damaged");
        put_include(&home, IncludeState::Absent);
        let private = private_snapshot(&home);
        let (refused, reads) = with_initial_read_failing(&log, || resume_with(&resume, &source));
        let moved = moved_entries(&private, &private_snapshot(&home));
        assert!(
            moved.is_empty(),
            "{what}, its log unread: the resume wrote under the private root: {moved:?}"
        );
        assert_eq!(reads, 1, "{what}: the router's initial read failed once");
        assert_the_initial_read_refused(refused.err(), &log, what);
        let refused = resume_with(&resume, &source)
            .expect_err("read, a run whose records do not prove it is refused");
        let moved = moved_entries(&private, &private_snapshot(&home));
        assert!(
            moved.is_empty(),
            "{what}, its log read: the resume wrote under the private root: {moved:?}"
        );
        assert!(refused.to_string().contains(says), "{what}: {refused}");
        fs_write(path, original).expect("the record, restored");
    }

    put_include(&home, IncludeState::Changed);
    let lease = WorktreeLock::acquire(&repo).expect("the test's lease");
    let checkout = public_snapshot(&repo);
    let private = private_snapshot(&home);
    let refused = resume_with(&resume, &source).expect_err("read, the resume meets the lease");
    let checkout_after = public_snapshot(&repo);
    let private_after = private_snapshot(&home);
    drop(lease);
    assert!(
        refused.to_string().contains("is already driving worktree"),
        "{refused}"
    );
    let moved = moved_entries(&private, &private_after);
    assert!(
        moved.is_empty(),
        "read, the refused resume wrote under the private root: {moved:?}"
    );
    let moved = moved_entries(&checkout, &checkout_after);
    assert!(
        moved.is_empty(),
        "read, the refused resume wrote in the checkout: {moved:?}"
    );
    assert!(
        fs::read(&log).expect("the log") == committed,
        "a refused resume wrote the log"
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

    let (_legacy_tree, legacy_repo, legacy_run) = parked_run("topology-resume-unread-legacy");
    let legacy_resume = resume_options(&legacy_repo, &legacy_run);
    let legacy_log = rundir::public_dir(&legacy_repo, &legacy_run).join(rundir::EVENT_LOG);
    let legacy_home = private_root_for(&legacy_repo);
    assert!(
        route_resume(&legacy_resume)
            .expect("a readable legacy log routes")
            .is_none(),
        "the control: read, a legacy header routes the resume to the legacy lines"
    );
    put_include(&legacy_home, IncludeState::Absent);
    let checkout = public_snapshot(&legacy_repo);
    let private = private_snapshot(&legacy_home);
    let (refused, reads) = with_initial_read_failing(&legacy_log, || {
        resume_with(&legacy_resume, &fake(Effect::EditFile))
    });
    let moved = moved_entries(&private, &private_snapshot(&legacy_home));
    assert!(
        moved.is_empty(),
        "a legacy run's unread log: the resume wrote under the private root: {moved:?}"
    );
    let moved = moved_entries(&checkout, &public_snapshot(&legacy_repo));
    assert!(
        moved.is_empty(),
        "a legacy run's unread log: the resume wrote in the checkout: {moved:?}"
    );
    assert_eq!(reads, 1, "the legacy router's initial read failed once");
    assert_the_initial_read_refused(
        refused.err(),
        &legacy_log,
        "a legacy run whose log the router cannot read",
    );
    let report = resume_answering(&legacy_repo, &legacy_run, Effect::EditFile);
    assert_eq!(report.outcome(), RunOutcome::Complete, "{report:#?}");
    assert_eq!(
        fs::read(include_for(&legacy_repo)).expect("the include"),
        crate::runner::host::RECORDED_OBJECTS_INCLUDE,
        "read, the legacy lines published the include as before"
    );
}

#[cfg(unix)]
const DEFAULT_ROOT_UNREAD_REPO: &str = "UPSTROKE_DEFAULT_ROOT_UNREAD_REPO";

#[cfg(unix)]
const DEFAULT_ROOT_UNREAD_RUN: &str = "UPSTROKE_DEFAULT_ROOT_UNREAD_RUN";

#[cfg(unix)]
const DEFAULT_ROOT_UNREAD_DONE: &str =
    "default-root unread resume: refused in both default-root states, then admitted";

#[cfg(unix)]
#[test]
fn a_schema_4_resume_over_the_default_root_whose_router_cannot_read_its_log_creates_nothing_under_home()
 {
    let (tree, repo) = temp_engine_repo("topology-default-root-unread");
    let stub = ObservedStub::new(1);
    let parked =
        run_with(&topology_options(&repo), &BorrowedObserved(&stub)).expect("the run parks");
    assert_eq!(parked.outcome(), RunOutcome::Parked, "{parked:#?}");
    until_released(&repo, &parked.run_id);
    let home = tree.path().join("child-home");
    fs_create_dir(&home).expect("the child's home");
    let ended = crate::agent::proc::test_support::run_test_isolated(
        "engine::tests::topology_status::default_root_unread_resume_child",
        &[
            ("HOME", home.as_os_str()),
            ("USERPROFILE", home.as_os_str()),
            (DEFAULT_ROOT_UNREAD_REPO, repo.as_os_str()),
            (
                DEFAULT_ROOT_UNREAD_RUN,
                std::ffi::OsStr::new(parked.run_id.as_str()),
            ),
        ],
        Duration::from_secs(300),
    );
    assert!(
        ended.status.is_some_and(|status| status.success())
            && ended.stdout.contains("1 passed")
            && ended.stderr.contains(DEFAULT_ROOT_UNREAD_DONE),
        "the default-root resume, refused on its unread log and then admitted: {ended}"
    );
}

#[cfg(unix)]
#[test]
#[ignore = "subprocess helper"]
fn default_root_unread_resume_child() {
    let (Some(repo), Some(run_id)) = (
        std::env::var_os(DEFAULT_ROOT_UNREAD_REPO).map(PathBuf::from),
        std::env::var(DEFAULT_ROOT_UNREAD_RUN).ok(),
    ) else {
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
    let log = rundir::public_dir(&repo, &run_id).join(rundir::EVENT_LOG);
    let mut resume = resume_options(&repo, &run_id);
    resume.private_root = None;
    let stub = ObservedStub::new(0);
    let source = BorrowedObserved(&stub);

    for state in ["no default root", "a default root holding another include"] {
        if state != "no default root" {
            put_include(&root, IncludeState::Changed);
        }
        let lease = WorktreeLock::acquire(&repo).expect("the test's lease");
        let homes = private_snapshot(&home);
        let checkout = public_snapshot(&repo);
        let refs = every_ref(&repo);
        let (refused, reads) = with_initial_read_failing(&log, || resume_with(&resume, &source));
        let homes_after = private_snapshot(&home);
        let checkout_after = public_snapshot(&repo);
        let refs_after = every_ref(&repo);
        drop(lease);
        let moved = moved_entries(&homes, &homes_after);
        assert!(
            moved.is_empty(),
            "{state}: the unread resume wrote under the home: {moved:?}"
        );
        let moved = moved_entries(&checkout, &checkout_after);
        assert!(
            moved.is_empty(),
            "{state}: the unread resume wrote in the checkout: {moved:?}"
        );
        assert_eq!(refs_after, refs, "{state}: the refs moved");
        assert!(
            stub.built().is_empty(),
            "{state}: a worker or reviewer was built"
        );
        assert_eq!(reads, 1, "{state}: the router's initial read failed once");
        assert_the_initial_read_refused(refused.err(), &log, state);
    }

    let homes = private_snapshot(&home);
    let report = assert_admitted_and_published(&repo, || resume_with(&resume, &source));
    assert_eq!(report.run_id, run_id);
    let moved = moved_entries(&homes, &private_snapshot(&home));
    assert!(
        moved.is_empty(),
        "read, the schema-4 resume wrote under today's default root, which is not its authority: \
         {moved:?}"
    );
    crate::workspace_manager::fixture::say(DEFAULT_ROOT_UNREAD_DONE);
}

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

#[test]
#[ignore = "subprocess helper"]
fn worktree_lease_contender() {
    let (Some(repo), Some(git_dir)) = (
        std::env::var_os(CONTENDER_REPO).map(PathBuf::from),
        std::env::var_os(CONTENDER_GIT_DIR).map(PathBuf::from),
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

#[test]
fn a_retained_schema_4_husk_is_refused_before_any_root_is_published() {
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
#[test]
fn a_retained_schema_4_husk_resumed_over_the_default_root_creates_nothing_under_home() {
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
#[test]
#[ignore = "subprocess helper"]
fn default_root_husk_resume_child() {
    let (Some(repo), Some(run_id), Some(creation_root)) = (
        std::env::var_os(DEFAULT_ROOT_HUSK_REPO).map(PathBuf::from),
        std::env::var(DEFAULT_ROOT_HUSK_RUN).ok(),
        std::env::var_os(DEFAULT_ROOT_HUSK_CREATION_ROOT).map(PathBuf::from),
    ) else {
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

#[test]
fn a_budget_stopped_schema_4_resume_recreates_its_pruned_execution_root_where_it_recorded_it() {
    let (_tree, repo) = temp_engine_repo("topology-pruned-root");
    seed(&repo, ONE_ATTEMPT_PLAN, Some(ONE_ATTEMPT_ROUTING));
    let source = SharedTopologyStubs(std::sync::Arc::new(TopologyStub::new(
        TOPOLOGY_STUB_EDIT,
        0,
    )));
    let mut opts = topology_options(&repo);
    opts.budget_usd = Some(0.015);
    let stopped = run_with(&opts, &source).expect("the run ends");
    assert_eq!(
        stopped.outcome(),
        RunOutcome::BudgetExceeded,
        "{stopped:#?}"
    );
    until_released(&repo, &stopped.run_id);
    let recorded = recorded_execution_root(&repo, &stopped.run_id);
    assert!(
        fs::symlink_metadata(&recorded).is_err(),
        "the premise: finalization pruned the stopped run's emptied root"
    );
    let namespaces = execution_namespaces(&repo);

    let mut resume = resume_options(&repo, &stopped.run_id);
    resume.private_root = None;
    resume.budget_usd = Some(1.0);
    let resumed = resume_with(&resume, &source).expect("a budget-stopped run resumes");
    until_released(&repo, &stopped.run_id);
    assert!(
        resumed.warnings.iter().any(|warning| warning.contains(
            "the execution root was pruned when the run last ended and has been recreated"
        )),
        "the resume recreated the pruned root: {:?}",
        resumed.warnings
    );
    assert_eq!(
        execution_namespaces(&repo),
        namespaces,
        "the resume made no other namespace"
    );
}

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
#[test]
fn a_schema_4_resume_under_another_effective_common_directory_refuses_before_any_effect() {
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
#[test]
#[ignore = "subprocess helper"]
fn common_dir_refused_resume_child() {
    let (Some(repo), Some(open), Some(finished), Some(other)) = (
        std::env::var_os(COMMON_DIR_REPO).map(PathBuf::from),
        std::env::var(COMMON_DIR_OPEN_RUN).ok(),
        std::env::var(COMMON_DIR_FINISHED_RUN).ok(),
        std::env::var_os("GIT_COMMON_DIR").map(PathBuf::from),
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
#[test]
#[ignore = "subprocess helper"]
fn common_dir_admitted_resume_child() {
    let (Some(repo), Some(open), Some(finished)) = (
        std::env::var_os(COMMON_DIR_REPO).map(PathBuf::from),
        std::env::var(COMMON_DIR_OPEN_RUN).ok(),
        std::env::var(COMMON_DIR_FINISHED_RUN).ok(),
    ) else {
        return;
    };
    assert!(
        std::env::var_os("GIT_COMMON_DIR").is_some(),
        "the premise: this process's Git environment names a common directory"
    );
    assert_admitted_at_the_recorded_roots(&repo, &open, &finished);
    crate::workspace_manager::fixture::say(COMMON_DIR_ADMITTED);
}

/// P12-W13. A parked schema-4 question has no payload file: `status` names it,
/// `show` renders it from the fold by an id prefix, `answer` records it once and
/// refuses a second, the resume ingests it from the file the run polls, and an
/// answer after that refuses the settled question as no longer open.
#[test]
pub(super) fn a_parked_schema_4_question_is_shown_answered_once_and_ingested_on_resume() {
    let (_tree, repo) = temp_engine_repo("topology-answer");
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
    let id = asked.question.id.to_string();
    let public = rundir::public_dir(&repo, &parked.run_id);
    assert!(
        !public.join("questions").exists(),
        "a schema-4 run writes no question payload file"
    );
    let summary = parked.render();
    assert!(
        !summary.contains("payloads:"),
        "and its summary names no payload directory: {summary}"
    );
    assert!(
        summary.contains("upstroke answer <question id>"),
        "{summary}"
    );

    let rendered = crate::status::render(
        &crate::status::load(&repo, Some(&parked.run_id)).expect("status reads the parked run"),
    );
    assert!(
        rendered.contains(&format!("upstroke answer {id}")),
        "{rendered}"
    );
    let prefix = &id[..id.len() - 6];
    let shown = crate::answer::show(&repo, prefix).expect("show finds it by prefix");
    assert!(shown.contains("widget formats"), "{shown}");

    let recorded = submit_answer(
        &repo,
        &id,
        crate::answer::Reply::Text("the first".to_owned()),
    )
    .expect("the answer is recorded");
    assert_eq!(recorded.run_id, parked.run_id);
    assert_eq!(recorded.question_id, id);
    assert!(!recorded.run_is_live, "nothing drives the parked run");
    let again = submit_answer(&repo, &id, crate::answer::Reply::Text("again".to_owned()))
        .expect_err("a question is answered once");
    assert!(again.to_string().contains("already answered"), "{again}");

    let mut resume = resume_options(&repo, &parked.run_id);
    resume.private_root = None;
    let report = resume_with(&resume, &source).expect("the resume completes the run");
    assert_eq!(report.outcome(), RunOutcome::Complete, "{report:#?}");
    let log = fs::read_to_string(public.join("events.jsonl")).expect("the log");
    assert!(
        log.lines()
            .any(|line| line.contains("\"question_answered\"") && line.contains(&id)),
        "the resume ingested the answer"
    );
    until_released(&repo, &parked.run_id);
    let late = submit_answer(&repo, &id, crate::answer::Reply::Text("late".to_owned()))
        .expect_err("the settled question takes no answer");
    assert!(late.to_string().contains("no longer open"), "{late}");
}

#[test]
fn upstroke_answer_shows_a_plans_control_characters_as_text() {
    for (tag, title, criterion, title_shown, criterion_shown) in [
        (
            "answer-tab",
            "Review\tcolumns",
            "align\tcolumns",
            "Review columns",
            "- align columns",
        ),
        (
            "answer-esc",
            "Review\u{1b}[31mred",
            "align\u{1b}[2Jcleared",
            "Review\\u{1b}[31mred",
            "- align\\u{1b}[2Jcleared",
        ),
    ] {
        let (_tree, repo) = temp_engine_repo(tag);
        seed(
            &repo,
            &format!(
                "## {title}\n<!-- upstroke: id=t1 depends= -->\nMake it.\n\n### Acceptance\n\
                 - {criterion}\n\n## Document the widget\n<!-- upstroke: id=t2 depends=t1 -->\n\
                 Write it up.\n"
            ),
            None,
        );
        let stub = ObservedStub::new(2);
        let source = BorrowedObserved(&stub);
        let parked = run_harness(
            &topology_options(&repo),
            &Harness {
                adapters: &source,
                answers: Some(&interaction::UnattendedAnswers),
                sleeper: None,
            },
        )
        .expect("the run parks");
        assert_eq!(parked.outcome(), RunOutcome::Parked, "{tag}: {parked:#?}");
        until_released(&repo, &parked.run_id);
        let [asked] = parked.questions.as_slice() else {
            panic!("{tag}: one question: {parked:#?}");
        };
        let shown = crate::answer::show(&repo, &asked.question.id.to_string())
            .expect("show finds the parked question");
        assert!(
            !shown.chars().any(|c| c.is_control() && c != '\n'),
            "{tag}: only line feeds reach the terminal raw: {shown:?}"
        );
        assert!(
            shown.contains(&format!("— {title_shown}\n")),
            "{tag}: {shown:?}"
        );
        assert!(
            shown.contains(&format!("\n{criterion_shown}\n")),
            "{tag}: {shown:?}"
        );
        assert!(
            asked.question.context.contains(&format!("— {title}\n")),
            "{tag}: the question keeps its title as written"
        );
        assert!(
            asked.question.context.contains(&format!("- {criterion}\n")),
            "{tag}: the question keeps its criterion as written"
        );
    }
}

#[test]
fn a_schema_4_run_and_its_resume_leave_the_checkout_and_print_no_way_back_from_it() {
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

/// A committed legacy (schema-3) run whose public half holds one open question
/// file, as `answer`'s own suite seeds one: the first line is written by hand, so
/// the fixture pins the wire rather than agreeing with the writer.
fn legacy_question_run(repo: &Path, run_id: &str, question_id: &str) {
    let public = rundir::public_dir(repo, run_id);
    let questions = public.join("questions");
    fs_create_dir_all(&questions).expect("the legacy run's questions directory");
    fs_write(
        public.join("events.jsonl"),
        format!(
            "{{\"ts\":\"2026-08-20T00:00:00Z\",\"event\":\"run_started\",\
             \"data\":{{\"schema\":3,\"run_id\":\"{run_id}\"}}}}\n"
        ),
    )
    .expect("the legacy run's committed first line");
    let record = QuestionRecord::open(Question {
        id: QuestionId::from(question_id),
        kind: QuestionKind::Unblock,
        affected_tasks: vec![TaskId::from("t1")],
        context: format!("the legacy question {question_id}"),
        options: vec!["retry".to_owned(), interaction::GIVE_UP_OPTION.to_owned()],
    });
    write_question_file(&questions, &record).expect("the legacy question file");
}

/// Every answer file under every run directory of `repo`.
fn answer_files(repo: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for run_id in rundir::run_dir_names(repo) {
        let Ok(entries) = fs::read_dir(rundir::public_dir(repo, &run_id).join("answers")) else {
            continue;
        };
        files.extend(entries.flatten().map(|entry| entry.path()));
    }
    files
}

/// `answer` and `show` for one typed id, as the one result both refuse with.
fn answer_and_show(repo: &Path, wanted: &str) -> [Result<String, UpstrokeError>; 2] {
    [
        submit_answer(
            repo,
            wanted,
            crate::answer::Reply::Text("the first".to_owned()),
        )
        .map(|answered| answered.question_id),
        crate::answer::show(repo, wanted),
    ]
}

/// PR12-ANSWER-CROSS-SCHEMA-PREFIX (root, 7021b42d). A prefix two legacy
/// questions share with a parked schema-4 question selects none of them:
/// `answer` and `show` refuse it, naming all three, and write nothing; so does a
/// prefix one legacy question shares with it. Each full id still answers, and a
/// prefix only one question carries is still that question's.
///
/// `L` is not a Crockford base32 digit, so no question id a run mints continues
/// a prefix with it: each legacy id below leaves the schema-4 id exactly where
/// its `LEGACY` begins.
#[test]
fn a_prefix_two_legacy_questions_share_with_a_schema_4_question_selects_none_of_them() {
    let (_tree, repo) = temp_engine_repo("topology-answer-cross-prefix");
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
    let id = asked.question.id.to_string();
    let prefix = &id[..id.len() - 6];
    let first = format!("{prefix}LEGACY-A");
    let second = format!("{prefix}LEGACY-B");
    let near = &id[..id.len() - 2];
    let third = format!("{near}LEGACY-C");
    legacy_question_run(&repo, "00LEGACYA", &first);
    legacy_question_run(&repo, "00LEGACYB", &second);

    for refused in answer_and_show(&repo, prefix) {
        let message = refused
            .expect_err("a prefix three questions share selects none")
            .to_string();
        assert!(message.contains("matches 3 questions"), "{message}");
        for named in [&id, &first, &second] {
            assert!(message.contains(named.as_str()), "{named}: {message}");
        }
    }
    legacy_question_run(&repo, "00LEGACYC", &third);
    for refused in answer_and_show(&repo, near) {
        let message = refused
            .expect_err("a prefix a legacy and a schema-4 question share selects neither")
            .to_string();
        assert!(message.contains("matches 2 questions"), "{message}");
        for named in [&id, &third] {
            assert!(message.contains(named.as_str()), "{named}: {message}");
        }
    }
    for refused in answer_and_show(&repo, &format!("{prefix}LEGACY-")) {
        let message = refused
            .expect_err("two legacy questions, as today")
            .to_string();
        assert!(message.contains("matches 2 questions"), "{message}");
    }
    assert_eq!(
        answer_files(&repo),
        Vec::<PathBuf>::new(),
        "a refused id wrote an answer"
    );

    let shown = crate::answer::show(&repo, &id[..id.len() - 1])
        .expect("a prefix only the schema-4 question carries");
    assert!(shown.contains("widget formats"), "{shown}");
    let shown = crate::answer::show(&repo, &id).expect("the schema-4 question by its full id");
    assert!(shown.contains("widget formats"), "{shown}");
    for legacy in [&first, &second, &third] {
        let shown = crate::answer::show(&repo, legacy).expect("a legacy question by its full id");
        assert!(
            shown.contains(&format!("the legacy question {legacy}")),
            "{shown}"
        );
    }
    let recorded = submit_answer(
        &repo,
        &first,
        crate::answer::Reply::Text("the first".to_owned()),
    )
    .expect("a legacy question answered by its full id");
    assert_eq!(
        (recorded.run_id.as_str(), recorded.question_id.as_str()),
        ("00LEGACYA", first.as_str())
    );
    let recorded = submit_answer(
        &repo,
        &id,
        crate::answer::Reply::Text("the first".to_owned()),
    )
    .expect("the schema-4 question answered by its full id");
    assert_eq!(
        (recorded.run_id.as_str(), recorded.question_id.as_str()),
        (parked.run_id.as_str(), id.as_str())
    );
    let message = crate::answer::show(&repo, prefix)
        .expect_err("an answered question is still a candidate")
        .to_string();
    assert!(message.contains("matches 4 questions"), "{message}");
    for named in [&id, &first, &second, &third] {
        assert!(message.contains(named.as_str()), "{named}: {message}");
    }
}

/// PR12-ANSWER-CROSS-SCHEMA-PREFIX, the inverse: a prefix two parked schema-4
/// questions share selects neither, and once a legacy question shares it too it
/// selects none of the three. Each full id still answers.
#[cfg(unix)]
#[test]
fn a_prefix_one_legacy_question_shares_with_two_schema_4_questions_selects_none_of_them() {
    let (_tree, repo) = temp_engine_repo("topology-answer-cross-inverse");
    seed(
        &repo,
        TWO_INDEPENDENT_TASKS,
        Some("[engine]\nmax_parallel = 2\n"),
    );
    let source = SharedTopologyStubs(std::sync::Arc::new(TopologyStub::new(
        TOPOLOGY_STUB_EDIT,
        2,
    )));
    let parked = run_with(&topology_options(&repo), &source).expect("the run parks");
    assert_eq!(parked.outcome(), RunOutcome::Parked, "{parked:#?}");
    until_released(&repo, &parked.run_id);
    let [one, two] = parked.questions.as_slice() else {
        panic!("both tasks asked: {parked:#?}");
    };
    let (one, two) = (one.question.id.to_string(), two.question.id.to_string());
    let shared: String = one
        .chars()
        .zip(two.chars())
        .take_while(|(left, right)| left == right)
        .map(|(left, _)| left)
        .collect();
    assert!(
        shared.starts_with("q-") && shared.len() < one.len().min(two.len()),
        "the fixture's premise: two ids that share a proper prefix ({one}, {two})"
    );

    for refused in answer_and_show(&repo, &shared) {
        let message = refused
            .expect_err("a prefix two schema-4 questions share selects neither")
            .to_string();
        assert!(message.contains("matches 2 questions"), "{message}");
    }
    let legacy = format!("{shared}LEGACY");
    legacy_question_run(&repo, "00LEGACY", &legacy);
    for refused in answer_and_show(&repo, &shared) {
        let message = refused
            .expect_err("a prefix three questions share selects none")
            .to_string();
        assert!(message.contains("matches 3 questions"), "{message}");
        for named in [&one, &two, &legacy] {
            assert!(message.contains(named.as_str()), "{named}: {message}");
        }
    }
    assert_eq!(
        answer_files(&repo),
        Vec::<PathBuf>::new(),
        "a refused id wrote an answer"
    );
    for full in [&one, &two] {
        let shown = crate::answer::show(&repo, full).expect("a schema-4 question by its full id");
        assert!(shown.contains("widget formats"), "{shown}");
    }
    let shown = crate::answer::show(&repo, &legacy).expect("the legacy question by its full id");
    assert!(
        shown.contains(&format!("the legacy question {legacy}")),
        "{shown}"
    );
}

/// PR12-ANSWER-CROSS-SCHEMA-PREFIX, the unread census: a schema-4 run whose log
/// cannot be observed is carried into the decision rather than dropped from it,
/// so a prefix that only a legacy question carries among the runs that could be
/// read is refused, naming the run that could not, and nothing is written. The
/// legacy question's full id still answers. The log is made unobservable the way
/// a resume's refusal witness makes it unresumable: the frozen plan no longer
/// digests to what the record says.
#[test]
fn a_schema_4_run_that_cannot_be_read_keeps_a_lone_legacy_prefix_from_answering() {
    let (_tree, repo) = temp_engine_repo("topology-answer-cross-unread");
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
    let id = asked.question.id.to_string();
    let legacy = "q-LEGACY-ONLY";
    legacy_question_run(&repo, "00LEGACY", legacy);
    let shown =
        crate::answer::show(&repo, "q-LEGACY").expect("a lone legacy prefix, every run read");
    assert!(
        shown.contains("the legacy question q-LEGACY-ONLY"),
        "{shown}"
    );

    let plan = rundir::public_dir(&repo, &parked.run_id).join("plan.normalized.json");
    let frozen = fs::read(&plan).expect("the frozen plan");
    let mut altered = frozen.clone();
    altered.extend_from_slice(b" ");
    fs_write(&plan, &altered).expect("an altered frozen plan");
    assert!(
        crate::engine::topology::observe::observe(&repo, &parked.run_id).is_err(),
        "the premise: the schema-4 log cannot be observed"
    );
    for refused in answer_and_show(&repo, "q-LEGACY") {
        let message = refused
            .expect_err("a lone legacy prefix beside a run that could not be read")
            .to_string();
        assert!(
            message
                .contains("matches one question (q-LEGACY-ONLY) among the runs that could be read"),
            "{message}"
        );
        assert!(
            message.contains(&format!(
                "the log of run `{}` could not be read",
                parked.run_id
            )),
            "{message}"
        );
    }
    let message = crate::answer::show(&repo, &id)
        .expect_err("a question in a run that could not be read is not found")
        .to_string();
    assert!(message.contains("no question with that id"), "{message}");
    assert!(message.contains(&parked.run_id), "{message}");
    assert_eq!(
        answer_files(&repo),
        Vec::<PathBuf>::new(),
        "a refused id wrote an answer"
    );
    let recorded = submit_answer(
        &repo,
        legacy,
        crate::answer::Reply::Text("the first".to_owned()),
    )
    .expect("the legacy question's full id still answers");
    assert_eq!(recorded.run_id, "00LEGACY");

    fs_write(&plan, &frozen).expect("the frozen plan restored");
    let shown = crate::answer::show(&repo, &id[..id.len() - 6])
        .expect("read again, the schema-4 question answers to its prefix");
    assert!(shown.contains("widget formats"), "{shown}");
}

#[test]
fn a_run_whose_initial_log_read_fails_after_the_census_keeps_a_shared_prefix_from_answering() {
    let (_tree, repo) = temp_engine_repo("topology-answer-unread-initial");
    let mut parked = Vec::new();
    for _ in 0..2 {
        let stub = ObservedStub::new(1);
        let report =
            run_with(&topology_options(&repo), &BorrowedObserved(&stub)).expect("the run parks");
        assert_eq!(report.outcome(), RunOutcome::Parked, "{report:#?}");
        until_released(&repo, &report.run_id);
        let [asked] = report.questions.as_slice() else {
            panic!("one question: {report:#?}");
        };
        let id = asked.question.id.to_string();
        parked.push((report.run_id, id));
    }
    let [(unread_run, unread_id), (survivor_run, survivor_id)] = parked.as_slice() else {
        panic!("two parked runs: {parked:?}");
    };
    let shared: String = unread_id
        .chars()
        .zip(survivor_id.chars())
        .take_while(|(left, right)| left == right)
        .map(|(left, _)| left)
        .collect();
    assert!(
        shared.starts_with("q-") && shared.len() < unread_id.len().min(survivor_id.len()),
        "the fixture's premise: two ids that share a proper prefix ({unread_id}, {survivor_id})"
    );
    let unread_own = &unread_id[..=shared.len()];
    let survivor_own = &survivor_id[..=shared.len()];
    for run in [unread_run, survivor_run] {
        assert_eq!(
            rundir::classify_run_dir(&rundir::public_dir(&repo, run)),
            rundir::RunDirClass::Committed,
            "the premise: the census classifies run {run}'s committed header"
        );
    }
    let log = rundir::public_dir(&repo, unread_run).join(rundir::EVENT_LOG);
    let lone = |only: &str| {
        format!(
            "that prefix matches one question ({only}) among the runs that could be read, and a \
             run that could not may hold another; use the full question id; and the log of run \
             `{unread_run}` could not be read"
        )
    };
    let question = |id: &str| format!("question {id} ");

    let checkout = public_snapshot(&repo);
    let (refused, reads) = with_initial_read_failing(&log, || answer_and_show(&repo, &shared));
    let moved = moved_entries(&checkout, &public_snapshot(&repo));
    assert!(
        moved.is_empty(),
        "a prefix an unread run's question shares wrote in the checkout: {moved:?}"
    );
    assert_eq!(
        reads, 2,
        "answer and show each failed the unread run's initial read"
    );
    for refused in refused {
        let message = refused
            .expect_err("a prefix an unread run may share selects nothing")
            .to_string();
        assert!(message.contains(&lone(survivor_id)), "{message}");
    }
    let (status, reads) = with_initial_read_failing(&log, || {
        crate::status::load(&repo, Some(unread_run.as_str()))
    });
    assert_eq!(reads, 1, "status failed the unread run's initial read");
    assert_the_initial_read_refused(status.err(), &log, "status of the unread run");
    let (shown, _) = with_initial_read_failing(&log, || crate::answer::show(&repo, survivor_id));
    let shown = shown.expect("the survivor's full id answers whatever went unread");
    assert!(shown.contains(&question(survivor_id)), "{shown}");
    let (missing, _) = with_initial_read_failing(&log, || crate::answer::show(&repo, unread_id));
    let message = missing
        .expect_err("the unread run's question is not found while its log cannot be read")
        .to_string();
    assert!(message.contains("no question with that id"), "{message}");
    assert!(
        message.contains(&format!("the log of run `{unread_run}` could not be read")),
        "{message}"
    );

    for refused in answer_and_show(&repo, &shared) {
        let message = refused
            .expect_err("read again, a prefix two questions share selects neither")
            .to_string();
        assert!(
            message.contains("that prefix matches 2 questions"),
            "{message}"
        );
        for id in [unread_id, survivor_id] {
            assert!(message.contains(id.as_str()), "{id}: {message}");
        }
        assert!(!message.contains("could not be read"), "{message}");
    }
    for (own, id) in [(unread_own, unread_id), (survivor_own, survivor_id)] {
        let shown = crate::answer::show(&repo, own)
            .expect("read again, a prefix one question carries is that question's");
        assert!(shown.contains(&question(id)), "{own}: {shown}");
    }
    let moved = moved_entries(&checkout, &public_snapshot(&repo));
    assert!(
        moved.is_empty(),
        "a lookup wrote in the checkout: {moved:?}"
    );

    let legacy = format!("{unread_own}LEGACY");
    legacy_question_run(&repo, "00LEGACY", &legacy);
    let checkout = public_snapshot(&repo);
    let (refused, reads) = with_initial_read_failing(&log, || answer_and_show(&repo, unread_own));
    let moved = moved_entries(&checkout, &public_snapshot(&repo));
    assert!(
        moved.is_empty(),
        "a prefix a legacy question shares with an unread run's question wrote in the \
         checkout: {moved:?}"
    );
    assert_eq!(
        reads, 2,
        "answer and show each failed the unread run's initial read"
    );
    for refused in refused {
        let message = refused
            .expect_err("a lone legacy match beside an unread run selects nothing")
            .to_string();
        assert!(message.contains(&lone(&legacy)), "{message}");
    }
    let (shown, _) = with_initial_read_failing(&log, || crate::answer::show(&repo, &legacy));
    let shown = shown.expect("the legacy question's full id answers whatever went unread");
    assert!(
        shown.contains(&format!("the legacy question {legacy}")),
        "{shown}"
    );
    for refused in answer_and_show(&repo, unread_own) {
        let message = refused
            .expect_err(
                "read again, a prefix a legacy and a schema-4 question share selects neither",
            )
            .to_string();
        assert!(
            message.contains("that prefix matches 2 questions"),
            "{message}"
        );
        for id in [legacy.as_str(), unread_id.as_str()] {
            assert!(message.contains(id), "{id}: {message}");
        }
    }
    let moved = moved_entries(&checkout, &public_snapshot(&repo));
    assert!(
        moved.is_empty(),
        "a lookup wrote in the checkout: {moved:?}"
    );

    let (recorded, _) = with_initial_read_failing(&log, || {
        submit_answer(
            &repo,
            survivor_id,
            crate::answer::Reply::Text("the first".to_owned()),
        )
    });
    let recorded = recorded.expect("the survivor's full id is answered whatever went unread");
    assert_eq!(
        (recorded.run_id.as_str(), recorded.question_id.as_str()),
        (survivor_run.as_str(), survivor_id.as_str())
    );
    let (recorded, _) = with_initial_read_failing(&log, || {
        submit_answer(
            &repo,
            &legacy,
            crate::answer::Reply::Text("the first".to_owned()),
        )
    });
    let recorded =
        recorded.expect("the legacy question's full id is answered whatever went unread");
    assert_eq!(
        (recorded.run_id.as_str(), recorded.question_id.as_str()),
        ("00LEGACY", legacy.as_str())
    );
    let recorded = submit_answer(
        &repo,
        unread_id,
        crate::answer::Reply::Text("the first".to_owned()),
    )
    .expect("read again, the once-unread run's question is answered by its full id");
    assert_eq!(
        (recorded.run_id.as_str(), recorded.question_id.as_str()),
        (unread_run.as_str(), unread_id.as_str())
    );
    let mut written = answer_files(&repo);
    written.sort();
    let mut expected = vec![
        rundir::public_dir(&repo, "00LEGACY")
            .join("answers")
            .join(format!("{legacy}.json")),
        rundir::public_dir(&repo, survivor_run)
            .join("answers")
            .join(format!("{survivor_id}.json")),
        rundir::public_dir(&repo, unread_run)
            .join("answers")
            .join(format!("{unread_id}.json")),
    ];
    expected.sort();
    assert_eq!(
        written, expected,
        "each full id wrote its own question's answer, and nothing else was written"
    );
}

/// PR12-ANSWER-CROSS-SCHEMA-PREFIX, settled questions: a schema-4 question its
/// log has settled stays a candidate for a prefix, as a legacy question's file
/// stays one once answered, so a prefix it shares with a legacy question selects
/// neither; alone, or by its full id, it refuses as no longer open.
#[test]
fn a_settled_schema_4_question_still_counts_against_a_prefix_and_takes_no_answer() {
    let (_tree, repo) = temp_engine_repo("topology-answer-cross-settled");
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
    let id = asked.question.id.to_string();
    submit_answer(
        &repo,
        &id,
        crate::answer::Reply::Text("the first".to_owned()),
    )
    .expect("the answer is recorded");
    let mut resume = resume_options(&repo, &parked.run_id);
    resume.private_root = None;
    let report = resume_with(&resume, &source).expect("the resume completes the run");
    assert_eq!(report.outcome(), RunOutcome::Complete, "{report:#?}");
    until_released(&repo, &parked.run_id);

    let prefix = &id[..id.len() - 6];
    let legacy = format!("{prefix}LEGACY");
    legacy_question_run(&repo, "00LEGACY", &legacy);
    for refused in answer_and_show(&repo, prefix) {
        let message = refused
            .expect_err("a prefix a settled question shares selects neither")
            .to_string();
        assert!(message.contains("matches 2 questions"), "{message}");
        for named in [&id, &legacy] {
            assert!(message.contains(named.as_str()), "{named}: {message}");
        }
    }
    for wanted in [&id[..id.len() - 1], id.as_str()] {
        for refused in answer_and_show(&repo, wanted) {
            let message = refused
                .expect_err("the settled question takes no answer")
                .to_string();
            assert!(message.contains("no longer open"), "{wanted}: {message}");
        }
    }
    assert!(
        !rundir::public_dir(&repo, "00LEGACY")
            .join("answers")
            .exists(),
        "a refused id wrote an answer"
    );
    let shown = crate::answer::show(&repo, &legacy).expect("the legacy question by its full id");
    assert!(
        shown.contains(&format!("the legacy question {legacy}")),
        "{shown}"
    );
}

fn settled_attempts(events: &[serde_json::Value]) -> usize {
    events
        .iter()
        .filter(|event| {
            event["event"] == "attempt_finished"
                || event["event"] == "candidate_prepared"
                || event["event"] == "attempt_interrupted"
        })
        .count()
}

/// The display id finalize's projection gives a task key.
fn display_of(projected: &crate::engine::topology::report::TopologyReport, key: u64) -> String {
    projected
        .tasks
        .iter()
        .find(|task| u64::from(task.key) == key)
        .map(|task| task.display_id.clone())
        .unwrap_or_else(|| panic!("no task k{key} in the projection"))
}

/// S9, a halted run. A task whose gate fails on its one attempt reaches the end of
/// its ladder, and the run asks before failing it: it parks on the task's
/// question (V109 found this, against the first draft's premise of a run that
/// halts at once). The operator gives the task up through the public `answer
/// --decline`, and under the default `on_task_failure = halt` the resume halts.
/// The `RunReport` that `engine::resume_with` returns projects what the fold
/// says: `outcome()` is `Halted`, `halted_at` names the task the log's
/// `run_finished` names, the task behind it is skipped, and nothing claims a
/// budget stop. A fresh observation of the log and finalize's `report.json` say
/// the same. `main.rs` turns this outcome into its exit status; the command-line
/// scenario's case E runs that.
#[cfg(unix)]
#[test]
fn a_halted_schema_4_run_projects_where_it_halted_and_its_outcome() {
    let (_tree, repo) = temp_engine_repo("topology-halted");
    seed(
        &repo,
        ONE_ATTEMPT_PLAN,
        Some(
            format!(
                "{ONE_ATTEMPT_ROUTING}\n[[gates]]\nname = \"refuses-the-edit\"\n\
                 cmd = \"test ! -e agent-output.txt\"\n"
            )
            .as_str(),
        ),
    );
    let source = SharedTopologyStubs(std::sync::Arc::new(TopologyStub::new(
        TOPOLOGY_STUB_EDIT,
        0,
    )));
    let parked = run_with(&topology_options(&repo), &source).expect("the run ends");
    assert_eq!(
        parked.outcome(),
        RunOutcome::Parked,
        "the end of the ladder asks before the task fails: {parked:#?}"
    );
    until_released(&repo, &parked.run_id);
    let [asked] = parked.questions.as_slice() else {
        panic!("one question: {parked:#?}");
    };
    assert_eq!(
        asked.question.affected_tasks,
        vec![TaskId::from("t1")],
        "{asked:#?}"
    );
    submit_answer(
        &repo,
        &asked.question.id.to_string(),
        crate::answer::Reply::Decline,
    )
    .expect("the task is given up");
    let mut resume = resume_options(&repo, &parked.run_id);
    resume.private_root = None;
    let report = resume_with(&resume, &source).expect("the resume ends");
    until_released(&repo, &report.run_id);

    let events = log_events(&repo, &report.run_id);
    let finished = events.last().expect("a log");
    assert_eq!(finished["event"], "run_finished", "{finished}");
    assert_eq!(finished["data"]["outcome"], "halted", "{finished}");
    let halted_key = finished["data"]["halted_at"]
        .as_u64()
        .expect("a halted run names the task it halted at");
    let projected = crate::engine::topology::observe::observe(&repo, &report.run_id)
        .expect("observes")
        .expect("a schema-4 log")
        .report()
        .expect("projects");
    let halted_task = display_of(&projected, halted_key);
    assert_eq!(
        halted_task, "t1",
        "the fixture's premise: the first task halts the run"
    );

    assert_eq!(report.outcome(), RunOutcome::Halted, "{report:#?}");
    assert_eq!(report.halted_at.as_deref(), Some(halted_task.as_str()));
    assert!(report.budget_stop.is_none(), "{report:#?}");
    let status = |id: &str| {
        &report
            .tasks
            .iter()
            .find(|task| task.id == id)
            .unwrap_or_else(|| panic!("task {id} in {report:#?}"))
            .status
    };
    assert!(
        matches!(
            status("t1"),
            TaskRunStatus::Failed {
                kind: FailureKind::GateFailed,
                ..
            }
        ),
        "{report:#?}"
    );
    assert!(
        matches!(status("t2"), TaskRunStatus::Skipped),
        "{report:#?}"
    );
    assert_eq!(
        report
            .tasks
            .iter()
            .map(|task| task.attempts.len())
            .sum::<usize>(),
        settled_attempts(&events),
        "every attempt the log settles is in the report: {report:#?}"
    );

    assert_eq!(projected.outcome, Some(crate::events::RunOutcome::Halted));
    assert_eq!(projected.halted_at.map(u64::from), Some(halted_key));
    assert!(projected.budget_stop.is_none());
    let finalized: serde_json::Value = serde_json::from_str(
        &fs::read_to_string(rundir::public_dir(&repo, &report.run_id).join("report.json"))
            .expect("finalize's report"),
    )
    .expect("json");
    assert_eq!(finalized["outcome"], "halted", "{finalized}");
    assert_eq!(finalized["halted_at"], halted_key, "{finalized}");
}

fn blocked_closure_plan() -> String {
    format!(
        "## Implement the widget\n<!-- upstroke: id=t1 kind=implement depends= -->\n\
         Its workers below the frontier end without an edit: {ESCALATES}.\n\n\
         ## Implement the gadget\n<!-- upstroke: id=t2 kind=implement depends=t1 -->\n\
         Make it on top of the widget.\n\n\
         ## Implement the gizmo\n<!-- upstroke: id=t3 kind=implement depends=t2 -->\n\
         Make it on top of the gadget.\n\n\
         ## Implement the sprocket\n<!-- upstroke: id=t4 kind=implement depends= -->\n\
         Make it on its own.\n"
    )
}

fn dependent_rows(rendered: &str) -> Vec<&str> {
    rendered
        .lines()
        .filter(|line| line.starts_with("  t2:") || line.starts_with("  t3:"))
        .collect()
}

fn declined_failure_run(repo: &Path, stub: &ObservedStub) -> RunReport {
    let answers = ScriptedAnswers::new(vec![Answer::Declined]);
    let report = run_harness(
        &topology_options(repo),
        &Harness {
            adapters: &BorrowedObserved(stub),
            answers: Some(&answers),
            sleeper: None,
        },
    )
    .expect("the run ends");
    until_released(repo, &report.run_id);
    report
}

#[test]
fn a_completed_schema_4_run_reports_its_failed_tasks_dependents_blocked_live_and_replayed() {
    use crate::topology::fold::{FrozenInputs, TaskState as Structural, TopologyFold};

    let (_tree, repo) = temp_engine_repo("topology-blocked-closure");
    seed(
        &repo,
        &blocked_closure_plan(),
        Some(&format!(
            "[engine]\non_task_failure = \"continue\"\n\n{ONE_ATTEMPT_ROUTING}"
        )),
    );
    let stub = ObservedStub::new(0);
    let report = declined_failure_run(&repo, &stub);
    assert_eq!(report.outcome(), RunOutcome::Complete, "{report:#?}");
    assert!(
        matches!(task(&report, "t1").status, TaskRunStatus::Failed { .. }),
        "the premise: t1 failed: {report:#?}"
    );
    assert!(
        committed(&report, "t4"),
        "the premise: the independent task merged: {report:#?}"
    );
    let rendered = report.render();
    assert_eq!(
        dependent_rows(&rendered),
        ["  t2: blocked by `t1`", "  t3: blocked by `t2`"],
        "the failed t1's direct and transitive dependents, as the completed run's final summary \
         prints them:\n{rendered}"
    );
    for (id, by) in [("t2", "t1"), ("t3", "t2")] {
        assert!(
            matches!(&task(&report, id).status, TaskRunStatus::Blocked { by: blocker } if blocker == by),
            "{id} is blocked by {by}: {report:#?}"
        );
    }
    assert!(
        rendered.contains(&format!(
            "run complete: 1 task(s) committed on {}",
            report.branch
        )),
        "{rendered}"
    );

    let log = fs::read(rundir::public_dir(&repo, &report.run_id).join(rundir::EVENT_LOG))
        .expect("the run's log");
    let events = TopologyFold::parse_log(&log).expect("the committed log parses");
    let frozen = fs::read(paths_of(&repo, &report.run_id).plan_json()).expect("the frozen plan");
    let inputs = || FrozenInputs {
        plan: serde_json::from_slice(&frozen).expect("the frozen plan parses"),
        normalized_plan_digest: crate::events::normalized_plan_digest(&frozen),
    };
    let replay = |end: usize| {
        TopologyFold::replay(inputs(), events.get(..end).unwrap_or_default()).unwrap_or_else(
            |error| panic!("the log's first {end} event(s) replay through the fold: {error}"),
        )
    };
    let replayed = replay(events.len());
    assert_eq!(
        replayed.finished(),
        Some(&crate::events::RunOutcome::Complete)
    );
    let key = |id: &str| {
        replayed
            .registry()
            .and_then(|registry| registry.key_of(id))
            .unwrap_or_else(|| panic!("task {id} in the registry"))
    };
    assert_eq!(
        ["t1", "t2", "t3", "t4"].map(|id| replayed.task_state(key(id))),
        [
            Some(Structural::Failed),
            Some(Structural::Pending),
            Some(Structural::Pending),
            Some(Structural::Merged),
        ],
        "the durable states the projection reads: t2 and t3 stay Pending"
    );
    let projected = RunReport::from_topology(&replayed, &events, Vec::new()).render();
    assert_eq!(
        dependent_rows(&projected),
        dependent_rows(&rendered),
        "the replayed log's projection:\n{projected}"
    );
    let finalized: serde_json::Value = serde_json::from_str(
        &fs::read_to_string(rundir::public_dir(&repo, &report.run_id).join("report.json"))
            .expect("finalize's report"),
    )
    .expect("json");
    for id in ["t2", "t3"] {
        let state = finalized["tasks"]
            .as_array()
            .and_then(|tasks| tasks.iter().find(|task| task["display_id"] == id))
            .map(|task| task["state"].clone());
        assert_eq!(
            state,
            Some(serde_json::Value::from("pending")),
            "the run's own report keeps {id}'s durable state: {finalized}"
        );
    }

    let fails_t1 = (1..=events.len())
        .find(|&end| replay(end).task_state(key("t1")) == Some(Structural::Failed))
        .expect("an event of the log fails t1");
    let before = RunReport::from_topology(
        &replay(fails_t1 - 1),
        events.get(..fails_t1 - 1).unwrap_or_default(),
        Vec::new(),
    )
    .render();
    assert_eq!(
        dependent_rows(&before),
        ["  t2: queued", "  t3: queued"],
        "before the event that fails t1, its dependents wait on a task that has not failed:\n{before}"
    );
    let at = RunReport::from_topology(
        &replay(fails_t1),
        events.get(..fails_t1).unwrap_or_default(),
        Vec::new(),
    )
    .render();
    assert_eq!(
        dependent_rows(&at),
        ["  t2: blocked by `t1`", "  t3: blocked by `t2`"],
        "the event that fails t1 is the one that blocks its dependents:\n{at}"
    );
}

#[test]
fn a_schema_4_report_keeps_queued_behind_a_parked_task_and_skipped_behind_a_halting_failure() {
    let (_parked_tree, parked_repo) = temp_engine_repo("topology-queued-parked");
    let asking = ObservedStub::new(1);
    let parked = run_with(&topology_options(&parked_repo), &BorrowedObserved(&asking))
        .expect("the run parks");
    until_released(&parked_repo, &parked.run_id);
    assert_eq!(parked.outcome(), RunOutcome::Parked, "{parked:#?}");
    assert!(
        matches!(task(&parked, "t1").status, TaskRunStatus::Parked { .. }),
        "the premise: t1 is parked on its question: {parked:#?}"
    );
    let rendered = parked.render();
    assert_eq!(
        dependent_rows(&rendered),
        ["  t2: queued"],
        "t2 waits on a question, not behind a failure:\n{rendered}"
    );

    let (_halted_tree, halted_repo) = temp_engine_repo("topology-skipped-halted");
    seed(
        &halted_repo,
        &blocked_closure_plan(),
        Some(ONE_ATTEMPT_ROUTING),
    );
    let stub = ObservedStub::new(0);
    let halted = declined_failure_run(&halted_repo, &stub);
    assert_eq!(halted.outcome(), RunOutcome::Halted, "{halted:#?}");
    assert_eq!(halted.halted_at.as_deref(), Some("t1"), "{halted:#?}");
    let rendered = halted.render();
    assert_eq!(
        dependent_rows(&rendered),
        ["  t2: skipped (run halted)", "  t3: skipped (run halted)"],
        "a halted run skips the failed task's dependents, as it always has:\n{rendered}"
    );
}

/// S9, a budget stop. A run budget the first task's spend crosses stops the run
/// before the next attempt. The `RunReport` projects the stop the log records:
/// `outcome()` is `BudgetExceeded`, and `budget_stop` carries the log's
/// `budget_exceeded` budget, limit and spend, and the task it stopped at, by its
/// display id. Nothing claims a halt, and a fresh observation of the log and
/// finalize's `report.json` say the same. `main.rs`'s exit status 3 is the
/// command-line scenario's case F.
#[test]
fn a_schema_4_run_stopped_at_its_budget_projects_the_stop_and_its_outcome() {
    let (_tree, repo) = temp_engine_repo("topology-budget");
    seed(&repo, ONE_ATTEMPT_PLAN, Some(ONE_ATTEMPT_ROUTING));
    let source = SharedTopologyStubs(std::sync::Arc::new(TopologyStub::new(
        TOPOLOGY_STUB_EDIT,
        0,
    )));
    let mut opts = topology_options(&repo);
    opts.budget_usd = Some(0.015);
    let report = run_with(&opts, &source).expect("the run ends");
    until_released(&repo, &report.run_id);

    let events = log_events(&repo, &report.run_id);
    let finished = events.last().expect("a log");
    assert_eq!(finished["event"], "run_finished", "{finished}");
    assert_eq!(finished["data"]["outcome"], "budget_exceeded", "{finished}");
    let stops: Vec<&serde_json::Value> = events
        .iter()
        .filter(|event| event["event"] == "budget_exceeded")
        .collect();
    let [exceeded] = stops.as_slice() else {
        panic!("one budget_exceeded event: {events:#?}");
    };
    let data = &exceeded["data"];
    assert_eq!(data["budget"], "run", "{data}");
    let projected = crate::engine::topology::observe::observe(&repo, &report.run_id)
        .expect("observes")
        .expect("a schema-4 log")
        .report()
        .expect("projects");
    let stopped_at = data["key"]
        .as_u64()
        .map(|key| display_of(&projected, key))
        .unwrap_or_default();

    assert_eq!(report.outcome(), RunOutcome::BudgetExceeded, "{report:#?}");
    assert_eq!(
        report.budget_stop,
        Some(crate::events::BudgetExceeded {
            budget: crate::events::BudgetKind::Run,
            limit_usd: data["limit_usd"].as_f64().expect("a limit"),
            spent_usd: data["spent_usd"].as_f64().expect("a spend"),
            task: stopped_at,
        }),
        "{data}"
    );
    assert!(
        (data["limit_usd"].as_f64().expect("a limit") - 0.015).abs() < 1e-9,
        "the limit is the one the run was given: {data}"
    );
    assert!(
        data["spent_usd"].as_f64().expect("a spend") > 0.0,
        "the fixture's premise: the first task spent before the stop: {data}"
    );
    assert!(report.halted_at.is_none(), "{report:#?}");
    assert_eq!(
        report
            .tasks
            .iter()
            .map(|task| task.attempts.len())
            .sum::<usize>(),
        settled_attempts(&events),
        "every attempt the log settles is in the report, successful ones included: \
         {report:#?}"
    );
    assert!(
        (report.total_cost_usd - data["spent_usd"].as_f64().expect("a spend")).abs() < 1e-9,
        "the report's total is the spend the stop records: {} against {data}",
        report.total_cost_usd
    );
    for task in report
        .tasks
        .iter()
        .filter(|task| matches!(task.status, TaskRunStatus::Committed { .. }))
    {
        assert!(
            !task.model.is_empty() && task.cost_usd.is_some(),
            "a committed task carries its successful attempt: {task:#?}"
        );
    }
    assert_eq!(
        projected.outcome,
        Some(crate::events::RunOutcome::BudgetExceeded)
    );
    assert_eq!(
        projected.budget_stop.map(|stop| stop.budget),
        Some(crate::events::BudgetKind::Run)
    );
    assert!(projected.halted_at.is_none());
    let finalized: serde_json::Value = serde_json::from_str(
        &fs::read_to_string(rundir::public_dir(&repo, &report.run_id).join("report.json"))
            .expect("finalize's report"),
    )
    .expect("json");
    assert_eq!(finalized["outcome"], "budget_exceeded", "{finalized}");
    assert_eq!(finalized["budget_stop"]["budget"], "run", "{finalized}");
}

/// S9, a task-budget stop. `[budgets] task_usd` refuses a task's retry once the
/// task's own spend reaches it, and the log's `budget_exceeded` names that
/// task's key. The `RunReport` projects the stop to the task's display id. The
/// run-wide stop above, refused at integration, names no task and projects to
/// an empty one; both semantics stand side by side.
///
/// The gate fails the first candidate that carries the stub's output, once,
/// so the task's first attempt is spent and its retry is what the task budget
/// refuses.
#[cfg(unix)]
#[test]
fn a_task_budget_stop_projects_the_task_it_names() {
    let (tree, repo) = temp_engine_repo("topology-task-budget");
    let failed_once = tree.path().join("gate-failed-once");
    seed(
        &repo,
        "## Implement the widget\n<!-- upstroke: id=t1 kind=implement depends= -->\nMake it.\n",
        Some(
            format!(
                "[routing]\nimplement = {{ chain = [\"small\"], attempts_per = 2 }}\n\n\
                 [budgets]\ntask_usd = 0.01\n\n\
                 [[gates]]\nname = \"fails-once\"\n\
                 cmd = \"if [ -e agent-output.txt ] && [ ! -e '{}' ]; then : > '{}'; exit 1; fi\"\n",
                failed_once.display(),
                failed_once.display()
            )
            .as_str(),
        ),
    );
    let source = SharedTopologyStubs(std::sync::Arc::new(TopologyStub::new(
        TOPOLOGY_STUB_EDIT,
        0,
    )));
    let report = run_with(&topology_options(&repo), &source).expect("the run ends");
    until_released(&repo, &report.run_id);
    assert!(
        failed_once.exists(),
        "the fixture's premise: the gate failed the first attempt"
    );

    let events = log_events(&repo, &report.run_id);
    let stops: Vec<&serde_json::Value> = events
        .iter()
        .filter(|event| event["event"] == "budget_exceeded")
        .collect();
    let [exceeded] = stops.as_slice() else {
        panic!("one budget_exceeded event: {events:#?}");
    };
    let data = &exceeded["data"];
    assert_eq!(data["budget"], "task", "{data}");
    let key = data["key"]
        .as_u64()
        .expect("a task-budget stop names the task it refused");
    let projected = crate::engine::topology::observe::observe(&repo, &report.run_id)
        .expect("observes")
        .expect("a schema-4 log")
        .report()
        .expect("projects");
    let task = display_of(&projected, key);
    assert_eq!(
        task, "t1",
        "the fixture's premise: the one task's retry was refused"
    );

    assert_eq!(report.outcome(), RunOutcome::BudgetExceeded, "{report:#?}");
    assert_eq!(
        report.budget_stop,
        Some(crate::events::BudgetExceeded {
            budget: crate::events::BudgetKind::Task,
            limit_usd: data["limit_usd"].as_f64().expect("a limit"),
            spent_usd: data["spent_usd"].as_f64().expect("a spend"),
            task: task.clone(),
        }),
        "{data}"
    );
    assert!(
        report.render_ledger().contains(&format!("before `{task}`")),
        "the ledger names the task the stop was for: {}",
        report.render_ledger()
    );
    assert_eq!(
        projected.budget_stop.map(|stop| stop.budget),
        Some(crate::events::BudgetKind::Task)
    );
    assert_eq!(
        report
            .tasks
            .iter()
            .map(|task| task.attempts.len())
            .sum::<usize>(),
        settled_attempts(&events),
        "every attempt the log settles is in the report: {report:#?}"
    );

    let rendered = report.render();
    assert!(
        rendered.contains(&format!(
            "continue with:\n    upstroke resume {}\n",
            report.run_id
        )),
        "the report continues a task stop with a plain resume:\n{rendered}"
    );
    assert!(
        !rendered.contains("--budget"),
        "the report names no run ceiling flag for a task stop:\n{rendered}"
    );

    let edits = tree.path().join("amend edits");
    fs_create_dir(&edits).expect("the edit file's directory");
    let edit = edits.join("revised widget.md");
    fs_write(
        &edit,
        "## Revised widget\n<!-- upstroke: id=t1 -->\nRevised text.\n",
    )
    .expect("the edit file");

    until_released(&repo, &report.run_id);
    let mut raised = resume_options(&repo, &report.run_id);
    raised.private_root = None;
    raised.budget_usd = Some(1.0);
    let again = resume_with(&raised, &source).expect("the resume under a raised run ceiling ends");
    assert_eq!(
        again
            .budget_stop
            .as_ref()
            .map(|stop| (stop.budget, stop.limit_usd)),
        Some((crate::events::BudgetKind::Task, 0.01)),
        "a raised run ceiling does not lift the task ceiling: {again:#?}"
    );

    until_released(&repo, &report.run_id);
    let config = repo.join("upstroke.toml");
    let configured = fs::read_to_string(&config).expect("the repository's config");
    let raised_task = configured.replace("task_usd = 0.01", "task_usd = 0.015");
    assert_ne!(
        raised_task, configured,
        "the config sets the task ceiling: {configured}"
    );
    fs_write(&config, raised_task).expect("the raised task ceiling");

    let dry = crate::amend::dry_run(&repo, &report.run_id, &edit)
        .expect("the dry run answers")
        .render();
    let command = dry
        .lines()
        .find_map(|line| line.split_once("before it dispatches anything: "))
        .map(|(_, command)| command)
        .unwrap_or_else(|| panic!("the dry run prints a command to continue with:\n{dry}"));

    let words: Vec<&str> = command.split_whitespace().collect();
    let [program, verb, named, rest @ ..] = words.as_slice() else {
        panic!("the printed command names a program, a verb and a run: {command}");
    };
    assert_eq!(
        [*program, *verb, *named],
        ["upstroke", "resume", report.run_id.as_str()],
        "the printed command resumes this run: {command}"
    );
    let mut follow = resume_options(&repo, &report.run_id);
    follow.private_root = None;
    let mut amended = false;
    for pair in rest.chunks(2) {
        match pair {
            ["--budget", "<usd>"] => follow.budget_usd = Some(0.015),
            ["--amend", "<file>"] => {
                let offer = crate::amend::offer(&follow.repo_root, &follow.run_id, &edit)
                    .expect("the offer composes");
                let applied = offer.apply_to(
                    "The widget's task is revised after its task ceiling stopped the run."
                        .to_owned(),
                    &mut follow,
                );
                assert!(
                    matches!(applied, Ok(true)),
                    "the offer applies: {applied:?}"
                );
                amended = true;
            }
            other => panic!("a word this test does not follow: {other:?} in {command}"),
        }
    }
    assert!(amended, "the printed command names --amend: {command}");

    let followed = resume_with(&follow, &source).expect("the followed command's resume ends");
    until_released(&repo, &report.run_id);
    assert_eq!(
        followed.outcome(),
        RunOutcome::Complete,
        "the run completes when the printed command is followed: {command}, stop={:?}",
        followed.budget_stop
    );
    let amendments = log_events(&repo, &report.run_id)
        .iter()
        .filter(|event| event["event"] == "plan_amended")
        .count();
    assert_eq!(
        amendments, 1,
        "the followed command appended one `plan_amended`"
    );
}

/// The `[[gates]]` table of a gate that fails once: while the task's output
/// exists and `marker` does not, it creates `marker` and fails. The command
/// names `marker` inside single quotes, each single quote in it written as
/// `'\''`, and `toml::Value::String` renders the command into the TOML, so a
/// quote in a scratch directory's path breaks neither the shell nor the TOML.
#[cfg(unix)]
fn fails_once_gate(marker: &Path) -> String {
    let Some(path) = marker.to_str() else {
        panic!("the gate's marker path is not UTF-8: {}", marker.display());
    };
    let quoted = path.replace('\'', r"'\''");
    let cmd = toml::Value::String(format!(
        "if [ -e agent-output.txt ] && [ ! -e '{quoted}' ]; then : > '{quoted}'; exit 1; fi"
    ));
    format!("[[gates]]\nname = \"fails-once\"\ncmd = {cmd}\n")
}

/// A resume takes its run ceiling from its own `--budget`, or else from
/// `[budgets] run_usd`, and the log does not record a ceiling a command line
/// gave. So on a run stopped at its task ceiling, the plain command drops a run
/// ceiling an earlier command line gave (A raised the config's 0.005 to 1.0, B
/// lowered its 1.0 to 0.015). The operator raises `[budgets] task_usd`, the key
/// the report names, and follows the command the dry run prints: giving
/// `--budget` again, as the note says, keeps the ceiling; the command alone
/// does not.
#[cfg(unix)]
#[test]
fn a_task_ceiling_stop_notes_how_to_keep_an_earlier_command_lines_run_ceiling() {
    let note = "note: a run ceiling given on an earlier command line \
                and a config given to an earlier resume are not kept by this resume; \
                to keep them, give them again on this command";
    let scenario = |name: &str, whole: bool| {
        let raised = name.starts_with('A');
        let (configured, given) = if raised { (0.005, 1.0) } else { (1.0, 0.015) };
        let (tree, repo) = temp_engine_repo("topology-run-override");
        let failed_once = tree.path().join("gate-failed-once");
        let gate = fails_once_gate(&failed_once);
        let config = |run_usd: f64, task_usd: f64| {
            format!(
                "[routing]\nimplement = {{ chain = [\"small\"], attempts_per = 2 }}\n\n\
                 [budgets]\nrun_usd = {run_usd:?}\ntask_usd = {task_usd:?}\n\n{gate}"
            )
        };
        seed(
            &repo,
            "## Implement the widget\n<!-- upstroke: id=t1 kind=implement depends= -->\n\
             Make it.\n\n## Implement the gadget\n\
             <!-- upstroke: id=t2 kind=implement depends=t1 -->\nMake it fit.\n",
            Some(config(configured, 0.01).as_str()),
        );
        let stub = std::sync::Arc::new(TopologyStub::new(TOPOLOGY_STUB_EDIT, 0));
        let source = SharedTopologyStubs(stub);
        let mut start = topology_options(&repo);
        start.budget_usd = (!raised).then_some(given);
        let mut stopped = run_with(&start, &source).expect("the run ends");
        let id = stopped.run_id.clone();
        until_released(&repo, &id);
        if raised {
            let rendered = stopped.render();
            assert_eq!(
                stopped.budget_stop.as_ref().map(|stop| stop.budget),
                Some(crate::events::BudgetKind::Run),
                "{name}: the config's run ceiling stops the run first:\n{rendered}"
            );
            let run_note = RunReport::budget_stop_resume_note(Some(crate::events::BudgetKind::Run))
                .expect("a run-ceiling stop is given the config reminder note");
            let budgeted =
                format!("continue with:\n    upstroke resume {id} --budget <usd>\n{run_note}\n");
            assert!(
                rendered.contains(&budgeted),
                "{name}: a run-ceiling stop names --budget and the config reminder note:\n{rendered}"
            );
            let mut raise = resume_options(&repo, &id);
            raise.private_root = None;
            raise.budget_usd = Some(given);
            stopped = resume_with(&raise, &source).expect("the resume ends");
            until_released(&repo, &id);
        }
        let rendered = stopped.render();
        assert_eq!(
            stopped.budget_stop.as_ref().map(|stop| stop.budget),
            Some(crate::events::BudgetKind::Task),
            "{name}: the run stops at the task ceiling:\n{rendered}"
        );
        let stop_line = rendered
            .lines()
            .find(|line| line.starts_with("run stopped at its budget:"))
            .unwrap_or_else(|| panic!("{name}: the report has no stop line:\n{rendered}"));
        assert!(
            stop_line.contains("[budgets] task_usd"),
            "{name}: the stop line names the task ceiling: {stop_line}"
        );
        let continued = format!("continue with:\n    upstroke resume {id}\n{note}\n");
        assert!(
            rendered.contains(&continued),
            "{name}: the plain command, then the note:\n{rendered}"
        );
        let advice = rendered
            .lines()
            .skip_while(|line| !line.ends_with("continue with:"))
            .take(3);
        for line in advice {
            assert!(
                !line.contains("--budget"),
                "{name}: no --budget in the report's advice: {line}"
            );
        }
        let edits = tree.path().join("amend edits");
        fs_create_dir(&edits).expect("the edit file's directory");
        let edit = edits.join("revised widget.md");
        let text = "## Revised widget\n<!-- upstroke: id=t1 -->\nRevised text.\n";
        fs_write(&edit, text).expect("the edit file");
        let dry = crate::amend::dry_run(&repo, &id, &edit)
            .expect("the dry run answers")
            .render();
        let mut lines = dry.lines();
        let checked = lines
            .find(|line| line.starts_with("not checked:"))
            .unwrap_or_else(|| panic!("{name}: the dry run is not checked:\n{dry}"));
        let noted = lines
            .next()
            .unwrap_or_else(|| panic!("{name}: no line follows `not checked:`:\n{dry}"));
        assert_eq!(
            noted, note,
            "{name}: the note follows the `not checked:` line:\n{dry}"
        );
        for line in [checked, noted] {
            assert!(
                !line.contains("--budget"),
                "{name}: no --budget in the dry run's advice: {line}"
            );
        }
        fs_write(repo.join("upstroke.toml"), config(configured, 1.0))
            .expect("the raised task ceiling");
        let command = checked
            .split_once("before it dispatches anything: ")
            .map(|(_, command)| command)
            .unwrap_or_else(|| panic!("{name}: the dry run prints no command:\n{dry}"));
        let words: Vec<&str> = command.split_whitespace().collect();
        let [program, verb, named, rest @ ..] = words.as_slice() else {
            panic!("{name}: the printed command names a program, a verb and a run: {command}");
        };
        assert_eq!(
            [*program, *verb, *named],
            ["upstroke", "resume", id.as_str()],
            "{name}: the printed command resumes this run: {command}"
        );
        let mut follow = resume_options(&repo, &id);
        follow.private_root = None;
        let mut amended = false;
        for pair in rest.chunks(2) {
            match pair {
                ["--amend", "<file>"] => {
                    let offer = crate::amend::offer(&follow.repo_root, &follow.run_id, &edit)
                        .expect("the offer composes");
                    let applied = offer.apply_to(
                        "The widget's task is revised after its task ceiling stopped the run."
                            .to_owned(),
                        &mut follow,
                    );
                    assert!(
                        matches!(applied, Ok(true)),
                        "{name}: the offer applies: {applied:?}"
                    );
                    amended = true;
                }
                other => panic!("{name}: a word not followed: {other:?} in {command}"),
            }
        }
        assert!(amended, "{name}: the command names --amend: {command}");
        if whole {
            follow.budget_usd = Some(given);
        }
        let followed = resume_with(&follow, &source).expect("the followed resume ends");
        until_released(&repo, &id);
        let ended = followed.budget_stop.as_ref();
        let ended = ended.map(|stop| (stop.budget, stop.limit_usd));
        (followed.outcome(), ended, committed(&followed, "t2"))
    };
    let run_stop = |limit_usd: f64| Some((crate::events::BudgetKind::Run, limit_usd));
    assert_eq!(
        scenario("A, advice followed whole", true),
        (RunOutcome::Complete, None, true),
        "A, advice followed whole: the run completes and t2 is committed"
    );
    assert_eq!(
        scenario("B, advice followed whole", true),
        (RunOutcome::BudgetExceeded, run_stop(0.015), false),
        "B, advice followed whole: the 0.015 run ceiling stops the run and t2 is not committed"
    );
    assert_eq!(
        scenario("A, the printed command alone", false),
        (RunOutcome::BudgetExceeded, run_stop(0.005), false),
        "A, the printed command alone: the config's 0.005 run ceiling stops the run again"
    );
    assert_eq!(
        scenario("B, the printed command alone", false),
        (RunOutcome::Complete, None, true),
        "B, the printed command alone: the run completes, past the 0.015 the operator chose"
    );
}

/// A schema-4 run records the config it was started with, and a plain resume
/// reads that one; a config given to an earlier resume with `--config` is not
/// recorded, so the plain command a task-ceiling stop is given drops it. In
/// case 1 that config raised the run ceiling; in case 2 it was given with
/// `--budget`. The operator raises `[budgets] task_usd` in that config alone:
/// giving the earlier flags again, as the note says, keeps them; the command
/// alone does not.
#[cfg(unix)]
#[test]
fn a_config_given_to_an_earlier_resume_is_kept_by_giving_it_again() {
    let note = "note: a run ceiling given on an earlier command line \
                and a config given to an earlier resume are not kept by this resume; \
                to keep them, give them again on this command";
    let case = |name: &str, ceilings: Option<(f64, f64)>, followed: bool| {
        let (tree, repo) = temp_engine_repo("topology-resume-config");
        let gate = fails_once_gate(&tree.path().join("gate-failed-once"));
        let config = |run_usd: f64, task_usd: f64| {
            format!(
                "[routing]\nimplement = {{ chain = [\"small\"], attempts_per = 2 }}\n\n\
                 [budgets]\nrun_usd = {run_usd:?}\ntask_usd = {task_usd:?}\n\n{gate}"
            )
        };
        let (run_usd, task_usd) = if ceilings.is_some() {
            (1.0, 1.0)
        } else {
            (0.005, 0.01)
        };
        seed(
            &repo,
            "## Implement the widget\n<!-- upstroke: id=t1 kind=implement depends= -->\n\
             Make it.\n\n## Implement the gadget\n\
             <!-- upstroke: id=t2 kind=implement depends=t1 -->\nMake it fit.\n",
            Some(config(run_usd, task_usd).as_str()),
        );
        let stub = std::sync::Arc::new(TopologyStub::new(TOPOLOGY_STUB_EDIT, 0));
        let source = SharedTopologyStubs(stub);
        let mut start = topology_options(&repo);
        start.budget_usd = ceilings.map(|(run, _)| run);
        let first = run_with(&start, &source).expect("the run ends");
        let id = first.run_id.clone();
        until_released(&repo, &id);
        assert_eq!(
            first.budget_stop.as_ref().map(|stop| stop.budget),
            Some(crate::events::BudgetKind::Run),
            "{name}: the run ceiling stops the run first:\n{}",
            first.render()
        );
        let second = tree.path().join("resume.toml");
        fs_write(&second, config(1.0, 0.01)).expect("the second config");
        let resumed = ceilings.map(|(_, resume)| resume);
        let mut earlier = resume_options(&repo, &id);
        earlier.private_root = None;
        earlier.config_path = Some(second.clone());
        earlier.budget_usd = resumed;
        let stopped = resume_with(&earlier, &source).expect("the earlier resume ends");
        until_released(&repo, &id);
        let rendered = stopped.render();
        assert_eq!(
            stopped.budget_stop.as_ref().map(|stop| stop.budget),
            Some(crate::events::BudgetKind::Task),
            "{name}: the earlier resume stops at the task ceiling:\n{rendered}"
        );
        let stop_line = rendered
            .lines()
            .find(|line| line.starts_with("run stopped at its budget:"))
            .unwrap_or_else(|| panic!("{name}: the report has no stop line:\n{rendered}"));
        assert!(
            stop_line.contains("[budgets] task_usd"),
            "{name}: the stop line names the task ceiling: {stop_line}"
        );
        let continued = format!("continue with:\n    upstroke resume {id}\n{note}\n");
        assert!(
            rendered.contains(&continued),
            "{name}: the plain command, then the note:\n{rendered}"
        );
        fs_write(&second, config(1.0, 1.0)).expect("the raised task ceiling");
        let command = rendered
            .lines()
            .skip_while(|line| !line.ends_with("continue with:"))
            .nth(1)
            .unwrap_or_else(|| panic!("{name}: no line follows `continue with:`"));
        let words: Vec<&str> = command.split_whitespace().collect();
        assert_eq!(
            words,
            ["upstroke", "resume", id.as_str()],
            "{name}: the printed command is this run's plain resume: {command}"
        );
        let mut follow = resume_options(&repo, &id);
        follow.private_root = None;
        if followed {
            follow.config_path = Some(second);
            follow.budget_usd = resumed;
        }
        let ended = resume_with(&follow, &source).expect("the last resume ends");
        until_released(&repo, &id);
        let stop = ended.budget_stop.as_ref();
        let stop = stop.map(|stop| (stop.budget, stop.limit_usd));
        (ended.outcome(), stop, committed(&ended, "t2"))
    };
    let run_stop = |limit_usd: f64| Some((crate::events::BudgetKind::Run, limit_usd));
    let ceilings = Some((0.005, 0.015));
    assert_eq!(
        case("case 1, followed", None, true),
        (RunOutcome::Complete, None, true),
        "case 1, followed: --config again; the run completes and t2 is committed"
    );
    assert_eq!(
        case("case 2, followed", ceilings, true),
        (RunOutcome::BudgetExceeded, run_stop(0.015), false),
        "case 2, followed: --config and --budget again; a run stop at 0.015, t2 not committed"
    );
    assert_eq!(
        case("case 1, alone", None, false),
        (RunOutcome::BudgetExceeded, run_stop(0.005), false),
        "case 1, alone: the recorded config's 0.005 run ceiling stops the run, t2 not committed"
    );
    assert_eq!(
        case("case 2, alone", ceilings, false),
        (RunOutcome::Complete, None, true),
        "case 2, alone: the run completes past the 0.015 the operator chose, t2 committed"
    );
}
