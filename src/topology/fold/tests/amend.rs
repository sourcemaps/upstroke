//! Extended notes: `docs/internals/topology/fold/tests/amend.md`

use super::*;

fn amendment(id: &str, ops: Vec<AmendOp>) -> TopologyEvent {
    ev(TopologyEventBody::PlanAmended {
        data: PlanAmended {
            amendment: AmendmentId(id.to_owned()),
            author: AmendmentAuthor::Human {
                via: "  upstroke amend  ".to_owned(),
            },
            basis: "  the plan named the wrong Ünicode module  ".to_owned(),
            ops,
        },
    })
}

fn edit(key: TaskKey, label: &str, path_hints: &[&str]) -> AmendOp {
    AmendOp::EditSpec {
        key,
        title: format!("  {label}, amended  "),
        body: format!("{label}'s amended body names the Ünicode module"),
        acceptance: vec![format!("{label}'s amended check passes")],
        path_hints: path_hints.iter().copied().map(str::to_owned).collect(),
    }
}

#[track_caller]
fn record(fold: &mut TopologyFold, log: &mut Vec<TopologyEvent>, event: TopologyEvent) {
    apply(fold, &event);
    log.push(event);
}

fn zeta_on_its_second_rung(fold: &TopologyFold) -> Vec<TopologyEvent> {
    let base = sha("base");
    let closed = |generation: u32, transition: SettlementTransition| {
        settle(
            ZETA,
            generation,
            1,
            AttemptSettlement::Closed {
                transition,
                lease: LeaseDisposition::PredictedReleased,
            },
        )
    };
    vec![
        dispatch(ZETA, 0, &base),
        attempt_started(fold, ZETA, 0, 1, 0),
        closed(0, SettlementTransition::Retry),
        dispatch(ZETA, 1, &base),
        attempt_started(fold, ZETA, 1, 1, 0),
        closed(1, SettlementTransition::Escalated { rung: 1 }),
        dispatch(ZETA, 2, &base),
        attempt_started(fold, ZETA, 2, 1, 1),
        closed(2, SettlementTransition::Retry),
    ]
}

#[test]
fn an_edit_replaces_four_fields_and_nothing_else() {
    let mut fold = started();
    for event in zeta_on_its_second_rung(&fold) {
        apply(&mut fold, &event);
    }
    queue_candidate(&mut fold, ALPHA, 0);
    apply(&mut fold, &raised("q-amend", MID));
    let zeta = fold.task(ZETA).expect("zeta is registered");
    assert_eq!(
        (zeta.rung, zeta.attempts_on_rung),
        (1, 1),
        "the fixture's zeta has attempted on the rung it escalated to"
    );
    let before = fold.state().cloned().expect("the run has started");
    assert!(before.open_question_for(MID).is_some());
    assert!(before.queue.holds_task(ALPHA));

    let ops = [
        edit(ZETA, "zeta", &["src/amended/zeta/*.rs"]),
        edit(MID, "mid", &["src/amended/mid/", "Cargo.lock"]),
    ];
    let amend = amendment("amend-fields", ops.to_vec());
    apply(&mut fold, &amend);
    let after = fold.state().cloned().expect("the run has started");

    let mut expected = before.registry.entries().to_vec();
    for op in &ops {
        let AmendOp::EditSpec {
            key,
            title,
            body,
            acceptance,
            path_hints,
        } = op;
        let entry = expected.get_mut(key.index()).expect("registered");
        assert_ne!(entry.spec.title, *title);
        assert_ne!(entry.spec.body, *body);
        assert_ne!(entry.spec.acceptance, *acceptance);
        assert_ne!(entry.spec.path_hints, *path_hints);
        entry.spec.title.clone_from(title);
        entry.spec.body.clone_from(body);
        entry.spec.acceptance.clone_from(acceptance);
        entry.spec.path_hints.clone_from(path_hints);
    }
    assert_eq!(
        after.registry.entries(),
        expected.as_slice(),
        "an edit replaces the four fields of the entries it names and nothing else"
    );
    assert_eq!(
        after.tasks, before.tasks,
        "an edit changes no task's state, rung, attempt count or generation"
    );
    assert_eq!(
        after.questions, before.questions,
        "an edit neither opens nor closes a question"
    );
    assert_eq!(
        after.queue, before.queue,
        "an edit neither queues nor drops a candidate"
    );
    assert_eq!(
        after.leases, before.leases,
        "an edit neither grants nor releases a lease"
    );
    let id = AmendmentId("amend-fields".to_owned());
    assert!(after.amendments.contains(&id));
    let mut rest = after;
    rest.registry.clone_from(&before.registry);
    rest.amendments.clone_from(&before.amendments);
    assert_eq!(
        rest, before,
        "an edit moves nothing but the four fields and the applied id"
    );
}

