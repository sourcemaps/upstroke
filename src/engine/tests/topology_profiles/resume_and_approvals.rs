#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

fn recorded_case_fold(repo: &Path, run_id: &str) -> (String, bool) {
    let line = fs::read_to_string(rundir::public_dir(repo, run_id).join("events.jsonl"))
        .expect("the run's event log")
        .lines()
        .next()
        .expect("a committed first line")
        .to_owned();
    let first: serde_json::Value = serde_json::from_str(&line).expect("an event");
    let fold = first["data"]["path_policy"]["case_fold"]
        .as_bool()
        .expect("run_started(4) records a case policy");
    (line, fold)
}

/// P12-W11 (D7). A public fresh run records the case-fold resolver's answer in
/// `run_started(4)`'s `path_policy`, and a resume never changes it, even where
/// the resolver would now answer differently. The managed repository's
/// `core.ignorecase` changes between each run's creation and its resume, and a
/// fresh run made after each change shows what the resolver answers then.
///
/// The namespace is observed the way the resolver observes it (one name, looked
/// up in the other case, beside the private root). Where it folds, every answer
/// is `true`, so only "a resume never changes it" can be shown there.
///
/// On a case-sensitive namespace, the run that recorded `true` resumes over a
/// root that does not fold. The resume continues on the record and warns (D7's
/// resume side), while the run that recorded `false` resumes without a word.
pub(super) fn run_a_fresh_run_records_the_case_policy_and_a_resume_never_changes_it() {
    let (tree, repo) = temp_engine_repo("topology-case-record");
    let probe = tree.path().join("case-probe");
    fs_write(&probe, b"lower case\n").expect("the case probe");
    let folds_here = tree.path().join("CASE-PROBE").exists();
    let answer = |run: &RunReport| {
        let [asked] = run.questions.as_slice() else {
            panic!("one question: {run:#?}");
        };
        submit_answer(
            &repo,
            &asked.question.id.to_string(),
            crate::answer::Reply::Text("the first".to_owned()),
        )
        .expect("the answer is recorded");
    };
    let resumed = |run: &RunReport, stub: &TopologyStub| {
        let mut resume = resume_options(&repo, &run.run_id);
        resume.private_root = None;
        let report = resume_with(&resume, &BorrowedTopologyStub(stub)).expect("the resume");
        assert_eq!(report.outcome(), RunOutcome::Complete, "{report:#?}");
        until_released(&repo, &run.run_id);
        report
    };
    let warns_of_a_sensitive_root = |report: &RunReport| {
        report.warnings.iter().any(|warning| {
            warning.contains("recorded `case_fold = true`")
                && warning.contains("case-sensitive now")
        })
    };
    let parked = |stub: &TopologyStub| {
        let run =
            run_with(&topology_options(&repo), &BorrowedTopologyStub(stub)).expect("the run parks");
        assert_eq!(run.outcome(), RunOutcome::Parked, "{run:#?}");
        until_released(&repo, &run.run_id);
        run
    };

    git_in(&repo, &["config", "core.ignorecase", "false"]);
    let sensitive_stub = TopologyStub::new(TOPOLOGY_STUB_EDIT, 1);
    let recorded_off = parked(&sensitive_stub);
    let (off_line, off_fold) = recorded_case_fold(&repo, &recorded_off.run_id);
    assert_eq!(
        off_fold, folds_here,
        "with `core.ignorecase = false` the record is the namespace's own answer"
    );

    git_in(&repo, &["config", "core.ignorecase", "true"]);
    let union_stub = TopologyStub::new(TOPOLOGY_STUB_EDIT, 1);
    let recorded_on = parked(&union_stub);
    let (on_line, on_fold) = recorded_case_fold(&repo, &recorded_on.run_id);
    assert!(on_fold, "`core.ignorecase = true` joins the union");
    if !folds_here {
        assert_ne!(
            off_fold, on_fold,
            "the premise on a case-sensitive namespace: the resolver now answers differently"
        );
    }

    answer(&recorded_off);
    let resumed_off = resumed(&recorded_off, &sensitive_stub);
    assert!(
        !warns_of_a_sensitive_root(&resumed_off),
        "a record of `false` that the root agrees with says nothing: {:?}",
        resumed_off.warnings
    );
    assert_eq!(
        recorded_case_fold(&repo, &recorded_off.run_id).0,
        off_line,
        "the resume under `core.ignorecase = true` left the record byte for byte"
    );
    let observed = crate::engine::topology::observe::observe(&repo, &recorded_off.run_id)
        .expect("observes")
        .expect("a schema-4 log");
    assert_eq!(
        observed
            .started()
            .expect("a started run")
            .path_policy
            .case_fold,
        off_fold,
        "the resumed run's fold reads the recorded policy"
    );

    git_in(&repo, &["config", "core.ignorecase", "false"]);
    let today_stub = TopologyStub::new(TOPOLOGY_STUB_EDIT, 0);
    let today = run_with(&topology_options(&repo), &BorrowedTopologyStub(&today_stub))
        .expect("a fresh run today");
    until_released(&repo, &today.run_id);
    assert_eq!(
        recorded_case_fold(&repo, &today.run_id).1,
        folds_here,
        "with `core.ignorecase = false` again, a fresh run records the namespace's answer"
    );
    answer(&recorded_on);
    let resumed_on = resumed(&recorded_on, &union_stub);
    assert_eq!(
        warns_of_a_sensitive_root(&resumed_on),
        !folds_here,
        "a record of `true` over a root that does not fold continues and warns: {:?}",
        resumed_on.warnings
    );
    assert_eq!(
        recorded_case_fold(&repo, &recorded_on.run_id).0,
        on_line,
        "the resume under `core.ignorecase = false` left the record byte for byte"
    );
}

