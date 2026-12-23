//! Pure, deterministic decision ledger and standings router for the capacity handler
//! (design §13 and §27). It performs no I/O, reads no clock or environment, and
//! uses no interior mutability.
//!
//! Feed one protocol line at a time in single-line serialized order into
//! [`Ledger::decide_with_standings`], then pass the returned [`Record`] to [`Ledger::apply`].
//! On `Err(Unfollowed)`, send nothing and decide again against the current ledger.
//! On `Ok(())`, durably persist the record (required for every state-changing grant
//! or `closed` record; waits, denials, refusals, and exact repeats do not mutate
//! the ledger and may be omitted) strictly **before** sending `record.line()`
//! followed by a single LF (`\n`). If the durable write fails, send nothing and
//! rebuild the ledger from the persisted history with [`Ledger::replay`], because
//! `apply` has already mutated it. With no intervening application on the same
//! ledger, a fresh decision returns `Ok(())` from `apply` unless it issues a new
//! grant when `grants_given == u64::MAX`. Applying a record reads no pool listing
//! and requires no monotonic timestamps. [`Ledger::replay`] starts from an empty
//! ledger and requires every grant id from `g-0001` in order, with no checkpoint to
//! start from; while waits, denials, refusals, and exact repeats may be omitted,
//! the caller must keep the history of grants and their closes whole for replay
//! rather than trimming dropped grants.
//!
//! Requests carry an ordered list of `(agent, model)` candidates, and every
//! [`Grant`] records the chosen `grant.agent` as the authoritative agent. Ordinary
//! placement ranks eligible pools by fit, exact reset time, capability breadth,
//! cache warmth, and finally candidate and pool order. It grants unbound on the
//! first candidate only when no candidate has a listed pool. Closes may carry token usage
//! (`Close::tokens`) and a newly reported session (`Close::session`, disallowed on
//! `not-started`). Session placement searches open and non-`not-started` closed
//! grants globally across all agents by session SHA-256 (matching both request and
//! close sessions) and fails closed with `session-agent-mismatch` if any matching
//! grant belongs to another agent, before consulting unbound or bound bindings.
//! Active pool holds from `limited` closes are tracked in `active_holds` (keyed by
//! `grant.agent` and pool SHA-256), pruned at `closed.at` on open-to-closed
//! transitions, and retained across [`MAX_CLOSED_GRANTS`] eviction until expiry.
//!
//! The ledger and its records own their values independently (CODING_STANDARDS.md §6).
//! Applying a record clones the `Request`, `Grant`, `Close`, and `Closed` values
//! the ledger keeps. On every bound `limited` close that computes a hold,
//! `apply_closed` clones `grant.agent` to update `active_holds`.
//! Closing moves the existing request and grant from `open` to
//! `closed`. Deciding clones repeat grants and close answers, bindings borrowed
//! from `Listed`, and tokens shared by a request or close and its answer.
//! Internally, `session_place` clones the matched grant's `agent` and
//! `Option<Binding>` into a `SessionPlace` for `decide_session` and `apply_grant`.
//! [`Record::line`] clones nothing.

#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use thiserror::Error;

use super::PoolKind;
use super::calibrate::{
    self, BP_SCALE, BucketPeriod, BucketScope, BurnEvidence, ClosedGrantView, DEFAULT_NEED_MICROS,
    LedgerView, OpenGrantView, PoolStandingSpec, SETTLE_LAG_SECS,
};
use super::protocol::{
    Answer, Binding, Close, CloseAnswer, CloseDeny, Closed, Deny, Grant, Name, Outcome, Profile,
    Refusal, Request, Time, Token, UsdMicros, Wait, parse_close, parse_request,
};

/// Fallback hold of 600 seconds (10 minutes) for a bound pool after a `limited`
/// close when `resets_at` is absent or `resets_at <= closed.at`.
pub const UNKNOWN_RESET_HOLD_SECONDS: u64 = 600;
/// Caps concurrent open grants at 4,096. Once full, new work receives
/// `grants-full` after the open-work repeat check.
pub const MAX_OPEN_GRANTS: usize = 4_096;
/// Retains at most 4,096 closed grants in close order. The oldest is evicted first.
/// An evicted grant answers `unknown-grant` on close and no longer places
/// sessions, while any unexpired hold it set remains in `active_holds` until expiry.
pub const MAX_CLOSED_GRANTS: usize = 4_096;

/// One pool currently listed for an agent, supplied to [`Ledger::decide`] in pools-file order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listed {
    /// Agent for which this pool is listed.
    pub agent: Token,
    /// Listed pool and its optional profile.
    pub binding: Binding,
}

/// Account identity shared by aliases of the same pool account.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct AccountSlotKey {
    /// Agent adapter that owns the account.
    pub agent: Token,
    /// Digest of the account key, absent for the agent's default account.
    pub account_key_sha256: Option<String>,
}

/// Policy governing use of a listed pool for new work.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PoolRoutePolicy {
    /// Subscription quota.
    Subscription,
    /// Metered pool with a configured allowance.
    Budgeted,
    /// Metered pool without a fixed allowance.
    Payg {
        /// Explicit permission to route new work to this pool.
        paid_authorized: bool,
    },
    /// Pool without a usage meter.
    Unmetered,
    /// Pool metered by requests rather than burn.
    RequestPool,
}

/// Current meter reading and routing capacity for one quota bucket.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BucketStanding {
    /// Reset cadence.
    pub period: BucketPeriod,
    /// Models or usage covered by the bucket.
    pub scope: BucketScope,
    /// Used share in basis points.
    pub used_bp: u32,
    /// Exact spend when a monthly bucket uses its full configured allowance for routing.
    pub monthly_spent_micros: Option<u64>,
    /// Next reset when known.
    pub resets_at: Option<Time>,
    /// Conservative bucket size in API-equivalent micro-dollars.
    pub route_capacity_micros: u64,
}

