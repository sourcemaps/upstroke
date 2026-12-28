#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

pub(super) fn run_an_edit_file_writing_empty_artifact_lists_over_a_tasks_lists_is_a_file_problem_and_hands_a_resume_nothing()
 {
    let (tree, repo) = temp_engine_repo("topology-amend-empty-lists");
    seed(
        &repo,
        "## Produce\n<!-- upstroke: id=t1 depends= out=contract -->\nProduce the contract.\n\n\
         ## Consume\n<!-- upstroke: id=t2 depends=t1 needs=contract out=report -->\nOld body.\n",
        None,
    );
    let stub = ObservedStub::new(1);
    let source = BorrowedObserved(&stub);
    let run = run_with(&topology_options(&repo), &source).expect("the run parks");
    assert_eq!(run.outcome(), RunOutcome::Parked, "{run:#?}");
    until_released(&repo, &run.run_id);
    let file = tree.path().join("edit-empty.md");
    let edit = "## Consume\n<!-- upstroke: id=t2 needs= out= -->\nNew body.\n";
    fs_write(&file, edit).expect("the edit file");
    let public = crate::rundir::public_dir(&repo, &run.run_id);
    let log = public.join(crate::rundir::EVENT_LOG);
    let before = fs::read(&log).expect("the run's log");
    assert!(!before.is_empty(), "the parked run's log holds its records");

    let offer = crate::amend::offer(&repo, &run.run_id, &file).expect("the offer answers");
    let render = offer.render();
    let problem = |name: &str, recorded: &str| {
        format!(
            "  section `Consume` (task t2): {name}=[] differs from the run's {name}={recorded}; \
             an edit changes only title, body, acceptance and path hints"
        )
    };
    let lines = [
        format!(
            "not an edit this run can be asked about: 2 problem(s) in {}",
            file.display()
        ),
        problem("needs", "[\"contract\"]"),
        problem("out", "[\"report\"]"),
        "nothing was appended or dispatched".to_owned(),
    ];
    let expected: Vec<&str> = lines.iter().map(String::as_str).collect();
    let said: Vec<&str> = render.lines().collect();
    assert!(render.starts_with("resume --amend: run "), "{render}");
    assert_eq!(
        said.get(1..),
        Some(expected.as_slice()),
        "the offer reports both lists written empty as file problems:\n{render}"
    );

    let mut opts = resume_options(&repo, &run.run_id);
    let run_id = opts.run_id.clone();
    let applied = offer.apply_to(String::new(), &mut opts);
    assert!(
        matches!(applied, Ok(false)),
        "the offer hands the resume nothing: {applied:?}"
    );
    assert_eq!(opts.amendment, None, "no amendment is handed");
    assert_eq!(opts.composed_from, None, "no `run_started` is handed");
    assert_eq!(opts.composed_over, None, "no read task is handed");
    assert_eq!(opts.run_id, run_id, "the run id is unchanged");
    assert_eq!(
        fs::read(&log).expect("the run's log"),
        before,
        "the offer wrote the run's log"
    );
}

