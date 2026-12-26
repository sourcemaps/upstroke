use super::*;

/// T-ACC-1 (A-12): an earlier incarnation's instance is planted after the
/// finalizer's task scrub, as T-FIN1 plants one, so that the final sweep has a
/// removal to make. At the `Before` phase of that removal the observer takes
/// the at-sweep inventory, and then a second manager's writer, the creator's,
/// adds a task instance: after the sweep's scan and before its emptiness check
/// (C §5.4's second row). Finalization reports `execution_root_removed:
/// false`; R9's late part is one instance, attributed to the creator through
/// `run_started`; R18 is present; and `check` agrees. M-ACC-1, the census
/// attributing nothing, turns it red.
#[test]
fn a_late_instance_added_after_the_sweeps_scan_is_accounted_resumably_open_in_its_slots_row() {
    let fixture = Fixture::created("a12-t-acc-1");
    let run = Run::of(Outcome::Complete, CREATOR, &[FINALIZER]);
    let creator = manager(&fixture, CREATOR);
    let finalizer = manager(&fixture, FINALIZER);
    let start = Start::take(&fixture, &finalizer);
    let planted = creator.slot_path(&fixture.task("alpha", 1));
    let late = creator.slot_path(&fixture.task("beta", 1));
    let mut sweep = AtSweep::new(
        &fixture,
        &finalizer,
        vec![(late.clone(), fixture.head.clone())],
    );
    let removed = finalize_as(
        &finalizer,
        &RunOutcome::Complete,
        || plant(&fixture, &planted),
        &mut sweep,
    );
    let taken = sweep.taken();
    assert!(
        !removed,
        "finalization returns execution_root_removed: false"
    );
    assert!(
        !planted.exists() && late.join(".git").exists(),
        "the sweep removed the planted instance, and the late one stands"
    );
    assert_eq!(
        taken.listed,
        Some(vec![(Row::R9, name_of(&planted))]),
        "the at-sweep inventory lists the instance the sweep removes, and not the late one"
    );
    let command = start.ledgers(&fixture, &finalizer, &run, &[], taken);
    assert_eq!(
        part_of(&command.after, Row::R9, LATE_PART),
        Fact::Late {
            crossed: 1,
            attributed: 1
        },
        "R9's late part is the one instance, attributed"
    );
    assert_eq!(command.after.fact(Row::R9), Some(Fact::Absent));
    assert_eq!(command.after.fact(Row::R18), Some(Fact::Present(1)));
    assert!(command.after.at_sweep_inventory);
    assert_agrees(&command, Outcome::Complete, "T-ACC-1");
}

/// T-ACC-2 (A-12, the check alone): R18 present with no late instance — the
/// at-sweep inventory taken and nothing late — is a disagreement, and the
/// only one. M-ACC-2, R18 admitting any presence, makes it agree: red.
#[test]
fn an_execution_root_present_with_no_late_instance_is_a_disagreement() {
    let run = Run::of(Outcome::Complete, CREATOR, &[FINALIZER]);
    let kept = PhysicalInventory {
        execution_root_present: true,
        ..balanced_base()
    };
    let before = observe_late(
        &run.fold,
        &run.events,
        &kept,
        &LateInventory::default(),
        &process(),
    );
    let after = observe_late(
        &run.fold,
        &run.events,
        &kept,
        &LateInventory {
            at_sweep: Some(Vec::new()),
            ..LateInventory::default()
        },
        &process(),
    );
    let disagreements = check(&before, &after, Outcome::Complete);
    assert_eq!(
        disagreeing(&disagreements),
        vec![(Row::R18, None)],
        "{disagreements:#?}"
    );
}