#[test]
fn every_conjunct_of_the_edit_precondition_refuses_alone() {
    use crate::topology::fold::check_amendment::{AmendmentRefusal, EditFacts, edit_refusal};

    let key = MID.0;
    let clear = |state: TaskState| EditFacts {
        key: MID,
        state,
        open_generation: false,
        queued: false,
        owns_transaction: false,
        repair_child: false,
    };
    for state in [
        TaskState::Pending,
        TaskState::Deferred,
        TaskState::AwaitingInput,
    ] {
        assert_eq!(
            edit_refusal(clear(state)),
            None,
            "an edit of a {state:?} task with every fact clear is admitted"
        );
        let alone = |flip: fn(&mut EditFacts)| {
            let mut facts = clear(state);
            flip(&mut facts);
            edit_refusal(facts)
        };
        assert_eq!(
            alone(|facts| facts.open_generation = true),
            Some(AmendmentRefusal::OpenGeneration { key }),
            "an open generation alone refuses an edit of a {state:?} task"
        );
        assert_eq!(
            alone(|facts| facts.queued = true),
            Some(AmendmentRefusal::Queued { key }),
            "a queued candidate alone refuses an edit of a {state:?} task"
        );
        assert_eq!(
            alone(|facts| facts.owns_transaction = true),
            Some(AmendmentRefusal::OwnsTransaction { key }),
            "the open transaction alone refuses an edit of a {state:?} task"
        );
        assert_eq!(
            alone(|facts| facts.repair_child = true),
            Some(AmendmentRefusal::RepairChild { key }),
            "a repair child alone refuses an edit of a {state:?} task"
        );
    }
    for (state, name) in [
        (TaskState::AwaitingMerge, "awaiting merge"),
        (TaskState::AwaitingRepair, "awaiting repair"),
        (TaskState::Merged, "merged"),
        (TaskState::Failed, "failed"),
    ] {
        assert_eq!(
            edit_refusal(clear(state)),
            Some(AmendmentRefusal::WrongState { key, state: name }),
            "an edit of a {state:?} task is refused by its state alone"
        );
    }
}

#[test]
fn an_edit_is_refused_while_a_generation_is_open_and_admitted_once_it_closes() {
    use crate::topology::fold::check_amendment::AmendmentRefusal;

    let base = sha("base");
    let mut fold = started();
    let mut log = vec![run_started_event()];
    let amend = amendment(
        "amend-open",
        vec![edit(ALPHA, "alpha", &["src/amended/alpha/"])],
    );
    let start = attempt_started(&fold, ALPHA, 0, 1, 0);
    let retained = retain(ALPHA, 1, "sess-ÜNI-0042", Epoch(0));
    for (class, event) in [
        ("open with no attempt", dispatch(ALPHA, 0, &base)),
        ("in flight", start),
        ("retained idle", retained),
    ] {
        record(&mut fold, &mut log, event);
        let task = fold.task(ALPHA).expect("alpha is registered");
        assert_eq!(task.state, TaskState::Pending);
        assert_eq!(
            task.open().map(|generation| generation.class.name()),
            Some(class)
        );
        assert_eq!(
            refused_live_and_on_replay(&fold, &log, &amend),
            FoldError::AmendmentRefused {
                amendment: "amend-open".to_owned(),
                refusal: AmendmentRefusal::OpenGeneration { key: ALPHA.0 },
            },
            "an edit is refused while its task's generation is {class}"
        );
    }

    let closed = ev(TopologyEventBody::GenerationClosed {
        data: GenerationClosed {
            key: ALPHA,
            generation: GenerationId(0),
            reason: GenerationCloseReason::WorktreeMissing,
            lease: LeaseDisposition::PredictedReleased,
        },
    });
    record(&mut fold, &mut log, closed);
    assert!(fold.task(ALPHA).is_some_and(|task| task.open().is_none()));
    record(&mut fold, &mut log, amend);
    let replayed = TopologyFold::replay(inputs(), &log).expect("the log replays");
    assert_eq!(replayed.state(), fold.state());
}

