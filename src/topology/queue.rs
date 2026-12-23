use std::collections::BTreeMap;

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

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CandidateQueue {
    entries: Vec<QueueEntry>,
    /// Where each queued generation stands in `entries`; its first place, should it stand there twice.
    places: BTreeMap<(TaskKey, GenerationId), usize>,
}

impl CandidateQueue {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, entry: QueueEntry) {
        self.places
            .entry((entry.key(), entry.generation()))
            .or_insert(self.entries.len());
        self.entries.push(entry);
    }

    pub fn remove(&mut self, key: TaskKey, generation: GenerationId) {
        if self.places.remove(&(key, generation)).is_none() {
            return;
        }
        let leaves = |entry: &QueueEntry| entry.key() == key && entry.generation() == generation;
        let removed: Vec<usize> = (0..)
            .zip(&self.entries)
            .filter_map(|(place, entry)| leaves(entry).then_some(place))
            .collect();
        self.entries.retain(|entry| !leaves(entry));
        for place in self.places.values_mut() {
            *place -= removed.partition_point(|gone| *gone < *place);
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
        let place = *self.places.get(&(key, generation))?;
        self.entries.get(place)
    }

    /// The caller leaves the entry's candidate as it is: `places` is keyed by it.
    pub fn get_mut(&mut self, key: TaskKey, generation: GenerationId) -> Option<&mut QueueEntry> {
        let place = *self.places.get(&(key, generation))?;
        self.entries.get_mut(place)
    }

    pub fn holds_task(&self, key: TaskKey) -> bool {
        let generations = (key, GenerationId(u32::MIN))..=(key, GenerationId(u32::MAX));
        self.places.range(generations).next().is_some()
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
    }

    #[test]
    fn the_queue_answers_for_a_task_as_a_scan_of_its_entries_does() {
        let mut choices = Vec::new();
        for key in KEYS {
            for generation in GENERATIONS {
                choices.push(Step::Push(key, generation));
                choices.push(Step::Remove(key, generation));
                choices.push(Step::Mark(key, generation));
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
        assert_eq!(reached.len(), 12_usize.pow(4));
    }
}