/// T-ACC-3 (A-12): an earlier incarnation's ephemeral snapshot commit is
/// unreachable before the command; at the final sweep's first removal a late
/// snapshot add points its `HEAD` at it; after finalization the unreachable
/// count has fallen by the commit's three objects, `late_referenced_objects`
/// is that fall, and `check` agrees. M-ACC-3, R27's `unreachable_objects`
/// plain `Monotone`, turns it red.
#[test]
fn a_late_snapshot_add_that_makes_an_ephemeral_commit_reachable_again_is_accounted() {
    let fixture = Fixture::created("a12-t-acc-3");
    let run = Run::of(Outcome::Complete, CREATOR, &[FINALIZER]);
    let creator = manager(&fixture, CREATOR);
    let finalizer = manager(&fixture, FINALIZER);
    let (ephemeral, objects) = ephemeral_commit(&fixture);
    let start = Start::take(&fixture, &finalizer);
    let planted = creator.slot_path(&fixture.task("alpha", 1));
    let snapshot = creator.slot_path(&Slot::Snapshot {
        name: SnapshotName::integration(1),
    });
    let mut sweep = AtSweep::new(&fixture, &finalizer, vec![(snapshot.clone(), ephemeral)]);
    let removed = finalize_as(
        &finalizer,
        &RunOutcome::Complete,
        || plant(&fixture, &planted),
        &mut sweep,
    );
    let taken = sweep.taken();
    assert!(!removed && snapshot.join(".git").exists());
    let command = start.ledgers(&fixture, &finalizer, &run, &[], taken);
    let unreachable_in = |ledger: &Ledger| part_of(ledger, Row::R27, "unreachable_objects").count();
    let three = u32::try_from(objects.len()).expect("three objects");
    assert_eq!(
        unreachable_in(&command.before) - unreachable_in(&command.after),
        three,
        "the unreachable count falls by the commit's objects: {objects:?}"
    );
    assert_eq!(
        part_of(&command.after, Row::R27, LATE_OBJECTS),
        Fact::Present(three),
        "late_referenced_objects is that fall"
    );
    assert_eq!(
        part_of(&command.after, Row::R24, LATE_PART),
        Fact::Late {
            crossed: 1,
            attributed: 1
        }
    );
    assert_agrees(&command, Outcome::Complete, "T-ACC-3");
}

/// T-ACC-4 (A-12, the check alone): an unreachable decrease with no late
/// instance is a disagreement on R27's `unreachable_objects`, and the only
/// one. M-ACC-4, any decrease admitted, makes it agree: red.
#[test]
fn an_unreachable_decrease_with_no_late_instance_is_a_disagreement() {
    let run = Run::of(Outcome::Complete, CREATOR, &[FINALIZER]);
    let before = observe_late(
        &run.fold,
        &run.events,
        &PhysicalInventory {
            unreachable_objects: 3,
            ..balanced_base()
        },
        &LateInventory::default(),
        &process(),
    );
    let after = observe_late(
        &run.fold,
        &run.events,
        &PhysicalInventory {
            unreachable_objects: 1,
            ..balanced_base()
        },
        &LateInventory {
            at_sweep: Some(Vec::new()),
            ..LateInventory::default()
        },
        &process(),
    );
    let disagreements = check(&before, &after, Outcome::Complete);
    assert_eq!(
        disagreeing(&disagreements),
        vec![(Row::R27, Some("unreachable_objects"))],
        "{disagreements:#?}"
    );
}

/// T-ACC-5 (A-12): a Halted run whose finalization a late task instance
/// crossed — the planted instance a snapshot, so that the sweep, not a scrub,
/// takes the at-sweep inventory — keeps its root, the late instance accounted
/// `ResumablyOpen` and the root it keeps exported `ResumablyOpen` too (A-4,
/// A-7); its resume finalizes again, and after it `late_instances` is zero, R18
/// absent and exported `Pruned`, and `check` agrees. M-ACC-5, C's discovery
/// passing over earlier incarnations' task instances, leaves the late instance
/// to the resume: red. M-A12-R1, R18's kept class dropped, exports the kept
/// root `Pruned`: red.
#[test]
fn a_halted_runs_late_instance_is_reclaimed_by_its_resumes_finalization() {
    let fixture = Fixture::created("a12-t-acc-5");
    let run = Run::of(Outcome::Halted, CREATOR, &[FINALIZER]);
    let creator = manager(&fixture, CREATOR);
    let finalizer = manager(&fixture, FINALIZER);
    let start = Start::take(&fixture, &finalizer);
    let planted = creator.slot_path(&Slot::Snapshot {
        name: SnapshotName::integration(1),
    });
    let late = creator.slot_path(&fixture.task("beta", 1));
    let mut sweep = AtSweep::new(
        &fixture,
        &finalizer,
        vec![(late.clone(), fixture.head.clone())],
    );
    let removed = finalize_as(
        &finalizer,
        &RunOutcome::Halted,
        || plant(&fixture, &planted),
        &mut sweep,
    );
    let taken = sweep.taken();
    assert!(!removed && late.join(".git").exists());
    let halted = start.ledgers(&fixture, &finalizer, &run, &[], taken);
    assert_eq!(
        part_of(&halted.after, Row::R9, LATE_PART),
        Fact::Late {
            crossed: 1,
            attributed: 1
        }
    );
    assert_eq!(halted.after.fact(Row::R18), Some(Fact::Present(1)));
    assert_agrees(&halted, Outcome::Halted, "the Halted run");
    assert_eq!(
        exported(&halted.before, &halted.after, Outcome::Halted, Row::R18).class,
        Class::ResumablyOpen,
        "the Halted run's root, kept by its late instance, is resumably open until the resume's \
         finalization reclaims it"
    );

    let resumer = manager(&fixture, RESUMER);
    let again = Start::take(&fixture, &resumer);
    let mut sweep = AtSweep::new(&fixture, &resumer, Vec::new());
    let removed = finalize_as(&resumer, &RunOutcome::Halted, || {}, &mut sweep);
    let taken = sweep.taken();
    assert!(
        removed && !late.exists(),
        "the resume's finalization reclaims the late instance, and the root"
    );
    let resumed = again.ledgers(&fixture, &resumer, &run, &halted.records, taken);
    assert_eq!(
        part_of(&resumed.after, Row::R9, LATE_PART),
        Fact::Late {
            crossed: 0,
            attributed: 0
        }
    );
    assert_eq!(resumed.after.fact(Row::R18), Some(Fact::Absent));
    assert_agrees(&resumed, Outcome::Halted, "its resume");
    assert_eq!(
        exported(&resumed.before, &resumed.after, Outcome::Halted, Row::R18).class,
        Class::Pruned,
        "the resume's finalization reclaims the root: pruned"
    );
}

