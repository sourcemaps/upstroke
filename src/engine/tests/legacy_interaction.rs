#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

fn design_defect_lines(paths: &RunPaths) -> Vec<serde_json::Value> {
    let text = fs::read_to_string(paths.events()).expect("log");
    text.lines()
        .filter(|line| line.contains("\"event\":\"design_defect\""))
        .map(|line| serde_json::from_str(line).expect("the record parses"))
        .collect()
}

fn assert_unclassified_on_disk(line: &serde_json::Value) {
    let data = line
        .get("data")
        .and_then(serde_json::Value::as_object)
        .expect("the record has a payload object");
    let mut keys: Vec<&str> = data.keys().map(String::as_str).collect();
    keys.sort_unstable();
    assert_eq!(
        keys,
        ["answer", "context", "question"],
        "the schema-3 writer writes the record it always wrote, with no attribution and no \
         citation key: {line}"
    );
    let event: events::Event = serde_json::from_value(line.clone()).expect("the line reads");
    let EventBody::DesignDefect { data } = &event.body else {
        panic!("not a design_defect line: {line}");
    };
    assert_eq!(
        data.effective_attribution(),
        events::EffectiveAttribution::Unclassified,
        "written before the taxonomy, so unclassified, never a discovery: {line}"
    );
}

#[test]
fn the_legacy_ingest_writes_an_unclassified_design_defect() {
    let (_tree, repo) = temp_engine_repo("legacydefectbytes");
    seed(
        &repo,
        "## Implement the widget\n<!-- upstroke: id=t1 kind=implement depends= -->\n",
        Some("[routing]\nimplement = { chain = [\"small\"], attempts_per = 1 }\n"),
    );
    let mut opts = options(&repo);
    opts.config_path = Some(repo.join("upstroke.toml"));
    let source = source(
        vec![Effect::NoEdit, Effect::EditFile],
        vec![ReviewBehavior::Pass],
    );
    let answers = ScriptedAnswers::new(vec![Answer::Answered {
        text: "the widget lives in src/widget.rs — write it there".to_owned(),
    }]);
    let report = run_harness(
        &opts,
        &Harness {
            adapters: &source,
            answers: Some(&answers),
            sleeper: None,
        },
    )
    .expect("run");
    assert_eq!(report.outcome(), RunOutcome::Complete, "{report:?}");

    let lines = design_defect_lines(&paths_of(&repo, &report.run_id));
    assert_eq!(lines.len(), 1, "one answered question, one record");
    assert_unclassified_on_disk(lines.first().expect("the one record"));
}

#[test]
fn the_resume_repair_writes_an_unclassified_design_defect() {
    let (_tree, repo) = temp_engine_repo("legacydefectresume");
    seed(
        &repo,
        "## Doomed\n<!-- upstroke: id=t1 kind=implement depends= -->\n",
        Some("[routing]\nimplement = { chain = [\"small\"], attempts_per = 1 }\n"),
    );
    let mut opts = options(&repo);
    opts.config_path = Some(repo.join("upstroke.toml"));
    let source = source(vec![Effect::NoEdit], vec![ReviewBehavior::Pass]);
    let answers = ScriptedAnswers::new(vec![Answer::Declined]);
    let report = run_harness(
        &opts,
        &Harness {
            adapters: &source,
            answers: Some(&answers),
            sleeper: None,
        },
    )
    .expect("build a complete decline sequence");
    let paths = paths_of(&repo, &report.run_id);
    truncate_log_after(&paths, "question_answered");
    assert!(
        design_defect_lines(&paths).is_empty(),
        "the crash prefix ends before the record"
    );

    let resumed_source = fake(Effect::EditFile);
    let resumed = resume_with(&resume_options(&repo, &report.run_id), &resumed_source)
        .expect("resume repairs the incomplete settlement");
    assert_eq!(resumed.outcome(), RunOutcome::Halted, "{resumed:?}");
    assert!(
        resumed_source.adapter.runs().is_empty(),
        "the repair settles the decline before another paid attempt"
    );

    let lines = design_defect_lines(&paths);
    assert_eq!(lines.len(), 1, "the missing record is appended once");
    assert_unclassified_on_disk(lines.first().expect("the one record"));
}

#[test]
fn declining_fails_the_task_and_halt_is_the_default() {
    let (_tree, repo) = temp_engine_repo("declined");
    seed(
        &repo,
        "## Doomed\n<!-- upstroke: id=t1 kind=implement depends= -->\n\n\
             ## Independent\n<!-- upstroke: id=t3 kind=implement depends= -->\n",
        Some("[routing]\nimplement = { chain = [\"small\"], attempts_per = 1 }\n"),
    );
    let mut opts = options(&repo);
    opts.config_path = Some(repo.join("upstroke.toml"));
    let source = source(vec![Effect::NoEdit], vec![ReviewBehavior::Pass]);
    let answers = ScriptedAnswers::new(vec![Answer::Declined]);
    let report = run_harness(
        &opts,
        &Harness {
            adapters: &source,
            answers: Some(&answers),
            sleeper: None,
        },
    )
    .expect("run");

    let TaskRunStatus::Failed { kind, reason } = &task(&report, "t1").status else {
        panic!("a declined question fails its task: {report:?}");
    };
    assert_eq!(*kind, FailureKind::Declined);
    assert!(!reason.is_empty());
    assert_eq!(
        report.halted_at.as_deref(),
        Some("t1"),
        "§17's default on_task_failure is halt"
    );
    assert_eq!(report.outcome(), RunOutcome::Halted);
}

#[test]
fn resume_repairs_every_decline_settlement_crash_prefix() {
    for (tag, last_durable_event) in [
        ("answered", "question_answered"),
        ("defect", "design_defect"),
    ] {
        let (_tree, repo) = temp_engine_repo(&format!("declineprefix-{tag}"));
        seed(
            &repo,
            "## Doomed\n<!-- upstroke: id=t1 kind=implement depends= -->\n",
            Some("[routing]\nimplement = { chain = [\"small\"], attempts_per = 1 }\n"),
        );
        let mut opts = options(&repo);
        opts.config_path = Some(repo.join("upstroke.toml"));
        let initial = source(vec![Effect::NoEdit], vec![ReviewBehavior::Pass]);
        let answers = ScriptedAnswers::new(vec![Answer::Declined]);
        let report = run_harness(
            &opts,
            &Harness {
                adapters: &initial,
                answers: Some(&answers),
                sleeper: None,
            },
        )
        .expect("build a complete decline sequence");
        let paths = paths_of(&repo, &report.run_id);
        truncate_log_after(&paths, last_durable_event);
        fs_write(
            repo.join("upstroke.toml"),
            "[engine]\non_task_failure = \"continue\"\n\n\
                 [routing]\nimplement = { chain = [\"small\"], attempts_per = 1 }\n",
        )
        .expect("change today's policy after the decline was durable");

        let resumed_source = fake(Effect::EditFile);
        let resumed = resume_with(&resume_options(&repo, &report.run_id), &resumed_source)
            .expect("resume repairs the incomplete settlement");
        assert_eq!(
            resumed.outcome(),
            RunOutcome::Halted,
            "prefix {tag}: repair must use the policy recorded with the answer"
        );
        assert!(
            matches!(
                task(&resumed, "t1").status,
                TaskRunStatus::Failed {
                    kind: FailureKind::Declined,
                    ..
                }
            ),
            "prefix {tag}: {resumed:?}"
        );
        assert!(
            resumed_source.adapter.runs().is_empty(),
            "repair must settle the decline before another paid attempt"
        );

        let logged = events_of(&repo, &report.run_id);
        assert_eq!(
            logged
                .iter()
                .filter(|event| matches!(event.body, EventBody::DesignDefect { .. }))
                .count(),
            1,
            "the missing prefix is appended once"
        );
        assert_eq!(
            logged
                .iter()
                .filter(|event| matches!(event.body, EventBody::TaskFailed { .. }))
                .count(),
            1,
            "the declined task is settled once"
        );
    }
}

#[test]
fn schema_two_decline_prefix_preserves_or_refuses_unknown_halt_policy() {
    let (_tree, repo) = temp_engine_repo("legacydeclinepolicy");
    seed(
        &repo,
        "## Doomed\n<!-- upstroke: id=t1 kind=implement depends= -->\n",
        Some("[routing]\nimplement = { chain = [\"small\"], attempts_per = 1 }\n"),
    );
    let mut opts = options(&repo);
    opts.config_path = Some(repo.join("upstroke.toml"));
    let initial = source(vec![Effect::NoEdit], vec![ReviewBehavior::Pass]);
    let answers = ScriptedAnswers::new(vec![Answer::Declined]);
    let report = run_harness(
        &opts,
        &Harness {
            adapters: &initial,
            answers: Some(&answers),
            sleeper: None,
        },
    )
    .expect("build a complete decline sequence");
    let paths = paths_of(&repo, &report.run_id);
    truncate_log_after(&paths, "question_answered");
    rewrite_run_started_as_schema_two(&paths);
    strip_event_data_field(&paths, "question_answered", "decline_halts_run");
    fs_write(
        repo.join("upstroke.toml"),
        "[engine]\non_task_failure = \"continue\"\n\n\
             [routing]\nimplement = { chain = [\"small\"], attempts_per = 1 }\n",
    )
    .expect("today's policy differs");

    let error = resume_err(&repo, &report.run_id);
    assert!(
        error.contains("contemporaneous on_task_failure policy"),
        "{error}"
    );
    assert!(
        error.contains("cannot safely decide an old answer"),
        "{error}"
    );
}

