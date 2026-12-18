#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::model::{Class, Expectation, LATE_OBJECTS, LATE_PART, Outcome, Requirement, Row};

fn parts_of(
    class: Class,
    parts: &[(&'static str, Requirement)],
) -> Vec<(&'static str, Class, Requirement)> {
    parts
        .iter()
        .map(|&(name, holds)| (name, class, holds))
        .collect()
}

#[must_use]
pub fn equation(outcome: Outcome) -> Vec<Expectation> {
    use Class::{Consumed, PersistentOutput, Pruned, Released, ResumablyOpen, Void};
    use Requirement::{
        Absent, AbsentUnlessLate, Any, Attributed, Balanced, Monotone, MonotoneUnlessLate, Present,
        Retained, Zero,
    };
    let run_ended = outcome != Outcome::NoRunFinished;
    let expect = |row, class, holds| Expectation {
        row,
        class,
        holds,
        parts: Vec::new(),
        kept: None,
    };
    let late = |row| Expectation {
        row,
        class: Pruned,
        holds: Absent,
        parts: vec![(LATE_PART, ResumablyOpen, Attributed)],
        kept: None,
    };
    let root = Expectation {
        kept: Some(ResumablyOpen),
        ..expect(Row::R18, Pruned, AbsentUnlessLate)
    };
    let consumed = Expectation {
        row: Row::R14,
        class: Consumed,
        holds: Monotone,
        parts: parts_of(
            Consumed,
            &[
                ("merge_sequence", Monotone),
                ("task_keys", Monotone),
                ("display_ids", Monotone),
                ("generations", Monotone),
                ("attempts", Monotone),
                ("lineage_indexes", Monotone),
                ("repair_budget_units", Monotone),
                ("verification_defers", Monotone),
                ("override_slots", Monotone),
            ],
        ),
        kept: None,
    };
    let outputs = Expectation {
        row: Row::R21,
        class: PersistentOutput,
        holds: Present,
        parts: parts_of(
            PersistentOutput,
            &[
                ("integration_ref", Present),
                ("events_jsonl", Present),
                ("plan_normalized", Present),
                (
                    "report",
                    if outcome == Outcome::NoRunFinished {
                        Any
                    } else {
                        Present
                    },
                ),
                ("question_payloads", Retained),
                ("answer_files", Retained),
                ("partial_files", Retained),
                ("marker", Absent),
                ("run_lock_file", Present),
                ("cleanup_lock_file", if cfg!(unix) { Present } else { Any }),
                ("owner_record", Present),
                ("commit_record", Present),
                ("private_artifacts", Retained),
            ],
        ),
        kept: None,
    };
    let mut released_parts = parts_of(
        Released,
        &[
            ("released_objects_missing", Zero),
            ("store_objects", Monotone),
            ("store_objects_missing", Zero),
            (
                "unreachable_objects",
                if run_ended {
                    MonotoneUnlessLate
                } else {
                    Monotone
                },
            ),
        ],
    );
    if run_ended {
        released_parts.push((LATE_OBJECTS, ResumablyOpen, Any));
    }
    let released = Expectation {
        row: Row::R27,
        class: Released,
        holds: Balanced,
        parts: released_parts,
        kept: None,
    };
    let mut rows = vec![
        expect(Row::R3, Released, Balanced),
        expect(Row::R4, Released, Balanced),
        expect(Row::R13, Released, Zero),
        consumed,
        expect(Row::R16, PersistentOutput, Retained),
        expect(Row::R17, Released, Absent),
        expect(Row::R20, PersistentOutput, Balanced),
        outputs,
        expect(Row::R22, Released, Balanced),
        expect(Row::R25, PersistentOutput, Retained),
        released,
    ];
    let ended = [
        expect(Row::R1, Released, Zero),
        expect(Row::R2, Released, Zero),
        late(Row::R9),
        late(Row::R10),
        expect(Row::R12, Pruned, Absent),
        root,
        expect(Row::R19, Pruned, Absent),
        expect(Row::R23, Pruned, Absent),
        late(Row::R24),
        expect(Row::R26, Released, Absent),
        expect(Row::R28, Released, Absent),
    ];
    match outcome {
        Outcome::Complete => rows.extend(ended.into_iter().chain([
            expect(Row::R5, Released, Zero),
            expect(Row::R6, Consumed, Zero),
            expect(Row::R7, Released, Zero),
            expect(Row::R8, Released, Zero),
            expect(Row::R11, Pruned, Absent),
            expect(Row::R15, Consumed, Zero),
        ])),
        Outcome::Parked => rows.extend(ended.into_iter().chain([
            expect(Row::R5, Released, Zero),
            expect(Row::R6, ResumablyOpen, Retained),
            expect(Row::R7, ResumablyOpen, Retained),
            expect(Row::R8, ResumablyOpen, Retained),
            expect(Row::R11, ResumablyOpen, Retained),
            expect(Row::R15, ResumablyOpen, Present),
        ])),
        Outcome::Halted => rows.extend(ended.into_iter().chain([
            expect(Row::R5, Void, Zero),
            expect(Row::R6, Void, Any),
            expect(Row::R7, Void, Any),
            expect(Row::R8, Void, Any),
            expect(Row::R11, PersistentOutput, Retained),
            expect(Row::R15, Void, Any),
        ])),
        Outcome::BudgetExceeded => rows.extend(ended.into_iter().chain([
            expect(Row::R5, Released, Zero),
            expect(Row::R6, ResumablyOpen, Retained),
            expect(Row::R7, ResumablyOpen, Retained),
            expect(Row::R8, ResumablyOpen, Retained),
            expect(Row::R11, ResumablyOpen, Retained),
            expect(Row::R15, ResumablyOpen, Retained),
        ])),
        Outcome::NoRunFinished => rows.extend([
            expect(Row::R1, ResumablyOpen, Retained),
            expect(Row::R2, ResumablyOpen, Retained),
            expect(Row::R5, ResumablyOpen, Retained),
            expect(Row::R6, ResumablyOpen, Retained),
            expect(Row::R7, ResumablyOpen, Retained),
            expect(Row::R8, ResumablyOpen, Retained),
            expect(Row::R9, ResumablyOpen, Retained),
            expect(Row::R10, ResumablyOpen, Retained),
            expect(Row::R11, ResumablyOpen, Retained),
            expect(Row::R12, ResumablyOpen, Retained),
            expect(Row::R15, ResumablyOpen, Retained),
            expect(Row::R18, ResumablyOpen, Present),
            expect(Row::R19, ResumablyOpen, Retained),
            expect(Row::R23, ResumablyOpen, Retained),
            expect(Row::R24, ResumablyOpen, Retained),
            expect(Row::R26, ResumablyOpen, Retained),
            expect(Row::R28, ResumablyOpen, Any),
        ]),
    }
    rows.sort_by_key(|expectation| expectation.row);
    rows
}
