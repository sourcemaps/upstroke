//! Capacity evidence: what one event log says about pools, in a form that can
//! be folded across runs (DESIGN.md §13).
//!
//! An event log speaks about capacity in four ways: a `pool_exhausted`
//! signal, a settled attempt whose record says which pools served and which
//! refused, an attempt that ended without a record and drew on the pool it
//! started on, and a review pass that drew on a pool. Tracking capacity for
//! the machine means reading those off every run of every repository, in the
//! order they happened, and a log's events cannot be interleaved with another log's
//! while they are still two different event types. So each log is first
//! reduced to [`Evidence`], which names pools and nothing else, and [`fold`]
//! is the one place the rules are applied, whether the evidence came from one
//! log or from fifty: `observe`, `observe_topology` and `exhausted_pools_of`
//! are one call each into it.
//!
//! Everything here is a pure function over values someone else read.

#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use crate::engine::report::cut_off_pass;
use crate::events::{AttemptRecord, Event, EventBody, PoolExhausted, ReviewRecord};
use crate::topology::events::{
    AttemptCharged, AttemptNumber, RejectionDisposition, TopologyEvent, TopologyEventBody,
};

use super::{Observations, draws_of, limited_pool, served_pools};

/// One attempt or review pass attributed to a pool, with the dollars it
/// reported, if it reported any.
#[derive(Debug, Clone, PartialEq)]
pub struct Draw {
    pub pool: String,
    pub usd: Option<f64>,
    /// Whether `usd` is a lower bound: the pass may have cost more than it
    /// reported. Only the cut-off pass of an `attempt_charged` or of a
    /// `merge_verification_charged` is one, never a draw of a settled attempt
    /// or of a verification's terminal.
    pub lower_bound: bool,
}

/// What one event established.
#[derive(Debug, Clone, PartialEq)]
pub enum What {
    /// A `pool_exhausted`: the pool refused, and this is the reset it named.
    Signal {
        pool: String,
        reset_at: Option<String>,
    },
    /// Settled work. `served` are the pools `served_pools` counts as serving
    /// the record, the ones the live run retires when it settles the
    /// attempt: the worker's, unless the attempt was interrupted or its
    /// worker refused, and each available reviewer's. A failed attempt's
    /// pool is among them even where the provider never answered, as for a
    /// worker that could not reach it, which is why a failed record has no
    /// [`Evidence::served_at`]. `limited` is the pool the record proves
    /// refused, `draws` what it drew.
    Work {
        served: Vec<String>,
        limited: Option<String>,
        draws: Vec<Draw>,
    },
}

/// One piece of evidence and when its event was written.
#[derive(Debug, Clone)]
pub struct Evidence {
    /// Unix seconds of the event's own timestamp. `None` when the log's
    /// timestamp could not be read; such evidence keeps its place in its own
    /// log and is never dropped for being undated.
    pub at: Option<u64>,
    /// For the record of an attempt that passed, one with no failure, the
    /// Unix second its worker finished: the latest `attempt_started` of that
    /// attempt before the record, plus the record's duration in whole
    /// seconds, and never later than `at`. A schema-4 log names the attempt
    /// by its key, generation and number, a log of schemas 1–3 by its task
    /// and number. It dates the worker's pool and each reviewer's pool alike,
    /// since the worker's end is the earliest a review of it can have run.
    /// `None` for a record with a failure, whatever its kind, origin, usage
    /// or cost: a failed record does not date its usage, and a worker served
    /// at 11:04 that timed out at 11:34 would be dated after a refusal at
    /// 11:05. `None` too where the log holds no dated start for the attempt,
    /// and for evidence that is no attempt's record.
    pub served_at: Option<u64>,
    /// The run the evidence came from: its place among the runs [`merge`]
    /// was given, in key order. Evidence of one log is one run.
    run: usize,
    pub what: What,
}

/// Two pieces of evidence are equal when they say the same thing of the same
/// time. The run each came from is where [`merge`] found it, not what it
/// says.
impl PartialEq for Evidence {
    fn eq(&self, other: &Self) -> bool {
        self.at == other.at && self.served_at == other.served_at && self.what == other.what
    }
}

fn at(ts: &str) -> Option<u64> {
    super::usage::unix_from_rfc3339(ts)
}

/// When the worker of `record` finished, from its start, where the record
/// has no failure: see [`Evidence::served_at`].
fn served_at(started: Option<u64>, record: &AttemptRecord, settled: Option<u64>) -> Option<u64> {
    if record.failure.is_some() {
        return None;
    }
    let ended = started?.saturating_add(record.duration.as_secs());
    Some(settled.map_or(ended, |settled| ended.min(settled)))
}

