//! Extended notes: `docs/internals/capacity/handler.md`

#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use thiserror::Error;

use super::protocol::{
    Answer, Binding, Close, CloseAnswer, Deny, Grant, Refusal, Request, Time, Token, parse_request,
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
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct OpenGrant {
    seq: u64,
    request: Request,
    grant: Grant,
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
            Record::Closed { answer, .. } => match answer {
                CloseAnswer::Closed(_) => Err(Unfollowed),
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
        let listed = pools.iter().find(|entry| entry.agent == request.agent);
        let answer = Answer::Grant(Grant {
            work: work.clone(),
            grant: grant_id(next),
            binding: listed.map(|entry| entry.binding.clone()),
            at: now,
            as_of: None,
        });
        Record::Asked { request, answer }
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
        self.grants_given = next;
        self.open.push(OpenGrant {
            seq: next,
            request: request.clone(),
            grant: grant.clone(),
        });
        Ok(())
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