#[test]
fn on_task_failure_continue_keeps_independent_work_moving() {
    let (_tree, repo) = temp_engine_repo("continue");
    seed(
        &repo,
        "## Doomed\n<!-- upstroke: id=t1 kind=implement depends= -->\n\n\
             ## Depends on the doomed one\n<!-- upstroke: id=t2 kind=implement depends=t1 -->\n\n\
             ## Independent\n<!-- upstroke: id=t3 kind=implement depends= -->\n",
        Some(
            "[engine]\non_task_failure = \"continue\"\n\n\
                 [routing]\nimplement = { chain = [\"small\"], attempts_per = 1 }\n",
        ),
    );
    let mut opts = options(&repo);
    opts.config_path = Some(repo.join("upstroke.toml"));
    let source = source(
        vec![Effect::NoEdit, Effect::EditFile],
        vec![ReviewBehavior::Pass],
    );
    let answers = ScriptedAnswers::new(vec![Answer::Declined]);
    let report = run_harness(
        &opts,
        &Harness {
            adapters: &source,
            answers: Some(&answers),
            sleeper: None,
        },
    )
    .expect("run");

    assert!(report.halted_at.is_none(), "configured to continue");
    assert!(matches!(
        task(&report, "t1").status,
        TaskRunStatus::Failed { .. }
    ));
    assert!(committed(&report, "t3"));
    assert!(
        matches!(&task(&report, "t2").status, TaskRunStatus::Blocked { by } if by == "t1"),
        "§19: dependents of a failed task are blocked"
    );
}

#[test]
fn a_rate_limit_defers_without_spending_an_attempt() {
    let (_tree, repo) = temp_engine_repo("ratelimit");
    seed(
        &repo,
        "## Implement the widget\n<!-- upstroke: id=t1 kind=implement depends= -->\n",
        Some("[routing]\nimplement = { chain = [\"small\"], attempts_per = 1 }\n"),
    );
    let mut opts = options(&repo);
    opts.config_path = Some(repo.join("upstroke.toml"));
    let source = source(
        vec![Effect::RateLimited, Effect::EditFile],
        vec![ReviewBehavior::Pass],
    );
    let sleeper = RecordingSleeper::default();
    let report = run_harness(
        &opts,
        &Harness {
            adapters: &source,
            answers: None,
            sleeper: Some(&sleeper),
        },
    )
    .expect("run");

    assert!(
        committed(&report, "t1"),
        "the rate limit cost no attempt: {report:?}"
    );
    let t1 = task(&report, "t1");
    assert_eq!(t1.attempts.len(), 2);
    assert_eq!(
        t1.attempts[0].failure.as_ref().map(|f| f.kind),
        Some(FailureKind::RateLimited)
    );
    assert_eq!(t1.attempts[1].tier, "small", "never escalated for a pool");
    assert_eq!(
        sleeper.waits().len(),
        1,
        "waited once, because deferred work was all that was left"
    );
    assert!(
        git_in(&repo, &["status", "--porcelain"]).trim().is_empty(),
        "a deferred task hands back a clean tree — another task may run next"
    );
}

#[test]
fn a_pool_that_never_returns_ends_at_the_human_rung() {
    let (_tree, repo) = temp_engine_repo("ratelimit-forever");
    seed(
        &repo,
        "## Implement the widget\n<!-- upstroke: id=t1 kind=implement depends= -->\n",
        Some("[routing]\nimplement = { chain = [\"small\", \"mid\"], attempts_per = 2 }\n"),
    );
    let mut opts = options(&repo);
    opts.config_path = Some(repo.join("upstroke.toml"));
    opts.max_defers = 2;
    let source = source(vec![Effect::RateLimited], vec![ReviewBehavior::Pass]);
    let sleeper = RecordingSleeper::default();
    let report = run_harness(
        &opts,
        &Harness {
            adapters: &source,
            answers: None,
            sleeper: Some(&sleeper),
        },
    )
    .expect("run");

    assert!(
        matches!(task(&report, "t1").status, TaskRunStatus::Parked { .. }),
        "an exhausted pool becomes a question, not an infinite retry: {report:?}"
    );
    assert_eq!(
        task(&report, "t1").attempts.len(),
        3,
        "two deferrals, then the attempt that gave up"
    );
    assert!(
        task(&report, "t1")
            .attempts
            .iter()
            .all(|a| a.tier == "small"),
        "a busy pool never pushes the task up-tier"
    );
    assert_eq!(sleeper.waits().len(), 2, "one wait per deferral");
}

#[test]
fn an_unavailable_reviewer_defers_the_task_instead_of_escalating_it() {
    let (_tree, repo) = temp_engine_repo("reviewdown");
    seed(
        &repo,
        "## Implement the widget\n<!-- upstroke: id=t1 kind=implement depends= -->\n",
        Some("[routing]\nimplement = { chain = [\"small\", \"mid\"], attempts_per = 1 }\n"),
    );
    let mut opts = options(&repo);
    opts.config_path = Some(repo.join("upstroke.toml"));
    let source = source(
        vec![Effect::EditFile],
        vec![ReviewBehavior::RateLimited, ReviewBehavior::Pass],
    );
    let sleeper = RecordingSleeper::default();
    let report = run_harness(
        &opts,
        &Harness {
            adapters: &source,
            answers: None,
            sleeper: Some(&sleeper),
        },
    )
    .expect("run");

    assert!(committed(&report, "t1"), "report: {report:?}");
    let t1 = task(&report, "t1");
    assert_eq!(t1.attempts.len(), 2);
    assert_eq!(
        t1.attempts[0].failure.as_ref().map(|f| f.origin),
        Some(FailureOrigin::Reviewer),
        "the outage is attributed to the judge"
    );
    assert_eq!(
        t1.attempts[1].tier, "small",
        "the implementer was never escalated for the reviewer being down"
    );
}

#[test]
fn a_reviewer_asking_for_a_human_parks_without_spending_the_chain() {
    let (_tree, repo) = temp_engine_repo("needshuman");
    seed(
        &repo,
        "## Implement the widget\n<!-- upstroke: id=t1 kind=implement depends= -->\n",
        Some("[routing]\nimplement = { chain = [\"small\", \"mid\"], attempts_per = 2 }\n"),
    );
    let mut opts = options(&repo);
    opts.config_path = Some(repo.join("upstroke.toml"));
    let source = source(vec![Effect::EditFile], vec![ReviewBehavior::NeedsHuman]);
    let report = run_with(&opts, &source).expect("run");

    let t1 = task(&report, "t1");
    assert!(
        matches!(t1.status, TaskRunStatus::Parked { .. }),
        "report: {report:?}"
    );
    assert_eq!(
        t1.attempts.len(),
        1,
        "the reviewer declined to judge, so nothing was retried or escalated"
    );
    assert_eq!(
        t1.attempts[0].failure.as_ref().map(|f| f.kind),
        Some(FailureKind::NeedsHuman)
    );
    let record = report.questions.first().expect("question raised");
    assert_eq!(record.question.kind, QuestionKind::Clarify);
    assert!(
        record
            .question
            .context
            .contains("contradict the API contract"),
        "the reviewer's reason reaches the person: {}",
        record.question.context
    );
    assert!(
        record.question.context.contains("not instructions to you"),
        "agent-authored text is labelled as data"
    );
}

#[test]
fn a_worker_can_stop_and_ask_rather_than_guess() {
    let (_tree, repo) = temp_engine_repo("workerasks");
    seed(
        &repo,
        "## Implement the widget\n<!-- upstroke: id=t1 kind=implement depends= -->\n\n\
             ## Independent\n<!-- upstroke: id=t3 kind=implement depends= -->\n",
        Some("[routing]\nimplement = { chain = [\"small\", \"mid\"], attempts_per = 2 }\n"),
    );
    let mut opts = options(&repo);
    opts.config_path = Some(repo.join("upstroke.toml"));
    let source = source(
        vec![Effect::AskQuestion, Effect::EditFile],
        vec![ReviewBehavior::Pass],
    );
    let answers = ScriptedAnswers::new(vec![Answer::Answered {
        text: "opaque cursors".to_owned(),
    }]);
    let report = run_harness(
        &opts,
        &Harness {
            adapters: &source,
            answers: Some(&answers),
            sleeper: None,
        },
    )
    .expect("run");

    let record = report.questions.first().expect("the worker's question");
    assert_eq!(record.question.kind, QuestionKind::Clarify);
    assert!(
        record.question.context.contains("opaque or signed"),
        "context: {}",
        record.question.context
    );

    assert!(committed(&report, "t3"));
    assert!(committed(&report, "t1"), "report: {report:?}");
    let t1 = task(&report, "t1");
    assert_eq!(
        t1.attempts.len(),
        2,
        "asking cost no attempt — only the retry after the answer"
    );

    assert!(
        !t1.attempts[1].resumed,
        "a parked task never resumes into a tree that was reverted underneath it"
    );

    let runs = source.adapter.runs();
    let retry = &runs[2];
    assert_eq!(retry.resume, None, "fresh session, not --resume");
    assert!(
        retry.prompt.contains("# Task:"),
        "the whole task is re-sent, since the session no longer carries it: {}",
        retry.prompt
    );
    assert!(
        retry.prompt.contains("opaque cursors"),
        "and the operator's answer travels with it: {}",
        retry.prompt
    );
    assert!(
        retry.prompt.contains("instruction from a person"),
        "labelled as an instruction rather than quoted as data"
    );
}

#[test]
fn ci_mode_parks_rather_than_failing_and_says_so() {
    let (_tree, repo) = temp_engine_repo("ci");
    seed(
        &repo,
        "## Doomed\n<!-- upstroke: id=t1 kind=implement depends= -->\n\n\
             ## Depends on the doomed one\n<!-- upstroke: id=t2 kind=implement depends=t1 -->\n\n\
             ## Independent\n<!-- upstroke: id=t3 kind=implement depends= -->\n",
        Some(
            "[interaction]\nmode = \"never\"\n\n\
                 [routing]\nimplement = { chain = [\"small\"], attempts_per = 1 }\n",
        ),
    );
    let mut opts = options(&repo);
    opts.config_path = Some(repo.join("upstroke.toml"));
    let source = source(
        vec![Effect::NoEdit, Effect::EditFile],
        vec![ReviewBehavior::Pass],
    );
    let report = run_with(&opts, &source).expect("run");

    assert_eq!(report.outcome(), RunOutcome::Parked);
    assert!(report.halted_at.is_none(), "parked is not halted");
    assert!(matches!(
        task(&report, "t1").status,
        TaskRunStatus::Parked { .. }
    ));
    assert!(committed(&report, "t3"));
    assert!(matches!(
        task(&report, "t2").status,
        TaskRunStatus::Blocked { .. }
    ));
    assert!(
        report.questions.iter().all(QuestionRecord::is_open),
        "nothing answered it, and nothing pretended to"
    );
}