/// T-ACC-6 (A-12, the attribution rule): a manager with incarnation R writes a
/// task intent and starts its add, as recovery's step (g) does, and no
/// `run_resumed` records R. The successor S's command takes its
/// before-inventory, which reads R's intent; S's recovery reclaims R's intent
/// and instance; and at the `Before` phase of S's final sweep's first removal
/// (of an instance planted as in T-ACC-1), after the at-sweep inventory, R's
/// delayed Git child adds R's instance. After finalization it is a late
/// instance attributed to R through S's before-inventory, and `check` agrees.
/// M-ACC-6, attribution from `run_started` and `run_resumed` only, leaves it
/// unattributed: `check` disagrees, red.
#[test]
fn a_late_instance_of_an_incarnation_no_run_resumed_records_is_attributed_through_its_intent() {
    let fixture = Fixture::created("a12-t-acc-6");
    let run = Run::of(Outcome::Complete, CREATOR, &[FINALIZER]);
    let creator = manager(&fixture, CREATOR);
    let lost = manager(&fixture, LOST);
    let successor = manager(&fixture, FINALIZER);
    let alpha = fixture.task("alpha", 1);
    lost.write_intent(&mut NoHooks, &alpha)
        .expect("R's intent, synced before its Git child starts");
    let start = Start::take(&fixture, &successor);
    assert!(
        start
            .before
            .records
            .iter()
            .any(|record| record.incarnation() == LOST),
        "S's before-inventory reads R's intent"
    );
    successor
        .remove_worktree(&mut NoHooks, &alpha)
        .expect("S's recovery reclaims R's instance");
    successor
        .remove_intent(&mut NoHooks, &alpha)
        .expect("and R's intent");
    let planted = creator.slot_path(&fixture.task("beta", 1));
    let late = lost.slot_path(&alpha);
    let mut sweep = AtSweep::new(
        &fixture,
        &successor,
        vec![(late.clone(), fixture.head.clone())],
    );
    let removed = finalize_as(
        &successor,
        &RunOutcome::Complete,
        || plant(&fixture, &planted),
        &mut sweep,
    );
    let taken = sweep.taken();
    assert!(!removed && late.join(".git").exists());
    assert!(
        taken
            .records
            .iter()
            .all(|record| record.incarnation() != LOST),
        "R's intent was gone by the sweep: only S's before-inventory read it"
    );
    let command = start.ledgers(&fixture, &successor, &run, &[], taken);
    assert_agrees(&command, Outcome::Complete, "T-ACC-6");
    assert_eq!(
        part_of(&command.after, Row::R9, LATE_PART),
        Fact::Late {
            crossed: 1,
            attributed: 1
        },
        "R's instance is late, attributed to R"
    );
}

