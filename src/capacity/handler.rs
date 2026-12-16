//! Pure, deterministic decision ledger for the first stage of the capacity handler
//! (design §13 and §27). It performs no I/O, reads no clock or environment, and
//! uses no interior mutability.
//!
//! Call [`Ledger::decide`], then pass the returned [`Record`] to [`Ledger::apply`].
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
//! The ledger and its records own their values independently (CODING_STANDARDS.md §6).
//! Applying a record clones the `Request`, `Grant`, `Close`,
//! and `Closed` values the ledger keeps. Closing moves the existing request and
//! grant from `open` to `closed`. Deciding clones repeat grants and close answers,
//! bindings borrowed from `Listed`, and tokens shared by a request or close and
//! its answer. Internally, `session_place` clones an `Option<Binding>` for
//! comparison in `decide_session` and `apply_grant`. The `mine.clone()` call
//! copies a borrowing iterator. [`Record::line`] clones nothing.

#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::collections::VecDeque;

use thiserror::Error;

use super::protocol::{
    Answer, Binding, Close, CloseAnswer, CloseDeny, Closed, Deny, Grant, Name, Outcome, Refusal,
    Request, Time, Token, Wait, parse_close, parse_request,
};

/// Fallback hold of 600 seconds (10 minutes) for a bound pool after a `limited`
/// close when `resets_at` is absent or `resets_at <= closed.at`.
pub const UNKNOWN_RESET_HOLD_SECONDS: u64 = 600;
/// Caps concurrent open grants at 4,096. Once full, new work receives
/// `grants-full` after the open-work repeat check.
pub const MAX_OPEN_GRANTS: usize = 4_096;
/// Retains at most 4,096 closed grants in close order. The oldest is evicted first.
/// An evicted grant answers `unknown-grant` on close and no longer places
/// sessions or holds pools.
pub const MAX_CLOSED_GRANTS: usize = 4_096;

/// One pool currently listed for an agent, supplied to [`Ledger::decide`] in pools-file order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listed {
    /// Agent for which this pool is listed.
    pub agent: Token,
    /// Listed pool and its optional profile.
    pub binding: Binding,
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
/// Tracks `grants_given` and bounded open and closed grants. It has no interior
/// mutability, so [`Ledger::decide`] leaves it unchanged.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Ledger {
    grants_given: u64,
    open: Vec<OpenGrant>,
    closed: VecDeque<ClosedGrant>,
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

impl Ledger {
    /// Creates an empty ledger, equivalent to `Default::default()`, with zero
    /// grants given and no open or closed grants.
    pub fn new() -> Self {
        Self::default()
    }

    /// Applies a grant or `closed` answer the current ledger could have written.
    /// Exact repeats, waits, denials, and [`Record::Refused`] return `Ok(())`
    /// without mutation. Closing evicts the oldest closed grant if the count
    /// exceeds [`MAX_CLOSED_GRANTS`].
    ///
    /// # Errors
    ///
    /// Returns `Err(Unfollowed)` and leaves the ledger unchanged in these cases.
    ///
    /// - A grant repeats open work with a different `Request` or `Grant`.
    /// - A new grant arrives when `grants_given == u64::MAX` or `open.len() >= MAX_OPEN_GRANTS`.
    /// - A new grant has `grant.work != request.work`, a `grant.grant` other than
    ///   `g-{next:04}` for `next = grants_given + 1`, or `grant.as_of.is_some()`.
    /// - A new grant binds a pool held at `grant.at` or its binding disagrees
    ///   with the existing session placement.
    /// - A `closed` answer has `closed.grant != close.grant`, names an unknown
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

    /// Decides one protocol line at `now` against `pools` without mutating the ledger.
    /// Tries `parse_request` first and calls `parse_close` only on `Refusal::UnknownType`.
    /// For a request, checks open-work repeats, then [`MAX_OPEN_GRANTS`], then
    /// session placement. Otherwise it grants the agent's first non-held pool,
    /// waits with `pools-busy` if all are held, or grants unbound if none are listed.
    /// Never panics. Both `reason_token` and `grant_id` fall back to
    /// `Refusal::Malformed.reason()` if token construction fails.
    pub fn decide(&self, line: &[u8], now: Time, pools: &[Listed]) -> Record {
        let request = match parse_request(line) {
            Ok(request) => request,
            Err(Refusal::UnknownType) => return self.decide_close(line, now),
            Err(refusal) => return Record::Refused { refusal, at: now },
        };
        let work = &request.work;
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
        if let Some(placed) = self.session_place(&request) {
            let answer = self.decide_session(&request, placed, now, pools);
            return Record::Asked { request, answer };
        }
        let agent = &request.agent;
        let mine = pools.iter().filter(|entry| entry.agent == *agent);
        let held = |entry: &Listed| self.held_until(agent, &entry.binding.pool, now);
        let free = mine.clone().find(|entry| held(entry).is_none());
        let earliest = mine.filter_map(held).min_by_key(|end| end.unix_seconds());
        if let (None, Some(until)) = (free, earliest) {
            let answer = Answer::Wait(Wait {
                work: work.clone(),
                until,
                reason: reason_token("pools-busy"),
                at: now,
                as_of: None,
            });
            return Record::Asked { request, answer };
        }
        let binding = free.map(|entry| entry.binding.clone());
        let answer = self.next_grant(work, binding, now);
        Record::Asked { request, answer }
    }

    fn decide_session(
        &self,
        request: &Request,
        placed: Option<Binding>,
        now: Time,
        pools: &[Listed],
    ) -> Answer {
        let Some(placed) = placed else {
            return self.next_grant(&request.work, None, now);
        };
        let agent = &request.agent;
        let same_pool = |entry: &&Listed| {
            let pool = &entry.binding.pool;
            entry.agent == *agent && same_name(pool, &placed.pool)
        };
        let first = pools.iter().find(same_pool);
        let found = first.filter(|entry| entry.binding.profile == placed.profile);
        let Some(entry) = found else {
            return Answer::Deny(Deny {
                work: Some(request.work.clone()),
                reason: reason_token("session-pool-gone"),
                at: now,
                as_of: None,
            });
        };
        if let Some(until) = self.held_until(agent, &entry.binding.pool, now) {
            return Answer::Wait(Wait {
                work: request.work.clone(),
                until,
                reason: reason_token("session-pool-busy"),
                at: now,
                as_of: None,
            });
        }
        let binding = Some(entry.binding.clone());
        self.next_grant(&request.work, binding, now)
    }

    fn next_grant(&self, work: &Token, binding: Option<Binding>, at: Time) -> Answer {
        let next = self.grants_given.saturating_add(1);
        Answer::Grant(Grant {
            work: work.clone(),
            grant: grant_id(next),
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
        let id = &close.grant;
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
        let id = &close.grant;
        if closed.grant != *id {
            return Err(Unfollowed);
        }
        let place = self.open.iter().position(|open| open.grant.grant == *id);
        if let Some(idx) = place {
            let open = self.open.remove(idx);
            self.closed.push_back(ClosedGrant {
                seq: open.seq,
                request: open.request,
                grant: open.grant,
                close: close.clone(),
                closed: closed.clone(),
            });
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
        let work = &request.work;
        if let Some(open) = self.open.iter().find(|open| open.grant.work == *work) {
            return if open.request == *request && open.grant == *grant {
                Ok(())
            } else {
                Err(Unfollowed)
            };
        }
        let next = self.grants_given.checked_add(1).ok_or(Unfollowed)?;
        let follows = self.open.len() < MAX_OPEN_GRANTS
            && grant.work == request.work
            && grant.grant.as_str() == format!("g-{next:04}")
            && grant.as_of.is_none();
        if !follows {
            return Err(Unfollowed);
        }
        if let Some(binding) = &grant.binding {
            let held = self.held_until(&request.agent, &binding.pool, grant.at);
            if held.is_some() {
                return Err(Unfollowed);
            }
        }
        let placed = self.session_place(request);
        if placed.is_some_and(|place| !same_place(&grant.binding, &place)) {
            return Err(Unfollowed);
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
        let mine = |entry: &&ClosedGrant| match &entry.grant.binding {
            Some(binding) => entry.request.agent == *agent && same_name(&binding.pool, pool),
            None => false,
        };
        let ends = self.closed.iter().filter(mine).filter_map(close_hold_end);
        ends.max_by_key(|end| end.unix_seconds())
    }

    fn session_place(&self, request: &Request) -> Option<Option<Binding>> {
        let session = request.session.as_ref()?;
        let agent = &request.agent;
        let by_session = |asked: &Request| {
            let named = asked.session.as_ref();
            asked.agent == *agent && named.is_some_and(|name| same_name(name, session))
        };
        let by_work = |asked: &Request| asked.agent == *agent && asked.work == request.work;
        let latest = self.latest_given(by_session);
        let given = latest.or_else(|| self.latest_given(by_work))?;
        Some(given.binding.clone())
    }

    fn latest_given(&self, take: impl Fn(&Request) -> bool) -> Option<&Grant> {
        let open = self.open.iter();
        let open = open.map(|entry| (entry.seq, &entry.request, &entry.grant));
        let eligible = |entry: &&ClosedGrant| entry.close.outcome != Outcome::NotStarted;
        let kept = self.closed.iter().filter(eligible);
        let kept = kept.map(|entry| (entry.seq, &entry.request, &entry.grant));
        let given = open.chain(kept).filter(|&(_, asked, _)| take(asked));
        let latest = given.max_by_key(|&(seq, _, _)| seq);
        latest.map(|(_, _, grant)| grant)
    }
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
    let resets_at = match entry.close.outcome {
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
mod tests {
    use super::*;
    use crate::capacity::protocol::{
        MAX_LINE_BYTES, Profile, UsdMicros, parse_answer, parse_close_answer,
    };

    const T1: u64 = 1_796_706_000;
    const T2: u64 = 1_796_706_600;
    const T3: u64 = 1_796_707_200;

    fn tok(text: &str) -> Token {
        Token::new(text).expect("a listed token")
    }

    fn ts(unix_seconds: u64) -> Time {
        Time::from_unix(unix_seconds).expect("a listed time")
    }

    fn listed(agent: &str, pool: &str, profile: Option<&str>) -> Listed {
        let profile = profile.map(|text| Profile::new(text).expect("a listed profile"));
        let binding = Binding {
            pool: Name::of(pool),
            profile,
        };
        Listed {
            agent: tok(agent),
            binding,
        }
    }

    fn request(work: &str, agent: &str) -> Request {
        Request {
            work: tok(work),
            class: tok("build"),
            agent: tok(agent),
            model: Name::of("claude-opus"),
            expected: None,
            session: None,
        }
    }

    fn request_line(work: &str, agent: &str) -> String {
        request(work, agent).render()
    }

    fn close_line(grant: &str, outcome: Outcome) -> String {
        let close = Close {
            grant: tok(grant),
            outcome,
            cost: None,
        };
        close.render()
    }

    fn decide_and_apply(ledger: &mut Ledger, line: &str, now: u64, pools: &[Listed]) -> String {
        let record = ledger.decide(line.as_bytes(), ts(now), pools);
        ledger.apply(&record).expect("a decision applies");
        record.line()
    }

    fn limited(resets_at: Option<u64>) -> Outcome {
        Outcome::Limited {
            resets_at: resets_at.map(ts),
        }
    }

    fn open_unbound(ledger: &mut Ledger, seq: u64, at: u64) {
        let asked = request(&format!("w-{seq:04}"), "claude");
        let grant = Grant {
            work: asked.work.clone(),
            grant: tok(&format!("g-{seq:04}")),
            binding: None,
            at: ts(at),
            as_of: None,
        };
        let record = Record::Asked {
            request: asked,
            answer: Answer::Grant(grant),
        };
        ledger.apply(&record).expect("an unbound grant applies");
    }

    fn close_held(ledger: &mut Ledger, seq: u64, at: u64) {
        let grant = tok(&format!("g-{seq:04}"));
        let answer = CloseAnswer::Closed(Closed {
            grant: grant.clone(),
            at: ts(at),
        });
        let close = Close {
            grant,
            outcome: Outcome::Held,
            cost: None,
        };
        let record = Record::Closed { close, answer };
        ledger.apply(&record).expect("a held close applies");
    }

    fn step_and_replay(
        live: &mut Ledger,
        history: &mut Vec<Record>,
        line: &str,
        now: u64,
        pools: &[Listed],
    ) -> String {
        let replayed = Ledger::replay(history).expect("the history replays");
        assert_eq!(replayed, *live, "{line}");
        let record = live.decide(line.as_bytes(), ts(now), pools);
        let rebuilt = replayed.decide(line.as_bytes(), ts(now), pools);
        assert_eq!(rebuilt.line(), record.line(), "{line}");
        live.apply(&record).expect("a decision applies");
        history.push(record);
        rebuilt.line()
    }

    fn grant_of(work: &str, id: &str, binding: Option<Binding>, at: u64) -> Grant {
        Grant {
            work: tok(work),
            grant: tok(id),
            binding,
            at: ts(at),
            as_of: None,
        }
    }

    fn grant_record(request: &Request, grant: Grant) -> Record {
        Record::Asked {
            request: request.clone(),
            answer: Answer::Grant(grant),
        }
    }

    fn closed_record(close: Close, grant: &str, at: u64) -> Record {
        let answer = CloseAnswer::Closed(Closed {
            grant: tok(grant),
            at: ts(at),
        });
        Record::Closed { close, answer }
    }

    fn assert_unfollowed(ledger: &mut Ledger, history: &[Record], record: &Record) {
        let before = ledger.clone();
        assert_eq!(ledger.apply(record), Err(Unfollowed), "{record:?}");
        assert_eq!(*ledger, before, "{record:?}");
        assert_eq!(Ledger::replay(history), Ok(before), "{record:?}");
        let mut written = history.to_vec();
        written.push(record.clone());
        assert_eq!(Ledger::replay(&written), Err(Unfollowed), "{record:?}");
    }

    #[test]
    fn the_first_listed_pool_of_the_agent_is_granted() {
        let pools = [
            listed("codex", "pool-x", Some("/home/u/.codex-x")),
            listed("claude", "pool-a", Some("/home/u/.claude-a")),
            listed("claude", "pool-b", Some("/home/u/.claude-b")),
        ];
        let mut ledger = Ledger::new();
        let line = request_line("w-1", "claude");
        let granted = decide_and_apply(&mut ledger, &line, T1, &pools);
        let expected = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0001","pool":"pool-a","#,
            r#""pool_sha256":null,"profile":"/home/u/.claude-a","#,
            r#""at":"2026-12-08T05:00:00Z","as_of":null}"#,
        );
        assert_eq!(granted, expected);
    }

    #[test]
    fn a_pool_with_no_profile_is_granted_with_a_null_profile() {
        let pools = [
            listed("claude", "pool-a", None),
            listed("claude", "pool-b", Some("/home/u/.claude-b")),
        ];
        let mut ledger = Ledger::new();
        let line = request_line("w-1", "claude");
        let granted = decide_and_apply(&mut ledger, &line, T1, &pools);
        let expected = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0001","pool":"pool-a","#,
            r#""pool_sha256":null,"profile":null,"at":"2026-12-08T05:00:00Z","as_of":null}"#,
        );
        assert_eq!(granted, expected);
    }

    #[test]
    fn an_agent_with_no_listed_pool_is_granted_no_pool() {
        let other = [listed("codex", "pool-x", Some("/home/u/.codex-x"))];
        let lists: [&[Listed]; 2] = [&other, &[]];
        let line = request_line("w-1", "claude");
        let expected = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0001","pool":null,"#,
            r#""pool_sha256":null,"profile":null,"at":"2026-12-08T05:00:00Z","as_of":null}"#,
        );
        for pools in lists {
            let mut ledger = Ledger::new();
            let granted = decide_and_apply(&mut ledger, &line, T1, pools);
            assert_eq!(granted, expected, "{pools:?}");
        }
    }

    #[test]
    fn grant_ids_count_every_grant_given() {
        let mut ledger = Ledger::new();
        let first = request_line("w-1", "claude");
        let granted = decide_and_apply(&mut ledger, &first, T1, &[]);
        let expected = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0001","pool":null,"#,
            r#""pool_sha256":null,"profile":null,"at":"2026-12-08T05:00:00Z","as_of":null}"#,
        );
        assert_eq!(granted, expected);
        let close = close_line("g-0001", Outcome::Held);
        let closed = decide_and_apply(&mut ledger, &close, T2, &[]);
        let expected = concat!(
            r#"{"protocol":1,"type":"closed","grant":"g-0001","#,
            r#""at":"2026-12-08T05:10:00Z"}"#,
        );
        assert_eq!(closed, expected);
        let second = request_line("w-2", "claude");
        let granted = ledger.decide(second.as_bytes(), ts(T3), &[]);
        let expected = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-2","grant":"g-0002","pool":null,"#,
            r#""pool_sha256":null,"profile":null,"at":"2026-12-08T05:20:00Z","as_of":null}"#,
        );
        assert_eq!(granted.line(), expected);
    }

    #[test]
    fn a_repeated_request_is_answered_with_the_same_grant() {
        let pools = [listed("claude", "pool-a", Some("/home/u/.claude-a"))];
        let mut ledger = Ledger::new();
        let line = request_line("w-1", "claude");
        let granted = decide_and_apply(&mut ledger, &line, T1, &pools);
        let expected = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0001","pool":"pool-a","#,
            r#""pool_sha256":null,"profile":"/home/u/.claude-a","#,
            r#""at":"2026-12-08T05:00:00Z","as_of":null}"#,
        );
        assert_eq!(granted, expected);
        let repeated = ledger.decide(line.as_bytes(), ts(T2), &pools);
        assert_eq!(repeated.line(), expected);
    }