#[test]
fn an_unanswerable_question_is_never_asked_twice() {
    let (_tree, repo) = temp_engine_repo("noloop");
    seed(
        &repo,
        "## Doomed\n<!-- upstroke: id=t1 kind=implement depends= -->\n",
        Some("[routing]\nimplement = { chain = [\"small\"], attempts_per = 1 }\n"),
    );
    let mut opts = options(&repo);
    opts.config_path = Some(repo.join("upstroke.toml"));
    let source = source(vec![Effect::NoEdit], vec![ReviewBehavior::Pass]);
    let answers = CountingAnswers::default();
    let report = run_harness(
        &opts,
        &Harness {
            adapters: &source,
            answers: Some(&answers),
            sleeper: None,
        },
    )
    .expect("run terminates");
    assert_eq!(report.outcome(), RunOutcome::Parked);
    assert_eq!(
        answers.count(),
        1,
        "asked once; an unreachable channel is not retried"
    );
}

#[derive(Default)]
struct CountingAnswers {
    calls: Mutex<usize>,
}

impl CountingAnswers {
    fn count(&self) -> usize {
        self.calls.lock().map(|c| *c).unwrap_or(0)
    }
}

impl AnswerSource for CountingAnswers {
    fn id(&self) -> &'static str {
        "counting"
    }

    fn resolve(&self, _question: &Question) -> Result<Answer, UpstrokeError> {
        if let Ok(mut calls) = self.calls.lock() {
            *calls += 1;
        }
        Ok(Answer::Unanswered)
    }
}

#[test]
fn agent_errors_and_empty_diffs_carry_feedback_the_retry_can_use() {
    let (_tree, repo) = temp_engine_repo("feedback");
    seed(
        &repo,
        "## Implement the widget\n<!-- upstroke: id=t1 kind=implement depends= -->\n",
        Some("[routing]\nimplement = { chain = [\"small\"], attempts_per = 2 }\n"),
    );
    let mut opts = options(&repo);
    opts.config_path = Some(repo.join("upstroke.toml"));
    let source = source(
        vec![Effect::Error, Effect::EditFile],
        vec![ReviewBehavior::Pass],
    );
    let report = run_with(&opts, &source).expect("run");
    assert!(committed(&report, "t1"), "report: {report:?}");
    let runs = source.adapter.runs();
    assert!(
        runs[1].prompt.contains("fake adapter error detail"),
        "the adapter's own diagnosis reaches the retry: {}",
        runs[1].prompt
    );
}

#[test]
fn an_unparseable_reviewer_fails_after_one_reask() {
    let (_tree, repo) = temp_engine_repo("reviewprose");
    seed(
        &repo,
        "## Implement the widget\n<!-- upstroke: id=t1 kind=implement depends= -->\n",
        Some("[routing]\nimplement = { chain = [\"small\"], attempts_per = 1 }\n"),
    );
    let mut opts = options(&repo);
    opts.config_path = Some(repo.join("upstroke.toml"));
    let source = source(vec![Effect::EditFile], vec![ReviewBehavior::Unparseable]);
    let report = run_with(&opts, &source).expect("engine ok");

    let failure = task(&report, "t1").attempts[0]
        .failure
        .as_ref()
        .expect("a reviewer that never answers cannot pass a task");
    assert_eq!(failure.kind, FailureKind::ReviewFailed);
    assert!(
        failure.reason.contains("re-ask"),
        "reason: {}",
        failure.reason
    );

    let reviews = paths_of(&repo, &report.run_id).reviews();
    assert!(reviews.join("00-t1-1-review.json").is_file());
    assert!(
        reviews.join("00-t1-1-review-reask.json").is_file(),
        "one re-ask before giving up (§11.2)"
    );
    assert_eq!(
        git_in(&repo, &["rev-list", "--count", "main..HEAD"]).trim(),
        "0",
        "nothing commits without a passing verdict"
    );
}

#[test]
fn gate_logs_are_named_by_the_collision_free_stem() {
    let (_tree, repo) = temp_engine_repo("gatelogs");
    seed(
        &repo,
        "## Implement the widget\n<!-- upstroke: id=t1 kind=implement depends= -->\n",
        Some(
            "[routing]\nimplement = { chain = [\"small\"], attempts_per = 1 }\n\n\
                 [[gates]]\nname = \"never\"\ncmd = \"git frobnicate-not-a-command\"\n",
        ),
    );
    let mut opts = options(&repo);
    opts.config_path = Some(repo.join("upstroke.toml"));
    let source = fake(Effect::EditFile);
    let report = run_with(&opts, &source).expect("engine ok");

    let failure = task(&report, "t1").attempts[0]
        .failure
        .as_ref()
        .expect("gate should fail");
    assert_eq!(failure.kind, FailureKind::GateFailed);
    let gates_dir = paths_of(&repo, &report.run_id).gates();
    assert!(
        gates_dir.join("00-t1-1-never.log").is_file(),
        "the log stem matches the task's other artifacts, so two ids that \
             sanitize alike cannot overwrite each other"
    );
    assert!(
        git_in(&repo, &["status", "--porcelain"]).trim().is_empty(),
        "rolled back"
    );
}

#[test]
fn the_trail_summarizes_the_ladder() {
    let report = TaskReport {
        id: "t1".to_owned(),
        title: "x".to_owned(),
        model: "m".to_owned(),
        status: TaskRunStatus::Skipped,
        duration: Duration::ZERO,
        cost_usd: None,
        review_models: Vec::new(),
        review_cost_usd: None,
        review_cost_incomplete: false,
        session_id: None,
        attempts: vec![
            attempt_record(1, "small", true),
            attempt_record(2, "small", true),
            attempt_record(3, "mid", false),
        ],
    };
    assert_eq!(report.trail(), "small×2 failed → mid ok");
}

fn attempt_record(attempt: u32, tier: &str, failed: bool) -> AttemptRecord {
    AttemptRecord {
        attempt,
        tier: tier.to_owned(),
        model: "m".to_owned(),
        pool: None,
        resumed: false,
        duration: Duration::ZERO,
        cost_usd: None,
        reviews: Vec::new(),
        session_id: None,
        usage: None,
        failure: failed.then(|| FailureRecord {
            kind: FailureKind::GateFailed,
            origin: FailureOrigin::Worker,
            reason: "no".to_owned(),
            detail: None,
        }),
    }
}

fn raw_object_after(line: &str, key: &str) -> Option<String> {
    let start = line.find(key)? + key.len();
    let bytes: Vec<char> = line[start..].chars().collect();
    if bytes.first() != Some(&'{') {
        return None;
    }
    let (mut depth, mut in_string, mut escaped) = (0usize, false, false);
    for (index, c) in bytes.iter().enumerate() {
        if escaped {
            escaped = false;
            continue;
        }
        match c {
            '\\' if in_string => escaped = true,
            '"' => in_string = !in_string,
            '{' if !in_string => depth += 1,
            '}' if !in_string => {
                depth -= 1;
                if depth == 0 {
                    return Some(bytes[..=index].iter().collect());
                }
            }
            _ => {}
        }
    }
    None
}

#[test]
fn the_legacy_wire_and_report_carry_no_feedback_on_the_attempt_record() {
    let (_tree, repo) = temp_engine_repo("legacy-no-detail");
    seed(
        &repo,
        "## Implement the widget\n<!-- upstroke: id=t1 kind=implement depends= -->\n",
        Some(
            "[routing]\nimplement = { chain = [\"small\"], attempts_per = 2 }\n\n\
                 [[gates]]\nname = \"needs-test\"\ncmd = \"git ls-files --error-unmatch \
                 widget_test.rs\"\n",
        ),
    );
    let mut opts = options(&repo);
    opts.config_path = Some(repo.join("upstroke.toml"));
    let source = source(
        vec![Effect::EditFile, Effect::EditTest],
        vec![ReviewBehavior::Pass],
    );
    run_with(&opts, &source).expect("run");

    let runs = opts.repo_root.join(".upstroke").join("runs");
    let public = fs::read_dir(&runs)
        .expect("the runs root")
        .flatten()
        .map(|entry| entry.path())
        .find(|path| path.join("events.jsonl").is_file())
        .expect("the run left a public directory");
    let log = fs::read_to_string(public.join("events.jsonl")).expect("the log");

    const PRE_CHANGE_FAILURE: &str = concat!(
        r#"{"kind":"gate_failed","origin":"worker","reason":"gate `needs-test` failed: "#,
        r#"error: pathspec 'widget_test.rs' did not match any file(s) known to git\n"#,
        r#"Did you forget to 'git add'?\n\nexit code: Some(1)"}"#,
    );

    let mut failures = 0;
    let mut carried_tail = false;
    for line in log.lines() {
        let event: serde_json::Value = serde_json::from_str(line).expect("a json line");
        if event.get("event").and_then(serde_json::Value::as_str) != Some("attempt_finished") {
            continue;
        }
        let Some(failure) = event.pointer("/data/failure").filter(|v| !v.is_null()) else {
            continue;
        };
        failures += 1;

        let bytes =
            raw_object_after(line, "\"failure\":").expect("the line carries a failure object");
        let stripped = bytes.replace(",\"detail\":null", "");
        assert_ne!(
            stripped, bytes,
            "the legacy failure record carries no `detail` key at all: {bytes}. This test \
             asserts the *only* difference from `610106b` is that one null, and if the key \
             is absent the assertion below is vacuous"
        );
        assert_eq!(
            bytes.matches(",\"detail\":").count(),
            1,
            "expected exactly one `detail` key in {bytes}"
        );

        assert_eq!(
            stripped, PRE_CHANGE_FAILURE,
            "the legacy failure record is not the bytes `610106b` wrote for this \
             scenario. If a newer git reworded its pathspec error, re-capture the \
             fixture at that commit rather than loosening this comparison"
        );

        let object = failure.as_object().expect("the failure is an object");
        assert_eq!(
            object.get("detail"),
            Some(&serde_json::Value::Null),
            "the legacy attempt record's `detail` is {:?}; it must be present and null — \
             a value would be §11.4's feedback duplicated onto the wire, and an absent \
             key would mean the field stopped serializing, which breaks schema 4's \
             strict door",
            object.get("detail")
        );

        if event
            .pointer("/transition/data/detail")
            .and_then(serde_json::Value::as_str)
            .is_some_and(|d| d.contains("widget_test.rs"))
        {
            carried_tail = true;
        }
    }
    assert!(
        failures >= 1,
        "no failed attempt in the log, so this test asserted nothing"
    );
    assert!(
        carried_tail,
        "the gate tail reached no `ladder_retry` transition either, so the legacy engine \
         lost §11.4's feedback rather than keeping it where it belongs"
    );

    let report: serde_json::Value = serde_json::from_str(
        &fs::read_to_string(public.join("report.json")).expect("report.json is written"),
    )
    .expect("report.json is json");
    let mut checked = 0;
    for task in report["tasks"].as_array().into_iter().flatten() {
        for attempt in task["attempts"].as_array().into_iter().flatten() {
            let Some(failure) = attempt.get("failure").filter(|v| !v.is_null()) else {
                continue;
            };
            checked += 1;
            let object = failure.as_object().expect("the failure is an object");
            assert_eq!(
                object.get("detail"),
                Some(&serde_json::Value::Null),
                "report.json's attempt {} carries `detail` as {:?}; it must be present \
                 and null. `is_null()` was the earlier assertion and it cannot tell an \
                 explicit null from an absent key, so it would have passed had the \
                 field silently stopped serializing",
                attempt["attempt"],
                object.get("detail")
            );
        }
    }
    assert!(
        checked >= 1,
        "no failed attempt reached report.json, so its half of this test asserted nothing"
    );

    let runs = source.adapter.runs();
    assert!(
        runs[1].prompt.contains("gate `needs-test` failed"),
        "the legacy retry lost the gate's words: {}",
        runs[1].prompt
    );
}