/// J7, PR12 regression review #4: a schema-4 resume runs the gates its run recorded and says
/// how today's config differs, as `resume_runs_the_gates_the_run_recorded_not_todays` pins for
/// the sequential engine (DESIGN §17). At the reviewed head the resume restored the recorded
/// gates without comparing them, so an edited gate passed unremarked. Today's config here edits
/// one gate's command and another's timeout, renames a third, and changes the shell: the
/// warning names every edit, and the recorded gates, not today's failing command, decide the
/// run.
pub(super) fn run_a_schema_4_resume_runs_the_recorded_gates_and_names_how_todays_differ() {
    let config = |shell: &str, check: &str, lint_secs: u64, third: &str| {
        format!(
            "[interaction]\nmode = \"never\"\n\n{shell}\
             [[gates]]\nname = \"check\"\ncmd = \"{check}\"\ntimeout_secs = 600\n\n\
             [[gates]]\nname = \"lint\"\ncmd = \"git --version\"\ntimeout_secs = {lint_secs}\n\n\
             [[gates]]\nname = \"{third}\"\ncmd = \"git --version\"\ntimeout_secs = 600\n"
        )
    };
    let (tree, repo) = temp_engine_repo("topology-gates-recorded");
    seed(
        &repo,
        WORKER_ONLY_PLAN,
        Some(&config("", "git --version", 600, "old")),
    );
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

    let today = tree.path().join("today.toml");
    fs_write(
        &today,
        config(
            "[engine]\nshell = \"pwsh\"\n\n",
            "git frobnicate-not-a-command",
            900,
            "new",
        ),
    )
    .expect("today's config");
    let mut resume = resume_options(&repo, &parked.run_id);
    resume.private_root = None;
    resume.config_path = Some(today);
    let resumed = resume_with(&resume, &source).expect("the resume completes the run");

    assert_eq!(resumed.outcome(), RunOutcome::Complete, "{resumed:#?}");
    assert!(
        committed(&resumed, "t1"),
        "the recorded `check` ran, not today's failing command: {resumed:#?}"
    );
    assert_eq!(resumed.gates, ["check", "lint", "old"]);
    let warning = resumed
        .warnings
        .iter()
        .find(|warning| warning.contains("the gates in today's config differ"))
        .unwrap_or_else(|| panic!("no gate-difference warning: {:?}", resumed.warnings));
    let native = crate::gates::ShellKind::native().program();
    for edit in [
        format!(
            "`check` runs `git --version` and today's config says `git frobnicate-not-a-command`, \
             and runs under `{native}` and today's config says `pwsh`"
        ),
        format!(
            "`lint` runs under `{native}` and today's config says `pwsh`, and has 600s to finish \
             and today's config allows 900s"
        ),
        "`old` (`git --version`) is in the record and not in today's config".to_owned(),
        "`new` (`git --version`) is in today's config and not in the record".to_owned(),
        "Start a new run to adopt them".to_owned(),
    ] {
        assert!(warning.contains(&edit), "names `{edit}`: {warning}");
    }
}