pub(super) fn run_an_amendment_for_a_run_that_is_not_schema_4_is_refused_before_any_lock() {
    use crate::topology::events::{AmendOp, AmendmentAuthor, AmendmentId, PlanAmended};
    use crate::topology::registry::TaskKey;

    let files_under = |root: &Path| {
        let mut files = std::collections::BTreeMap::new();
        let mut pending = vec![root.to_path_buf()];
        while let Some(dir) = pending.pop() {
            for entry in fs::read_dir(&dir).expect("a directory under the run") {
                let path = entry.expect("an entry under the run").path();
                if path.is_dir() {
                    pending.push(path);
                } else {
                    let bytes = fs::read(&path).expect("a file under the run");
                    let relative = path
                        .strip_prefix(root)
                        .expect("a path under the run's directory")
                        .to_path_buf();
                    files.insert(relative, bytes);
                }
            }
        }
        files
    };
    let refused_as_not_schema_4 = |said: &str| {
        said.contains("an amendment is a record of a schema-4 run's log")
            && said.contains("No lock is held, and nothing was appended or dispatched")
    };
    let record = PlanAmended {
        amendment: AmendmentId("a-fedcba9876543210fedcba9876543210".to_owned()),
        author: AmendmentAuthor::Human {
            via: "resume --amend".to_owned(),
        },
        basis: "The run's first task is offered a new body.".to_owned(),
        ops: vec![AmendOp::EditSpec {
            key: TaskKey(0),
            title: "Doomed".to_owned(),
            body: "Make the widget in one named format.".to_owned(),
            acceptance: vec!["The widget builds.".to_owned()],
            path_hints: vec!["src/widget.rs".to_owned()],
        }],
    };

    let (_tree, repo, run_id) = parked_run("amend-not-schema-4");
    let source = fake(Effect::EditFile);
    let public = rundir::public_dir(&repo, &run_id);
    let legacy = fs::read_to_string(public.join("events.jsonl")).expect("the legacy log");
    assert!(
        legacy
            .lines()
            .next()
            .is_some_and(|line| line.contains("\"schema\":3")),
        "the parked run's log is schema 3"
    );
    let mut resume = resume_options(&repo, &run_id);
    resume.amendment = Some(record.clone());
    let before = files_under(&public);
    let refused = resume_with(&resume, &source)
        .expect_err("an amendment for a schema-3 run is refused")
        .to_string();
    assert!(
        refused_as_not_schema_4(&refused) && refused.contains(&run_id),
        "a schema-3 run refuses the amendment: {refused}"
    );
    assert_eq!(
        files_under(&public),
        before,
        "the refused resume changed a file of the schema-3 run"
    );

    let held = WorktreeLock::acquire(&repo).expect("the held-lock control");
    let refused = resume_with(&resume, &source)
        .expect_err("an amendment for a schema-3 run is refused under a held lock")
        .to_string();
    drop(held);
    assert!(
        refused_as_not_schema_4(&refused) && !refused.contains("already driving worktree"),
        "with the worktree lock held, the amendment's refusal came before any lock: {refused}"
    );
    assert_eq!(
        files_under(&public),
        before,
        "the refused resume under a held lock changed a file of the schema-3 run"
    );
    drop(WorktreeLock::acquire(&repo).expect("no-leak check: no worktree lock is left held"));

    let unprobed_id = "01ARZ3NDEKTSV4RRFFQ69G5FAV";
    let header = "{\"event\":\"run_started\",\"data\":[1,\"01ARZ3NDEKTSV4RRFFQ69G5FAV\"]}\n";
    let unprobed = rundir::public_dir(&repo, unprobed_id);
    fs_create_dir_all(&unprobed).expect("a run directory");
    fs_write(unprobed.join("events.jsonl"), header).expect("a header the router cannot probe");
    assert_eq!(
        rundir::resolve_run_id(&repo, unprobed_id).expect("the resolver admits the id"),
        unprobed_id,
        "the resolver reads the log's first line as a committed run_started"
    );
    assert!(
        crate::topology::schema::probe_header(header.as_bytes()).is_err(),
        "the router's probe cannot read the log's header"
    );
    let before = files_under(&unprobed);
    let mut resume = resume_options(&repo, unprobed_id);
    resume.amendment = Some(record);
    let held = WorktreeLock::acquire(&repo).expect("the held-lock control");
    let refused = resume_with(&resume, &source)
        .expect_err("an amendment for a log the router cannot probe is refused")
        .to_string();
    drop(held);
    assert!(
        refused_as_not_schema_4(&refused)
            && refused.contains(unprobed_id)
            && !refused.contains("already driving worktree")
            && !refused.contains("never recorded a committed run_started"),
        "with the worktree lock held, the amendment's refusal came before any lock: {refused}"
    );
    assert_eq!(
        files_under(&unprobed),
        before,
        "the refused resume changed the log the router cannot probe"
    );
    drop(WorktreeLock::acquire(&repo).expect("no-leak check: no worktree lock is left held"));
}