#[test]
fn an_explicit_null_detail_survives_the_strict_door() {
    use crate::topology::events::{
        AttemptFinished4, AttemptNumber, AttemptSettlement, GenerationId, LeaseDisposition,
        SettlementTransition, TopologyEvent, TopologyEventBody,
    };

    let mut record = serde_json::to_value(attempt_record(1, "mid", true)).expect("serialize");
    let failure = record
        .get_mut("failure")
        .and_then(serde_json::Value::as_object_mut)
        .expect("a failed record carries a failure object");

    failure.insert("detail".to_owned(), serde_json::Value::Null);

    let mut value = serde_json::to_value(TopologyEvent::now(TopologyEventBody::AttemptFinished {
        data: Box::new(AttemptFinished4 {
            key: crate::topology::registry::TaskKey(0),
            generation: GenerationId(0),
            attempt: AttemptNumber(1),
            record: Box::new(attempt_record(1, "mid", true)),
            settlement: AttemptSettlement::Closed {
                transition: SettlementTransition::Retry,
                lease: LeaseDisposition::PredictedReleased,
            },
        }),
    }))
    .expect("the event serializes");
    value["data"]["record"] = record;

    let parsed: TopologyEvent = serde_json::from_value(value).expect(
        "an explicit null on a known optional field must pass the strict door; if this \
         refuses, the door is reporting a field the record does declare, and every \
         failed attempt's settlement is unreadable",
    );
    let TopologyEventBody::AttemptFinished { data } = parsed.body else {
        unreachable!("built as an attempt_finished")
    };
    assert_eq!(
        data.record
            .failure
            .as_ref()
            .expect("the failure survives")
            .detail,
        None,
        "an explicit null must read back as None"
    );
}

#[test]
fn both_feedback_sources_reach_the_durable_attempt_record() {
    use crate::gates::GateFailure;

    let tail =
        "error[E0308]: mismatched types\n  --> src/alpha.rs:12:9\n   expected `u32`, found `&str`";
    let gate = super::classify::gate_failure(&GateFailure {
        gate: "cargo test".to_owned(),
        summary: "1 failed".to_owned(),
        log_tail: tail.to_owned(),
    });
    assert_eq!(
        durable_detail(&gate).as_deref(),
        Some(tail),
        "§11.1's gate tail did not reach the record, so a resume cannot tell the \
         retry what the gate printed"
    );

    let review = super::attempt::review_failure(
        review::ReviewResult::Judged(crate::ir::Verdict {
            pass: false,
            reasons: vec!["the parser accepts a trailing comma".to_owned()],
            required_changes: vec![
                "reject a trailing comma in `parse_list`".to_owned(),
                "add a case for the empty list".to_owned(),
            ],
            needs_human: false,
        }),
        false,
    )
    .expect("a failed verdict is a failure");
    assert_eq!(
        durable_detail(&review).as_deref(),
        Some("- reject a trailing comma in `parse_list`\n- add a case for the empty list"),
        "§11.2's required_changes did not reach the record verbatim, so an \
         escalation carries the reviewer's summary instead of its instructions"
    );
}

fn durable_detail(failure: &crate::ladder::AttemptFailure) -> Option<String> {
    let outcome = crate::ir::Outcome {
        status: crate::ir::OutcomeStatus::Completed,
        diff: String::new(),
        detail: None,
        session_id: None,
        usage: None,
        cost_usd: None,
        transcript_path: PathBuf::new(),
        duration: Duration::ZERO,
    };
    super::classify::attempt_record(
        1,
        super::classify::AttemptFacts {
            tier: crate::ir::Tier::Mid,
            model: "claude-opus-5",
            pool: None,
            resumed: false,
            outcome: &outcome,
            reviews: &[],
            failure: Some(failure),

            feedback: super::classify::FeedbackCarrier::AttemptRecord,
        },
    )
    .failure
    .expect("a classified failure produces a failure record")
    .detail
}

#[test]
fn a_worker_question_is_read_from_the_marker_onward() {
    assert_eq!(
        worker_question(Some("Did some work.\nUPSTROKE-QUESTION: opaque or signed?")).as_deref(),
        Some("opaque or signed?")
    );
    assert_eq!(
        worker_question(Some(
            "Did some work.\r\nUPSTROKE-QUESTION: opaque or signed?\r\n"
        ))
        .as_deref(),
        Some("opaque or signed?")
    );
    assert_eq!(
        worker_question(Some("UPSTROKE-QUESTION: which store?\nRedis or Postgres?")).as_deref(),
        Some("which store?\nRedis or Postgres?")
    );
    assert_eq!(
        worker_question(Some(
            "Did some work.\nUPSTROKE-QUESTION:\nShould cursors be opaque or signed?"
        ))
        .as_deref(),
        Some("Should cursors be opaque or signed?")
    );
    assert_eq!(
        worker_question(Some(
            "UPSTROKE-QUESTION:\r\n\r\nWhich store?\r\nRedis or Postgres?"
        ))
        .as_deref(),
        Some("Which store?\r\nRedis or Postgres?")
    );
    assert_eq!(worker_question(Some("UPSTROKE-QUESTION:   ")), None);
    assert_eq!(
        worker_question(Some("Did some work.\nUPSTROKE-QUESTION:\n   \n")),
        None
    );
    assert_eq!(worker_question(Some("no marker here")), None);
    assert_eq!(worker_question(None), None);
}

#[test]
fn inline_quoted_and_fenced_marker_mentions_do_not_trigger_a_question() {
    assert_eq!(
        worker_question(Some(
            "Updated section 28 citing `UPSTROKE-QUESTION:` handling at src/engine/attempt.rs:592."
        )),
        None
    );
    assert_eq!(
        worker_question(Some(
            "I will end with the UPSTROKE-QUESTION: marker if I get stuck."
        )),
        None
    );
    assert_eq!(
        worker_question(Some(
            "Quoted prompt rule:\n> UPSTROKE-QUESTION: should cursors be opaque?"
        )),
        None
    );
    assert_eq!(
        worker_question(Some(
            "Summary:\n- UPSTROKE-QUESTION: not a live question\n  UPSTROKE-QUESTION: indented example"
        )),
        None
    );
    assert_eq!(
        worker_question(Some(
            "Documented protocol:\n```text\nUPSTROKE-QUESTION: should we proceed?\n```\nAll tests pass."
        )),
        None
    );
    assert_eq!(
        worker_question(Some(
            "Documented protocol:\n```text\nUPSTROKE-QUESTION: should we proceed?\n```"
        )),
        None
    );
    assert_eq!(
        worker_question(Some(
            "Documented protocol:\r\n```text\r\nUPSTROKE-QUESTION: should we proceed?\r\n```   \r\n"
        )),
        None
    );
    assert_eq!(
        worker_question(Some(
            "Trailing text does not close:\n```text\nUPSTROKE-QUESTION: first\n``` not a closing fence\nUPSTROKE-QUESTION: second\n```\nDone."
        )),
        None
    );
    assert_eq!(
        worker_question(Some(
            "Tilde block:\n~~~\nUPSTROKE-QUESTION: ignored inside tilde fence\n~~~\nDone."
        )),
        None
    );
    assert_eq!(
        worker_question(Some(
            "Nested fence:\n````markdown\n```\nUPSTROKE-QUESTION: still inside 4-tick fence\n````\nDone."
        )),
        None
    );
    assert_eq!(
        worker_question(Some(
            "What I ran:\n\n- ```sh\n  cargo test\n  ```\n\n```\nUPSTROKE-QUESTION: quoted example after list fence\n```"
        )),
        None
    );
    assert_eq!(
        worker_question(Some(
            "Inline ```UPSTROKE-QUESTION:``` mention.\nUPSTROKE-QUESTION: real question after inline ticks?"
        ))
        .as_deref(),
        Some("real question after inline ticks?")
    );
    assert_eq!(
        worker_question(Some(
            "```UPSTROKE-QUESTION:```\nUPSTROKE-QUESTION: real question after backtick-in-info line?"
        ))
        .as_deref(),
        Some("real question after backtick-in-info line?")
    );
}