/// J1, PR12 regression review #1 (P1). A schema-4 ladder that escalates onto the frontier once
/// the run's reported spend has reached `ask_before.frontier_escalation_over_usd` asks first,
/// as the sequential engine's `should_approve_spend` does (DESIGN §12). At the reviewed head the
/// schema-4 entry never supplied the control and the frontier ran unasked. Here, under the
/// coordinator, the question parks the run before any frontier worker starts, a resume with no
/// answer parks again and starts nothing, and the approval then runs the frontier attempt.
pub(super) fn run_a_schema_4_frontier_escalation_over_the_threshold_waits_for_its_approval() {
    let (_tree, repo) = temp_engine_repo("topology-approve-spend");
    seed(&repo, &escalating_plan(), Some(SPEND_APPROVAL_CONFIG));
    let stub = std::sync::Arc::new(ObservedStub::new(0));
    let source = SharedObserved(std::sync::Arc::clone(&stub));
    let parked = run_with(&topology_options(&repo), &source).expect("the run parks");
    assert_eq!(parked.outcome(), RunOutcome::Parked, "{parked:#?}");
    let [asked] = parked.questions.as_slice() else {
        panic!("one question: {parked:#?}");
    };
    assert_eq!(asked.question.kind, QuestionKind::ApproveSpend);
    for named in ["frontier", "$0.0100"] {
        assert!(
            asked.question.context.contains(named),
            "the question names `{named}`: {}",
            asked.question.context
        );
    }
    assert_eq!(
        stub.workers(),
        ["claude-sonnet-5"],
        "no frontier worker ran unapproved"
    );
    until_released(&repo, &parked.run_id);

    let mut resume = resume_options(&repo, &parked.run_id);
    resume.private_root = None;
    let again = resume_with(&resume, &source).expect("an unanswered resume parks again");
    assert_eq!(again.outcome(), RunOutcome::Parked, "{again:#?}");
    assert_eq!(
        stub.workers(),
        ["claude-sonnet-5"],
        "and still runs nothing on the frontier"
    );
    until_released(&repo, &parked.run_id);

    submit_answer(
        &repo,
        &asked.question.id.to_string(),
        crate::answer::Reply::Option(1),
    )
    .expect("the approval is recorded");
    let report = resume_with(&resume, &source).expect("the approved run completes");
    assert_eq!(report.outcome(), RunOutcome::Complete, "{report:#?}");
    assert!(committed(&report, "t1"), "{report:#?}");
    assert_eq!(stub.workers(), ["claude-sonnet-5", FRONTIER_MODEL]);
    let events = log_events(&repo, &parked.run_id);
    let at = |kind: &str| events.iter().position(|event| event["event"] == kind);
    let raised = at("question_raised").expect("the question");
    let answered = at("question_answered").expect("its answer");
    let frontier = events
        .iter()
        .position(|event| event["event"] == "attempt_started" && event["data"]["rung"] == 1)
        .expect("the frontier attempt");
    assert!(
        raised < answered && answered < frontier,
        "asked, then approved, then run: {raised}, {answered}, {frontier}"
    );
}

/// J1: a declined spend approval fails the task through the halt policy with nothing spent on
/// the frontier, here through the step loop (the sequential engine's
/// `a_declined_spend_approval_fails_the_task_through_the_halt_policy`).
pub(super) fn run_a_schema_4_declined_spend_approval_fails_the_task_before_the_frontier_runs() {
    let (_tree, repo) = temp_engine_repo("topology-decline-spend");
    seed(&repo, &escalating_plan(), Some(SPEND_APPROVAL_CONFIG));
    let stub = ObservedStub::new(0);
    let source = BorrowedObserved(&stub);
    let parked = run_with(&topology_options(&repo), &source).expect("the run parks");
    assert_eq!(parked.outcome(), RunOutcome::Parked, "{parked:#?}");
    until_released(&repo, &parked.run_id);
    let [asked] = parked.questions.as_slice() else {
        panic!("one question: {parked:#?}");
    };
    submit_answer(
        &repo,
        &asked.question.id.to_string(),
        crate::answer::Reply::Decline,
    )
    .expect("the decline is recorded");

    let mut resume = resume_options(&repo, &parked.run_id);
    resume.private_root = None;
    let report = resume_with(&resume, &source).expect("the declined run ends");
    assert_eq!(report.outcome(), RunOutcome::Halted, "{report:#?}");
    assert!(
        matches!(task(&report, "t1").status, TaskRunStatus::Failed { .. }),
        "{report:#?}"
    );
    assert_eq!(
        stub.workers(),
        ["claude-sonnet-5"],
        "declining spent nothing on the frontier"
    );
}

/// J1: while one task's escalation waits for its approval, an unrelated task runs to its merge
/// under the coordinator, and the run ends parked on the one question with nothing run on the
/// frontier.
pub(super) fn run_a_schema_4_spend_approval_parks_only_its_own_task() {
    let (_tree, repo) = temp_engine_repo("topology-approve-spend-alongside");
    seed(
        &repo,
        &format!(
            "{}\n## Two\n<!-- upstroke: id=t2 kind=implement depends= -->\nMake it.\n",
            escalating_plan()
        ),
        Some(&format!(
            "{SPEND_APPROVAL_CONFIG}\n[engine]\nmax_parallel = 2\n"
        )),
    );
    let stub = std::sync::Arc::new(ObservedStub::new(0));
    let source = SharedObserved(std::sync::Arc::clone(&stub));
    let parked = run_with(&topology_options(&repo), &source).expect("the run parks");
    assert_eq!(parked.outcome(), RunOutcome::Parked, "{parked:#?}");
    assert!(
        committed(&parked, "t2"),
        "the unrelated task merged: {parked:#?}"
    );
    assert!(
        matches!(task(&parked, "t1").status, TaskRunStatus::Parked { .. }),
        "{parked:#?}"
    );
    let [asked] = parked.questions.as_slice() else {
        panic!("one question: {parked:#?}");
    };
    assert_eq!(asked.question.kind, QuestionKind::ApproveSpend);
    assert!(
        !stub.workers().iter().any(|model| model == FRONTIER_MODEL),
        "{:?}",
        stub.workers()
    );
}

