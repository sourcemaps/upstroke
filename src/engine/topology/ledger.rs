use std::collections::{BTreeMap, BTreeSet};

use crate::topology::events::{TopologyEvent, TopologyEventBody, UnavailableOutcome};
use crate::topology::fold::{GenerationClass, TaskState, TopologyFold};
use crate::topology::leases::LeaseOwner;
use crate::topology::registry::{Origin, TaskKey, TaskRegistry};
use crate::workspace_manager::{InstanceTag, IntentRecord, SlotInstance};

mod equation;
mod model;
mod observe;
mod record;

#[cfg_attr(
    not(test),
    expect(
        unused_imports,
        reason = "preserves engine::topology::ledger::equation public re-export path used by tests"
    )
)]
pub use self::equation::equation;
#[cfg_attr(
    not(test),
    expect(
        unused_imports,
        reason = "preserves engine::topology::ledger::* public re-export paths used by tests"
    )
)]
pub use self::model::{
    Class, Disagreement, InstanceSeen, LATE_OBJECTS, LATE_PART, Observation, Outcome, Part,
    Requirement,
};
#[expect(
    unused_imports,
    reason = "preserves engine::topology::ledger::* public re-export paths"
)]
pub use self::model::{Domain, Expectation, LateTotals};
pub use self::model::{
    Fact, LATE_ROWS, LateInventory, Ledger, PhysicalInventory, ProcessLocal, Row,
};
#[expect(
    unused_imports,
    reason = "preserves engine::topology::ledger::* public re-export paths"
)]
pub use self::record::{LedgerRecord, LedgerRecordPart};
#[cfg_attr(
    not(test),
    expect(
        unused_imports,
        reason = "preserves engine::topology::ledger::* public re-export paths used by tests"
    )
)]
pub use self::record::{LedgerRecordRow, check, record};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Census {
    at_sweep: bool,
    crossed: BTreeMap<Row, u32>,
    attributed: BTreeMap<Row, u32>,
    referenced: u32,
}

impl Census {
    fn crossed(&self, row: Row) -> u32 {
        self.crossed.get(&row).copied().unwrap_or_default()
    }

    fn attributed(&self, row: Row) -> u32 {
        self.attributed.get(&row).copied().unwrap_or_default()
    }

    fn late(&self, row: Row) -> Fact {
        Fact::Late {
            crossed: self.crossed(row),
            attributed: self.attributed(row),
        }
    }

    fn instances(&self) -> u32 {
        self.attributed
            .values()
            .copied()
            .fold(0u32, u32::saturating_add)
    }

    fn slots(&self, row: Row, slots: u32) -> Fact {
        slots
            .checked_sub(self.crossed(row))
            .map_or(Fact::Unbalanced, observe::presence)
    }

    fn clause(&self, row: Row) -> String {
        if self.at_sweep {
            format!(
                ", {} of them crossed the final sweep, {} attributed to an earlier incarnation \
                 of this run",
                self.crossed(row),
                self.attributed(row)
            )
        } else {
            String::new()
        }
    }
}

fn earlier_incarnations(
    events: &[TopologyEvent],
    records: &[IntentRecord],
) -> BTreeSet<InstanceTag> {
    let mut run = None;
    let mut tags = BTreeSet::new();
    for event in events {
        match &event.body {
            TopologyEventBody::RunStarted { data } => {
                run = Some(data.run_id.as_str());
                tags.insert(InstanceTag::of_incarnation(&data.incarnation.0));
            }
            TopologyEventBody::RunResumed { data } => {
                tags.insert(InstanceTag::of_incarnation(&data.incarnation.0));
            }
            _ => {}
        }
    }
    for record in records {
        if run == Some(record.run_id()) {
            tags.insert(InstanceTag::of_incarnation(record.incarnation()));
        }
    }
    tags
}

fn take_census(events: &[TopologyEvent], late: &LateInventory) -> Census {
    let mut census = Census {
        at_sweep: late.at_sweep.is_some(),
        ..Census::default()
    };
    let Some(listed) = &late.at_sweep else {
        return census;
    };
    let earlier = earlier_incarnations(events, &late.records);
    let named: BTreeSet<SlotInstance> = late
        .intents
        .iter()
        .filter_map(|name| SlotInstance::from_intent_name(name.as_str()))
        .collect();
    let unreachable: BTreeSet<&str> = late.unreachable_before.iter().map(String::as_str).collect();
    let mut referenced = BTreeSet::new();
    for seen in &late.instances {
        let Some((_, namespace)) = LATE_ROWS.iter().find(|(row, _)| *row == seen.row) else {
            continue;
        };
        if !seen.directory {
            continue;
        }
        let Some(instance) = SlotInstance::from_entry(namespace, &seen.name)
            .filter(|instance| instance.slot().id().is_ok())
        else {
            continue;
        };
        if named.contains(&instance) {
            continue;
        }
        if listed
            .iter()
            .any(|(row, name)| *row == seen.row && *name == seen.name)
        {
            continue;
        }
        let crossed = census.crossed.entry(seen.row).or_default();
        *crossed = crossed.saturating_add(1);
        if instance.tag().is_some_and(|tag| earlier.contains(tag)) {
            let attributed = census.attributed.entry(seen.row).or_default();
            *attributed = attributed.saturating_add(1);
            referenced.extend(
                seen.references
                    .iter()
                    .map(String::as_str)
                    .filter(|object| unreachable.contains(object)),
            );
        }
    }
    census.referenced = u32::try_from(referenced.len()).unwrap_or(u32::MAX);
    census
}