/// T-ACC-7 (A-12, the at-sweep rule end to end): an earlier incarnation's task
/// and staging instances, with no intent, are planted after the finalizer's
/// scrubs, so that the sweep can discover both; the at-sweep inventory lists
/// both; finalization removes both and the root; `late_instances` is zero and
/// `check` agrees. M-SWEEP (M-ACC-7), C's sweep passing over staging
/// instances, leaves the staging instance, which the at-sweep inventory lists:
/// `check` disagrees, red.
#[test]
fn earlier_instances_the_sweep_can_discover_are_removed_and_none_is_late() {
    let fixture = Fixture::created("a12-t-acc-7");
    let run = Run::of(Outcome::Complete, CREATOR, &[FINALIZER]);
    let creator = manager(&fixture, CREATOR);
    let finalizer = manager(&fixture, FINALIZER);
    let start = Start::take(&fixture, &finalizer);
    let task = creator.slot_path(&fixture.task("alpha", 1));
    let staging = creator.slot_path(&Slot::Staging { sequence: 1 });
    let mut sweep = AtSweep::new(&fixture, &finalizer, Vec::new());
    let removed = finalize_as(
        &finalizer,
        &RunOutcome::Complete,
        || {
            plant(&fixture, &task);
            plant(&fixture, &staging);
        },
        &mut sweep,
    );
    let taken = sweep.taken();
    assert_eq!(
        taken.listed,
        Some(vec![
            (Row::R9, name_of(&task)),
            (Row::R10, name_of(&staging)),
        ]),
        "the at-sweep inventory lists both instances"
    );
    let command = start.ledgers(&fixture, &finalizer, &run, &[], taken);
    assert_agrees(&command, Outcome::Complete, "T-ACC-7");
    assert!(removed && !task.exists() && !staging.exists());
    for row in [Row::R9, Row::R10] {
        assert_eq!(
            part_of(&command.after, row, LATE_PART),
            Fact::Late {
                crossed: 0,
                attributed: 0
            },
            "{row}"
        );
    }
}

/// T-ACC-8 (A-12, the at-sweep rule, the check alone): observations in which
/// an earlier incarnation's instance with no intent is listed in the at-sweep
/// inventory and present after finalization, keeping the root. It is not
/// late: it is residue the sweep could discover and left, and `check`
/// disagrees on R9 and on R18. M-ACC-8, the late predicate without the
/// at-sweep condition, makes it agree: red.
#[test]
fn an_intentless_instance_the_at_sweep_inventory_lists_and_finalization_left_is_a_disagreement() {
    let run = Run::of(Outcome::Complete, CREATOR, &[FINALIZER]);
    let name = format!(
        "kalpha-g1_{}",
        InstanceTag::of_incarnation(CREATOR).as_str()
    );
    let before = observe_late(
        &run.fold,
        &run.events,
        &balanced_base(),
        &LateInventory::default(),
        &process(),
    );
    let after = observe_late(
        &run.fold,
        &run.events,
        &PhysicalInventory {
            task_slots: 1,
            execution_root_present: true,
            ..balanced_base()
        },
        &LateInventory {
            instances: vec![InstanceSeen {
                row: Row::R9,
                name: name.clone(),
                directory: true,
                references: Vec::new(),
            }],
            intents: Vec::new(),
            at_sweep: Some(vec![(Row::R9, name)]),
            records: Vec::new(),
            unreachable_before: Vec::new(),
        },
        &process(),
    );
    let disagreements = check(&before, &after, Outcome::Complete);
    assert_eq!(
        disagreeing(&disagreements),
        vec![(Row::R9, None), (Row::R18, None)],
        "{disagreements:#?}"
    );
    assert_eq!(
        part_of(&after, Row::R9, LATE_PART),
        Fact::Late {
            crossed: 0,
            attributed: 0
        }
    );
}

