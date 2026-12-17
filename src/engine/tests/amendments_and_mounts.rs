#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

#[test]
fn a_resume_handed_an_amendment_appends_it_before_anything_else_and_the_next_worker_reads_the_new_text()
 {
    use crate::topology::events::{AmendOp, AmendmentAuthor, AmendmentId, PlanAmended};

    let marker = "AMENDED_KESTREL_FORMAT_418";
    for shared in [true, false] {
        let (_tree, repo) = temp_engine_repo(&format!("topology-amend-first-{shared}"));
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
            crate::answer::Reply::Text("Carry on with the widget.".to_owned()),
        )
        .expect("the answer is recorded");

        let observed = crate::engine::topology::observe::observe(&repo, &parked.run_id)
            .expect("the parked run is observed")
            .expect("a schema-4 run");
        let registry = observed.registry().expect("the run's registry");
        let key = registry.key_of("t1").expect("t1's key");
        let entry = registry.get(key).expect("t1's entry");
        let record = PlanAmended {
            amendment: AmendmentId("a-0123456789abcdef0123456789abcdef".to_owned()),
            author: AmendmentAuthor::Human {
                via: "resume --amend".to_owned(),
            },
            basis: "The widget's task now names the format it is built in.".to_owned(),
            ops: vec![AmendOp::EditSpec {
                key,
                title: entry.spec.title.clone(),
                body: format!("Make the widget in the {marker} format."),
                acceptance: entry.spec.acceptance.clone(),
                path_hints: entry.spec.path_hints.clone(),
            }],
        };
        let before = stub.built().len();

        let mut resume = resume_options(&repo, &parked.run_id);
        resume.private_root = None;
        resume.amendment = Some(record.clone());
        let report = resume_with(&resume, source).expect("the resume completes the run");
        assert_eq!(
            report.outcome(),
            RunOutcome::Complete,
            "shared {shared}: {report:#?}"
        );

        let events = log_events(&repo, &parked.run_id);
        let resumed_at = events
            .iter()
            .rposition(|event| event["event"] == "run_resumed")
            .expect("the resume's record");
        let amended = events.get(resumed_at + 1).expect("a record after it");
        assert_eq!(
            amended["event"], "plan_amended",
            "shared {shared}: the record after the last `run_resumed` is the amendment: {amended}"
        );
        let handed = serde_json::to_value(&record).expect("the record");
        assert_eq!(
            amended["data"], handed,
            "shared {shared}: the log holds the record handed in"
        );
        let amendments = events
            .iter()
            .filter(|event| event["event"] == "plan_amended")
            .count();
        assert_eq!(amendments, 1, "shared {shared}: one amendment");

        let resumed = stub.built().split_off(before);
        let worker = resumed
            .iter()
            .find(|built| !built.reviewer)
            .expect("a resumed worker");
        assert!(
            worker.prompt.contains(marker),
            "shared {shared}: the worker reads the amended body:\n{}",
            worker.prompt
        );
        if let Err(error) = crate::status::load(&repo, Some(parked.run_id.as_str())) {
            panic!("shared {shared}: status reads the amended log: {error}");
        }
    }
}

#[test]
fn a_refused_amendment_ends_the_resume_with_nothing_dispatched_and_the_run_resumes_without_it() {
    use crate::topology::events::{AmendOp, AmendmentAuthor, AmendmentId, PlanAmended};
    use crate::topology::fold::AmendmentRefusal;
    use crate::topology::registry::TaskKey;

    for shared in [true, false] {
        let (_tree, repo) = temp_engine_repo(&format!("topology-amend-refused-{shared}"));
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
        until_released(&repo, &parked.run_id);
        let [asked] = parked.questions.as_slice() else {
            panic!("shared {shared}: one question: {parked:#?}");
        };
        submit_answer(
            &repo,
            &asked.question.id.to_string(),
            crate::answer::Reply::Text("Carry on with the widget.".to_owned()),
        )
        .expect("the answer is recorded");

        let observed = crate::engine::topology::observe::observe(&repo, &parked.run_id)
            .expect("the parked run is observed")
            .expect("a schema-4 run");
        let registry = observed.registry().expect("the run's registry");
        let key = registry.key_of("t1").expect("t1's key");
        let entry = registry.get(key).expect("t1's entry");
        let restated = AmendOp::EditSpec {
            key,
            title: entry.spec.title.clone(),
            body: entry.spec.body.clone(),
            acceptance: entry.spec.acceptance.clone(),
            path_hints: entry.spec.path_hints.clone(),
        };
        let unregistered = AmendOp::EditSpec {
            key: TaskKey(999),
            title: entry.spec.title.clone(),
            body: entry.spec.body.clone(),
            acceptance: entry.spec.acceptance.clone(),
            path_hints: entry.spec.path_hints.clone(),
        };
        for (id, op, reason) in [
            (
                "a-11111111111111111111111111111111",
                restated,
                AmendmentRefusal::Unchanged { key: key.0 },
            ),
            (
                "a-22222222222222222222222222222222",
                unregistered,
                AmendmentRefusal::UnregisteredKey { key: 999 },
            ),
        ] {
            until_released(&repo, &parked.run_id);
            let mut resume = resume_options(&repo, &parked.run_id);
            resume.private_root = None;
            resume.amendment = Some(PlanAmended {
                amendment: AmendmentId(id.to_owned()),
                author: AmendmentAuthor::Human {
                    via: "resume --amend".to_owned(),
                },
                basis: "The widget's task is offered as the fold should refuse it.".to_owned(),
                ops: vec![op],
            });
            let refused = match resume_with(&resume, source) {
                Ok(report) => panic!("shared {shared}: `{id}` is refused: {report:#?}"),
                Err(error) => error.to_string(),
            };
            assert!(
                refused.contains(&reason.to_string()),
                "shared {shared}: `{id}` is refused for `{reason}`: {refused}"
            );
            let events = log_events(&repo, &parked.run_id);
            let last = events.last().expect("the log's last record");
            assert_eq!(
                last["event"], "run_resumed",
                "shared {shared}: `{id}` leaves `run_resumed` the log's last record: {last}"
            );
            let amendments = events
                .iter()
                .filter(|event| event["event"] == "plan_amended")
                .count();
            assert_eq!(
                amendments, 0,
                "shared {shared}: `{id}` appended no `plan_amended`"
            );
            assert_eq!(
                stub.built().len(),
                before,
                "shared {shared}: `{id}` dispatched nothing"
            );
        }

        until_released(&repo, &parked.run_id);
        let mut resume = resume_options(&repo, &parked.run_id);
        resume.private_root = None;
        let report = resume_with(&resume, source).expect("the resume completes the run");
        assert_eq!(
            report.outcome(),
            RunOutcome::Complete,
            "shared {shared}: {report:#?}"
        );
        let amendments = log_events(&repo, &parked.run_id)
            .iter()
            .filter(|event| event["event"] == "plan_amended")
            .count();
        assert_eq!(
            amendments, 0,
            "shared {shared}: the completed run holds no `plan_amended`"
        );
    }
}