fn snapshot_fold(fold: &TopologyFold, events: &[TopologyEvent]) -> observe::FoldSnapshot {
    let keys = || TaskKey::range(fold.task_count());
    let leases = fold.leases();

    let pipeline = fold.pipeline_held();
    let mut predicted = 0;
    let mut candidate_leases = 0;
    let mut open_generations = Vec::new();
    for key in keys() {
        let Some(task) = fold.task(key) else { continue };
        for generation in &task.generations {
            let owner = LeaseOwner::Generation {
                key,
                generation: generation.id,
            };
            if leases.is_some_and(|table| table.holds(owner)) {
                predicted += 1;
            }
            if leases.is_some_and(|table| {
                table.holds(LeaseOwner::Candidate {
                    key,
                    generation: generation.id,
                })
            }) {
                candidate_leases += 1;
            }
            match generation.class {
                GenerationClass::OpenNoAttempt
                | GenerationClass::InFlight { .. }
                | GenerationClass::Promoting => {
                    open_generations.push(format!("k{} g{}", key.0, generation.id.0));
                }
                GenerationClass::RetainedIdle { .. } | GenerationClass::Closed => {}
            }
        }
    }
    let queued = fold.queue().map_or(0, |queue| queue.len());
    let lineages = leases.map_or(0, |table| table.lineages().len());
    let questions = fold.open_questions().map_or(0, BTreeMap::len);
    let overrides = keys()
        .filter(|key| fold.binding_override(*key).is_some())
        .count();
    let deferred = keys()
        .filter(|key| fold.task_state(*key) == Some(TaskState::Deferred))
        .count();
    let next_sequence = fold.next_sequence().map_or(0, |sequence| sequence.0);
    let generations = keys()
        .filter_map(|key| fold.task(key))
        .map(|task| u32::try_from(task.generations.len()).unwrap_or(u32::MAX))
        .fold(0u32, u32::saturating_add);
    let attempts = keys()
        .filter_map(|key| fold.task(key))
        .flat_map(|task| {
            task.generations
                .iter()
                .map(|generation| generation.attempts)
        })
        .fold(0u32, u32::saturating_add);
    let defers = u32::try_from(
        events
            .iter()
            .filter(|event| {
                matches!(
                    &event.body,
                    TopologyEventBody::MergeVerificationUnavailable { data }
                        if matches!(data.outcome, UnavailableOutcome::Deferred { .. })
                )
            })
            .count(),
    )
    .unwrap_or(u32::MAX);
    let entries = fold
        .registry()
        .map(TaskRegistry::entries)
        .unwrap_or_default();
    let display_ids = u32::try_from(entries.len()).unwrap_or(u32::MAX);
    let repairs = u32::try_from(
        entries
            .iter()
            .filter(|entry| entry.origin == Origin::MergeRepair)
            .count(),
    )
    .unwrap_or(u32::MAX);
    let lineage_index = entries
        .iter()
        .filter_map(|entry| entry.lineage.map(|lineage| lineage.index))
        .max()
        .unwrap_or(0);

    observe::FoldSnapshot {
        pipeline,
        open_generations,
        unresolved_transaction: fold.transaction().map(|transaction| transaction.sequence.0),
        predicted,
        queued,
        candidate_leases,
        lineages,
        task_count: fold.task_count(),
        next_sequence,
        display_ids,
        generations,
        attempts,
        lineage_index,
        repairs,
        defers,
        overrides,
        questions,
        deferred,
    }
}

#[must_use]
pub fn observe(
    fold: &TopologyFold,
    events: &[TopologyEvent],
    physical: &PhysicalInventory,
    process: &ProcessLocal,
) -> Ledger {
    observe_late(fold, events, physical, &LateInventory::default(), process)
}

#[must_use]
pub fn observe_late(
    fold: &TopologyFold,
    events: &[TopologyEvent],
    physical: &PhysicalInventory,
    late: &LateInventory,
    process: &ProcessLocal,
) -> Ledger {
    let census = take_census(events, late);
    let snapshot = snapshot_fold(fold, events);
    let observations = observe::build_observations(&snapshot, physical, &census, process);
    Ledger {
        observations,
        at_sweep_inventory: census.at_sweep,
    }
}

#[cfg(test)]
mod tests;