/// A12-R1 (A-4, A-6, the check and the export alone): R18 is one fact whose
/// class follows the branch that holds, in each of the four ended outcomes. A
/// root a late instance keeps is exported `ResumablyOpen` and holds; a removed
/// root is exported `Pruned` and holds; a root present beside no late instance
/// is exported `Pruned`, does not hold, and is `check`'s one disagreement,
/// classed `Pruned`. Each outcome's equation states R18 `Pruned`,
/// `AbsentUnlessLate`, kept `ResumablyOpen`; NoRunFinished's R18 is unchanged.
/// M-A12-R1, R18's kept class dropped, restores the unconditional `Pruned`:
/// red.
#[test]
fn the_root_a_late_instance_keeps_is_resumably_open_and_otherwise_pruned_in_every_ended_outcome() {
    let late_task = format!("kbeta-g1_{}", InstanceTag::of_incarnation(CREATOR).as_str());
    for outcome in [
        Outcome::Complete,
        Outcome::Parked,
        Outcome::Halted,
        Outcome::BudgetExceeded,
    ] {
        let run = Run::of(outcome, CREATOR, &[FINALIZER]);
        let ledger = |physical: PhysicalInventory, late: LateInventory| {
            observe_late(&run.fold, &run.events, &physical, &late, &process())
        };
        let swept = || LateInventory {
            at_sweep: Some(Vec::new()),
            ..LateInventory::default()
        };
        let present = || PhysicalInventory {
            execution_root_present: true,
            ..balanced_base()
        };
        let before = ledger(present(), LateInventory::default());
        let kept = ledger(
            PhysicalInventory {
                task_slots: 1,
                ..present()
            },
            LateInventory {
                instances: vec![InstanceSeen {
                    row: Row::R9,
                    name: late_task.clone(),
                    directory: true,
                    references: Vec::new(),
                }],
                ..swept()
            },
        );
        let removed = ledger(balanced_base(), swept());
        let left = ledger(present(), swept());
        for (after, class, holds, disagreements, what) in [
            (
                &kept,
                Class::ResumablyOpen,
                true,
                0,
                "kept by a late instance",
            ),
            (&removed, Class::Pruned, true, 0, "removed"),
            (
                &left,
                Class::Pruned,
                false,
                1,
                "present beside no late instance",
            ),
        ] {
            let root = exported(&before, after, outcome, Row::R18);
            assert_eq!(
                (root.class, root.holds),
                (class, holds),
                "{outcome:?}, the root {what}: {root:?}"
            );
            assert!(
                record(&before, after, outcome).render().contains(&format!(
                    "| R18 | execution root directory | {class:?} | AbsentUnlessLate |"
                )),
                "{outcome:?}, the root {what}: the table prints its class"
            );
            let found = check(&before, after, outcome);
            assert_eq!(
                found
                    .iter()
                    .map(|disagreement| (disagreement.row, disagreement.part, disagreement.class))
                    .collect::<Vec<_>>(),
                vec![(Row::R18, None, Class::Pruned); disagreements],
                "{outcome:?}, the root {what}: {found:#?}"
            );
        }
        let root = equation(outcome)
            .into_iter()
            .find(|expectation| expectation.row == Row::R18)
            .expect("R18 is in every equation");
        assert_eq!(
            (root.class, root.holds, root.kept),
            (
                Class::Pruned,
                Requirement::AbsentUnlessLate,
                Some(Class::ResumablyOpen)
            ),
            "{outcome:?}: pruned unless a late instance keeps or recreates it (then resumably_open)"
        );
    }
    let root = equation(Outcome::NoRunFinished)
        .into_iter()
        .find(|expectation| expectation.row == Row::R18)
        .expect("R18 is in every equation");
    assert_eq!(
        (root.class, root.holds, root.kept),
        (Class::ResumablyOpen, Requirement::Present, None),
        "NoRunFinished's R18 is unchanged"
    );
}