#[test]
fn fences_in_lists_blockquotes_and_unclosed_blocks_do_not_hide_a_question() {
    assert_eq!(
        worker_question(Some(
            "What I ran:\n\n- ```sh\n  cargo test\n  ```\n\nUPSTROKE-QUESTION: should cursors be opaque or signed?"
        ))
        .as_deref(),
        Some("should cursors be opaque or signed?")
    );
    assert_eq!(
        worker_question(Some(
            "What I ran:\n\n1. ```sh\n   cargo test\n   ```\n\nUPSTROKE-QUESTION: should cursors be opaque or signed?"
        ))
        .as_deref(),
        Some("should cursors be opaque or signed?")
    );
    assert_eq!(
        worker_question(Some(
            "> ```sh\n> cargo test\n> ```\n\nUPSTROKE-QUESTION: should cursors be opaque or signed?"
        ))
        .as_deref(),
        Some("should cursors be opaque or signed?")
    );
    assert_eq!(
        worker_question(Some(
            "Here is the output:\n```text\nerror[E0308]: mismatched types\n\nUPSTROKE-QUESTION: should cursors be opaque or signed?"
        ))
        .as_deref(),
        Some("should cursors be opaque or signed?")
    );
    assert_eq!(
        worker_question(Some(
            "````markdown\nsome code\n```\n\nUPSTROKE-QUESTION: should cursors be opaque or signed?"
        ))
        .as_deref(),
        Some("should cursors be opaque or signed?")
    );
    assert_eq!(
        worker_question(Some(
            "```markdown\nRun:\n```sh\ncargo test\n```\n```\n\nUPSTROKE-QUESTION: should cursors be opaque or signed?"
        ))
        .as_deref(),
        Some("should cursors be opaque or signed?")
    );
    assert_eq!(
        worker_question(Some(
            "    ```text\nUPSTROKE-QUESTION: four-space indent is not a fence?"
        ))
        .as_deref(),
        Some("four-space indent is not a fence?")
    );
    assert_eq!(
        worker_question(Some(
            "UPSTROKE-QUESTION: option A or B?\n\n```text\nUPSTROKE-QUESTION: fenced example inside question\n```"
        ))
        .as_deref(),
        Some("option A or B?\n\n```text\nUPSTROKE-QUESTION: fenced example inside question\n```")
    );
}

#[test]
fn an_echoed_marker_does_not_swallow_the_real_question() {
    let reply = "The retry feedback says I can use the UPSTROKE-QUESTION: marker if I am \
                     blocked. I considered whether this needs one.\n\n\
                     UPSTROKE-QUESTION: should cursors be opaque or signed?";
    assert_eq!(
        worker_question(Some(reply)).as_deref(),
        Some("should cursors be opaque or signed?"),
        "last marker wins, matching the prompt and review.rs's verdict rule"
    );

    let two_markers = "UPSTROKE-QUESTION: earlier draft question?\n\n\
                       UPSTROKE-QUESTION: should cursors be opaque or signed?";
    assert_eq!(
        worker_question(Some(two_markers)).as_deref(),
        Some("should cursors be opaque or signed?"),
        "when two column-0 markers appear outside fences, the last marker wins"
    );
}

#[test]
fn an_outage_is_never_reclassified_as_a_question() {
    let quoting = "I will end with the UPSTROKE-QUESTION: marker if I get stuck.";
    let genuine = "Partial output.\nUPSTROKE-QUESTION: opaque or signed?";
    let output = crate::agent::ProcessOutput {
        stdout: String::new(),
        stderr: String::new(),
        code: Some(1),
        timed_out: false,
        output_limited: false,
        duration: Duration::ZERO,
    };
    for detail in [quoting, genuine] {
        for (status, expected) in [
            (OutcomeStatus::RateLimited, FailureKind::RateLimited),
            (OutcomeStatus::Timeout, FailureKind::Timeout),
            (OutcomeStatus::AgentError, FailureKind::AgentError),
        ] {
            let outcome = fake_outcome(status, Some(detail.to_owned()), "s0", None, Duration::ZERO);
            let failure = evaluate_outcome(&outcome, &output).expect("still a failure");
            assert_eq!(failure.kind, expected, "{status:?} must keep its own kind");
        }
    }

    let mut asked = fake_outcome(
        OutcomeStatus::Completed,
        Some("UPSTROKE-QUESTION: opaque or signed?".to_owned()),
        "s0",
        None,
        Duration::ZERO,
    );
    asked.diff = "diff --git a/x b/x\n+x\n".to_owned();
    assert_eq!(
        evaluate_outcome(&asked, &output).expect("parks").kind,
        FailureKind::NeedsHuman
    );
}

#[test]
fn a_rate_limited_failure_carries_a_limit_from_stderr_without_changing_its_reason() {
    const LIMIT: &str = "You've hit your 5-hour limit · resets 5:30am (UTC)\n";
    let output = |stderr: &str| crate::agent::ProcessOutput {
        stdout: CLAUDE_REQUEST_FAILED.to_owned(),
        stderr: stderr.to_owned(),
        code: Some(1),
        timed_out: false,
        output_limited: false,
        duration: Duration::ZERO,
    };

    let limited = output(LIMIT);
    let outcome = crate::agent::claude::ClaudeCodeAdapter
        .parse(&limited)
        .expect("parses");
    assert_eq!(outcome.status, OutcomeStatus::RateLimited);
    let failure = evaluate_outcome(&outcome, &limited).expect("a rate limit is a failure");
    assert_eq!(failure.kind, FailureKind::RateLimited);
    assert_eq!(failure.reason, "pool rate-limited: request failed");
    assert_eq!(failure.feedback, None);
    assert_eq!(failure.limit_message(), Some(LIMIT));

    let quiet = output("warning: telemetry disabled\n");
    let outcome = fake_outcome(
        OutcomeStatus::RateLimited,
        Some("5-hour limit reached".to_owned()),
        "s0",
        None,
        Duration::ZERO,
    );
    let failure = evaluate_outcome(&outcome, &quiet).expect("a rate limit is a failure");
    assert_eq!(failure.reason, "pool rate-limited: 5-hour limit reached");
    assert_eq!(
        failure.limit_message(),
        None,
        "stderr that did not signal the limit is not carried"
    );
}

#[test]
fn a_halted_run_stops_asking_and_keeps_naming_the_real_cause() {
    let (_tree, repo) = temp_engine_repo("haltpark");
    seed(
        &repo,
        "## Asks a question\n<!-- upstroke: id=t1 kind=implement depends= -->\n\n\
             ## Exhausts its chain\n<!-- upstroke: id=t2 kind=implement depends= -->\n",
        Some("[routing]\nimplement = { chain = [\"small\"], attempts_per = 1 }\n"),
    );
    let mut opts = options(&repo);
    opts.config_path = Some(repo.join("upstroke.toml"));

    let source = source(
        vec![Effect::AskQuestion, Effect::NoEdit],
        vec![ReviewBehavior::Pass],
    );

    let answers = ScriptedAnswers::new(vec![
        Answer::Declined,
        Answer::Answered {
            text: "this answer must never be used".to_owned(),
        },
    ]);
    let report = run_harness(
        &opts,
        &Harness {
            adapters: &source,
            answers: Some(&answers),
            sleeper: None,
        },
    )
    .expect("run");

    assert!(
        matches!(
            task(&report, "t1").status,
            TaskRunStatus::Failed {
                kind: FailureKind::Declined,
                ..
            }
        ),
        "the decline is what halts the run: {report:?}"
    );
    assert_eq!(
        report.halted_at.as_deref(),
        Some("t1"),
        "halted_at names the task that actually caused the halt"
    );

    assert!(
        matches!(task(&report, "t2").status, TaskRunStatus::Parked { .. }),
        "t2 is never asked after the halt, so it stays parked rather than \
             silently consuming an answer: {report:?}"
    );
    let t2_question = report
        .questions
        .iter()
        .find(|q| q.question.affected_tasks.iter().any(|t| t.as_str() == "t2"))
        .expect("t2 raised a question");
    assert!(
        t2_question.is_open(),
        "left open on disk for a later resume (§15)"
    );
}

#[test]
fn unreported_cost_stays_unreported_rather_than_zero() {
    assert_eq!(sum_opt([None, None].into_iter()), None);
    assert_eq!(
        sum_opt([Some(0.01), None, Some(0.02)].into_iter()),
        Some(0.03)
    );
}

