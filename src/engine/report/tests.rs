use super::topology::{amendment_row, interrupted_record, quoted};
use super::*;
use crate::events::{self, FailureRecord};
use crate::ir::{Question, QuestionId, QuestionKind, TaskId};
use crate::ladder::FailureOrigin;

fn report() -> RunReport {
    RunReport {
        run_id: "run-1".to_owned(),
        branch: "upstroke/run-1".to_owned(),
        gates: vec!["check".to_owned()],
        gates_from_config: true,
        warnings: Vec::new(),
        tasks: vec![TaskReport {
            id: "t1".to_owned(),
            title: "do the task".to_owned(),
            model: "worker".to_owned(),
            status: TaskRunStatus::Committed {
                sha: "abc123".to_owned(),
            },
            duration: Duration::from_secs(1),
            cost_usd: Some(0.01),
            review_models: vec!["reviewer".to_owned()],
            review_cost_usd: Some(0.02),
            review_cost_incomplete: false,
            session_id: None,
            attempts: vec![AttemptRecord {
                attempt: 1,
                tier: "small".to_owned(),
                model: "worker".to_owned(),
                pool: None,
                resumed: false,
                duration: Duration::from_secs(1),
                cost_usd: Some(0.01),
                reviews: Vec::new(),
                session_id: None,
                usage: None,
                failure: None,
            }],
        }],
        halted_at: None,
        questions: vec![QuestionRecord::open(Question {
            id: QuestionId::from("q-1"),
            kind: QuestionKind::Unblock,
            affected_tasks: vec![TaskId::from("t1")],
            context: "need a decision".to_owned(),
            options: Vec::new(),
        })],
        budget_stop: None,
        total_cost_usd: 0.03,
        pool_drain: vec![PoolDrainRow {
            pool: "worker-pool".to_owned(),
            attempts: 1,
            cost_usd: Some(0.01),
            unpriced: 0,
        }],
        running: false,
        interrupted: false,
        questions_in_log: false,
        unattributed_cost_incomplete: false,
        amendments: Vec::new(),
    }
}