/// Meter readings available to route work on one pool.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StandingReading {
    /// At least one fresh bucket.
    Fresh {
        /// Earliest provider timestamp among the buckets when every included reading is dated.
        as_of: Option<Time>,
        /// Earliest actual receipt time among the fresh buckets.
        received_at: Time,
        /// Fresh bucket readings.
        buckets: Vec<BucketStanding>,
    },
    /// The pool has no fresh meter reading.
    Unavailable,
}

/// Routing state for the listed pool at the same position in the pool slice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PoolStanding {
    /// Account shared by this pool and its aliases.
    pub slot: AccountSlotKey,
    /// Policy used for new placements.
    pub policy: PoolRoutePolicy,
    /// Basis points withheld from new placements.
    pub reserve_bp: u32,
    /// Current pool observation.
    pub reading: StandingReading,
}

impl PoolStanding {
    /// Projects a calibrated standing. Returns `None` if its agent token or any
    /// receipt, dated observation, or reset cannot be represented in the protocol.
    /// A metered pool without an allowance requires separate spending authorization.
    pub fn from_calibrated(spec: &PoolStandingSpec) -> Option<Self> {
        let slot = AccountSlotKey {
            agent: Token::new(&spec.slot.agent)?,
            // The standing owns its account identity independently of the poll output.
            account_key_sha256: spec.slot.account_key_sha256.clone(),
        };
        let policy = match spec.pool.kind {
            PoolKind::SubscriptionWindow => PoolRoutePolicy::Subscription,
            PoolKind::Credits | PoolKind::ApiKey
                if spec.pool.monthly_allowance_micros.is_some() =>
            {
                PoolRoutePolicy::Budgeted
            }
            PoolKind::Credits | PoolKind::ApiKey => PoolRoutePolicy::Payg {
                paid_authorized: false,
            },
            PoolKind::Unmetered => PoolRoutePolicy::Unmetered,
            PoolKind::RequestPool => PoolRoutePolicy::RequestPool,
        };
        let mut received_at = None;
        let mut as_of = None;
        let mut all_dated = true;
        let mut buckets = Vec::new();
        for bucket in &spec.buckets {
            let Some(reading) = bucket.reading else {
                continue;
            };
            received_at = Some(earlier_time(
                received_at,
                Time::from_unix(reading.received_at)?,
            ));
            if reading.as_of_present {
                as_of = Some(earlier_time(as_of, Time::from_unix(reading.obs_time)?));
            } else {
                all_dated = false;
            }
            let resets_at = match reading.resets_at {
                Some(reset) => Some(Time::from_unix(reset)?),
                None => None,
            };
            let route_capacity_micros = bucket.estimate.route_capacity_micros;
            let monthly_spent_micros = spec.pool.monthly_spent_micros.filter(|_| {
                policy == PoolRoutePolicy::Budgeted
                    && (bucket.period, bucket.scope) == MONTHLY_BUDGET_BUCKET
                    && spec.pool.monthly_allowance_micros == Some(route_capacity_micros)
            });
            buckets.push(BucketStanding {
                period: bucket.period,
                scope: bucket.scope,
                used_bp: reading.used_bp,
                monthly_spent_micros,
                resets_at,
                route_capacity_micros,
            });
        }
        let reading = match received_at {
            Some(received_at) => StandingReading::Fresh {
                as_of: as_of.filter(|_| all_dated),
                received_at,
                buckets,
            },
            None => StandingReading::Unavailable,
        };
        Some(Self {
            slot,
            policy,
            reserve_bp: spec.pool.reserve_bp,
            reading,
        })
    }
}

/// Outcome of one [`Ledger::decide`] call and the unit of history persisted
/// for [`Ledger::apply`] and [`Ledger::replay`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Record {
    /// Capacity request and its grant, wait, or denial.
    Asked { request: Request, answer: Answer },
    /// Close request and its acknowledgement or denial.
    Closed { close: Close, answer: CloseAnswer },
    /// Reason a protocol line was refused and the time of that decision.
    Refused { refusal: Refusal, at: Time },
}

impl Record {
    /// Renders the single-line JSON answer without a trailing LF or any clones.
    /// For [`Record::Refused`], synthesizes a `Deny` with `work: None`.
    pub fn line(&self) -> String {
        match self {
            Self::Asked { answer, .. } => answer.render(),
            Self::Closed { answer, .. } => answer.render(),
            Self::Refused { refusal, at } => {
                let deny = Deny {
                    work: None,
                    reason: refusal.reason(),
                    at: *at,
                    as_of: None,
                };
                Answer::Deny(deny).render()
            }
        }
    }
}

/// Zero-payload `Copy` error from [`Ledger::apply`] or [`Ledger::replay`] when
/// a record cannot follow the current ledger state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("the record cannot follow this ledger's state")]
pub struct Unfollowed;