fn signal(data: &PoolExhausted) -> What {
    What::Signal {
        pool: data.pool.clone(),
        reset_at: data.reset_at.clone(),
    }
}

fn work(record: &AttemptRecord) -> What {
    What::Work {
        served: served_pools(record).into_iter().cloned().collect(),
        limited: limited_pool(record).cloned(),
        draws: draws_of(record)
            .map(|(pool, usd)| Draw {
                pool: pool.clone(),
                usd,
                lower_bound: false,
            })
            .collect(),
    }
}

/// A promoted attempt's record: what it served and drew. It marks nothing
/// refused, because a candidate is prepared from an attempt that passed, and
/// `retire_served_pools` is all the live run applies to one.
fn promoted(record: &AttemptRecord) -> What {
    match work(record) {
        What::Work { served, draws, .. } => What::Work {
            served,
            limited: None,
            draws,
        },
        signal @ What::Signal { .. } => signal,
    }
}

/// One attempt that drew on `pool` and recorded no cost.
fn unpriced(pool: &str) -> What {
    What::Work {
        served: Vec::new(),
        limited: None,
        draws: vec![Draw {
            pool: pool.to_owned(),
            usd: None,
            lower_bound: false,
        }],
    }
}

/// What each of `reviews` that names a pool drew. `cut_off` is the one among
/// them whose price is a lower bound, if one is.
fn passes(reviews: &[ReviewRecord], cut_off: Option<&ReviewRecord>) -> Vec<Draw> {
    reviews
        .iter()
        .filter_map(|review| {
            Some(Draw {
                pool: review.pool.clone()?,
                usd: review.cost_usd,
                lower_bound: cut_off.is_some_and(|pass| std::ptr::eq(pass, review)),
            })
        })
        .collect()
}

/// What the review passes of a merge verification drew, with `cut_off` as
/// [`passes`] takes it.
fn reviews(reviews: &[ReviewRecord], cut_off: Option<&ReviewRecord>) -> What {
    What::Work {
        served: Vec::new(),
        limited: None,
        draws: passes(reviews, cut_off),
    }
}

/// What a charge says its attempt drew: its worker, priced or not, on `pool`,
/// the one the attempt started on, and each review pass on its own, the
/// cut-off one at a lower bound. The attempt ended without a record, so the
/// charge marks no pool served or refused.
fn charged(pool: Option<&String>, charge: &AttemptCharged) -> What {
    let mut draws = passes(&charge.reviews, cut_off_pass(&charge.reviews));
    if let Some(pool) = pool {
        draws.push(Draw {
            pool: pool.clone(),
            usd: charge.cost_usd,
            lower_bound: false,
        });
    }
    What::Work {
        served: Vec::new(),
        limited: None,
        draws,
    }
}

/// The evidence in a sequential (schema 1–3) log, in log order.
///
/// A settled attempt's record is dated as a schema-4 one is: `at` by the
/// event that carries it, an `attempt_finished` the run writes after the
/// attempt's gates and its judgement or an `attempt_interrupted` a resume
/// writes for an attempt the process ended on, and, where the record has no
/// failure, `served_at` by the attempt's own start and duration. The start is
/// the latest `attempt_started` of the same task and attempt number before
/// that event. The record an `attempt_interrupted` carries always fails, so
/// it has `at` alone.
#[must_use]
pub fn of_legacy(events: &[Event]) -> Vec<Evidence> {
    let mut out = Vec::new();
    let mut started_on = BTreeMap::new();
    for event in events {
        let when = at(&event.ts);
        let (what, served) = match &event.body {
            EventBody::AttemptStarted { task, attempt, .. } => {
                started_on.insert((task.as_str(), *attempt), when);
                continue;
            }
            EventBody::PoolExhausted { data, .. } => (signal(data), None),
            EventBody::AttemptFinished {
                task,
                attempt,
                data,
                ..
            }
            | EventBody::AttemptInterrupted {
                task,
                attempt,
                data,
                ..
            } => {
                let started = started_on
                    .get(&(task.as_str(), *attempt))
                    .copied()
                    .flatten();
                (work(data), served_at(started, data, when))
            }
            _ => continue,
        };
        out.push(Evidence {
            at: when,
            served_at: served,
            run: 0,
            what,
        });
    }
    out
}

