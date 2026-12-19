//! Pure, deterministic decision ledger for the first stage of the capacity handler
//! (design §13 and §27). It performs no I/O, reads no clock or environment, and
//! uses no interior mutability.
//!
//! Feed one protocol line at a time in single-line serialized order into
//! [`Ledger::decide`], then pass the returned [`Record`] to [`Ledger::apply`].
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
//! [`Grant`] records the chosen `grant.agent` as the authoritative agent. For
//! ordinary placement, [`Ledger::decide`] walks candidates in caller order and
//! each candidate's listed pools in file order, granting the first non-held pool,
//! waiting `pools-busy` on the earliest hold if any candidate has listed pools and
//! all matching pools are held, or granting unbound on the first candidate only
//! when no candidate has a listed pool. Closes may carry token usage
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
//! the ledger keeps, and clones `grant.agent` when inserting a new agent key into
//! `active_holds`. Closing moves the existing request and grant from `open` to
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

use std::collections::{BTreeMap, VecDeque};

use thiserror::Error;

use super::PoolKind;
use super::calibrate::{
    self, BucketPeriod, BucketScope, ClosedGrantView, LedgerView, OpenGrantView, PoolStandingSpec,
};
use super::protocol::{
    Answer, Binding, Close, CloseAnswer, CloseDeny, Closed, Deny, Grant, Name, Outcome, Refusal,
    Request, Time, Token, UsdMicros, Wait, parse_close, parse_request,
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
            buckets.push(BucketStanding {
                period: bucket.period,
                scope: bucket.scope,
                used_bp: reading.used_bp,
                resets_at,
                route_capacity_micros: bucket.estimate.route_capacity_micros,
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
    ///   `g-{next:04}` for `next = grants_given + 1`, `grant.as_of.is_some()`, a
    ///   `grant.agent` not present in `request.candidates()`, or an unbound grant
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

    /// Decides one protocol line at `now` against `pools` without mutating the ledger.
    /// Tries `parse_request` first and calls `parse_close` only on `Refusal::UnknownType`.
    /// For a request, checks open-work repeats, then [`MAX_OPEN_GRANTS`], then
    /// session placement (failing closed with `session-agent-mismatch` if the
    /// session belongs to another agent). Otherwise it walks `request.candidates()`
    /// in caller order and matching `pools` in file order, granting the first
    /// non-held pool, waiting with `pools-busy` on the earliest hold if any
    /// candidate has listed pools and all are held, or granting unbound on the
    /// first candidate if no candidate has a listed pool. Never panics. Both
    /// `reason_token` and `grant_id` fall back to `Refusal::Malformed.reason()`
    /// if token construction fails.
    pub fn decide(&self, line: &[u8], now: Time, pools: &[Listed]) -> Record {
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
        match self.session_place(&request) {
            SessionLookup::AgentMismatch => {
                let answer = Answer::Deny(Deny {
                    work: Some(work.clone()),
                    reason: reason_token("session-agent-mismatch"),
                    at: now,
                    as_of: None,
                });
                return Record::Asked { request, answer };
            }
            SessionLookup::Placed(place) => {
                let answer = self.decide_session(&request, place, now, pools);
                return Record::Asked { request, answer };
            }
            SessionLookup::None => {}
        }
        let mut earliest_hold: Option<Time> = None;
        for candidate in request.candidates() {
            for entry in pools.iter().filter(|entry| entry.agent == candidate.agent) {
                match self.held_until(&candidate.agent, &entry.binding.pool, now) {
                    None => {
                        let binding = Some(entry.binding.clone());
                        let answer = self.next_grant(work, &candidate.agent, binding, now);
                        return Record::Asked { request, answer };
                    }
                    Some(end) => {
                        if earliest_hold.is_none_or(|best| end.unix_seconds() < best.unix_seconds())
                        {
                            earliest_hold = Some(end);
                        }
                    }
                }
            }
        }
        let answer = match earliest_hold {
            Some(until) => Answer::Wait(Wait {
                work: work.clone(),
                until,
                reason: reason_token("pools-busy"),
                at: now,
                as_of: None,
            }),
            None => self.next_grant(work, &request.candidates().first().agent, None, now),
        };
        Record::Asked { request, answer }
    }

    fn decide_session(
        &self,
        request: &Request,
        place: SessionPlace,
        now: Time,
        pools: &[Listed],
    ) -> Answer {
        let req_agent = &request.candidates().first().agent;
        if place.agent != *req_agent {
            return Answer::Deny(Deny {
                work: Some(request.work().clone()),
                reason: reason_token("session-agent-mismatch"),
                at: now,
                as_of: None,
            });
        }
        let Some(placed) = place.binding else {
            return self.next_grant(request.work(), req_agent, None, now);
        };
        let same_pool = |entry: &&Listed| {
            let pool = &entry.binding.pool;
            entry.agent == *req_agent && same_name(pool, &placed.pool)
        };
        let first = pools.iter().find(same_pool);
        let found = first.filter(|entry| entry.binding.profile == placed.profile);
        let Some(entry) = found else {
            return Answer::Deny(Deny {
                work: Some(request.work().clone()),
                reason: reason_token("session-pool-gone"),
                at: now,
                as_of: None,
            });
        };
        if let Some(until) = self.held_until(req_agent, &entry.binding.pool, now) {
            return Answer::Wait(Wait {
                work: request.work().clone(),
                until,
                reason: reason_token("session-pool-busy"),
                at: now,
                as_of: None,
            });
        }
        let binding = Some(entry.binding.clone());
        self.next_grant(request.work(), req_agent, binding, now)
    }

    fn next_grant(
        &self,
        work: &Token,
        agent: &Token,
        binding: Option<Binding>,
        at: Time,
    ) -> Answer {
        let next = self.grants_given.saturating_add(1);
        Answer::Grant(Grant {
            work: work.clone(),
            grant: grant_id(next),
            agent: agent.clone(),
            binding,
            at,
            as_of: None,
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
            && grant.as_of.is_none()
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
        let end = self.hold_end(agent, pool)?;
        (end.unix_seconds() > at.unix_seconds()).then_some(end)
    }

    fn hold_end(&self, agent: &Token, pool: &Name) -> Option<Time> {
        self.active_holds.get(agent)?.get(&pool.sha256()).copied()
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
}

fn earlier_time(current: Option<Time>, time: Time) -> Time {
    current
        .filter(|old| old.unix_seconds() <= time.unix_seconds())
        .unwrap_or(time)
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
