#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

mod encode;
mod parse;
mod types;

pub use self::parse::{Refusal, parse_answer, parse_close, parse_close_answer, parse_request};
pub use self::types::{
    Candidate, Candidates, MAX_CANDIDATES, MAX_LINE_BYTES, MAX_NAME_TEXT_BYTES, MAX_PROFILE_BYTES,
    MAX_TOKEN_BYTES, MAX_TOKENS, MAX_USD_MICROS, Name, Profile, Time, Token, TokenCount,
    TokenUsage, UsdMicros, VERSION,
};

/// Validated version-1 capacity `request` message (design §27).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    work: Token,
    class: Token,
    candidates: Candidates,
    expected: Option<UsdMicros>,
    session: Option<Name>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Binding {
    pub pool: Name,
    pub profile: Option<Profile>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Grant {
    pub work: Token,
    pub grant: Token,
    /// Granted candidate's agent adapter id; always present, even on an unbound grant
    /// (design §27).
    pub agent: Token,
    pub binding: Option<Binding>,
    pub at: Time,
    pub as_of: Option<Time>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wait {
    pub work: Token,
    pub until: Time,
    pub reason: Token,
    pub at: Time,
    pub as_of: Option<Time>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Deny {
    pub work: Option<Token>,
    pub reason: Token,
    pub at: Time,
    pub as_of: Option<Time>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Held,
    NotHeld,
    Limited { resets_at: Option<Time> },
    NotStarted,
    Unknown,
}

/// Validated version-1 capacity `close` message (design §27).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Close {
    grant: Token,
    outcome: Outcome,
    cost: Option<UsdMicros>,
    tokens: Option<TokenUsage>,
    session: Option<Name>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Closed {
    pub grant: Token,
    pub at: Time,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CloseDeny {
    pub reason: Token,
    pub at: Time,
    pub as_of: Option<Time>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    Grant(Grant),
    Wait(Wait),
    Deny(Deny),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CloseAnswer {
    Closed(Closed),
    Deny(CloseDeny),
}

#[cfg(test)]
mod tests;