    #[test]
    fn a_request_that_differs_for_an_open_work_is_work_open() {
        let mut ledger = Ledger::new();
        let line = request_line("w-1", "claude");
        let granted = decide_and_apply(&mut ledger, &line, T1, &[]);
        let expected = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0001","pool":null,"#,
            r#""pool_sha256":null,"profile":null,"at":"2026-12-08T05:00:00Z","as_of":null}"#,
        );
        assert_eq!(granted, expected);
        let asked = request("w-1", "claude");
        let differing = [
            Request {
                class: tok("review"),
                ..asked.clone()
            },
            Request {
                agent: tok("codex"),
                ..asked.clone()
            },
            Request {
                model: Name::of("claude-sonnet"),
                ..asked.clone()
            },
            Request {
                expected: UsdMicros::new(250_000),
                ..asked.clone()
            },
            Request {
                session: Some(Name::of("s-1")),
                ..asked
            },
        ];
        let expected = concat!(
            r#"{"protocol":1,"type":"deny","work":"w-1","reason":"work-open","#,
            r#""at":"2026-12-08T05:10:00Z","as_of":null}"#,
        );
        for differs in differing {
            let line = differs.render();
            let denied = ledger.decide(line.as_bytes(), ts(T2), &[]);
            assert_eq!(denied.line(), expected, "{line}");
        }
    }

    #[test]
    fn a_closed_work_may_ask_again() {
        let mut ledger = Ledger::new();
        let line = request_line("w-1", "claude");
        let granted = decide_and_apply(&mut ledger, &line, T1, &[]);
        let expected = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0001","pool":null,"#,
            r#""pool_sha256":null,"profile":null,"at":"2026-12-08T05:00:00Z","as_of":null}"#,
        );
        assert_eq!(granted, expected);
        let close = close_line("g-0001", Outcome::Held);
        let closed = decide_and_apply(&mut ledger, &close, T2, &[]);
        let expected = concat!(
            r#"{"protocol":1,"type":"closed","grant":"g-0001","#,
            r#""at":"2026-12-08T05:10:00Z"}"#,
        );
        assert_eq!(closed, expected);
        let other = Request {
            work: tok("w-1"),
            class: tok("review"),
            agent: tok("codex"),
            model: Name::of("claude-sonnet"),
            expected: UsdMicros::new(250_000),
            session: Some(Name::of("s-1")),
        };
        let expected = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0002","pool":null,"#,
            r#""pool_sha256":null,"profile":null,"at":"2026-12-08T05:20:00Z","as_of":null}"#,
        );
        for again in [line, other.render()] {
            let asked = ledger.decide(again.as_bytes(), ts(T3), &[]);
            assert_eq!(asked.line(), expected, "{again}");
        }
    }

    #[test]
    fn a_line_no_reader_takes_is_denied_with_the_readers_reason() {
        let ledger = Ledger::new();
        let at = ts(T1);
        let long = "x".repeat(MAX_LINE_BYTES + 1);
        let refused = ledger.decide(long.as_bytes(), at, &[]);
        let expected = concat!(
            r#"{"protocol":1,"type":"deny","work":null,"reason":"line-too-long","#,
            r#""at":"2026-12-08T05:00:00Z","as_of":null}"#,
        );
        assert_eq!(refused.line(), expected);
        let refused = ledger.decide(&[0xff], at, &[]);
        let expected = concat!(
            r#"{"protocol":1,"type":"deny","work":null,"reason":"unreadable","#,
            r#""at":"2026-12-08T05:00:00Z","as_of":null}"#,
        );
        assert_eq!(refused.line(), expected);
        let version = r#"{"protocol":2,"type":"request"}"#;
        let refused = ledger.decide(version.as_bytes(), at, &[]);
        let refusal = Refusal::UnsupportedVersion { found: 2 };
        assert_eq!(refused, Record::Refused { refusal, at });
        let expected = concat!(
            r#"{"protocol":1,"type":"deny","work":null,"reason":"unsupported-version","#,
            r#""at":"2026-12-08T05:00:00Z","as_of":null}"#,
        );
        assert_eq!(refused.line(), expected);
        let malformed = concat!(
            r#"{"protocol":1,"type":"deny","work":null,"reason":"malformed","#,
            r#""at":"2026-12-08T05:00:00Z","as_of":null}"#,
        );
        let untyped = r#"{"protocol":1}"#;
        let refused = ledger.decide(untyped.as_bytes(), at, &[]);
        assert_eq!(refused.line(), malformed);
        let grant = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0001","pool":null,"#,
            r#""pool_sha256":null,"profile":null,"at":"2026-12-08T05:00:00Z","as_of":null}"#,
        );
        let refused = ledger.decide(grant.as_bytes(), at, &[]);
        let expected = concat!(
            r#"{"protocol":1,"type":"deny","work":null,"reason":"unknown-type","#,
            r#""at":"2026-12-08T05:00:00Z","as_of":null}"#,
        );
        assert_eq!(refused.line(), expected);
        let line = request_line("w-1", "claude");
        let unknown = line.replace('}', r#","color":"red"}"#);
        let refused = ledger.decide(unknown.as_bytes(), at, &[]);
        assert_eq!(refused.line(), malformed);
        let close = r#"{"protocol":1,"type":"close","grant":"g-0001"}"#;
        let refused = ledger.decide(close.as_bytes(), at, &[]);
        let refusal = Refusal::Malformed;
        assert_eq!(refused, Record::Refused { refusal, at });
        assert_eq!(refused.line(), malformed);
    }

    #[test]
    fn a_close_is_read_when_the_request_reader_calls_its_type_unknown() {
        let mut ledger = Ledger::new();
        let line = request_line("w-1", "claude");
        let granted = decide_and_apply(&mut ledger, &line, T1, &[]);
        let expected = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0001","pool":null,"#,
            r#""pool_sha256":null,"profile":null,"at":"2026-12-08T05:00:00Z","as_of":null}"#,
        );
        assert_eq!(granted, expected);
        let close = Close {
            grant: tok("g-0001"),
            outcome: Outcome::Held,
            cost: UsdMicros::new(1_250_000),
        };
        let line = close.render();
        let record = ledger.decide(line.as_bytes(), ts(T2), &[]);
        let closed = Closed {
            grant: tok("g-0001"),
            at: ts(T2),
        };
        let answer = CloseAnswer::Closed(closed);
        assert_eq!(record, Record::Closed { close, answer });
        let expected = concat!(
            r#"{"protocol":1,"type":"closed","grant":"g-0001","#,
            r#""at":"2026-12-08T05:10:00Z"}"#,
        );
        assert_eq!(record.line(), expected);
    }

    #[test]
    fn no_decision_depends_on_a_grants_age() {
        let mut ledger = Ledger::new();
        let line = request_line("w-1", "claude");
        let granted = decide_and_apply(&mut ledger, &line, T1, &[]);
        let expected = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0001","pool":null,"#,
            r#""pool_sha256":null,"profile":null,"at":"2026-12-08T05:00:00Z","as_of":null}"#,
        );
        assert_eq!(granted, expected);
        let later = T1 + 10 * 365 * 86_400;
        let repeated = ledger.decide(line.as_bytes(), ts(later), &[]);
        assert_eq!(repeated.line(), expected);
        let close = close_line("g-0001", Outcome::Held);
        let closed = ledger.decide(close.as_bytes(), ts(later), &[]);
        let expected = concat!(
            r#"{"protocol":1,"type":"closed","grant":"g-0001","#,
            r#""at":"2036-12-05T05:00:00Z"}"#,
        );
        assert_eq!(closed.line(), expected);
    }

    #[test]
    fn a_limited_pool_is_passed_over_until_its_reset() {
        let pool_a = listed("claude", "pool-a", Some("/home/u/.claude-a"));
        let pool_b = listed("claude", "pool-b", Some("/home/u/.claude-b"));
        let digest = Name::of("pool-a").sha256();
        let mut digest_a = pool_a.clone();
        digest_a.binding.pool = Name::from_sha256(&digest).expect("a pool digest");
        let by_text = [pool_a, pool_b.clone()];
        let by_digest = [digest_a, pool_b];
        let mut ledger = Ledger::new();
        let line = request_line("w-1", "claude");
        let granted = decide_and_apply(&mut ledger, &line, T1, &by_text);
        let expected = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0001","pool":"pool-a","#,
            r#""pool_sha256":null,"profile":"/home/u/.claude-a","#,
            r#""at":"2026-12-08T05:00:00Z","as_of":null}"#,
        );
        assert_eq!(granted, expected);
        let close = close_line("g-0001", limited(Some(T3)));
        let closed = decide_and_apply(&mut ledger, &close, T2, &by_text);
        let expected = concat!(
            r#"{"protocol":1,"type":"closed","grant":"g-0001","#,
            r#""at":"2026-12-08T05:10:00Z"}"#,
        );
        assert_eq!(closed, expected);
        let line = request_line("w-2", "claude");
        let passed_over = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-2","grant":"g-0002","pool":"pool-b","#,
            r#""pool_sha256":null,"profile":"/home/u/.claude-b","#,
            r#""at":"2026-12-08T05:19:59Z","as_of":null}"#,
        );
        for pools in [&by_text, &by_digest] {
            let asked = ledger.decide(line.as_bytes(), ts(T3 - 1), pools);
            assert_eq!(asked.line(), passed_over, "{pools:?}");
        }
        let asked = ledger.decide(line.as_bytes(), ts(T3), &by_text);
        let expected = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-2","grant":"g-0002","pool":"pool-a","#,
            r#""pool_sha256":null,"profile":"/home/u/.claude-a","#,
            r#""at":"2026-12-08T05:20:00Z","as_of":null}"#,
        );
        assert_eq!(asked.line(), expected);
        let asked = ledger.decide(line.as_bytes(), ts(T3), &by_digest);
        let head = r#"{"protocol":1,"type":"grant","work":"w-2","grant":"g-0002","pool":null,"#;
        let tail = r#""profile":"/home/u/.claude-a","at":"2026-12-08T05:20:00Z","as_of":null}"#;
        let expected = format!(r#"{head}"pool_sha256":"{digest}",{tail}"#);
        assert_eq!(asked.line(), expected);
    }

    #[test]
    fn with_every_pool_limited_the_wait_is_until_the_earliest_reset() {
        let pools = [
            listed("claude", "pool-a", Some("/home/u/.claude-a")),
            listed("claude", "pool-b", Some("/home/u/.claude-b")),
        ];
        let earlier = T1 + 3_600;
        let later = T1 + 7_200;
        let mut ledger = Ledger::new();
        let line = request_line("w-1", "claude");
        let granted = decide_and_apply(&mut ledger, &line, T1, &pools);
        let expected = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0001","pool":"pool-a","#,
            r#""pool_sha256":null,"profile":"/home/u/.claude-a","#,
            r#""at":"2026-12-08T05:00:00Z","as_of":null}"#,
        );
        assert_eq!(granted, expected);
        let close = close_line("g-0001", limited(Some(later)));
        let closed = decide_and_apply(&mut ledger, &close, T2, &pools);
        let expected = concat!(
            r#"{"protocol":1,"type":"closed","grant":"g-0001","#,
            r#""at":"2026-12-08T05:10:00Z"}"#,
        );
        assert_eq!(closed, expected);
        let line = request_line("w-2", "claude");
        let granted = decide_and_apply(&mut ledger, &line, T2, &pools);
        let expected = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-2","grant":"g-0002","pool":"pool-b","#,
            r#""pool_sha256":null,"profile":"/home/u/.claude-b","#,
            r#""at":"2026-12-08T05:10:00Z","as_of":null}"#,
        );
        assert_eq!(granted, expected);
        let close = close_line("g-0002", limited(Some(earlier)));
        let closed = decide_and_apply(&mut ledger, &close, T2, &pools);
        let expected = concat!(
            r#"{"protocol":1,"type":"closed","grant":"g-0002","#,
            r#""at":"2026-12-08T05:10:00Z"}"#,
        );
        assert_eq!(closed, expected);
        let line = request_line("w-3", "claude");
        let waited = ledger.decide(line.as_bytes(), ts(T3), &pools);
        let expected = concat!(
            r#"{"protocol":1,"type":"wait","work":"w-3","until":"2026-12-08T06:00:00Z","#,
            r#""reason":"pools-busy","at":"2026-12-08T05:20:00Z","as_of":null}"#,
        );
        assert_eq!(waited.line(), expected);
    }

    #[test]
    fn a_limited_close_with_no_reset_holds_its_pool_600_seconds() {
        let pools = [listed("claude", "pool-a", Some("/home/u/.claude-a"))];
        let mut ledger = Ledger::new();
        let line = request_line("w-1", "claude");
        let granted = decide_and_apply(&mut ledger, &line, T1, &pools);
        let expected = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0001","pool":"pool-a","#,
            r#""pool_sha256":null,"profile":"/home/u/.claude-a","#,
            r#""at":"2026-12-08T05:00:00Z","as_of":null}"#,
        );
        assert_eq!(granted, expected);
        let close = close_line("g-0001", limited(None));
        let closed = decide_and_apply(&mut ledger, &close, T2, &pools);
        let expected = concat!(
            r#"{"protocol":1,"type":"closed","grant":"g-0001","#,
            r#""at":"2026-12-08T05:10:00Z"}"#,
        );
        assert_eq!(closed, expected);
        let line = request_line("w-2", "claude");
        let waited = ledger.decide(line.as_bytes(), ts(T2 + 599), &pools);
        let expected = concat!(
            r#"{"protocol":1,"type":"wait","work":"w-2","until":"2026-12-08T05:20:00Z","#,
            r#""reason":"pools-busy","at":"2026-12-08T05:19:59Z","as_of":null}"#,
        );
        assert_eq!(waited.line(), expected);
        let granted = decide_and_apply(&mut ledger, &line, T2 + 600, &pools);
        let expected = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-2","grant":"g-0002","pool":"pool-a","#,
            r#""pool_sha256":null,"profile":"/home/u/.claude-a","#,
            r#""at":"2026-12-08T05:20:00Z","as_of":null}"#,
        );
        assert_eq!(granted, expected);
        let near_end = 253_402_300_798;
        let close = close_line("g-0002", limited(None));
        let closed = decide_and_apply(&mut ledger, &close, near_end, &pools);
        let expected = concat!(
            r#"{"protocol":1,"type":"closed","grant":"g-0002","#,
            r#""at":"9999-12-31T23:59:58Z"}"#,
        );
        assert_eq!(closed, expected);
        let line = request_line("w-3", "claude");
        let asked = ledger.decide(line.as_bytes(), ts(near_end), &pools);
        let expected = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-3","grant":"g-0003","pool":"pool-a","#,
            r#""pool_sha256":null,"profile":"/home/u/.claude-a","#,
            r#""at":"9999-12-31T23:59:58Z","as_of":null}"#,
        );
        assert_eq!(asked.line(), expected);
        let asked = ledger.decide(line.as_bytes(), ts(near_end + 1), &pools);
        let expected = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-3","grant":"g-0003","pool":"pool-a","#,
            r#""pool_sha256":null,"profile":"/home/u/.claude-a","#,
            r#""at":"9999-12-31T23:59:59Z","as_of":null}"#,
        );
        assert_eq!(asked.line(), expected);
    }

    #[test]
    fn a_later_limit_never_shortens_a_hold() {
        let pools = [listed("claude", "pool-a", Some("/home/u/.claude-a"))];
        let mut ledger = Ledger::new();
        let given = [
            concat!(
                r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0001","pool":"pool-a","#,
                r#""pool_sha256":null,"profile":"/home/u/.claude-a","#,
                r#""at":"2026-12-08T05:00:00Z","as_of":null}"#,
            ),
            concat!(
                r#"{"protocol":1,"type":"grant","work":"w-2","grant":"g-0002","pool":"pool-a","#,
                r#""pool_sha256":null,"profile":"/home/u/.claude-a","#,
                r#""at":"2026-12-08T05:00:00Z","as_of":null}"#,
            ),
            concat!(
                r#"{"protocol":1,"type":"grant","work":"w-3","grant":"g-0003","pool":"pool-a","#,
                r#""pool_sha256":null,"profile":"/home/u/.claude-a","#,
                r#""at":"2026-12-08T05:00:00Z","as_of":null}"#,
            ),
        ];
        for (work, expected) in ["w-1", "w-2", "w-3"].into_iter().zip(given) {
            let line = request_line(work, "claude");
            let granted = decide_and_apply(&mut ledger, &line, T1, &pools);
            assert_eq!(granted, expected);
        }
        let line = request_line("w-4", "claude");
        let close = close_line("g-0001", limited(Some(T1 + 3_600)));
        let closed = decide_and_apply(&mut ledger, &close, T2, &pools);
        let expected = concat!(
            r#"{"protocol":1,"type":"closed","grant":"g-0001","#,
            r#""at":"2026-12-08T05:10:00Z"}"#,
        );
        assert_eq!(closed, expected);
        let held_to_mid = concat!(
            r#"{"protocol":1,"type":"wait","work":"w-4","until":"2026-12-08T06:00:00Z","#,
            r#""reason":"pools-busy","at":"2026-12-08T05:20:00Z","as_of":null}"#,
        );
        let waited = ledger.decide(line.as_bytes(), ts(T3), &pools);
        assert_eq!(waited.line(), held_to_mid);
        let close = close_line("g-0002", limited(Some(T1 + 1_800)));
        let closed = decide_and_apply(&mut ledger, &close, T2 + 60, &pools);
        let expected = concat!(
            r#"{"protocol":1,"type":"closed","grant":"g-0002","#,
            r#""at":"2026-12-08T05:11:00Z"}"#,
        );
        assert_eq!(closed, expected);
        let waited = ledger.decide(line.as_bytes(), ts(T3), &pools);
        assert_eq!(waited.line(), held_to_mid);
        let close = close_line("g-0003", limited(Some(T1 + 7_200)));
        let closed = decide_and_apply(&mut ledger, &close, T2 + 120, &pools);
        let expected = concat!(
            r#"{"protocol":1,"type":"closed","grant":"g-0003","#,
            r#""at":"2026-12-08T05:12:00Z"}"#,
        );
        assert_eq!(closed, expected);
        let waited = ledger.decide(line.as_bytes(), ts(T3), &pools);
        let expected = concat!(
            r#"{"protocol":1,"type":"wait","work":"w-4","until":"2026-12-08T07:00:00Z","#,
            r#""reason":"pools-busy","at":"2026-12-08T05:20:00Z","as_of":null}"#,
        );
        assert_eq!(waited.line(), expected);
    }

    #[test]
    fn only_a_limited_close_holds_a_pool() {
        let pools = [listed("claude", "pool-a", Some("/home/u/.claude-a"))];
        let line = request_line("w-1", "claude");
        let again = request_line("w-2", "claude");
        let given = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0001","pool":"pool-a","#,
            r#""pool_sha256":null,"profile":"/home/u/.claude-a","#,
            r#""at":"2026-12-08T05:00:00Z","as_of":null}"#,
        );
        let closed_line = concat!(
            r#"{"protocol":1,"type":"closed","grant":"g-0001","#,
            r#""at":"2026-12-08T05:10:00Z"}"#,
        );
        let granted_again = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-2","grant":"g-0002","pool":"pool-a","#,
            r#""pool_sha256":null,"profile":"/home/u/.claude-a","#,
            r#""at":"2026-12-08T05:10:00Z","as_of":null}"#,
        );
        let outcomes = [
            Outcome::Held,
            Outcome::NotHeld,
            Outcome::NotStarted,
            Outcome::Unknown,
        ];
        for outcome in outcomes {
            let mut ledger = Ledger::new();
            let granted = decide_and_apply(&mut ledger, &line, T1, &pools);
            assert_eq!(granted, given);
            let close = close_line("g-0001", outcome);
            let closed = decide_and_apply(&mut ledger, &close, T2, &pools);
            assert_eq!(closed, closed_line, "{close}");
            let asked = ledger.decide(again.as_bytes(), ts(T2), &pools);
            assert_eq!(asked.line(), granted_again, "{close}");
        }
        let mut ledger = Ledger::new();
        let granted = decide_and_apply(&mut ledger, &line, T1, &[]);
        let unbound = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0001","pool":null,"#,
            r#""pool_sha256":null,"profile":null,"at":"2026-12-08T05:00:00Z","as_of":null}"#,
        );
        assert_eq!(granted, unbound);
        let close = close_line("g-0001", limited(Some(T3)));
        let closed = decide_and_apply(&mut ledger, &close, T2, &pools);
        assert_eq!(closed, closed_line);
        let asked = ledger.decide(again.as_bytes(), ts(T2), &pools);
        assert_eq!(asked.line(), granted_again);
    }

    #[test]
    fn a_limited_close_whose_reset_has_passed_holds_600_seconds() {
        let pools = [listed("claude", "pool-a", Some("/home/u/.claude-a"))];
        let line = request_line("w-1", "claude");
        let again = request_line("w-2", "claude");
        let given = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0001","pool":"pool-a","#,
            r#""pool_sha256":null,"profile":"/home/u/.claude-a","#,
            r#""at":"2026-12-08T05:00:00Z","as_of":null}"#,
        );
        let closed_line = concat!(
            r#"{"protocol":1,"type":"closed","grant":"g-0001","#,
            r#""at":"2026-12-08T05:10:00Z"}"#,
        );
        let waited = concat!(
            r#"{"protocol":1,"type":"wait","work":"w-2","until":"2026-12-08T05:20:00Z","#,
            r#""reason":"pools-busy","at":"2026-12-08T05:19:59Z","as_of":null}"#,
        );
        let granted_again = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-2","grant":"g-0002","pool":"pool-a","#,
            r#""pool_sha256":null,"profile":"/home/u/.claude-a","#,
            r#""at":"2026-12-08T05:20:00Z","as_of":null}"#,
        );
        for reset in [T2, T1] {
            let mut ledger = Ledger::new();
            let granted = decide_and_apply(&mut ledger, &line, T1, &pools);
            assert_eq!(granted, given);
            let close = close_line("g-0001", limited(Some(reset)));
            let closed = decide_and_apply(&mut ledger, &close, T2, &pools);
            assert_eq!(closed, closed_line, "{close}");
            let asked = ledger.decide(again.as_bytes(), ts(T2 + 599), &pools);
            assert_eq!(asked.line(), waited, "{close}");
            let asked = ledger.decide(again.as_bytes(), ts(T2 + 600), &pools);
            assert_eq!(asked.line(), granted_again, "{close}");
        }
    }

    #[test]
    fn a_hold_is_one_agents_pool() {
        let pools = [
            listed("claude-code", "shared-pool", Some("/home/u/.claude")),
            listed("codex", "shared-pool", Some("/home/u/.codex")),
        ];
        let mut ledger = Ledger::new();
        let line = request_line("w-1", "claude-code");
        let granted = decide_and_apply(&mut ledger, &line, T1, &pools);
        let expected = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0001","pool":"shared-pool","#,
            r#""pool_sha256":null,"profile":"/home/u/.claude","#,
            r#""at":"2026-12-08T05:00:00Z","as_of":null}"#,
        );
        assert_eq!(granted, expected);
        let close = close_line("g-0001", limited(Some(T3)));
        let closed = decide_and_apply(&mut ledger, &close, T2, &pools);
        let expected = concat!(
            r#"{"protocol":1,"type":"closed","grant":"g-0001","#,
            r#""at":"2026-12-08T05:10:00Z"}"#,
        );
        assert_eq!(closed, expected);
        let line = request_line("w-2", "claude-code");
        let waited = ledger.decide(line.as_bytes(), ts(T2), &pools);
        let expected = concat!(
            r#"{"protocol":1,"type":"wait","work":"w-2","until":"2026-12-08T05:20:00Z","#,
            r#""reason":"pools-busy","at":"2026-12-08T05:10:00Z","as_of":null}"#,
        );
        assert_eq!(waited.line(), expected);
        let line = request_line("w-3", "codex");
        let granted = ledger.decide(line.as_bytes(), ts(T2), &pools);
        let expected = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-3","grant":"g-0002","pool":"shared-pool","#,
            r#""pool_sha256":null,"profile":"/home/u/.codex","#,
            r#""at":"2026-12-08T05:10:00Z","as_of":null}"#,
        );
        assert_eq!(granted.line(), expected);
    }

    #[test]
    fn the_ledger_keeps_4096_closed_grants() {
        let evict = [listed("claude-code", "p-evict", None)];
        let mut ledger = Ledger::new();
        let keep = request_line("w-keep", "claude");
        let granted = decide_and_apply(&mut ledger, &keep, T1, &evict);
        let expected = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-keep","grant":"g-0001","pool":null,"#,
            r#""pool_sha256":null,"profile":null,"at":"2026-12-08T05:00:00Z","as_of":null}"#,
        );
        assert_eq!(granted, expected);
        let named = Request {
            session: Some(Name::of("s-evict")),
            ..request("w-evict", "claude-code")
        };
        let granted = decide_and_apply(&mut ledger, &named.render(), T1, &evict);
        let expected = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-evict","grant":"g-0002","pool":"p-evict","#,
            r#""pool_sha256":null,"profile":null,"at":"2026-12-08T05:00:00Z","as_of":null}"#,
        );
        assert_eq!(granted, expected);
        let far = T1 + 10 * 365 * 86_400;
        let evicted = close_line("g-0002", limited(Some(far)));
        let closed = decide_and_apply(&mut ledger, &evicted, T2, &evict);
        let expected = concat!(
            r#"{"protocol":1,"type":"closed","grant":"g-0002","#,
            r#""at":"2026-12-08T05:10:00Z"}"#,
        );
        assert_eq!(closed, expected);
        let kept = close_line("g-0001", Outcome::Held);
        let closed = decide_and_apply(&mut ledger, &kept, T2 + 60, &evict);
        let kept_line = concat!(
            r#"{"protocol":1,"type":"closed","grant":"g-0001","#,
            r#""at":"2026-12-08T05:11:00Z"}"#,
        );
        assert_eq!(closed, kept_line);
        for seq in 3..=4_097 {
            open_unbound(&mut ledger, seq, T3);
            close_held(&mut ledger, seq, T3);
        }
        let denied = ledger.decide(evicted.as_bytes(), ts(T3), &evict);
        let expected = concat!(
            r#"{"protocol":1,"type":"deny","work":null,"reason":"unknown-grant","#,
            r#""at":"2026-12-08T05:20:00Z","as_of":null}"#,
        );
        assert_eq!(denied.line(), expected);
        let repeated = ledger.decide(kept.as_bytes(), ts(T3), &evict);
        assert_eq!(repeated.line(), kept_line);
        let line = request_line("w-new", "claude");
        let asked = ledger.decide(line.as_bytes(), ts(T3), &evict);
        let expected = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-new","grant":"g-4098","pool":null,"#,
            r#""pool_sha256":null,"profile":null,"at":"2026-12-08T05:20:00Z","as_of":null}"#,
        );
        assert_eq!(asked.line(), expected);
        let line = request_line("w-after", "claude-code");
        let asked = ledger.decide(line.as_bytes(), ts(T3), &evict);
        let expected = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-after","grant":"g-4098","pool":"p-evict","#,
            r#""pool_sha256":null,"profile":null,"at":"2026-12-08T05:20:00Z","as_of":null}"#,
        );
        assert_eq!(asked.line(), expected);
        let pools = [
            listed("claude-code", "p-other", None),
            listed("claude-code", "p-evict", None),
        ];
        let again = Request {
            work: tok("w-session"),
            ..named
        };
        let line = again.render();
        let asked = ledger.decide(line.as_bytes(), ts(T3), &pools);
        let expected = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-session","grant":"g-4098","#,
            r#""pool":"p-other","pool_sha256":null,"profile":null,"#,
            r#""at":"2026-12-08T05:20:00Z","as_of":null}"#,
        );
        assert_eq!(asked.line(), expected);
    }

    #[test]
    fn a_full_ledger_denies_a_new_work() {
        let pools = [listed("claude-code", "pool-a", None)];
        let mut ledger = Ledger::new();
        for seq in 1..=4_096 {
            open_unbound(&mut ledger, seq, T1);
        }
        let line = request_line("w-full", "claude");
        let denied = ledger.decide(line.as_bytes(), ts(T2), &pools);
        let expected = concat!(
            r#"{"protocol":1,"type":"deny","work":"w-full","reason":"grants-full","#,
            r#""at":"2026-12-08T05:10:00Z","as_of":null}"#,
        );
        assert_eq!(denied.line(), expected);
        let repeat = request_line("w-4096", "claude");
        let repeated = ledger.decide(repeat.as_bytes(), ts(T2), &pools);
        let expected = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-4096","grant":"g-4096","pool":null,"#,
            r#""pool_sha256":null,"profile":null,"at":"2026-12-08T05:00:00Z","as_of":null}"#,
        );
        assert_eq!(repeated.line(), expected);
        let grant = Grant {
            work: tok("w-full"),
            grant: tok("g-4097"),
            binding: None,
            at: ts(T2),
            as_of: None,
        };
        let record = Record::Asked {
            request: request("w-full", "claude"),
            answer: Answer::Grant(grant),
        };
        let before = ledger.clone();
        assert_eq!(ledger.apply(&record), Err(Unfollowed));
        assert_eq!(ledger, before);
        let close = close_line("g-0001", Outcome::Held);
        let closed = decide_and_apply(&mut ledger, &close, T2, &pools);
        let expected = concat!(
            r#"{"protocol":1,"type":"closed","grant":"g-0001","#,
            r#""at":"2026-12-08T05:10:00Z"}"#,
        );
        assert_eq!(closed, expected);
        let granted = ledger.decide(line.as_bytes(), ts(T2), &pools);
        let expected = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-full","grant":"g-4097","pool":null,"#,
            r#""pool_sha256":null,"profile":null,"at":"2026-12-08T05:10:00Z","as_of":null}"#,
        );
        assert_eq!(granted.line(), expected);
        let busy = Request {
            session: Some(Name::of("s-busy")),
            ..request("w-busy", "claude-code")
        };
        let granted = decide_and_apply(&mut ledger, &busy.render(), T2, &pools);
        let expected = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-busy","grant":"g-4097","pool":"pool-a","#,
            r#""pool_sha256":null,"profile":null,"at":"2026-12-08T05:10:00Z","as_of":null}"#,
        );
        assert_eq!(granted, expected);
        let far = T1 + 10 * 365 * 86_400;
        let close = close_line("g-4097", limited(Some(far)));
        let closed = decide_and_apply(&mut ledger, &close, T2, &pools);
        let expected = concat!(
            r#"{"protocol":1,"type":"closed","grant":"g-4097","#,
            r#""at":"2026-12-08T05:10:00Z"}"#,
        );
        assert_eq!(closed, expected);
        let plain = request("w-next", "claude-code");
        let named = Request {
            session: Some(Name::of("s-busy")),
            ..plain.clone()
        };
        let plain_line = plain.render();
        let named_line = named.render();
        let waited = ledger.decide(plain_line.as_bytes(), ts(T3), &pools);
        let expected = concat!(
            r#"{"protocol":1,"type":"wait","work":"w-next","until":"2036-12-05T05:00:00Z","#,
            r#""reason":"pools-busy","at":"2026-12-08T05:20:00Z","as_of":null}"#,
        );
        assert_eq!(waited.line(), expected);
        let waited = ledger.decide(named_line.as_bytes(), ts(T3), &pools);
        let expected = concat!(
            r#"{"protocol":1,"type":"wait","work":"w-next","until":"2036-12-05T05:00:00Z","#,
            r#""reason":"session-pool-busy","at":"2026-12-08T05:20:00Z","as_of":null}"#,
        );
        assert_eq!(waited.line(), expected);
        open_unbound(&mut ledger, 4_098, T3);
        let expected = concat!(
            r#"{"protocol":1,"type":"deny","work":"w-next","reason":"grants-full","#,
            r#""at":"2026-12-08T05:20:00Z","as_of":null}"#,
        );
        for line in [plain_line, named_line] {
            let denied = ledger.decide(line.as_bytes(), ts(T3), &pools);
            assert_eq!(denied.line(), expected, "{line}");
        }
    }

    #[test]
    fn a_session_named_before_keeps_its_pool() {
        let pool_a = listed("claude", "pool-a", Some("/home/u/.claude-a"));
        let pool_b = listed("claude", "pool-b", Some("/home/u/.claude-b"));
        let b_first = [pool_b.clone(), pool_a.clone()];
        let pools = [pool_a, pool_b];
        let named = Request {
            session: Some(Name::of("s-1")),
            ..request("w-1", "claude")
        };
        let mut ledger = Ledger::new();
        let granted = decide_and_apply(&mut ledger, &named.render(), T1, &b_first);
        let expected = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0001","pool":"pool-b","#,
            r#""pool_sha256":null,"profile":"/home/u/.claude-b","#,
            r#""at":"2026-12-08T05:00:00Z","as_of":null}"#,
        );
        assert_eq!(granted, expected);
        let close = close_line("g-0001", Outcome::Held);
        let closed = decide_and_apply(&mut ledger, &close, T2, &pools);
        let expected = concat!(
            r#"{"protocol":1,"type":"closed","grant":"g-0001","#,
            r#""at":"2026-12-08T05:10:00Z"}"#,
        );
        assert_eq!(closed, expected);
        let plain = request_line("w-2", "claude");
        let asked = ledger.decide(plain.as_bytes(), ts(T3), &pools);
        let expected = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-2","grant":"g-0002","pool":"pool-a","#,
            r#""pool_sha256":null,"profile":"/home/u/.claude-a","#,
            r#""at":"2026-12-08T05:20:00Z","as_of":null}"#,
        );
        assert_eq!(asked.line(), expected);
        let other = Request {
            work: tok("w-2"),
            ..named
        };
        let line = other.render();
        let asked = ledger.decide(line.as_bytes(), ts(T3), &pools);
        let expected = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-2","grant":"g-0002","pool":"pool-b","#,
            r#""pool_sha256":null,"profile":"/home/u/.claude-b","#,
            r#""at":"2026-12-08T05:20:00Z","as_of":null}"#,
        );
        assert_eq!(asked.line(), expected);
    }

    #[test]
    fn a_session_first_named_takes_its_works_last_pool() {
        let pool_a = listed("claude", "pool-a", Some("/home/u/.claude-a"));
        let pool_b = listed("claude", "pool-b", Some("/home/u/.claude-b"));
        let pools = [pool_a.clone(), pool_b.clone()];
        let b_first = [pool_b, pool_a];
        let named = Request {
            session: Some(Name::of("s-1")),
            ..request("w-2", "claude")
        };
        let mut ledger = Ledger::new();
        let line = request_line("w-1", "claude");
        let granted = decide_and_apply(&mut ledger, &line, T1, &pools);
        let expected = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0001","pool":"pool-a","#,
            r#""pool_sha256":null,"profile":"/home/u/.claude-a","#,
            r#""at":"2026-12-08T05:00:00Z","as_of":null}"#,
        );
        assert_eq!(granted, expected);
        let close = close_line("g-0001", limited(Some(T3)));
        let closed = decide_and_apply(&mut ledger, &close, T2, &pools);
        let expected = concat!(
            r#"{"protocol":1,"type":"closed","grant":"g-0001","#,
            r#""at":"2026-12-08T05:10:00Z"}"#,
        );
        assert_eq!(closed, expected);
        let line = request_line("w-2", "claude");
        let granted = decide_and_apply(&mut ledger, &line, T2, &pools);
        let expected = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-2","grant":"g-0002","pool":"pool-b","#,
            r#""pool_sha256":null,"profile":"/home/u/.claude-b","#,
            r#""at":"2026-12-08T05:10:00Z","as_of":null}"#,
        );
        assert_eq!(granted, expected);
        let close = close_line("g-0002", Outcome::Held);
        let closed = decide_and_apply(&mut ledger, &close, T2 + 60, &pools);
        let expected = concat!(
            r#"{"protocol":1,"type":"closed","grant":"g-0002","#,
            r#""at":"2026-12-08T05:11:00Z"}"#,
        );
        assert_eq!(closed, expected);
        let plain = request_line("w-3", "claude");
        let asked = ledger.decide(plain.as_bytes(), ts(T3), &pools);
        let expected = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-3","grant":"g-0003","pool":"pool-a","#,
            r#""pool_sha256":null,"profile":"/home/u/.claude-a","#,
            r#""at":"2026-12-08T05:20:00Z","as_of":null}"#,
        );
        assert_eq!(asked.line(), expected);
        let line = named.render();
        let asked = ledger.decide(line.as_bytes(), ts(T3), &pools);
        let expected = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-2","grant":"g-0003","pool":"pool-b","#,
            r#""pool_sha256":null,"profile":"/home/u/.claude-b","#,
            r#""at":"2026-12-08T05:20:00Z","as_of":null}"#,
        );
        assert_eq!(asked.line(), expected);
        let mut ledger = Ledger::new();
        for seq in 1..=9_998 {
            open_unbound(&mut ledger, seq, T1);
            close_held(&mut ledger, seq, T1);
        }
        let line = request_line("w-last", "claude");
        let granted = decide_and_apply(&mut ledger, &line, T1, &pools);
        let expected = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-last","grant":"g-9999","#,
            r#""pool":"pool-a","pool_sha256":null,"profile":"/home/u/.claude-a","#,
            r#""at":"2026-12-08T05:00:00Z","as_of":null}"#,
        );
        assert_eq!(granted, expected);
        let close = close_line("g-9999", Outcome::Held);
        let closed = decide_and_apply(&mut ledger, &close, T2, &pools);
        let expected = concat!(
            r#"{"protocol":1,"type":"closed","grant":"g-9999","#,
            r#""at":"2026-12-08T05:10:00Z"}"#,
        );
        assert_eq!(closed, expected);
        let granted = decide_and_apply(&mut ledger, &line, T2, &b_first);
        let expected = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-last","grant":"g-10000","#,
            r#""pool":"pool-b","pool_sha256":null,"profile":"/home/u/.claude-b","#,
            r#""at":"2026-12-08T05:10:00Z","as_of":null}"#,
        );
        assert_eq!(granted, expected);
        let close = close_line("g-10000", Outcome::Held);
        let closed = decide_and_apply(&mut ledger, &close, T2 + 60, &pools);
        let expected = concat!(
            r#"{"protocol":1,"type":"closed","grant":"g-10000","#,
            r#""at":"2026-12-08T05:11:00Z"}"#,
        );
        assert_eq!(closed, expected);
        let last = Request {
            work: tok("w-last"),
            ..named
        };
        let line = last.render();
        let asked = ledger.decide(line.as_bytes(), ts(T3), &pools);
        let expected = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-last","grant":"g-10001","#,
            r#""pool":"pool-b","pool_sha256":null,"profile":"/home/u/.claude-b","#,
            r#""at":"2026-12-08T05:20:00Z","as_of":null}"#,
        );
        assert_eq!(asked.line(), expected);
    }

    #[test]
    fn a_sessions_own_grant_outranks_its_works_later_grant() {
        let pools = [
            listed("claude", "pool-a", Some("/home/u/.claude-a")),
            listed("claude", "pool-b", Some("/home/u/.claude-b")),
        ];
        let named = Request {
            session: Some(Name::of("s-1")),
            ..request("w-1", "claude")
        };
        let named_line = named.render();
        let mut ledger = Ledger::new();
        let granted = decide_and_apply(&mut ledger, &named_line, T1, &pools);
        let expected = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0001","pool":"pool-a","#,
            r#""pool_sha256":null,"profile":"/home/u/.claude-a","#,
            r#""at":"2026-12-08T05:00:00Z","as_of":null}"#,
        );
        assert_eq!(granted, expected);
        let close = close_line("g-0001", limited(Some(T3)));
        let closed = decide_and_apply(&mut ledger, &close, T2, &pools);
        let expected = concat!(
            r#"{"protocol":1,"type":"closed","grant":"g-0001","#,
            r#""at":"2026-12-08T05:10:00Z"}"#,
        );
        assert_eq!(closed, expected);
        let plain = request_line("w-1", "claude");
        let granted = decide_and_apply(&mut ledger, &plain, T2, &pools);
        let expected = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0002","pool":"pool-b","#,
            r#""pool_sha256":null,"profile":"/home/u/.claude-b","#,
            r#""at":"2026-12-08T05:10:00Z","as_of":null}"#,
        );
        assert_eq!(granted, expected);
        let close = close_line("g-0002", Outcome::Held);
        let closed = decide_and_apply(&mut ledger, &close, T2 + 60, &pools);
        let expected = concat!(
            r#"{"protocol":1,"type":"closed","grant":"g-0002","#,
            r#""at":"2026-12-08T05:11:00Z"}"#,
        );
        assert_eq!(closed, expected);
        let waited = ledger.decide(named_line.as_bytes(), ts(T2 + 120), &pools);
        let expected = concat!(
            r#"{"protocol":1,"type":"wait","work":"w-1","until":"2026-12-08T05:20:00Z","#,
            r#""reason":"session-pool-busy","at":"2026-12-08T05:12:00Z","as_of":null}"#,
        );
        assert_eq!(waited.line(), expected);
        let asked = ledger.decide(named_line.as_bytes(), ts(T3), &pools);
        let expected = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0003","pool":"pool-a","#,
            r#""pool_sha256":null,"profile":"/home/u/.claude-a","#,
            r#""at":"2026-12-08T05:20:00Z","as_of":null}"#,
        );
        assert_eq!(asked.line(), expected);
    }

    #[test]
    fn a_session_whose_pool_is_limited_waits_for_that_pool() {
        let pools = [
            listed("claude", "pool-a", Some("/home/u/.claude-a")),
            listed("claude", "pool-b", Some("/home/u/.claude-b")),
        ];
        let reset = T1 + 3_600;
        let named = Request {
            session: Some(Name::of("s-1")),
            ..request("w-1", "claude")
        };
        let mut ledger = Ledger::new();
        let granted = decide_and_apply(&mut ledger, &named.render(), T1, &pools);
        let expected = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0001","pool":"pool-a","#,
            r#""pool_sha256":null,"profile":"/home/u/.claude-a","#,
            r#""at":"2026-12-08T05:00:00Z","as_of":null}"#,
        );
        assert_eq!(granted, expected);
        let close = close_line("g-0001", limited(Some(reset)));
        let closed = decide_and_apply(&mut ledger, &close, T2, &pools);
        let expected = concat!(
            r#"{"protocol":1,"type":"closed","grant":"g-0001","#,
            r#""at":"2026-12-08T05:10:00Z"}"#,
        );
        assert_eq!(closed, expected);
        let plain = request_line("w-2", "claude");
        let asked = ledger.decide(plain.as_bytes(), ts(T3), &pools);
        let expected = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-2","grant":"g-0002","pool":"pool-b","#,
            r#""pool_sha256":null,"profile":"/home/u/.claude-b","#,
            r#""at":"2026-12-08T05:20:00Z","as_of":null}"#,
        );
        assert_eq!(asked.line(), expected);
        let again = Request {
            work: tok("w-2"),
            ..named
        };
        let line = again.render();
        let waited = ledger.decide(line.as_bytes(), ts(T3), &pools);
        let expected = concat!(
            r#"{"protocol":1,"type":"wait","work":"w-2","until":"2026-12-08T06:00:00Z","#,
            r#""reason":"session-pool-busy","at":"2026-12-08T05:20:00Z","as_of":null}"#,
        );
        assert_eq!(waited.line(), expected);
        let asked = ledger.decide(line.as_bytes(), ts(reset), &pools);
        let expected = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-2","grant":"g-0002","pool":"pool-a","#,
            r#""pool_sha256":null,"profile":"/home/u/.claude-a","#,
            r#""at":"2026-12-08T06:00:00Z","as_of":null}"#,
        );
        assert_eq!(asked.line(), expected);
    }

    #[test]
    fn a_grant_closed_not_started_places_no_session() {
        let pool_a = listed("claude", "pool-a", Some("/home/u/.claude-a"));
        let pool_b = listed("claude", "pool-b", Some("/home/u/.claude-b"));
        let pool_c = listed("claude", "pool-c", Some("/home/u/.claude-c"));
        let a_first = [pool_a.clone(), pool_b.clone()];
        let b_first = [pool_b.clone(), pool_a.clone()];
        let c_first = [pool_c, pool_a, pool_b];
        let named = Request {
            session: Some(Name::of("s-1")),
            ..request("w-1", "claude")
        };
        let named_line = named.render();
        let mut ledger = Ledger::new();
        let granted = decide_and_apply(&mut ledger, &named_line, T1, &b_first);
        let expected = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0001","pool":"pool-b","#,
            r#""pool_sha256":null,"profile":"/home/u/.claude-b","#,
            r#""at":"2026-12-08T05:00:00Z","as_of":null}"#,
        );
        assert_eq!(granted, expected);
        let close = close_line("g-0001", Outcome::NotStarted);
        let closed = decide_and_apply(&mut ledger, &close, T2, &a_first);
        let expected = concat!(
            r#"{"protocol":1,"type":"closed","grant":"g-0001","#,
            r#""at":"2026-12-08T05:10:00Z"}"#,
        );
        assert_eq!(closed, expected);
        let other = Request {
            work: tok("w-2"),
            ..named
        };
        let line = other.render();
        let asked = ledger.decide(line.as_bytes(), ts(T3), &a_first);
        let expected = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-2","grant":"g-0002","pool":"pool-a","#,
            r#""pool_sha256":null,"profile":"/home/u/.claude-a","#,
            r#""at":"2026-12-08T05:20:00Z","as_of":null}"#,
        );
        assert_eq!(asked.line(), expected);
        let mut ledger = Ledger::new();
        let line = request_line("w-1", "claude");
        let granted = decide_and_apply(&mut ledger, &line, T1, &a_first);
        let expected = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0001","pool":"pool-a","#,
            r#""pool_sha256":null,"profile":"/home/u/.claude-a","#,
            r#""at":"2026-12-08T05:00:00Z","as_of":null}"#,
        );
        assert_eq!(granted, expected);
        let close = close_line("g-0001", Outcome::Held);
        let closed = decide_and_apply(&mut ledger, &close, T2, &a_first);
        let expected = concat!(
            r#"{"protocol":1,"type":"closed","grant":"g-0001","#,
            r#""at":"2026-12-08T05:10:00Z"}"#,
        );
        assert_eq!(closed, expected);
        let granted = decide_and_apply(&mut ledger, &line, T2, &b_first);
        let expected = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0002","pool":"pool-b","#,
            r#""pool_sha256":null,"profile":"/home/u/.claude-b","#,
            r#""at":"2026-12-08T05:10:00Z","as_of":null}"#,
        );
        assert_eq!(granted, expected);
        let close = close_line("g-0002", Outcome::NotStarted);
        let closed = decide_and_apply(&mut ledger, &close, T2 + 60, &b_first);
        let expected = concat!(
            r#"{"protocol":1,"type":"closed","grant":"g-0002","#,
            r#""at":"2026-12-08T05:11:00Z"}"#,
        );
        assert_eq!(closed, expected);
        let unstarted = request_line("w-2", "claude");
        let granted = decide_and_apply(&mut ledger, &unstarted, T2 + 60, &b_first);
        let expected = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-2","grant":"g-0003","pool":"pool-b","#,
            r#""pool_sha256":null,"profile":"/home/u/.claude-b","#,
            r#""at":"2026-12-08T05:11:00Z","as_of":null}"#,
        );
        assert_eq!(granted, expected);
        let close = close_line("g-0003", Outcome::NotStarted);
        let closed = decide_and_apply(&mut ledger, &close, T2 + 120, &b_first);
        let expected = concat!(
            r#"{"protocol":1,"type":"closed","grant":"g-0003","#,
            r#""at":"2026-12-08T05:12:00Z"}"#,
        );
        assert_eq!(closed, expected);
        let asked = ledger.decide(named_line.as_bytes(), ts(T3), &c_first);
        let expected = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0004","pool":"pool-a","#,
            r#""pool_sha256":null,"profile":"/home/u/.claude-a","#,
            r#""at":"2026-12-08T05:20:00Z","as_of":null}"#,
        );
        assert_eq!(asked.line(), expected);
        let fresh = Request {
            session: Some(Name::of("s-2")),
            ..request("w-2", "claude")
        };
        let line = fresh.render();
        let asked = ledger.decide(line.as_bytes(), ts(T3), &c_first);
        let expected = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-2","grant":"g-0004","pool":"pool-c","#,
            r#""pool_sha256":null,"profile":"/home/u/.claude-c","#,
            r#""at":"2026-12-08T05:20:00Z","as_of":null}"#,
        );
        assert_eq!(asked.line(), expected);
    }

    #[test]
    fn a_session_whose_pool_is_not_listed_is_denied() {
        let pool_a = listed("claude", "pool-a", Some("/home/u/.claude-a"));
        let pool_b = listed("claude", "pool-b", Some("/home/u/.claude-b"));
        let only_b = [pool_b.clone()];
        let other_agent = [
            listed("codex", "pool-a", Some("/home/u/.claude-a")),
            pool_b.clone(),
        ];
        let other_profile = [
            listed("claude", "pool-a", Some("/home/u/.claude-other")),
            pool_b.clone(),
        ];
        let no_profile = [listed("claude", "pool-a", None), pool_b.clone()];
        let placed = [pool_a, pool_b];
        let named = Request {
            session: Some(Name::of("s-1")),
            ..request("w-1", "claude")
        };
        let named_line = named.render();
        let other = Request {
            work: tok("w-2"),
            ..named
        };
        let line = other.render();
        let close = close_line("g-0001", Outcome::Held);
        let closed_line = concat!(
            r#"{"protocol":1,"type":"closed","grant":"g-0001","#,
            r#""at":"2026-12-08T05:10:00Z"}"#,
        );
        let gone = concat!(
            r#"{"protocol":1,"type":"deny","work":"w-2","reason":"session-pool-gone","#,
            r#""at":"2026-12-08T05:20:00Z","as_of":null}"#,
        );
        let mut ledger = Ledger::new();
        let granted = decide_and_apply(&mut ledger, &named_line, T1, &placed);
        let expected = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0001","pool":"pool-a","#,
            r#""pool_sha256":null,"profile":"/home/u/.claude-a","#,
            r#""at":"2026-12-08T05:00:00Z","as_of":null}"#,
        );
        assert_eq!(granted, expected);
        let closed = decide_and_apply(&mut ledger, &close, T2, &placed);
        assert_eq!(closed, closed_line);
        let lists: [&[Listed]; 4] = [&only_b, &other_agent, &other_profile, &no_profile];
        for pools in lists {
            let denied = ledger.decide(line.as_bytes(), ts(T3), pools);
            assert_eq!(denied.line(), gone, "{pools:?}");
        }
        let mut ledger = Ledger::new();
        let granted = decide_and_apply(&mut ledger, &named_line, T1, &no_profile);
        let expected = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0001","pool":"pool-a","#,
            r#""pool_sha256":null,"profile":null,"at":"2026-12-08T05:00:00Z","as_of":null}"#,
        );
        assert_eq!(granted, expected);
        let closed = decide_and_apply(&mut ledger, &close, T2, &no_profile);
        assert_eq!(closed, closed_line);
        let denied = ledger.decide(line.as_bytes(), ts(T3), &placed);
        assert_eq!(denied.line(), gone);
    }

    #[test]
    fn an_unseen_session_of_an_unseen_work_gets_the_ordinary_rule() {
        let pools = [
            listed("codex", "pool-x", Some("/home/u/.codex-x")),
            listed("claude", "pool-a", Some("/home/u/.claude-a")),
            listed("claude", "pool-b", Some("/home/u/.claude-b")),
        ];
        let named = Request {
            session: Some(Name::of("s-1")),
            ..request("w-1", "claude")
        };
        let mut ledger = Ledger::new();
        let granted = decide_and_apply(&mut ledger, &named.render(), T1, &pools);
        let expected = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0001","pool":"pool-a","#,
            r#""pool_sha256":null,"profile":"/home/u/.claude-a","#,
            r#""at":"2026-12-08T05:00:00Z","as_of":null}"#,
        );
        assert_eq!(granted, expected);
    }

    #[test]
    fn a_session_is_one_agents() {
        let pool_a = listed("claude", "pool-a", Some("/home/u/.claude-a"));
        let pool_b = listed("claude", "pool-b", Some("/home/u/.claude-b"));
        let a_first = [pool_a.clone(), pool_b.clone()];
        let b_first = [pool_b, pool_a];
        let codex = [
            listed("codex", "pool-x", Some("/home/u/.codex-x")),
            listed("codex", "pool-b", Some("/home/u/.codex-b")),
        ];
        let on_b = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0001","pool":"pool-b","#,
            r#""pool_sha256":null,"profile":"/home/u/.claude-b","#,
            r#""at":"2026-12-08T05:00:00Z","as_of":null}"#,
        );
        let closed_line = concat!(
            r#"{"protocol":1,"type":"closed","grant":"g-0001","#,
            r#""at":"2026-12-08T05:10:00Z"}"#,
        );
        let close = close_line("g-0001", Outcome::Held);
        let place = |session: Name| {
            let named = Request {
                session: Some(session),
                ..request("w-1", "claude")
            };
            let mut ledger = Ledger::new();
            let granted = decide_and_apply(&mut ledger, &named.render(), T1, &b_first);
            assert_eq!(granted, on_b);
            let closed = decide_and_apply(&mut ledger, &close, T2, &b_first);
            assert_eq!(closed, closed_line);
            ledger
        };
        let ledger = place(Name::of("sess-1"));
        let other = Request {
            session: Some(Name::of("sess-1")),
            ..request("w-2", "codex")
        };
        let line = other.render();
        let asked = ledger.decide(line.as_bytes(), ts(T3), &codex);
        let expected = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-2","grant":"g-0002","pool":"pool-x","#,
            r#""pool_sha256":null,"profile":"/home/u/.codex-x","#,
            r#""at":"2026-12-08T05:20:00Z","as_of":null}"#,
        );
        assert_eq!(asked.line(), expected);
        let first = Name::from_sha256(&"1".repeat(64)).expect("a digest");
        let second = Name::from_sha256(&"2".repeat(64)).expect("a digest");
        let ledger = place(first);
        let other = Request {
            session: Some(second),
            ..request("w-2", "claude")
        };
        let line = other.render();
        let asked = ledger.decide(line.as_bytes(), ts(T3), &a_first);
        let expected = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-2","grant":"g-0002","pool":"pool-a","#,
            r#""pool_sha256":null,"profile":"/home/u/.claude-a","#,
            r#""at":"2026-12-08T05:20:00Z","as_of":null}"#,
        );
        assert_eq!(asked.line(), expected);
        let text = Name::of("sess-mixed");
        let digest = Name::from_sha256(&text.sha256()).expect("a digest");
        let ledger = place(text);
        let other = Request {
            session: Some(digest),
            ..request("w-2", "claude")
        };
        let line = other.render();
        let asked = ledger.decide(line.as_bytes(), ts(T3), &a_first);
        let expected = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-2","grant":"g-0002","pool":"pool-b","#,
            r#""pool_sha256":null,"profile":"/home/u/.claude-b","#,
            r#""at":"2026-12-08T05:20:00Z","as_of":null}"#,
        );
        assert_eq!(asked.line(), expected);
    }

    #[test]
    fn a_works_session_fallback_is_one_agents() {
        let claude_a = listed("claude", "pool-a", Some("/home/u/.claude-a"));
        let codex_x = listed("codex", "pool-x", Some("/home/u/.codex-x"));
        let mixed = [claude_a, codex_x.clone()];
        let codex_with_a = [
            codex_x,
            listed("codex", "pool-a", Some("/home/u/.claude-a")),
        ];
        let mut ledger = Ledger::new();
        let line = request_line("w-1", "claude");
        let granted = decide_and_apply(&mut ledger, &line, T1, &mixed);
        let expected = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0001","pool":"pool-a","#,
            r#""pool_sha256":null,"profile":"/home/u/.claude-a","#,
            r#""at":"2026-12-08T05:00:00Z","as_of":null}"#,
        );
        assert_eq!(granted, expected);
        let close = close_line("g-0001", Outcome::Held);
        let closed = decide_and_apply(&mut ledger, &close, T2, &mixed);
        let expected = concat!(
            r#"{"protocol":1,"type":"closed","grant":"g-0001","#,
            r#""at":"2026-12-08T05:10:00Z"}"#,
        );
        assert_eq!(closed, expected);
        let named = Request {
            session: Some(Name::of("s-1")),
            ..request("w-1", "codex")
        };
        let line = named.render();
        let expected = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0002","pool":"pool-x","#,
            r#""pool_sha256":null,"profile":"/home/u/.codex-x","#,
            r#""at":"2026-12-08T05:20:00Z","as_of":null}"#,
        );
        for pools in [&mixed, &codex_with_a] {
            let asked = ledger.decide(line.as_bytes(), ts(T3), pools);
            assert_eq!(asked.line(), expected, "{pools:?}");
        }
    }

    #[test]
    fn a_session_on_the_default_login_stays_there() {
        let pools = [listed("claude", "pool-a", Some("/home/u/.claude-a"))];
        let named = Request {
            session: Some(Name::of("s-1")),
            ..request("w-1", "claude")
        };
        let mut ledger = Ledger::new();
        let line = request_line("w-1", "claude");
        let granted = decide_and_apply(&mut ledger, &line, T1, &[]);
        let expected = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0001","pool":null,"#,
            r#""pool_sha256":null,"profile":null,"at":"2026-12-08T05:00:00Z","as_of":null}"#,
        );
        assert_eq!(granted, expected);
        let close = close_line("g-0001", Outcome::Held);
        let closed = decide_and_apply(&mut ledger, &close, T2, &[]);
        let expected = concat!(
            r#"{"protocol":1,"type":"closed","grant":"g-0001","#,
            r#""at":"2026-12-08T05:10:00Z"}"#,
        );
        assert_eq!(closed, expected);
        let granted = decide_and_apply(&mut ledger, &named.render(), T3, &pools);
        let expected = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0002","pool":null,"#,
            r#""pool_sha256":null,"profile":null,"at":"2026-12-08T05:20:00Z","as_of":null}"#,
        );
        assert_eq!(granted, expected);
        let close = close_line("g-0002", Outcome::Held);
        let closed = decide_and_apply(&mut ledger, &close, T3 + 60, &pools);
        let expected = concat!(
            r#"{"protocol":1,"type":"closed","grant":"g-0002","#,
            r#""at":"2026-12-08T05:21:00Z"}"#,
        );
        assert_eq!(closed, expected);
        let plain = request_line("w-2", "claude");
        let asked = ledger.decide(plain.as_bytes(), ts(T3 + 120), &pools);
        let expected = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-2","grant":"g-0003","pool":"pool-a","#,
            r#""pool_sha256":null,"profile":"/home/u/.claude-a","#,
            r#""at":"2026-12-08T05:22:00Z","as_of":null}"#,
        );
        assert_eq!(asked.line(), expected);
        let other = Request {
            work: tok("w-2"),
            ..named
        };
        let line = other.render();
        let asked = ledger.decide(line.as_bytes(), ts(T3 + 120), &pools);
        let expected = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-2","grant":"g-0003","pool":null,"#,
            r#""pool_sha256":null,"profile":null,"at":"2026-12-08T05:22:00Z","as_of":null}"#,
        );
        assert_eq!(asked.line(), expected);
    }

    #[test]
    fn a_repeated_close_is_answered_with_the_first_closed() {
        let mut ledger = Ledger::new();
        let line = request_line("w-1", "claude");
        let granted = decide_and_apply(&mut ledger, &line, T1, &[]);
        let expected = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0001","pool":null,"#,
            r#""pool_sha256":null,"profile":null,"at":"2026-12-08T05:00:00Z","as_of":null}"#,
        );
        assert_eq!(granted, expected);
        let close = Close {
            grant: tok("g-0001"),
            outcome: limited(Some(T3)),
            cost: UsdMicros::new(1_250_000),
        };
        let close = close.render();
        let closed = decide_and_apply(&mut ledger, &close, T1, &[]);
        let expected = concat!(
            r#"{"protocol":1,"type":"closed","grant":"g-0001","#,
            r#""at":"2026-12-08T05:00:00Z"}"#,
        );
        assert_eq!(closed, expected);
        let repeated = ledger.decide(close.as_bytes(), ts(T2), &[]);
        assert_eq!(repeated.line(), expected);
    }

    #[test]
    fn a_close_that_differs_is_closed_otherwise_and_changes_nothing() {
        let mut ledger = Ledger::new();
        let line = request_line("w-1", "claude");
        let granted = decide_and_apply(&mut ledger, &line, T1, &[]);
        let expected = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0001","pool":null,"#,
            r#""pool_sha256":null,"profile":null,"at":"2026-12-08T05:00:00Z","as_of":null}"#,
        );
        assert_eq!(granted, expected);
        let first = Close {
            grant: tok("g-0001"),
            outcome: limited(Some(T3)),
            cost: None,
        };
        let close = first.render();
        let closed = decide_and_apply(&mut ledger, &close, T2, &[]);
        let expected = concat!(
            r#"{"protocol":1,"type":"closed","grant":"g-0001","#,
            r#""at":"2026-12-08T05:10:00Z"}"#,
        );
        assert_eq!(closed, expected);
        let differing = [
            Close {
                outcome: Outcome::Held,
                ..first.clone()
            },
            Close {
                cost: UsdMicros::new(0),
                ..first.clone()
            },
            Close {
                outcome: limited(Some(T3 + 3_600)),
                ..first.clone()
            },
            Close {
                outcome: limited(None),
                ..first
            },
        ];
        let before = ledger.clone();
        let expected = concat!(
            r#"{"protocol":1,"type":"deny","work":null,"reason":"closed-otherwise","#,
            r#""at":"2026-12-08T05:20:00Z","as_of":null}"#,
        );
        for differs in differing {
            let line = differs.render();
            let record = ledger.decide(line.as_bytes(), ts(T3), &[]);
            assert_eq!(record.line(), expected, "{line}");
            assert_eq!(ledger.apply(&record), Ok(()), "{line}");
            assert_eq!(ledger, before, "{line}");
        }
    }

    #[test]
    fn a_close_of_a_grant_never_given_is_unknown_grant() {
        let close = close_line("g-9999", Outcome::Held);
        let unknown = concat!(
            r#"{"protocol":1,"type":"deny","work":null,"reason":"unknown-grant","#,
            r#""at":"2026-12-08T05:20:00Z","as_of":null}"#,
        );
        let empty = Ledger::new();
        let denied = empty.decide(close.as_bytes(), ts(T3), &[]);
        assert_eq!(denied.line(), unknown);
        let mut ledger = Ledger::new();
        let line = request_line("w-1", "claude");
        let granted = decide_and_apply(&mut ledger, &line, T1, &[]);
        let expected = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0001","pool":null,"#,
            r#""pool_sha256":null,"profile":null,"at":"2026-12-08T05:00:00Z","as_of":null}"#,
        );
        assert_eq!(granted, expected);
        let line = request_line("w-2", "claude");
        let granted = decide_and_apply(&mut ledger, &line, T1, &[]);
        let expected = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-2","grant":"g-0002","pool":null,"#,
            r#""pool_sha256":null,"profile":null,"at":"2026-12-08T05:00:00Z","as_of":null}"#,
        );
        assert_eq!(granted, expected);
        let first = close_line("g-0001", Outcome::Held);
        let closed = decide_and_apply(&mut ledger, &first, T2, &[]);
        let expected = concat!(
            r#"{"protocol":1,"type":"closed","grant":"g-0001","#,
            r#""at":"2026-12-08T05:10:00Z"}"#,
        );
        assert_eq!(closed, expected);
        let denied = ledger.decide(close.as_bytes(), ts(T3), &[]);
        assert_eq!(denied.line(), unknown);
    }

    #[test]
    fn a_closes_deny_names_no_work() {
        let mut ledger = Ledger::new();
        let line = request_line("w-1", "claude");
        let granted = decide_and_apply(&mut ledger, &line, T1, &[]);
        let expected = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0001","pool":null,"#,
            r#""pool_sha256":null,"profile":null,"at":"2026-12-08T05:00:00Z","as_of":null}"#,
        );
        assert_eq!(granted, expected);
        let close = close_line("g-0001", Outcome::Held);
        let closed = decide_and_apply(&mut ledger, &close, T2, &[]);
        let expected = concat!(
            r#"{"protocol":1,"type":"closed","grant":"g-0001","#,
            r#""at":"2026-12-08T05:10:00Z"}"#,
        );
        assert_eq!(closed, expected);
        let differs = close_line("g-0001", Outcome::NotHeld);
        let never_given = close_line("g-9999", Outcome::Held);
        let otherwise = concat!(
            r#"{"protocol":1,"type":"deny","work":null,"reason":"closed-otherwise","#,
            r#""at":"2026-12-08T05:20:00Z","as_of":null}"#,
        );
        let unknown = concat!(
            r#"{"protocol":1,"type":"deny","work":null,"reason":"unknown-grant","#,
            r#""at":"2026-12-08T05:20:00Z","as_of":null}"#,
        );
        let denies = [
            (differs, "closed-otherwise", otherwise),
            (never_given, "unknown-grant", unknown),
        ];
        for (close, reason, expected) in denies {
            let record = ledger.decide(close.as_bytes(), ts(T3), &[]);
            let line = record.line();
            assert!(line.contains(r#""work":null"#), "{line}");
            assert_eq!(line, expected);
            let deny = CloseDeny {
                reason: tok(reason),
                at: ts(T3),
                as_of: None,
            };
            let parsed = parse_close_answer(line.as_bytes());
            assert_eq!(parsed, Ok(CloseAnswer::Deny(deny)), "{line}");
        }
    }

    #[test]
    fn state_rebuilt_from_records_is_the_state_that_wrote_them() {
        let pools = [listed("claude", "pool-a", Some("/home/u/.claude-a"))];
        let mut live = Ledger::new();
        let mut history = Vec::new();
        let line = request_line("w-1", "claude");
        let granted = step_and_replay(&mut live, &mut history, &line, T1, &pools);
        let grant = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0001","pool":"pool-a","#,
            r#""pool_sha256":null,"profile":"/home/u/.claude-a","#,
            r#""at":"2026-12-08T05:00:00Z","as_of":null}"#,
        );
        assert_eq!(granted, grant);
        let repeated = step_and_replay(&mut live, &mut history, &line, T1 + 60, &pools);
        assert_eq!(repeated, grant);
        let differs = Request {
            class: tok("review"),
            ..request("w-1", "claude")
        };
        let line = differs.render();
        let denied = step_and_replay(&mut live, &mut history, &line, T1 + 120, &pools);
        let expected = concat!(
            r#"{"protocol":1,"type":"deny","work":"w-1","reason":"work-open","#,
            r#""at":"2026-12-08T05:02:00Z","as_of":null}"#,
        );
        assert_eq!(denied, expected);
        let version = r#"{"protocol":2,"type":"request"}"#;
        let refused = step_and_replay(&mut live, &mut history, version, T1 + 180, &pools);
        let expected = concat!(
            r#"{"protocol":1,"type":"deny","work":null,"reason":"unsupported-version","#,
            r#""at":"2026-12-08T05:03:00Z","as_of":null}"#,
        );
        assert_eq!(refused, expected);
        let close = close_line("g-0001", limited(Some(T3)));
        let closed = step_and_replay(&mut live, &mut history, &close, T2, &pools);
        let closed_line = concat!(
            r#"{"protocol":1,"type":"closed","grant":"g-0001","#,
            r#""at":"2026-12-08T05:10:00Z"}"#,
        );
        assert_eq!(closed, closed_line);
        let replayed = Ledger::replay(&history).expect("the history replays");
        let busy = request_line("w-2", "claude");
        let held = replayed.decide(busy.as_bytes(), ts(T2 + 60), &pools);
        let expected = concat!(
            r#"{"protocol":1,"type":"wait","work":"w-2","until":"2026-12-08T05:20:00Z","#,
            r#""reason":"pools-busy","at":"2026-12-08T05:11:00Z","as_of":null}"#,
        );
        assert_eq!(held.line(), expected);
        let repeated = step_and_replay(&mut live, &mut history, &close, T2 + 120, &pools);
        assert_eq!(repeated, closed_line);
        let otherwise = close_line("g-0001", Outcome::Held);
        let denied = step_and_replay(&mut live, &mut history, &otherwise, T2 + 180, &pools);
        let expected = concat!(
            r#"{"protocol":1,"type":"deny","work":null,"reason":"closed-otherwise","#,
            r#""at":"2026-12-08T05:13:00Z","as_of":null}"#,
        );
        assert_eq!(denied, expected);
        let never = close_line("g-9999", Outcome::Held);
        let denied = step_and_replay(&mut live, &mut history, &never, T2 + 240, &pools);
        let expected = concat!(
            r#"{"protocol":1,"type":"deny","work":null,"reason":"unknown-grant","#,
            r#""at":"2026-12-08T05:14:00Z","as_of":null}"#,
        );
        assert_eq!(denied, expected);
        let waited = step_and_replay(&mut live, &mut history, &busy, T2 + 300, &pools);
        let expected = concat!(
            r#"{"protocol":1,"type":"wait","work":"w-2","until":"2026-12-08T05:20:00Z","#,
            r#""reason":"pools-busy","at":"2026-12-08T05:15:00Z","as_of":null}"#,
        );
        assert_eq!(waited, expected);
        let granted = step_and_replay(&mut live, &mut history, &busy, T3, &pools);
        let expected = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-2","grant":"g-0002","pool":"pool-a","#,
            r#""pool_sha256":null,"profile":"/home/u/.claude-a","#,
            r#""at":"2026-12-08T05:20:00Z","as_of":null}"#,
        );
        assert_eq!(granted, expected);
        assert_eq!(Ledger::replay(&history), Ok(live));
    }

    #[test]
    fn waits_denies_and_refusals_change_nothing() {
        let pools = [listed("claude", "pool-a", Some("/home/u/.claude-a"))];
        let mut ledger = Ledger::new();
        let line = request_line("w-1", "claude");
        let granted = decide_and_apply(&mut ledger, &line, T1, &pools);
        let expected = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0001","pool":"pool-a","#,
            r#""pool_sha256":null,"profile":"/home/u/.claude-a","#,
            r#""at":"2026-12-08T05:00:00Z","as_of":null}"#,
        );
        assert_eq!(granted, expected);
        let line = request_line("w-2", "claude");
        let granted = decide_and_apply(&mut ledger, &line, T1, &pools);
        let expected = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-2","grant":"g-0002","pool":"pool-a","#,
            r#""pool_sha256":null,"profile":"/home/u/.claude-a","#,
            r#""at":"2026-12-08T05:00:00Z","as_of":null}"#,
        );
        assert_eq!(granted, expected);
        let close = close_line("g-0002", limited(Some(T3)));
        let closed = decide_and_apply(&mut ledger, &close, T2, &pools);
        let expected = concat!(
            r#"{"protocol":1,"type":"closed","grant":"g-0002","#,
            r#""at":"2026-12-08T05:10:00Z"}"#,
        );
        assert_eq!(closed, expected);
        let before = ledger.clone();
        let busy = request_line("w-3", "claude");
        let waited = ledger.decide(busy.as_bytes(), ts(T2), &pools);
        let expected = concat!(
            r#"{"protocol":1,"type":"wait","work":"w-3","until":"2026-12-08T05:20:00Z","#,
            r#""reason":"pools-busy","at":"2026-12-08T05:10:00Z","as_of":null}"#,
        );
        assert_eq!(waited.line(), expected);
        let differs = Request {
            class: tok("review"),
            ..request("w-1", "claude")
        };
        let line = differs.render();
        let denied = ledger.decide(line.as_bytes(), ts(T2), &pools);
        let expected = concat!(
            r#"{"protocol":1,"type":"deny","work":"w-1","reason":"work-open","#,
            r#""at":"2026-12-08T05:10:00Z","as_of":null}"#,
        );
        assert_eq!(denied.line(), expected);
        let otherwise = close_line("g-0002", Outcome::Held);
        let close_denied = ledger.decide(otherwise.as_bytes(), ts(T2), &pools);
        let expected = concat!(
            r#"{"protocol":1,"type":"deny","work":null,"reason":"closed-otherwise","#,
            r#""at":"2026-12-08T05:10:00Z","as_of":null}"#,
        );
        assert_eq!(close_denied.line(), expected);
        let version = r#"{"protocol":2,"type":"request"}"#;
        let refused = ledger.decide(version.as_bytes(), ts(T2), &pools);
        let expected = concat!(
            r#"{"protocol":1,"type":"deny","work":null,"reason":"unsupported-version","#,
            r#""at":"2026-12-08T05:10:00Z","as_of":null}"#,
        );
        assert_eq!(refused.line(), expected);
        for record in [waited, denied, close_denied, refused] {
            let line = record.line();
            assert_eq!(ledger.apply(&record), Ok(()), "{line}");
            assert_eq!(ledger, before, "{line}");
        }
        let granted = ledger.decide(busy.as_bytes(), ts(T3), &pools);
        let expected = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-3","grant":"g-0003","pool":"pool-a","#,
            r#""pool_sha256":null,"profile":"/home/u/.claude-a","#,
            r#""at":"2026-12-08T05:20:00Z","as_of":null}"#,
        );
        assert_eq!(granted.line(), expected);
    }

    #[test]
    fn an_exact_repeat_applies_and_changes_nothing() {
        let pools = [listed("claude", "pool-a", Some("/home/u/.claude-a"))];
        let mut ledger = Ledger::new();
        let line = request_line("w-1", "claude");
        let granted = ledger.decide(line.as_bytes(), ts(T1), &pools);
        let expected = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0001","pool":"pool-a","#,
            r#""pool_sha256":null,"profile":"/home/u/.claude-a","#,
            r#""at":"2026-12-08T05:00:00Z","as_of":null}"#,
        );
        assert_eq!(granted.line(), expected);
        assert_eq!(ledger.apply(&granted), Ok(()));
        let before_open = ledger.clone();
        let repeated = ledger.decide(line.as_bytes(), ts(T2), &pools);
        assert_eq!(repeated, granted);
        assert_eq!(repeated.line(), expected);
        assert_eq!(ledger.apply(&repeated), Ok(()));
        assert_eq!(ledger, before_open);
        let close = close_line("g-0001", Outcome::Held);
        let closed = ledger.decide(close.as_bytes(), ts(T2), &pools);
        let expected = concat!(
            r#"{"protocol":1,"type":"closed","grant":"g-0001","#,
            r#""at":"2026-12-08T05:10:00Z"}"#,
        );
        assert_eq!(closed.line(), expected);
        assert_eq!(ledger.apply(&closed), Ok(()));
        let before_closed = ledger.clone();
        let repeated = ledger.decide(close.as_bytes(), ts(T3), &pools);
        assert_eq!(repeated, closed);
        assert_eq!(repeated.line(), expected);
        assert_eq!(ledger.apply(&repeated), Ok(()));
        assert_eq!(ledger, before_closed);
    }

    #[test]
    fn a_grant_decided_before_a_limit_cannot_follow_it() {
        let pools = [listed("claude", "pool-a", Some("/home/u/.claude-a"))];
        let mut ledger = Ledger::new();
        let line = request_line("w-1", "claude");
        let granted = decide_and_apply(&mut ledger, &line, T1, &pools);
        let expected = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0001","pool":"pool-a","#,
            r#""pool_sha256":null,"profile":"/home/u/.claude-a","#,
            r#""at":"2026-12-08T05:00:00Z","as_of":null}"#,
        );
        assert_eq!(granted, expected);
        let second = request_line("w-2", "claude");
        let stale_g2 = ledger.decide(second.as_bytes(), ts(T1), &pools);
        let expected = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-2","grant":"g-0002","pool":"pool-a","#,
            r#""pool_sha256":null,"profile":"/home/u/.claude-a","#,
            r#""at":"2026-12-08T05:00:00Z","as_of":null}"#,
        );
        assert_eq!(stale_g2.line(), expected);
        let mut unlimited = ledger.clone();
        assert_eq!(unlimited.apply(&stale_g2), Ok(()));
        let close = close_line("g-0001", limited(Some(T3)));
        let closed = decide_and_apply(&mut ledger, &close, T2, &pools);
        let expected = concat!(
            r#"{"protocol":1,"type":"closed","grant":"g-0001","#,
            r#""at":"2026-12-08T05:10:00Z"}"#,
        );
        assert_eq!(closed, expected);
        let before = ledger.clone();
        assert_eq!(ledger.apply(&stale_g2), Err(Unfollowed));
        assert_eq!(ledger, before);
        let waited = ledger.decide(second.as_bytes(), ts(T2), &pools);
        let expected = concat!(
            r#"{"protocol":1,"type":"wait","work":"w-2","until":"2026-12-08T05:20:00Z","#,
            r#""reason":"pools-busy","at":"2026-12-08T05:10:00Z","as_of":null}"#,
        );
        assert_eq!(waited.line(), expected);
    }

    #[test]
    fn a_grant_record_the_ledger_could_not_write_is_refused() {
        let pool_a = listed("claude", "pool-a", Some("/home/u/.claude-a"));
        let pool_b = listed("claude", "pool-b", Some("/home/u/.claude-b"));
        let pools = [pool_a.clone(), pool_b.clone()];
        let b_first = [pool_b.clone(), pool_a.clone()];
        let named = Request {
            session: Some(Name::of("s-1")),
            ..request("w-1", "claude")
        };
        let plain = request("w-2", "claude");
        let mut live = Ledger::new();
        let mut history: Vec<Record> = Vec::new();
        let ahead = grant_record(&plain, grant_of("w-2", "g-0002", None, T1));
        assert_unfollowed(&mut live, &history, &ahead);
        let line = named.render();
        let granted = step_and_replay(&mut live, &mut history, &line, T1, &pools);
        let expected = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0001","pool":"pool-a","#,
            r#""pool_sha256":null,"profile":"/home/u/.claude-a","#,
            r#""at":"2026-12-08T05:00:00Z","as_of":null}"#,
        );
        assert_eq!(granted, expected);
        let kept = grant_of("w-1", "g-0001", Some(pool_a.binding.clone()), T1);
        let opened = grant_record(&named, kept.clone());
        assert_eq!(history.last(), Some(&opened));
        let review = Request {
            class: tok("review"),
            ..named.clone()
        };
        let second = grant_of("w-1", "g-0002", Some(pool_a.binding.clone()), T1);
        let later = Grant {
            at: ts(T2),
            ..kept.clone()
        };
        let open_work = [
            grant_record(&review, kept),
            grant_record(&review, second),
            grant_record(&named, later),
        ];
        for record in &open_work {
            assert_unfollowed(&mut live, &history, record);
        }
        let plain_line = plain.render();
        let fresh = live.decide(plain_line.as_bytes(), ts(T1), &[]);
        let expected = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-2","grant":"g-0002","pool":null,"#,
            r#""pool_sha256":null,"profile":null,"at":"2026-12-08T05:00:00Z","as_of":null}"#,
        );
        assert_eq!(fresh.line(), expected);
        let base = grant_of("w-2", "g-0002", None, T1);
        assert_eq!(fresh, grant_record(&plain, base.clone()));
        let reused = Grant {
            grant: tok("g-0001"),
            ..base.clone()
        };
        let skipped = Grant {
            grant: tok("g-0003"),
            ..base.clone()
        };
        let other_work = Grant {
            work: tok("w-3"),
            ..base.clone()
        };
        let dated = Grant {
            as_of: Some(ts(T1)),
            ..base
        };
        for grant in [reused, skipped, other_work, dated] {
            assert_unfollowed(&mut live, &history, &grant_record(&plain, grant));
        }
        let close = close_line("g-0001", Outcome::Held);
        let closed = step_and_replay(&mut live, &mut history, &close, T2, &pools);
        let expected = concat!(
            r#"{"protocol":1,"type":"closed","grant":"g-0001","#,
            r#""at":"2026-12-08T05:10:00Z"}"#,
        );
        assert_eq!(closed, expected);
        let moved = Request {
            work: tok("w-2"),
            ..named.clone()
        };
        let moved_line = moved.render();
        let placed = live.decide(moved_line.as_bytes(), ts(T3), &b_first);
        let expected = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-2","grant":"g-0002","pool":"pool-a","#,
            r#""pool_sha256":null,"profile":"/home/u/.claude-a","#,
            r#""at":"2026-12-08T05:20:00Z","as_of":null}"#,
        );
        assert_eq!(placed.line(), expected);
        let on_a = grant_of("w-2", "g-0002", Some(pool_a.binding.clone()), T3);
        assert_eq!(placed, grant_record(&moved, on_a.clone()));
        let other_profile = listed("claude", "pool-a", Some("/home/u/.claude-other"));
        let places = [
            Some(pool_b.binding.clone()),
            Some(other_profile.binding),
            None,
        ];
        for binding in places {
            let grant = Grant {
                binding,
                ..on_a.clone()
            };
            assert_unfollowed(&mut live, &history, &grant_record(&moved, grant));
        }
        let unseen = Request {
            session: Some(Name::of("s-2")),
            ..named
        };
        let on_b = grant_of("w-1", "g-0002", Some(pool_b.binding.clone()), T3);
        assert_unfollowed(&mut live, &history, &grant_record(&unseen, on_b));
        let unpooled = Request {
            session: Some(Name::of("s-3")),
            ..request("w-3", "claude")
        };
        let line = unpooled.render();
        let granted = step_and_replay(&mut live, &mut history, &line, T3, &[]);
        let expected = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-3","grant":"g-0002","pool":null,"#,
            r#""pool_sha256":null,"profile":null,"at":"2026-12-08T05:20:00Z","as_of":null}"#,
        );
        assert_eq!(granted, expected);
        let onto_pool = Request {
            work: tok("w-4"),
            ..unpooled
        };
        let pooled = grant_of("w-4", "g-0003", Some(pool_a.binding.clone()), T3);
        assert_unfollowed(&mut live, &history, &grant_record(&onto_pool, pooled));
    }

    #[test]
    fn a_closed_record_the_ledger_could_not_write_is_refused() {
        let mut live = Ledger::new();
        let mut history = Vec::new();
        let first = request_line("w-1", "claude");
        let granted = step_and_replay(&mut live, &mut history, &first, T1, &[]);
        let expected = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0001","pool":null,"#,
            r#""pool_sha256":null,"profile":null,"at":"2026-12-08T05:00:00Z","as_of":null}"#,
        );
        assert_eq!(granted, expected);
        let second = request_line("w-2", "claude");
        let granted = step_and_replay(&mut live, &mut history, &second, T1, &[]);
        let expected = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-2","grant":"g-0002","pool":null,"#,
            r#""pool_sha256":null,"profile":null,"at":"2026-12-08T05:00:00Z","as_of":null}"#,
        );
        assert_eq!(granted, expected);
        let kept = Close {
            grant: tok("g-0001"),
            outcome: limited(Some(T3)),
            cost: UsdMicros::new(1_250_000),
        };
        let line = kept.render();
        let closed = step_and_replay(&mut live, &mut history, &line, T2, &[]);
        let expected = concat!(
            r#"{"protocol":1,"type":"closed","grant":"g-0001","#,
            r#""at":"2026-12-08T05:10:00Z"}"#,
        );
        assert_eq!(closed, expected);
        let kept_record = closed_record(kept.clone(), "g-0001", T2);
        assert_eq!(history.last(), Some(&kept_record));
        let never_given = Close {
            grant: tok("g-0003"),
            outcome: Outcome::Held,
            cost: None,
        };
        let still_open = Close {
            grant: tok("g-0002"),
            ..never_given.clone()
        };
        let other_outcome = Close {
            outcome: Outcome::Held,
            ..kept.clone()
        };
        let other_cost = Close {
            cost: None,
            ..kept.clone()
        };
        let later_reset = Close {
            outcome: limited(Some(T3 + 3_600)),
            ..kept.clone()
        };
        let no_reset = Close {
            outcome: limited(None),
            ..kept.clone()
        };
        let refused = [
            closed_record(never_given, "g-0003", T3),
            closed_record(kept.clone(), "g-0001", T3),
            closed_record(other_outcome, "g-0001", T2),
            closed_record(other_cost, "g-0001", T2),
            closed_record(later_reset, "g-0001", T2),
            closed_record(no_reset, "g-0001", T2),
            closed_record(still_open, "g-0001", T3),
            closed_record(kept, "g-0002", T2),
        ];
        for record in &refused {
            assert_unfollowed(&mut live, &history, record);
        }
    }

    #[test]
    fn the_handlers_lines_are_the_ones_section_27_gives() {
        let section = include_str!("../../design/27_design_capacity_protocol.md");
        let in_section = |what: &str, rendered: &str| {
            let found = section.lines().any(|line| line == rendered);
            assert!(found, "no line of section 27 is the {what}: {rendered}");
        };
        let at = 1_796_704_200;
        let until = 1_796_720_400;
        let pools = [listed("claude", "pool-a", Some("/home/u/.claude-a"))];
        let moved = [listed("claude", "pool-b", Some("/home/u/.claude-b"))];
        let build = Request {
            session: Some(Name::of("s-1")),
            ..request("run-01m9:build", "claude")
        };
        let mut ledger = Ledger::new();
        let granted = decide_and_apply(&mut ledger, &build.render(), at, &pools);
        let expected = concat!(
            r#"{"protocol":1,"type":"grant","work":"run-01m9:build","grant":"g-0001","#,
            r#""pool":"pool-a","pool_sha256":null,"profile":"/home/u/.claude-a","#,
            r#""at":"2026-12-08T04:30:00Z","as_of":null}"#,
        );
        assert_eq!(granted, expected);
        let close = close_line("g-0001", limited(Some(until)));
        let closed = decide_and_apply(&mut ledger, &close, at, &pools);
        let expected = concat!(
            r#"{"protocol":1,"type":"closed","grant":"g-0001","#,
            r#""at":"2026-12-08T04:30:00Z"}"#,
        );
        assert_eq!(closed, expected);
        let line = request_line("run-01m9:test", "claude");
        let waited = decide_and_apply(&mut ledger, &line, at, &pools);
        in_section("pools-busy wait", &waited);
        let read = parse_answer(waited.as_bytes());
        assert!(read.is_ok(), "pools-busy wait: {read:?}");
        let resume = Request {
            work: tok("run-01m9:resume"),
            ..build
        };
        let line = resume.render();
        let busy = decide_and_apply(&mut ledger, &line, at, &pools);
        in_section("session-pool-busy wait", &busy);
        let read = parse_answer(busy.as_bytes());
        assert!(read.is_ok(), "session-pool-busy wait: {read:?}");
        let gone = decide_and_apply(&mut ledger, &line, at, &moved);
        in_section("session-pool-gone deny", &gone);
        let read = parse_answer(gone.as_bytes());
        assert!(read.is_ok(), "session-pool-gone deny: {read:?}");
        let close = close_line("g-0002", Outcome::Held);
        let unknown = decide_and_apply(&mut ledger, &close, at, &pools);
        in_section("unknown-grant close deny", &unknown);
        let read = parse_close_answer(unknown.as_bytes());
        assert!(read.is_ok(), "unknown-grant close deny: {read:?}");
        for seq in 2..=4_097 {
            open_unbound(&mut ledger, seq, at);
        }
        let line = request_line("run-01m9:next", "claude");
        let full = decide_and_apply(&mut ledger, &line, at, &pools);
        in_section("grants-full deny", &full);
        let read = parse_answer(full.as_bytes());
        assert!(read.is_ok(), "grants-full deny: {read:?}");
    }
}
