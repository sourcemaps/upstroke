//! Extended notes: `docs/internals/topology/fold/check_amendment.md`

use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum AmendmentRefusal {
    #[error(
        "its id is empty; an amendment is applied once under its id, and an empty id names \
         nothing a repeat could be recognized by"
    )]
    EmptyId,

    #[error(
        "an amendment with this id is already applied; an id is applied once, and a repeat \
         would edit the plan a second time"
    )]
    AlreadyApplied,

    #[error("it carries no op; an amendment edits at least one task")]
    NoOps,

    #[error(
        "it edits task {key} twice; an amendment edits a task at most once, so that what it \
         leaves does not depend on the order of its ops"
    )]
    KeyTwice { key: u32 },

    #[error("it edits task {key}, which is not in this run's registry")]
    UnregisteredKey { key: u32 },

    #[error(
        "its edit of task {key} changes none of the title, the body, the acceptance and the path \
         hints; an edit that changes nothing records nothing"
    )]
    Unchanged { key: u32 },

    #[error(
        "task {key} is {state}; only a pending, deferred or awaiting-input task's text is edited, \
         and this one has been built or settled from the text it has"
    )]
    WrongState { key: u32, state: &'static str },

    #[error("task {key} has an open generation, which works from the text it was dispatched with")]
    OpenGeneration { key: u32 },

    #[error(
        "task {key} has a candidate queued for merge, which was built from the text it was \
         dispatched with"
    )]
    Queued { key: u32 },

    #[error(
        "task {key} owns the open integration transaction, whose candidate was built from the \
         text it was dispatched with"
    )]
    OwnsTransaction { key: u32 },

    #[error("task {key} has a repair child, which was spawned from the text it has")]
    RepairChild { key: u32 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct EditFacts {
    pub(super) key: TaskKey,
    pub(super) state: TaskState,
    pub(super) open_generation: bool,
    pub(super) queued: bool,
    pub(super) owns_transaction: bool,
    pub(super) repair_child: bool,
}

pub(super) fn edit_refusal(facts: EditFacts) -> Option<AmendmentRefusal> {
    let key = facts.key.0;
    match facts.state {
        TaskState::Pending | TaskState::Deferred | TaskState::AwaitingInput => {}
        TaskState::AwaitingMerge
        | TaskState::AwaitingRepair
        | TaskState::Merged
        | TaskState::Failed => {
            return Some(AmendmentRefusal::WrongState {
                key,
                state: facts.state.name(),
            });
        }
    }
    if facts.open_generation {
        Some(AmendmentRefusal::OpenGeneration { key })
    } else if facts.queued {
        Some(AmendmentRefusal::Queued { key })
    } else if facts.owns_transaction {
        Some(AmendmentRefusal::OwnsTransaction { key })
    } else if facts.repair_child {
        Some(AmendmentRefusal::RepairChild { key })
    } else {
        None
    }
}

impl RunState {
    pub(super) fn check_plan_amended(&self, amended: &PlanAmended) -> Result<(), FoldError> {
        let refused = |refusal: AmendmentRefusal| FoldError::AmendmentRefused {
            amendment: amended.amendment.0.clone(),
            refusal,
        };
        if amended.amendment.0.is_empty() {
            return Err(refused(AmendmentRefusal::EmptyId));
        }
        if self.amendments.contains(&amended.amendment) {
            return Err(refused(AmendmentRefusal::AlreadyApplied));
        }
        if amended.ops.is_empty() {
            return Err(refused(AmendmentRefusal::NoOps));
        }
        let parents: BTreeSet<TaskKey> = self
            .registry
            .entries()
            .iter()
            .filter_map(|entry| entry.lineage.map(|lineage| lineage.parent))
            .collect();
        let mut named: BTreeSet<TaskKey> = BTreeSet::new();
        for op in &amended.ops {
            let AmendOp::EditSpec {
                key,
                title,
                body,
                acceptance,
                path_hints,
            } = op;
            if !named.insert(*key) {
                return Err(refused(AmendmentRefusal::KeyTwice { key: key.0 }));
            }
            let (Some(entry), Some(task)) = (self.registry.get(*key), self.tasks.get(key.index()))
            else {
                return Err(refused(AmendmentRefusal::UnregisteredKey { key: key.0 }));
            };
            if entry.spec.title == *title
                && entry.spec.body == *body
                && entry.spec.acceptance == *acceptance
                && entry.spec.path_hints == *path_hints
            {
                return Err(refused(AmendmentRefusal::Unchanged { key: key.0 }));
            }
            let facts = EditFacts {
                key: *key,
                state: task.state,
                open_generation: task.open().is_some(),
                queued: self.queue.holds_task(*key),
                owns_transaction: self
                    .transaction
                    .as_ref()
                    .is_some_and(|transaction| transaction.candidate.key == *key),
                repair_child: parents.contains(key),
            };
            if let Some(refusal) = edit_refusal(facts) {
                return Err(refused(refusal));
            }
        }
        Ok(())
    }
}