/// Pure in-memory ledger for capacity grants, pool holds, and session placement.
/// Tracks `grants_given`, bounded open and closed grants, and active holds
/// surviving closed-grant eviction. It has no interior mutability, so
/// [`Ledger::decide`] leaves it unchanged.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Ledger {
    grants_given: u64,
    open: Vec<OpenGrant>,
    closed: VecDeque<ClosedGrant>,
    active_holds: BTreeMap<Token, BTreeMap<String, Time>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct OpenGrant {
    seq: u64,
    request: Request,
    grant: Grant,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ClosedGrant {
    seq: u64,
    request: Request,
    grant: Grant,
    close: Close,
    closed: Closed,
}

struct SessionPlace {
    agent: Token,
    binding: Option<Binding>,
}

enum SessionLookup {
    None,
    Placed(SessionPlace),
    AgentMismatch,
}

impl Ledger {
    /// Creates an empty ledger, equivalent to `Default::default()`, with zero
    /// grants given and no open or closed grants.
    pub fn new() -> Self {
        Self::default()
    }

    /// Applies a grant or `closed` answer the current ledger could have written.
    /// Exact repeats, waits, denials, and [`Record::Refused`] return `Ok(())`
    /// without mutation. Closing prunes expired active holds at `closed.at`,
    /// records any new or longer hold in `active_holds`, and evicts the oldest
    /// closed grant if the count exceeds [`MAX_CLOSED_GRANTS`].
    ///
    /// # Errors
    ///
    /// Returns `Err(Unfollowed)` and leaves the ledger unchanged in these cases.
    ///
    /// - A grant repeats open work with a different `Request` or `Grant`.
    /// - A new grant arrives when `grants_given == u64::MAX` or `open.len() >= MAX_OPEN_GRANTS`.
    /// - A new grant has `grant.work != *request.work()`, a `grant.grant` other than
    ///   `g-{next:04}` for `next = grants_given + 1`, a `grant.agent` not
    ///   present in `request.candidates()`, or an unbound grant
    ///   whose `grant.agent` is not `request.candidates().first().agent`.
    /// - A new grant binds a pool held in `active_holds` at `grant.at`, fails
    ///   session agent matching, or disagrees with the existing session placement.
    /// - A `closed` answer has `closed.grant != *close.grant()`, names an unknown
    ///   or dropped grant, or repeats a retained close with a different `Close`
    ///   or `Closed` value.
    pub fn apply(&mut self, record: &Record) -> Result<(), Unfollowed> {
        match record {
            Record::Asked { request, answer } => match answer {
                Answer::Grant(grant) => self.apply_grant(request, grant),
                Answer::Wait(_) | Answer::Deny(_) => Ok(()),
            },
            Record::Closed { close, answer } => match answer {
                CloseAnswer::Closed(closed) => self.apply_closed(close, closed),
                CloseAnswer::Deny(_) => Ok(()),
            },
            Record::Refused { .. } => Ok(()),
        }
    }

    /// Rebuilds the ledger by applying `records` in order from [`Ledger::new`].
    ///
    /// # Errors
    ///
    /// Returns `Err(Unfollowed)` on the first record rejected by [`Ledger::apply`].
    pub fn replay(records: &[Record]) -> Result<Self, Unfollowed> {
        let mut ledger = Self::new();
        for record in records {
            ledger.apply(record)?;
        }
        Ok(ledger)
    }

    /// Returns an owned calibration snapshot of the open and retained closed grants,
    /// with model and burn evidence derived from each grant's chosen candidate.
    pub fn calibration_view(&self) -> LedgerView {
        let open = self
            .open
            .iter()
            .filter_map(|entry| {
                let model = granted_model(&entry.request, &entry.grant)?;
                Some(OpenGrantView {
                    seq: entry.seq,
                    agent: entry.grant.agent.as_str().to_owned(),
                    pool_sha256: binding_digest(&entry.grant),
                    model: model.clone(),
                    grant_at: entry.grant.at.unix_seconds(),
                    expected_micros: entry.request.expected().map(UsdMicros::get),
                })
            })
            .collect();
        let mut last_closed_seq = 0;
        let closed = self
            .closed
            .iter()
            .filter_map(|entry| {
                last_closed_seq = last_closed_seq.max(entry.seq);
                let model = granted_model(&entry.request, &entry.grant)?;
                let agent = entry.grant.agent.as_str();
                Some(ClosedGrantView {
                    seq: entry.seq,
                    agent: agent.to_owned(),
                    pool_sha256: binding_digest(&entry.grant),
                    model: model.clone(),
                    grant_at: entry.grant.at.unix_seconds(),
                    closed_at: entry.closed.at.unix_seconds(),
                    expected_micros: entry.request.expected().map(UsdMicros::get),
                    evidence: calibrate::burn_evidence(agent, model, &entry.close),
                    outcome: entry.close.outcome(),
                })
            })
            .collect();
        LedgerView {
            grants_given: self.grants_given,
            last_closed_seq,
            open,
            closed,
        }
    }

    /// Decides one protocol line with no meter readings, using the supplied time and pools.
    pub fn decide(&self, line: &[u8], now: Time, pools: &[Listed]) -> Record {
        self.decide_with_standings(line, now, pools, &[])
    }

    /// Decides one protocol line without mutating the ledger. Standings correspond
    /// to `pools` by index. Omitting a standing gives the pool its own slot and
    /// no policy or reading. A supplier must preserve every budget's position,
    /// slot and `Budgeted` policy and supply `Unavailable` if it cannot establish
    /// current spend (§13 and §27). Open-work and session placement take
    /// precedence over ranking.
    pub fn decide_with_standings(
        &self,
        line: &[u8],
        now: Time,
        pools: &[Listed],
        standings: &[PoolStanding],
    ) -> Record {
        let request = match parse_request(line) {
            Ok(request) => request,
            Err(Refusal::UnknownType) => return self.decide_close(line, now),
            Err(refusal) => return Record::Refused { refusal, at: now },
        };
        let work = request.work();
        if let Some(open) = self.open.iter().find(|open| open.grant.work == *work) {
            if open.request == request {
                let answer = Answer::Grant(open.grant.clone());
                return Record::Asked { request, answer };
            }
            let answer = Answer::Deny(Deny {
                work: Some(work.clone()),
                reason: reason_token("work-open"),
                at: now,
                as_of: None,
            });
            return Record::Asked { request, answer };
        }
        if self.open.len() >= MAX_OPEN_GRANTS {
            let answer = Answer::Deny(Deny {
                work: Some(work.clone()),
                reason: reason_token("grants-full"),
                at: now,
                as_of: None,
            });
            return Record::Asked { request, answer };
        }
        let place = match self.session_place(&request) {
            SessionLookup::AgentMismatch => {
                let answer = Answer::Deny(Deny {
                    work: Some(work.clone()),
                    reason: reason_token("session-agent-mismatch"),
                    at: now,
                    as_of: None,
                });
                return Record::Asked { request, answer };
            }
            SessionLookup::Placed(place) => Some(place),
            SessionLookup::None => None,
        };
        let pools = RoutePools::new(pools, standings);
        let mut slot_holds = BTreeMap::<&AccountSlotKey, Time>::new();
        for (_, pool) in pools.iter() {
            if let Some(end) = self.held_digest_until(&pool.listed.agent, pool.digest, now) {
                let latest = slot_holds.entry(pool.slot).or_insert(end);
                if end.unix_seconds() > latest.unix_seconds() {
                    *latest = end;
                }
            }
        }
        let answer = match place {
            Some(place) => self.decide_session(&request, place, now, &pools, &slot_holds),
            None => self.decide_route(&request, now, &pools, &slot_holds),
        };
        Record::Asked { request, answer }
    }

    fn decide_route(
        &self,
        request: &Request,
        now: Time,
        pools: &RoutePools<'_>,
        slot_holds: &BTreeMap<&AccountSlotKey, Time>,
    ) -> Answer {
        let (activity, need) = self.routing_activity(request, now, pools);
        let mut best: Option<(RouteRank, &Listed)> = None;
        let mut any_listed = false;
        let mut all_dated = true;
        let mut as_of = None;
        let mut earliest_wait = None;
        for (cand_idx, candidate) in request.candidates().iter().enumerate() {
            let agent = &candidate.agent;
            let capability_breadth =
                calibrate::capability_breadth(agent.as_str(), &candidate.model);
            let model_digest = candidate.model.sha256();
            for (pool_idx, pool) in pools.iter().filter(|(_, pool)| pool.listed.agent == *agent) {
                any_listed = true;
                if pool.standing.is_some_and(|standing| {
                    matches!(
                        standing.policy,
                        PoolRoutePolicy::Payg {
                            paid_authorized: false
                        }
                    )
                }) {
                    continue;
                }
                let hold = slot_holds.get(pool.slot).copied();
                let fit = if pool.budget_spend_unknown() {
                    // Only the slot hold can supply a retry for an unmeasured budget.
                    all_dated = false;
                    RouteFit::Blocked(hold)
                } else {
                    match pool.as_of() {
                        Some(date) => as_of = Some(earlier_time(as_of, date)),
                        None => all_dated = false,
                    }
                    let applicable = pool.applicable_buckets(&candidate.model);
                    route_fit(&pool, &applicable, &activity, need, now, hold)
                };
                let (rank, reset) = match fit {
                    RouteFit::Eligible { rank, reset } => (rank, reset),
                    RouteFit::Blocked(Some(until)) => {
                        earliest_wait = Some(earlier_time(earliest_wait, until));
                        continue;
                    }
                    RouteFit::Blocked(None) => continue,
                };
                let cold = !activity.is_warm(pool.slot, agent, &model_digest);
                let rank = (rank, reset, capability_breadth, cold, cand_idx, pool_idx);
                if best.is_none_or(|(current, _)| rank < current) {
                    best = Some((rank, pool.listed));
                }
            }
        }
        let as_of = as_of.filter(|_| all_dated);
        if let Some((_, entry)) = best {
            let binding = Some(entry.binding.clone());
            self.next_grant(request.work(), &entry.agent, binding, now, as_of)
        } else if !any_listed {
            self.next_grant(
                request.work(),
                &request.candidates().first().agent,
                None,
                now,
                None,
            )
        } else if let Some(until) = earliest_wait {
            wait_request(request, "pools-busy", until, now, as_of)
        } else {
            deny_request(request, "pools-exhausted", now, as_of)
        }
    }

    fn decide_session(
        &self,
        request: &Request,
        place: SessionPlace,
        now: Time,
        pools: &RoutePools<'_>,
        slot_holds: &BTreeMap<&AccountSlotKey, Time>,
    ) -> Answer {
        let candidate = request.candidates().first();
        let req_agent = &candidate.agent;
        if place.agent != *req_agent {
            return deny_request(request, "session-agent-mismatch", now, None);
        }
        let Some(placed) = place.binding else {
            return self.next_grant(request.work(), req_agent, None, now, None);
        };
        let digest = placed.pool.sha256();
        let first = pools
            .iter()
            .map(|(_, entry)| entry)
            .find(|entry| entry.listed.agent == *req_agent && entry.digest == digest);
        // The first entry with this agent and pool decides even if its profile differs.
        let found = first.filter(|entry| entry.listed.binding.profile == placed.profile);
        let Some(pool) = found else {
            return deny_request(request, "session-pool-gone", now, None);
        };
        if let Some(&until) = slot_holds.get(pool.slot) {
            return wait_request(request, "session-pool-busy", until, now, None);
        }
        if pool.budget_spend_unknown() {
            return deny_request(request, "session-pool-exhausted", now, None);
        }
        let as_of = pool.as_of();
        if let Some(StandingReading::Fresh {
            received_at,
            buckets,
            ..
        }) = pool.reading()
        {
            let applicable = pool.applicable_buckets(&candidate.model);
            let budget_activity = applicable
                .contains(&MONTHLY_BUDGET_BUCKET)
                .then(|| self.routing_activity(request, now, pools).0);
            let cutoff = settlement_cutoff(as_of, *received_at);
            let mut blockers = Blockers::Clear;
            for bucket in buckets
                .iter()
                .filter(|bucket| applicable.contains(&bucket.key()))
            {
                // A bound session's monthly budget uses the full unspent allowance.
                let exhausted = if let Some(activity) = &budget_activity {
                    activity.effective_open(
                        pool.slot,
                        bucket.key(),
                        bucket.remaining_micros(0),
                        cutoff,
                    ) == 0
                } else {
                    bucket.used_bp >= BP_SCALE
                };
                if exhausted {
                    blockers.add_reset(bucket.resets_at, now);
                }
            }
            match blockers {
                Blockers::Clear => {}
                Blockers::Until(until) => {
                    return wait_request(request, "session-pool-busy", until, now, as_of);
                }
                Blockers::Indefinite => {
                    return deny_request(request, "session-pool-exhausted", now, as_of);
                }
            }
        }
        let binding = Some(pool.listed.binding.clone());
        self.next_grant(request.work(), req_agent, binding, now, as_of)
    }

    fn next_grant(
        &self,
        work: &Token,
        agent: &Token,
        binding: Option<Binding>,
        at: Time,
        as_of: Option<Time>,
    ) -> Answer {
        let next = self.grants_given.saturating_add(1);
        Answer::Grant(Grant {
            work: work.clone(),
            grant: grant_id(next),
            agent: agent.clone(),
            binding,
            at,
            as_of,
        })
    }

    fn decide_close(&self, line: &[u8], now: Time) -> Record {
        let close = match parse_close(line) {
            Ok(close) => close,
            Err(refusal) => return Record::Refused { refusal, at: now },
        };
        let id = close.grant();
        if self.open.iter().any(|open| open.grant.grant == *id) {
            let answer = CloseAnswer::Closed(Closed {
                grant: id.clone(),
                at: now,
            });
            return Record::Closed { close, answer };
        }
        let kept = self.closed.iter().find(|kept| kept.grant.grant == *id);
        let reason = match kept {
            Some(kept) if kept.close == close => {
                let answer = CloseAnswer::Closed(kept.closed.clone());
                return Record::Closed { close, answer };
            }
            Some(_) => "closed-otherwise",
            None => "unknown-grant",
        };
        let answer = CloseAnswer::Deny(CloseDeny {
            reason: reason_token(reason),
            at: now,
            as_of: None,
        });
        Record::Closed { close, answer }
    }

    fn apply_closed(&mut self, close: &Close, closed: &Closed) -> Result<(), Unfollowed> {
        let id = close.grant();
        if closed.grant != *id {
            return Err(Unfollowed);
        }
        let place = self.open.iter().position(|open| open.grant.grant == *id);
        if let Some(idx) = place {
            let open = self.open.remove(idx);
            let closed_grant = ClosedGrant {
                seq: open.seq,
                request: open.request,
                grant: open.grant,
                close: close.clone(),
                closed: closed.clone(),
            };
            let closed_at = closed_grant.closed.at.unix_seconds();
            self.active_holds.retain(|_, pools| {
                pools.retain(|_, end| end.unix_seconds() > closed_at);
                !pools.is_empty()
            });
            if let (Some(end), Some(binding)) =
                (close_hold_end(&closed_grant), &closed_grant.grant.binding)
            {
                let pool_holds = self
                    .active_holds
                    .entry(closed_grant.grant.agent.clone())
                    .or_default();
                let key = binding.pool.sha256();
                match pool_holds.get_mut(&key) {
                    Some(existing) if end.unix_seconds() > existing.unix_seconds() => {
                        *existing = end;
                    }
                    Some(_) => {}
                    None => {
                        pool_holds.insert(key, end);
                    }
                }
            }
            self.closed.push_back(closed_grant);
            while self.closed.len() > MAX_CLOSED_GRANTS {
                self.closed.pop_front();
            }
            return Ok(());
        }
        match self.closed.iter().find(|kept| kept.grant.grant == *id) {
            Some(kept) if kept.close == *close && kept.closed == *closed => Ok(()),
            Some(_) | None => Err(Unfollowed),
        }
    }

    fn apply_grant(&mut self, request: &Request, grant: &Grant) -> Result<(), Unfollowed> {
        let work = request.work();
        if let Some(open) = self.open.iter().find(|open| open.grant.work == *work) {
            return if open.request == *request && open.grant == *grant {
                Ok(())
            } else {
                Err(Unfollowed)
            };
        }
        let next = self.grants_given.checked_add(1).ok_or(Unfollowed)?;
        let follows = self.open.len() < MAX_OPEN_GRANTS
            && grant.work == *work
            && grant.grant.as_str() == format!("g-{next:04}")
            && request.candidates().contains_agent(&grant.agent)
            && (grant.binding.is_some() || grant.agent == request.candidates().first().agent);
        if !follows {
            return Err(Unfollowed);
        }
        if let Some(binding) = &grant.binding {
            let held = self.held_until(&grant.agent, &binding.pool, grant.at);
            if held.is_some() {
                return Err(Unfollowed);
            }
        }
        match self.session_place(request) {
            SessionLookup::None => {}
            SessionLookup::AgentMismatch => return Err(Unfollowed),
            SessionLookup::Placed(place) => {
                if place.agent != grant.agent || !same_place(&grant.binding, &place.binding) {
                    return Err(Unfollowed);
                }
            }
        }
        self.grants_given = next;
        self.open.push(OpenGrant {
            seq: next,
            request: request.clone(),
            grant: grant.clone(),
        });
        Ok(())
    }

    fn held_until(&self, agent: &Token, pool: &Name, at: Time) -> Option<Time> {
        self.held_digest_until(agent, &pool.sha256(), at)
    }

    fn held_digest_until(&self, agent: &Token, digest: &str, at: Time) -> Option<Time> {
        let end = *self.active_holds.get(agent)?.get(digest)?;
        (end.unix_seconds() > at.unix_seconds()).then_some(end)
    }

    fn session_place(&self, request: &Request) -> SessionLookup {
        let Some(session) = request.session() else {
            return SessionLookup::None;
        };
        let req_agent = &request.candidates().first().agent;
        let session_digest = session.sha256();
        let matches_session =
            |name: Option<&Name>| name.is_some_and(|named| named.sha256() == session_digest);
        let open = self
            .open
            .iter()
            .map(|entry| (entry.seq, &entry.request, &entry.grant, None));
        let closed = self
            .closed
            .iter()
            .filter(|entry| entry.close.outcome() != Outcome::NotStarted)
            .map(|entry| {
                (
                    entry.seq,
                    &entry.request,
                    &entry.grant,
                    entry.close.session(),
                )
            });
        let mut latest_by_session: Option<(u64, &Grant)> = None;
        let mut latest_by_work: Option<(u64, &Grant)> = None;
        for (seq, asked, grant, closed_session) in open.chain(closed) {
            if matches_session(asked.session()) || matches_session(closed_session) {
                if grant.agent != *req_agent {
                    return SessionLookup::AgentMismatch;
                }
                if latest_by_session.is_none_or(|(best, _)| seq > best) {
                    latest_by_session = Some((seq, grant));
                }
            } else if latest_by_session.is_none()
                && grant.agent == *req_agent
                && asked.work() == request.work()
                && latest_by_work.is_none_or(|(best, _)| seq > best)
            {
                latest_by_work = Some((seq, grant));
            }
        }
        match latest_by_session.or(latest_by_work) {
            Some((_, grant)) => SessionLookup::Placed(SessionPlace {
                agent: grant.agent.clone(),
                binding: grant.binding.clone(),
            }),
            None => SessionLookup::None,
        }
    }

    fn routing_activity<'a>(
        &'a self,
        request: &Request,
        now: Time,
        pools: &'a RoutePools<'_>,
    ) -> (RoutingActivity<'a>, u64) {
        // Resolve the grant's binding before using the shared slot and bucket policy.
        let mut pool_by_binding = BTreeMap::new();
        for (_, pool) in pools.iter() {
            let profile = pool.listed.binding.profile.as_ref().map(Profile::as_str);
            pool_by_binding
                .entry((&pool.listed.agent, pool.digest, profile))
                .or_insert(pool);
        }
        let pool_for = |grant: &Grant| {
            let binding = grant.binding.as_ref()?;
            let digest = binding.pool.sha256();
            let profile = binding.profile.as_ref().map(Profile::as_str);
            pool_by_binding
                .get(&(&grant.agent, digest.as_str(), profile))
                .copied()
        };
        let mut activity = RoutingActivity::default();
        for open in &self.open {
            let (Some(pool), Some(model)) = (
                pool_for(&open.grant),
                granted_model(&open.request, &open.grant),
            ) else {
                continue;
            };
            let agent = &open.grant.agent;
            activity.record_warmth(pool.slot, agent, model, open.grant.at, now);
            let draw = u128::from(expected_burn(&open.request));
            for bucket in pool.applicable_buckets(model) {
                let pending = activity.draws.entry((pool.slot, bucket)).or_default();
                pending.open = add_draw(pending.open, Some(draw));
            }
        }
        let mut class_burns = Vec::new();
        for closed in &self.closed {
            if closed.close.outcome() == Outcome::NotStarted {
                continue;
            }
            let for_median =
                request.expected().is_none() && closed.request.class() == request.class();
            let pool = pool_for(&closed.grant);
            if pool.is_none() && !for_median {
                continue;
            }
            let Some(model) = granted_model(&closed.request, &closed.grant) else {
                continue;
            };
            let agent = &closed.grant.agent;
            let (evidence, rates) =
                calibrate::burn_evidence_and_rates(agent.as_str(), model, &closed.close);
            let known = match evidence {
                BurnEvidence::Complete(burn) | BurnEvidence::LowerBound(burn) => Some(burn),
                BurnEvidence::Unknown => None,
                BurnEvidence::NotStarted => continue,
            };
            if let Some(burn) = known.filter(|&burn| for_median && burn > 0) {
                class_burns.push(burn);
            }
            if let Some(pool) = pool {
                let at = closed.closed.at;
                activity.record_warmth(pool.slot, agent, model, at, now);
                let buckets = pool.applicable_buckets(model);
                if buckets.is_empty() {
                    continue;
                }
                let draw = retained_draw(closed, rates, evidence);
                for bucket in buckets {
                    let pending = activity.draws.entry((pool.slot, bucket)).or_default();
                    pending.closed.push((at.unix_seconds(), draw));
                }
            }
        }
        for pending in activity.draws.values_mut() {
            pending.sum_closed();
        }
        let need = request
            .expected()
            .map(UsdMicros::get)
            .unwrap_or_else(|| median_closed_burn(&mut class_burns).unwrap_or(DEFAULT_NEED_MICROS));
        (activity, need)
    }
}

