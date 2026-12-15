//! Extended notes: `docs/internals/capacity/handler.md`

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

pub const UNKNOWN_RESET_HOLD_SECONDS: u64 = 600;
pub const MAX_OPEN_GRANTS: usize = 4_096;
pub const MAX_CLOSED_GRANTS: usize = 4_096;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listed {
    pub agent: Token,
    pub binding: Binding,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Record {
    Asked { request: Request, answer: Answer },
    Closed { close: Close, answer: CloseAnswer },
    Refused { refusal: Refusal, at: Time },
}

impl Record {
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("the record cannot follow this ledger's state")]
pub struct Unfollowed;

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
    pub fn new() -> Self {
        Self::default()
    }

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

    pub fn replay(records: &[Record]) -> Result<Self, Unfollowed> {
        let mut ledger = Self::new();
        for record in records {
            ledger.apply(record)?;
        }
        Ok(ledger)
    }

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
        let next = self.grants_given.saturating_add(1);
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
        let answer = Answer::Grant(Grant {
            work: work.clone(),
            grant: grant_id(next),
            binding: free.map(|entry| entry.binding.clone()),
            at: now,
            as_of: None,
        });
        Record::Asked { request, answer }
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
}

fn same_name(a: &Name, b: &Name) -> bool {
    a.sha256() == b.sha256()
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
