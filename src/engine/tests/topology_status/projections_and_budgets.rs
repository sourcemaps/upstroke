#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::super::*;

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
pub(super) fn a_halted_schema_4_run_projects_where_it_halted_and_its_outcome() {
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

pub(super) fn a_completed_schema_4_run_reports_its_failed_tasks_dependents_blocked_live_and_replayed()
 {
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

pub(super) fn a_schema_4_report_keeps_queued_behind_a_parked_task_and_skipped_behind_a_halting_failure()
 {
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
pub(super) fn a_schema_4_run_stopped_at_its_budget_projects_the_stop_and_its_outcome() {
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
pub(super) fn a_task_budget_stop_projects_the_task_it_names() {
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
