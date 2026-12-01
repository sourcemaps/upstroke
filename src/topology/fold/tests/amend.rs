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

#[test]
fn a_parked_task_with_a_queued_candidate_or_a_repair_child_is_not_edited() {
    use crate::topology::fold::check_amendment::AmendmentRefusal;

    let base = sha("base");
    let head = sha("head");
    let proposal = sha("proposal");
    let start = attempt_started(&started(), ALPHA, 0, 1, 0);
    let parked_queued = vec![
        dispatch(ALPHA, 0, &base),
        start.clone(),
        candidate_prepared(ALPHA, 0, &base),
        candidate_created(ALPHA, 0),
        raised("q-queued", ALPHA),
    ];
    let mut rejected = MergeRejected {
        sequence: SequenceId(0),
        candidate: candidate_of(ALPHA, 0),
        rejecting_head: head.clone(),
        disposition: RejectionDisposition::CodeRejected {
            verification: verification_record(Verdict::Rejected),
        },
        repair: repair_spawn(TaskKey(3), ALPHA, ALPHA),
        lease_effect: RejectionLeaseEffect::CreatesLineage {
            root: ALPHA,
            paths: region(ALPHA),
        },
    };
    rejected.repair.entry.deps = Vec::new();
    rejected.repair.entry.display_deps = Vec::new();
    let parked_repairing = vec![
        dispatch(ALPHA, 0, &base),
        start,
        candidate_prepared(ALPHA, 0, &base),
        candidate_created(ALPHA, 0),
        verification_started(ALPHA, 0, 0, &head, &proposal),
        ev(TopologyEventBody::MergeRejected {
            data: Box::new(rejected),
        }),
        raised("q-repair", ALPHA),
    ];
    let mid = edit(MID, "mid", &["src/amended/mid/"]);

    for (conjunct, events, (queued, repair_child), refusal) in [
        (
            "a queued candidate",
            parked_queued,
            (true, false),
            AmendmentRefusal::Queued { key: ALPHA.0 },
        ),
        (
            "a repair child",
            parked_repairing,
            (false, true),
            AmendmentRefusal::RepairChild { key: ALPHA.0 },
        ),
    ] {
        let (fold, log) = folded(&events);
        let alpha = fold.task(ALPHA).expect("alpha is registered");
        assert_eq!(
            (alpha.state, alpha.open().is_none()),
            (TaskState::AwaitingInput, true),
            "the trace to {conjunct} parks alpha on a question, with no generation open"
        );
        let state = fold.state().expect("the run has started");
        assert!(state.open_question_for(ALPHA).is_some());
        let entries = state.registry.entries();
        let has_repair_child = entries
            .iter()
            .any(|entry| entry.lineage.is_some_and(|lineage| lineage.parent == ALPHA));
        let holds_queue = state.queue.holds_task(ALPHA);
        let transaction_open = state.transaction.is_some();
        assert_eq!(
            (holds_queue, transaction_open, has_repair_child),
            (queued, false, repair_child),
            "the trace reaches {conjunct} and no other conjunct of the edit's precondition"
        );

        let amend = amendment(
            "amend-parked",
            vec![edit(ALPHA, "alpha", &["src/amended/alpha/"])],
        );
        assert_eq!(
            refused_live_and_on_replay(&fold, &log, &amend),
            FoldError::AmendmentRefused {
                amendment: "amend-parked".to_owned(),
                refusal,
            },
            "a parked task is not edited while it has {conjunct}"
        );
        accepts(&fold, &amendment("amend-mid", vec![mid.clone()]));
    }
}

#[test]
fn an_amendment_applies_once() {
    use crate::topology::fold::check_amendment::AmendmentRefusal;

    let mut fold = started();
    let mut log = vec![run_started_event()];
    let amend = amendment(
        "amend-once",
        vec![edit(ALPHA, "alpha", &["src/amended/alpha/"])],
    );
    record(&mut fold, &mut log, amend.clone());
    let id = AmendmentId("amend-once".to_owned());
    let applied = fold.state().cloned().expect("the run has started");
    assert!(applied.amendments.contains(&id));

    let already = || FoldError::AmendmentRefused {
        amendment: "amend-once".to_owned(),
        refusal: AmendmentRefusal::AlreadyApplied,
    };
    assert_eq!(
        refused_live_and_on_replay(&fold, &log, &amend),
        already(),
        "the same record again is refused, live and on replay"
    );
    let mid = edit(MID, "mid", &["src/amended/mid/"]);
    let same_id = amendment("amend-once", vec![mid.clone()]);
    assert_eq!(
        refused_live_and_on_replay(&fold, &log, &same_id),
        already(),
        "an id is applied once, whatever its ops edit"
    );
    accepts(&fold, &amendment("amend-mid", vec![mid]));
    let replayed = TopologyFold::replay(inputs(), &log).expect("the log replays");
    assert_eq!(replayed.state(), Some(&applied));
}

