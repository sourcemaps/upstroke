use std::collections::BTreeMap;
use std::fmt;

use crate::topology::events::{CandidateRef, GenerationId, SequenceId};
use crate::topology::leases::LeaseTable;
use crate::topology::paths::{PathPolicy, PathSet};
use crate::topology::registry::TaskKey;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueueEntry {
    pub candidate: CandidateRef,
    pub paths: PathSet,
    pub lineage_root: Option<TaskKey>,
    pub verification_deferred: bool,
    pub defers: u32,
    pub sequence: Option<SequenceId>,
}

impl QueueEntry {
    pub fn key(&self) -> TaskKey {
        self.candidate.key
    }

    pub fn generation(&self) -> GenerationId {
        self.candidate.generation
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ineligible {
    AwaitingInput,
    VerificationDeferred,
    InsideLineage { root: TaskKey },
    BehindOlderLineage { root: TaskKey },
}

#[derive(Clone, Default)]
pub struct CandidateQueue {
    entries: Vec<QueueEntry>,
    /// How many of the `entries` each task has, the `lent` one left out.
    counted: BTreeMap<TaskKey, usize>,
    /// The place of the entry `get_mut` handed out last. Its borrower can put another task's entry
    /// there, so `holds_task` looks at it until the next `remove` or `get_mut` counts it again.
    lent: Option<usize>,
}

/// The census tells two states apart by their debug text. `counted` and `lent` also depend on the
/// order of the events that led to a state, so the text has the entries only.
impl fmt::Debug for CandidateQueue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CandidateQueue")
            .field("entries", &self.entries)
            .finish()
    }
}

/// Two queues are equal when they hold the same entries in the same order.
impl PartialEq for CandidateQueue {
    fn eq(&self, other: &Self) -> bool {
        self.entries == other.entries
    }
}

impl Eq for CandidateQueue {}