type BucketId = (BucketPeriod, BucketScope);
type RouteRank = (u8, u64, u32, bool, usize, usize);

const MONTHLY_BUDGET_BUCKET: BucketId = (BucketPeriod::Month, BucketScope::Budget);

struct RoutePools<'a> {
    listed: &'a [Listed],
    standings: &'a [PoolStanding],
    pool_digests: Vec<String>,
    slot_of_pool: Vec<AccountSlotKey>,
}

impl<'a> RoutePools<'a> {
    fn new(listed: &'a [Listed], standings: &'a [PoolStanding]) -> Self {
        let pool_digests: Vec<_> = listed
            .iter()
            .map(|pool| pool.binding.pool.sha256())
            .collect();
        let slot_of_pool = listed
            .iter()
            .zip(&pool_digests)
            .enumerate()
            .map(|(idx, (pool, digest))| {
                // This per-decision index owns the slot for every listed pool.
                standings.get(idx).map_or_else(
                    || AccountSlotKey {
                        agent: pool.agent.clone(),
                        account_key_sha256: Some(digest.clone()),
                    },
                    |standing| standing.slot.clone(),
                )
            })
            .collect();
        Self {
            listed,
            standings,
            pool_digests,
            slot_of_pool,
        }
    }

    fn iter(&self) -> impl Iterator<Item = (usize, RoutePool<'_>)> {
        self.listed
            .iter()
            .zip(&self.pool_digests)
            .zip(&self.slot_of_pool)
            .enumerate()
            .map(move |(idx, ((listed, digest), slot))| {
                let pool = RoutePool {
                    listed,
                    digest,
                    slot,
                    standing: self.standings.get(idx),
                };
                (idx, pool)
            })
    }
}

