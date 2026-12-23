use std::collections::{BTreeMap, BTreeSet};

use crate::events::{AttemptRecord, BudgetKind, ReviewRecord};
use crate::topology::events::{SequenceId, TopologyEvent, TopologyEventBody};
use crate::topology::registry::TaskKey;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Spend {
    run: f64,
    per_task: BTreeMap<TaskKey, f64>,
}

impl Spend {
    pub const fn run_total(&self) -> f64 {
        self.run
    }

    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn record(&mut self, key: TaskKey, record: &AttemptRecord) {
        self.record_charge(key, record.cost_usd, &record.reviews);
    }

    /// Adds what one attempt reported, its worker's price and the prices of its review passes, to
    /// the run and to its task. A price nobody reported adds nothing.
    pub fn record_charge(
        &mut self,
        key: TaskKey,
        cost_usd: Option<f64>,
        reviews: &[crate::events::ReviewRecord],
    ) {
        let passes: f64 = reviews.iter().filter_map(|review| review.cost_usd).sum();
        let attempt = cost_usd.unwrap_or(0.0) + passes;
        self.run += attempt;
        *self.per_task.entry(key).or_insert(0.0) += attempt;
    }

    pub fn record_reviews(&mut self, key: TaskKey, reviews: &[crate::events::ReviewRecord]) {
        for review in reviews {
            self.record_review_cost(key, review.cost_usd);
        }
    }

    pub fn record_review_cost(&mut self, key: TaskKey, cost_usd: Option<f64>) {
        let cost = cost_usd.unwrap_or(0.0);
        self.run += cost;
        *self.per_task.entry(key).or_insert(0.0) += cost;
    }

    fn record_unattributed_reviews(&mut self, reviews: &[crate::events::ReviewRecord]) {
        for review in reviews {
            self.run += review.cost_usd.unwrap_or(0.0);
        }
    }

    #[must_use]
    pub fn replay(events: &[TopologyEvent]) -> Self {
        let mut spend = Self::new();
        let mut verifying: Option<(SequenceId, TaskKey)> = None;
        for event in events {
            match &event.body {
                TopologyEventBody::AttemptFinished { data } => spend.record(data.key, &data.record),
                TopologyEventBody::AttemptCharged { data } => {
                    spend.record_charge(data.key, data.cost_usd, &data.reviews);
                }
                TopologyEventBody::CandidatePrepared { data } => {
                    spend.record(data.key, &data.attempt);
                }
                TopologyEventBody::MergeVerificationStarted { data } => {
                    verifying = Some((data.sequence, data.candidate.key));
                }
                TopologyEventBody::MergeVerificationUnavailable { data } => {
                    match verifying
                        .take()
                        .filter(|(sequence, _)| *sequence == data.sequence)
                    {
                        Some((_, key)) => spend.record_reviews(key, &data.reviews),
                        None => spend.record_unattributed_reviews(&data.reviews),
                    }
                }
                TopologyEventBody::MergeVerificationCharged { data } => {
                    match verifying
                        .as_ref()
                        .filter(|(sequence, _)| *sequence == data.sequence)
                    {
                        Some((_, key)) => spend.record_reviews(*key, &data.reviews),
                        None => spend.record_unattributed_reviews(&data.reviews),
                    }
                }
                TopologyEventBody::MergePrepared { data } => {
                    if let Some(verification) = &data.verification {
                        spend.record_reviews(data.key, &verification.reviews);
                    }
                }
                TopologyEventBody::MergeRejected { data } => {
                    if let crate::topology::events::RejectionDisposition::CodeRejected {
                        verification,
                    } = &data.disposition
                    {
                        spend.record_reviews(data.candidate.key, &verification.reviews);
                    }
                }
                _ => {}
            }
        }
        spend
    }

    #[must_use]
    pub fn run_usd(&self) -> f64 {
        self.run
    }