#[test]
fn an_edited_path_hint_is_the_region_the_next_dispatch_is_checked_against() {
    let base = sha("base");
    let mut fold = started();
    let mut log = vec![run_started_event()];
    let moved = PathSet::Prefixes {
        paths: vec![GitPath::from("src/moved"), GitPath::from("build.rs")],
    };
    let old_region = dispatch(ALPHA, 0, &base);
    let mut new_region = dispatch(ALPHA, 0, &base);
    if let TopologyEventBody::TaskDispatched { data } = &mut new_region.body {
        data.lease = LeaseGrant::Predicted {
            paths: moved.clone(),
        };
    }
    accepts(&fold, &old_region);
    assert!(matches!(
        refuse(&fold, &new_region),
        FoldError::MalformedEntry { key: 1, .. }
    ));

    let hints = edit(ALPHA, "alpha", &["src/moved/*.rs", "build.rs"]);
    let amend = amendment("amend-hints", vec![hints]);
    record(&mut fold, &mut log, amend);
    assert_eq!(fold.predicted_region(ALPHA), Some(moved));
    assert!(matches!(
        refused_live_and_on_replay(&fold, &log, &old_region),
        FoldError::MalformedEntry { key: 1, .. }
    ));
    record(&mut fold, &mut log, new_region);
    let replayed = TopologyFold::replay(inputs(), &log).expect("the log replays");
    assert_eq!(replayed.state(), fold.state());
}

#[test]
fn an_edit_keeps_the_ladder_position_and_the_open_question() {
    let base = sha("base");
    let mut fold = started();
    let mut log = vec![run_started_event()];
    for event in zeta_on_its_second_rung(&fold) {
        record(&mut fold, &mut log, event);
    }
    record(&mut fold, &mut log, dispatch(ALPHA, 0, &base));
    let start = attempt_started(&fold, ALPHA, 0, 1, 0);
    record(&mut fold, &mut log, start);
    let parked = settle(
        ALPHA,
        0,
        1,
        AttemptSettlement::Closed {
            transition: SettlementTransition::Parked {
                question: question("q-parked", ALPHA),
            },
            lease: LeaseDisposition::PredictedReleased,
        },
    );
    record(&mut fold, &mut log, parked);

    let amend = amendment(
        "amend-ladder",
        vec![
            edit(ZETA, "zeta", &["src/amended/zeta/"]),
            edit(ALPHA, "alpha", &["src/amended/alpha/"]),
        ],
    );
    record(&mut fold, &mut log, amend);

    let zeta = fold.task(ZETA).expect("zeta is registered");
    assert_eq!(
        (zeta.rung, zeta.attempts_on_rung),
        (1, 1),
        "an edit keeps the rung zeta escalated to and the attempt charged on it"
    );
    let alpha = fold.task(ALPHA).expect("alpha is registered");
    assert_eq!(
        (alpha.state, alpha.rung, alpha.attempts_on_rung),
        (TaskState::AwaitingInput, 0, 1),
        "a parked task stays parked, with the attempt it parked on still charged"
    );
    let open = fold.open_questions().expect("the run has started");
    assert!(
        open.contains_key(&QuestionId::from("q-parked")),
        "an edit leaves the parked task's question open"
    );
    assert!(!fold.ready(ALPHA), "a parked task is not dispatched");
    let replayed = TopologyFold::replay(inputs(), &log).expect("the log replays");
    assert_eq!(replayed.state(), fold.state());

    let answer = answered(
        ALPHA,
        "q-parked",
        Answer4::Answered {
            option_index: 0,
            binding_override: None,
        },
    );
    record(&mut fold, &mut log, answer);
    assert_eq!(fold.task_state(ALPHA), Some(TaskState::Pending));
    assert!(
        fold.ready(ALPHA),
        "the question the edit kept is the one its answer closes"
    );
    let next = dispatch_in(&fold, ZETA, 3, &base);
    record(&mut fold, &mut log, next);
    assert!(matches!(
        refuse(&fold, &attempt_started(&fold, ZETA, 3, 1, 0)),
        FoldError::WrongRung { rung: 0, .. }
    ));
    accepts(&fold, &attempt_started(&fold, ZETA, 3, 1, 1));
}