#[derive(Clone, Copy)]
struct RoutePool<'a> {
    listed: &'a Listed,
    digest: &'a str,
    slot: &'a AccountSlotKey,
    standing: Option<&'a PoolStanding>,
}

impl RoutePool<'_> {
    fn budget_spend_unknown(&self) -> bool {
        let Some(PoolStanding {
            policy: PoolRoutePolicy::Budgeted,
            reading,
            ..
        }) = self.standing
        else {
            return false;
        };
        let StandingReading::Fresh { buckets, .. } = reading else {
            return true;
        };
        // Require an exact amount on every applicable bucket. A percentage alone
        // cannot establish spend, even if a partial reading also carries a reset.
        let mut monthly = buckets
            .iter()
            .filter(|bucket| bucket.key() == MONTHLY_BUDGET_BUCKET)
            .peekable();
        monthly.peek().is_none() || monthly.any(|bucket| bucket.monthly_spent_micros.is_none())
    }

    fn applicable_buckets(&self, model: &Name) -> Vec<BucketId> {
        match self.standing.map(|standing| standing.policy) {
            Some(PoolRoutePolicy::Budgeted) => vec![MONTHLY_BUDGET_BUCKET],
            Some(PoolRoutePolicy::Subscription) => {
                let mut buckets = calibrate::buckets_for_model(self.listed.agent.as_str(), model);
                buckets.retain(|&(period, scope)| {
                    period != BucketPeriod::Month && scope != BucketScope::Budget
                });
                buckets
            }
            Some(
                PoolRoutePolicy::Payg { .. }
                | PoolRoutePolicy::Unmetered
                | PoolRoutePolicy::RequestPool,
            )
            | None => Vec::new(),
        }
    }

    fn reading(&self) -> Option<&StandingReading> {
        self.standing.map(|standing| &standing.reading)
    }

    fn as_of(&self) -> Option<Time> {
        match self.reading() {
            Some(StandingReading::Fresh { as_of, .. }) => *as_of,
            Some(StandingReading::Unavailable) | None => None,
        }
    }
}

