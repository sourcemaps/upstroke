use super::*;

fn arm_label(step: &Step) -> &'static str {
    match step {
        Step::Poisoned => "Poisoned",
        Step::BudgetExceeded(_) => "BudgetExceeded",
        Step::Integrate { .. } => "Integrate",
        Step::Retry { .. } => "Retry",
        Step::Dispatch {
            continuing: true, ..
        } => "Dispatch (continuing)",
        Step::Dispatch {
            continuing: false, ..
        } => "Dispatch",
        Step::RepairDispatch { .. } => "RepairDispatch",
        Step::Backoff => "Backoff",
        Step::HardBlock { .. } => "HardBlock",
        Step::Closure(_) => "Closure",
        Step::NotStarted => "NotStarted",
        Step::Finished(_) => "Finished",
    }
}

const OFFERS_WORK: &[&str] = &[
    "Integrate",
    "Retry",
    "Dispatch",
    "Dispatch (continuing)",
    "RepairDispatch",
    "Backoff",
    "HardBlock",
];

const OFFERS_NO_WORK: &[&str] = &[
    "Poisoned",
    "BudgetExceeded",
    "Closure",
    "NotStarted",
    "Finished",
];

#[test]
fn every_label_the_arm_classifier_returns_is_classified() {
    const SIGNATURE: &str = "fn arm_label(step: &Step) -> &'static str {";

    let source = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("src/engine/topology/select/tests/guards.rs"),
    )
    .expect("this file is readable");
    let at = source
        .find(SIGNATURE)
        .expect("`arm_label`'s signature moved; this census cannot find its body");
    let open = at + SIGNATURE.len() - 1;
    let mut depth = 0_usize;
    let mut end = None;
    for (offset, ch) in source[open..].char_indices() {
        match ch {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    end = Some(open + offset);
                    break;
                }
            }
            _ => {}
        }
    }
    let body = &source[open..end.expect("`arm_label`'s body is brace-balanced")];

    let mut returned: Vec<String> = body
        .match_indices("=> \"")
        .map(|(at, _)| {
            let rest = &body[at + 4..];
            rest[..rest.find('"').expect("a closed string literal")].to_owned()
        })
        .collect();
    returned.sort_unstable();
    returned.dedup();

    let mut classified: Vec<String> = OFFERS_WORK
        .iter()
        .chain(OFFERS_NO_WORK.iter())
        .map(|label| (*label).to_owned())
        .collect();
    classified.sort_unstable();

    assert!(
        returned.len() >= 9,
        "`arm_label` returns {} distinct labels, so this census found a body it could not \
         read rather than a classifier: {returned:?}",
        returned.len()
    );
    assert_eq!(
        OFFERS_NO_WORK,
        [
            "Poisoned",
            "BudgetExceeded",
            "Closure",
            "NotStarted",
            "Finished"
        ],
        "the not-work list is pinned by name: without that, moving a work label into it \
         satisfies the equality below and drops that arm from the ending witness's coverage \
         requirement, which is the one way a seventh arm can still be added and left undriven"
    );
    assert_eq!(
        returned, classified,
        "`arm_label` returns a label that neither `OFFERS_WORK` nor `OFFERS_NO_WORK` names, \
         or names one it cannot return. A new `Step` variant is a compile error in \
         `arm_label` and nothing else, so without this the author satisfies rustc, leaves \
         the lists alone, and the witness below passes with the new arm undriven"
    );
}