    #[must_use]
    pub fn task_usd(&self, key: TaskKey) -> f64 {
        self.per_task.get(&key).copied().unwrap_or(0.0)
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct IntegrationReviews {
    by_task: BTreeMap<TaskKey, Vec<ReviewRecord>>,
    unattributed: Vec<ReviewRecord>,
    interrupted: BTreeSet<TaskKey>,
    interrupted_unattributed: bool,
}

impl IntegrationReviews {
    #[must_use]
    pub fn replay(events: &[TopologyEvent]) -> Self {
        let mut reviews = Self::default();
        let mut verifying: Option<(SequenceId, TaskKey)> = None;
        for event in events {
            match &event.body {
                TopologyEventBody::MergeVerificationStarted { data } => {
                    verifying = Some((data.sequence, data.candidate.key));
                }
                TopologyEventBody::MergeVerificationUnavailable { data } => {
                    let key = verifying
                        .take()
                        .filter(|(sequence, _)| *sequence == data.sequence)
                        .map(|(_, key)| key);
                    reviews.add(key, &data.reviews);
                }
                TopologyEventBody::MergeVerificationCharged { data } => {
                    let key = verifying
                        .as_ref()
                        .filter(|(sequence, _)| *sequence == data.sequence)
                        .map(|(_, key)| *key);
                    reviews.add(key, &data.reviews);
                }
                TopologyEventBody::MergePrepared { data } => {
                    if let Some(verification) = &data.verification {
                        reviews.add(Some(data.key), &verification.reviews);
                    }
                }
                TopologyEventBody::MergeRejected { data } => {
                    if let crate::topology::events::RejectionDisposition::CodeRejected {
                        verification,
                    } = &data.disposition
                    {
                        reviews.add(Some(data.candidate.key), &verification.reviews);
                    }
                }
                TopologyEventBody::MergeVerificationInterrupted { data } => {
                    match verifying
                        .take()
                        .filter(|(sequence, _)| *sequence == data.sequence)
                    {
                        Some((_, key)) => {
                            reviews.interrupted.insert(key);
                        }
                        None => reviews.interrupted_unattributed = true,
                    }
                }
                _ => {}
            }
        }
        reviews
    }

    fn add(&mut self, key: Option<TaskKey>, passes: &[ReviewRecord]) {
        match key {
            Some(key) => self
                .by_task
                .entry(key)
                .or_default()
                .extend(passes.iter().cloned()),
            None => self.unattributed.extend(passes.iter().cloned()),
        }
    }

    #[must_use]
    pub fn of_task(&self, key: TaskKey) -> &[ReviewRecord] {
        self.by_task.get(&key).map_or(&[][..], Vec::as_slice)
    }

    #[must_use]
    pub fn unattributed(&self) -> &[ReviewRecord] {
        &self.unattributed
    }

    pub fn all(&self) -> impl Iterator<Item = &ReviewRecord> {
        self.by_task.values().flatten().chain(&self.unattributed)
    }

    #[must_use]
    pub fn spend_unknown(&self, key: TaskKey) -> bool {
        self.interrupted.contains(&key)
            || self
                .of_task(key)
                .iter()
                .any(|review| review.cost_usd.is_none())
    }

    #[must_use]
    pub const fn interrupted_unattributed(&self) -> bool {
        self.interrupted_unattributed
    }

    #[must_use]
    pub fn unattributed_spend_unknown(&self) -> bool {
        self.interrupted_unattributed
            || self
                .unattributed
                .iter()
                .any(|review| review.cost_usd.is_none())
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Ceiling {
    pub run_usd: Option<f64>,
    pub task_usd: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Breach {
    pub budget: BudgetKind,
    pub limit_usd: f64,
    pub spent_usd: f64,
}

impl Ceiling {
    #[must_use]
    pub const fn unlimited() -> Self {
        Self {
            run_usd: None,
            task_usd: None,
        }
    }

    #[must_use]
    pub fn breach(&self, spend: &Spend, key: TaskKey) -> Option<Breach> {
        self.run_breach(spend)
            .or_else(|| self.task_breach(spend, key))
    }

    pub(super) fn run_breach(&self, spend: &Spend) -> Option<Breach> {
        let limit = self.run_usd?;
        let spent = spend.run_usd();
        (spent >= limit).then_some(Breach {
            budget: BudgetKind::Run,
            limit_usd: limit,
            spent_usd: spent,
        })
    }

    pub(super) fn task_breach(&self, spend: &Spend, key: TaskKey) -> Option<Breach> {
        let limit = self.task_usd?;
        let spent = spend.task_usd(key);
        (spent >= limit).then_some(Breach {
            budget: BudgetKind::Task,
            limit_usd: limit,
            spent_usd: spent,
        })
    }
}