impl BucketStanding {
    fn key(&self) -> BucketId {
        (self.period, self.scope)
    }

    fn remaining_micros(&self, reserve_bp: u32) -> u128 {
        let spendable_bp = BP_SCALE.saturating_sub(reserve_bp);
        let capacity = u128::from(self.route_capacity_micros);
        let scale = u128::from(BP_SCALE);
        if let Some(spent) = self.monthly_spent_micros {
            let spendable_micros = capacity * u128::from(spendable_bp) / scale;
            return spendable_micros.saturating_sub(u128::from(spent));
        }
        let open_bp = spendable_bp.saturating_sub(self.used_bp);
        capacity * u128::from(open_bp) / scale
    }
}

#[derive(Default)]
struct RoutingActivity<'a> {
    draws: BTreeMap<(&'a AccountSlotKey, BucketId), BucketDraw>,
    warm: BTreeMap<(&'a AccountSlotKey, &'a Token), BTreeSet<String>>,
}

impl<'a> RoutingActivity<'a> {
    fn record_warmth(
        &mut self,
        slot: &'a AccountSlotKey,
        agent: &'a Token,
        model: &Name,
        at: Time,
        now: Time,
    ) {
        let cache_window = if agent.as_str() == "claude-code" {
            3_600
        } else {
            300
        };
        let now = now.unix_seconds();
        let at = at.unix_seconds();
        if at <= now && now.saturating_sub(at) <= cache_window {
            self.warm
                .entry((slot, agent))
                .or_default()
                .insert(model.sha256());
        }
    }