#[test]
fn an_ending_run_offers_no_work_from_any_arm() {
    type Arm = (&'static str, fn() -> TopologyFold);

    let cases: Vec<Arm> = vec![
        ("Dispatch (continuing)", || {
            let mut fold = started();
            apply(&mut fold, &dispatch(ALEPH, 0));
            fold
        }),
        ("Dispatch", started),
        ("Retry", || {
            let mut fold = started();
            retained_generation(&mut fold, BET, 0);
            fold
        }),
        ("Integrate", || {
            let mut fold = started();
            let _ = queue_candidate(&mut fold, GIMEL, 0);
            fold
        }),
        ("RepairDispatch", || {
            let mut fold = started();
            register_runnable_repair(&mut fold);
            fold
        }),
        ("Backoff", || {
            let mut fold = started();
            in_flight(&mut fold, ALEPH, 0);
            settle_into(&mut fold, &finished(ALEPH, 0, 1, Next::Defer));
            in_flight(&mut fold, BET, 0);
            settle_into(&mut fold, &finished(BET, 0, 1, Next::Fail));
            in_flight(&mut fold, GIMEL, 0);
            settle_into(&mut fold, &finished(GIMEL, 0, 1, Next::Fail));
            fold
        }),
        ("HardBlock", || {
            let mut fold = started();
            in_flight(&mut fold, ALEPH, 0);
            let mut parking = finished(
                ALEPH,
                0,
                1,
                Next::AskHuman(crate::ir::QuestionKind::Unblock),
            );
            parking.question = Some(question_for(ALEPH));
            settle_into(&mut fold, &parking);
            for key in [BET, GIMEL] {
                in_flight(&mut fold, key, 0);
                settle_into(&mut fold, &finished(key, 0, 1, Next::Fail));
            }
            fold
        }),
    ];

    let mut covered: Vec<&'static str> = Vec::new();
    let mut offered: Vec<String> = Vec::new();
    for (arm, build) in cases {
        let live = build();
        let selected = select(&live, &Ceiling::unlimited(), &no_spend());
        assert_eq!(
            arm_label(&selected),
            arm,
            "{arm}: this fixture selects `{}` before the run ends, so ending it says nothing \
             about `{arm}` — it says a second time what the `{}` case already says",
            arm_label(&selected),
            arm_label(&selected)
        );
        covered.push(arm);

        let mut ending = build();
        apply(
            &mut ending,
            &super::super::super::settle::tests::budget_exceeded(Epoch(0), GIMEL),
        );
        let after = select(&ending, &Ceiling::unlimited(), &no_spend());
        if !matches!(after, Step::Closure(_)) {
            offered.push(format!("{arm} -> {after:?}"));
        }
    }

    assert!(
        offered.is_empty(),
        "an ending run offered work from {} of the {} arms. `loop` says a breach proceeds to \
         closure, and a run that keeps selecting an arm it then refuses appends a duplicate \
         stop record every iteration and never terminates:\n  {}",
        offered.len(),
        OFFERS_WORK.len(),
        offered.join("\n  ")
    );

    covered.sort_unstable();
    let mut expected = OFFERS_WORK.to_vec();
    expected.sort_unstable();
    assert_eq!(
        covered, expected,
        "the arms this test drives are not the arms `select` can offer work from. An arm in \
         the second list and not the first is an arm nothing here holds to the rule — which \
         is the defect this test carried while its own doc said `every`"
    );
}

#[test]
fn a_halted_run_offers_no_work_from_the_arms_that_rest_on_the_guard() {
    fn settle_bet(fold: &mut TopologyFold, halts: bool) {
        in_flight(fold, BET, 0);
        let mut settlement = finished(BET, 0, 1, Next::Fail);
        settlement.halts_run = halts;
        settle_into(fold, &settlement);
    }

    fn continuation(halts: bool) -> TopologyFold {
        let mut fold = started();
        apply(&mut fold, &dispatch(ALEPH, 0));
        settle_bet(&mut fold, halts);
        fold
    }

    fn hard_block(halts: bool) -> TopologyFold {
        let mut fold = started();
        in_flight(&mut fold, ALEPH, 0);
        let mut parking = finished(
            ALEPH,
            0,
            1,
            Next::AskHuman(crate::ir::QuestionKind::Unblock),
        );
        parking.question = Some(question_for(ALEPH));
        settle_into(&mut fold, &parking);
        in_flight(&mut fold, GIMEL, 0);
        settle_into(&mut fold, &finished(GIMEL, 0, 1, Next::Fail));
        settle_bet(&mut fold, halts);
        fold
    }

    for (arm, build) in [
        (
            "Dispatch (continuing)",
            continuation as fn(bool) -> TopologyFold,
        ),
        ("HardBlock", hard_block),
    ] {
        let live = build(false);
        assert!(
            live.halted_at().is_none(),
            "{arm}: the control fold halted the run, so it is not a control"
        );
        assert_eq!(
            arm_label(&select(&live, &Ceiling::unlimited(), &no_spend())),
            arm,
            "{arm}: the arm is not live in the control fold, so halting the same fold proves \
             nothing about it"
        );

        let halted = build(true);
        assert!(
            halted.halted_at().is_some(),
            "{arm}: the fixture did not halt the run"
        );
        assert!(
            halted.budget_stop().is_none(),
            "{arm}: the fixture also budget-stopped the run, so it cannot tell the guard's \
             two disjuncts apart"
        );

        let after = select(&halted, &Ceiling::unlimited(), &no_spend());
        assert!(
            matches!(after, Step::Closure(_)),
            "{arm}: a halted run offered work. A budget stop at least appends a record each \
             iteration; a halted run that keeps selecting was asked to stop by one of its own \
             tasks: {after:?}"
        );
    }
}

#[test]
fn open_questions_reach_the_hard_block_branch_before_closure() {
    let mut fold = started();
    in_flight(&mut fold, ALEPH, 0);
    let mut parking = finished(
        ALEPH,
        0,
        1,
        Next::AskHuman(crate::ir::QuestionKind::Unblock),
    );
    parking.question = Some(question_for(ALEPH));
    settle_into(&mut fold, &parking);
    for key in [BET, GIMEL] {
        in_flight(&mut fold, key, 0);
        settle_into(&mut fold, &finished(key, 0, 1, Next::Fail));
    }
    assert_eq!(
        select(&fold, &Ceiling::unlimited(), &no_spend()),
        Step::HardBlock {
            questions: vec![question_for(ALEPH).id]
        },
        "the loop applies the hard-block rules before it closes the run"
    );
    assert_eq!(
        fold.derived_outcome(),
        DerivedOutcome::Ending(RunOutcome::Parked)
    );
}

#[test]
fn a_poisoned_fold_selects_nothing() {
    let mut fold = started();
    assert!(fold.ready(ALEPH));
    fold.poison();
    assert_eq!(
        select(&fold, &Ceiling::unlimited(), &no_spend()),
        Step::Poisoned
    );
    let error = checkpoint(Step::Poisoned).expect_err("a poisoned fold authorises nothing");
    assert!(format!("{error}").contains("poisoned"), "{error}");
}

#[test]
fn an_unstarted_run_selects_nothing() {
    let fold = TopologyFold::new(inputs());
    assert_eq!(
        select(&fold, &Ceiling::unlimited(), &no_spend()),
        Step::NotStarted,
        "a fold with no `run_started` has nothing to close and no outcome to derive, so it is \
         not a closure; before PR10 it selected `Closure(NotEnding)` and the checkpoint's \
         refusal of every closure hid the difference"
    );
    let error = checkpoint(select(&fold, &Ceiling::unlimited(), &no_spend()))
        .expect_err("nothing is admitted from a run that has not started");
    assert!(
        format!("{error}").contains("has not started"),
        "the refusal says why: {error}"
    );
}

#[test]
fn the_selected_retry_is_the_one_the_settlement_module_runs() {
    let mut fold = started();
    retained_generation(&mut fold, BET, 0);
    let Step::Retry {
        key,
        generation,
        attempt,
    } = select(&fold, &Ceiling::unlimited(), &no_spend())
    else {
        panic!("a retained generation is not selected for retry");
    };

    let mut reservations = super::super::super::identity::Reservations::new();
    let worktrees = settle::tests::FixedVerify::passing();
    let mut hooks = super::super::super::seams::HarnessTopologyHooks::new(std::sync::Arc::new(
        std::sync::Mutex::new(crate::topology::effects::HookHarness::new()),
    ));
    let outcome = settle::retry(
        &fold,
        &mut reservations,
        &worktrees,
        <super::super::super::seams::HarnessTopologyHooks as super::super::super::seams::TopologyHooks>::effects(
            &mut hooks,
        ),
        &settle::tests::retry_request(key, generation.0),
    )
    .expect("the retry runs");
    let settle::RetryOutcome::Start(started_event) = outcome else {
        panic!("a verified worktree starts the attempt");
    };
    assert_eq!(started_event.key, key);
    assert_eq!(started_event.generation, generation);
    assert_eq!(started_event.attempt, attempt);
}

fn register_runnable_repair(fold: &mut TopologyFold) {
    use crate::topology::events::{
        FrozenSpawn, MergeRejected, RejectionDisposition, RejectionLeaseEffect, SequenceId,
        SpawnAdmission,
    };
    use crate::topology::registry::{Lineage, Origin, repair_display_id};

    for key in [ALEPH, BET] {
        in_flight(fold, key, 0);
        settle_into(fold, &finished(key, 0, 1, Next::Fail));
    }
    let candidate = queue_candidate(fold, GIMEL, 0);
    let registry = fold.registry().expect("the run has a registry");
    let key = TaskKey(u32::try_from(registry.len()).expect("a small fixture registry"));
    let root = registry.get(GIMEL).expect("gimel is registered").clone();
    let mut entry = root.clone();
    entry.key = key;
    entry.display_id = crate::ir::TaskId::from(repair_display_id(0, &root.display_id).as_str());
    entry.origin = Origin::MergeRepair;
    entry.deps = Vec::new();
    entry.display_deps = Vec::new();
    entry.lineage = Some(Lineage {
        root: GIMEL,
        parent: GIMEL,
        index: 0,
    });
    apply(
        fold,
        &ev(TopologyEventBody::MergeRejected {
            data: Box::new(MergeRejected {
                sequence: SequenceId(0),
                candidate,
                rejecting_head: sha("moved-head"),
                disposition: RejectionDisposition::Conflict {
                    paths: region(GIMEL),
                },
                repair: FrozenSpawn {
                    key,
                    entry,
                    admission: SpawnAdmission::Runnable,
                },
                lease_effect: RejectionLeaseEffect::CreatesLineage {
                    root: GIMEL,
                    paths: region(GIMEL),
                },
            }),
        }),
    );
}

#[test]
fn a_repair_origin_task_crosses_the_checkpoint_and_the_ceiling_binds_it_like_any_dispatch() {
    let mut fold = started();
    register_runnable_repair(&mut fold);
    let repair = TaskKey(3);
    assert_eq!(
        fold.task_state(repair),
        Some(TaskState::Pending),
        "the rejection registered the repair runnable"
    );
    assert!(fold.ready(repair), "the repair is structurally ready");

    let step = select(&fold, &Ceiling::unlimited(), &no_spend());
    assert_eq!(
        step,
        Step::RepairDispatch {
            key: repair,
            generation: GenerationId(0),
            continuing: false,
        },
        "the selector names the repair dispatch as its own step rather than an ordinary one"
    );
    assert_eq!(
        checkpoint(step).expect("this build dispatches a repair"),
        Admitted::RepairDispatch {
            key: repair,
            generation: GenerationId(0),
            continuing: false,
        },
        "and the checkpoint admits it: `T-REPAIR-DISPATCH` is this build's row"
    );

    let mut spend = Spend::new();
    spend.record(GIMEL, &record(1, Some(9.0)));
    let breached = Ceiling {
        run_usd: Some(1.0),
        task_usd: None,
    };
    let Step::BudgetExceeded(exceeded) = select(&fold, &breached, &spend) else {
        panic!(
            "`loop`: a ready task's branch is `ceiling check, provisional dispatch reservation, \
             dispatch`, and a repair is a ready task — a breached ceiling appends \
             `budget_exceeded` before any effect instead of dispatching"
        );
    };
    assert_eq!(
        exceeded.key,
        Some(repair),
        "the breach names the repair the ceiling refused to spend on"
    );
    assert_eq!(exceeded.budget, BudgetKind::Run);

    let dispatched = dispatch_repair(&fold, repair);
    apply(&mut fold, &dispatched);
    assert_eq!(
        select(&fold, &Ceiling::unlimited(), &no_spend()),
        Step::RepairDispatch {
            key: repair,
            generation: GenerationId(0),
            continuing: true,
        },
        "a repair generation opened and not yet attempted is continued, not re-dispatched"
    );
}