/// The ST-18/G6 evidence (A-12's last bullet): every ended outcome with a late
/// task, staging and snapshot instance crossing the final sweep, its at-sweep
/// inventory taken; one late instance of an incarnation that never reached
/// `run_resumed` (T-ACC-6's shape); and the R27 transition, the snapshot's
/// `HEAD` making an ephemeral commit reachable again. The root the late
/// instances keep is exported `ResumablyOpen` in each outcome (A-4, A-6;
/// M-A12-R1 turns it red). Each outcome's table is written to
/// `$UPSTROKE_LEDGER_EXPORT/ledger-late-<outcome>.md` when the variable names a
/// directory, for the G6 ledger artifact.
#[test]
fn every_ended_outcome_balances_with_late_instances_crossing_the_final_sweep() {
    for (outcome, finished, tag) in [
        (Outcome::Complete, RunOutcome::Complete, "complete"),
        (Outcome::Parked, RunOutcome::Parked, "parked"),
        (Outcome::Halted, RunOutcome::Halted, "halted"),
        (
            Outcome::BudgetExceeded,
            RunOutcome::BudgetExceeded,
            "budget-exceeded",
        ),
    ] {
        let fixture = Fixture::created(&format!("a12-st18-{tag}"));
        let run = Run::of(outcome, CREATOR, &[FINALIZER]);
        let creator = manager(&fixture, CREATOR);
        let lost = manager(&fixture, LOST);
        let successor = manager(&fixture, FINALIZER);
        let alpha = fixture.task("alpha", 1);
        lost.write_intent(&mut NoHooks, &alpha)
            .expect("R's intent, synced before its Git child starts");
        let (ephemeral, objects) = ephemeral_commit(&fixture);
        let start = Start::take(&fixture, &successor);
        successor
            .remove_worktree(&mut NoHooks, &alpha)
            .expect("S's recovery reclaims R's instance");
        successor
            .remove_intent(&mut NoHooks, &alpha)
            .expect("and R's intent");
        let planted = creator.slot_path(&fixture.task("gamma", 1));
        let adds = vec![
            (
                creator.slot_path(&fixture.task("beta", 1)),
                fixture.head.clone(),
            ),
            (
                creator.slot_path(&Slot::Staging { sequence: 1 }),
                fixture.head.clone(),
            ),
            (
                creator.slot_path(&Slot::Snapshot {
                    name: SnapshotName::integration(1),
                }),
                ephemeral,
            ),
            (lost.slot_path(&alpha), fixture.head.clone()),
        ];
        let mut sweep = AtSweep::new(&fixture, &successor, adds);
        let removed = finalize_as(
            &successor,
            &finished,
            || plant(&fixture, &planted),
            &mut sweep,
        );
        let taken = sweep.taken();
        let command = start.ledgers(&fixture, &successor, &run, &[], taken);
        if let Ok(directory) = crate::util::test_ambient::env_var("UPSTROKE_LEDGER_EXPORT") {
            write_file(
                &PathBuf::from(directory).join(format!("ledger-late-{tag}.md")),
                record(&command.before, &command.after, outcome)
                    .render()
                    .as_bytes(),
            );
        }
        assert_agrees(&command, outcome, tag);
        assert!(!removed, "{tag}: the late instances keep the root");
        assert!(command.after.at_sweep_inventory, "{tag}");
        for (row, crossed) in [(Row::R9, 2), (Row::R10, 1), (Row::R24, 1)] {
            assert_eq!(
                part_of(&command.after, row, LATE_PART),
                Fact::Late {
                    crossed,
                    attributed: crossed
                },
                "{tag}: {row}"
            );
        }
        assert_eq!(
            command.after.fact(Row::R18),
            Some(Fact::Present(1)),
            "{tag}"
        );
        let root = exported(&command.before, &command.after, outcome, Row::R18);
        assert_eq!(
            (root.class, root.after, root.holds),
            (Class::ResumablyOpen, Fact::Present(1), true),
            "{tag}: the root the late instances keep is exported resumably open (A-4, A-6): \
             {root:?}"
        );
        let three = u32::try_from(objects.len()).expect("three objects");
        assert_eq!(
            part_of(&command.after, Row::R27, LATE_OBJECTS),
            Fact::Present(three),
            "{tag}: the R27 transition"
        );
        assert_eq!(
            part_of(&command.before, Row::R27, "unreachable_objects").count()
                - part_of(&command.after, Row::R27, "unreachable_objects").count(),
            three,
            "{tag}: the unreachable count falls by the ephemeral commit's objects"
        );
    }
}

