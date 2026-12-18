#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

pub(super) fn run_a_resume_handed_an_amendment_appends_it_before_anything_else_and_the_next_worker_reads_the_new_text()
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

pub(super) fn run_a_refused_amendment_ends_the_resume_with_nothing_dispatched_and_the_run_resumes_without_it()
 {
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

pub(super) fn run_an_applied_amendment_is_replayed_and_the_same_edit_offered_again_is_refused_as_unchanged()
 {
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

pub(super) fn run_status_and_the_run_end_report_list_the_amendment_a_resume_appended() {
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
