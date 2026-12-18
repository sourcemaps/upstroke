#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::Census;
use super::model::{
    Fact, LATE_OBJECTS, LATE_PART, Observation, Part, PhysicalInventory, ProcessLocal, Row,
};

pub(super) struct FoldSnapshot {
    pub(super) pipeline: usize,
    pub(super) open_generations: Vec<String>,
    pub(super) unresolved_transaction: Option<u32>,
    pub(super) predicted: usize,
    pub(super) queued: usize,
    pub(super) candidate_leases: usize,
    pub(super) lineages: usize,
    pub(super) task_count: usize,
    pub(super) next_sequence: u32,
    pub(super) display_ids: u32,
    pub(super) generations: u32,
    pub(super) attempts: u32,
    pub(super) lineage_index: u32,
    pub(super) repairs: u32,
    pub(super) defers: u32,
    pub(super) overrides: usize,
    pub(super) questions: usize,
    pub(super) deferred: usize,
}

fn count(n: usize) -> Fact {
    match u32::try_from(n).unwrap_or(u32::MAX) {
        0 => Fact::Zero,
        held => Fact::Held(held),
    }
}

pub(super) fn presence(n: u32) -> Fact {
    if n == 0 {
        Fact::Absent
    } else {
        Fact::Present(n)
    }
}

fn present(is: bool) -> Fact {
    if is { Fact::Present(1) } else { Fact::Absent }
}

fn balanced(is: bool) -> Fact {
    if is { Fact::Balanced } else { Fact::Unbalanced }
}

fn yes(is: bool) -> &'static str {
    if is { "present" } else { "absent" }
}