/// A12-R3 (#337's second review, the regular lens, executed): an entry's name
/// alone never makes it a late instance. The lens's witness, preserved as
/// `boundary-witness.patch` (sha256 `aa39b1d061ec221e…`), failed at
/// `df1f645b`: a regular file at an earlier incarnation's valid task-instance
/// path was counted `Late { crossed: 1, attributed: 1 }`, `check` agreed and
/// R18 was exported `ResumablyOpen` and holding, while the next finalization's
/// discovery, which takes only directories, left the file and the root.
///
/// In each ended outcome the final sweep removes a planted instance, the
/// at-sweep inventory is taken and the root is removed. Then one entry with no
/// intent appears under the task namespace and recreates the root: a genuine
/// late instance, a real `git worktree add` at the creator's instance of a
/// slot; a regular file at that same path; or a directory whose name parses as
/// an instance's but whose slot `Slot::validate` refuses (an empty key). The
/// ledger balances exactly where the next finalization's real discovery
/// reclaims. The late instance is accounted `ResumablyOpen` with the root it
/// keeps and `check` agrees; the discovery finds it, and the next finalization
/// removes it and the root. The file and the invalid name are residue: R9's
/// main fact counts each, the root stands beside no late instance and `check`
/// disagrees on R9 and R18; the discovery finds nothing, and the next
/// finalization leaves the entry and the root. M-A12-R3 (the census reading no
/// kind) and M-A12-R3-OBS (the observer reporting every entry a directory)
/// turn the file red; M-A12-R3-NAME (the census reading no slot validity) turns
/// the invalid name red.
#[test]
fn only_an_entry_the_next_finalization_reclaims_balances_as_a_late_instance() {
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Entry {
        LateAdd,
        File,
        InvalidName,
    }
    for (outcome, finished, tag) in [
        (Outcome::Complete, RunOutcome::Complete, "complete"),
        (Outcome::Parked, RunOutcome::Parked, "parked"),
        (Outcome::Halted, RunOutcome::Halted, "halted"),
        (
            Outcome::BudgetExceeded,
            RunOutcome::BudgetExceeded,
            "budget-exceeded",
        ),
    ] {
        for (entry, kind) in [
            (Entry::LateAdd, "add"),
            (Entry::File, "file"),
            (Entry::InvalidName, "name"),
        ] {
            let what = format!("{tag}, {kind}");
            let fixture = Fixture::created(&format!("a12-r3-{tag}-{kind}"));
            let run = Run::of(outcome, CREATOR, &[FINALIZER]);
            let creator = manager(&fixture, CREATOR);
            let finalizer = manager(&fixture, FINALIZER);
            let start = Start::take(&fixture, &finalizer);
            let planted = creator.slot_path(&fixture.task("alpha", 1));
            let mut sweep = AtSweep::new(&fixture, &finalizer, Vec::new());
            assert!(
                finalize_as(
                    &finalizer,
                    &finished,
                    || plant(&fixture, &planted),
                    &mut sweep
                ),
                "{what}: the sweep removes the planted instance, and finalization the root"
            );
            let taken = sweep.taken();
            assert!(
                taken.listed.is_some(),
                "{what}: the at-sweep inventory is taken"
            );
            let path = match entry {
                Entry::LateAdd => {
                    let path = creator.slot_path(&fixture.task("beta", 1));
                    late_add(&fixture, &path, &fixture.head);
                    assert!(path.join(".git").is_file(), "{what}: a real Git add");
                    path
                }
                Entry::File => {
                    let path = creator.slot_path(&fixture.task("beta", 1));
                    write_file(&path, b"not a worktree, and not an instance directory\n");
                    assert!(path.is_file(), "{what}: a regular file");
                    path
                }
                Entry::InvalidName => {
                    let path = finalizer.execution_root().join("tasks").join(format!(
                        "k-g1_{}",
                        InstanceTag::of_incarnation(CREATOR).as_str()
                    ));
                    create_dir(&path);
                    assert!(path.is_dir(), "{what}: a directory");
                    path
                }
            };
            assert!(
                finalizer.execution_root().exists(),
                "{what}: the entry recreates the root"
            );
            let command = start.ledgers(&fixture, &finalizer, &run, &[], taken);
            let disagreements = check(&command.before, &command.after, outcome);
            let root = exported(&command.before, &command.after, outcome, Row::R18);
            let resumer = manager(&fixture, RESUMER);
            let discovered = resumer.intents().expect("the real discovery");
            let removed = finalize_as(&resumer, &finished, || {}, &mut NoHooks);
            if entry == Entry::LateAdd {
                assert!(
                    disagreements.is_empty(),
                    "{what}: the late instance balances: {disagreements:#?}"
                );
                assert_eq!(
                    part_of(&command.after, Row::R9, LATE_PART),
                    Fact::Late {
                        crossed: 1,
                        attributed: 1
                    },
                    "{what}"
                );
                assert_eq!(
                    (root.class, root.after, root.holds),
                    (Class::ResumablyOpen, Fact::Present(1), true),
                    "{what}: the root the late instance keeps"
                );
                assert_eq!(
                    discovered,
                    vec![fixture.task("beta", 1)],
                    "{what}: the discovery finds the late instance"
                );
                assert!(
                    removed && !path.exists() && !finalizer.execution_root().exists(),
                    "{what}: the next finalization reclaims the late instance, and the root"
                );
            } else {
                assert_eq!(
                    disagreeing(&disagreements),
                    vec![(Row::R9, None), (Row::R18, None)],
                    "{what}: the residue is a disagreement:\n{}",
                    record(&command.before, &command.after, outcome).render()
                );
                assert_eq!(
                    part_of(&command.after, Row::R9, LATE_PART),
                    Fact::Late {
                        crossed: 0,
                        attributed: 0
                    },
                    "{what}: nothing crossed the final sweep"
                );
                assert_eq!(
                    command.after.fact(Row::R9),
                    Some(Fact::Present(1)),
                    "{what}: R9's main fact counts the residue"
                );
                assert_eq!(
                    (root.class, root.after, root.holds),
                    (Class::Pruned, Fact::Present(1), false),
                    "{what}: the root stands beside no late instance"
                );
                assert!(
                    discovered.is_empty(),
                    "{what}: the discovery finds no instance: {discovered:?}"
                );
                assert!(
                    !removed && path.exists() && finalizer.execution_root().exists(),
                    "{what}: the next finalization leaves the entry, and the root"
                );
            }
        }
    }
}