pub(super) fn run_the_same_file_and_basis_offered_after_a_later_amendment_is_refused_and_another_basis_applies_it()
 {
    use crate::topology::fold::AmendmentRefusal;

    let f_marker = "AMENDED_HERON_FORMAT_631";
    let g_marker = "AMENDED_PLOVER_FORMAT_742";
    let first_basis = "The widget's task now names the format it is built in.";
    let second_basis = "The widget's task names its format again, on a second ground.";
    let section = |marker: &str| {
        format!("## Implement the widget\n<!-- upstroke: id=t1 depends= -->\n{marker}\n")
    };
    let amendments = |events: &[serde_json::Value]| -> Vec<serde_json::Value> {
        events
            .iter()
            .filter(|event| event["event"] == "plan_amended")
            .cloned()
            .collect()
    };
    for shared in [true, false] {
        let (tree, repo) = temp_engine_repo(&format!("topology-amend-rebased-{shared}"));
        let f = tree.path().join("edit-f.md");
        let g = tree.path().join("edit-g.md");
        fs_write(&f, section(f_marker)).expect("the edit file F");
        fs_write(&g, section(g_marker)).expect("the edit file G");
        let stub = std::sync::Arc::new(ObservedStub::new(1));
        let shared_source = SharedObserved(std::sync::Arc::clone(&stub));
        let borrowed_source = BorrowedObserved(&stub);
        let source: &dyn AdapterSource = if shared {
            &shared_source
        } else {
            &borrowed_source
        };
        let parked = run_with(&topology_options(&repo), source).expect("the run parks");
        assert_eq!(
            parked.outcome(),
            RunOutcome::Parked,
            "shared {shared}: {parked:#?}"
        );
        let before = stub.built().len();
        let [asked] = parked.questions.as_slice() else {
            panic!("shared {shared}: one question: {parked:#?}");
        };
        let offered = |file: &Path, basis: &str| {
            let mut resume = resume_options(&repo, &parked.run_id);
            resume.private_root = None;
            let offer = crate::amend::offer(&resume.repo_root, &resume.run_id, file)
                .expect("the offer composes");
            let applied = offer.apply_to(basis.to_owned(), &mut resume);
            assert!(
                matches!(applied, Ok(true)),
                "shared {shared}: the offer applies: {applied:?}"
            );
            resume
        };

        until_released(&repo, &parked.run_id);
        let resume = offered(&f, first_basis);
        let again = resume_with(&resume, source).expect("F under the first basis parks");
        assert_eq!(
            again.outcome(),
            RunOutcome::Parked,
            "shared {shared}: {again:#?}"
        );
        let events = log_events(&repo, &parked.run_id);
        let resumed_at = events
            .iter()
            .rposition(|event| event["event"] == "run_resumed")
            .expect("the resume's record");
        let amended = events.get(resumed_at + 1).expect("a record after it");
        assert_eq!(
            amended["event"], "plan_amended",
            "shared {shared}: the record after the last `run_resumed` is F's amendment: {amended}"
        );
        assert_eq!(
            amendments(&events).len(),
            1,
            "shared {shared}: F's resume appended one `plan_amended`"
        );
        assert_eq!(
            stub.built().len(),
            before,
            "shared {shared}: F's resume built nothing"
        );

        until_released(&repo, &parked.run_id);
        let resume = offered(&f, second_basis);
        let refused = match resume_with(&resume, source) {
            Ok(report) => {
                panic!("shared {shared}: F under the second basis at once is refused: {report:#?}")
            }
            Err(error) => error.to_string(),
        };
        let reason = AmendmentRefusal::Unchanged { key: 0 }.to_string();
        assert!(
            refused.contains(&reason),
            "shared {shared}: F under the second basis at once is refused for `{reason}`: {refused}"
        );
        assert_eq!(
            amendments(&log_events(&repo, &parked.run_id)).len(),
            1,
            "shared {shared}: the unchanged offer appended no `plan_amended`"
        );
        assert_eq!(
            stub.built().len(),
            before,
            "shared {shared}: the unchanged offer built nothing"
        );

        until_released(&repo, &parked.run_id);
        let resume = offered(&g, first_basis);
        let again = resume_with(&resume, source).expect("G under the first basis parks");
        assert_eq!(
            again.outcome(),
            RunOutcome::Parked,
            "shared {shared}: {again:#?}"
        );
        let records = amendments(&log_events(&repo, &parked.run_id));
        assert_eq!(
            records.len(),
            2,
            "shared {shared}: G's resume appended a second `plan_amended`"
        );

        until_released(&repo, &parked.run_id);
        let resume = offered(&f, first_basis);
        let refused = match resume_with(&resume, source) {
            Ok(report) => panic!("shared {shared}: F's second offer is refused: {report:#?}"),
            Err(error) => error.to_string(),
        };
        let reason = AmendmentRefusal::AlreadyApplied.to_string();
        assert!(
            refused.contains(&reason),
            "shared {shared}: F's second offer is refused for `{reason}`: {refused}"
        );
        let events = log_events(&repo, &parked.run_id);
        assert_eq!(
            amendments(&events).len(),
            2,
            "shared {shared}: the refused offer appended no `plan_amended`"
        );
        let last = events.last().expect("the log's last record");
        assert_eq!(
            last["event"], "run_resumed",
            "shared {shared}: the log's last record is still `run_resumed`: {last}"
        );
        assert_eq!(
            stub.built().len(),
            before,
            "shared {shared}: the refused offer built nothing"
        );

        until_released(&repo, &parked.run_id);
        let resume = offered(&f, second_basis);
        let again = resume_with(&resume, source).expect("F under the second basis parks");
        assert_eq!(
            again.outcome(),
            RunOutcome::Parked,
            "shared {shared}: {again:#?}"
        );
        let records = amendments(&log_events(&repo, &parked.run_id));
        let [first, _, third] = records.as_slice() else {
            panic!("shared {shared}: three `plan_amended`: {records:?}");
        };
        assert_eq!(
            third["data"]["basis"], second_basis,
            "shared {shared}: the third amendment is under the second basis: {third}"
        );
        assert_ne!(
            third["data"]["amendment"], first["data"]["amendment"],
            "shared {shared}: the second basis gives F another id: {third}"
        );

        until_released(&repo, &parked.run_id);
        submit_answer(
            &repo,
            &asked.question.id.to_string(),
            crate::answer::Reply::Text("Carry on with the widget.".to_owned()),
        )
        .expect("the answer is recorded");
        let mut resume = resume_options(&repo, &parked.run_id);
        resume.private_root = None;
        let counted = stub.built().len();
        let report = resume_with(&resume, source).expect("the resume completes the run");
        assert_eq!(
            report.outcome(),
            RunOutcome::Complete,
            "shared {shared}: {report:#?}"
        );
        let resumed = stub.built().split_off(counted);
        let worker = resumed
            .iter()
            .find(|built| !built.reviewer)
            .expect("a resumed worker");
        assert!(
            worker.prompt.contains(f_marker) && !worker.prompt.contains(g_marker),
            "shared {shared}: the worker reads F's body and not G's:\n{}",
            worker.prompt
        );
    }
}