#[test]
fn an_applied_amendment_is_replayed_and_the_same_edit_offered_again_is_refused_as_unchanged() {
    use crate::topology::events::{AmendOp, AmendmentAuthor, AmendmentId, PlanAmended};
    use crate::topology::fold::AmendmentRefusal;

    let marker = "AMENDED_OSPREY_FORMAT_527";
    for shared in [true, false] {
        let (_tree, repo) = temp_engine_repo(&format!("topology-amend-replayed-{shared}"));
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
        until_released(&repo, &parked.run_id);
        let [asked] = parked.questions.as_slice() else {
            panic!("shared {shared}: one question: {parked:#?}");
        };

        let observed = crate::engine::topology::observe::observe(&repo, &parked.run_id)
            .expect("the parked run is observed")
            .expect("a schema-4 run");
        let registry = observed.registry().expect("the run's registry");
        let key = registry.key_of("t1").expect("t1's key");
        let entry = registry.get(key).expect("t1's entry");
        let record = PlanAmended {
            amendment: AmendmentId("a-33333333333333333333333333333333".to_owned()),
            author: AmendmentAuthor::Human {
                via: "resume --amend".to_owned(),
            },
            basis: "The widget's task now names the format it is built in.".to_owned(),
            ops: vec![AmendOp::EditSpec {
                key,
                title: entry.spec.title.clone(),
                body: format!("Make the widget in the {marker} format."),
                acceptance: entry.spec.acceptance.clone(),
                path_hints: entry.spec.path_hints.clone(),
            }],
        };
        let renamed = PlanAmended {
            amendment: AmendmentId("a-44444444444444444444444444444444".to_owned()),
            ..record.clone()
        };

        let mut resume = resume_options(&repo, &parked.run_id);
        resume.private_root = None;
        resume.amendment = Some(record.clone());
        let again = resume_with(&resume, source).expect("the amended resume parks again");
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
            "shared {shared}: the record after the last `run_resumed` is the amendment: {amended}"
        );
        let handed = serde_json::to_value(&record).expect("the record");
        assert_eq!(
            amended["data"], handed,
            "shared {shared}: the log holds the record handed in, under its own id"
        );
        assert_eq!(
            stub.built().len(),
            before,
            "shared {shared}: the amended resume built nothing"
        );

        for (offered, reason) in [
            (record, AmendmentRefusal::AlreadyApplied),
            (renamed, AmendmentRefusal::Unchanged { key: key.0 }),
        ] {
            let id = offered.amendment.0.clone();
            until_released(&repo, &parked.run_id);
            resume.amendment = Some(offered);
            let refused = match resume_with(&resume, source) {
                Ok(report) => panic!("shared {shared}: `{id}` is refused: {report:#?}"),
                Err(error) => error.to_string(),
            };
            assert!(
                refused.contains(&reason.to_string()),
                "shared {shared}: `{id}` is refused for `{reason}`: {refused}"
            );
        }
        let amendments = log_events(&repo, &parked.run_id)
            .iter()
            .filter(|event| event["event"] == "plan_amended")
            .count();
        assert_eq!(amendments, 1, "shared {shared}: one amendment");
        assert_eq!(
            stub.built().len(),
            before,
            "shared {shared}: the refused resumes built nothing"
        );

        until_released(&repo, &parked.run_id);
        submit_answer(
            &repo,
            &asked.question.id.to_string(),
            crate::answer::Reply::Text("Carry on with the widget.".to_owned()),
        )
        .expect("the answer is recorded");
        resume.amendment = None;
        let report = resume_with(&resume, source).expect("the resume completes the run");
        assert_eq!(
            report.outcome(),
            RunOutcome::Complete,
            "shared {shared}: {report:#?}"
        );
        let resumed = stub.built().split_off(before);
        let worker = resumed
            .iter()
            .find(|built| !built.reviewer)
            .expect("a resumed worker");
        assert!(
            worker.prompt.contains(marker),
            "shared {shared}: the worker reads the body the log replays:\n{}",
            worker.prompt
        );
    }
}

#[test]
fn status_and_the_run_end_report_list_the_amendment_a_resume_appended() {
    use crate::topology::events::{AmendOp, AmendmentAuthor, AmendmentId, PlanAmended};

    let header = "amendments (1):";
    let row = "  \"a-33333333333333333333333333333333\" [human via \"resume --amend\"] \"t1\" — \"The widget's task now names the format it is built in.\"";
    let placed = |text: &str, earlier: &str, next: &str| {
        let lines = text.lines().collect::<Vec<_>>();
        let at = lines.iter().position(|line| *line == header);
        lines.iter().filter(|line| **line == header).count() == 1
            && lines.iter().filter(|line| **line == row).count() == 1
            && at.is_some_and(|at| {
                lines.get(at + 1) == Some(&row)
                    && lines.get(at + 2).is_some_and(|line| line.starts_with(next))
                    && lines.iter().take(at).any(|line| line.starts_with(earlier))
            })
    };
    let duplicated =
        format!("ledger:\n{header}\n{row}\nlog: schema 4, 17 committed lines\n{row}\n");
    assert!(
        !placed(&duplicated, "ledger:", "log: schema 4,"),
        "duplicate row accepted"
    );
    for shared in [true, false] {
        let (_tree, repo) = temp_engine_repo(&format!("topology-amend-listed-{shared}"));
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
        until_released(&repo, &parked.run_id);
        let status = crate::status::render(
            &crate::status::load(&repo, Some(&parked.run_id)).expect("the parked run's status"),
        );
        assert!(
            !status.lines().any(|line| line.starts_with("amendments")),
            "shared {shared}: a run with no amendment lists none:\n{status}"
        );

        let observed = crate::engine::topology::observe::observe(&repo, &parked.run_id)
            .expect("the parked run is observed")
            .expect("a schema-4 run");
        let registry = observed.registry().expect("the run's registry");
        let key = registry.key_of("t1").expect("t1's key");
        let entry = registry.get(key).expect("t1's entry");
        let record = PlanAmended {
            amendment: AmendmentId("a-33333333333333333333333333333333".to_owned()),
            author: AmendmentAuthor::Human {
                via: "resume --amend".to_owned(),
            },
            basis: "The widget's task now names the format it is built in.".to_owned(),
            ops: vec![AmendOp::EditSpec {
                key,
                title: entry.spec.title.clone(),
                body: "Make the widget in the listed format.".to_owned(),
                acceptance: entry.spec.acceptance.clone(),
                path_hints: entry.spec.path_hints.clone(),
            }],
        };

        let mut resume = resume_options(&repo, &parked.run_id);
        resume.private_root = None;
        resume.amendment = Some(record.clone());
        let again = resume_with(&resume, source).expect("the amended resume parks again");
        assert_eq!(
            again.outcome(),
            RunOutcome::Parked,
            "shared {shared}: {again:#?}"
        );
        let rendered = again.render();
        assert!(
            placed(&rendered, "run: ", "total:"),
            "shared {shared}: the run-end report lists the amendment once, before its total:\n{rendered}"
        );

        until_released(&repo, &parked.run_id);
        let status = crate::status::render(
            &crate::status::load(&repo, Some(&parked.run_id)).expect("the amended run's status"),
        );
        assert!(
            placed(&status, "ledger:", "log: schema 4,"),
            "shared {shared}: status lists the amendment once, after the ledger:\n{status}"
        );

        resume.amendment = Some(record);
        assert!(
            resume_with(&resume, source).is_err(),
            "shared {shared}: the same record offered again is refused"
        );
        until_released(&repo, &parked.run_id);
        let status = crate::status::render(
            &crate::status::load(&repo, Some(&parked.run_id))
                .expect("the interrupted run's status"),
        );
        assert!(
            status
                .lines()
                .any(|line| line.starts_with("state: interrupted")),
            "shared {shared}: the refused resume leaves the run interrupted:\n{status}"
        );
        assert!(
            placed(&status, "ledger:", "log: schema 4,"),
            "shared {shared}: an interrupted run lists the amendment in the same place:\n{status}"
        );

        let public = crate::rundir::public_dir(&repo, &parked.run_id);
        let bytes = std::fs::read(public.join(crate::rundir::EVENT_LOG)).expect("the run's log");
        let running =
            crate::engine::topology::observe::observe_bytes(&parked.run_id, &public, &bytes, true)
                .expect("the log is observed as a running run's")
                .render()
                .expect("the running run renders");
        assert!(
            running
                .lines()
                .any(|line| line.starts_with("state: running now")),
            "shared {shared}: the view is a running run's:\n{running}"
        );
        assert!(
            placed(&running, "ledger:", "log: schema 4,"),
            "shared {shared}: a running run lists the amendment in the same place:\n{running}"
        );
    }
}

#[test]
fn an_edit_file_writing_empty_artifact_lists_over_a_tasks_lists_is_a_file_problem_and_hands_a_resume_nothing()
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