/// A12-R3, the check alone: the census takes for an instance exactly what the
/// final sweep's discovery takes (`namespace_instances`), a directory, read
/// without following a link, whose name is a valid slot instance's. Any other
/// entry under a slot namespace is residue: it never crosses the final sweep
/// and stays in its row's main fact, and here, alone beside the root, it leaves
/// R18 present beside no late instance. The observer reports a regular file, a
/// link, any other kind and an entry whose metadata cannot be read alike, as no
/// directory (`is_directory`); a link cannot be planted from this module, whose
/// lint level denies creating one, so the table reads the census over that
/// fact. Beside an at-sweep inventory that lists none of them, no intent naming
/// them and each tagged as the run's creator, in R9, R10 and R24: a directory
/// with a valid name is late and attributed, and `check` agrees; an entry that
/// is no directory, and a directory whose name parses but whose slot does not
/// validate (staging has no such name), each leave `check` disagreeing on the
/// row and on R18. M-A12-R3 makes the entries that are no directory agree, and
/// M-A12-R3-NAME the invalid names: red.
#[test]
fn an_entry_crosses_the_final_sweep_only_as_a_directory_with_a_valid_instance_name() {
    let run = Run::of(Outcome::Complete, CREATOR, &[FINALIZER]);
    let tag = InstanceTag::of_incarnation(CREATOR);
    let named = |component: &str| format!("{component}_{}", tag.as_str());
    let before = observe_late(
        &run.fold,
        &run.events,
        &balanced_base(),
        &LateInventory::default(),
        &process(),
    );
    let task = named("kbeta-g1");
    let staging = named("s1");
    let snapshot = named("s1-integration");
    let empty_key = named("k-g1");
    let dotted = named("s1.integration");
    for (row, name, directory, late) in [
        (Row::R9, &task, true, 1),
        (Row::R9, &task, false, 0),
        (Row::R9, &empty_key, true, 0),
        (Row::R10, &staging, true, 1),
        (Row::R10, &staging, false, 0),
        (Row::R24, &snapshot, true, 1),
        (Row::R24, &snapshot, false, 0),
        (Row::R24, &dotted, true, 0),
    ] {
        let what = format!("{row}, `{name}`, directory: {directory}");
        let after = observe_late(
            &run.fold,
            &run.events,
            &PhysicalInventory {
                task_slots: u32::from(row == Row::R9),
                staging_slots: u32::from(row == Row::R10),
                snapshot_slots: u32::from(row == Row::R24),
                execution_root_present: true,
                ..balanced_base()
            },
            &LateInventory {
                instances: vec![InstanceSeen {
                    row,
                    name: name.clone(),
                    directory,
                    references: Vec::new(),
                }],
                at_sweep: Some(Vec::new()),
                ..LateInventory::default()
            },
            &process(),
        );
        assert_eq!(
            part_of(&after, row, LATE_PART),
            Fact::Late {
                crossed: late,
                attributed: late
            },
            "{what}"
        );
        let mut expected: Vec<(Row, Option<&str>)> = if late == 1 {
            Vec::new()
        } else {
            vec![(row, None), (Row::R18, None)]
        };
        expected.sort();
        let disagreements = check(&before, &after, Outcome::Complete);
        assert_eq!(
            disagreeing(&disagreements),
            expected,
            "{what}: {disagreements:#?}"
        );
    }
}