impl CandidateQueue {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, entry: QueueEntry) {
        *self.counted.entry(entry.key()).or_default() += 1;
        self.entries.push(entry);
    }

    pub fn remove(&mut self, key: TaskKey, generation: GenerationId) {
        self.count_lent();
        let before = self.entries.len();
        self.entries
            .retain(|entry| entry.key() != key || entry.generation() != generation);
        self.uncount(key, before - self.entries.len());
    }

    fn count_lent(&mut self) {
        if let Some(entry) = self.lent.take().and_then(|place| self.entries.get(place)) {
            *self.counted.entry(entry.key()).or_default() += 1;
        }
    }

    fn uncount(&mut self, key: TaskKey, entries: usize) {
        if let Some(count) = self.counted.get_mut(&key) {
            *count -= entries;
            if *count == 0 {
                self.counted.remove(&key);
            }
        }
    }

    pub fn entries(&self) -> &[QueueEntry] {
        &self.entries
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn get(&self, key: TaskKey, generation: GenerationId) -> Option<&QueueEntry> {
        self.entries
            .iter()
            .find(|entry| entry.key() == key && entry.generation() == generation)
    }

    pub fn get_mut(&mut self, key: TaskKey, generation: GenerationId) -> Option<&mut QueueEntry> {
        self.count_lent();
        let place = self
            .entries
            .iter()
            .position(|entry| entry.key() == key && entry.generation() == generation)?;
        self.uncount(key, 1);
        self.lent = Some(place);
        self.entries.get_mut(place)
    }

    pub fn holds_task(&self, key: TaskKey) -> bool {
        let lent = self.lent.and_then(|place| self.entries.get(place));
        self.counted.contains_key(&key) || lent.is_some_and(|entry| entry.key() == key)
    }

    pub fn wake_deferred(&mut self) {
        for entry in &mut self.entries {
            entry.verification_deferred = false;
        }
    }

    pub fn ineligible<F>(
        entry: &QueueEntry,
        awaiting_input: &F,
        leases: &LeaseTable,
        policy: &PathPolicy,
    ) -> Option<Ineligible>
    where
        F: Fn(TaskKey) -> bool,
    {
        if awaiting_input(entry.key()) {
            return Some(Ineligible::AwaitingInput);
        }
        if entry.verification_deferred {
            return Some(Ineligible::VerificationDeferred);
        }
        let mut overlapping = leases.overlapping_lineages(&entry.paths, policy);
        match entry.lineage_root {
            None => overlapping
                .next()
                .map(|lease| Ineligible::InsideLineage { root: lease.root }),
            Some(mine) => {
                let own_age = leases.lineage(mine).map_or(u32::MAX, |lease| lease.age);
                overlapping
                    .find(|lease| lease.root != mine && lease.age < own_age)
                    .map(|lease| Ineligible::BehindOlderLineage { root: lease.root })
            }
        }
    }

    pub fn first_eligible<F>(
        &self,
        awaiting_input: F,
        leases: &LeaseTable,
        policy: &PathPolicy,
    ) -> Option<&QueueEntry>
    where
        F: Fn(TaskKey) -> bool,
    {
        self.entries
            .iter()
            .find(|entry| Self::ineligible(entry, &awaiting_input, leases, policy).is_none())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::topology::events::{CommitSha, GitRef};

    const KEYS: [TaskKey; 2] = [TaskKey(1), TaskKey(2)];
    const GENERATIONS: [GenerationId; 2] = [GenerationId(0), GenerationId(u32::MAX)];

    #[derive(Debug, Clone, Copy)]
    enum Step {
        Push(TaskKey, GenerationId),
        Remove(TaskKey, GenerationId),
        Mark(TaskKey, GenerationId),
        Replace(TaskKey, GenerationId),
    }

    fn entry(key: TaskKey, generation: GenerationId, pushed_at: u32) -> QueueEntry {
        QueueEntry {
            candidate: CandidateRef {
                key,
                generation,
                commit_sha: CommitSha("a".repeat(40)),
                candidate_ref: GitRef("candidate".to_owned()),
            },
            paths: PathSet::RepoWide,
            lineage_root: None,
            verification_deferred: false,
            defers: pushed_at,
            sequence: None,
        }
    }

    fn step(queue: &mut CandidateQueue, scanned: &mut Vec<QueueEntry>, at: u32, step: Step) {
        let is = |entry: &QueueEntry, key, generation| {
            entry.key() == key && entry.generation() == generation
        };
        match step {
            Step::Push(key, generation) => {
                queue.push(entry(key, generation, at));
                scanned.push(entry(key, generation, at));
            }
            Step::Remove(key, generation) => {
                queue.remove(key, generation);
                scanned.retain(|entry| !is(entry, key, generation));
            }
            Step::Mark(key, generation) => {
                let sequence = Some(SequenceId(at));
                if let Some(entry) = queue.get_mut(key, generation) {
                    entry.sequence = sequence;
                }
                if let Some(entry) = scanned.iter_mut().find(|entry| is(entry, key, generation)) {
                    entry.sequence = sequence;
                }
            }
            Step::Replace(key, generation) => {
                let other = TaskKey(if key == TaskKey(1) { 2 } else { 1 });
                if let Some(lent) = queue.get_mut(key, generation) {
                    *lent = entry(other, generation, at);
                }
                if let Some(found) = scanned.iter_mut().find(|entry| is(entry, key, generation)) {
                    *found = entry(other, generation, at);
                }
            }
        }
    }

    fn assert_answers_like_a_scan(queue: &CandidateQueue, scanned: &[QueueEntry], steps: &[Step]) {
        assert_eq!(queue.entries(), scanned, "the order after {steps:?}");
        for key in KEYS.into_iter().chain([TaskKey(0), TaskKey(3)]) {
            assert_eq!(
                queue.holds_task(key),
                scanned.iter().any(|entry| entry.key() == key),
                "holds_task({key:?}) after {steps:?}",
            );
            for generation in GENERATIONS {
                assert_eq!(
                    queue.get(key, generation),
                    scanned
                        .iter()
                        .find(|entry| entry.key() == key && entry.generation() == generation),
                    "get({key:?}, {generation:?}) after {steps:?}",
                );
            }
        }
        let mut pushed_afresh = CandidateQueue::new();
        for entry in scanned {
            pushed_afresh.push(entry.clone());
        }
        assert_eq!(
            *queue, pushed_afresh,
            "two queues of the same entries after {steps:?}"
        );
        assert_eq!(
            format!("{queue:?}"),
            format!("CandidateQueue {{ entries: {scanned:?} }}"),
            "the text of the queue after {steps:?}"
        );
    }

    #[test]
    fn the_queue_answers_for_a_task_as_a_scan_of_its_entries_does() {
        let mut choices = Vec::new();
        for key in KEYS {
            for generation in GENERATIONS {
                choices.push(Step::Push(key, generation));
                choices.push(Step::Remove(key, generation));
                choices.push(Step::Mark(key, generation));
                choices.push(Step::Replace(key, generation));
            }
        }
        let mut reached = vec![(CandidateQueue::new(), Vec::new(), Vec::new())];
        for at in 0..4 {
            let mut next = Vec::new();
            for (queue, scanned, steps) in &reached {
                for choice in &choices {
                    let (mut queue, mut scanned, mut steps) =
                        (queue.clone(), scanned.clone(), steps.clone());
                    step(&mut queue, &mut scanned, at, *choice);
                    steps.push(*choice);
                    assert_answers_like_a_scan(&queue, &scanned, &steps);
                    next.push((queue, scanned, steps));
                }
            }
            reached = next;
        }
        assert_eq!(reached.len(), 16_usize.pow(4));
    }
}