#[test]
fn live_state_equals_replayed_state_across_every_ladder_path() {
    let scenarios = vec![
        Scenario::new(
            "commit",
            "[routing]\nimplement = { chain = [\"small\"], attempts_per = 1 }\n",
            vec![Effect::EditFile],
        ),
        Scenario::new(
            "retry",
            "[routing]\nimplement = { chain = [\"small\"], attempts_per = 2 }\n",
            vec![Effect::NoEdit, Effect::EditFile],
        ),
        Scenario::new(
            "escalate",
            "[routing]\nimplement = { chain = [\"small\", \"mid\"], attempts_per = 1 }\n",
            vec![Effect::NoEdit, Effect::EditFile],
        ),
        Scenario::new(
            "defer",
            "[routing]\nimplement = { chain = [\"small\"], attempts_per = 1 }\n",
            vec![Effect::RateLimited, Effect::EditFile],
        ),
        Scenario::new(
            "park-then-answer",
            "[routing]\nimplement = { chain = [\"small\"], attempts_per = 1 }\n",
            vec![Effect::NoEdit, Effect::EditFile],
        )
        .answered(vec![Answer::Answered {
            text: "the widget lives in src/widget.rs".to_owned(),
        }]),
        Scenario::new(
            "decline-and-halt",
            "[routing]\nimplement = { chain = [\"small\"], attempts_per = 1 }\n",
            vec![Effect::NoEdit],
        )
        .answered(vec![Answer::Declined]),
        Scenario::new(
            "reviewer-asks-for-a-human",
            "[routing]\nimplement = { chain = [\"small\", \"mid\"], attempts_per = 2 }\n",
            vec![Effect::EditFile],
        )
        .reviewed(vec![ReviewBehavior::NeedsHuman]),
        Scenario::new(
            "second-opinion-passes",
            SECOND_OPINION_CONFIG,
            vec![Effect::EditFile],
        )
        .cross_vendor(FRONTIER_AUTH_PLAN, vec![ReviewBehavior::Pass]),
        Scenario::new(
            "second-opinion-rejects",
            SECOND_OPINION_CONFIG,
            vec![Effect::EditFile],
        )
        .cross_vendor(FRONTIER_AUTH_PLAN, vec![ReviewBehavior::Fail])
        .answered(vec![Answer::Declined]),
        Scenario::new(
            "self-review-rebind",
            FRONTIER_ONLY_CONFIG,
            vec![Effect::EditFile],
        )
        .cross_vendor(FRONTIER_AUTH_PLAN, vec![ReviewBehavior::Pass]),
        Scenario::new(
            "budget-stop",
            "[routing]\nimplement = { chain = [\"small\"], attempts_per = 1 }\n\n\
                 [budgets]\nrun_usd = 0.05\n",
            vec![Effect::EditFile],
        ),
        Scenario::new(
            "approve-spend",
            "[routing]\nimplement = { chain = [\"mid\", \"frontier\"], attempts_per = 1 }\n\n\
                 [interaction]\nask_before = { frontier_escalation_over_usd = 0.005 }\n",
            vec![Effect::NoEdit, Effect::EditFile],
        )
        .answered(vec![Answer::Answered {
            text: "approve: run the escalated attempt".to_owned(),
        }]),
    ];

    for Scenario {
        name,
        config,
        plan,
        effects,
        reviews,
        second_opinion,
        answers,
    } in scenarios
    {
        let (_tree, repo) = temp_engine_repo(&format!("replay-{name}"));
        seed(
            &repo,
            plan.unwrap_or(
                "## Implement the widget\n<!-- upstroke: id=t1 kind=implement depends= -->\n\n\
                     ## Independent\n<!-- upstroke: id=t3 kind=implement depends= -->\n",
            ),
            Some(config),
        );
        let mut opts = options(&repo);
        opts.config_path = Some(repo.join("upstroke.toml"));
        let cross_vendor_scenario = second_opinion.is_some();
        let source = match second_opinion {
            Some(second) => cross_vendor(effects, reviews, second),
            None => source(effects, reviews),
        };
        let scripted = ScriptedAnswers::new(answers);
        let (report, live) = run_harness_inner(
            &opts,
            &Harness {
                adapters: &source,
                answers: Some(&scripted),
                sleeper: None,
            },
        )
        .unwrap_or_else(|e| panic!("{name}: {e}"));

        if cross_vendor_scenario {
            let judged: Vec<&str> = report
                .tasks
                .iter()
                .flat_map(|t| &t.attempts)
                .flat_map(|a| &a.reviews)
                .map(|r| r.agent.as_str())
                .collect();
            assert!(
                judged.contains(&"copilot"),
                "{name}: the second vendor never judged anything, so this scenario \
                     exercises nothing new: {judged:?}"
            );
        }
        assert_live_equals_replay(&repo, &live, &report);
    }
}

#[test]
fn an_aborting_error_still_leaves_a_replayable_log() {
    let (_tree, repo) = temp_engine_repo("abortlog");
    seed(
        &repo,
        "## Implement the widget\n<!-- upstroke: id=t1 kind=implement depends= -->\n",
        Some("[routing]\nimplement = { chain = [\"small\"], attempts_per = 1 }\n"),
    );
    let mut opts = options(&repo);
    opts.config_path = Some(repo.join("upstroke.toml"));

    let source = source(vec![Effect::EditFile], vec![ReviewBehavior::Pass]);
    opts.attempt_timeout = Duration::from_secs(60);
    let report = run_with(&opts, &source).expect("the run itself succeeds");

    let paths = paths_of(&repo, &report.run_id);
    let text = fs::read_to_string(paths.events()).expect("log");
    let lines: Vec<&str> = text.lines().collect();
    let cut = lines
        .iter()
        .position(|line| line.contains("\"attempt_finished\""))
        .expect("the run recorded an attempt");
    fs_write(paths.events(), format!("{}\n", lines[..cut].join("\n"))).expect("truncate");

    let replayed = replay_of(&repo, &report.run_id);
    assert_eq!(
        legacy_status(&replayed).interrupted,
        1,
        "the dangling attempt is settled"
    );
    assert!(
        legacy_status(&replayed).interrupted_run(),
        "and the run reads as interrupted rather than finished"
    );
    assert_eq!(legacy_status(&replayed).state.states[0], TaskState::Pending);
}

#[test]
fn a_run_that_has_spent_nothing_totals_positive_zero() {
    let nothing: [f64; 0] = [];
    assert!(
        nothing.iter().sum::<f64>().is_sign_negative(),
        "`sum` no longer folds from -0.0, so `total_of` is obsolete"
    );

    assert!(!total_of(&[]).is_sign_negative(), "a spent-nothing total");
    assert_eq!(format!("${:.4}", total_of(&[])), "$0.0000");

    let spent = vec![
        task_report_costing(Some(0.25), Some(1.5)),
        task_report_costing(None, None),
        task_report_costing(Some(0.0), None),
    ];
    assert!((total_of(&spent) - 1.75).abs() < f64::EPSILON);
}

#[test]
fn a_live_run_reads_as_running_rather_than_halted() {
    let (_tree, repo) = temp_engine_repo("livestatus");
    seed(
        &repo,
        "## Implement the widget\n<!-- upstroke: id=t1 kind=implement depends= -->\n\n\
             ## Waits on the widget\n<!-- upstroke: id=t2 kind=implement depends=t1 -->\n\n\
             ## Independent\n<!-- upstroke: id=t3 kind=implement depends= -->\n",
        Some("[routing]\nimplement = { chain = [\"small\"], attempts_per = 1 }\n"),
    );
    let mut opts = options(&repo);
    opts.config_path = Some(repo.join("upstroke.toml"));
    let report = run_with(&opts, &fake(Effect::EditFile)).expect("run");
    let paths = paths_of(&repo, &report.run_id);

    let text = fs::read_to_string(paths.events()).expect("log");
    let lines: Vec<&str> = text.lines().collect();
    let cut = lines
        .iter()
        .position(|line| line.contains("\"attempt_finished\""))
        .expect("an attempt");
    fs_write(paths.events(), format!("{}\n", lines[..cut].join("\n"))).expect("truncate");

    let stopped = replay_of(&repo, &report.run_id);
    assert!(legacy_status(&stopped).interrupted_run());
    let out = crate::status::render(&stopped);
    assert!(out.contains("skipped (run interrupted)"), "{out}");
    assert!(out.contains("t2: blocked by `t1`"), "{out}");

    let lock = RunLock::acquire(&paths.public).expect("simulate a live engine");

    let live = replay_of(&repo, &report.run_id);
    assert!(
        legacy_status(&live).running,
        "a held lock means an engine is driving this"
    );
    assert_eq!(
        legacy_status(&live).interrupted,
        0,
        "an attempt in flight has not been interrupted"
    );
    let out = crate::status::render(&live);
    assert!(out.contains("t1: running now"), "{out}");

    assert!(out.contains("t2: queued"), "{out}");
    assert!(out.contains("t3: queued"), "{out}");
    assert!(out.contains("run in progress"), "{out}");
    for lie in [
        "small failed",
        "skipped (run halted)",
        "skipped (run interrupted)",
        "run complete",
        "run interrupted",
        "blocked by",
    ] {
        assert!(!out.contains(lie), "a live run reported `{lie}`:\n{out}");
    }
    drop(lock);
}

#[test]
fn a_truncated_run_resumes_without_spending_the_interrupted_attempt() {
    let (_tree, repo) = temp_engine_repo("resumetrunc");
    seed(
        &repo,
        "## Implement the widget\n<!-- upstroke: id=t1 kind=implement depends= -->\n",
        Some("[routing]\nimplement = { chain = [\"small\"], attempts_per = 1 }\n"),
    );
    let mut opts = options(&repo);
    opts.config_path = Some(repo.join("upstroke.toml"));
    let source = fake(Effect::EditFile);
    let report = run_with(&opts, &source).expect("run");
    let run_id = report.run_id.clone();
    let paths = paths_of(&repo, &run_id);

    let text = fs::read_to_string(paths.events()).expect("log");
    let lines: Vec<&str> = text.lines().collect();
    let cut = lines
        .iter()
        .position(|line| line.contains("\"attempt_finished\""))
        .expect("an attempt");
    fs_write(paths.events(), format!("{}\n", lines[..cut].join("\n"))).expect("truncate");
    git_in(&repo, &["reset", "-q", "--hard", "HEAD~1"]);
    fs_write(repo.join("agent-output.txt"), "half-written\n").expect("residue");

    let source = fake(Effect::EditFile);
    let (resumed, state) = resume_harness_inner(
        &resume_options(&repo, &run_id),
        &Harness {
            adapters: &source,
            answers: None,
            sleeper: None,
        },
    )
    .expect("resume");

    assert_eq!(resumed.outcome(), RunOutcome::Complete, "{resumed:?}");
    assert!(committed(&resumed, "t1"));

    let t1 = task(&resumed, "t1");
    assert_eq!(
        t1.attempts.len(),
        2,
        "the interrupted attempt is on the record beside the one that worked"
    );
    assert_eq!(
        t1.attempts[0].failure.as_ref().map(|f| f.kind),
        Some(FailureKind::Interrupted)
    );
    assert_eq!(
        t1.attempts[0].cost_usd, None,
        "unknown spend is reported as unknown, not as free"
    );
    assert_eq!(t1.attempts[1].tier, "small", "still on the same rung");
    assert!(
        !t1.attempts[1].resumed,
        "§14: the tree was discarded, so the session cannot be trusted"
    );

    assert!(
        git_in(&repo, &["status", "--porcelain"]).trim().is_empty(),
        "crash residue discarded"
    );
    assert_eq!(
        git_in(&repo, &["rev-list", "--count", "main..HEAD"]).trim(),
        "1",
        "one commit, not a duplicate of the interrupted attempt's work"
    );
    assert!(
        resumed
            .warnings
            .iter()
            .any(|w| w.contains("discarded") && w.contains("agent-output.txt")),
        "the operator is told what was thrown away: {:?}",
        resumed.warnings
    );
    assert_live_equals_replay(&repo, &state, &resumed);
}

