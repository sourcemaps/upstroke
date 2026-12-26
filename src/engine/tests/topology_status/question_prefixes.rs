#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::super::*;
use super::{assert_the_initial_read_refused, public_snapshot, with_initial_read_failing};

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

thread_local! {
    /// What happens to the runs while a person is still thinking.
    static MEANWHILE: std::cell::RefCell<Option<Box<dyn FnOnce()>>> =
        const { std::cell::RefCell::new(None) };
}

/// Types `1` for the question it is shown, once what the test put in `MEANWHILE` has happened.
fn the_first_option(shown: &str) -> Result<String, UpstrokeError> {
    assert!(shown.contains("widget formats"), "{shown}");
    if let Some(change) = MEANWHILE.take() {
        change();
    }
    Ok("1\n".to_owned())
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
pub(super) fn a_prefix_two_legacy_questions_share_with_a_schema_4_question_selects_none_of_them() {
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
pub(super) fn a_prefix_one_legacy_question_shares_with_two_schema_4_questions_selects_none_of_them()
{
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
pub(super) fn a_schema_4_run_that_cannot_be_read_keeps_a_lone_legacy_prefix_from_answering() {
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

/// A schema-4 run keeps its questions in its log and writes no question file, so a file under its
/// `questions/` answers for nothing: a readable log's question is the one shown, and once the log
/// is refused the id is not found. One file here offers the log's two options in the other order,
/// the other names a question the log never raised.
#[test]
fn a_question_file_beside_a_schema_4_log_answers_for_nothing() {
    let (_tree, repo) = temp_engine_repo("topology-answer-own-file");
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
    let mut turned = asked.question.clone();
    turned.context = "the question of the file".to_owned();
    turned.options.reverse();
    let questions = public.join("questions");
    fs_create_dir_all(&questions).expect("a questions directory this run never wrote");
    let mut laid = turned.clone();
    laid.id = QuestionId::from("q-LAID-BY-HAND");
    for file in [turned, laid] {
        write_question_file(&questions, &QuestionRecord::open(file)).expect("a question file");
    }

    for wanted in [id.as_str(), &id[..id.len() - 1]] {
        let shown = crate::answer::show(&repo, wanted).expect("the question of the log");
        assert!(shown.contains("widget formats"), "{shown}");
        assert!(!shown.contains("the question of the file"), "{shown}");
    }
    for refused in answer_and_show(&repo, "q-LAID-BY-HAND") {
        let message = refused
            .expect_err("a question the log never raised")
            .to_string();
        assert!(message.contains("no question with that id"), "{message}");
    }

    let log = public.join("events.jsonl");
    let committed = fs::read_to_string(&log).expect("the committed log");
    let kind = format!(
        "\"kind\":{}",
        serde_json::to_string(&asked.question.kind).expect("the kind")
    );
    let as_an_object = kind.replacen(':', ":{", 1) + ":null}";
    assert_eq!(committed.matches(&kind).count(), 1, "{committed}");
    fs_write(&log, committed.replacen(&kind, &as_an_object, 1)).expect("one value rewritten");
    assert!(
        crate::engine::topology::observe::observe(&repo, &parked.run_id).is_err(),
        "the premise: the schema-4 log cannot be observed"
    );
    for wanted in [id.as_str(), &id[..id.len() - 1], "q-LAID-BY-HAND"] {
        for refused in answer_and_show(&repo, wanted) {
            let message = refused
                .expect_err("a question file of a run whose log is refused")
                .to_string();
            assert!(message.contains("no question with that id"), "{message}");
            assert!(message.contains(&parked.run_id), "{message}");
        }
    }
    assert_eq!(
        answer_files(&repo),
        Vec::<PathBuf>::new(),
        "a refused id wrote an answer"
    );

    fs_write(&log, &committed).expect("the log as it was");
    let shown = crate::answer::show(&repo, &id).expect("read again, the question of the log");
    assert!(shown.contains("widget formats"), "{shown}");
}

pub(super) fn a_run_whose_initial_log_read_fails_after_the_census_keeps_a_shared_prefix_from_answering()
 {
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
pub(super) fn a_settled_schema_4_question_still_counts_against_a_prefix_and_takes_no_answer() {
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

/// A copied schema-4 run folder reads once the copy's name stands in its log, and then two runs hold
/// each open question. Nobody takes the answer.
#[test]
fn an_id_two_schema_4_runs_hold_is_refused() {
    let (_tree, repo) = temp_engine_repo("topology-answer-copied");
    let source = SharedTopologyStubs(std::sync::Arc::new(TopologyStub::new(
        TOPOLOGY_STUB_EDIT,
        1,
    )));
    let parked = run_with(&topology_options(&repo), &source).expect("the run parks");
    until_released(&repo, &parked.run_id);
    let [asked] = parked.questions.as_slice() else {
        panic!("one question: {parked:#?}");
    };
    let id = asked.question.id.to_string();
    let public = rundir::public_dir(&repo, &parked.run_id);
    let copy = rundir::public_dir(&repo, "00COPY");
    fs_create_dir_all(&copy).expect("the copy's folder");
    let plan = "plan.normalized.json";
    fs_copy(public.join(plan), copy.join(plan)).expect("the frozen plan");
    let log = fs::read_to_string(public.join("events.jsonl")).expect("the log");
    let renamed = log.replacen(
        &format!("\"run_id\":\"{}\"", parked.run_id),
        "\"run_id\":\"00COPY\"",
        1,
    );
    assert_ne!(renamed, log);
    fs_write(copy.join("events.jsonl"), renamed).expect("the copy's log");
    assert!(
        crate::engine::topology::observe::observe(&repo, "00COPY").is_ok_and(|read| read.is_some()),
        "the premise: the copy reads"
    );
    for refused in answer_and_show(&repo, &id) {
        let message = refused.expect_err("one id in two runs").to_string();
        assert!(
            message.contains("cannot say which run it is for"),
            "{message}"
        );
        for run in ["00COPY", parked.run_id.as_str()] {
            assert!(message.contains(run), "{run}: {message}");
        }
    }
    assert_eq!(answer_files(&repo), Vec::<PathBuf>::new());
}

/// A schema-4 question takes the reply typed for it only while it stands as shown.
#[test]
fn a_schema_4_question_takes_a_typed_reply_only_as_it_was_shown() {
    let (_tree, repo) = temp_engine_repo("topology-answer-shown");
    let source = SharedTopologyStubs(std::sync::Arc::new(TopologyStub::new(
        TOPOLOGY_STUB_EDIT,
        1,
    )));
    let parked = run_with(&topology_options(&repo), &source).expect("the run parks");
    until_released(&repo, &parked.run_id);
    let [asked] = parked.questions.as_slice() else {
        panic!("one question: {parked:#?}");
    };
    let id = asked.question.id.to_string();
    let prefix = &id[..id.len() - 1];
    let log = rundir::public_dir(&repo, &parked.run_id).join("events.jsonl");
    let committed = fs::read(&log).expect("the committed log");
    let (gone, other, near) = (log.clone(), repo.clone(), format!("{prefix}LEGACY"));
    MEANWHILE.set(Some(Box::new(move || {
        fs_remove_file(&gone).expect("the log is gone");
        legacy_question_run(&other, "00LEGACY", &near);
    })));
    let ask = || crate::answer::Reply::Ask(the_first_option);
    let refused = submit_answer(&repo, prefix, ask())
        .expect_err("another run's question stands there now")
        .to_string();
    assert!(
        refused.contains(&format!(
            "the question you were shown, {id} of run {},",
            parked.run_id
        )),
        "{refused}"
    );
    assert_eq!(answer_files(&repo), Vec::<PathBuf>::new());

    fs_write(&log, &committed).expect("the log as it was");
    let recorded = submit_answer(&repo, &id, ask()).expect("it stands as shown");
    assert_eq!(recorded.run_id, parked.run_id);
    assert_eq!(
        recorded.answer,
        interaction::interpret(&asked.question, "1")
    );
}

/// A run of schema 3 records a question before it writes the question's file. One that stopped in
/// between is named, and a prefix beside it refused, until a resume has written the file.
#[test]
fn a_question_whose_file_was_never_written_keeps_a_prefix_from_answering() {
    let (_tree, repo) = temp_engine_repo("answer-no-file");
    seed(
        &repo,
        "## Generate the large fixture\n<!-- upstroke: id=t1 kind=implement depends= -->\n",
        Some(
            "[interaction]\nmode = \"never\"\n\n\
             [routing]\nimplement = { chain = [\"small\"], attempts_per = 3 }\n",
        ),
    );
    let mut opts = options(&repo);
    opts.config_path = Some(repo.join("upstroke.toml"));
    run_with(&opts, &fake(Effect::LargeEditQuestionWriteFailure))
        .expect_err("the question's file cannot be written");
    let stopped = rundir::latest_run(&repo).expect("the stopped run");
    let questions = rundir::public_dir(&repo, &stopped).join("questions");
    fs_remove_file(&questions).expect("what stood in the folder's place");
    fs_create_dir(&questions).expect("the folder as the run made it");
    legacy_question_run(&repo, "00LEGACY", "q-LEGACY-ONLY");
    for refused in answer_and_show(&repo, "q-LEGACY") {
        let message = refused
            .expect_err("a question without its file")
            .to_string();
        assert!(
            message.contains("matches one question (q-LEGACY-ONLY)"),
            "{message}"
        );
        assert!(message.contains(&stopped), "{message}");
    }
    assert_eq!(answer_files(&repo), Vec::<PathBuf>::new());
    crate::answer::show(&repo, "q-LEGACY-ONLY").expect("by its full id");

    let resume = || resume_with(&resume_options(&repo, &stopped), &fake(Effect::EditFile));
    let parked = resume().expect("the resume writes the file");
    crate::answer::show(&repo, "q-LEGACY").expect("every open question has its file");
    let [asked] = parked.questions.as_slice() else {
        panic!("one question: {parked:#?}");
    };
    let id = asked.question.id.to_string();
    submit_answer(&repo, &id, crate::answer::Reply::Decline).expect("an answer");
    resume().expect("the resume takes the answer");
    fs_remove_file(questions.join(format!("{id}.json"))).expect("an answered question's file");
    crate::answer::show(&repo, "q-LEGACY").expect("an answered question needs no file");
}

/// A schema-4 run keeps its questions only in its log. Without it, the folder still shows that the
/// run had started, so it is named. A folder with the marker is one still being made.
#[test]
fn a_schema_4_run_without_its_log_keeps_a_prefix_from_answering() {
    let (_tree, repo) = temp_engine_repo("topology-answer-lost-log");
    let source = SharedTopologyStubs(std::sync::Arc::new(TopologyStub::new(
        TOPOLOGY_STUB_EDIT,
        1,
    )));
    let parked = run_with(&topology_options(&repo), &source).expect("the run parks");
    until_released(&repo, &parked.run_id);
    legacy_question_run(&repo, "00LEGACY", "q-LEGACY-ONLY");
    let public = rundir::public_dir(&repo, &parked.run_id);
    fs_remove_file(public.join("events.jsonl")).expect("the log is gone");
    for refused in answer_and_show(&repo, "q-LEGACY") {
        let message = refused
            .expect_err("a started run without its log")
            .to_string();
        assert!(
            message.contains(&format!(
                "the log of run `{}` could not be read",
                parked.run_id
            )),
            "{message}"
        );
    }
    assert_eq!(answer_files(&repo), Vec::<PathBuf>::new());
    crate::answer::show(&repo, "q-LEGACY-ONLY").expect("by its full id");
    fs_write(public.join(rundir::MARKER), "").expect("a marker");
    crate::answer::show(&repo, "q-LEGACY").expect("beside a run that is still being made");
}