#[test]
fn settled_reports_escape_log_fields_without_inserting_layout_lines() {
    type Field = (&'static str, fn(&mut RunReport, &str));
    let fields: &[Field] = &[
        ("run id", |r, s| r.run_id = s.to_owned()),
        ("branch", |r, s| r.branch = s.to_owned()),
        ("gate", |r, s| r.gates[0] = s.to_owned()),
        ("warning", |r, s| r.warnings.push(s.to_owned())),
        ("task id", |r, s| r.tasks[0].id = s.to_owned()),
        ("title", |r, s| r.tasks[0].title = s.to_owned()),
        ("worker model", |r, s| r.tasks[0].model = s.to_owned()),
        ("review model", |r, s| {
            r.tasks[0].review_models[0] = s.to_owned()
        }),
        ("trail", |r, s| r.tasks[0].attempts[0].tier = s.to_owned()),
        ("commit", |r, s| {
            r.tasks[0].status = TaskRunStatus::Committed { sha: s.to_owned() }
        }),
        ("failed reason", |r, s| {
            r.tasks[0].status = TaskRunStatus::Failed {
                kind: FailureKind::AgentError,
                reason: s.to_owned(),
            }
        }),
        ("parked reason", |r, s| {
            r.tasks[0].status = TaskRunStatus::Parked {
                question: "q-1".to_owned(),
                reason: s.to_owned(),
            }
        }),
        ("parked question", |r, s| {
            r.tasks[0].status = TaskRunStatus::Parked {
                question: s.to_owned(),
                reason: "waiting".to_owned(),
            }
        }),
        ("blocked dependency", |r, s| {
            r.tasks[0].status = TaskRunStatus::Blocked { by: s.to_owned() }
        }),
        ("running tier", |r, s| {
            r.tasks[0].status = TaskRunStatus::Running {
                attempt: 1,
                tier: s.to_owned(),
                model: "worker".to_owned(),
            }
        }),
        ("running model", |r, s| {
            r.tasks[0].status = TaskRunStatus::Running {
                attempt: 1,
                tier: "small".to_owned(),
                model: s.to_owned(),
            }
        }),
        ("question id", |r, s| {
            r.questions[0].question.id = QuestionId::from(s)
        }),
        ("question context", |r, s| {
            r.questions[0].question.context = s.to_owned()
        }),
        ("halted task", |r, s| r.halted_at = Some(s.to_owned())),
        ("pool", |r, s| r.pool_drain[0].pool = s.to_owned()),
        ("budget task", |r, s| {
            r.budget_stop = Some(events::BudgetExceeded {
                budget: events::BudgetKind::Run,
                limit_usd: 1.0,
                spent_usd: 1.0,
                task: s.to_owned(),
            })
        }),
    ];
    for (field, set) in fields {
        let mut ordinary = report();
        set(&mut ordinary, "x[2Jyz");
        let mut hostile = report();
        set(&mut hostile, "x\u{1b}[2Jy\nz\r\t\u{7}");
        let before = serde_json::to_value(&hostile).expect("report serializes");
        let clean = ordinary.render() + &ordinary.render_ledger();
        let rendered = hostile.render() + &hostile.render_ledger();
        assert!(
            rendered.chars().all(|c| c == '\n' || !c.is_control()),
            "{field}: {rendered:?}"
        );
        assert_eq!(
            rendered.lines().count(),
            clean.lines().count(),
            "{field}: {rendered:?}"
        );
        assert!(
            rendered.contains("\\u{1b}[2J"),
            "field was escaped, not dropped: {field}: {rendered:?}"
        );
        assert_eq!(
            serde_json::to_value(&hostile).expect("report still serializes"),
            before
        );
    }
}

#[test]
fn an_agent_stderr_reason_is_visible_without_terminal_controls_in_a_report() {
    let mut report = report();
    report.tasks[0].status = TaskRunStatus::Failed {
        kind: FailureKind::AgentError,
        reason: "agent error (exit Some(1)): x\n\u{1b}[2Jy".to_owned(),
    };
    let rendered = report.render();
    assert!(
        rendered.contains("agent error (exit Some(1)): x \\u{1b}[2Jy"),
        "{rendered:?}"
    );
    assert!(!rendered.contains('\u{1b}'), "{rendered:?}");
    assert_eq!(
        rendered
            .lines()
            .filter(|line| line.contains("FAILED"))
            .count(),
        1
    );
}

#[test]
fn report_layout_keeps_the_budget_resume_command_on_its_own_line() {
    let mut report = report();
    report.budget_stop = Some(events::BudgetExceeded {
        budget: events::BudgetKind::Run,
        limit_usd: 1.0,
        spent_usd: 1.25,
        task: "t1".to_owned(),
    });
    let run_note = RunReport::budget_stop_resume_note(Some(events::BudgetKind::Run))
        .expect("a run-ceiling stop is given a config reminder note");
    let expected =
        format!("continue with:\n    upstroke resume run-1 --budget <usd>\n{run_note}\n");
    let rendered = report.render();
    assert!(rendered.contains(&expected), "{rendered:?}");
    assert!(
        rendered.starts_with(
            "run: run-1\nbranch: upstroke/run-1 (return with: git switch -)\ngates: check [from config]\n"
        ),
        "{rendered:?}"
    );
    let schema_4 = RunReport {
        questions_in_log: true,
        ..report
    }
    .render();
    assert!(schema_4.contains(&expected), "{schema_4:?}");
}

#[test]
fn a_task_ceiling_stop_is_continued_without_the_run_ceiling_flag() {
    let note = "note: a run ceiling given on an earlier command line \
                and a config given to an earlier resume are not kept by this resume; \
                to keep them, give them again on this command";
    let mut report = RunReport {
        questions_in_log: true,
        ..report()
    };
    report.budget_stop = Some(events::BudgetExceeded {
        budget: events::BudgetKind::Task,
        limit_usd: 0.01,
        spent_usd: 0.01,
        task: "t1".to_owned(),
    });
    let rendered = report.render();
    let continued = format!("continue with:\n    upstroke resume run-1\n{note}\n");
    assert!(rendered.contains(&continued), "{rendered:?}");
    let lines: Vec<&str> = rendered.lines().collect();
    let from = lines
        .iter()
        .position(|line| line.ends_with("continue with:"))
        .expect("the render has a `continue with:` line");
    let to = lines
        .iter()
        .skip(from)
        .position(|line| *line == note)
        .map(|after| from + after)
        .expect("the note follows the `continue with:` line");
    let advice = &lines[from..=to];
    assert!(
        !advice.iter().any(|line| line.contains("--budget")),
        "the advice names no run ceiling flag: {advice:?}"
    );
    assert_eq!(
        RunReport::budget_stop_resume_note(Some(events::BudgetKind::Task)),
        Some(note)
    );
    assert_eq!(RunReport::budget_stop_resume_note(None), Some(note));
    assert_eq!(
        RunReport::budget_stop_resume_note(Some(events::BudgetKind::Run)),
        Some(
            "note: a config given to an earlier resume is not kept by this resume; \
             to keep it, give `--config` again on this command"
        )
    );
    assert_eq!(
        RunReport::budget_stop_resume_command("run-1", Some(events::BudgetKind::Run)),
        Some("upstroke resume run-1 --budget <usd>".to_owned())
    );
    assert_eq!(
        RunReport::budget_stop_resume_command("run-1", Some(events::BudgetKind::Task)),
        Some("upstroke resume run-1".to_owned())
    );
    assert_eq!(
        RunReport::budget_stop_resume_command("run-1", None),
        Some("upstroke resume run-1".to_owned())
    );
}

#[test]
fn budget_report_omits_copyable_resume_command_for_non_shell_safe_run_ids() {
    let asked = QuestionRecord::open(Question {
        id: QuestionId::from("q-1"),
        kind: QuestionKind::Unblock,
        affected_tasks: vec![TaskId::from("t1")],
        context: "which widget format".to_owned(),
        options: Vec::new(),
    });
    for bad_id in [
        "review copy",
        "01ABCZT'JR'",
        "trial*",
        "x\u{2028}FORGED\u{2029}y",
    ] {
        assert_eq!(RunReport::budget_resume_command(bad_id), None, "{bad_id:?}");
        assert_eq!(
            RunReport::budget_stop_resume_command(bad_id, Some(events::BudgetKind::Run)),
            None,
            "{bad_id:?}"
        );
        assert_eq!(
            RunReport::budget_stop_resume_command(bad_id, Some(events::BudgetKind::Task)),
            None,
            "{bad_id:?}"
        );
        for budget_kind in [events::BudgetKind::Run, events::BudgetKind::Task] {
            let report = RunReport {
                run_id: bad_id.to_owned(),
                questions: vec![asked.clone()],
                budget_stop: Some(events::BudgetExceeded {
                    budget: budget_kind,
                    limit_usd: 0.05,
                    spent_usd: 0.06,
                    task: "t1".to_owned(),
                }),
                ..report()
            };
            let rendered = report.render();
            assert!(
                !rendered.contains('\u{2028}') && !rendered.contains('\u{2029}'),
                "legacy report must escape Unicode line/paragraph separators for {bad_id:?}:\n{rendered}"
            );
            assert!(
                !rendered.contains(&format!("upstroke resume {bad_id}")),
                "{bad_id:?} must not print an unquoted resume command:\n{rendered}"
            );
            assert!(
                !rendered.contains("on this command"),
                "legacy report must not emit a command note when the command is suppressed for {bad_id:?}:\n{rendered}"
            );
            assert!(
                rendered.contains(&format!(
                    "no copyable resume command printed: run id {bad_id:?} is not shell-safe"
                )),
                "{bad_id:?} should explain why no copyable command was printed:\n{rendered}"
            );
            assert!(
                rendered.contains("before `--`") && rendered.contains("non-cmd.exe"),
                "legacy report should give safe guidance for {bad_id:?}:\n{rendered}"
            );

            let schema_4_rendered = RunReport {
                questions_in_log: true,
                ..report
            }
            .render();
            assert!(
                !schema_4_rendered.contains('\u{2028}') && !schema_4_rendered.contains('\u{2029}'),
                "schema-4 report must escape Unicode line/paragraph separators for {bad_id:?}:\n{schema_4_rendered}"
            );
            assert!(
                !schema_4_rendered.contains(&format!("upstroke resume {bad_id}")),
                "schema-4 report must not print an unquoted resume command for {bad_id:?}:\n{schema_4_rendered}"
            );
            assert!(
                !schema_4_rendered.contains("on this command"),
                "schema-4 report must not emit a command note when the command is suppressed for {bad_id:?}:\n{schema_4_rendered}"
            );
            assert!(
                schema_4_rendered.contains("schema-4 resume refuses non-ULID run ids")
                    && !schema_4_rendered.contains("quote it for your shell"),
                "schema-4 report should explain the ULID restriction for {bad_id:?}:\n{schema_4_rendered}"
            );
        }
    }
}

#[test]
fn a_task_ceiling_stop_is_noted_on_both_legacy_and_schema_4_reports() {
    let note = RunReport::budget_stop_resume_note(Some(events::BudgetKind::Task))
        .expect("a task-ceiling stop is given a note");
    let report = RunReport {
        budget_stop: Some(events::BudgetExceeded {
            budget: events::BudgetKind::Task,
            limit_usd: 0.01,
            spent_usd: 0.01,
            task: "t1".to_owned(),
        }),
        ..report()
    };
    let legacy = report.render();
    let schema_4 = RunReport {
        questions_in_log: true,
        ..report
    }
    .render();
    let noted = format!("continue with:\n    upstroke resume run-1\n{note}\n");
    assert!(legacy.contains(&noted), "{legacy:?}");
    assert!(schema_4.contains(&noted), "{schema_4:?}");
}

/// PR12-REG6-TOPOLOGY-RETURN-HINT. A schema-1..3 run checks its branch out (`create_branch`
/// when it starts, `switch_branch` when it resumes), so its summary says how to go back; a
/// schema-4 run integrates onto its branch through refs and leaves the operator's checkout
/// where it was (DESIGN §14), so its summary, which `from_topology` builds, names the branch
/// and no way back from a switch that never happened.
#[test]
fn only_a_run_that_switched_the_checkout_says_how_to_return_from_its_branch() {
    use crate::engine::topology::settle::tests::started;

    let topology = RunReport::from_topology(&started(), &[], Vec::new());
    assert!(
        topology.branch.starts_with("upstroke/run-"),
        "the premise: the projection names the run's branch: {topology:#?}"
    );
    let rendered = topology.render();
    assert_eq!(
        rendered.lines().nth(1),
        Some(format!("branch: {}", topology.branch).as_str()),
        "{rendered:?}"
    );
    assert!(
        !rendered.contains("return with") && !rendered.contains("git switch"),
        "{rendered:?}"
    );

    let legacy = report().render();
    assert_eq!(
        legacy.lines().nth(1),
        Some("branch: upstroke/run-1 (return with: git switch -)"),
        "a legacy run's summary keeps its instruction: {legacy:?}"
    );
}

/// A schema-1..3 run writes a payload file for each question and its summary
/// points at the directory; a schema-4 run keeps its questions in its log and
/// writes no such file, so its summary says how to reach one instead of naming
/// a directory that is not there (found by brief 3's S9 witness, V129 case E).
#[test]
fn open_questions_are_pointed_at_where_their_run_keeps_them() {
    let asked = QuestionRecord::open(Question {
        id: QuestionId::from("q-1"),
        kind: QuestionKind::Unblock,
        affected_tasks: vec![TaskId::from("t1")],
        context: "which widget format".to_owned(),
        options: Vec::new(),
    });
    let legacy = RunReport {
        questions: vec![asked.clone()],
        ..report()
    }
    .render();
    assert!(legacy.contains("open questions (1):"), "{legacy}");
    assert!(legacy.contains("  payloads: "), "{legacy}");
    assert!(
        !legacy.contains("upstroke answer <question id>"),
        "{legacy}"
    );

    let in_log = RunReport {
        questions: vec![asked],
        questions_in_log: true,
        ..report()
    }
    .render();
    assert!(in_log.contains("open questions (1):"), "{in_log}");
    assert!(!in_log.contains("payloads:"), "{in_log}");
    assert!(
        in_log.contains("`upstroke answer <question id>` shows and answers it"),
        "{in_log}"
    );
}

#[test]
fn a_schema_4_report_keeps_each_interrupted_attempt_with_its_own_start_and_unknown_spend() {
    use crate::engine::topology::settle::tests::{
        ALEPH, BET, binding, ev, label, record_failing, started,
    };
    use crate::topology::events::{
        AttemptFinished4, AttemptInterrupted4, AttemptNumber, AttemptSettlement, AttemptStarted4,
        GenerationId, LeaseDisposition, SettlementTransition, TopologyEventBody,
    };
    use crate::topology::registry::TaskKey;

    let fold = started();
    let start = |key: TaskKey, generation: u32, model: &str| {
        let mut bound = binding(&fold, key, 0);
        bound.model = model.to_owned();
        ev(TopologyEventBody::AttemptStarted {
            data: AttemptStarted4 {
                key,
                generation: GenerationId(generation),
                attempt: AttemptNumber(1),
                rung: 0,
                binding: bound,
                pool: Some(format!("{}-pool", label(key))),
                resume_session: None,
                materialization_observed: None,
            },
        })
    };
    let interrupted = |key: TaskKey, generation: u32| {
        ev(TopologyEventBody::AttemptInterrupted {
            data: AttemptInterrupted4 {
                key,
                generation: GenerationId(generation),
                attempt: AttemptNumber(1),
                lease: LeaseDisposition::PredictedReleased,
                detail: format!("{} was in flight when its coordinator died", label(key)),
            },
        })
    };
    let finished = ev(TopologyEventBody::AttemptFinished {
        data: Box::new(AttemptFinished4 {
            key: ALEPH,
            generation: GenerationId(1),
            attempt: AttemptNumber(1),
            record: Box::new(record_failing(
                1,
                Some(0.5),
                Some((FailureKind::GateFailed, FailureOrigin::Worker)),
            )),
            settlement: AttemptSettlement::Closed {
                transition: SettlementTransition::Retry,
                lease: LeaseDisposition::PredictedReleased,
            },
        }),
    });
    let events = vec![
        start(ALEPH, 0, "aleph-first"),
        start(BET, 0, "bet-first"),
        interrupted(BET, 0),
        interrupted(ALEPH, 0),
        start(ALEPH, 1, "aleph-second"),
        finished,
    ];

    let report = RunReport::from_topology(&fold, &events, Vec::new());
    let row = |key: TaskKey| {
        report
            .tasks
            .iter()
            .find(|task| task.id == label(key))
            .unwrap_or_else(|| panic!("a row for {}: {report:#?}", label(key)))
    };
    let shape = |record: &AttemptRecord| {
        (
            record.model.clone(),
            record.pool.clone(),
            record.cost_usd,
            record.failure.as_ref().map(|failure| failure.kind),
        )
    };
    assert_eq!(
        row(ALEPH).attempts.iter().map(shape).collect::<Vec<_>>(),
        [
            (
                "aleph-first".to_owned(),
                Some("aleph-pool".to_owned()),
                None,
                Some(FailureKind::Interrupted)
            ),
            (
                "aleph-Mid-model".to_owned(),
                None,
                Some(0.5),
                Some(FailureKind::GateFailed)
            ),
        ],
        "the interrupted attempt is kept once, in log order, with its own start's model and pool"
    );
    assert_eq!(
        row(BET).attempts.iter().map(shape).collect::<Vec<_>>(),
        [(
            "bet-first".to_owned(),
            Some("bet-pool".to_owned()),
            None,
            Some(FailureKind::Interrupted)
        )],
        "each task keeps its own interrupted attempt"
    );
    assert!(
        row(ALEPH).cost_incomplete() && row(BET).cost_incomplete(),
        "{report:#?}"
    );
    assert!(
        (report.total_cost_usd - 0.5).abs() < f64::EPSILON,
        "no price is invented for an interrupted attempt: {}",
        report.total_cost_usd
    );
    assert!(report.total_is_floor(), "{report:#?}");
    assert!(
        report.warnings.is_empty(),
        "every interrupted attempt has its start: {:?}",
        report.warnings
    );
    assert_eq!(
        report
            .pool_drain
            .iter()
            .map(|row| (row.pool.as_str(), row.attempts, row.cost_usd, row.unpriced))
            .collect::<Vec<_>>(),
        [("aleph-pool", 1, None, 1), ("bet-pool", 1, None, 1)],
        "each interrupted attempt drains its pool by an unpriced attempt"
    );

    let orphan = RunReport::from_topology(&fold, &[interrupted(BET, 3)], Vec::new());
    let kept = orphan
        .tasks
        .iter()
        .find(|task| task.id == label(BET))
        .map(|task| task.attempts.as_slice());
    assert!(
        matches!(kept, Some([record]) if record.model.is_empty() && record.cost_usd.is_none()),
        "an interrupted settlement with no start is still kept, naming nothing it lacks: \
         {orphan:#?}"
    );
    assert!(orphan.total_is_floor(), "{orphan:#?}");
    assert!(
        orphan
            .warnings
            .iter()
            .any(|warning| warning.contains("without recording its start")),
        "{:?}",
        orphan.warnings
    );
}

/// The log of aleph's one attempt up to its charge, the fold that applied it, and the
/// interruption that settles the attempt. The charge holds the worker's price and the first
/// review.
fn charged_attempt() -> (
    crate::topology::fold::TopologyFold,
    Vec<crate::topology::events::TopologyEvent>,
    crate::topology::events::TopologyEvent,
) {
    charged_attempt_in(
        crate::engine::topology::settle::tests::started(),
        Some(0.5),
        vec![passed_review()],
    )
}

fn passed_review() -> events::ReviewRecord {
    events::ReviewRecord {
        pass: "review".to_owned(),
        agent: "reviewer".to_owned(),
        model: "reviewer-model".to_owned(),
        adapter: None,
        preflight_cli_version: None,
        effort: None,
        pool: Some("reviewer-pool".to_owned()),
        cost_usd: Some(0.25),
        outcome: events::ReviewPassOutcome::Passed,
    }
}

/// [`charged_attempt`] in the started run `fold` holds, with a charge of `cost_usd` and
/// `reviews`.
fn charged_attempt_in(
    mut fold: crate::topology::fold::TopologyFold,
    cost_usd: Option<f64>,
    reviews: Vec<events::ReviewRecord>,
) -> (
    crate::topology::fold::TopologyFold,
    Vec<crate::topology::events::TopologyEvent>,
    crate::topology::events::TopologyEvent,
) {
    use crate::engine::topology::settle::tests::{ALEPH, apply, attempt_started, dispatch, ev};
    use crate::topology::events::{
        AttemptCharged, AttemptInterrupted4, AttemptNumber, GenerationId, LeaseDisposition,
        TopologyEventBody,
    };

    let mut start = attempt_started(&fold, ALEPH, 0, 1);
    if let TopologyEventBody::AttemptStarted { data } = &mut start.body {
        data.pool = Some("aleph-pool".to_owned());
    }
    let charge = ev(TopologyEventBody::AttemptCharged {
        data: AttemptCharged {
            key: ALEPH,
            generation: GenerationId(0),
            attempt: AttemptNumber(1),
            cost_usd,
            reviews,
        },
    });
    let log = vec![dispatch(ALEPH, 0), start, charge];
    for event in &log {
        apply(&mut fold, event);
    }
    let interruption = ev(TopologyEventBody::AttemptInterrupted {
        data: AttemptInterrupted4 {
            key: ALEPH,
            generation: GenerationId(0),
            attempt: AttemptNumber(1),
            lease: LeaseDisposition::PredictedReleased,
            detail: "its judgement failed".to_owned(),
        },
    });
    (fold, log, interruption)
}

fn assert_counts_the_charge_once_as_a_lower_bound(report: &RunReport) {
    use crate::engine::topology::settle::tests::{ALEPH, label};

    let task = report
        .tasks
        .iter()
        .find(|task| task.id == label(ALEPH))
        .unwrap_or_else(|| panic!("a row for aleph: {report:#?}"));
    let [record] = task.attempts.as_slice() else {
        panic!("the attempt is held once: {report:#?}");
    };
    assert_eq!(
        (
            record.cost_usd,
            record.review_cost_usd(),
            record.review_cost_incomplete(),
            record.duration,
            record.failure.as_ref().map(|failure| failure.kind),
        ),
        (
            Some(0.5),
            Some(0.25),
            false,
            Duration::ZERO,
            Some(FailureKind::Interrupted)
        ),
        "every part of the record has a price, and it is still an interrupted attempt"
    );
    assert_eq!(
        (task.cost_usd, task.review_cost_usd),
        (Some(0.5), Some(0.25)),
        "{report:#?}"
    );
    assert!(
        (report.total_cost_usd - 0.75).abs() < f64::EPSILON,
        "the total is the known price: {}",
        report.total_cost_usd
    );
    assert!(
        !task.cost_incomplete() && report.total_is_floor(),
        "the worker's price is complete, and what the attempt spent beyond its charge is unknown: \
         {report:#?}"
    );
    assert!(
        task.review_cost_incomplete,
        "a review that is not in the charge may have cost something: {report:#?}"
    );
    assert!(
        report.warnings.is_empty(),
        "the total is the log's, and the attempt has its start: {:?}",
        report.warnings
    );
    assert_eq!(
        report
            .pool_drain
            .iter()
            .map(|row| (row.pool.as_str(), row.attempts, row.cost_usd, row.unpriced))
            .collect::<Vec<_>>(),
        [
            ("aleph-pool", 1, Some(0.5), 0),
            ("reviewer-pool", 1, Some(0.25), 0)
        ],
        "each pool is drained once, with its price"
    );
}

#[test]
fn a_schema_4_report_shows_an_interrupted_attempts_charge_and_keeps_a_lower_bound() {
    let (mut fold, mut log, interruption) = charged_attempt();
    crate::engine::topology::settle::tests::apply(&mut fold, &interruption);
    log.push(interruption);

    let report = RunReport::from_topology(&fold, &log, Vec::new());
    assert_counts_the_charge_once_as_a_lower_bound(&report);
}

#[test]
fn a_schema_4_report_counts_a_charge_whose_interruption_is_not_written_yet() {
    let (mut fold, mut log, interruption) = charged_attempt();
    let report = RunReport::from_topology(&fold, &log, Vec::new());
    assert_counts_the_charge_once_as_a_lower_bound(&report);

    crate::engine::topology::settle::tests::apply(&mut fold, &interruption);
    log.push(interruption);
    let settled = RunReport::from_topology(&fold, &log, Vec::new());
    assert_counts_the_charge_once_as_a_lower_bound(&settled);
}

/// Aleph's worker, review and total columns in a printed ledger.
fn ledger_prices(ledger: &str) -> [&str; 3] {
    use crate::engine::topology::settle::tests::{ALEPH, label};

    let cells: Vec<&str> = ledger
        .lines()
        .map(|line| line.split_whitespace().collect::<Vec<_>>())
        .find(|cells| cells.first() == Some(&label(ALEPH)))
        .unwrap_or_else(|| panic!("a row for aleph:\n{ledger}"));
    let [.., worker, review, total] = *cells.as_slice() else {
        panic!("aleph's row has its three prices:\n{ledger}");
    };
    [worker, review, total]
}

#[test]
fn a_schema_4_report_marks_the_reviews_of_a_charged_attempt_and_not_its_priced_worker() {
    use crate::engine::topology::settle::tests::{
        ALEPH, apply, attempt_started, dispatch, ev, finished, settle_into, started,
    };
    use crate::topology::events::TopologyEventBody;

    let assert_prices = |fold: &crate::topology::fold::TopologyFold,
                         log: &[crate::topology::events::TopologyEvent],
                         prices: [&str; 3],
                         case: &str| {
        let report = RunReport::from_topology(fold, log, Vec::new());
        let ledger = report.render_ledger();
        assert_eq!(ledger_prices(&ledger), prices, "{case}:\n{ledger}");
        assert!(report.total_is_floor(), "{case}: {report:#?}");
        assert!(report.warnings.is_empty(), "{case}: {:?}", report.warnings);
    };

    let (mut fold, mut log, interruption) = charged_attempt();
    let prices = ["$0.5000", "$0.2500?", "$0.7500?"];
    assert_prices(&fold, &log, prices, "a priced worker, not interrupted yet");
    apply(&mut fold, &interruption);
    log.push(interruption);
    assert_prices(&fold, &log, prices, "a priced worker, interrupted");

    // A column with no price at all prints a dash, which takes no mark.
    let (mut fold, mut log, interruption) =
        charged_attempt_in(started(), None, vec![passed_review()]);
    let prices = ["—", "$0.2500?", "$0.2500?"];
    assert_prices(
        &fold,
        &log,
        prices,
        "an unpriced worker, not interrupted yet",
    );
    apply(&mut fold, &interruption);
    log.push(interruption);
    assert_prices(&fold, &log, prices, "an unpriced worker, interrupted");

    // The task's next attempt has a worker's price of 0.50 and no review.
    for event in [dispatch(ALEPH, 1), attempt_started(&fold, ALEPH, 1, 1)] {
        apply(&mut fold, &event);
        log.push(event);
    }
    let settled = settle_into(
        &mut fold,
        &finished(ALEPH, 1, 1, crate::ladder::Next::Escalate),
    );
    log.push(ev(TopologyEventBody::AttemptFinished {
        data: Box::new(settled),
    }));
    assert_prices(
        &fold,
        &log,
        ["$0.5000?", "$0.2500?", "$0.7500?"],
        "an unpriced worker, and a later attempt's price",
    );
}

/// The fixture's run, started with its reviews disabled.
fn started_without_reviews() -> crate::topology::fold::TopologyFold {
    use crate::engine::topology::settle::tests::{apply, ev, inputs, plan, run_started};
    use crate::topology::events::TopologyEventBody;
    use crate::topology::registry::TaskRegistry;

    let mut run = run_started();
    run.reviews = crate::review::ReviewPlan::default();
    run.registry_digest =
        TaskRegistry::originals_with_agents(&plan(), &run.registry_record(), &run.probed_agents)
            .expect("the run without reviews derives a registry")
            .digest();
    let mut fold = crate::topology::fold::TopologyFold::new(inputs());
    apply(
        &mut fold,
        &ev(TopologyEventBody::RunStarted {
            data: Box::new(run),
        }),
    );
    fold
}

#[test]
fn a_schema_4_report_marks_nothing_for_a_charged_attempt_of_a_task_without_reviews() {
    use crate::engine::topology::settle::tests::{ALEPH, apply};

    let (mut fold, mut log, interruption) =
        charged_attempt_in(started_without_reviews(), Some(0.5), Vec::new());
    assert!(
        fold.registry()
            .and_then(|registry| registry.get(ALEPH))
            .is_some_and(|entry| !entry.reviews.enabled),
        "the premise: aleph's registry entry has its reviews disabled"
    );
    let assert_unmarked = |report: &RunReport, case: &str| {
        let ledger = report.render_ledger();
        assert_eq!(
            ledger_prices(&ledger),
            ["$0.5000", "—", "$0.5000"],
            "{case}:\n{ledger}"
        );
        assert!(
            ledger.contains("  total $0.5000 (api-equivalent"),
            "{case}: the run's total has no mark:\n{ledger}"
        );
        assert!(!report.total_is_floor(), "{case}: {report:#?}");
        assert!(
            report
                .tasks
                .iter()
                .all(|task| !task.cost_incomplete() && !task.review_cost_incomplete),
            "{case}: {report:#?}"
        );
        assert!(report.warnings.is_empty(), "{case}: {:?}", report.warnings);
    };

    assert_unmarked(
        &RunReport::from_topology(&fold, &log, Vec::new()),
        "not interrupted yet",
    );
    apply(&mut fold, &interruption);
    log.push(interruption);
    assert_unmarked(
        &RunReport::from_topology(&fold, &log, Vec::new()),
        "interrupted",
    );
}

/// The passes of the charge that ends `log`.
fn charged_passes(
    log: &mut [crate::topology::events::TopologyEvent],
) -> &mut Vec<events::ReviewRecord> {
    use crate::topology::events::TopologyEventBody;

    match log.last_mut().map(|event| &mut event.body) {
        Some(TopologyEventBody::AttemptCharged { data }) => &mut data.reviews,
        other => panic!("the log ends in its attempt's charge: {other:?}"),
    }
}

/// A task's review price, and whether it is incomplete.
type ReviewPrice = (Option<f64>, bool);

/// The attempts, the price and the unpriced count of a pool's row.
type PoolDraw = (u32, Option<f64>, u32);

/// Aleph's review price, and the row of the reviewer's pool.
fn review_price_and_reviewer_pool(report: &RunReport) -> (ReviewPrice, Option<PoolDraw>) {
    use crate::engine::topology::settle::tests::{ALEPH, label};

    let task = report
        .tasks
        .iter()
        .find(|task| task.id == label(ALEPH))
        .unwrap_or_else(|| panic!("a row for aleph: {report:#?}"));
    let pool = report
        .pool_drain
        .iter()
        .find(|row| row.pool == "reviewer-pool")
        .map(|row| (row.attempts, row.cost_usd, row.unpriced));
    ((task.review_cost_usd, task.review_cost_incomplete), pool)
}

#[test]
fn a_schema_4_report_marks_the_price_of_a_review_that_was_cut_off_as_a_lower_bound() {
    use crate::engine::topology::settle::tests::{ALEPH, apply, ev, label, sha, started};
    use crate::topology::events::{
        CandidateRef, GenerationId, GitRef, MergeVerificationCharged, MergeVerificationInterrupted,
        MergeVerificationStarted, SequenceId, TopologyEventBody, VerificationBasis,
    };

    let assert_marked = |report: &RunReport, case: &str| {
        assert_eq!(
            review_price_and_reviewer_pool(report),
            ((Some(0.25), true), Some((1, Some(0.25), 1))),
            "{case}: the known price stays, marked for the task and for the pool: {report:#?}"
        );
        assert!(report.total_is_floor(), "{case}: {report:#?}");
        assert!(report.warnings.is_empty(), "{case}: {:?}", report.warnings);
        let ledger = report.render_ledger();
        let review = ledger
            .lines()
            .find(|line| line.split_whitespace().next() == Some(label(ALEPH)))
            .and_then(|line| line.split_whitespace().rev().nth(1));
        assert_eq!(
            review,
            Some("$0.2500?"),
            "{case}: aleph's review column:\n{ledger}"
        );
        assert!(
            ledger
                .lines()
                .any(|line| line.trim() == "reviewer-pool: 1 attempt(s), $0.2500?"),
            "{case}: the pool's row:\n{ledger}"
        );
    };

    let (mut fold, mut log, interruption) = charged_attempt();
    for pass in charged_passes(&mut log) {
        pass.outcome = events::ReviewPassOutcome::Unavailable;
    }
    let passes = charged_passes(&mut log).clone();
    assert_marked(
        &RunReport::from_topology(&fold, &log, Vec::new()),
        "an attempt's charge",
    );
    apply(&mut fold, &interruption);
    log.push(interruption);
    assert_marked(
        &RunReport::from_topology(&fold, &log, Vec::new()),
        "an interrupted attempt's charge",
    );

    let mut log = vec![
        ev(TopologyEventBody::MergeVerificationStarted {
            data: MergeVerificationStarted {
                sequence: SequenceId(1),
                candidate: CandidateRef {
                    key: ALEPH,
                    generation: GenerationId(0),
                    commit_sha: sha("candidate"),
                    candidate_ref: GitRef("refs/upstroke/settle/candidate".to_owned()),
                },
                basis: VerificationBasis::StaleClean {
                    prepared_ref: GitRef("refs/upstroke/settle/prepared/1".to_owned()),
                },
                expected_head: sha("head"),
                proposed_sha: sha("proposal"),
            },
        }),
        ev(TopologyEventBody::MergeVerificationCharged {
            data: MergeVerificationCharged {
                sequence: SequenceId(1),
                reviews: passes,
            },
        }),
    ];
    assert_marked(
        &RunReport::from_topology(&started(), &log, Vec::new()),
        "a merge verification's charge",
    );
    log.push(ev(TopologyEventBody::MergeVerificationInterrupted {
        data: MergeVerificationInterrupted {
            sequence: SequenceId(1),
            detail: "its judgement failed".to_owned(),
        },
    }));
    assert_marked(
        &RunReport::from_topology(&started(), &log, Vec::new()),
        "an interrupted merge verification's charge",
    );
}

#[test]
fn a_schema_4_report_takes_only_the_priced_last_pass_of_a_charge_for_a_review_that_was_cut_off() {
    use crate::engine::topology::settle::tests::{ALEPH, ev, record_failing};
    use crate::topology::events::{
        AttemptFinished4, AttemptNumber, AttemptSettlement, GenerationId, LeaseDisposition,
        SettlementTransition, TopologyEventBody,
    };

    let (fold, mut log, _) = charged_attempt();
    let passed = charged_passes(&mut log).remove(0);
    let unavailable = events::ReviewRecord {
        outcome: events::ReviewPassOutcome::Unavailable,
        ..passed.clone()
    };
    let unpriced = events::ReviewRecord {
        cost_usd: None,
        ..unavailable.clone()
    };

    *charged_passes(&mut log) = vec![unavailable.clone(), passed];
    assert_eq!(
        review_price_and_reviewer_pool(&RunReport::from_topology(&fold, &log, Vec::new())),
        ((Some(0.5), true), Some((2, Some(0.5), 0))),
        "a pass with another after it had ended, so the pool has no unpriced draw; the charge \
         alone marks the reviews' price"
    );

    *charged_passes(&mut log) = vec![unpriced];
    assert_eq!(
        review_price_and_reviewer_pool(&RunReport::from_topology(&fold, &log, Vec::new())),
        ((None, true), Some((1, None, 1))),
        "a pass without a price is counted as unpriced once"
    );

    let mut record = record_failing(
        1,
        Some(0.5),
        Some((FailureKind::ReviewUnavailable, FailureOrigin::Reviewer)),
    );
    record.reviews = vec![unavailable];
    log.pop();
    log.push(ev(TopologyEventBody::AttemptFinished {
        data: Box::new(AttemptFinished4 {
            key: ALEPH,
            generation: GenerationId(0),
            attempt: AttemptNumber(1),
            record: Box::new(record),
            settlement: AttemptSettlement::Closed {
                transition: SettlementTransition::Retry,
                lease: LeaseDisposition::PredictedReleased,
            },
        }),
    }));
    assert_eq!(
        review_price_and_reviewer_pool(&RunReport::from_topology(&fold, &log, Vec::new())),
        ((Some(0.25), false), Some((1, Some(0.25), 0))),
        "a settled attempt's pass had ended"
    );
}

/// The log of aleph's attempt, still running when its repair parks on a question, the fold that
/// applied it, and the declined answer that fails their lineage.
fn running_attempt_beside_a_parked_sibling() -> (
    crate::topology::fold::TopologyFold,
    Vec<crate::topology::events::TopologyEvent>,
    crate::topology::events::TopologyEvent,
) {
    use crate::engine::topology::settle::tests::{
        ALEPH, apply, attempt_started, dispatch, ev, question_for, record_failing, sha, started,
    };
    use crate::topology::events::{
        Answer4, AttemptFinished4, AttemptNumber, AttemptSettlement, CandidateRef, FrozenSpawn,
        GenerationId, GitRef, LeaseDisposition, LeaseGrant, Materialization, QuestionAnswered4,
        SettlementTransition, SpawnAdmission, TaskDispatched, TaskSpawned, TopologyEventBody,
    };
    use crate::topology::registry::{Lineage, Origin, TaskKey, repair_display_id};

    const REPAIR: TaskKey = TaskKey(3);

    let mut fold = started();
    let mut log = Vec::new();
    let mut record = |fold: &mut crate::topology::fold::TopologyFold, event| {
        apply(fold, &event);
        log.push(event);
    };

    record(&mut fold, dispatch(ALEPH, 0));
    let mut start = attempt_started(&fold, ALEPH, 0, 1);
    if let TopologyEventBody::AttemptStarted { data } = &mut start.body {
        data.pool = Some("aleph-pool".to_owned());
    }
    record(&mut fold, start);

    let mut entry = fold
        .registry()
        .and_then(|registry| registry.get(ALEPH))
        .expect("aleph is registered")
        .clone();
    entry.key = REPAIR;
    entry.display_id = TaskId::from(repair_display_id(1, &entry.display_id).as_str());
    entry.origin = Origin::MergeRepair;
    entry.lineage = Some(Lineage {
        root: ALEPH,
        parent: ALEPH,
        index: 1,
    });
    record(
        &mut fold,
        ev(TopologyEventBody::TaskSpawned {
            data: Box::new(TaskSpawned {
                spawn: FrozenSpawn {
                    key: REPAIR,
                    entry,
                    admission: SpawnAdmission::Runnable,
                },
            }),
        }),
    );
    record(
        &mut fold,
        ev(TopologyEventBody::TaskDispatched {
            data: TaskDispatched {
                key: REPAIR,
                generation: GenerationId(0),
                base_sha: sha("base"),
                worktree_path: "/tmp/settle/repair".to_owned(),
                lease: LeaseGrant::InheritedLineage { root: ALEPH },
                source_candidate: Some(CandidateRef {
                    key: ALEPH,
                    generation: GenerationId(0),
                    commit_sha: sha("source"),
                    candidate_ref: GitRef("refs/upstroke/settle/source".to_owned()),
                }),
            },
        }),
    );
    let mut start = attempt_started(&fold, REPAIR, 0, 1);
    if let TopologyEventBody::AttemptStarted { data } = &mut start.body {
        data.materialization_observed = Some(Materialization::Clean);
    }
    record(&mut fold, start);
    let question = question_for(REPAIR);
    let decline = ev(TopologyEventBody::QuestionAnswered {
        data: QuestionAnswered4 {
            key: REPAIR,
            question: question.id.clone(),
            answer: Answer4::Declined {
                decline_halts_run: false,
            },
            via: "upstroke answer".to_owned(),
            text: None,
        },
    });
    record(
        &mut fold,
        ev(TopologyEventBody::AttemptFinished {
            data: Box::new(AttemptFinished4 {
                key: REPAIR,
                generation: GenerationId(0),
                attempt: AttemptNumber(1),
                record: Box::new(record_failing(
                    1,
                    Some(0.5),
                    Some((FailureKind::NeedsHuman, FailureOrigin::Worker)),
                )),
                settlement: AttemptSettlement::Closed {
                    transition: SettlementTransition::Parked { question },
                    lease: LeaseDisposition::LineageHeld,
                },
            }),
        }),
    );
    (fold, log, decline)
}

#[test]
fn a_schema_4_report_counts_an_attempt_whose_lineage_failed_while_it_ran() {
    use crate::engine::topology::settle::tests::{ALEPH, apply, label};

    let (mut fold, mut log, decline) = running_attempt_beside_a_parked_sibling();
    let rows = |report: &RunReport| -> Vec<(String, Vec<AttemptRecord>)> {
        report
            .tasks
            .iter()
            .filter(|task| !task.attempts.is_empty())
            .map(|task| (task.id.clone(), task.attempts.clone()))
            .collect()
    };

    let running = RunReport::from_topology(&fold, &log, Vec::new());
    let before = rows(&running);
    let [(repair, settled)] = before.as_slice() else {
        panic!("only the sibling's settled attempt has a row while aleph's runs: {running:#?}");
    };
    assert_ne!(repair, label(ALEPH));
    assert_eq!(settled.len(), 1, "{running:#?}");
    assert!(
        !running.total_is_floor() && running.pool_drain.is_empty(),
        "a running attempt is not in the total yet: {running:#?}"
    );

    apply(&mut fold, &decline);
    log.push(decline);
    let report = RunReport::from_topology(&fold, &log, Vec::new());
    let after = rows(&report);
    let [(aleph, cancelled), sibling] = after.as_slice() else {
        panic!("aleph's attempt has a row beside its sibling's: {report:#?}");
    };
    assert_eq!(aleph, label(ALEPH));
    assert_eq!(
        sibling, &before[0],
        "a settled attempt keeps the one row its settlement made"
    );
    let [record] = cancelled.as_slice() else {
        panic!("the attempt is held once: {report:#?}");
    };
    assert_eq!(
        (
            record.attempt,
            record.model.as_str(),
            record.pool.as_deref(),
            record.cost_usd,
            record.reviews.len(),
            record.failure.as_ref().map(|failure| failure.kind),
        ),
        (
            1,
            "aleph-mid-model",
            Some("aleph-pool"),
            None,
            0,
            Some(FailureKind::Interrupted)
        ),
        "the row is its start's, with no price and no review"
    );
    assert!(
        record.failure.as_ref().is_some_and(|failure| {
            failure.reason.contains("lineage failed while it ran")
                && failure.reason.contains("unknown")
        }),
        "the row says why it has no price: {record:#?}"
    );
    assert!(report.total_is_floor(), "{report:#?}");
    assert!(
        (report.total_cost_usd - 0.5).abs() < f64::EPSILON,
        "no price is invented for the attempt: {}",
        report.total_cost_usd
    );
    assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    assert_eq!(
        report
            .pool_drain
            .iter()
            .map(|row| (row.pool.as_str(), row.attempts, row.cost_usd, row.unpriced))
            .collect::<Vec<_>>(),
        [("aleph-pool", 1, None, 1)],
        "its pool is drained once, by an unpriced attempt"
    );
}

#[test]
fn a_schema_4_report_warns_of_started_work_only_when_a_wide_run_stopped_at_a_budget() {
    use crate::engine::topology::settle::tests::{ALEPH, apply, ev, inputs, run_started};
    use crate::topology::events::{BudgetExceeded4, Epoch, TopologyEventBody};
    use crate::topology::fold::TopologyFold;

    const WARNING: &str = "the budget stop did not cut off work already started: with \
                           `max_parallel` above one, that work, its later review passes and \
                           re-asks included, can take this run's total above what had been spent \
                           at the stop, by an amount not known then";
    let warnings = |max_parallel: u32, stop: Option<events::BudgetKind>| {
        let mut run = run_started();
        run.limits.max_parallel = max_parallel;
        let mut log = vec![ev(TopologyEventBody::RunStarted {
            data: Box::new(run),
        })];
        log.extend(stop.map(|budget| {
            ev(TopologyEventBody::BudgetExceeded {
                data: BudgetExceeded4 {
                    epoch: Epoch(0),
                    budget,
                    limit_usd: 1.0,
                    spent_usd: 1.5,
                    key: Some(ALEPH),
                },
            })
        }));
        let mut fold = TopologyFold::new(inputs());
        for event in &log {
            apply(&mut fold, event);
        }
        RunReport::from_topology(&fold, &log, Vec::new()).warnings
    };

    for budget in [events::BudgetKind::Run, events::BudgetKind::Task] {
        assert_eq!(warnings(2, Some(budget)), [WARNING], "{budget:?}");
        assert!(
            warnings(1, Some(budget)).is_empty(),
            "one task at a time leaves no other work started: {budget:?}"
        );
    }
    for max_parallel in [1, 2] {
        assert!(
            warnings(max_parallel, None).is_empty(),
            "no budget stopped this run: {max_parallel}"
        );
    }
}

#[test]
fn an_interrupted_attempts_record_comes_from_the_one_record_builder_and_names_nothing_it_lacks() {
    use crate::engine::topology::settle::tests::{ALEPH, binding, started};
    use crate::topology::events::{
        AttemptInterrupted4, AttemptNumber, AttemptStarted4, GenerationId, LeaseDisposition,
        SessionId,
    };

    let fold = started();
    let mut bound = binding(&fold, ALEPH, 0);
    bound.tier = crate::ir::Tier::Frontier;
    bound.model = "aleph-resumed-model".to_owned();
    let start = AttemptStarted4 {
        key: ALEPH,
        generation: GenerationId(2),
        attempt: AttemptNumber(3),
        rung: 0,
        binding: bound,
        pool: Some("aleph-pool".to_owned()),
        resume_session: Some(SessionId("aleph-session".to_owned())),
        materialization_observed: None,
    };
    let interrupted = AttemptInterrupted4 {
        key: ALEPH,
        generation: GenerationId(2),
        attempt: AttemptNumber(3),
        lease: LeaseDisposition::PredictedReleased,
        detail: "aleph was in flight when its coordinator died".to_owned(),
    };
    let failure = Some(FailureRecord {
        kind: FailureKind::Interrupted,
        origin: FailureOrigin::Worker,
        reason: "aleph was in flight when its coordinator died".to_owned(),
        detail: None,
    });

    assert_eq!(
        interrupted_record(&interrupted, Some(&start)),
        AttemptRecord {
            attempt: 3,
            tier: "frontier".to_owned(),
            model: "aleph-resumed-model".to_owned(),
            pool: Some("aleph-pool".to_owned()),
            resumed: true,
            duration: Duration::ZERO,
            cost_usd: None,
            reviews: Vec::new(),
            session_id: None,
            usage: None,
            failure: failure.clone(),
        },
        "the start's tier, model, pool and resumption are kept, and no spend is invented"
    );
    assert_eq!(
        interrupted_record(&interrupted, None),
        AttemptRecord {
            attempt: 3,
            tier: String::new(),
            model: String::new(),
            pool: None,
            resumed: false,
            duration: Duration::ZERO,
            cost_usd: None,
            reviews: Vec::new(),
            session_id: None,
            usage: None,
            failure,
        },
        "with no start the record names no tier or model the log does not hold"
    );
}

#[test]
fn a_legacy_report_says_which_task_position_its_plan_does_not_hold_and_reports_the_rest() {
    let plan = crate::engine::topology::settle::tests::plan();
    let beyond = plan.tasks.len() + 4;
    let mut state = RunState::new(plan.tasks.iter().map(|task| task.id.to_string()).collect());
    state.order = vec![beyond, 0];
    let report = build_report(
        ReportHeader {
            run_id: "run-1",
            branch: "upstroke/run-1",
            gates: Vec::new(),
            gates_from_config: false,
            warnings: Vec::new(),
            running: false,
            interrupted: false,
        },
        &plan,
        &state,
    );
    assert_eq!(
        report
            .tasks
            .iter()
            .map(|task| task.id.as_str())
            .collect::<Vec<_>>(),
        plan.tasks
            .iter()
            .map(|task| task.id.as_str())
            .collect::<Vec<_>>(),
        "every task the plan holds has its row, in the state's order"
    );
    assert!(
        matches!(
            report.warnings.as_slice(),
            [warning] if warning.contains(&format!("task position {beyond}"))
                && warning.contains("no row for it")
        ),
        "the position the plan does not hold is named, not dropped: {:?}",
        report.warnings
    );
}

// K4: a committed task whose candidate's verification was interrupted before any review pass
// was charged has no review model on record and an unknown review cost. Its line says the
// review spend is unknown rather than reading as an unreviewed, free task, and a task with no
// review spend owed still says nothing about review.
#[test]
fn a_committed_task_whose_review_spend_is_unknown_says_so_though_no_pass_is_on_record() {
    let mut unknown = report();
    if let Some(task) = unknown.tasks.first_mut() {
        task.review_models = Vec::new();
        task.review_cost_usd = None;
        task.review_cost_incomplete = true;
    }
    let rendered = unknown.render();
    assert!(
        rendered.contains("worker $0.0100 + review $?)"),
        "{rendered}"
    );
    assert!(
        rendered.contains("total: $0.0300? (api-equivalent)"),
        "{rendered}"
    );

    let mut unreviewed = report();
    if let Some(task) = unreviewed.tasks.first_mut() {
        task.review_models = Vec::new();
        task.review_cost_usd = None;
    }
    let rendered = unreviewed.render();
    assert!(rendered.contains("worker $0.0100)"), "{rendered}");
    assert!(!rendered.contains("+ review"), "{rendered}");
}

#[test]
fn a_recorded_text_is_cut_on_a_character_boundary_and_quoted_untrimmed() {
    assert_eq!(quoted("t1", 64), "\"t1\"");
    assert_eq!(quoted(" a ", 64), "\" a \"");
    assert_eq!(quoted(" ", 64), "\" \"");
    assert_eq!(quoted("", 64), "\"\"");
    assert_eq!(quoted("abcd", 4), "\"abcd\"");
    assert_eq!(quoted("abcde", 4), "\"abcd\"…");
    assert_eq!(quoted("abé", 3), "\"ab\"…");
    assert_eq!(quoted("abé", 4), "\"abé\"");
    assert_eq!(quoted("a\"b\\c", 64), "\"a\\\"b\\\\c\"");
    assert_eq!(quoted("ab\"", 3), "\"ab\\\"\"");
    assert_eq!(quoted("ab\"c", 3), "\"ab\\\"\"…");
    assert_eq!(quoted("a\u{1b}b", 64), "\"a\u{1b}b\"");
}

#[test]
fn an_amendment_row_names_what_its_record_holds() {
    use crate::topology::events::{AmendOp, AmendmentAuthor, AmendmentId, PlanAmended};
    use crate::topology::registry::TaskKey;

    fn amended(id: &str, via: &str, basis: &str, keys: &[u32]) -> PlanAmended {
        PlanAmended {
            amendment: AmendmentId(id.to_owned()),
            author: AmendmentAuthor::Human {
                via: via.to_owned(),
            },
            basis: basis.to_owned(),
            ops: keys
                .iter()
                .map(|key| AmendOp::EditSpec {
                    key: TaskKey(*key),
                    title: String::new(),
                    body: String::new(),
                    acceptance: Vec::new(),
                    path_hints: Vec::new(),
                })
                .collect(),
        }
    }
    let long64 = "n".repeat(64);
    let long65 = "n".repeat(65);
    let hostile_name = "name\u{1b}\u{7}\n\"y".to_owned();
    let names: std::collections::BTreeMap<u32, String> = (0..=8)
        .map(|key| (key, format!("t{}", key + 1)))
        .chain([
            (10, long64.clone()),
            (11, long65.clone()),
            (12, hostile_name.clone()),
        ])
        .collect();
    let lookup = |key: TaskKey| names.get(&key.0).map(String::as_str);
    let a3 = "a-33333333333333333333333333333333";
    let a4 = "a-44444444444444444444444444444444";
    let via = "resume --amend";
    assert_eq!(
        amendment_row(&amended(a3, via, "the paths moved", &[0, 1]), lookup),
        "\"a-33333333333333333333333333333333\" [human via \"resume --amend\"] \"t1\", \"t2\" — \"the paths moved\""
    );
    assert_eq!(
        amendment_row(&amended(a4, via, "", &[0]), lookup),
        "\"a-44444444444444444444444444444444\" [human via \"resume --amend\"] \"t1\""
    );
    assert_eq!(
        amendment_row(&amended(a4, via, "   ", &[0]), lookup),
        "\"a-44444444444444444444444444444444\" [human via \"resume --amend\"] \"t1\" — \"   \""
    );
    assert_eq!(
        amendment_row(&amended(a4, via, "", &[0, 1, 2, 3, 4, 5, 6, 7]), lookup),
        "\"a-44444444444444444444444444444444\" [human via \"resume --amend\"] \"t1\", \"t2\", \"t3\", \"t4\", \"t5\", \"t6\", \"t7\", \"t8\""
    );
    assert_eq!(
        amendment_row(&amended(a4, via, "", &[0, 1, 2, 3, 4, 5, 6, 7, 8]), lookup),
        "\"a-44444444444444444444444444444444\" [human via \"resume --amend\"] \"t1\", \"t2\", \"t3\", \"t4\", \"t5\", \"t6\", \"t7\", \"t8\", and 1 more"
    );
    assert_eq!(
        amendment_row(&amended(a4, via, "", &[9]), lookup),
        "\"a-44444444444444444444444444444444\" [human via \"resume --amend\"] k9"
    );
    let id64 = format!("a-{}", "3".repeat(62));
    let id65 = format!("a-{}", "3".repeat(63));
    let via40 = "v".repeat(40);
    let via41 = "v".repeat(41);
    let basis120 = "b".repeat(120);
    let basis121 = "b".repeat(121);
    assert_eq!(
        amendment_row(&amended(&id64, &via40, &basis120, &[10]), lookup),
        format!("\"{id64}\" [human via \"{via40}\"] \"{long64}\" — \"{basis120}\"")
    );
    assert_eq!(
        amendment_row(&amended(&id65, &via41, &basis121, &[11]), lookup),
        format!("\"{id64}\"… [human via \"{via40}\"…] \"{long64}\"… — \"{basis120}\"…")
    );
    assert_eq!(
        amendment_row(
            &amended(
                "a-\u{1b}[2J\u{7}\n\"id",
                "via\u{1b}\u{7}\n\"x",
                "basis\u{1b}\u{7}\n\"z",
                &[12]
            ),
            lookup
        ),
        "\"a-\u{1b}[2J\u{7}\n\\\"id\" [human via \"via\u{1b}\u{7}\n\\\"x\"] \"name\u{1b}\u{7}\n\\\"y\" — \"basis\u{1b}\u{7}\n\\\"z\""
    );
    let mut shown = report();
    shown.amendments.push(amendment_row(
        &amended(
            "a-\u{1b}[2J\u{7}\n\"id",
            "via\u{1b}\u{7}\n\"x",
            "basis\u{1b}\u{7}\n\"z",
            &[12],
        ),
        lookup,
    ));
    assert_eq!(
        shown.render_amendments(),
        "amendments (1):\n  \"a-\\u{1b}[2J\\u{7} \\\"id\" [human via \"via\\u{1b}\\u{7} \\\"x\"] \"name\\u{1b}\\u{7} \\\"y\" — \"basis\\u{1b}\\u{7} \\\"z\"\n"
    );
}

#[test]
fn a_schema_4_report_lists_each_amendment_of_its_log_in_order() {
    use crate::engine::topology::settle::tests::{ALEPH, BET, dispatch, ev, started};
    use crate::topology::events::{
        AmendOp, AmendmentAuthor, AmendmentId, PlanAmended, TopologyEventBody,
    };

    let a3 = "a-33333333333333333333333333333333";
    let a4 = "a-44444444444444444444444444444444";
    let via = "resume --amend";
    let edit = |key| AmendOp::EditSpec {
        key,
        title: String::new(),
        body: String::new(),
        acceptance: Vec::new(),
        path_hints: Vec::new(),
    };
    let first = PlanAmended {
        amendment: AmendmentId(a3.to_owned()),
        author: AmendmentAuthor::Human {
            via: via.to_owned(),
        },
        basis: "the paths moved".to_owned(),
        ops: vec![edit(ALEPH), edit(BET)],
    };
    let second = PlanAmended {
        amendment: AmendmentId(a4.to_owned()),
        author: AmendmentAuthor::Human {
            via: via.to_owned(),
        },
        basis: String::new(),
        ops: vec![edit(ALEPH)],
    };
    let fold = started();
    let events = vec![
        dispatch(ALEPH, 1),
        ev(TopologyEventBody::PlanAmended { data: first }),
        dispatch(BET, 1),
        ev(TopologyEventBody::PlanAmended { data: second }),
    ];
    let without = vec![dispatch(ALEPH, 1), dispatch(BET, 1)];
    let report = RunReport::from_topology(&fold, &events, Vec::new());
    let rows = vec![
        "\"a-33333333333333333333333333333333\" [human via \"resume --amend\"] \"aleph\", \"bet\" — \"the paths moved\"".to_owned(),
        "\"a-44444444444444444444444444444444\" [human via \"resume --amend\"] \"aleph\"".to_owned(),
    ];
    assert_eq!(report.amendments, rows);
    let block = format!("amendments (2):\n  {}\n  {}\n", rows[0], rows[1]);
    assert_eq!(report.render_amendments(), block);
    let plain = RunReport::from_topology(&fold, &without, Vec::new()).render();
    let (head, tail) = plain.split_once("\ntotal: ").expect("a total line");
    assert_eq!(report.render(), format!("{head}\n{block}total: {tail}"));
    assert!(
        RunReport::from_topology(&fold, &[], Vec::new())
            .render_amendments()
            .is_empty()
    );
}

#[test]
fn descending_amendment_ids_keep_log_order() {
    use crate::engine::topology::settle::tests::{ALEPH, ev, started};
    use crate::topology::events::{
        AmendOp, AmendmentAuthor, AmendmentId, PlanAmended, TopologyEventBody,
    };

    let higher_id = "a-44444444444444444444444444444444";
    let lower_id = "a-33333333333333333333333333333333";
    let events = [higher_id, lower_id].map(|id| {
        ev(TopologyEventBody::PlanAmended {
            data: PlanAmended {
                amendment: AmendmentId(id.to_owned()),
                author: AmendmentAuthor::Human {
                    via: "resume --amend".to_owned(),
                },
                basis: String::new(),
                ops: vec![AmendOp::EditSpec {
                    key: ALEPH,
                    title: String::new(),
                    body: String::new(),
                    acceptance: Vec::new(),
                    path_hints: Vec::new(),
                }],
            },
        })
    });

    let report = RunReport::from_topology(&started(), &events, Vec::new());
    assert_eq!(
        report.amendments,
        [
            format!("\"{higher_id}\" [human via \"resume --amend\"] \"aleph\""),
            format!("\"{lower_id}\" [human via \"resume --amend\"] \"aleph\""),
        ]
    );
}

#[test]
fn a_report_with_no_amendment_prints_and_serializes_what_master_did() {
    use crate::engine::topology::settle::tests::started;

    let legacy = report();
    let rendered = format!(
        concat!(
            "run: run-1\n",
            "branch: upstroke/run-1 (return with: git switch -)\n",
            "gates: check [from config]\n",
            "  t1: committed abc123 — do the task [small ok] (1.0s, worker $0.0100 + review reviewer $0.0200)\n",
            "open questions (1):\n",
            "  q-1 [unblock] — need a decision\n",
            "  payloads: .upstroke{sep}runs{sep}run-1{sep}questions\n",
            "total: $0.0300 (api-equivalent)\n",
            "run complete: 1 task(s) committed on upstroke/run-1\n",
            "ledger:\n",
            "  task  attempts  trail     worker   review   total\n",
            "  t1    1         small ok  $0.0100  $0.0200  $0.0300\n",
            "  total $0.0300 (api-equivalent; subscription spend is notional — §13)\n",
            "  per-pool drain:\n",
            "    worker-pool: 1 attempt(s), $0.0100\n",
        ),
        sep = std::path::MAIN_SEPARATOR_STR
    );
    assert_eq!(
        format!("{}{}", legacy.render(), legacy.render_ledger()),
        rendered
    );
    assert!(legacy.render_amendments().is_empty());
    let json = r#"{"run_id":"run-1","branch":"upstroke/run-1","gates":["check"],"gates_from_config":true,"warnings":[],"tasks":[{"id":"t1","title":"do the task","model":"worker","status":{"status":"committed","sha":"abc123"},"duration":{"secs":1,"nanos":0},"cost_usd":0.01,"review_models":["reviewer"],"review_cost_usd":0.02,"review_cost_incomplete":false,"session_id":null,"attempts":[{"attempt":1,"tier":"small","model":"worker","pool":null,"resumed":false,"duration_ms":1000,"cost_usd":0.01,"reviews":[],"session_id":null,"usage":null,"failure":null}]}],"halted_at":null,"questions":[{"question":{"id":"q-1","kind":"unblock","affected_tasks":["t1"],"context":"need a decision","options":[]},"answer":null}],"budget_stop":null,"total_cost_usd":0.03,"pool_drain":[{"pool":"worker-pool","attempts":1,"cost_usd":0.01,"unpriced":0}],"running":false,"interrupted":false}"#;
    assert_eq!(
        serde_json::to_string(&legacy).expect("the legacy report serializes"),
        json
    );
    let back: RunReport = serde_json::from_str(json).expect("master's JSON parses");
    assert!(back.amendments.is_empty());
    let topology = RunReport::from_topology(&started(), &[], Vec::new());
    assert_eq!(
        topology.render(),
        concat!(
            "run: 01SETTLE00000000000000000H\n",
            "branch: upstroke/run-01SETTLE00000000000000000H\n",
            "gates: fmt [derived]\n",
            "  aleph: queued\n",
            "  bet: queued\n",
            "  gimel: queued\n",
            "total: $0.0000 (api-equivalent)\n",
            "run interrupted: 0 task(s) committed so far on upstroke/run-01SETTLE00000000000000000H\n",
        )
    );
    assert!(topology.render_amendments().is_empty());
}
