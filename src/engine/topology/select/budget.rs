use std::collections::{BTreeMap, BTreeSet};

use crate::events::{AttemptRecord, BudgetKind, ReviewRecord};
use crate::topology::events::{SequenceId, TopologyEvent, TopologyEventBody};
use crate::topology::registry::TaskKey;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Spend {
    run: f64,
    per_task: BTreeMap<TaskKey, f64>,
}

/// What one attempt adds to the live totals ([`Spend::attempt_price`]). It borrows nothing from
/// the attempt's record, so it outlives an append that takes the record.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AttemptPrice(f64);

impl Spend {
    pub const fn run_total(&self) -> f64 {
        self.run
    }

    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// [`Self::record_charge`] for an attempt's own record.
    pub fn record(&mut self, key: TaskKey, record: &AttemptRecord) {
        self.record_charge(key, record.cost_usd, &record.reviews);
    }

    /// Adds what one attempt reported to the run and to its task: [`Self::attempt_price`], then
    /// [`Self::record_price`].
    ///
    /// The `record` methods keep the live totals, from the prices a process holds in memory. A
    /// price can differ in its last bit once the log gives it back, and [`Self::replay`] adds what
    /// the log gives back. Every price these methods add has therefore gone through `as_logged`
    /// first, so a ceiling decides the same live and after a resume.
    pub fn record_charge(&mut self, key: TaskKey, cost_usd: Option<f64>, reviews: &[ReviewRecord]) {
        self.record_price(key, Self::attempt_price(cost_usd, reviews));
    }

    /// What an attempt adds to the live totals: its worker's price plus the sum of its review
    /// passes, each at the price the log gives back ([`Self::record_charge`] says why). A price
    /// nobody reported adds nothing.
    #[must_use]
    pub fn attempt_price(cost_usd: Option<f64>, reviews: &[ReviewRecord]) -> AttemptPrice {
        AttemptPrice(attempt_usd(
            as_logged(cost_usd),
            prices(reviews).map(as_logged),
        ))
    }

    /// Adds an attempt's price to the run and to its task.
    pub fn record_price(&mut self, key: TaskKey, price: AttemptPrice) {
        self.add(Some(key), price.0);
    }

    /// Adds the passes of a verification to the live totals, one after the other, each as
    /// [`Self::record_review_cost`] does.
    pub fn record_reviews(&mut self, key: TaskKey, reviews: &[ReviewRecord]) {
        for cost_usd in prices(reviews) {
            self.record_review_cost(key, cost_usd);
        }
    }

    /// Adds one pass of a verification to the live totals, at the price the log gives back
    /// ([`Self::record_charge`] says why).
    pub fn record_review_cost(&mut self, key: TaskKey, cost_usd: Option<f64>) {
        self.add_pass(Some(key), as_logged(cost_usd));
    }

    /// Adds one pass of a verification, to the run alone where the log names no task for it.
    fn add_pass(&mut self, key: Option<TaskKey>, cost_usd: Option<f64>) {
        self.add(key, cost_usd.unwrap_or(0.0));
    }

    fn add(&mut self, key: Option<TaskKey>, usd: f64) {
        self.run += usd;
        if let Some(key) = key {
            *self.per_task.entry(key).or_insert(0.0) += usd;
        }
    }

    /// The totals of a log. Its events hold the prices the log has given back, so they are added
    /// as they are.
    #[must_use]
    pub fn replay(events: &[TopologyEvent]) -> Self {
        let mut spend = Self::new();
        let mut verifying: Option<(SequenceId, TaskKey)> = None;
        for event in events {
            match &event.body {
                TopologyEventBody::AttemptFinished { data } => {
                    spend.replay_attempt(data.key, data.record.cost_usd, &data.record.reviews);
                }
                TopologyEventBody::AttemptCharged { data } => {
                    spend.replay_attempt(data.key, data.cost_usd, &data.reviews);
                }
                TopologyEventBody::CandidatePrepared { data } => {
                    spend.replay_attempt(data.key, data.attempt.cost_usd, &data.attempt.reviews);
                }
                TopologyEventBody::MergeVerificationStarted { data } => {
                    verifying = Some((data.sequence, data.candidate.key));
                }
                TopologyEventBody::MergeVerificationUnavailable { data } => {
                    let key = verifying
                        .take()
                        .filter(|(sequence, _)| *sequence == data.sequence)
                        .map(|(_, key)| key);
                    spend.replay_passes(key, &data.reviews);
                }
                TopologyEventBody::MergeVerificationCharged { data } => {
                    let key = verifying
                        .as_ref()
                        .filter(|(sequence, _)| *sequence == data.sequence)
                        .map(|(_, key)| *key);
                    spend.replay_passes(key, &data.reviews);
                }
                TopologyEventBody::MergePrepared { data } => {
                    if let Some(verification) = &data.verification {
                        spend.replay_passes(Some(data.key), &verification.reviews);
                    }
                }
                TopologyEventBody::MergeRejected { data } => {
                    if let crate::topology::events::RejectionDisposition::CodeRejected {
                        verification,
                    } = &data.disposition
                    {
                        spend.replay_passes(Some(data.candidate.key), &verification.reviews);
                    }
                }
                _ => {}
            }
        }
        spend
    }

    fn replay_attempt(&mut self, key: TaskKey, cost_usd: Option<f64>, reviews: &[ReviewRecord]) {
        self.add(Some(key), attempt_usd(cost_usd, prices(reviews)));
    }

    fn replay_passes(&mut self, key: Option<TaskKey>, reviews: &[ReviewRecord]) {
        for cost_usd in prices(reviews) {
            self.add_pass(key, cost_usd);
        }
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

/// An attempt whole: its worker's price plus the sum of its passes.
fn attempt_usd(cost_usd: Option<f64>, passes: impl Iterator<Item = Option<f64>>) -> f64 {
    let passes: f64 = passes.flatten().sum();
    cost_usd.unwrap_or(0.0) + passes
}

/// The price of each pass, in order.
fn prices(reviews: &[ReviewRecord]) -> impl Iterator<Item = Option<f64>> {
    reviews.iter().map(|review| review.cost_usd)
}

/// This price as the log gives it back: written by `serde_json` and read again, which can move its
/// last bit. A value JSON has no number for is written as `null` and comes back as `None`. An
/// event with a price that did not read back would not be appended, so such a price is kept as it
/// is and still counts toward a ceiling.
fn as_logged(cost_usd: Option<f64>) -> Option<f64> {
    serde_json::to_string(&cost_usd)
        .and_then(|text| serde_json::from_str(&text))
        .unwrap_or(cost_usd)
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