    fn is_warm(&self, slot: &AccountSlotKey, agent: &Token, model_digest: &str) -> bool {
        self.warm
            .get(&(slot, agent))
            .is_some_and(|models| models.contains(model_digest))
    }

    fn effective_open(&self, slot: &AccountSlotKey, key: BucketId, raw: u128, cutoff: u64) -> u128 {
        let pending = self
            .draws
            .get(&(slot, key))
            .map_or(Some(0), |draw| draw.unsettled_draw(cutoff));
        // Overflow exceeds every possible finite bucket capacity.
        pending.map_or(0, |amount| raw.saturating_sub(amount))
    }
}

struct BucketDraw {
    // None in an amount means the sum overflowed.
    open: Option<u128>,
    closed: Vec<(u64, Option<u128>)>,
}

impl Default for BucketDraw {
    fn default() -> Self {
        Self {
            open: Some(0),
            closed: Vec::new(),
        }
    }
}

impl BucketDraw {
    fn sum_closed(&mut self) {
        // Close timestamps can be out of order. Convert individual amounts to
        // suffix sums so each pool's cutoff needs only a binary search.
        self.closed.sort_unstable_by_key(|&(at, _)| at);
        let mut suffix = Some(0);
        for (_, burn) in self.closed.iter_mut().rev() {
            suffix = add_draw(suffix, *burn);
            *burn = suffix;
        }
    }

    fn unsettled_draw(&self, cutoff: u64) -> Option<u128> {
        let first = self.closed.partition_point(|&(at, _)| at <= cutoff);
        let closed = self.closed.get(first).map_or(Some(0), |&(_, total)| total);
        add_draw(self.open, closed)
    }
}

fn add_draw(left: Option<u128>, right: Option<u128>) -> Option<u128> {
    left.zip(right)
        .and_then(|(left, right)| left.checked_add(right))
}

#[derive(Clone, Copy)]
enum Blockers {
    Clear,
    Until(Time),
    Indefinite,
}

impl Blockers {
    fn add_reset(&mut self, reset: Option<Time>, now: Time) {
        let future = reset.filter(|reset| reset.unix_seconds() > now.unix_seconds());
        *self = match (*self, future) {
            (Self::Indefinite, _) | (_, None) => Self::Indefinite,
            (Self::Until(end), Some(reset)) if end.unix_seconds() > reset.unix_seconds() => {
                Self::Until(end)
            }
            (_, Some(reset)) => Self::Until(reset),
        };
    }
}

enum RouteFit {
    Eligible { rank: u8, reset: u64 },
    Blocked(Option<Time>),
}