#[test]
fn a_record_is_admitted_or_refused_whole() {
    use crate::topology::fold::check_amendment::AmendmentRefusal;

    let base = sha("base");
    let mut fold = started();
    let mut log = vec![run_started_event()];
    record(&mut fold, &mut log, dispatch(ZETA, 0, &base));
    let start = attempt_started(&fold, ZETA, 0, 1, 0);
    record(&mut fold, &mut log, start);
    let unknown = TaskKey(7);
    assert!(fold.task(unknown).is_none());

    let good = edit(ALPHA, "alpha", &["src/amended/alpha/"]);
    let again = edit(ALPHA, "alpha again", &["src/amended/again/"]);
    let stray = edit(unknown, "stray", &["src/amended/stray/"]);
    let zeta = edit(ZETA, "zeta", &["src/amended/zeta/"]);
    for (case, ops, refusal) in [
        ("no op", Vec::new(), AmendmentRefusal::NoOps),
        (
            "a repeated key",
            vec![good.clone(), again],
            AmendmentRefusal::KeyTwice { key: ALPHA.0 },
        ),
        (
            "an unknown key",
            vec![stray.clone()],
            AmendmentRefusal::UnregisteredKey { key: unknown.0 },
        ),
        (
            "a good op beside an unknown key",
            vec![good.clone(), stray],
            AmendmentRefusal::UnregisteredKey { key: unknown.0 },
        ),
        (
            "a good op beside a task in flight",
            vec![good.clone(), zeta],
            AmendmentRefusal::OpenGeneration { key: ZETA.0 },
        ),
    ] {
        let amend = amendment("amend-whole", ops);
        let mut offered = fold.clone();
        if let Ok(delta) = offered.plan_transition(&amend) {
            offered.apply_delta(delta);
        }
        assert_eq!(
            offered.state(),
            fold.state(),
            "a record with {case} leaves the fold's state as it was"
        );
        assert_eq!(
            refused_live_and_on_replay(&fold, &log, &amend),
            FoldError::AmendmentRefused {
                amendment: "amend-whole".to_owned(),
                refusal,
            },
            "a record with {case} is refused whole"
        );
    }

    let whole = amendment("amend-whole", vec![good]);
    record(&mut fold, &mut log, whole);
    let id = AmendmentId("amend-whole".to_owned());
    let state = fold.state().expect("the run has started");
    assert!(state.amendments.contains(&id));
    let alpha = state.registry.get(ALPHA).expect("alpha is registered");
    assert_eq!(alpha.spec.title, "  alpha, amended  ");
    let replayed = TopologyFold::replay(inputs(), &log).expect("the log replays");
    assert_eq!(replayed.state(), fold.state());
}

#[test]
fn an_edit_that_changes_nothing_is_refused() {
    use crate::topology::fold::check_amendment::AmendmentRefusal;

    let mut fold = started();
    let mut log = vec![run_started_event()];
    let state = fold.state().expect("the run has started");
    let entry = state.registry.get(ALPHA).expect("alpha is registered");
    let restated = AmendOp::EditSpec {
        key: ALPHA,
        title: entry.spec.title.clone(),
        body: entry.spec.body.clone(),
        acceptance: entry.spec.acceptance.clone(),
        path_hints: entry.spec.path_hints.clone(),
    };
    let unchanged = |id: &str| FoldError::AmendmentRefused {
        amendment: id.to_owned(),
        refusal: AmendmentRefusal::Unchanged { key: ALPHA.0 },
    };
    let same = amendment("amend-same", vec![restated.clone()]);
    assert_eq!(
        refused_live_and_on_replay(&fold, &log, &same),
        unchanged("amend-same"),
        "an edit that restates its task's text as it stands is refused"
    );
    for field in ["title", "body", "acceptance", "path hints"] {
        let mut op = restated.clone();
        let AmendOp::EditSpec {
            title,
            body,
            acceptance,
            path_hints,
            ..
        } = &mut op;
        match field {
            "title" => title.push_str(" amended"),
            "body" => body.push_str(" amended"),
            "acceptance" => acceptance.push("the amended check passes".to_owned()),
            _ => path_hints.push("src/amended/".to_owned()),
        }
        let one = amendment("amend-one-field", vec![op]);
        assert_eq!(
            fold.plan_transition(&one).err(),
            None,
            "an edit that changes its task's {field} alone is admitted"
        );
    }

    let edited = || vec![edit(ALPHA, "alpha", &["src/amended/alpha/"])];
    let first = amendment("amend-first", edited());
    record(&mut fold, &mut log, first);
    let again = amendment("amend-again", edited());
    assert_eq!(
        refused_live_and_on_replay(&fold, &log, &again),
        unchanged("amend-again"),
        "an edit is compared with its task's text as it now stands"
    );
    let restore = amendment("amend-restore", vec![restated]);
    accepts(&fold, &restore);
}

