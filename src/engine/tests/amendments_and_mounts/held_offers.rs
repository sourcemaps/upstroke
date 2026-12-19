#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

pub(super) fn run_an_offer_composed_before_a_later_amendment_of_its_task_is_refused_with_no_amendment_appended()
 {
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

pub(super) fn run_each_of_a_tasks_four_values_is_compared_with_what_the_offer_read() {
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

pub(super) fn run_an_offer_held_while_another_task_is_amended_is_applied() {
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

pub(super) fn run_a_held_offer_of_two_edits_is_refused_naming_its_first_changed_task_in_its_own_order()
 {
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