#[test]
fn killing_a_run_mid_attempt_leaves_a_resumable_record() {
    let (_tree, repo) = temp_engine_repo("crashkill");
    seed(
        &repo,
        "## First\n<!-- upstroke: id=t1 kind=implement depends= -->\n\n\
             ## Second\n<!-- upstroke: id=t2 kind=implement depends=t1 -->\n",
        Some("[routing]\nimplement = { chain = [\"small\"], attempts_per = 1 }\n"),
    );

    let exe = std::env::current_exe().expect("test binary");
    let status = TestCommand::new(exe)
        .args([
            "--exact",
            "engine::tests::legacy_interaction::crash_child_dies_inside_an_attempt",
            "--ignored",
            "--test-threads",
            "1",
        ])
        .env("UPSTROKE_CRASH_REPO", &repo)
        .output()
        .expect("spawn the child run");
    assert_eq!(
        status.status.code(),
        Some(CRASH_EXIT_CODE),
        "the child must die inside the attempt, not finish or panic: {}",
        String::from_utf8_lossy(&status.stderr)
    );

    let run_id = rundir::latest_run(&repo).expect("the child started a run");
    let paths = paths_of(&repo, &run_id);

    assert!(
        !git_in(&repo, &["status", "--porcelain"]).trim().is_empty(),
        "the dead agent's edits are still in the tree"
    );
    let log = fs::read_to_string(paths.events()).expect("log");
    let last = log.lines().last().expect("events");
    assert!(
        last.contains("\"attempt_started\"") && last.contains("\"t2\""),
        "the log ends mid-attempt: {last}"
    );
    assert!(
        !log.contains("\"run_finished\""),
        "a killed run never records an ending"
    );

    let before = replay_of(&repo, &run_id);
    assert!(
        legacy_status(&before).interrupted_run(),
        "status calls it interrupted"
    );
    assert_eq!(legacy_status(&before).interrupted, 1);
    assert!(
        crate::status::render(&before).contains(&format!("upstroke resume {run_id}")),
        "and tells the operator how to continue it"
    );

    assert!(
        !rundir::is_running(&paths.public),
        "the OS released the lock"
    );

    let rendered = crate::status::render(&before);
    assert!(
        rendered.contains("run interrupted: 1 task(s) committed so far"),
        "{rendered}"
    );
    assert!(
        !rendered.contains("run complete"),
        "a killed run claimed it completed:\n{rendered}"
    );

    assert!(rendered.contains("skipped (run interrupted)"), "{rendered}");

    let source = fake(Effect::EditFile);
    let (resumed, state) = resume_harness_inner(
        &resume_options(&repo, &run_id),
        &Harness {
            adapters: &source,
            answers: None,
            sleeper: None,
        },
    )
    .expect("resume the killed run");

    assert_eq!(resumed.outcome(), RunOutcome::Complete, "{resumed:?}");
    assert!(committed(&resumed, "t1"), "the work it did survived");
    assert!(
        committed(&resumed, "t2"),
        "and the work it died in got done"
    );
    assert_eq!(
        git_in(&repo, &["rev-list", "--count", "main..HEAD"]).trim(),
        "2",
        "one commit per task, with nothing duplicated by the resume"
    );
    let t2 = task(&resumed, "t2");
    assert_eq!(
        t2.attempts[0].failure.as_ref().map(|f| f.kind),
        Some(FailureKind::Interrupted),
        "the attempt it died in is on the record: {t2:?}"
    );
    assert_live_equals_replay(&repo, &state, &resumed);
}

#[test]
#[ignore = "spawned by killing_a_run_mid_attempt_leaves_a_resumable_record"]
fn crash_child_dies_inside_an_attempt() {
    let Ok(repo) = std::env::var("UPSTROKE_CRASH_REPO") else {
        return;
    };
    let repo = PathBuf::from(repo);
    let mut opts = options(&repo);
    opts.config_path = Some(repo.join("upstroke.toml"));

    let source = source(
        vec![Effect::EditFile, Effect::Exit],
        vec![ReviewBehavior::Pass],
    );
    let _ = run_with(&opts, &source);

    std::process::exit(0);
}

#[test]
fn the_v1_conductor_runs_and_resumes_on_the_graph_its_own_workspace_wrote() {
    let status = crate::workspace_manager::fixture::run_replacement_witness_child(
        "engine::tests::legacy_interaction::v1_object_graph_helper",
    );
    assert!(
        status.success(),
        "the child drives `engine::run_harness` and `engine::resume_harness` over a \
         repository whose committed probe blob carries a replacement, and ended \
         {status:?}"
    );
}

#[test]
#[ignore = "subprocess helper"]
fn v1_object_graph_helper() {
    if std::env::var_os(crate::workspace_manager::fixture::REPLACEMENT_WITNESS).is_none() {
        return;
    }
    crate::workspace_manager::fixture::assert_replacement_controls_pinned("v1-object-graph");

    let (_tree, repo) = replaced_probe_repo(
        "v1graphrun",
        "## Implement the widget\n<!-- upstroke: id=t1 depends= -->\n",
        &format!("[interaction]\nmode = \"never\"\n\n{V1_OBJECT_GRAPH_GATES}"),
    );
    let mut opts = options(&repo);
    opts.config_path = Some(repo.join("upstroke.toml"));
    let report = run_with(&opts, &fake(Effect::EditFile)).expect("the run");
    assert_eq!(
        report.gates,
        ["snapshot-bytes", "object-graph"],
        "{report:?}"
    );
    assert_eq!(report.outcome(), RunOutcome::Complete, "{report:?}");
    assert!(committed(&report, "t1"), "{report:?}");

    let (_tree, repo) = replaced_probe_repo(
        "v1graphresume",
        "## Doomed\n<!-- upstroke: id=t1 kind=implement depends= -->\n",
        &format!(
            "[interaction]\nmode = \"never\"\n\n\
             [routing]\nimplement = {{ chain = [\"small\"], attempts_per = 1 }}\n\n\
             {V1_OBJECT_GRAPH_GATES}"
        ),
    );
    let mut opts = options(&repo);
    opts.config_path = Some(repo.join("upstroke.toml"));
    let parked = run_with(
        &opts,
        &source(vec![Effect::NoEdit], vec![ReviewBehavior::Pass]),
    )
    .expect("the first run");
    assert_eq!(parked.outcome(), RunOutcome::Parked, "{parked:?}");
    let question = parked
        .questions
        .first()
        .expect("a question was raised")
        .question
        .id
        .to_string();
    submit_answer(
        &repo,
        &question[..8],
        crate::answer::Reply::Text("the widget lives in src/widget.rs".to_owned()),
    )
    .expect("answer");

    let resumed = resume_with(
        &resume_options(&repo, &parked.run_id),
        &fake(Effect::EditFile),
    )
    .expect("the resume");
    assert_eq!(
        resumed.gates,
        ["snapshot-bytes", "object-graph"],
        "{resumed:?}"
    );
    assert_eq!(resumed.outcome(), RunOutcome::Complete, "{resumed:?}");
    assert!(committed(&resumed, "t1"), "{resumed:?}");
}

#[test]
fn a_checkout_a_replacement_rewrote_is_refused_with_a_check_the_reader_can_run() {
    let status = crate::workspace_manager::fixture::run_replacement_witness_child(
        "engine::tests::legacy_interaction::replaced_head_refusal_helper",
    );
    assert!(
        status.success(),
        "the child refuses a run, and a resume off the run branch, over a checkout that \
         a replacement of HEAD rewrote, and ended {status:?}"
    );
}

fn replace_head_with_a_sibling(repo: &Path) {
    crate::workspace_manager::fixture::pin_replacement_refs_in(repo);
    let head = git_in(repo, &["rev-parse", "HEAD"]).trim().to_owned();
    let parent = git_in(repo, &["rev-parse", "HEAD^"]).trim().to_owned();
    fs_write(repo.join("README.md"), "replaced\n").expect("the replacing content");
    git_in(repo, &["add", "README.md"]);
    let tree = git_in(repo, &["write-tree"]).trim().to_owned();
    git_in(repo, &["reset", "-q", "--hard", &head]);
    let sibling = git_in(
        repo,
        &["commit-tree", &tree, "-p", &parent, "-m", "replacing"],
    )
    .trim()
    .to_owned();
    git_in(repo, &["replace", &head, &sibling]);
    git_in(repo, &["reset", "-q", "--hard", "HEAD"]);
    assert_eq!(
        fs::read_to_string(repo.join("README.md"))
            .expect("the checked-out README")
            .replace("\r\n", "\n"),
        "replaced\n",
        "the checkout was written through the replacement"
    );
    assert!(
        git_in(repo, &["status", "--porcelain"]).trim().is_empty(),
        "plain `git status` reads the replacement and reports the checkout clean"
    );
    assert_eq!(
        git_in(
            repo,
            &[
                "--no-replace-objects",
                "-c",
                "core.useReplaceRefs=false",
                "status",
                "--porcelain"
            ]
        )
        .trim(),
        "M  README.md",
        "the command the refusal names lists what upstroke finds, and the repository pins \
         `core.useReplaceRefs = true`, which on Git 2.41 outranks the variable alone"
    );
}

