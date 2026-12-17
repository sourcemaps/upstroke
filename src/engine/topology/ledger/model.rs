#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::fmt;

use serde::Serialize;

use crate::workspace_manager::IntentRecord;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub enum Row {
    R1,
    R2,
    R3,
    R4,
    R5,
    R6,
    R7,
    R8,
    R9,
    R10,
    R11,
    R12,
    R13,
    R14,
    R15,
    R16,
    R17,
    R18,
    R19,
    R20,
    R21,
    R22,
    R23,
    R24,
    R25,
    R26,
    R27,
    R28,
}

impl Row {
    pub const ALL: [Self; 28] = [
        Self::R1,
        Self::R2,
        Self::R3,
        Self::R4,
        Self::R5,
        Self::R6,
        Self::R7,
        Self::R8,
        Self::R9,
        Self::R10,
        Self::R11,
        Self::R12,
        Self::R13,
        Self::R14,
        Self::R15,
        Self::R16,
        Self::R17,
        Self::R18,
        Self::R19,
        Self::R20,
        Self::R21,
        Self::R22,
        Self::R23,
        Self::R24,
        Self::R25,
        Self::R26,
        Self::R27,
        Self::R28,
    ];

    #[must_use]
    pub const fn resource(self) -> &'static str {
        match self {
            Self::R1 => "pipeline entitlement",
            Self::R2 => "merge entitlement",
            Self::R3 => "agent slot + pool slot pair",
            Self::R4 => "invocation registration",
            Self::R5 => "predicted lease",
            Self::R6 => "queue position",
            Self::R7 => "candidate actual lease",
            Self::R8 => "lineage lease",
            Self::R9 => "task worktree + intent",
            Self::R10 => "staging worktree + intent",
            Self::R11 => "candidates ref",
            Self::R12 => "prepared/<seq> proposal pin",
            Self::R13 => "provisional reservation",
            Self::R14 => "consumed counters",
            Self::R15 => "question logical state",
            Self::R16 => "binding override",
            Self::R17 => "the coordinator's own lock holds",
            Self::R18 => "execution root directory",
            Self::R19 => "disposable Git view directory",
            Self::R20 => "per-agent credential volume",
            Self::R21 => "integration ref and run-directory contents",
            Self::R22 => "host process handle / job object",
            Self::R23 => "candidate-prepared pin",
            Self::R24 => "gate/review snapshot worktree + intent",
            Self::R25 => "the worktree lock file itself",
            Self::R26 => "container invocation + global intent",
            Self::R27 => "engine-created Git objects nothing references",
            Self::R28 => "a surviving reaper's shared cleanup hold",
        }
    }

    #[must_use]
    pub const fn domain(self) -> Domain {
        match self {
            Self::R1
            | Self::R2
            | Self::R3
            | Self::R4
            | Self::R5
            | Self::R6
            | Self::R7
            | Self::R8
            | Self::R13
            | Self::R14
            | Self::R15
            | Self::R16 => Domain::LogicalFoldBroker,
            Self::R17 | Self::R22 | Self::R28 => Domain::ProcessLocalOs,
            Self::R9
            | Self::R10
            | Self::R11
            | Self::R12
            | Self::R18
            | Self::R19
            | Self::R21
            | Self::R23
            | Self::R24
            | Self::R25
            | Self::R26
            | Self::R27 => Domain::ExternalPhysical,
            Self::R20 => Domain::OperatorOwned,
        }
    }
}