/// J1: under the threshold an escalation onto the frontier needs no approval, and its attempt
/// runs unasked.
pub(super) fn run_a_schema_4_frontier_escalation_under_the_threshold_runs_unasked() {
    let (_tree, repo) = temp_engine_repo("topology-spend-under-threshold");
    let config = SPEND_APPROVAL_CONFIG.replace("0.005", "1.0");
    seed(&repo, &escalating_plan(), Some(&config));
    let stub = ObservedStub::new(0);
    let report =
        run_with(&topology_options(&repo), &BorrowedObserved(&stub)).expect("the run completes");
    assert_eq!(report.outcome(), RunOutcome::Complete, "{report:#?}");
    assert!(committed(&report, "t1"), "{report:#?}");
    assert_eq!(stub.workers(), ["claude-sonnet-5", FRONTIER_MODEL]);
    assert!(
        !event_kinds(&repo, &report.run_id)
            .iter()
            .any(|kind| kind == "question_raised"),
        "nothing was asked"
    );
}

/// The words the J2 test answers with: an instruction no prompt holds unless the answer reached
/// it.
const UNIQUE_ANSWER: &str = "Use UNIQUE_ZEBRA_FORMAT_739 for the widget.";

/// J2, PR12 regression review #2 (P1), `PR249-ANSWER-TEXT-NOT-CARRIED`: a person's answer in their
/// own words reaches the resumed worker as an instruction and its reviewer as a decision, under
/// the coordinator and under the step loop, and the log keeps the words. At the reviewed head the
/// answer un-parked the task and reached no agent: `question_answered` kept only an option index
/// and the entry gave every review an empty list of decisions. Each mode parks on the worker's
/// question, takes `upstroke answer --text` and resumes.
pub(super) fn run_a_schema_4_answer_in_words_reaches_the_next_worker_and_its_reviewer() {
    for shared in [true, false] {
        let (_tree, repo) = temp_engine_repo(&format!("topology-answer-words-{shared}"));
        let stub = std::sync::Arc::new(ObservedStub::new(1));
        let shared_source = SharedObserved(std::sync::Arc::clone(&stub));
        let borrowed_source = BorrowedObserved(&stub);
        let source: &dyn AdapterSource = if shared {
            &shared_source
        } else {
            &borrowed_source
        };
        let parked = run_with(&topology_options(&repo), source).expect("the run parks");
        assert_eq!(parked.outcome(), RunOutcome::Parked, "{parked:#?}");
        until_released(&repo, &parked.run_id);
        let [asked] = parked.questions.as_slice() else {
            panic!("one question: {parked:#?}");
        };
        submit_answer(
            &repo,
            &asked.question.id.to_string(),
            crate::answer::Reply::Text(UNIQUE_ANSWER.to_owned()),
        )
        .expect("the answer is recorded");
        let before = stub.built().len();

        let mut resume = resume_options(&repo, &parked.run_id);
        resume.private_root = None;
        let report = resume_with(&resume, source).expect("the resume completes the run");
        assert_eq!(report.outcome(), RunOutcome::Complete, "{report:#?}");
        let resumed = stub.built().split_off(before);
        let worker = resumed
            .iter()
            .find(|built| !built.reviewer)
            .expect("a resumed worker");
        assert!(
            worker.prompt.contains(UNIQUE_ANSWER)
                && worker
                    .prompt
                    .contains("This is an instruction from a person"),
            "shared {shared}: the worker is told:\n{}",
            worker.prompt
        );
        let reviewer = resumed
            .iter()
            .find(|built| built.reviewer)
            .expect("its reviewer");
        assert!(
            reviewer.prompt.contains(UNIQUE_ANSWER)
                && reviewer.prompt.contains("This is a decision from a person"),
            "shared {shared}: the reviewer is told:\n{}",
            reviewer.prompt
        );
        let answered = log_events(&repo, &parked.run_id)
            .into_iter()
            .find(|event| event["event"] == "question_answered")
            .expect("the answer's record");
        assert_eq!(
            answered["data"]["text"], UNIQUE_ANSWER,
            "shared {shared}: the log keeps the words"
        );
    }
}
