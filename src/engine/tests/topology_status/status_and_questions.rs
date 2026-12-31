#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::super::*;

// ---------------------------------------------------------------------------
// PR12 S10: the read commands over a schema-4 log (D1, D3, D10)
// ---------------------------------------------------------------------------

/// P12-W12. `status` on a schema-4 run reads the committed prefix only: its
/// projection equals the barrier's replay and the run's own `report.json`; with
/// a writer holding the run and a torn tail at the end of the log, it reports
/// both, names the runner identity, and leaves the log's bytes and mtime as it
/// found them; `--follow` prints the run's events and stops once it finished.
pub(super) fn a_schema_4_status_reads_the_committed_prefix_and_leaves_the_log_as_it_found_it() {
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

pub(super) fn a_schema_4_follow_prints_one_line_per_event_and_no_raw_control_whatever_the_plan_or_the_record_holds()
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
pub(super) fn a_schema_4_status_prints_the_ledger_run_reports_for_a_completed_and_an_interrupted_run()
 {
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
pub(super) fn a_schema_4_status_prints_the_integration_review_spend_run_reports_and_its_floor_once_cut_off()
 {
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

/// A run at width 2 whose budget the first finished task crosses while the second is at work. The
/// summary the run prints, the status of the finished run and the status of a log cut just after
/// the stop each hold the warning once.
#[cfg(unix)]
pub(super) fn a_wide_run_stopped_at_its_budget_warns_once_that_started_work_can_add_to_its_total() {
    const WARNING: &str = "warning: the budget stop did not cut off work already started: with \
                           `max_parallel` above one, that work, its later review passes and \
                           re-asks included, can take this run's total above what had been spent \
                           at the stop, by an amount not known then";
    let assert_warned_once = |text: &str, case: &str| {
        let lines = text.lines().filter(|line| *line == WARNING).count();
        assert_eq!(lines, 1, "{case}:\n{text}");
    };

    let (_tree, repo) = temp_engine_repo("topology-status-wide-budget");
    seed(
        &repo,
        TWO_INDEPENDENT_TASKS,
        Some("[engine]\nmax_parallel = 2\n"),
    );
    let mut opts = topology_options(&repo);
    opts.budget_usd = Some(0.015);
    let source = SharedTopologyStubs(std::sync::Arc::new(TopologyStub::new(
        "printf 'edited by the topology stub\\n' > \"out.$$.txt\"",
        0,
    )));
    let report = run_with(&opts, &source).expect("the run ends");
    assert_eq!(report.outcome(), RunOutcome::BudgetExceeded, "{report:#?}");
    until_released(&repo, &report.run_id);
    let stop = report
        .budget_stop
        .as_ref()
        .expect("the report holds its budget stop");
    assert!(
        report.total_cost_usd > stop.spent_usd,
        "the premise: the second task was at work at the stop and added to the total: {report:#?}"
    );

    assert_warned_once(&report.render(), "the run's summary");
    assert_warned_once(
        &upstroke_status(&repo, &report.run_id),
        "the status of the finished run",
    );

    cut_log_after(&repo, &report.run_id, "budget_exceeded", |_| true);
    let status = upstroke_status(&repo, &report.run_id);
    assert!(status.contains("state: interrupted"), "{status}");
    assert_warned_once(&status, "the status of a run cut off after its stop");
}

/// P12-W13. A parked schema-4 question has no payload file: `status` names it,
/// `show` renders it from the fold by an id prefix, `answer` records it once and
/// refuses a second, the resume ingests it from the file the run polls, and an
/// answer after that refuses the settled question as no longer open.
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

pub(super) fn upstroke_answer_shows_a_plans_control_characters_as_text() {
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