pub(super) fn run_an_amendment_composed_from_another_log_is_refused_before_it_is_appended() {
    fn refusal(composed: &str, run: &str) -> String {
        format!(
            "this resume's amendment was composed from another log: its `run_started` record \
             (run {composed:?}) is not this run's (run {run:?}), and an amendment's edits name \
             tasks by their keys in the log it was composed from. The amendment was not \
             appended and nothing was dispatched"
        )
    }

    let (tree, repo) = temp_engine_repo("topology-amend-composed-from");
    let stub = ObservedStub::new(2);
    let source = BorrowedObserved(&stub);
    let amendments = |run_id: &str| {
        log_events(&repo, run_id)
            .iter()
            .filter(|event| event["event"] == "plan_amended")
            .count()
    };
    let composed = |run_id: &str, name: &str, marker: &str| {
        let file = tree.path().join(name);
        fs_write(&file, format!("{WORKER_ONLY_PLAN}{marker}\n")).expect("the edit file");
        let mut resume = resume_options(&repo, run_id);
        resume.private_root = None;
        let offer = crate::amend::offer(&resume.repo_root, &resume.run_id, &file)
            .expect("the offer composes");
        let applied = offer.apply_to(format!("The widget's task names {marker}."), &mut resume);
        assert!(
            matches!(applied, Ok(true)),
            "the offer applies: {applied:?}"
        );
        resume
    };

    let a = run_with(&topology_options(&repo), &source).expect("run A parks");
    assert_eq!(a.outcome(), RunOutcome::Parked, "{a:#?}");
    until_released(&repo, &a.run_id);
    let mut resume = composed(&a.run_id, "edit-a.md", "AMENDED_KESTREL_FORMAT_853");
    let own = resume
        .composed_from
        .clone()
        .expect("apply_to hands the record with its log's `run_started`");
    assert_eq!(own.run_id, a.run_id, "the `run_started` handed is A's own");
    let again = resume_with(&resume, &source).expect("A's amended resume parks");
    assert_eq!(again.outcome(), RunOutcome::Parked, "{again:#?}");
    until_released(&repo, &a.run_id);
    assert_eq!(
        amendments(&a.run_id),
        1,
        "A's resume appended its amendment"
    );

    seed(
        &repo,
        &format!("{WORKER_ONLY_PLAN}Reconcile the balances.\n"),
        None,
    );
    let b = run_with(&topology_options(&repo), &source).expect("run B parks");
    assert_eq!(b.outcome(), RunOutcome::Parked, "{b:#?}");
    until_released(&repo, &b.run_id);

    let built = stub.built().len();
    resume.run_id = b.run_id.clone();
    let refused = resume_with(&resume, &source)
        .expect_err("A's amendment is refused by a resume of run B")
        .to_string();
    let expected = refusal(&a.run_id, &b.run_id);
    assert!(
        refused.contains(&expected),
        "the refusal names both runs: {refused}"
    );
    let events = log_events(&repo, &b.run_id);
    assert!(
        events.iter().all(|event| event["event"] != "plan_amended"),
        "B's log took no `plan_amended`"
    );
    let last = events.last().expect("B's log's last record");
    assert_eq!(
        last["event"], "run_resumed",
        "B's last record is `run_resumed`: {last}"
    );
    assert_eq!(
        stub.built().len(),
        built,
        "the refused resume of B built nothing"
    );
    until_released(&repo, &b.run_id);

    let mut resume = composed(&a.run_id, "edit-a2.md", "AMENDED_KESTREL_FORMAT_854");
    let mut digest = own.clone();
    digest.registry_digest.push('0');
    let mut renamed = own.clone();
    renamed.run_id = b.run_id.clone();
    for (started, named) in [(digest, &a.run_id), (renamed, &b.run_id)] {
        resume.composed_from = Some(started);
        let refused = resume_with(&resume, &source)
            .expect_err("a record handed with another `run_started` is refused")
            .to_string();
        let expected = refusal(named, &a.run_id);
        assert!(
            refused.contains(&expected),
            "the refusal names both runs: {refused}"
        );
        assert_eq!(
            amendments(&a.run_id),
            1,
            "A's log still holds one `plan_amended`"
        );
        until_released(&repo, &a.run_id);
    }

    resume.composed_from = Some(own);
    let again = resume_with(&resume, &source).expect("the record with A's own `run_started` parks");
    assert_eq!(again.outcome(), RunOutcome::Parked, "{again:#?}");
    until_released(&repo, &a.run_id);
    assert_eq!(
        amendments(&a.run_id),
        2,
        "A's log holds the second `plan_amended`"
    );
}