/// The evidence in a schema-4 log, in the order the live run applied it.
///
/// **That order is not the log's.** The run writes `pool_exhausted` before its
/// attempt's `attempt_finished`, so that a stop between the two leaves the
/// signal durable; in memory it retires the pools that attempt served first
/// and records the signal after. Applied in log order, a reviewer refused on
/// the pool its worker had just served would lose its reset to that worker's
/// success. So a signal is held until the event after it: if that event is the
/// attempt's settlement, the settlement goes first.
///
/// Review passes of a merge verification draw on pools without settling an
/// attempt. They are evidence of spend and of nothing else, on the same four
/// merge events `engine::topology::select::Spend::replay` charges.
///
/// An interrupted attempt settles with no record. What it had reported when
/// it ended is in its `attempt_charged`, if the log has one: one draw at its
/// worker's price, unpriced where the worker reported none, on the pool its
/// `attempt_started` named, and one for each review pass. Its interruption
/// then adds nothing. Without a charge nothing says what the attempt cost,
/// and it still drew: its interruption is one unpriced draw on that same
/// pool. Where the start is missing or named no pool, neither event adds a
/// draw for the worker. A charge is evidence of spend and of nothing else: it says
/// nothing of whether its attempt succeeded, so it marks no pool served and
/// retires no refusal.
///
/// The price of the pass `cut_off_pass` finds in a charge, an attempt's or a
/// merge verification's, is a lower bound, as in a run's report: see
/// [`Draw::lower_bound`].
///
/// A settled or promoted attempt's record is dated by the event that carries
/// it, `at`, which the run writes after the attempt's gates and its
/// judgement, and, where the record has no failure, by the attempt's own
/// start and duration, `served_at`.
#[must_use]
pub fn of_topology(events: &[TopologyEvent]) -> Vec<Evidence> {
    let mut out = Vec::new();
    let mut held: Vec<Evidence> = Vec::new();
    let mut started_on = BTreeMap::new();
    let mut charges = BTreeSet::new();
    for event in events {
        let when = at(&event.ts);
        let dated = |what| Evidence {
            at: when,
            served_at: None,
            run: 0,
            what,
        };
        match &event.body {
            TopologyEventBody::PoolExhausted { data } => held.push(dated(signal(data))),
            TopologyEventBody::AttemptFinished { data } => {
                let started = started_on
                    .get(&(data.key, data.generation, data.attempt))
                    .and_then(|&(_, started)| started);
                out.push(Evidence {
                    served_at: served_at(started, &data.record, when),
                    ..dated(work(&data.record))
                });
                out.append(&mut held);
            }
            body => {
                out.append(&mut held);
                match body {
                    TopologyEventBody::AttemptStarted { data } => {
                        started_on.insert(
                            (data.key, data.generation, data.attempt),
                            (data.pool.as_ref(), when),
                        );
                    }
                    TopologyEventBody::AttemptCharged { data } => {
                        let attempt = (data.key, data.generation, data.attempt);
                        let pool = started_on.get(&attempt).and_then(|&(pool, _)| pool);
                        charges.insert(attempt);
                        out.push(dated(charged(pool, data)));
                    }
                    TopologyEventBody::AttemptInterrupted { data } => {
                        let attempt = (data.key, data.generation, data.attempt);
                        let pool = started_on
                            .get(&attempt)
                            .and_then(|&(pool, _)| pool)
                            .filter(|_| !charges.contains(&attempt));
                        if let Some(pool) = pool {
                            out.push(dated(unpriced(pool)));
                        }
                    }
                    TopologyEventBody::CandidatePrepared { data } => {
                        let attempt = AttemptNumber(data.attempt.attempt);
                        let started = started_on
                            .get(&(data.key, data.generation, attempt))
                            .and_then(|&(_, started)| started);
                        out.push(Evidence {
                            served_at: served_at(started, &data.attempt, when),
                            ..dated(promoted(&data.attempt))
                        });
                    }
                    TopologyEventBody::MergeVerificationUnavailable { data } => {
                        out.push(dated(reviews(&data.reviews, None)));
                    }
                    TopologyEventBody::MergeVerificationCharged { data } => {
                        out.push(dated(reviews(&data.reviews, cut_off_pass(&data.reviews))));
                    }
                    TopologyEventBody::MergePrepared { data } => {
                        if let Some(verification) = &data.verification {
                            out.push(dated(reviews(&verification.reviews, None)));
                        }
                    }
                    TopologyEventBody::MergeRejected { data } => {
                        if let RejectionDisposition::CodeRejected { verification } =
                            &data.disposition
                        {
                            out.push(dated(reviews(&verification.reviews, None)));
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    out.append(&mut held);
    out.retain(|evidence| match &evidence.what {
        What::Signal { .. } => true,
        What::Work {
            served,
            limited,
            draws,
        } => !(served.is_empty() && limited.is_none() && draws.is_empty()),
    });
    out
}

/// Every run's evidence as one sequence, oldest first, each item marked with
/// the run it came from, which is what [`fold`] retires a refusal by.
///
/// Each run is given with a key that names it: `gather` gives the run's id,
/// then its log's path.
///
/// Within a run the log's order is kept exactly: undated evidence takes the
/// time of the dated evidence before it, and a timestamp that runs backwards
/// is raised to the latest already seen, so a clock stepped back mid-run
/// cannot reorder a signal past the settlement that retires it. So the order
/// alone cannot say whether a success came after another run's refusal: a
/// settlement is placed by when it was written, and re-dating it to when its
/// worker finished would only see it raised back past the run's later
/// evidence. `fold` asks whose refusal it is and when the service was given
/// instead. Between runs the order is by time, and at an equal time by the
/// evidence and the keys, never by the order the runs are given in: evidence
/// that marks a pool refused waits while another run's evidence of that
/// second still to come marks the pool served, and otherwise the run whose
/// key sorts first goes first. A success's service is never dated after its
/// own settlement, and a success whose service is not dated retires no other
/// run's refusal at all, so it retires no refusal another run wrote in that
/// second or later, whichever goes first. The order also decides which reset
/// a pool refused by two runs shows.
#[must_use]
pub fn merge<K: Ord>(mut runs: Vec<(K, Vec<Evidence>)>) -> Vec<Evidence> {
    runs.sort_by(|(one, _), (other, _)| one.cmp(other));
    let mut seconds: BTreeMap<u64, Vec<VecDeque<Evidence>>> = BTreeMap::new();
    for (run, (_, evidence)) in runs.into_iter().enumerate() {
        let mut latest = 0_u64;
        let mut lane_at = None;
        for mut item in evidence {
            item.run = run;
            latest = latest.max(item.at.unwrap_or(latest));
            let lanes = seconds.entry(latest).or_default();
            match lanes.last_mut() {
                Some(lane) if lane_at == Some(latest) => lane.push_back(item),
                _ => {
                    lanes.push(VecDeque::from([item]));
                    lane_at = Some(latest);
                }
            }
        }
    }
    let mut merged = Vec::new();
    for lanes in seconds.into_values() {
        interleave(lanes, &mut merged);
    }
    merged
}

/// One second's evidence, a lane per run in key order, onto the end of
/// `merged`, each lane's own order kept.
fn interleave(mut lanes: Vec<VecDeque<Evidence>>, merged: &mut Vec<Evidence>) {
    while let Some(item) = next_lane(&lanes).and_then(|lane| lanes.get_mut(lane)?.pop_front()) {
        merged.push(item);
    }
}

/// The lane whose head goes next: the first whose head need not wait. A head
/// waits while it marks a pool refused that evidence still in another lane
/// marks served. Where every head waits, the first lane goes. That takes
/// runs whose refusals and successes of one second cross, one refusing `p`
/// before it serves `q` and another refusing `q` before it serves `p`: no
/// order puts both refusals after both successes and keeps both runs' own
/// order, and it is the runs' own order that is kept. Both refusals stand all
/// the same: [`fold`] lets a success retire another run's refusal only when
/// its service is dated strictly after that refusal, and a success written in
/// the refusal's second is not.
fn next_lane(lanes: &[VecDeque<Evidence>]) -> Option<usize> {
    let heads = || {
        lanes
            .iter()
            .enumerate()
            .filter_map(|(lane, items)| Some((lane, items.front()?)))
    };
    let waits = |lane: usize, head: &Evidence| {
        refused(head).is_some_and(|pool| {
            let others = lanes.iter().enumerate().filter(|&(other, _)| other != lane);
            others
                .flat_map(|(_, items)| items)
                .any(|item| serves(item, pool))
        })
    };
    heads()
        .find(|&(lane, head)| !waits(lane, head))
        .or_else(|| heads().next())
        .map(|(lane, _)| lane)
}

/// The pool `evidence` marks refused, if it marks one.
fn refused(evidence: &Evidence) -> Option<&str> {
    match &evidence.what {
        What::Signal { pool, .. } => Some(pool.as_str()),
        What::Work { limited, .. } => limited.as_deref(),
    }
}

/// Whether `evidence` marks `pool` served.
fn serves(evidence: &Evidence, pool: &str) -> bool {
    match &evidence.what {
        What::Signal { .. } => false,
        What::Work { served, .. } => served.iter().any(|name| name == pool),
    }
}

/// Apply evidence, in the order given, to nothing.
///
/// Refusals are held per pool and per run: a pool is exhausted while any
/// run's refusal of it stands, and it shows the reset of the refusal applied
/// last. A signal adds or replaces its run's refusal of its pool, with its own
/// reset: the latest wins. Work retires refusals of the pools it marks
/// served, then marks the pool it proves refused, adding or replacing its
/// run's refusal of it with the reset the pool already shows, if it shows
/// one. Work retires its own run's refusal of a pool it marks served always,
/// in that run's order, which is all one log has, whether its attempt passed
/// or failed. It retires another run's only when its `served_at` is known and
/// strictly later than that refusal's `at`, and only an attempt that passed
/// has one: a success settled after another run's refusal, from service
/// given before it, proves nothing about it, and nor does a failed attempt,
/// whose record does not date its usage. An undated refusal yields to its
/// own run alone, and so does every refusal to work with no `served_at`,
/// whatever its log's schema. Inside one run a late settlement still retires
/// that run's own newer refusal, and a failed attempt whose provider never
/// answered still retires that run's refusal of the pool it ran on.
///
/// A draw is counted when its evidence is dated at or after `spend_since`, and
/// when it is undated: an estimate is a ceiling, and leaving out a draw whose
/// date is unknown would raise it. A draw whose price is a lower bound is one
/// draw, adds its price, and adds one to its pool's `unpriced` as well, as in
/// the pool's row of a run's report.
#[must_use]
pub fn fold(evidence: &[Evidence], spend_since: u64) -> Observations {
    let mut obs = Observations::default();
    let mut refusals: BTreeMap<String, Vec<Refusal>> = BTreeMap::new();
    for (applied, item) in evidence.iter().enumerate() {
        match &item.what {
            What::Signal { pool, reset_at } => {
                refuse(&mut refusals, pool, item, reset_at.clone(), applied);
            }
            What::Work {
                served,
                limited,
                draws,
            } => {
                if item.at.is_none_or(|at| at >= spend_since) {
                    for draw in draws {
                        let spend = obs.self_spend.entry(draw.pool.clone()).or_default();
                        spend.add(draw.usd);
                        if draw.lower_bound {
                            spend.unpriced = spend.unpriced.saturating_add(1);
                        }
                    }
                }
                for pool in served {
                    if let Some(standing) = refusals.get_mut(pool) {
                        standing.retain(|refusal| !retires(item, refusal));
                    }
                }
                if let Some(pool) = limited {
                    let known = refusals
                        .get(pool)
                        .and_then(|standing| shown(standing))
                        .cloned()
                        .flatten();
                    refuse(&mut refusals, pool, item, known, applied);
                }
            }
        }
    }
    obs.exhausted = refusals
        .into_iter()
        .filter_map(|(pool, standing)| Some((pool, shown(&standing)?.clone())))
        .collect();
    obs
}

/// One run's refusal of a pool, while it stands.
struct Refusal {
    run: usize,
    at: Option<u64>,
    reset_at: Option<String>,
    applied: usize,
}

/// The reset a pool shows: that of its standing refusal applied last.
fn shown(standing: &[Refusal]) -> Option<&Option<String>> {
    standing
        .iter()
        .max_by_key(|refusal| refusal.applied)
        .map(|refusal| &refusal.reset_at)
}

fn refuse(
    refusals: &mut BTreeMap<String, Vec<Refusal>>,
    pool: &str,
    item: &Evidence,
    reset_at: Option<String>,
    applied: usize,
) {
    let standing = refusals.entry(pool.to_owned()).or_default();
    standing.retain(|refusal| refusal.run != item.run);
    standing.push(Refusal {
        run: item.run,
        at: item.at,
        reset_at,
        applied,
    });
}

/// Whether `service`, which marks the refusal's pool served, retires it:
/// always where the refusal is its own run's, and otherwise only where its
/// attempt passed and its worker finished after the refusal, which is what a
/// known `served_at` later than the refusal's `at` says.
fn retires(service: &Evidence, refusal: &Refusal) -> bool {
    refusal.run == service.run
        || matches!(
            (service.served_at, refusal.at),
            (Some(served), Some(refused)) if served > refused
        )
}

/// The exhausted pools alone, for a caller that wants no spend.
#[must_use]
pub fn exhausted(evidence: &[Evidence]) -> BTreeMap<String, Option<String>> {
    fold(evidence, 0).exhausted
}

#[cfg(test)]
mod tests;