#[test]
fn every_amendment_refusal_names_the_amendment_and_its_values() {
    use crate::topology::fold::check_amendment::AmendmentRefusal;

    let variant = |refusal: AmendmentRefusal| match refusal {
        AmendmentRefusal::EmptyId => "EmptyId",
        AmendmentRefusal::AlreadyApplied => "AlreadyApplied",
        AmendmentRefusal::NoOps => "NoOps",
        AmendmentRefusal::KeyTwice { .. } => "KeyTwice",
        AmendmentRefusal::UnregisteredKey { .. } => "UnregisteredKey",
        AmendmentRefusal::Unchanged { .. } => "Unchanged",
        AmendmentRefusal::WrongState { .. } => "WrongState",
        AmendmentRefusal::OpenGeneration { .. } => "OpenGeneration",
        AmendmentRefusal::Queued { .. } => "Queued",
        AmendmentRefusal::OwnsTransaction { .. } => "OwnsTransaction",
        AmendmentRefusal::RepairChild { .. } => "RepairChild",
    };
    let samples: [(AmendmentRefusal, &[&str]); 11] = [
        (AmendmentRefusal::EmptyId, &[]),
        (AmendmentRefusal::AlreadyApplied, &[]),
        (AmendmentRefusal::NoOps, &[]),
        (AmendmentRefusal::KeyTwice { key: 904 }, &["904"]),
        (AmendmentRefusal::UnregisteredKey { key: 905 }, &["905"]),
        (AmendmentRefusal::Unchanged { key: 906 }, &["906"]),
        (
            AmendmentRefusal::WrongState {
                key: 907,
                state: "state-07",
            },
            &["907", "state-07"],
        ),
        (AmendmentRefusal::OpenGeneration { key: 908 }, &["908"]),
        (AmendmentRefusal::Queued { key: 909 }, &["909"]),
        (AmendmentRefusal::OwnsTransaction { key: 910 }, &["910"]),
        (AmendmentRefusal::RepairChild { key: 911 }, &["911"]),
    ];

    let mut names = BTreeSet::new();
    let mut texts = BTreeSet::new();
    let mut messages = BTreeSet::new();
    for (index, (refusal, values)) in samples.into_iter().enumerate() {
        let name = variant(refusal);
        assert!(
            names.insert(name),
            "two samples are {name}, so some variant goes unmeasured"
        );
        let id = format!("amend-{index:02}");
        let error = FoldError::AmendmentRefused {
            amendment: id.clone(),
            refusal,
        };
        let message = error.to_string();
        assert!(!message.is_empty(), "{name} renders nothing");
        assert!(
            message.contains(&id),
            "{name} drops its amendment `{id}`: {message}"
        );
        let own = refusal.to_string();
        assert!(
            message.contains(&own),
            "{name} does not render its own refusal: {message}"
        );
        for &value in values {
            assert!(
                message.contains(value),
                "{name} drops `{value}` from its message: {message}"
            );
        }
        assert!(
            texts.insert(own),
            "{name} refuses in another refusal's words: {message}"
        );
        assert!(
            messages.insert(message.clone()),
            "{name} reports what another refusal reports: {message}"
        );
    }
    assert_eq!(
        names.len(),
        11,
        "one sample per `AmendmentRefusal` variant; the match above is exhaustive"
    );
}