pub(super) fn build_observations(
    snapshot: &FoldSnapshot,
    physical: &PhysicalInventory,
    census: &Census,
    process: &ProcessLocal,
) -> Vec<Observation> {
    vec![
        Observation {
            row: Row::R1,
            parts: Vec::new(),
            fact: count(snapshot.pipeline),
            evidence: format!(
                "{} held by the fold's count: open generations [{}], {} unresolved \
                 transaction",
                snapshot.pipeline,
                snapshot.open_generations.join(", "),
                usize::from(snapshot.unresolved_transaction.is_some())
            ),
        },
        Observation {
            row: Row::R2,
            parts: Vec::new(),
            fact: count(usize::from(snapshot.unresolved_transaction.is_some())),
            evidence: snapshot.unresolved_transaction.map_or_else(
                || "no unresolved integration transaction".to_owned(),
                |sequence| format!("sequence {sequence} unresolved"),
            ),
        },
        Observation {
            row: Row::R3,
            parts: Vec::new(),
            fact: balanced(process.invocations_balanced),
            evidence: "the slot pairs settle with the invocation ledger; certified as a \
                       process-local row at G6"
                .to_owned(),
        },
        Observation {
            row: Row::R4,
            parts: Vec::new(),
            fact: balanced(process.invocations_balanced),
            evidence: format!(
                "the invocation ledger {}",
                if process.invocations_balanced {
                    "balances"
                } else {
                    "does not balance"
                }
            ),
        },
        Observation {
            row: Row::R5,
            parts: Vec::new(),
            fact: count(snapshot.predicted),
            evidence: format!("{} generation lease(s) held", snapshot.predicted),
        },
        Observation {
            row: Row::R6,
            parts: Vec::new(),
            fact: count(snapshot.queued),
            evidence: format!("{} queue position(s) open", snapshot.queued),
        },
        Observation {
            row: Row::R7,
            parts: Vec::new(),
            fact: count(snapshot.candidate_leases),
            evidence: format!("{} candidate lease(s) held", snapshot.candidate_leases),
        },
        Observation {
            row: Row::R8,
            parts: Vec::new(),
            fact: count(snapshot.lineages),
            evidence: format!("{} lineage lease(s) held", snapshot.lineages),
        },
        Observation {
            row: Row::R9,
            parts: vec![Part {
                name: LATE_PART,
                fact: census.late(Row::R9),
            }],
            fact: census.slots(Row::R9, physical.task_slots),
            evidence: format!(
                "{} task intent(s) or worktree(s){}",
                physical.task_slots,
                census.clause(Row::R9)
            ),
        },
        Observation {
            row: Row::R10,
            parts: vec![Part {
                name: LATE_PART,
                fact: census.late(Row::R10),
            }],
            fact: census.slots(Row::R10, physical.staging_slots),
            evidence: format!(
                "{} staging intent(s) or worktree(s){}",
                physical.staging_slots,
                census.clause(Row::R10)
            ),
        },
        Observation {
            row: Row::R11,
            parts: Vec::new(),
            fact: presence(physical.candidates_refs),
            evidence: format!("{} candidates ref(s)", physical.candidates_refs),
        },
        Observation {
            row: Row::R12,
            parts: Vec::new(),
            fact: presence(physical.prepared_pins),
            evidence: format!("{} prepared/<seq> pin(s)", physical.prepared_pins),
        },
        Observation {
            row: Row::R13,
            parts: Vec::new(),
            fact: count(usize::try_from(process.entitlements_held).unwrap_or(usize::MAX)),
            evidence: format!(
                "{} provisional reservation(s) held at process end",
                process.entitlements_held
            ),
        },
        Observation {
            row: Row::R14,
            parts: vec![
                Part {
                    name: "merge_sequence",
                    fact: Fact::Present(snapshot.next_sequence),
                },
                Part {
                    name: "task_keys",
                    fact: Fact::Present(u32::try_from(snapshot.task_count).unwrap_or(u32::MAX)),
                },
                Part {
                    name: "display_ids",
                    fact: Fact::Present(snapshot.display_ids),
                },
                Part {
                    name: "generations",
                    fact: Fact::Present(snapshot.generations),
                },
                Part {
                    name: "attempts",
                    fact: Fact::Present(snapshot.attempts),
                },
                Part {
                    name: "lineage_indexes",
                    fact: Fact::Present(snapshot.lineage_index),
                },
                Part {
                    name: "repair_budget_units",
                    fact: Fact::Present(snapshot.repairs),
                },
                Part {
                    name: "verification_defers",
                    fact: Fact::Present(snapshot.defers),
                },
                Part {
                    name: "override_slots",
                    fact: Fact::Present(u32::try_from(snapshot.overrides).unwrap_or(u32::MAX)),
                },
            ],
            fact: Fact::Present(snapshot.next_sequence),
            evidence: format!(
                "next sequence {}, {} task key(s), {} display id(s), \
                 {} generation(s), {} attempt(s), lineage index {}, \
                 {} repair unit(s), {} verification defer(s) consumed (counted from \
                 the events, so a candidate's publication does not give them back), {} \
                 override slot(s); numbers are consumed, never reused",
                snapshot.next_sequence,
                snapshot.task_count,
                snapshot.display_ids,
                snapshot.generations,
                snapshot.attempts,
                snapshot.lineage_index,
                snapshot.repairs,
                snapshot.defers,
                snapshot.overrides,
            ),
        },
        Observation {
            row: Row::R15,
            parts: Vec::new(),
            fact: count(snapshot.questions),
            evidence: format!(
                "{} open question(s), {} deferred task(s)",
                snapshot.questions, snapshot.deferred
            ),
        },
        Observation {
            row: Row::R16,
            parts: Vec::new(),
            fact: presence(u32::try_from(snapshot.overrides).unwrap_or(u32::MAX)),
            evidence: format!("{} binding override(s) recorded", snapshot.overrides),
        },
        Observation {
            row: Row::R17,
            parts: Vec::new(),
            fact: present(process.run_lock_held),
            evidence: format!(
                "the run lock is {} after the process released it",
                if process.run_lock_held {
                    "held"
                } else {
                    "free"
                }
            ),
        },
        Observation {
            row: Row::R18,
            parts: Vec::new(),
            fact: present(physical.execution_root_present),
            evidence: format!(
                "the execution root is {}{}",
                if physical.execution_root_present {
                    "present"
                } else {
                    "pruned"
                },
                if census.at_sweep {
                    format!(
                        ", beside {} late instance(s) attributed to an earlier incarnation of \
                         this run",
                        census.instances()
                    )
                } else {
                    String::new()
                }
            ),
        },
        Observation {
            row: Row::R19,
            parts: Vec::new(),
            fact: presence(physical.container_intents),
            evidence: "a Git view lives and dies with its container invocation".to_owned(),
        },
        Observation {
            row: Row::R20,
            parts: Vec::new(),
            fact: balanced(physical.volumes_unchanged),
            evidence: "the credential volumes the run started with are the ones it ends with"
                .to_owned(),
        },
        Observation {
            row: Row::R21,
            parts: vec![
                Part {
                    name: "integration_ref",
                    fact: present(physical.integration_ref_present),
                },
                Part {
                    name: "events_jsonl",
                    fact: present(physical.event_log_present),
                },
                Part {
                    name: "plan_normalized",
                    fact: present(physical.plan_present),
                },
                Part {
                    name: "report",
                    fact: present(physical.report_present),
                },
                Part {
                    name: "question_payloads",
                    fact: presence(physical.question_payloads),
                },
                Part {
                    name: "answer_files",
                    fact: presence(physical.answer_files),
                },
                Part {
                    name: "partial_files",
                    fact: presence(physical.partial_files),
                },
                Part {
                    name: "marker",
                    fact: present(physical.marker_present),
                },
                Part {
                    name: "run_lock_file",
                    fact: present(physical.run_lock_file_present),
                },
                Part {
                    name: "cleanup_lock_file",
                    fact: present(physical.cleanup_lock_file_present),
                },
                Part {
                    name: "owner_record",
                    fact: present(physical.owner_record_present),
                },
                Part {
                    name: "commit_record",
                    fact: present(physical.commit_record_present),
                },
                Part {
                    name: "private_artifacts",
                    fact: presence(physical.private_artifacts),
                },
            ],
            fact: present(
                physical.event_log_present
                    && physical.plan_present
                    && physical.owner_record_present
                    && physical.commit_record_present
                    && physical.integration_ref_present
                    && physical.run_lock_file_present
                    && !physical.marker_present,
            ),
            evidence: format!(
                "integration ref {}, events.jsonl {}, plan.normalized.json {}, report {}, {} \
                 question payload(s), {} answer file(s), {} .partial, marker {}, run.lock file \
                 {}, cleanup.lock file {}, owner record {}, commit record {}, {} private \
                 artifact(s)",
                yes(physical.integration_ref_present),
                yes(physical.event_log_present),
                yes(physical.plan_present),
                yes(physical.report_present),
                physical.question_payloads,
                physical.answer_files,
                physical.partial_files,
                yes(physical.marker_present),
                yes(physical.run_lock_file_present),
                yes(physical.cleanup_lock_file_present),
                yes(physical.owner_record_present),
                yes(physical.commit_record_present),
                physical.private_artifacts,
            ),
        },
        Observation {
            row: Row::R22,
            parts: Vec::new(),
            fact: balanced(process.invocations_balanced),
            evidence: "every host process the run registered was settled".to_owned(),
        },
        Observation {
            row: Row::R23,
            parts: Vec::new(),
            fact: presence(physical.candidate_pins),
            evidence: format!("{} candidate-prepared pin(s)", physical.candidate_pins),
        },
        Observation {
            row: Row::R24,
            parts: vec![Part {
                name: LATE_PART,
                fact: census.late(Row::R24),
            }],
            fact: census.slots(Row::R24, physical.snapshot_slots),
            evidence: format!(
                "{} snapshot intent(s) or worktree(s){}",
                physical.snapshot_slots,
                census.clause(Row::R24)
            ),
        },
        Observation {
            row: Row::R25,
            parts: Vec::new(),
            fact: present(physical.worktree_lock_file_present),
            evidence: "the repository-scoped worktree lock file spans runs".to_owned(),
        },
        Observation {
            row: Row::R26,
            parts: Vec::new(),
            fact: presence(physical.container_intents),
            evidence: format!("{} container intent(s)", physical.container_intents),
        },
        Observation {
            row: Row::R27,
            parts: vec![
                Part {
                    name: "released_objects_missing",
                    fact: count(
                        usize::try_from(physical.released_objects_missing).unwrap_or(usize::MAX),
                    ),
                },
                Part {
                    name: "store_objects",
                    fact: Fact::Present(physical.store_objects),
                },
                Part {
                    name: "store_objects_missing",
                    fact: count(
                        usize::try_from(physical.store_objects_missing).unwrap_or(usize::MAX),
                    ),
                },
                Part {
                    name: "unreachable_objects",
                    fact: Fact::Present(physical.unreachable_objects),
                },
                Part {
                    name: LATE_OBJECTS,
                    fact: Fact::Present(census.referenced),
                },
            ],
            fact: balanced(
                physical.released_objects_missing == 0 && physical.store_objects_missing == 0,
            ),
            evidence: format!(
                "{} object(s) released by pruned refs, pins and worktrees checked, {} missing \
                 from Git's store; {} object(s) in the store, {} of those present before and \
                 missing now; fsck reports {} unreachable object(s) left to Git{}",
                physical.released_objects_checked,
                physical.released_objects_missing,
                physical.store_objects,
                physical.store_objects_missing,
                physical.unreachable_objects,
                if census.at_sweep {
                    format!(
                        "; {} object(s) unreachable before the command are referenced again by \
                         a late instance",
                        census.referenced
                    )
                } else {
                    String::new()
                }
            ),
        },
        Observation {
            row: Row::R28,
            parts: Vec::new(),
            fact: present(process.cleanup_hold_observed),
            evidence: format!(
                "a surviving cleanup hold is {}",
                if process.cleanup_hold_observed {
                    "observed"
                } else {
                    "not observed"
                }
            ),
        },
    ]
}