#[test]
#[ignore = "subprocess helper"]
fn replaced_head_refusal_helper() {
    if std::env::var_os(crate::workspace_manager::fixture::REPLACEMENT_WITNESS).is_none() {
        return;
    }
    crate::workspace_manager::fixture::assert_replacement_controls_pinned("replaced-head-refusal");

    let (_tree, repo) = temp_engine_repo("replacedheadrun");
    seed(
        &repo,
        "## Implement the widget\n<!-- upstroke: id=t1 depends= -->\n",
        Some("[interaction]\nmode = \"never\"\n"),
    );
    replace_head_with_a_sibling(&repo);
    let mut opts = options(&repo);
    opts.config_path = Some(repo.join("upstroke.toml"));
    let refused = run_with(&opts, &fake(Effect::EditFile))
        .expect_err("a checkout that differs from what HEAD records is refused")
        .to_string();
    for named in [
        "not clean",
        "`git --no-replace-objects -c core.useReplaceRefs=false status`",
        "`git replace -l`",
    ] {
        assert!(refused.contains(named), "`{named}` in: {refused}");
    }
    assert_eq!(
        git_in(&repo, &["rev-parse", "--abbrev-ref", "HEAD"]).trim(),
        "main",
        "no run branch was created"
    );

    let (_tree, repo) = temp_engine_repo("replacedheadresume");
    seed(
        &repo,
        "## Doomed\n<!-- upstroke: id=t1 kind=implement depends= -->\n",
        Some(
            "[interaction]\nmode = \"never\"\n\n\
             [routing]\nimplement = { chain = [\"small\"], attempts_per = 1 }\n",
        ),
    );
    let mut opts = options(&repo);
    opts.config_path = Some(repo.join("upstroke.toml"));
    let parked = run_with(
        &opts,
        &source(vec![Effect::NoEdit], vec![ReviewBehavior::Pass]),
    )
    .expect("the first run");
    assert_eq!(parked.outcome(), RunOutcome::Parked, "{parked:?}");
    git_in(&repo, &["switch", "-q", "main"]);
    replace_head_with_a_sibling(&repo);
    let refused = resume_with(
        &resume_options(&repo, &parked.run_id),
        &fake(Effect::EditFile),
    )
    .expect_err("a resume off the run branch over that checkout is refused")
    .to_string();
    for named in [
        "uncommitted changes",
        "`git --no-replace-objects -c core.useReplaceRefs=false status`",
        "`git replace -l`",
    ] {
        assert!(refused.contains(named), "`{named}` in: {refused}");
    }
}

#[test]
fn a_parked_run_is_answered_out_of_band_and_resumed() {
    let (_tree, repo) = temp_engine_repo("answerresume");
    seed(
        &repo,
        "## Doomed\n<!-- upstroke: id=t1 kind=implement depends= -->\n\n\
             ## Depends on it\n<!-- upstroke: id=t2 kind=implement depends=t1 -->\n",
        Some(
            "[interaction]\nmode = \"never\"\n\n\
                 [routing]\nimplement = { chain = [\"small\"], attempts_per = 1 }\n",
        ),
    );
    let mut opts = options(&repo);
    opts.config_path = Some(repo.join("upstroke.toml"));
    let source = source(vec![Effect::NoEdit], vec![ReviewBehavior::Pass]);
    let report = run_with(&opts, &source).expect("run");

    assert_eq!(report.outcome(), RunOutcome::Parked);
    let run_id = report.run_id.clone();
    let question = report
        .questions
        .first()
        .expect("a question was raised")
        .question
        .id
        .to_string();

    let recorded = submit_answer(
        &repo,
        &question[..8],
        crate::answer::Reply::Text("the widget lives in src/widget.rs".to_owned()),
    )
    .expect("answer by prefix");
    assert_eq!(recorded.run_id, run_id);
    assert!(!recorded.run_is_live);

    let source = fake(Effect::EditFile);
    let (resumed, state) = resume_harness_inner(
        &resume_options(&repo, &run_id),
        &Harness {
            adapters: &source,
            answers: None,
            sleeper: None,
        },
    )
    .expect("resume");

    assert_eq!(resumed.outcome(), RunOutcome::Complete, "{resumed:?}");
    assert!(committed(&resumed, "t1"), "the answer un-parked it");
    assert!(committed(&resumed, "t2"), "and its dependent ran");

    let runs = source.adapter.runs();
    let retry = runs.first().expect("a retry ran");
    assert!(
        retry.prompt.contains("src/widget.rs"),
        "the operator's answer reached the agent: {}",
        retry.prompt
    );
    assert!(
        retry.prompt.contains("instruction from a person"),
        "labelled as an instruction, not quoted as data"
    );
    assert_live_equals_replay(&repo, &state, &resumed);
}

#[test]
fn an_answer_arriving_mid_run_unparks_without_a_hard_block() {
    let (_tree, repo) = temp_engine_repo("midrun");
    seed(
        &repo,
        "## Asks a question\n<!-- upstroke: id=t1 kind=implement depends= -->\n\n\
             ## Independent\n<!-- upstroke: id=t3 kind=implement depends= -->\n",
        Some("[routing]\nimplement = { chain = [\"small\"], attempts_per = 2 }\n"),
    );
    let mut opts = options(&repo);
    opts.config_path = Some(repo.join("upstroke.toml"));
    let source = source(
        vec![Effect::AskQuestion, Effect::EditFile],
        vec![ReviewBehavior::Pass],
    );

    let report = run_harness(
        &opts,
        &Harness {
            adapters: &source,
            answers: Some(&AnsweringViaFile { repo: repo.clone() }),
            sleeper: None,
        },
    )
    .expect("run");

    assert_eq!(report.outcome(), RunOutcome::Complete, "{report:?}");
    assert!(committed(&report, "t1"), "the file answer released it");
    assert!(committed(&report, "t3"));
    let answered = report.questions.first().expect("one question");
    assert!(
        matches!(&answered.answer, Some(Answer::Answered { text }) if text.contains("opaque")),
        "the answer is recorded against the question: {answered:?}"
    );
}

struct AnsweringViaFile {
    repo: PathBuf,
}

impl AnswerSource for AnsweringViaFile {
    fn id(&self) -> &'static str {
        "test-file-writer"
    }

    fn resolve(&self, question: &Question) -> Result<Answer, UpstrokeError> {
        let _ = submit_answer(
            &self.repo,
            question.id.as_str(),
            crate::answer::Reply::Text("opaque cursors".to_owned()),
        );
        Ok(Answer::Unanswered)
    }
}

#[test]
fn blocking_propagates_transitively_and_against_plan_order() {
    let (_tree, repo) = temp_engine_repo("blocked");
    seed(
        &repo,
        "## Last\n<!-- upstroke: id=late kind=implement depends=mid -->\n\n\
             ## Middle\n<!-- upstroke: id=mid kind=implement depends=first -->\n\n\
             ## First\n<!-- upstroke: id=first kind=implement depends= -->\n",
        Some(
            "[interaction]\nmode = \"never\"\n\n\
                 [routing]\nimplement = { chain = [\"small\"], attempts_per = 1 }\n",
        ),
    );
    let mut opts = options(&repo);
    opts.config_path = Some(repo.join("upstroke.toml"));
    let source = source(vec![Effect::NoEdit], vec![ReviewBehavior::Pass]);
    let report = run_with(&opts, &source).expect("run");

    assert!(matches!(
        task(&report, "first").status,
        TaskRunStatus::Parked { .. }
    ));
    assert!(
        matches!(&task(&report, "mid").status, TaskRunStatus::Blocked { by } if by == "first"),
        "the direct dependent is blocked: {report:?}"
    );
    assert!(
        matches!(&task(&report, "late").status, TaskRunStatus::Blocked { by } if by == "mid"),
        "and so is its dependent, naming the nearest blocker: {report:?}"
    );
}

#[test]
fn answering_a_blocker_releases_the_chain_behind_it() {
    let (_tree, repo) = temp_engine_repo("unblock");
    seed(
        &repo,
        "## Last\n<!-- upstroke: id=late kind=implement depends=mid -->\n\n\
             ## Middle\n<!-- upstroke: id=mid kind=implement depends=first -->\n\n\
             ## First\n<!-- upstroke: id=first kind=implement depends= -->\n",
        Some(
            "[interaction]\nmode = \"never\"\n\n\
                 [routing]\nimplement = { chain = [\"small\"], attempts_per = 1 }\n",
        ),
    );
    let mut opts = options(&repo);
    opts.config_path = Some(repo.join("upstroke.toml"));
    let source = source(vec![Effect::NoEdit], vec![ReviewBehavior::Pass]);
    let report = run_with(&opts, &source).expect("run");
    let run_id = report.run_id.clone();
    let question = report.questions[0].question.id.to_string();

    submit_answer(
        &repo,
        &question,
        crate::answer::Reply::Text("write src/first.rs".to_owned()),
    )
    .expect("answer");

    let source = fake(Effect::EditFile);
    let resumed = resume_with(&resume_options(&repo, &run_id), &source).expect("resume");
    assert_eq!(resumed.outcome(), RunOutcome::Complete, "{resumed:?}");
    for id in ["first", "mid", "late"] {
        assert!(committed(&resumed, id), "{id} should have run: {resumed:?}");
    }
}

#[test]
fn an_exhausted_pool_and_a_silent_operator_still_terminate() {
    let (_tree, repo) = temp_engine_repo("terminate");
    seed(
        &repo,
        "## One\n<!-- upstroke: id=t1 kind=implement depends= -->\n\n\
             ## Two\n<!-- upstroke: id=t2 kind=implement depends= -->\n\n\
             ## After one\n<!-- upstroke: id=t3 kind=implement depends=t1 -->\n",
        Some("[routing]\nimplement = { chain = [\"small\", \"mid\"], attempts_per = 2 }\n"),
    );
    let mut opts = options(&repo);
    opts.config_path = Some(repo.join("upstroke.toml"));
    opts.max_defers = 2;
    let source = source(vec![Effect::RateLimited], vec![ReviewBehavior::Pass]);
    let answers = CountingAnswers::default();
    let sleeper = RecordingSleeper::default();
    let report = run_harness(
        &opts,
        &Harness {
            adapters: &source,
            answers: Some(&answers),
            sleeper: Some(&sleeper),
        },
    )
    .expect("the run terminates rather than spinning");

    assert_eq!(report.outcome(), RunOutcome::Parked);
    for id in ["t1", "t2"] {
        assert!(
            matches!(task(&report, id).status, TaskRunStatus::Parked { .. }),
            "{id}: {report:?}"
        );
    }
    assert!(matches!(
        task(&report, "t3").status,
        TaskRunStatus::Blocked { .. }
    ));
    assert_eq!(
        answers.count(),
        2,
        "each question is asked exactly once, however many times the loop turns"
    );
    assert!(
        !sleeper.waits().is_empty(),
        "the deferral branch really fired"
    );
    assert!(
        sleeper.waits().len() <= 8,
        "and it was bounded: {:?}",
        sleeper.waits()
    );
}