fn route_fit(
    pool: &RoutePool<'_>,
    applicable: &[BucketId],
    activity: &RoutingActivity<'_>,
    need: u64,
    now: Time,
    hold: Option<Time>,
) -> RouteFit {
    let mut blockers = hold.map_or(Blockers::Clear, Blockers::Until);
    let mut min_open: Option<u128> = None;
    let mut first_reset = None;
    let mut long_reset = None;
    if let Some(PoolStanding {
        reserve_bp,
        reading:
            StandingReading::Fresh {
                as_of,
                received_at,
                buckets,
            },
        ..
    }) = pool.standing
    {
        let cutoff = settlement_cutoff(*as_of, *received_at);
        for bucket in buckets
            .iter()
            .filter(|bucket| applicable.contains(&bucket.key()))
        {
            let raw = bucket.remaining_micros(*reserve_bp);
            let open = activity.effective_open(pool.slot, bucket.key(), raw, cutoff);
            if open == 0 {
                blockers.add_reset(bucket.resets_at, now);
            }
            min_open = Some(min_open.map_or(open, |best| best.min(open)));
            if let Some(reset) = bucket.resets_at {
                first_reset = Some(earlier_time(first_reset, reset));
                if matches!(bucket.period, BucketPeriod::Week | BucketPeriod::Month) {
                    long_reset = Some(earlier_time(long_reset, reset));
                }
            }
        }
    }
    match (blockers, min_open) {
        (Blockers::Until(until), _) => RouteFit::Blocked(Some(until)),
        (Blockers::Indefinite, _) => RouteFit::Blocked(None),
        (Blockers::Clear, Some(open)) => RouteFit::Eligible {
            rank: u8::from(open < u128::from(need)),
            reset: long_reset
                .or(first_reset)
                .map_or(u64::MAX, Time::unix_seconds),
        },
        (Blockers::Clear, None) => RouteFit::Eligible {
            rank: 2,
            reset: u64::MAX,
        },
    }
}

fn settlement_cutoff(as_of: Option<Time>, received_at: Time) -> u64 {
    as_of
        .unwrap_or(received_at)
        .unix_seconds()
        .saturating_sub(SETTLE_LAG_SECS)
}

fn earlier_time(current: Option<Time>, time: Time) -> Time {
    current
        .filter(|old| old.unix_seconds() <= time.unix_seconds())
        .unwrap_or(time)
}

fn expected_burn(request: &Request) -> u64 {
    request
        .expected()
        .map_or(DEFAULT_NEED_MICROS, UsdMicros::get)
}

/// Returns what a retained close draws until its spend settles. `None` means its
/// token price overflowed, which blocks the bucket.
fn retained_draw(
    closed: &ClosedGrant,
    rates: Option<calibrate::ModelRates>,
    evidence: BurnEvidence,
) -> Option<u128> {
    let forecast = u128::from(expected_burn(&closed.request));
    // Complete counts without a cost leave unknown only how long the writes were kept
    // and how large each request was, so the highest listed Standard price bounds the
    // spend from above. A cost over that price counts only up to it.
    let counted = closed.close.tokens().zip(rates).filter(|(tokens, _)| {
        closed.close.cost().is_none_or(
            |cost| matches!(evidence, BurnEvidence::Complete(burn) if burn < cost.get()),
        ) && calibrate::tokens_complete(closed.grant.agent.as_str(), tokens)
    });
    if let Some((tokens, rates)) = counted {
        return calibrate::max_price_tokens_u128(&tokens, rates);
    }
    match evidence {
        BurnEvidence::NotStarted => Some(0),
        BurnEvidence::Complete(burn) => Some(u128::from(burn)),
        BurnEvidence::LowerBound(_) | BurnEvidence::Unknown => {
            // Each amount bounds the same grant from below, so take the largest.
            let cost = closed.close.cost().map_or(0, |cost| u128::from(cost.get()));
            let subtotal = match closed.close.tokens().zip(rates) {
                Some((tokens, rates)) => calibrate::min_draw_tokens_u128(&tokens, rates)?,
                None => 0,
            };
            Some(forecast.max(cost).max(subtotal))
        }
    }
}

fn median_closed_burn(burns: &mut [u64]) -> Option<u64> {
    burns.sort_unstable();
    let mid = burns.len() / 2;
    let hi = *burns.get(mid)?;
    if burns.len() % 2 == 0 {
        let lo = *burns.get(mid.checked_sub(1)?)?;
        Some(lo + (hi - lo) / 2)
    } else {
        Some(hi)
    }
}

fn binding_digest(grant: &Grant) -> Option<String> {
    grant.binding.as_ref().map(|binding| binding.pool.sha256())
}

fn granted_model<'a>(request: &'a Request, grant: &Grant) -> Option<&'a Name> {
    // Applying a grant checks that its agent identifies one of the request's candidates.
    request
        .candidates()
        .iter()
        .find(|candidate| candidate.agent == grant.agent)
        .map(|candidate| &candidate.model)
}

fn wait_request(
    request: &Request,
    reason: &str,
    until: Time,
    at: Time,
    as_of: Option<Time>,
) -> Answer {
    Answer::Wait(Wait {
        work: request.work().clone(),
        until,
        reason: reason_token(reason),
        at,
        as_of,
    })
}

fn deny_request(request: &Request, reason: &str, at: Time, as_of: Option<Time>) -> Answer {
    Answer::Deny(Deny {
        work: Some(request.work().clone()),
        reason: reason_token(reason),
        at,
        as_of,
    })
}

fn same_name(a: &Name, b: &Name) -> bool {
    a.sha256() == b.sha256()
}

fn same_place(a: &Option<Binding>, b: &Option<Binding>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(x), Some(y)) => same_name(&x.pool, &y.pool) && x.profile == y.profile,
        _ => false,
    }
}

fn close_hold_end(entry: &ClosedGrant) -> Option<Time> {
    let resets_at = match entry.close.outcome() {
        Outcome::Limited { resets_at } if entry.grant.binding.is_some() => resets_at,
        _ => return None,
    };
    let closed_at = entry.closed.at.unix_seconds();
    match resets_at {
        Some(reset) if reset.unix_seconds() > closed_at => Some(reset),
        Some(_) | None => {
            let end = closed_at.checked_add(UNKNOWN_RESET_HOLD_SECONDS)?;
            Time::from_unix(end)
        }
    }
}

fn reason_token(text: &str) -> Token {
    match Token::new(text) {
        Some(token) => token,
        None => Refusal::Malformed.reason(),
    }
}

fn grant_id(seq: u64) -> Token {
    match Token::new(&format!("g-{seq:04}")) {
        Some(token) => token,
        None => Refusal::Malformed.reason(),
    }
}

#[cfg(test)]
mod tests;