impl fmt::Display for Row {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Domain {
    LogicalFoldBroker,
    ProcessLocalOs,
    ExternalPhysical,
    OperatorOwned,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Class {
    Released,
    Consumed,
    PersistentOutput,
    Pruned,
    ResumablyOpen,
    Void,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Outcome {
    Complete,
    Parked,
    Halted,
    BudgetExceeded,
    NoRunFinished,
}

impl Outcome {
    pub const ALL: [Self; 5] = [
        Self::Complete,
        Self::Parked,
        Self::Halted,
        Self::BudgetExceeded,
        Self::NoRunFinished,
    ];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Fact {
    Zero,
    Held(u32),
    Absent,
    Present(u32),
    Balanced,
    Unbalanced,
    Late { crossed: u32, attributed: u32 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Requirement {
    Zero,
    Absent,
    Present,
    Retained,
    Balanced,
    Monotone,
    Any,
    Attributed,
    AbsentUnlessLate,
    MonotoneUnlessLate,
}

impl Requirement {
    #[must_use]
    pub const fn admits(self, before: Fact, after: Fact) -> bool {
        self.admits_beside(before, after, LateTotals::NONE)
    }

    #[must_use]
    pub const fn admits_beside(self, before: Fact, after: Fact, late: LateTotals) -> bool {
        match self {
            Self::Zero | Self::Absent => matches!(after, Fact::Zero | Fact::Absent),
            Self::Present => matches!(after, Fact::Present(_) | Fact::Held(_)),
            Self::Retained => {
                before.count() == after.count() && before.is_zero() == after.is_zero()
            }
            Self::Balanced => matches!(after, Fact::Balanced),
            Self::Monotone => after.count() >= before.count(),
            Self::Any => true,
            Self::Attributed => match after {
                Fact::Zero | Fact::Absent => true,
                Fact::Late {
                    crossed,
                    attributed,
                } => crossed == attributed,
                Fact::Held(_) | Fact::Present(_) | Fact::Balanced | Fact::Unbalanced => false,
            },
            Self::AbsentUnlessLate => match after {
                Fact::Zero | Fact::Absent => true,
                Fact::Present(_) => late.instances > 0,
                Fact::Held(_) | Fact::Balanced | Fact::Unbalanced | Fact::Late { .. } => false,
            },
            Self::MonotoneUnlessLate => {
                after.count().saturating_add(late.referenced) >= before.count()
            }
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct LateTotals {
    pub instances: u32,
    pub referenced: u32,
}

impl LateTotals {
    pub const NONE: Self = Self {
        instances: 0,
        referenced: 0,
    };

    #[must_use]
    pub fn of(ledger: &Ledger) -> Self {
        let instances = LATE_ROWS
            .iter()
            .filter_map(|(row, _)| ledger.observation(*row)?.part(LATE_PART))
            .map(|fact| match fact {
                Fact::Late { attributed, .. } => attributed,
                Fact::Zero
                | Fact::Held(_)
                | Fact::Absent
                | Fact::Present(_)
                | Fact::Balanced
                | Fact::Unbalanced => 0,
            })
            .fold(0u32, u32::saturating_add);
        let referenced = ledger
            .observation(Row::R27)
            .and_then(|observation| observation.part(LATE_OBJECTS))
            .map_or(0, Fact::count);
        Self {
            instances,
            referenced,
        }
    }
}

impl Fact {
    #[must_use]
    pub const fn count(self) -> u32 {
        match self {
            Self::Zero | Self::Absent | Self::Unbalanced => 0,
            Self::Held(n) | Self::Present(n) => n,
            Self::Balanced => 1,
            Self::Late { crossed, .. } => crossed,
        }
    }

    #[must_use]
    pub const fn is_zero(self) -> bool {
        matches!(
            self,
            Self::Zero | Self::Absent | Self::Late { crossed: 0, .. }
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Part {
    pub name: &'static str,
    pub fact: Fact,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Observation {
    pub row: Row,
    pub fact: Fact,
    pub parts: Vec<Part>,
    pub evidence: String,
}

impl Observation {
    #[must_use]
    pub fn part(&self, name: &str) -> Option<Fact> {
        self.parts
            .iter()
            .find(|part| part.name == name)
            .map(|part| part.fact)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Expectation {
    pub row: Row,
    pub class: Class,
    pub holds: Requirement,
    pub parts: Vec<(&'static str, Class, Requirement)>,
    pub kept: Option<Class>,
}

impl Expectation {
    #[must_use]
    pub fn class_beside(&self, after: Fact, late: LateTotals) -> Class {
        match self.kept {
            Some(kept) if matches!(after, Fact::Present(_)) && late.instances > 0 => kept,
            Some(_) | None => self.class,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Disagreement {
    pub row: Row,
    pub part: Option<&'static str>,
    pub class: Class,
    pub expected: Requirement,
    pub before: Fact,
    pub after: Fact,
    pub evidence: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProcessLocal {
    pub invocations_balanced: bool,
    pub entitlements_held: u32,
    pub run_lock_held: bool,
    pub cleanup_hold_observed: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PhysicalInventory {
    pub task_slots: u32,
    pub staging_slots: u32,
    pub snapshot_slots: u32,
    pub candidates_refs: u32,
    pub prepared_pins: u32,
    pub candidate_pins: u32,
    pub integration_ref_present: bool,
    pub execution_root_present: bool,
    pub event_log_present: bool,
    pub plan_present: bool,
    pub report_present: bool,
    pub question_payloads: u32,
    pub answer_files: u32,
    pub partial_files: u32,
    pub marker_present: bool,
    pub owner_record_present: bool,
    pub commit_record_present: bool,
    pub private_artifacts: u32,
    pub run_lock_file_present: bool,
    pub cleanup_lock_file_present: bool,
    pub worktree_lock_file_present: bool,
    pub container_intents: u32,
    pub volumes_unchanged: bool,
    pub unreachable_objects: u32,
    pub store_objects: u32,
    pub store_objects_missing: u32,
    pub released_objects_checked: u32,
    pub released_objects_missing: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstanceSeen {
    pub row: Row,
    pub name: String,
    pub directory: bool,
    pub references: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LateInventory {
    pub instances: Vec<InstanceSeen>,
    pub intents: Vec<String>,
    pub at_sweep: Option<Vec<(Row, String)>>,
    pub records: Vec<IntentRecord>,
    pub unreachable_before: Vec<String>,
}

pub const LATE_ROWS: [(Row, &str); 3] = [
    (Row::R9, "tasks"),
    (Row::R10, "merge"),
    (Row::R24, "snapshots"),
];

pub const LATE_PART: &str = "late_instances";

pub const LATE_OBJECTS: &str = "late_referenced_objects";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Ledger {
    pub observations: Vec<Observation>,
    pub at_sweep_inventory: bool,
}

impl Ledger {
    #[must_use]
    pub fn observation(&self, row: Row) -> Option<&Observation> {
        self.observations
            .iter()
            .find(|observation| observation.row == row)
    }

    #[must_use]
    pub fn fact(&self, row: Row) -> Option<Fact> {
        self.observation(row).map(|observation| observation.fact)
    }
}