#[test]
fn an_amendment_for_a_run_that_is_not_schema_4_is_refused_before_any_lock() {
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
            && said.contains("Nothing was locked, appended or dispatched")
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

#[test]
fn the_same_file_and_basis_offered_after_a_later_amendment_is_refused_and_another_basis_applies_it()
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

#[test]
fn an_amendment_composed_from_another_log_is_refused_before_it_is_appended() {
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

#[test]
fn an_offer_composed_before_a_later_amendment_of_its_task_is_refused_with_no_amendment_appended() {
    let refusal = "this resume's amendment was composed over a task this log does not hold as the \
                   offer read it: task 0's recorded entry differs, in its id, in its title, body, \
                   acceptance or path hints, or in another field. An offer lists what its edits \
                   change in the task it read, and its record replaces that task's text whole, so \
                   it is not appended over a task the offer did not read. The amendment was not \
                   appended by this resume and nothing was dispatched. A new offer of the edit \
                   reads the run as it stands: it lists what the edit changes now, or is refused \
                   as already applied if this amendment is in the log";
    let section =
        |title: &str, body: &str| format!("## {title}\n<!-- upstroke: id=t1 -->\n{body}\n");
    let count = |events: &[serde_json::Value], name: &str| {
        events.iter().filter(|event| event["event"] == name).count()
    };
    for shared in [true, false] {
        let (tree, repo) = temp_engine_repo(&format!("topology-amend-read-{shared}"));
        seed(&repo, &section("Original title", "Original body."), None);
        let stub = std::sync::Arc::new(ObservedStub::new(1));
        let shared_source = SharedObserved(std::sync::Arc::clone(&stub));
        let borrowed_source = BorrowedObserved(&stub);
        let source: &dyn AdapterSource = if shared {
            &shared_source
        } else {
            &borrowed_source
        };
        let run = run_with(&topology_options(&repo), source).expect("the run parks");
        assert_eq!(
            run.outcome(),
            RunOutcome::Parked,
            "shared {shared}: {run:#?}"
        );
        let [asked] = run.questions.as_slice() else {
            panic!("shared {shared}: one question: {run:#?}");
        };
        until_released(&repo, &run.run_id);
        let resume_offering = |offer: crate::amend::Offer, basis: &str| {
            let mut resume = resume_options(&repo, &run.run_id);
            resume.private_root = None;
            let applied = offer.apply_to(basis.to_owned(), &mut resume);
            assert!(
                matches!(applied, Ok(true)),
                "shared {shared}: the offer applies: {applied:?}"
            );
            resume
        };

        let a = tree.path().join("edit-a.md");
        fs_write(&a, section("New title", "Original body.")).expect("the edit file A");
        let held = crate::amend::offer(&repo, &run.run_id, &a).expect("A's offer composes");
        let render = held.render();
        assert!(
            render.lines().any(|line| line == "  t1 (task 0): title"),
            "shared {shared}: A's offer lists its title edit of t1:\n{render}"
        );

        let b = tree.path().join("edit-b.md");
        fs_write(&b, section("Original title", "New body.")).expect("the edit file B");
        let offered = crate::amend::offer(&repo, &run.run_id, &b).expect("B's offer composes");
        let resume = resume_offering(offered, "The widget's task gains a new body.");
        let again = resume_with(&resume, source).expect("B's resume parks");
        assert_eq!(
            again.outcome(),
            RunOutcome::Parked,
            "shared {shared}: {again:#?}"
        );
        until_released(&repo, &run.run_id);

        submit_answer(
            &repo,
            &asked.question.id.to_string(),
            crate::answer::Reply::Text("Carry on with the widget.".to_owned()),
        )
        .expect("the answer is recorded");

        let resume = resume_offering(held, "The widget's task gains a new title.");
        let before = stub.built().len();
        let refused = match resume_with(&resume, source) {
            Ok(report) => panic!(
                "the held offer is refused, as it read t1 before B's amendment: shared \
                 {shared}: {report:#?}"
            ),
            Err(error) => error.to_string(),
        };
        assert!(
            refused.contains(refusal),
            "shared {shared}: the held offer is refused over task 0: {refused}"
        );
        let events = log_events(&repo, &run.run_id);
        assert_eq!(
            count(&events, "plan_amended"),
            1,
            "shared {shared}: the log holds B's `plan_amended` alone"
        );
        assert_eq!(
            count(&events, "question_answered"),
            0,
            "shared {shared}: the refused resume consumed no answer"
        );
        let last = events.last().expect("the log's last record");
        assert_eq!(
            last["event"], "run_resumed",
            "shared {shared}: the log's last record is `run_resumed`: {last}"
        );
        assert_eq!(
            stub.built().len(),
            before,
            "shared {shared}: the refused resume built nothing"
        );
        until_released(&repo, &run.run_id);

        let observed = crate::engine::topology::observe::observe(&repo, &run.run_id)
            .expect("the run is observed")
            .expect("a schema-4 run");
        let registry = observed.registry().expect("the run's registry");
        let key = registry.key_of("t1").expect("t1's key");
        let spec = &registry.get(key).expect("t1's entry").spec;
        assert_eq!(
            spec.title, "Original title",
            "shared {shared}: t1 keeps its title"
        );
        assert_eq!(spec.body, "New body.", "shared {shared}: t1 holds B's body");

        let mut resume = resume_options(&repo, &run.run_id);
        resume.private_root = None;
        let report = resume_with(&resume, source).expect("the plain resume completes the run");
        assert_eq!(
            report.outcome(),
            RunOutcome::Complete,
            "shared {shared}: {report:#?}"
        );
    }
}

#[test]
fn each_of_a_tasks_four_values_is_compared_with_what_the_offer_read() {
    use crate::topology::events::{AmendOp, AmendmentAuthor, AmendmentId, PlanAmended};
    use crate::topology::registry::FrozenTaskSpec;

    enum Later {
        Replacing(&'static str, fn(&mut FrozenTaskSpec)),
        Offered(&'static str),
    }

    let refusal = "this resume's amendment was composed over a task this log does not hold as the \
                   offer read it: task 0's recorded entry differs, in its id, in its title, body, \
                   acceptance or path hints, or in another field. An offer lists what its edits \
                   change in the task it read, and its record replaces that task's text whole, so \
                   it is not appended over a task the offer did not read. The amendment was not \
                   appended by this resume and nothing was dispatched. A new offer of the edit \
                   reads the run as it stands: it lists what the edit changes now, or is refused \
                   as already applied if this amendment is in the log";
    let section =
        |title: &str, body: &str| format!("## {title}\n<!-- upstroke: id=t1 -->\n{body}\n");
    let rows = [
        (
            ("Original title", "New body."),
            Later::Replacing("title", |spec| spec.title = "Amended title".to_owned()),
        ),
        (
            ("New title", "Original body."),
            Later::Replacing("body", |spec| spec.body = "Amended body.".to_owned()),
        ),
        (
            ("New title", "Original body."),
            Later::Replacing("acceptance", |spec| {
                spec.acceptance = vec!["The widget builds.".to_owned()];
            }),
        ),
        (
            ("New title", "Original body."),
            Later::Replacing("path hints", |spec| {
                spec.path_hints = vec!["src/widget.rs".to_owned()];
            }),
        ),
        (
            ("Final title", "Original body."),
            Later::Offered("Intermediate title"),
        ),
    ];
    for (index, ((a_title, a_body), later)) in rows.into_iter().enumerate() {
        let row = index + 1;
        let (tree, repo) = temp_engine_repo(&format!("topology-amend-compared-{row}"));
        seed(&repo, &section("Original title", "Original body."), None);
        let stub = ObservedStub::new(1);
        let source = BorrowedObserved(&stub);
        let run = run_with(&topology_options(&repo), &source).expect("the run parks");
        assert_eq!(run.outcome(), RunOutcome::Parked, "row {row}: {run:#?}");
        until_released(&repo, &run.run_id);
        let offered = |name: &str, title: &str, body: &str| {
            let file = tree.path().join(name);
            fs_write(&file, section(title, body)).expect("the edit file");
            crate::amend::offer(&repo, &run.run_id, &file).expect("the offer composes")
        };
        let resume_offering = |offer: crate::amend::Offer, basis: &str| {
            let mut resume = resume_options(&repo, &run.run_id);
            resume.private_root = None;
            let applied = offer.apply_to(basis.to_owned(), &mut resume);
            assert!(
                matches!(applied, Ok(true)),
                "row {row}: the offer applies: {applied:?}"
            );
            resume
        };

        let held = offered("edit-a.md", a_title, a_body);
        let resume = match later {
            Later::Replacing(value, replace) => {
                let observed = crate::engine::topology::observe::observe(&repo, &run.run_id)
                    .expect("the parked run is observed")
                    .expect("a schema-4 run");
                let registry = observed.registry().expect("the run's registry");
                let key = registry.key_of("t1").expect("t1's key");
                let mut spec = registry.get(key).expect("t1's entry").spec.clone();
                replace(&mut spec);
                let mut resume = resume_options(&repo, &run.run_id);
                resume.private_root = None;
                resume.amendment = Some(PlanAmended {
                    amendment: AmendmentId(format!("a-{}", row.to_string().repeat(32))),
                    author: AmendmentAuthor::Human {
                        via: "resume --amend".to_owned(),
                    },
                    basis: format!("The widget's task is given another {value}."),
                    ops: vec![AmendOp::EditSpec {
                        key,
                        title: spec.title,
                        body: spec.body,
                        acceptance: spec.acceptance,
                        path_hints: spec.path_hints,
                    }],
                });
                resume
            }
            Later::Offered(title) => resume_offering(
                offered("edit-b.md", title, "Original body."),
                "The widget's task gains an intermediate title.",
            ),
        };
        let b = resume.amendment.clone().expect("B's record");
        let again = resume_with(&resume, &source).expect("B's resume parks");
        assert_eq!(again.outcome(), RunOutcome::Parked, "row {row}: {again:#?}");
        until_released(&repo, &run.run_id);

        let resume = resume_offering(held, "The widget's task is edited as the offer read it.");
        let refused = match resume_with(&resume, &source) {
            Ok(report) => panic!(
                "row {row}: the held offer is refused, as it read t1 before B's amendment: \
                 {report:#?}"
            ),
            Err(error) => error.to_string(),
        };
        assert!(
            refused.contains(refusal),
            "row {row}: the held offer is refused over task 0: {refused}"
        );
        let amended: Vec<serde_json::Value> = log_events(&repo, &run.run_id)
            .into_iter()
            .filter(|event| event["event"] == "plan_amended")
            .map(|event| event["data"].clone())
            .collect();
        assert_eq!(
            amended,
            [serde_json::to_value(&b).expect("B's record as JSON")],
            "row {row}: the log holds B's `plan_amended` alone"
        );
        until_released(&repo, &run.run_id);

        let observed = crate::engine::topology::observe::observe(&repo, &run.run_id)
            .expect("the run is observed")
            .expect("a schema-4 run");
        let registry = observed.registry().expect("the run's registry");
        let key = registry.key_of("t1").expect("t1's key");
        let spec = &registry.get(key).expect("t1's entry").spec;
        let [
            AmendOp::EditSpec {
                title,
                body,
                acceptance,
                path_hints,
                ..
            },
        ] = b.ops.as_slice()
        else {
            panic!("row {row}: B edits one task");
        };
        assert_eq!(
            (&spec.title, &spec.body, &spec.acceptance, &spec.path_hints),
            (title, body, acceptance, path_hints),
            "row {row}: t1's text replays as B left it"
        );
    }
}

#[test]
fn an_offer_held_while_another_task_is_amended_is_applied() {
    let a_body = "Produce the contract, with its version.";
    let b_body = "Consume the contract into the report.";
    let (tree, repo) = temp_engine_repo("topology-amend-another-task");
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
    let offered = |name: &str, text: &str| {
        let file = tree.path().join(name);
        fs_write(&file, text).expect("the edit file");
        crate::amend::offer(&repo, &run.run_id, &file).expect("the offer composes")
    };
    let resume_offering = |offer: crate::amend::Offer, basis: &str| {
        let mut resume = resume_options(&repo, &run.run_id);
        resume.private_root = None;
        let applied = offer.apply_to(basis.to_owned(), &mut resume);
        assert!(
            matches!(applied, Ok(true)),
            "the offer applies: {applied:?}"
        );
        resume
    };
    let amendments = || {
        log_events(&repo, &run.run_id)
            .iter()
            .filter(|event| event["event"] == "plan_amended")
            .count()
    };

    let held = offered(
        "edit-a.md",
        &format!("## Produce\n<!-- upstroke: id=t1 -->\n{a_body}\n"),
    );

    let resume = resume_offering(
        offered(
            "edit-b.md",
            &format!("## Consume\n<!-- upstroke: id=t2 -->\n{b_body}\n"),
        ),
        "The consuming task gains a new body.",
    );
    let again = resume_with(&resume, &source).expect("B's resume parks");
    assert_eq!(again.outcome(), RunOutcome::Parked, "{again:#?}");
    until_released(&repo, &run.run_id);
    assert_eq!(amendments(), 1, "B's resume appended its `plan_amended`");

    let resume = resume_offering(held, "The producing task gains a new body.");
    let again = match resume_with(&resume, &source) {
        Ok(report) => report,
        Err(error) => panic!(
            "A's offer read t1 alone, and B amended t2, so A's resume is not refused: {error}"
        ),
    };
    assert_eq!(again.outcome(), RunOutcome::Parked, "{again:#?}");
    until_released(&repo, &run.run_id);
    assert_eq!(
        amendments(),
        2,
        "the log holds B's and A's `plan_amended` records"
    );

    let observed = crate::engine::topology::observe::observe(&repo, &run.run_id)
        .expect("the run is observed")
        .expect("a schema-4 run");
    let registry = observed.registry().expect("the run's registry");
    let body_of = |id: &str| {
        let key = registry.key_of(id).expect("the task's key");
        registry
            .get(key)
            .expect("the task's entry")
            .spec
            .body
            .clone()
    };
    assert_eq!(body_of("t1"), a_body, "t1's body is A's");
    assert_eq!(body_of("t2"), b_body, "t2's body is still B's");
}

#[test]
fn a_held_offer_of_two_edits_is_refused_naming_its_first_changed_task_in_its_own_order() {
    let refusal = "this resume's amendment was composed over a task this log does not hold as the \
                   offer read it: task 1's recorded entry differs, in its id, in its title, body, \
                   acceptance or path hints, or in another field. An offer lists what its edits \
                   change in the task it read, and its record replaces that task's text whole, so \
                   it is not appended over a task the offer did not read. The amendment was not \
                   appended by this resume and nothing was dispatched. A new offer of the edit \
                   reads the run as it stands: it lists what the edit changes now, or is refused \
                   as already applied if this amendment is in the log";
    let plan = "## Produce\n<!-- upstroke: id=t1 depends= out=contract -->\n\
                Produce the contract.\n\n\
                ## Consume\n<!-- upstroke: id=t2 depends=t1 needs=contract out=report -->\n\
                Old body.\n";
    let produce = |body: &str| format!("## Produce\n<!-- upstroke: id=t1 -->\n{body}\n");
    let consume = |body: &str| format!("## Consume\n<!-- upstroke: id=t2 -->\n{body}\n");
    let a_produce = "Produce the contract, with its version.";
    let a_consume = "Consume the contract into the report.";
    let b_produce = "Produce the contract, with its schema.";
    let b_consume = "Consume the contract into the summary.";
    let rows = [
        (
            "i",
            format!("{}\n{}", produce(a_produce), consume(a_consume)),
            consume(b_consume),
            ("Produce the contract.", b_consume),
        ),
        (
            "ii",
            format!("{}\n{}", consume(a_consume), produce(a_produce)),
            format!("{}\n{}", produce(b_produce), consume(b_consume)),
            (b_produce, b_consume),
        ),
    ];
    for (row, a, b, (t1_body, t2_body)) in rows {
        let (tree, repo) = temp_engine_repo(&format!("topology-amend-own-order-{row}"));
        seed(&repo, plan, None);
        let stub = ObservedStub::new(1);
        let source = BorrowedObserved(&stub);
        let run = run_with(&topology_options(&repo), &source).expect("the run parks");
        assert_eq!(run.outcome(), RunOutcome::Parked, "row {row}: {run:#?}");
        until_released(&repo, &run.run_id);
        let offered = |name: &str, text: &str| {
            let file = tree.path().join(name);
            fs_write(&file, text).expect("the edit file");
            crate::amend::offer(&repo, &run.run_id, &file).expect("the offer composes")
        };
        let resume_offering = |offer: crate::amend::Offer, basis: &str| {
            let mut resume = resume_options(&repo, &run.run_id);
            resume.private_root = None;
            let applied = offer.apply_to(basis.to_owned(), &mut resume);
            assert!(
                matches!(applied, Ok(true)),
                "row {row}: the offer applies: {applied:?}"
            );
            resume
        };

        let held = offered("edit-a.md", &a);
        let resume = resume_offering(offered("edit-b.md", &b), "The tasks gain other bodies.");
        let b_record = resume.amendment.clone().expect("B's record");
        let again = resume_with(&resume, &source).expect("B's resume parks");
        assert_eq!(again.outcome(), RunOutcome::Parked, "row {row}: {again:#?}");
        until_released(&repo, &run.run_id);

        let resume = resume_offering(held, "Both tasks gain new bodies.");
        let refused = match resume_with(&resume, &source) {
            Ok(report) => panic!(
                "row {row}: the held offer is refused, as B amended t2 after the offer read it: \
                 {report:#?}"
            ),
            Err(error) => error.to_string(),
        };
        assert!(
            refused.contains(refusal),
            "row {row}: the held offer is refused naming task 1, its first changed task in the \
             offer's own order: {refused}"
        );
        let amended: Vec<serde_json::Value> = log_events(&repo, &run.run_id)
            .into_iter()
            .filter(|event| event["event"] == "plan_amended")
            .map(|event| event["data"].clone())
            .collect();
        assert_eq!(
            amended,
            [serde_json::to_value(&b_record).expect("B's record as JSON")],
            "row {row}: the log holds B's `plan_amended` alone"
        );
        until_released(&repo, &run.run_id);

        let observed = crate::engine::topology::observe::observe(&repo, &run.run_id)
            .expect("the run is observed")
            .expect("a schema-4 run");
        let registry = observed.registry().expect("the run's registry");
        for (id, title, body) in [("t1", "Produce", t1_body), ("t2", "Consume", t2_body)] {
            let key = registry.key_of(id).expect("the task's key");
            let spec = &registry.get(key).expect("the task's entry").spec;
            assert_eq!(
                (spec.title.as_str(), spec.body.as_str()),
                (title, body),
                "row {row}: {id} replays as B left it"
            );
        }
    }
}

#[test]
fn an_offer_composed_after_an_amendment_is_applied_and_lists_what_its_file_changes_now() {
    let section =
        |title: &str, body: &str| format!("## {title}\n<!-- upstroke: id=t1 -->\n{body}\n");
    let (tree, repo) = temp_engine_repo("topology-amend-composed-after");
    seed(&repo, &section("Original title", "Original body."), None);
    let stub = ObservedStub::new(1);
    let source = BorrowedObserved(&stub);
    let run = run_with(&topology_options(&repo), &source).expect("the run parks");
    assert_eq!(run.outcome(), RunOutcome::Parked, "{run:#?}");
    until_released(&repo, &run.run_id);
    let offered = |name: &str, title: &str, body: &str| {
        let file = tree.path().join(name);
        fs_write(&file, section(title, body)).expect("the edit file");
        crate::amend::offer(&repo, &run.run_id, &file).expect("the offer composes")
    };
    let resume_offering = |offer: crate::amend::Offer, basis: &str| {
        let mut resume = resume_options(&repo, &run.run_id);
        resume.private_root = None;
        let applied = offer.apply_to(basis.to_owned(), &mut resume);
        assert!(
            matches!(applied, Ok(true)),
            "the offer applies: {applied:?}"
        );
        resume
    };
    let amendments = || {
        log_events(&repo, &run.run_id)
            .iter()
            .filter(|event| event["event"] == "plan_amended")
            .count()
    };

    let resume = resume_offering(
        offered("edit-b.md", "Original title", "New body."),
        "The widget's task gains a new body.",
    );
    let again = resume_with(&resume, &source).expect("B's resume parks");
    assert_eq!(again.outcome(), RunOutcome::Parked, "{again:#?}");
    until_released(&repo, &run.run_id);
    assert_eq!(amendments(), 1, "B's resume appended its `plan_amended`");

    let offer = offered("edit-a.md", "New title", "Original body.");
    let render = offer.render();
    assert!(
        render
            .lines()
            .any(|line| line == "  t1 (task 0): title, body"),
        "A's offer, composed after B's amendment, lists the title and the body its file \
         changes now:\n{render}"
    );
    let resume = resume_offering(offer, "The widget's task gains a new title.");
    let again = match resume_with(&resume, &source) {
        Ok(report) => report,
        Err(error) => panic!(
            "A's offer read t1 as B's amendment left it, so A's resume is not refused: {error}"
        ),
    };
    assert_eq!(again.outcome(), RunOutcome::Parked, "{again:#?}");
    until_released(&repo, &run.run_id);
    assert_eq!(
        amendments(),
        2,
        "the log holds B's and A's `plan_amended` records"
    );

    let observed = crate::engine::topology::observe::observe(&repo, &run.run_id)
        .expect("the run is observed")
        .expect("a schema-4 run");
    let registry = observed.registry().expect("the run's registry");
    let key = registry.key_of("t1").expect("t1's key");
    let spec = &registry.get(key).expect("t1's entry").spec;
    assert_eq!(spec.title, "New title", "t1's title replays as A's");
    assert_eq!(spec.body, "Original body.", "t1's body replays as A's");
}

#[test]
fn held_options_applied_once_are_refused_as_composed_over_other_text_and_a_new_offer_as_already_applied()
 {
    use crate::topology::events::{AmendOp, AmendmentAuthor, AmendmentId, PlanAmended};
    use crate::topology::fold::AmendmentRefusal;

    let refusal = "this resume's amendment was composed over a task this log does not hold as the \
                   offer read it: task 0's recorded entry differs, in its id, in its title, body, \
                   acceptance or path hints, or in another field. An offer lists what its edits \
                   change in the task it read, and its record replaces that task's text whole, so \
                   it is not appended over a task the offer did not read. The amendment was not \
                   appended by this resume and nothing was dispatched. A new offer of the edit \
                   reads the run as it stands: it lists what the edit changes now, or is refused \
                   as already applied if this amendment is in the log";
    let section =
        |title: &str, body: &str| format!("## {title}\n<!-- upstroke: id=t1 -->\n{body}\n");
    let basis = "The widget's task gains a new title.";
    let (tree, repo) = temp_engine_repo("topology-amend-held-options");
    seed(&repo, &section("Original title", "Original body."), None);
    let stub = ObservedStub::new(1);
    let source = BorrowedObserved(&stub);
    let run = run_with(&topology_options(&repo), &source).expect("the run parks");
    assert_eq!(run.outcome(), RunOutcome::Parked, "{run:#?}");
    until_released(&repo, &run.run_id);
    let a = tree.path().join("edit-a.md");
    fs_write(&a, section("New title", "Original body.")).expect("the edit file A");
    let offered_anew = || {
        let mut resume = resume_options(&repo, &run.run_id);
        resume.private_root = None;
        let offer = crate::amend::offer(&repo, &run.run_id, &a).expect("A's offer composes");
        let applied = offer.apply_to(basis.to_owned(), &mut resume);
        assert!(
            matches!(applied, Ok(true)),
            "A's offer applies to the options: {applied:?}"
        );
        resume
    };
    let amended = || -> Vec<serde_json::Value> {
        log_events(&repo, &run.run_id)
            .into_iter()
            .filter(|event| event["event"] == "plan_amended")
            .map(|event| event["data"].clone())
            .collect()
    };

    let options = offered_anew();
    let held = options.clone();
    let a_record = options.amendment.clone().expect("A's record");
    let again = resume_with(&options, &source).expect("the first resume parks");
    assert_eq!(again.outcome(), RunOutcome::Parked, "{again:#?}");
    until_released(&repo, &run.run_id);
    assert_eq!(
        amended(),
        [serde_json::to_value(&a_record).expect("A's record as JSON")],
        "the first resume appended A's `plan_amended`"
    );

    let refused = match resume_with(&held, &source) {
        Ok(report) => panic!(
            "the clone is refused, as its offer read t1 before the first resume amended it: \
             {report:#?}"
        ),
        Err(error) => error.to_string(),
    };
    assert!(
        refused.contains(refusal),
        "the clone is refused over task 0: {refused}"
    );
    assert_eq!(
        amended().len(),
        1,
        "the refused clone appended no `plan_amended`"
    );
    until_released(&repo, &run.run_id);

    let resume = offered_anew();
    let refused = match resume_with(&resume, &source) {
        Ok(report) => panic!("A's file offered anew is refused as already applied: {report:#?}"),
        Err(error) => error.to_string(),
    };
    let already = AmendmentRefusal::AlreadyApplied.to_string();
    assert!(
        refused.contains(&already),
        "A's file offered anew under the same basis is refused for `{already}`: {refused}"
    );
    assert_eq!(
        amended().len(),
        1,
        "the offer refused as already applied appended no `plan_amended`"
    );
    until_released(&repo, &run.run_id);

    let observed = crate::engine::topology::observe::observe(&repo, &run.run_id)
        .expect("the run is observed")
        .expect("a schema-4 run");
    let registry = observed.registry().expect("the run's registry");
    let key = registry.key_of("t1").expect("t1's key");
    let spec = registry.get(key).expect("t1's entry").spec.clone();
    let mut restoring = resume_options(&repo, &run.run_id);
    restoring.private_root = None;
    restoring.amendment = Some(PlanAmended {
        amendment: AmendmentId(format!("a-{}", "e".repeat(32))),
        author: AmendmentAuthor::Human {
            via: "resume --amend".to_owned(),
        },
        basis: "The widget's task takes its original title back.".to_owned(),
        ops: vec![AmendOp::EditSpec {
            key,
            title: "Original title".to_owned(),
            body: spec.body,
            acceptance: spec.acceptance,
            path_hints: spec.path_hints,
        }],
    });
    let restored = restoring.amendment.clone().expect("the restoring record");
    let again = resume_with(&restoring, &source).expect("the restoring resume parks");
    assert_eq!(again.outcome(), RunOutcome::Parked, "{again:#?}");
    until_released(&repo, &run.run_id);

    let observed = crate::engine::topology::observe::observe(&repo, &run.run_id)
        .expect("the restored run is observed")
        .expect("a schema-4 run");
    let registry = observed.registry().expect("the run's registry");
    let entry = registry.get(key).expect("t1's entry");
    assert_eq!(
        held.composed_over.as_deref(),
        Some(std::slice::from_ref(entry)),
        "t1's entry is again the one the held options were composed over"
    );
    let refused = match resume_with(&held, &source) {
        Ok(report) => panic!(
            "the clone, resumed again, is refused, as its amendment is in the log: {report:#?}"
        ),
        Err(error) => error.to_string(),
    };
    assert!(
        refused.contains(&already),
        "the clone, resumed again over t1 as its offer read it, is refused for `{already}`: \
         {refused}"
    );
    assert!(
        !refused.contains("this resume's amendment was composed over a task"),
        "the clone, resumed again, passes the resume's own comparison: {refused}"
    );
    assert_eq!(
        amended(),
        [
            serde_json::to_value(&a_record).expect("A's record as JSON"),
            serde_json::to_value(&restored).expect("the restoring record as JSON"),
        ],
        "the log holds A's and the restoring `plan_amended` records"
    );
    until_released(&repo, &run.run_id);
}

#[test]
fn a_resume_refuses_an_offer_whose_read_entry_is_not_the_logs_with_no_record_between() {
    use crate::ir::TaskId;
    use crate::topology::registry::TaskEntry;

    type Change = fn(&mut TaskEntry);

    let refusal = "this resume's amendment was composed over a task this log does not hold as the \
                   offer read it: task 0's recorded entry differs, in its id, in its title, body, \
                   acceptance or path hints, or in another field. An offer lists what its edits \
                   change in the task it read, and its record replaces that task's text whole, so \
                   it is not appended over a task the offer did not read. The amendment was not \
                   appended by this resume and nothing was dispatched. A new offer of the edit \
                   reads the run as it stands: it lists what the edit changes now, or is refused \
                   as already applied if this amendment is in the log";
    let section =
        |title: &str, body: &str| format!("## {title}\n<!-- upstroke: id=t1 -->\n{body}\n");
    let rows: [(&str, Change); 2] = [
        ("a", |entry| entry.display_id = TaskId::from("t9")),
        ("b", |entry| entry.spec.body = "Other body.".to_owned()),
    ];
    let basis = "The widget's task gains a new title.";
    for (row, change) in rows {
        let (tree, repo) = temp_engine_repo(&format!("topology-amend-read-entry-{row}"));
        seed(&repo, &section("Original title", "Original body."), None);
        let stub = ObservedStub::new(1);
        let source = BorrowedObserved(&stub);
        let run = run_with(&topology_options(&repo), &source).expect("the run parks");
        assert_eq!(run.outcome(), RunOutcome::Parked, "row {row}: {run:#?}");
        until_released(&repo, &run.run_id);

        let a = tree.path().join("edit-a.md");
        fs_write(&a, section("New title", "Original body.")).expect("the edit file A");
        let offer = crate::amend::offer(&repo, &run.run_id, &a).expect("A's offer composes");
        let mut resume = resume_options(&repo, &run.run_id);
        resume.private_root = None;
        let applied = offer.apply_to(basis.to_owned(), &mut resume);
        assert!(
            matches!(applied, Ok(true)),
            "row {row}: A's offer applies to the options: {applied:?}"
        );
        let read = match resume.composed_over.as_deref() {
            Some([read]) => read.clone(),
            other => panic!("row {row}: A's offer read one task: {other:?}"),
        };
        let mut changed = read.clone();
        change(&mut changed);
        assert_ne!(changed, read, "row {row}: the read entry is changed");
        resume.composed_over = Some(vec![changed]);

        let refused = match resume_with(&resume, &source) {
            Ok(report) => panic!(
                "row {row}: the resume is refused, as the entry its options hold is not the \
                 log's: {report:#?}"
            ),
            Err(error) => error.to_string(),
        };
        assert!(
            refused.contains(refusal),
            "row {row}: the resume is refused over task 0: {refused}"
        );
        let events = log_events(&repo, &run.run_id);
        assert!(
            events.iter().all(|event| event["event"] != "plan_amended"),
            "row {row}: the refused resume appended no `plan_amended`"
        );
        let last = events.last().expect("the log's last record");
        assert_eq!(
            last["event"], "run_resumed",
            "row {row}: the log's last record is `run_resumed`: {last}"
        );
        until_released(&repo, &run.run_id);
    }
}

#[test]
fn a_key_the_resumed_log_has_not_registered_is_left_to_the_fold() {
    use crate::topology::events::{AmendOp, AmendmentAuthor, AmendmentId, PlanAmended};
    use crate::topology::fold::AmendmentRefusal;
    use crate::topology::registry::TaskKey;

    let (_tree, repo) = temp_engine_repo("topology-amend-unregistered-read");
    seed(
        &repo,
        "## Original title\n<!-- upstroke: id=t1 -->\nOriginal body.\n",
        None,
    );
    let stub = ObservedStub::new(1);
    let source = BorrowedObserved(&stub);
    let run = run_with(&topology_options(&repo), &source).expect("the run parks");
    assert_eq!(run.outcome(), RunOutcome::Parked, "{run:#?}");
    until_released(&repo, &run.run_id);

    let observed = crate::engine::topology::observe::observe(&repo, &run.run_id)
        .expect("the parked run is observed")
        .expect("a schema-4 run");
    let registry = observed.registry().expect("the run's registry");
    let key = registry.key_of("t1").expect("t1's key");
    let entry = registry.get(key).expect("t1's entry");
    assert!(
        registry.get(TaskKey(999)).is_none(),
        "the log registers no task 999"
    );
    let mut read = entry.clone();
    read.key = TaskKey(999);
    let mut resume = resume_options(&repo, &run.run_id);
    resume.private_root = None;
    resume.amendment = Some(PlanAmended {
        amendment: AmendmentId("a-55555555555555555555555555555555".to_owned()),
        author: AmendmentAuthor::Human {
            via: "resume --amend".to_owned(),
        },
        basis: "The widget's task is offered under a key the log has not registered.".to_owned(),
        ops: vec![AmendOp::EditSpec {
            key: TaskKey(999),
            title: entry.spec.title.clone(),
            body: entry.spec.body.clone(),
            acceptance: entry.spec.acceptance.clone(),
            path_hints: entry.spec.path_hints.clone(),
        }],
    });
    resume.composed_over = Some(vec![read]);

    let refused = match resume_with(&resume, &source) {
        Ok(report) => panic!("the record naming task 999 is refused by the fold: {report:#?}"),
        Err(error) => error.to_string(),
    };
    let unregistered = AmendmentRefusal::UnregisteredKey { key: 999 }.to_string();
    assert!(
        refused.contains(&unregistered),
        "the record naming task 999 is refused for `{unregistered}`: {refused}"
    );
    assert!(
        !refused.contains("composed over a task this log does not hold"),
        "the resume's own comparison leaves an entry the log does not hold to the fold: {refused}"
    );
    assert!(
        log_events(&repo, &run.run_id)
            .iter()
            .all(|event| event["event"] != "plan_amended"),
        "the refused record appended no `plan_amended`"
    );
    until_released(&repo, &run.run_id);
}

#[cfg(unix)]
const INHERITED_COMMON_IMAGE: &str = "upstroke-tests/inherited-common:1";
#[cfg(unix)]
const INHERITED_COMMON_REFUSALS: &str = "UPSTROKE_INHERITED_COMMON_REFUSALS";

#[cfg(unix)]
fn run_directory_names(repo: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(rundir::runs_root(repo))
        .expect("the runs root")
        .map(|entry| {
            entry
                .expect("an entry of the runs root")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    names.sort();
    names
}

#[cfg(unix)]
fn record_a_container_runner_mounting(repo: &Path, run_id: &str, mounts: &[(&Path, &str)]) {
    use crate::topology::events::{
        ImageIdentity, MountSourceIdentity, MountSourceKind, RecordedMount, RunnerContract,
        RunnerKind, RunnerPolicy, TopologyEvent, TopologyEventBody,
    };
    use std::os::unix::fs::MetadataExt as _;

    let runner = RunnerPolicy {
        kind: RunnerKind::Container,
        policy: RunnerContract::ContainerV1,
        image: Some(ImageIdentity {
            reference: INHERITED_COMMON_IMAGE.to_owned(),
            id: format!("sha256:{}", "a".repeat(64)),
            digest: None,
        }),
        credential_volumes: Some(std::collections::BTreeMap::new()),
        mounts: mounts
            .iter()
            .map(|(source, target)| {
                let canonical = fs::canonicalize(source).expect("the mounted directory resolves");
                let metadata = fs::metadata(&canonical).expect("the mounted directory");
                RecordedMount {
                    source: canonical.to_str().expect("a UTF-8 source").to_owned(),
                    target: (*target).to_owned(),
                    read_only: false,
                    source_identity: MountSourceIdentity::Unix {
                        kind: MountSourceKind::Directory,
                        device: metadata.dev(),
                        inode: metadata.ino(),
                    },
                }
            })
            .collect(),
    };
    let log = rundir::public_dir(repo, run_id).join("events.jsonl");
    let bytes = fs::read(&log).expect("the parked run's log");
    let end = bytes
        .iter()
        .position(|byte| *byte == b'\n')
        .expect("a committed first line");
    let (first, rest) = bytes.split_at(end);
    let first = std::str::from_utf8(first).expect("a UTF-8 first line");
    let event: TopologyEvent = serde_json::from_str(first).expect("the first line is an event");
    let TopologyEventBody::RunStarted { data } = event.body else {
        panic!("the first line is not `run_started`: {first}");
    };
    let recorded = serde_json::to_string(&data.runner).expect("the recorded runner serializes");
    assert_eq!(
        first.matches(&recorded).count(),
        1,
        "the first line spells its runner `{recorded}` exactly once: {first}"
    );
    let mut planted = first
        .replacen(
            &recorded,
            &serde_json::to_string(&runner).expect("the container runner serializes"),
            1,
        )
        .into_bytes();
    planted.extend_from_slice(rest);
    fs_write(&log, planted).expect("the container runner recorded");
}

#[cfg(unix)]
#[test]
fn a_mount_inside_an_inherited_common_directory_is_refused_by_run_and_resume_before_the_runtime_is_asked()
 {
    let (tree, repo) = temp_engine_repo("inherited-common-mount");
    git_in(&repo, &["config", "maintenance.auto", "false"]);
    let source = SharedTopologyStubs(std::sync::Arc::new(TopologyStub::new(
        TOPOLOGY_STUB_EDIT,
        1,
    )));
    let parked = run_with(&topology_options(&repo), &source).expect("the run parks");
    assert_eq!(parked.outcome(), RunOutcome::Parked, "{parked:#?}");
    until_released(&repo, &parked.run_id);

    let common = repo.with_file_name("common");
    copy_tree_for_a_layout(&repo.join(".git"), &common);
    let refs = common.join("refs");
    fs_write(
        repo.with_file_name("container.toml"),
        format!(
            "[runner]\nkind = \"container\"\nimage = \"{INHERITED_COMMON_IMAGE}\"\n\
             mounts = [{{ source = \"{}\", target = \"/data\", read_only = false }}]\n",
            refs.display()
        ),
    )
    .expect("a container configuration mounting the common directory's refs");
    record_a_container_runner_mounting(&repo, &parked.run_id, &[(refs.as_path(), "/data")]);

    let bin = tree.path().join("bin");
    fs_create_dir(&bin).expect("the stub runtime's directory");
    let asked = tree.path().join("runtime-asked");
    crate::runner::container::write_program_in_its_own_process(
        &bin.join(crate::runner::container::DOCKER_PROGRAM),
        &format!(
            "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{}'\nexit 93\n",
            asked.display()
        ),
    );
    let inherited = std::env::var_os("PATH").unwrap_or_default();
    let path = std::env::join_paths(std::iter::once(bin).chain(std::env::split_paths(&inherited)))
        .expect("a PATH with the stub runtime first");

    let log = rundir::public_dir(&repo, &parked.run_id).join("events.jsonl");
    let before = fs::read(&log).expect("the recorded log");
    let runs = run_directory_names(&repo);
    for (spelling, value) in [
        ("absolute", common.as_os_str()),
        ("relative", std::ffi::OsStr::new("../common")),
    ] {
        let refusals = tree.path().join(format!("refusals-{spelling}"));
        let ended = crate::agent::proc::test_support::run_test_isolated(
            "engine::tests::amendments_and_mounts::inherited_common_dir_mount_child",
            &[
                ("GIT_COMMON_DIR", value),
                ("PATH", path.as_os_str()),
                (INHERITED_RUN_ROOT, repo.as_os_str()),
                (INHERITED_RUN_ID, std::ffi::OsStr::new(&parked.run_id)),
                (INHERITED_COMMON_REFUSALS, refusals.as_os_str()),
            ],
            Duration::from_secs(300),
        );
        assert!(
            ended.status.is_some_and(|status| status.success())
                && ended.stdout.contains("1 passed"),
            "under the {spelling} GIT_COMMON_DIR the run and the resume refused the mount: {ended}"
        );
        let said = fs::read_to_string(&refusals).unwrap_or_else(|error| {
            panic!("the {spelling} cell's child recorded no refusals ({error}): {ended}")
        });
        let canonical = fs::canonicalize(&common).expect("the relocated common directory");
        assert_eq!(
            said.matches(&format!("lies inside `{}`", canonical.display()))
                .count(),
            2,
            "the {spelling} GIT_COMMON_DIR: both refusals name the common directory:\n{said}"
        );
    }
    assert!(
        !asked.exists(),
        "the container runtime was asked: {}",
        fs::read_to_string(&asked).unwrap_or_default()
    );
    assert_eq!(
        fs::read(&log).expect("the recorded log"),
        before,
        "a refused command wrote the recorded log"
    );
    assert_eq!(
        run_directory_names(&repo),
        runs,
        "a refused run created a run directory"
    );
}

#[cfg(unix)]
#[test]
#[ignore = "subprocess helper"]
fn inherited_common_dir_mount_child() {
    let Some(repo) = std::env::var_os(INHERITED_RUN_ROOT).map(PathBuf::from) else {
        return;
    };
    let run_id = std::env::var_os(INHERITED_RUN_ID)
        .and_then(|id| id.into_string().ok())
        .expect("the recorded run's id");
    let common =
        fs::canonicalize(repo.with_file_name("common")).expect("the relocated common directory");
    let names_the_common_directory = |said: &str| {
        said.contains(&format!("lies inside `{}`", common.display()))
            && said.contains("authoritative Git")
    };
    let source = SharedTopologyStubs(std::sync::Arc::new(TopologyStub::new(
        TOPOLOGY_STUB_EDIT,
        0,
    )));

    // The parent asserts on the machine's own runtime, so this must not meet the unarmed double.
    let _armed = crate::engine::topology::entry::container_runtime::arm(
        &crate::runner::container::observed::Journal::default(),
    );
    let mut opts = topology_options(&repo);
    opts.config_path = Some(repo.with_file_name("container.toml"));
    let refused = run_with(&opts, &source).expect_err("a fresh run refuses the configured mount");
    let said = refused.to_string();
    assert!(
        said.contains("[runner] the mount") && names_the_common_directory(&said),
        "the fresh run: {said}"
    );

    let refused = resume_with(&resume_options(&repo, &run_id), &source)
        .expect_err("a resume refuses the recorded mount");
    let resumed = refused.to_string();
    assert!(
        resumed.contains(&format!("run `{run_id}` records the mount"))
            && names_the_common_directory(&resumed)
            && resumed.contains("nothing was published, locked or written"),
        "the resume: {resumed}"
    );
    let refusals =
        std::env::var_os(INHERITED_COMMON_REFUSALS).expect("the parent names the refusals' file");
    fs_write(refusals, format!("{said}\n{resumed}\n")).expect("the refusals recorded");
}

#[cfg(unix)]
const RECORDED_TARGET_REFUSAL: &str = "UPSTROKE_RECORDED_TARGET_REFUSAL";

#[cfg(unix)]
#[test]
fn a_recorded_mount_whose_target_a_fresh_run_refuses_is_refused_by_the_resume_before_the_runtime_is_asked()
 {
    use crate::runner::container::resolve::fixtures::REFUSED_RECORDED_TARGETS;

    let (tree, repo) = temp_engine_repo("recorded-target-resume");
    git_in(&repo, &["config", "maintenance.auto", "false"]);
    let source = SharedTopologyStubs(std::sync::Arc::new(TopologyStub::new(
        TOPOLOGY_STUB_EDIT,
        1,
    )));
    let parked = run_with(&topology_options(&repo), &source).expect("the run parks");
    assert_eq!(parked.outcome(), RunOutcome::Parked, "{parked:#?}");
    until_released(&repo, &parked.run_id);

    let shared = tree.path().join("shared");
    fs_create_dir(&shared).expect("a directory the record mounts");
    let bin = tree.path().join("bin");
    fs_create_dir(&bin).expect("the stub runtime's directory");
    let asked = tree.path().join("runtime-asked");
    crate::runner::container::write_program_in_its_own_process(
        &bin.join(crate::runner::container::DOCKER_PROGRAM),
        &format!(
            "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{}'\nexit 93\n",
            asked.display()
        ),
    );
    let inherited = std::env::var_os("PATH").unwrap_or_default();
    let path = std::env::join_paths(std::iter::once(bin).chain(std::env::split_paths(&inherited)))
        .expect("a PATH with the stub runtime first");

    let log = rundir::public_dir(&repo, &parked.run_id).join("events.jsonl");
    let runs = run_directory_names(&repo);
    for (index, (targets, needle)) in REFUSED_RECORDED_TARGETS.iter().enumerate() {
        let mounts: Vec<(&Path, &str)> = targets
            .iter()
            .map(|target| (shared.as_path(), *target))
            .collect();
        record_a_container_runner_mounting(&repo, &parked.run_id, &mounts);
        let before = fs::read(&log).expect("the log recording the container runner");
        let refusal = tree.path().join(format!("refusal-{index}"));
        let ended = crate::agent::proc::test_support::run_test_isolated(
            "engine::tests::amendments_and_mounts::recorded_target_resume_child",
            &[
                ("PATH", path.as_os_str()),
                (INHERITED_RUN_ROOT, repo.as_os_str()),
                (INHERITED_RUN_ID, std::ffi::OsStr::new(&parked.run_id)),
                (RECORDED_TARGET_REFUSAL, refusal.as_os_str()),
            ],
            Duration::from_secs(300),
        );
        assert!(
            ended.status.is_some_and(|status| status.success())
                && ended.stdout.contains("1 passed"),
            "{targets:?}: an isolated child resumed the run under the stub runtime: {ended}"
        );
        let said = fs::read_to_string(&refusal).unwrap_or_else(|error| {
            panic!("{targets:?}: the child recorded no refusal ({error}): {ended}")
        });
        assert!(
            said.contains(&format!("run `{}` records the mount", parked.run_id))
                && said.contains(needle)
                && said.contains("A fresh run refuses that target")
                && said.contains("nothing was published, locked or written"),
            "{targets:?}: the resume refuses the recorded target by the rule a fresh run \
             applies: {said}"
        );
        assert_eq!(
            fs::read(&log).expect("the recorded log"),
            before,
            "{targets:?}: a refused resume wrote the recorded log"
        );
    }
    assert!(
        !asked.exists(),
        "the container runtime was asked: {}",
        fs::read_to_string(&asked).unwrap_or_default()
    );
    assert_eq!(
        run_directory_names(&repo),
        runs,
        "a refused resume created a run directory"
    );
}

#[cfg(unix)]
#[test]
#[ignore = "subprocess helper"]
fn recorded_target_resume_child() {
    let repo = PathBuf::from(
        std::env::var_os(INHERITED_RUN_ROOT).expect("the parent names the recorded repository"),
    );
    let run_id = std::env::var(INHERITED_RUN_ID).expect("the recorded run's UTF-8 id");
    let source = SharedTopologyStubs(std::sync::Arc::new(TopologyStub::new(
        TOPOLOGY_STUB_EDIT,
        0,
    )));
    // The parent asserts on the machine's own runtime, so this must not meet the unarmed double.
    let _armed = crate::engine::topology::entry::container_runtime::arm(
        &crate::runner::container::observed::Journal::default(),
    );
    let refused = resume_with(&resume_options(&repo, &run_id), &source)
        .expect_err("a resume refuses the recorded target");
    let refusal =
        std::env::var_os(RECORDED_TARGET_REFUSAL).expect("the parent names the refusal's file");
    fs_write(refusal, refused.to_string()).expect("the refusal recorded");
}

#[test]
fn opposite_acceptance_criteria_stay_distinguishable_in_the_prompt() {
    let (_tree, repo) = temp_engine_repo("distinct-criteria");
    let accept = "A\u{1f}B";
    let reject = r"A\u{1f}B";
    let criteria = format!("- Accept {accept}\n- Reject {reject}\n");
    seed(
        &repo,
        &format!(
            "## Parser\n<!-- upstroke: id=t1 depends= -->\nParse it.\n\n### Acceptance\n{criteria}"
        ),
        None,
    );
    let stub = ObservedStub::new(1);
    let source = BorrowedObserved(&stub);
    let parked = run_harness(
        &topology_options(&repo),
        &Harness {
            adapters: &source,
            answers: Some(&interaction::UnattendedAnswers),
            sleeper: None,
        },
    )
    .expect("run finishes");
    assert_eq!(parked.outcome(), RunOutcome::Parked);
    let [asked] = parked.questions.as_slice() else {
        panic!("one question")
    };
    assert!(asked.question.context.contains(&criteria));
    let shown = crate::answer::show(&repo, asked.question.id.as_str()).expect("prompt");
    let target = |prefix| {
        shown
            .lines()
            .find_map(|l| l.strip_prefix(prefix))
            .expect("criterion")
    };
    assert_ne!(
        target("- Accept "),
        target("- Reject "),
        "opposite criteria name different inputs"
    );
}
