#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

pub(super) fn run_an_offer_composed_after_an_amendment_is_applied_and_lists_what_its_file_changes_now()
 {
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

pub(super) fn run_held_options_applied_once_are_refused_as_composed_over_other_text_and_a_new_offer_as_already_applied()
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

pub(super) fn run_a_resume_refuses_an_offer_whose_read_entry_is_not_the_logs_with_no_record_between()
 {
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

pub(super) fn run_a_key_the_resumed_log_has_not_registered_is_left_to_the_fold() {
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