#[test]
fn a_finished_run_refuses_an_amendment_until_it_resumes() {
    let base = sha("base");
    let start = attempt_started(&started(), ALPHA, 0, 1, 0);
    let failed = settle(
        ALPHA,
        0,
        1,
        AttemptSettlement::Closed {
            transition: SettlementTransition::Failed {
                halts_run: false,
                reason: "  the ladder ran out  ".to_owned(),
            },
            lease: LeaseDisposition::PredictedReleased,
        },
    );
    let declined = answered(
        ALPHA,
        "q-halt",
        Answer4::Declined {
            decline_halts_run: true,
        },
    );
    let complete = vec![
        dispatch(ALPHA, 0, &base),
        start,
        failed,
        run_finished(RunOutcome::Complete, None),
    ];
    let halted = vec![
        raised("q-halt", ALPHA),
        declined,
        run_finished(RunOutcome::Halted, Some(ALPHA)),
    ];
    let parked = vec![
        raised("q-parked-run", ALPHA),
        run_finished(RunOutcome::Parked, None),
    ];
    let amend = amendment(
        "amend-after-end",
        vec![edit(ZETA, "zeta", &["src/amended/zeta/"])],
    );

    for (outcome, events, name) in [
        (RunOutcome::Complete, complete, "complete"),
        (RunOutcome::Halted, halted, "halted"),
        (RunOutcome::Parked, parked.clone(), "parked"),
    ] {
        let (fold, log) = folded(&events);
        assert_eq!(fold.finished(), Some(&outcome));
        let zeta = fold.task(ZETA).expect("zeta is registered");
        assert_eq!(
            (zeta.state, zeta.open().is_none()),
            (TaskState::Pending, true),
            "the {name} run's zeta is a task an edit may reach"
        );
        assert_eq!(
            refused_live_and_on_replay(&fold, &log, &amend),
            FoldError::RunIsOver {
                kind: "plan_amended",
                outcome: name,
            },
            "a {name} run refuses an amendment"
        );
    }

    let (mut fold, mut log) = folded(&parked);
    record(&mut fold, &mut log, resume(container_runner()));
    assert_eq!(
        fold.finished(),
        None,
        "a resume reopens the run its parked outcome ended"
    );
    record(&mut fold, &mut log, amend);
    let state = fold.state().expect("the run has started");
    let zeta = state.registry.get(ZETA).expect("zeta is registered");
    assert_eq!(zeta.spec.title, "  zeta, amended  ");
    let replayed = TopologyFold::replay(inputs(), &log).expect("the log replays");
    assert_eq!(replayed.state(), fold.state());
}

#[test]
fn a_replay_checks_the_recorded_digest_before_an_amendment_applies() {
    let amend = amendment(
        "amend-digest",
        vec![edit(ALPHA, "alpha", &["src/amended/alpha/"])],
    );
    let log = [run_started_event(), amend.clone()];
    let replayed = TopologyFold::replay(inputs(), &log).expect("the log replays");
    let opening = replayed.started().expect("the run has started");
    assert_eq!(opening.registry_digest, registry_digest());
    let registry = replayed.registry().expect("the run has started");
    let alpha = registry.get(ALPHA).expect("alpha is registered");
    assert_eq!(alpha.spec.title, "  alpha, amended  ");
    assert_ne!(
        registry.digest(),
        opening.registry_digest,
        "the registry's digest after the amendment differs from the one `run_started` recorded"
    );

    let forged = ev(TopologyEventBody::RunStarted {
        data: Box::new(RunStarted4 {
            registry_digest: registry.digest(),
            ..run_started()
        }),
    });
    let refused = TopologyFold::replay(inputs(), &[forged, amend]).err();
    assert_eq!(
        refused,
        Some(FoldError::DigestMismatch {
            what: "registry",
            recorded: registry.digest(),
            actual: registry_digest(),
        }),
        "a `run_started` recording the amended digest is refused before the amendment applies"
    );
}

#[test]
fn a_dispatch_refused_against_edited_hints_does_not_call_them_frozen() {
    let base = sha("base");
    let mut fold = started();
    let mut log = vec![run_started_event()];
    let old_region = dispatch(ALPHA, 0, &base);
    accepts(&fold, &old_region);

    let hints = edit(ALPHA, "alpha", &["src/moved/*.rs", "build.rs"]);
    let amend = amendment("amend-hints", vec![hints]);
    record(&mut fold, &mut log, amend);
    let refused = refused_live_and_on_replay(&fold, &log, &old_region);
    let FoldError::MalformedEntry { key, detail, .. } = &refused else {
        panic!("the old region's dispatch is refused as a malformed entry: {refused:?}");
    };
    assert_eq!(*key, ALPHA.0, "the refusal names alpha's key");
    assert!(
        detail.contains("this entry's path hints derive"),
        "the refusal speaks of this entry's path hints: {detail}"
    );
    assert!(
        !detail.contains("frozen"),
        "hints an amendment may have edited are not called frozen: {detail}"
    );
}
