#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::fmt;
use std::marker::PhantomData;
use std::str::from_utf8;

use serde::Deserialize;
use serde::de::value::MapAccessDeserializer;
use serde::de::{self, Deserializer, MapAccess, SeqAccess, Visitor};
use sha2::{Digest, Sha256};
use thiserror::Error;

use crate::topology::events::strict::required;
use crate::util::rfc3339_utc;

use super::usage::unix_from_rfc3339;

pub const VERSION: u32 = 1;
pub const MAX_LINE_BYTES: usize = 1_048_576;
pub const MAX_TOKEN_BYTES: usize = 128;
pub const MAX_NAME_TEXT_BYTES: usize = 1_024;
pub const MAX_PROFILE_BYTES: usize = 98_301;
pub const MAX_USD_MICROS: u64 = 1_000_000_000_000;
/// Maximum number of offered `(agent, model)` candidates (`16`) in a [`Request`] (design §27).
pub const MAX_CANDIDATES: usize = 16;
/// Upper bound (`1_000_000_000_000`) on any single [`TokenCount`] reported in a [`Close`]
/// (design §27).
pub const MAX_TOKENS: u64 = 1_000_000_000_000;

const LAST_SECOND: u64 = 253_402_300_799;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Token(String);

impl Token {
    pub fn new(text: &str) -> Option<Self> {
        let first = text.chars().next()?;
        let allowed = |c: char| c.is_ascii_alphanumeric() || "._:/@+-".contains(c);
        let leads = first.is_ascii_alphanumeric();
        if text.len() > MAX_TOKEN_BYTES || !leads || !text.chars().all(allowed) {
            return None;
        }
        Some(Self(text.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Name(NameForm);

#[derive(Debug, Clone, PartialEq, Eq)]
enum NameForm {
    Text(String),
    Digest(String),
}

impl Name {
    pub fn of(text: &str) -> Self {
        if text.len() <= MAX_NAME_TEXT_BYTES {
            Self(NameForm::Text(text.to_owned()))
        } else {
            Self(NameForm::Digest(sha256_hex(text)))
        }
    }

    pub fn from_sha256(digest: &str) -> Option<Self> {
        let hex = |c: char| matches!(c, '0'..='9' | 'a'..='f');
        if digest.len() != 64 || !digest.chars().all(hex) {
            return None;
        }
        Some(Self(NameForm::Digest(digest.to_owned())))
    }

    pub fn text(&self) -> Option<&str> {
        match &self.0 {
            NameForm::Text(text) => Some(text.as_str()),
            NameForm::Digest(_) => None,
        }
    }

    pub fn sha256(&self) -> String {
        match &self.0 {
            NameForm::Text(text) => sha256_hex(text),
            NameForm::Digest(digest) => digest.clone(),
        }
    }

    pub fn names(&self, candidate: &str) -> bool {
        match &self.0 {
            NameForm::Text(text) => text == candidate,
            NameForm::Digest(digest) => *digest == sha256_hex(candidate),
        }
    }
}

fn sha256_hex(text: &str) -> String {
    let mut hex = String::with_capacity(64);
    for &byte in Sha256::digest(text.as_bytes()).iter() {
        for half in [byte >> 4, byte & 0x0f] {
            hex.extend(char::from_digit(u32::from(half), 16));
        }
    }
    hex
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Profile(String);

impl Profile {
    pub fn new(text: &str) -> Option<Self> {
        if text.is_empty() || text.len() > MAX_PROFILE_BYTES {
            return None;
        }
        Some(Self(text.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UsdMicros(u64);

impl UsdMicros {
    pub fn new(micros: u64) -> Option<Self> {
        (micros <= MAX_USD_MICROS).then_some(Self(micros))
    }

    pub fn from_usd(usd: f64) -> Option<Self> {
        if !usd.is_finite() || usd < 0.0 {
            return None;
        }
        let micros = (usd * 1_000_000.0).round();
        if micros > MAX_USD_MICROS as f64 {
            return None;
        }
        Some(Self(micros as u64))
    }

    pub fn get(self) -> u64 {
        self.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Time(u64);

impl Time {
    pub fn from_unix(unix_seconds: u64) -> Option<Self> {
        (unix_seconds <= LAST_SECOND).then_some(Self(unix_seconds))
    }

    pub fn unix_seconds(self) -> u64 {
        self.0
    }

    fn text(self) -> String {
        rfc3339_utc(self.0)
    }
}

/// One offered `(agent, model)` candidate in a capacity [`Request`] (design §27).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    /// Offered agent adapter id (unique within a [`Candidates`] list).
    pub agent: Token,
    /// Model name that this candidate will run.
    pub model: Name,
}

/// Non-empty, ordered list of `1..=MAX_CANDIDATES` [`Candidate`] entries with unique `agent`
/// tokens (design §27).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidates {
    first: Candidate,
    rest: Vec<Candidate>,
}

impl Candidates {
    /// Validates `candidates`; returns `None` if empty, exceeding [`MAX_CANDIDATES`] (`16`), or
    /// containing duplicate `agent` tokens (design §27 cross-member rule 1).
    pub fn new(candidates: Vec<Candidate>) -> Option<Self> {
        if candidates.len() > MAX_CANDIDATES {
            return None;
        }
        let mut iter = candidates.into_iter();
        let first = iter.next()?;
        let mut rest: Vec<Candidate> = Vec::with_capacity(iter.len());
        for candidate in iter {
            if candidate.agent == first.agent
                || rest
                    .iter()
                    .any(|existing| existing.agent == candidate.agent)
            {
                return None;
            }
            rest.push(candidate);
        }
        Some(Self { first, rest })
    }

    /// Returns the caller's first-preference [`Candidate`].
    pub fn first(&self) -> &Candidate {
        &self.first
    }

    /// Returns the number of offered candidates (`1..=MAX_CANDIDATES`).
    pub fn len(&self) -> usize {
        1 + self.rest.len()
    }

    /// Always returns `false` because [`Candidates`] is guaranteed non-empty.
    pub fn is_empty(&self) -> bool {
        false
    }

    /// Iterates over offered candidates in caller order.
    pub fn iter(
        &self,
    ) -> std::iter::Chain<std::iter::Once<&Candidate>, std::slice::Iter<'_, Candidate>> {
        std::iter::once(&self.first).chain(self.rest.iter())
    }

    /// Reports whether any offered candidate matches `agent` by exact equality.
    pub fn contains_agent(&self, agent: &Token) -> bool {
        self.iter().any(|candidate| candidate.agent == *agent)
    }
}

impl<'a> IntoIterator for &'a Candidates {
    type Item = &'a Candidate;
    type IntoIter =
        std::iter::Chain<std::iter::Once<&'a Candidate>, std::slice::Iter<'a, Candidate>>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

/// Non-negative token count bounded by [`MAX_TOKENS`] (design §27).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct TokenCount(u64);

impl TokenCount {
    /// Builds a bounded token count; returns `None` if `count > MAX_TOKENS` (design §27).
    pub fn new(count: u64) -> Option<Self> {
        (count <= MAX_TOKENS).then_some(Self(count))
    }

    /// Returns the raw token count.
    pub fn get(self) -> u64 {
        self.0
    }
}

/// Grant-local token counts reported on [`Close`], carrying at least one present count
/// (design §27).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TokenUsage {
    input: Option<TokenCount>,
    output: Option<TokenCount>,
    cache_creation_input: Option<TokenCount>,
    cache_read_input: Option<TokenCount>,
    reasoning_output: Option<TokenCount>,
}

impl TokenUsage {
    /// Returns `None` if all five counts are `None`, or if both `reasoning_output` and `output`
    /// are `Some` with `reasoning_output > output` (design §27 cross-member rule 4).
    pub fn new(
        input: Option<TokenCount>,
        output: Option<TokenCount>,
        cache_creation_input: Option<TokenCount>,
        cache_read_input: Option<TokenCount>,
        reasoning_output: Option<TokenCount>,
    ) -> Option<Self> {
        if input.is_none()
            && output.is_none()
            && cache_creation_input.is_none()
            && cache_read_input.is_none()
            && reasoning_output.is_none()
        {
            return None;
        }
        if reasoning_output
            .zip(output)
            .is_some_and(|(reasoning, output)| reasoning.get() > output.get())
        {
            return None;
        }
        Some(Self {
            input,
            output,
            cache_creation_input,
            cache_read_input,
            reasoning_output,
        })
    }

    /// Returns the grant-local input token count, if known.
    pub fn input(self) -> Option<TokenCount> {
        self.input
    }

    /// Returns the grant-local output token count, if known.
    pub fn output(self) -> Option<TokenCount> {
        self.output
    }

    /// Returns the grant-local cache-creation input token count, if known.
    pub fn cache_creation_input(self) -> Option<TokenCount> {
        self.cache_creation_input
    }

    /// Returns the grant-local cache-read input token count, if known.
    pub fn cache_read_input(self) -> Option<TokenCount> {
        self.cache_read_input
    }

    /// Returns the informational reasoning subset of `output` tokens, if known.
    pub fn reasoning_output(self) -> Option<TokenCount> {
        self.reasoning_output
    }
}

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

impl Request {
    /// Builds a `request`; returns `None` if `session` is `Some` and `candidates.len() != 1`
    /// (session resume requires a single candidate, design §27 cross-member rule 2).
    pub fn new(
        work: Token,
        class: Token,
        candidates: Candidates,
        expected: Option<UsdMicros>,
        session: Option<Name>,
    ) -> Option<Self> {
        if session.is_some() && candidates.len() != 1 {
            return None;
        }
        Some(Self {
            work,
            class,
            candidates,
            expected,
            session,
        })
    }

    /// Returns the work identifier token.
    pub fn work(&self) -> &Token {
        &self.work
    }

    /// Returns the work class token.
    pub fn class(&self) -> &Token {
        &self.class
    }

    /// Returns the ordered offered [`Candidates`].
    pub fn candidates(&self) -> &Candidates {
        &self.candidates
    }

    /// Returns the optional grant-local cost forecast hint.
    pub fn expected(&self) -> Option<UsdMicros> {
        self.expected
    }

    /// Returns the session name being resumed, or `None` for a new session.
    pub fn session(&self) -> Option<&Name> {
        self.session.as_ref()
    }

    pub fn render(&self) -> String {
        let mut line = Line::open("request");
        line.text("work", Some(self.work.as_str()));
        line.text("class", Some(self.class.as_str()));
        line.candidates(&self.candidates);
        line.number("expected_usd_micros", self.expected.map(UsdMicros::get));
        line.name("session", "session_sha256", self.session.as_ref());
        line.close()
    }
}

impl Answer {
    pub fn render(&self) -> String {
        match self {
            Self::Grant(grant) => grant.line(),
            Self::Wait(wait) => wait.line(),
            Self::Deny(deny) => deny.line(),
        }
    }
}

impl Close {
    /// Builds a `close`; returns `None` if `outcome` is [`Outcome::NotStarted`] and `session`
    /// is `Some` (design §27 cross-member rule 5).
    pub fn new(
        grant: Token,
        outcome: Outcome,
        cost: Option<UsdMicros>,
        tokens: Option<TokenUsage>,
        session: Option<Name>,
    ) -> Option<Self> {
        if outcome == Outcome::NotStarted && session.is_some() {
            return None;
        }
        Some(Self {
            grant,
            outcome,
            cost,
            tokens,
            session,
        })
    }

    /// Returns the grant id being closed.
    pub fn grant(&self) -> &Token {
        &self.grant
    }

    /// Returns the outcome reported for the grant.
    pub fn outcome(&self) -> Outcome {
        self.outcome
    }

    /// Returns the optional grant-local API-equivalent cost.
    pub fn cost(&self) -> Option<UsdMicros> {
        self.cost
    }

    /// Returns the optional grant-local [`TokenUsage`].
    pub fn tokens(&self) -> Option<TokenUsage> {
        self.tokens
    }

    /// Returns the optional resulting session reported by the close.
    pub fn session(&self) -> Option<&Name> {
        self.session.as_ref()
    }

    pub fn render(&self) -> String {
        let mut line = Line::open("close");
        line.text("grant", Some(self.grant.as_str()));
        line.text("outcome", Some(self.outcome.word()));
        line.number("cost_usd_micros", self.cost.map(UsdMicros::get));
        line.tokens("tokens", self.tokens);
        line.name("session", "session_sha256", self.session.as_ref());
        line.time("resets_at", self.outcome.resets_at());
        line.close()
    }
}

impl CloseAnswer {
    pub fn render(&self) -> String {
        match self {
            Self::Closed(closed) => closed.line(),
            Self::Deny(deny) => deny.line(),
        }
    }
}

impl Grant {
    fn line(&self) -> String {
        let (pool, profile) = match &self.binding {
            Some(binding) => (Some(&binding.pool), binding.profile.as_ref()),
            None => (None, None),
        };
        let mut line = Line::open("grant");
        line.text("work", Some(self.work.as_str()));
        line.text("grant", Some(self.grant.as_str()));
        line.text("agent", Some(self.agent.as_str()));
        line.name("pool", "pool_sha256", pool);
        line.text("profile", profile.map(Profile::as_str));
        line.time("at", Some(self.at));
        line.time("as_of", self.as_of);
        line.close()
    }
}

impl Wait {
    fn line(&self) -> String {
        let mut line = Line::open("wait");
        line.text("work", Some(self.work.as_str()));
        line.time("until", Some(self.until));
        line.text("reason", Some(self.reason.as_str()));
        line.time("at", Some(self.at));
        line.time("as_of", self.as_of);
        line.close()
    }
}

impl Deny {
    fn line(&self) -> String {
        deny_line(self.work.as_ref(), &self.reason, self.at, self.as_of)
    }
}

impl CloseDeny {
    fn line(&self) -> String {
        deny_line(None, &self.reason, self.at, self.as_of)
    }
}

fn deny_line(work: Option<&Token>, reason: &Token, at: Time, as_of: Option<Time>) -> String {
    let mut line = Line::open("deny");
    line.text("work", work.map(Token::as_str));
    line.text("reason", Some(reason.as_str()));
    line.time("at", Some(at));
    line.time("as_of", as_of);
    line.close()
}

impl Closed {
    fn line(&self) -> String {
        let mut line = Line::open("closed");
        line.text("grant", Some(self.grant.as_str()));
        line.time("at", Some(self.at));
        line.close()
    }
}

impl Outcome {
    fn word(self) -> &'static str {
        match self {
            Self::Held => "held",
            Self::NotHeld => "not-held",
            Self::Limited { .. } => "limited",
            Self::NotStarted => "not-started",
            Self::Unknown => "unknown",
        }
    }

    fn resets_at(self) -> Option<Time> {
        match self {
            Self::Limited { resets_at } => resets_at,
            Self::Held | Self::NotHeld | Self::NotStarted | Self::Unknown => None,
        }
    }
}

struct Line(String);

impl Line {
    fn open(kind: &str) -> Self {
        let mut line = Self(String::from("{"));
        line.number("protocol", Some(u64::from(VERSION)));
        line.text("type", Some(kind));
        line
    }

    fn member(&mut self, name: &str) {
        if self.0 != "{" {
            self.0.push(',');
        }
        push_string(&mut self.0, name);
        self.0.push(':');
    }

    fn text(&mut self, name: &str, value: Option<&str>) {
        self.member(name);
        match value {
            Some(text) => push_string(&mut self.0, text),
            None => self.0.push_str("null"),
        }
    }

    fn number(&mut self, name: &str, value: Option<u64>) {
        self.member(name);
        match value {
            Some(number) => self.0.push_str(&number.to_string()),
            None => self.0.push_str("null"),
        }
    }

    fn time(&mut self, name: &str, value: Option<Time>) {
        self.text(name, value.map(Time::text).as_deref());
    }

    fn name(&mut self, member: &str, digest_member: &str, value: Option<&Name>) {
        let (text, digest) = match value {
            Some(Name(NameForm::Text(text))) => (Some(text.as_str()), None),
            Some(Name(NameForm::Digest(digest))) => (None, Some(digest.as_str())),
            None => (None, None),
        };
        self.text(member, text);
        self.text(digest_member, digest);
    }

    fn candidates(&mut self, candidates: &Candidates) {
        self.member("candidates");
        self.0.push('[');
        for (index, candidate) in candidates.iter().enumerate() {
            if index > 0 {
                self.0.push(',');
            }
            let mut entry = ObjectBuf::open(&mut self.0);
            entry.text("agent", Some(candidate.agent.as_str()));
            entry.name("model", "model_sha256", Some(&candidate.model));
            entry.close();
        }
        self.0.push(']');
    }

    fn tokens(&mut self, name: &str, value: Option<TokenUsage>) {
        self.member(name);
        let Some(usage) = value else {
            self.0.push_str("null");
            return;
        };
        let mut obj = ObjectBuf::open(&mut self.0);
        obj.number("input", usage.input().map(TokenCount::get));
        obj.number("output", usage.output().map(TokenCount::get));
        obj.number(
            "cache_creation_input",
            usage.cache_creation_input().map(TokenCount::get),
        );
        obj.number(
            "cache_read_input",
            usage.cache_read_input().map(TokenCount::get),
        );
        obj.number(
            "reasoning_output",
            usage.reasoning_output().map(TokenCount::get),
        );
        obj.close();
    }

    fn close(mut self) -> String {
        self.0.push('}');
        self.0
    }
}

struct ObjectBuf<'a> {
    out: &'a mut String,
    has_members: bool,
}

impl<'a> ObjectBuf<'a> {
    fn open(out: &'a mut String) -> Self {
        out.push('{');
        Self {
            out,
            has_members: false,
        }
    }

    fn member(&mut self, name: &str) {
        if self.has_members {
            self.out.push(',');
        }
        self.has_members = true;
        push_string(self.out, name);
        self.out.push(':');
    }

    fn text(&mut self, name: &str, value: Option<&str>) {
        self.member(name);
        match value {
            Some(text) => push_string(self.out, text),
            None => self.out.push_str("null"),
        }
    }

    fn number(&mut self, name: &str, value: Option<u64>) {
        self.member(name);
        match value {
            Some(number) => self.out.push_str(&number.to_string()),
            None => self.out.push_str("null"),
        }
    }

    fn name(&mut self, member: &str, digest_member: &str, value: Option<&Name>) {
        let (text, digest) = match value {
            Some(Name(NameForm::Text(text))) => (Some(text.as_str()), None),
            Some(Name(NameForm::Digest(digest))) => (None, Some(digest.as_str())),
            None => (None, None),
        };
        self.text(member, text);
        self.text(digest_member, digest);
    }

    fn close(self) {
        self.out.push('}');
    }
}

fn push_string(line: &mut String, text: &str) {
    line.push('"');
    for character in text.chars() {
        match character {
            '"' => line.push_str("\\\""),
            '\\' => line.push_str("\\\\"),
            ' '..='~' => line.push(character),
            _ => {
                let mut units = [0; 2];
                for &unit in character.encode_utf16(&mut units).iter() {
                    line.push_str("\\u");
                    for shift in [12, 8, 4, 0] {
                        line.extend(char::from_digit((u32::from(unit) >> shift) & 0xf, 16));
                    }
                }
            }
        }
    }
    line.push('"');
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum Refusal {
    #[error("the line is longer than the protocol allows")]
    LineTooLong,
    #[error("the line is not one JSON object whose protocol version can be read")]
    Unreadable,
    #[error("the line is in protocol version {found}, and only version 1 is read")]
    UnsupportedVersion { found: u32 },
    #[error("the line's type is not one this reader reads")]
    UnknownType,
    #[error("the line's members do not make a message of its type")]
    Malformed,
}

impl Refusal {
    pub fn reason(self) -> Token {
        let code = match self {
            Self::LineTooLong => "line-too-long",
            Self::Unreadable => "unreadable",
            Self::UnsupportedVersion { .. } => "unsupported-version",
            Self::UnknownType => "unknown-type",
            Self::Malformed => "malformed",
        };
        Token(String::from(code))
    }
}

pub fn parse_request(line: &[u8]) -> Result<Request, Refusal> {
    let text = frame(line)?;
    if message_type(text)? != "request" {
        return Err(Refusal::UnknownType);
    }
    let raw: RawRequest = read_as(text, Refusal::Malformed)?;
    raw.checked()
}

pub fn parse_answer(line: &[u8]) -> Result<Answer, Refusal> {
    let text = frame(line)?;
    let kind = message_type(text)?;
    match kind.as_str() {
        "grant" => {
            let raw: RawGrant = read_as(text, Refusal::Malformed)?;
            raw.checked().map(Answer::Grant)
        }
        "wait" => {
            let raw: RawWait = read_as(text, Refusal::Malformed)?;
            raw.checked().map(Answer::Wait)
        }
        "deny" => {
            let raw: RawDeny = read_as(text, Refusal::Malformed)?;
            raw.checked().map(Answer::Deny)
        }
        _ => Err(Refusal::UnknownType),
    }
}

pub fn parse_close(line: &[u8]) -> Result<Close, Refusal> {
    let text = frame(line)?;
    if message_type(text)? != "close" {
        return Err(Refusal::UnknownType);
    }
    let raw: RawClose = read_as(text, Refusal::Malformed)?;
    raw.checked()
}

pub fn parse_close_answer(line: &[u8]) -> Result<CloseAnswer, Refusal> {
    let text = frame(line)?;
    let kind = message_type(text)?;
    match kind.as_str() {
        "closed" => {
            let raw: RawClosed = read_as(text, Refusal::Malformed)?;
            raw.checked().map(CloseAnswer::Closed)
        }
        "deny" => {
            let raw: RawDeny = read_as(text, Refusal::Malformed)?;
            let deny = raw.checked()?;
            if deny.work.is_some() {
                return Err(Refusal::Malformed);
            }
            Ok(CloseAnswer::Deny(CloseDeny {
                reason: deny.reason,
                at: deny.at,
                as_of: deny.as_of,
            }))
        }
        _ => Err(Refusal::UnknownType),
    }
}

fn frame(line: &[u8]) -> Result<&str, Refusal> {
    if line.len() > MAX_LINE_BYTES {
        return Err(Refusal::LineTooLong);
    }
    let text = from_utf8(line).map_err(|_| Refusal::Unreadable)?;
    let opening = line.iter().find(|&&byte| byte != b' ' && byte != b'\t');
    if line.contains(&b'\r') || line.contains(&b'\n') || opening != Some(&b'{') {
        return Err(Refusal::Unreadable);
    }
    let probe: VersionProbe = read_as(text, Refusal::Unreadable)?;
    match probe.protocol {
        VERSION => Ok(text),
        found => Err(Refusal::UnsupportedVersion { found }),
    }
}

fn message_type(text: &str) -> Result<String, Refusal> {
    let probe: TypeProbe = read_as(text, Refusal::Malformed)?;
    Ok(probe.kind)
}

fn read_as<'a, T: Deserialize<'a>>(text: &'a str, refusal: Refusal) -> Result<T, Refusal> {
    serde_json::from_str(text).map_err(|_| refusal)
}

#[derive(Deserialize)]
struct VersionProbe {
    protocol: u32,
}

#[derive(Deserialize)]
struct TypeProbe {
    #[serde(rename = "type")]
    kind: String,
}

/// A value read only from a JSON object: serde alone would also read a derived struct from a
/// JSON array, by position.
struct Object<T>(T);

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Object<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let visitor = ObjectVisitor::<T>(PhantomData);
        deserializer.deserialize_map(visitor).map(Self)
    }
}

struct ObjectVisitor<T>(PhantomData<T>);

impl<'de, T: Deserialize<'de>> Visitor<'de> for ObjectVisitor<T> {
    type Value = T;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a JSON object")
    }

    fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<T, A::Error> {
        T::deserialize(MapAccessDeserializer::new(map))
    }
}

struct BoundedCandidates(Vec<RawCandidate>);

impl<'de> Deserialize<'de> for BoundedCandidates {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer
            .deserialize_seq(BoundedCandidatesVisitor)
            .map(Self)
    }
}

struct BoundedCandidatesVisitor;

impl<'de> Visitor<'de> for BoundedCandidatesVisitor {
    type Value = Vec<RawCandidate>;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a JSON array of at most 16 candidate objects")
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
        let capacity = seq.size_hint().unwrap_or(0).min(MAX_CANDIDATES);
        let mut items = Vec::with_capacity(capacity);
        while let Some(Object(candidate)) = seq.next_element::<Object<RawCandidate>>()? {
            if items.len() >= MAX_CANDIDATES {
                return Err(de::Error::custom("too many candidates"));
            }
            items.push(candidate);
        }
        Ok(items)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawCandidate {
    agent: String,
    #[serde(deserialize_with = "required")]
    model: Option<String>,
    #[serde(deserialize_with = "required")]
    model_sha256: Option<String>,
}

impl RawCandidate {
    fn checked(self) -> Result<Candidate, Refusal> {
        let Some(model) = name(self.model, self.model_sha256)? else {
            return Err(Refusal::Malformed);
        };
        Ok(Candidate {
            agent: token(&self.agent)?,
            model,
        })
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRequest {
    protocol: u32,
    #[serde(rename = "type")]
    kind: String,
    work: String,
    class: String,
    candidates: BoundedCandidates,
    #[serde(deserialize_with = "required")]
    expected_usd_micros: Option<u64>,
    #[serde(deserialize_with = "required")]
    session: Option<String>,
    #[serde(deserialize_with = "required")]
    session_sha256: Option<String>,
}

impl RawRequest {
    fn checked(self) -> Result<Request, Refusal> {
        header(self.protocol, &self.kind, "request")?;
        let candidates: Vec<Candidate> = self
            .candidates
            .0
            .into_iter()
            .map(RawCandidate::checked)
            .collect::<Result<_, _>>()?;
        let candidates = Candidates::new(candidates).ok_or(Refusal::Malformed)?;
        let work = token(&self.work)?;
        let class = token(&self.class)?;
        let expected = dollars(self.expected_usd_micros)?;
        let session = name(self.session, self.session_sha256)?;
        Request::new(work, class, candidates, expected, session).ok_or(Refusal::Malformed)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawGrant {
    protocol: u32,
    #[serde(rename = "type")]
    kind: String,
    work: String,
    grant: String,
    agent: String,
    #[serde(deserialize_with = "required")]
    pool: Option<String>,
    #[serde(deserialize_with = "required")]
    pool_sha256: Option<String>,
    #[serde(deserialize_with = "required")]
    profile: Option<String>,
    at: String,
    #[serde(deserialize_with = "required")]
    as_of: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawWait {
    protocol: u32,
    #[serde(rename = "type")]
    kind: String,
    work: String,
    until: String,
    reason: String,
    at: String,
    #[serde(deserialize_with = "required")]
    as_of: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawDeny {
    protocol: u32,
    #[serde(rename = "type")]
    kind: String,
    #[serde(deserialize_with = "required")]
    work: Option<String>,
    reason: String,
    at: String,
    #[serde(deserialize_with = "required")]
    as_of: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawTokenUsage {
    #[serde(deserialize_with = "required")]
    input: Option<u64>,
    #[serde(deserialize_with = "required")]
    output: Option<u64>,
    #[serde(deserialize_with = "required")]
    cache_creation_input: Option<u64>,
    #[serde(deserialize_with = "required")]
    cache_read_input: Option<u64>,
    #[serde(deserialize_with = "required")]
    reasoning_output: Option<u64>,
}

impl RawTokenUsage {
    fn checked(self) -> Result<TokenUsage, Refusal> {
        let input = token_count(self.input)?;
        let output = token_count(self.output)?;
        let cache_creation_input = token_count(self.cache_creation_input)?;
        let cache_read_input = token_count(self.cache_read_input)?;
        let reasoning_output = token_count(self.reasoning_output)?;
        TokenUsage::new(
            input,
            output,
            cache_creation_input,
            cache_read_input,
            reasoning_output,
        )
        .ok_or(Refusal::Malformed)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawClose {
    protocol: u32,
    #[serde(rename = "type")]
    kind: String,
    grant: String,
    outcome: String,
    #[serde(deserialize_with = "required")]
    cost_usd_micros: Option<u64>,
    #[serde(deserialize_with = "required")]
    tokens: Option<Object<RawTokenUsage>>,
    #[serde(deserialize_with = "required")]
    session: Option<String>,
    #[serde(deserialize_with = "required")]
    session_sha256: Option<String>,
    #[serde(deserialize_with = "required")]
    resets_at: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawClosed {
    protocol: u32,
    #[serde(rename = "type")]
    kind: String,
    grant: String,
    at: String,
}

impl RawGrant {
    fn checked(self) -> Result<Grant, Refusal> {
        header(self.protocol, &self.kind, "grant")?;
        let pool = name(self.pool, self.pool_sha256)?;
        let binding = match (pool, profile(self.profile)?) {
            (Some(pool), profile) => Some(Binding { pool, profile }),
            (None, None) => None,
            (None, Some(_)) => return Err(Refusal::Malformed),
        };
        Ok(Grant {
            work: token(&self.work)?,
            grant: token(&self.grant)?,
            agent: token(&self.agent)?,
            binding,
            at: time(&self.at)?,
            as_of: optional_time(self.as_of)?,
        })
    }
}

impl RawWait {
    fn checked(self) -> Result<Wait, Refusal> {
        header(self.protocol, &self.kind, "wait")?;
        Ok(Wait {
            work: token(&self.work)?,
            until: time(&self.until)?,
            reason: token(&self.reason)?,
            at: time(&self.at)?,
            as_of: optional_time(self.as_of)?,
        })
    }
}

impl RawDeny {
    fn checked(self) -> Result<Deny, Refusal> {
        header(self.protocol, &self.kind, "deny")?;
        Ok(Deny {
            work: self.work.as_deref().map(token).transpose()?,
            reason: token(&self.reason)?,
            at: time(&self.at)?,
            as_of: optional_time(self.as_of)?,
        })
    }
}

impl RawClose {
    fn checked(self) -> Result<Close, Refusal> {
        header(self.protocol, &self.kind, "close")?;
        let resets_at = optional_time(self.resets_at)?;
        let outcome = match (self.outcome.as_str(), resets_at) {
            ("limited", resets_at) => Outcome::Limited { resets_at },
            ("held", None) => Outcome::Held,
            ("not-held", None) => Outcome::NotHeld,
            ("not-started", None) => Outcome::NotStarted,
            ("unknown", None) => Outcome::Unknown,
            _ => return Err(Refusal::Malformed),
        };
        let grant = token(&self.grant)?;
        let cost = dollars(self.cost_usd_micros)?;
        let tokens = self.tokens.map(|Object(raw)| raw.checked()).transpose()?;
        let session = name(self.session, self.session_sha256)?;
        Close::new(grant, outcome, cost, tokens, session).ok_or(Refusal::Malformed)
    }
}

impl RawClosed {
    fn checked(self) -> Result<Closed, Refusal> {
        header(self.protocol, &self.kind, "closed")?;
        Ok(Closed {
            grant: token(&self.grant)?,
            at: time(&self.at)?,
        })
    }
}

fn header(protocol: u32, kind: &str, wanted: &str) -> Result<(), Refusal> {
    if protocol == VERSION && kind == wanted {
        Ok(())
    } else {
        Err(Refusal::Malformed)
    }
}

fn token(text: &str) -> Result<Token, Refusal> {
    Token::new(text).ok_or(Refusal::Malformed)
}

fn dollars(micros: Option<u64>) -> Result<Option<UsdMicros>, Refusal> {
    match micros {
        Some(micros) => UsdMicros::new(micros).map(Some).ok_or(Refusal::Malformed),
        None => Ok(None),
    }
}

fn token_count(count: Option<u64>) -> Result<Option<TokenCount>, Refusal> {
    match count {
        Some(count) => TokenCount::new(count).map(Some).ok_or(Refusal::Malformed),
        None => Ok(None),
    }
}

fn name(text: Option<String>, digest: Option<String>) -> Result<Option<Name>, Refusal> {
    let found = match (text, digest) {
        (None, None) => return Ok(None),
        (Some(text), None) if text.len() <= MAX_NAME_TEXT_BYTES => Some(Name::of(&text)),
        (None, Some(digest)) => Name::from_sha256(&digest),
        _ => None,
    };
    found.map(Some).ok_or(Refusal::Malformed)
}

fn time(text: &str) -> Result<Time, Refusal> {
    match unix_from_rfc3339(text).and_then(Time::from_unix) {
        Some(read) if read.text() == text => Ok(read),
        _ => Err(Refusal::Malformed),
    }
}

fn optional_time(text: Option<String>) -> Result<Option<Time>, Refusal> {
    text.as_deref().map(time).transpose()
}

fn profile(text: Option<String>) -> Result<Option<Profile>, Refusal> {
    match text {
        Some(text) => Profile::new(&text).map(Some).ok_or(Refusal::Malformed),
        None => Ok(None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PUBLISHED_LINE_BYTES: usize = 1_048_576;

    fn member_line(members: &[(&str, String)]) -> String {
        let joined: Vec<String> = members
            .iter()
            .map(|(name, value)| format!("\"{name}\":{value}"))
            .collect();
        format!("{{{}}}", joined.join(","))
    }

    fn owned_members(members: &[(&'static str, &str)]) -> Vec<(&'static str, String)> {
        members
            .iter()
            .map(|&(name, raw)| (name, raw.to_owned()))
            .collect()
    }

    fn with_member(
        members: &[(&'static str, String)],
        name: &str,
        raw: &str,
    ) -> Vec<(&'static str, String)> {
        let mut changed = members.to_vec();
        let mut found = false;
        for (member, value) in &mut changed {
            if *member == name {
                *value = raw.to_owned();
                found = true;
            }
        }
        assert!(found, "no member {name}");
        changed
    }

    fn quoted(text: &str) -> String {
        format!("\"{text}\"")
    }

    fn request_members() -> Vec<(&'static str, String)> {
        owned_members(&[
            ("protocol", "1"),
            ("type", "\"request\""),
            ("work", "\"w-1\""),
            ("class", "\"build\""),
            (
                "candidates",
                r#"[{"agent":"claude","model":"claude-opus","model_sha256":null}]"#,
            ),
            ("expected_usd_micros", "null"),
            ("session", "null"),
            ("session_sha256", "null"),
        ])
    }

    fn grant_members() -> Vec<(&'static str, String)> {
        owned_members(&[
            ("protocol", "1"),
            ("type", "\"grant\""),
            ("work", "\"w-1\""),
            ("grant", "\"g-1\""),
            ("agent", "\"claude\""),
            ("pool", "\"claude-max-b\""),
            ("pool_sha256", "null"),
            ("profile", "null"),
            ("at", "\"2026-12-08T05:00:00Z\""),
            ("as_of", "null"),
        ])
    }

    fn wait_members() -> Vec<(&'static str, String)> {
        owned_members(&[
            ("protocol", "1"),
            ("type", "\"wait\""),
            ("work", "\"w-1\""),
            ("until", "\"2026-12-08T09:00:00Z\""),
            ("reason", "\"pools-busy\""),
            ("at", "\"2026-12-08T05:00:00Z\""),
            ("as_of", "null"),
        ])
    }

    fn deny_members() -> Vec<(&'static str, String)> {
        owned_members(&[
            ("protocol", "1"),
            ("type", "\"deny\""),
            ("work", "\"w-1\""),
            ("reason", "\"work-open\""),
            ("at", "\"2026-12-08T05:00:00Z\""),
            ("as_of", "null"),
        ])
    }

    fn close_deny_members() -> Vec<(&'static str, String)> {
        owned_members(&[
            ("protocol", "1"),
            ("type", "\"deny\""),
            ("work", "null"),
            ("reason", "\"unknown-grant\""),
            ("at", "\"2026-12-08T05:10:00Z\""),
            ("as_of", "null"),
        ])
    }

    fn close_members() -> Vec<(&'static str, String)> {
        owned_members(&[
            ("protocol", "1"),
            ("type", "\"close\""),
            ("grant", "\"g-1\""),
            ("outcome", "\"held\""),
            ("cost_usd_micros", "null"),
            ("tokens", "null"),
            ("session", "null"),
            ("session_sha256", "null"),
            ("resets_at", "null"),
        ])
    }

    fn closed_members() -> Vec<(&'static str, String)> {
        owned_members(&[
            ("protocol", "1"),
            ("type", "\"closed\""),
            ("grant", "\"g-1\""),
            ("at", "\"2026-12-08T05:10:00Z\""),
        ])
    }

    fn closed_line_at(at: &str) -> String {
        member_line(&with_member(&closed_members(), "at", &quoted(at)))
    }

    fn gapped_line(members: &[(&str, String)], gap: &str) -> String {
        let joined: Vec<String> = members
            .iter()
            .enumerate()
            .map(|(place, (name, value))| match place {
                1 => format!("{gap}\"{name}\":{value}"),
                _ => format!("\"{name}\":{value}"),
            })
            .collect();
        format!("{{{}}}", joined.join(","))
    }

    fn line_of_length(members: &[(&str, String)], length: usize) -> String {
        let spaces = " ".repeat(length - member_line(members).len());
        let line = gapped_line(members, &spaces);
        assert_eq!(line.len(), length);
        line
    }

    fn without_member(
        members: &[(&'static str, String)],
        name: &str,
    ) -> Vec<(&'static str, String)> {
        let mut kept = members.to_vec();
        kept.retain(|(member, _)| *member != name);
        assert_eq!(kept.len() + 1, members.len(), "no single member {name}");
        kept
    }

    fn refusals_of(line: &[u8]) -> [Option<Refusal>; 4] {
        [
            parse_request(line).err(),
            parse_answer(line).err(),
            parse_close(line).err(),
            parse_close_answer(line).err(),
        ]
    }

    fn listed_request() -> Request {
        let candidates = Candidates::new(vec![Candidate {
            agent: listed_token("claude"),
            model: Name::of("claude-opus"),
        }])
        .expect("one listed candidate");
        Request::new(
            listed_token("w-1"),
            listed_token("build"),
            candidates,
            None,
            None,
        )
        .expect("a listed request")
    }

    fn members_of_each_type() -> [Vec<(&'static str, String)>; 7] {
        [
            request_members(),
            grant_members(),
            wait_members(),
            deny_members(),
            close_deny_members(),
            close_members(),
            closed_members(),
        ]
    }

    fn type_refusals(members: &[(&str, String)], own: Option<Refusal>) -> [Option<Refusal>; 4] {
        let raw_of = |wanted: &str| {
            let member = members.iter().find(|(name, _)| *name == wanted);
            member.map(|(_, raw)| raw.as_str())
        };
        let unknown = Some(Refusal::UnknownType);
        let closing = match raw_of("work") {
            Some("null") => own,
            _ => Some(Refusal::Malformed),
        };
        match raw_of("type") {
            Some("\"request\"") => [own, unknown, unknown, unknown],
            Some("\"grant\"" | "\"wait\"") => [unknown, own, unknown, unknown],
            Some("\"deny\"") => [unknown, own, unknown, closing],
            Some("\"close\"") => [unknown, unknown, own, unknown],
            Some("\"closed\"") => [unknown, unknown, unknown, own],
            other => panic!("no reader reads the type {other:?}"),
        }
    }

    fn with_markers(members: &[(&'static str, String)]) -> Vec<(&'static str, String)> {
        let mut marked = members.to_vec();
        marked.push(("zq-marker-71", quoted("zq-value-93")));
        marked
    }

    fn listed_token(text: &str) -> Token {
        Token::new(text).expect("a listed token")
    }

    fn listed_time(unix_seconds: u64) -> Time {
        Time::from_unix(unix_seconds).expect("a listed time")
    }

    fn listed_grant() -> Grant {
        let pool = Name::of("claude-max-b");
        let profile = None;
        Grant {
            work: listed_token("w-1"),
            grant: listed_token("g-1"),
            agent: listed_token("claude"),
            binding: Some(Binding { pool, profile }),
            at: listed_time(1_796_706_000),
            as_of: None,
        }
    }

    fn listed_wait() -> Wait {
        Wait {
            work: listed_token("w-1"),
            until: listed_time(1_796_720_400),
            reason: listed_token("pools-busy"),
            at: listed_time(1_796_706_000),
            as_of: None,
        }
    }

    fn listed_deny() -> Deny {
        Deny {
            work: Some(listed_token("w-1")),
            reason: listed_token("work-open"),
            at: listed_time(1_796_706_000),
            as_of: None,
        }
    }

    fn listed_close_deny() -> CloseDeny {
        CloseDeny {
            reason: listed_token("unknown-grant"),
            at: listed_time(1_796_706_600),
            as_of: None,
        }
    }

    fn answer_as_of(answer: Answer, as_of: Option<Time>) -> Answer {
        match answer {
            Answer::Grant(grant) => Answer::Grant(Grant { as_of, ..grant }),
            Answer::Wait(wait) => Answer::Wait(Wait { as_of, ..wait }),
            Answer::Deny(deny) => Answer::Deny(Deny { as_of, ..deny }),
        }
    }

    fn one_line(line: String) -> String {
        let broken = line.contains('\r') || line.contains('\n');
        assert!(!broken, "a line break");
        assert!(line.len() <= MAX_LINE_BYTES, "{} bytes", line.len());
        line
    }

    #[test]
    fn a_token_is_one_to_128_listed_characters() {
        let longest = "t".repeat(128);
        for text in ["a", longest.as_str(), "a._:/@+-"] {
            let token = Token::new(text).expect("a listed token is built");
            assert_eq!(token.as_str(), text);
        }
        let too_long = "t".repeat(129);
        for text in ["", too_long.as_str(), "a b", "a\u{dc}", "-a", "a!b"] {
            assert_eq!(Token::new(text), None, "{text:?}");
        }
    }

    #[test]
    fn a_name_is_text_when_it_fits_and_its_digest_past_that() {
        let fits = "n".repeat(1_024);
        assert_eq!(Name::of(&fits).text(), Some(fits.as_str()));
        let past = "n".repeat(1_025);
        let name = Name::of(&past);
        assert_eq!(name.text(), None);
        let mut expected = String::new();
        for byte in Sha256::digest(past.as_bytes()).iter() {
            expected.push_str(&format!("{byte:02x}"));
        }
        assert_eq!(name.sha256(), expected);
        for text in ["sess-\u{dc}NI-0042", ""] {
            assert_eq!(Name::of(text).text(), Some(text));
        }
    }

    #[test]
    fn a_name_given_both_ways_or_as_text_past_the_bound_is_malformed() {
        let request = request_members();
        let model_digest = quoted(&Name::of("claude-opus").sha256());
        let past = quoted(&"s".repeat(1_025));
        let model_both = format!(
            r#"[{{"agent":"claude","model":"claude-opus","model_sha256":{model_digest}}}]"#
        );
        let model_neither = r#"[{"agent":"claude","model":null,"model_sha256":null}]"#;
        let model_past = format!(r#"[{{"agent":"claude","model":{past},"model_sha256":null}}]"#);
        let refused = [
            with_member(&request, "candidates", &model_both),
            with_member(&request, "candidates", model_neither),
            with_member(&request, "candidates", &model_past),
            with_member(&request, "session", &past),
        ];
        for members in refused {
            let read = parse_request(member_line(&members).as_bytes());
            assert_eq!(read, Err(Refusal::Malformed), "{members:?}");
        }
        let pool_digest = quoted(&Name::of("claude-max-b").sha256());
        let pool_both = with_member(&grant_members(), "pool_sha256", &pool_digest);
        let read = parse_answer(member_line(&pool_both).as_bytes());
        assert_eq!(read, Err(Refusal::Malformed));

        let line = member_line(&request);
        let read = parse_request(line.as_bytes()).expect("model alone");
        assert_eq!(read.candidates().first().model, Name::of("claude-opus"));
        let fits = quoted(&"s".repeat(1_024));
        let line = member_line(&with_member(&request, "session", &fits));
        let read = parse_request(line.as_bytes()).expect("session fits");
        assert_eq!(read.session(), Some(&Name::of(&"s".repeat(1_024))));
        let line = member_line(&grant_members());
        let Ok(Answer::Grant(grant)) = parse_answer(line.as_bytes()) else {
            panic!("the grant with its pool alone reads");
        };
        let pool = grant.binding.map(|binding| binding.pool);
        assert_eq!(pool, Some(Name::of("claude-max-b")));
    }

    #[test]
    fn a_digest_names_the_text_it_was_made_from() {
        let made_from = |last: char| format!("{}{last}", "d".repeat(1_999));
        let text = made_from('a');
        let other = made_from('b');
        assert_eq!((text.len(), other.len()), (2_000, 2_000));
        let name = Name::of(&text);
        assert_eq!(name.text(), None);
        assert!(name.names(&text));
        assert!(!name.names(&other));
        let sha256 = name.sha256();
        let digest = Name::from_sha256(&sha256).expect("a digest");
        assert!(digest.names(&text));
        assert!(!digest.names(&other));
        let short = Name::of("claude-max-b");
        assert!(short.names("claude-max-b"));
        assert!(!short.names("claude-max-c"));
    }

    #[test]
    fn a_digest_is_sixty_four_lowercase_hex_digits() {
        let sixteen = "0123456789abcdef";
        let digits = sixteen.repeat(4);
        let read = Name::from_sha256(&digits).map(|name| name.sha256());
        assert_eq!(read.as_deref(), Some(digits.as_str()));
        let short = format!("{}0123456789abcde", sixteen.repeat(3));
        let long = format!("{digits}0");
        let upper = digits.to_uppercase();
        let with_g = format!("0123456789abcdeg{}", sixteen.repeat(3));
        let lengths = [short.len(), long.len(), upper.len(), with_g.len()];
        assert_eq!(lengths, [63, 65, 64, 64]);
        for digest in [short, long, upper, with_g] {
            assert_eq!(Name::from_sha256(&digest), None, "{digest}");
        }
        let empty = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
        assert_eq!(Name::of("").sha256(), empty);
    }

    #[test]
    fn a_profile_is_one_to_98301_bytes() {
        let longest = "p".repeat(98_301);
        let euros = "\u{20ac}".repeat(32_767);
        assert_eq!(euros.len(), 98_301);
        for text in ["p", longest.as_str(), euros.as_str()] {
            let profile = Profile::new(text).expect("in the bound");
            assert_eq!(profile.as_str(), text);
        }
        let too_long = "p".repeat(98_302);
        let accents = "\u{e9}".repeat(49_151);
        assert_eq!(accents.len(), 98_302);
        for text in ["", too_long.as_str(), accents.as_str()] {
            assert!(Profile::new(text).is_none(), "{} bytes", text.len());
        }
    }

    #[test]
    fn dollars_are_whole_millionths_on_the_wire() {
        let request = request_members();
        for raw in ["1.5", "1e3", "-1", "\"5\"", "1000000000001"] {
            let line = member_line(&with_member(&request, "expected_usd_micros", raw));
            let read = parse_request(line.as_bytes());
            assert_eq!(read, Err(Refusal::Malformed), "{raw}");
        }
        for (raw, micros) in [("1000000000000", MAX_USD_MICROS), ("0", 0)] {
            let line = member_line(&with_member(&request, "expected_usd_micros", raw));
            let read = parse_request(line.as_bytes()).expect("whole millionths");
            assert_eq!(read.expected().map(UsdMicros::get), Some(micros), "{raw}");
        }
    }

    #[test]
    fn a_known_zero_cost_is_zero_and_an_unknown_one_is_null() {
        let cases = [(UsdMicros::new(0), "0", Some(0)), (None, "null", None)];
        for (cost, raw, micros) in cases {
            let close = Close::new(
                Token::new("g-1").expect("a token"),
                Outcome::Held,
                cost,
                None,
                None,
            )
            .expect("a close");
            let line = member_line(&with_member(&close_members(), "cost_usd_micros", raw));
            assert_eq!(close.render(), line);
            let read = parse_close(line.as_bytes()).expect("a close");
            assert_eq!(read.cost().map(UsdMicros::get), micros, "{raw}");
            assert_eq!(read, close);
        }
    }

    #[test]
    fn a_recorded_dollar_figure_becomes_whole_millionths_by_one_rule() {
        let rounded = [
            (0.0, 0),
            (2.1939, 2_193_900),
            (0.0000006, 1),
            (0.0000004, 0),
            (0.0000015, 2),
            (1_000_000.0, MAX_USD_MICROS),
        ];
        for (usd, micros) in rounded {
            let read = UsdMicros::from_usd(usd).map(UsdMicros::get);
            assert_eq!(read, Some(micros), "{usd}");
        }
        for usd in [f64::NAN, f64::INFINITY, -0.01, 1_000_000.01] {
            assert_eq!(UsdMicros::from_usd(usd), None, "{usd}");
        }
    }

    #[test]
    fn a_time_reads_only_in_the_one_spelling_it_is_written_in() {
        let line = closed_line_at("2026-12-08T05:10:00Z");
        let Ok(CloseAnswer::Closed(closed)) = parse_close_answer(line.as_bytes()) else {
            panic!("the closed answer reads");
        };
        assert_eq!(closed.at.unix_seconds(), 1_796_706_600);
        let refused = [
            "2026-12-08T05:10:00+00:00",
            "2026-12-08T05:10:00.000Z",
            "2026-12-08t05:10:00Z",
            "2026-12-08T05:10:00z",
            "2026-02-30T00:00:00Z",
        ];
        for at in refused {
            let read = parse_close_answer(closed_line_at(at).as_bytes());
            assert_eq!(read, Err(Refusal::Malformed), "{at}");
        }
    }

    #[test]
    fn a_time_past_9999_cannot_be_built() {
        let last = Time::from_unix(253_402_300_799).expect("the last second");
        let closed = CloseAnswer::Closed(Closed {
            grant: Token::new("g-1").expect("a token"),
            at: last,
        });
        assert_eq!(closed.render(), closed_line_at("9999-12-31T23:59:59Z"));
        assert_eq!(Time::from_unix(253_402_300_800), None);
        let read = parse_close_answer(closed_line_at("10000-01-01T00:00:00Z").as_bytes());
        assert_eq!(read, Err(Refusal::Malformed));
    }

    #[test]
    fn an_outcome_is_one_of_the_five_written_here() {
        let outcomes = [
            ("held", Outcome::Held),
            ("not-held", Outcome::NotHeld),
            ("limited", Outcome::Limited { resets_at: None }),
            ("not-started", Outcome::NotStarted),
            ("unknown", Outcome::Unknown),
        ];
        for (word, outcome) in outcomes {
            let line = member_line(&with_member(&close_members(), "outcome", &quoted(word)));
            let read = parse_close(line.as_bytes()).expect("one of the five");
            assert_eq!(read.outcome(), outcome, "{word}");
        }
        for word in ["Held", "HELD", "not_held", "notheld", "limited "] {
            let line = member_line(&with_member(&close_members(), "outcome", &quoted(word)));
            let read = parse_close(line.as_bytes());
            assert_eq!(read, Err(Refusal::Malformed), "{word:?}");
        }
    }

    #[test]
    fn an_unknown_reason_code_is_kept_as_given() {
        let reason = quoted("budget-spent:night");
        let deny = member_line(&with_member(&deny_members(), "reason", &reason));
        let Ok(Answer::Deny(read)) = parse_answer(deny.as_bytes()) else {
            panic!("the deny answer reads");
        };
        assert_eq!(read.reason.as_str(), "budget-spent:night");
        assert_eq!(Answer::Deny(read).render(), deny);
        let close_deny = member_line(&with_member(&close_deny_members(), "reason", &reason));
        let Ok(CloseAnswer::Deny(read)) = parse_close_answer(close_deny.as_bytes()) else {
            panic!("the deny close answer reads");
        };
        assert_eq!(read.reason.as_str(), "budget-spent:night");
        assert_eq!(CloseAnswer::Deny(read).render(), close_deny);
        let wait = member_line(&with_member(&wait_members(), "reason", &reason));
        let Ok(Answer::Wait(read)) = parse_answer(wait.as_bytes()) else {
            panic!("the wait answer reads");
        };
        assert_eq!(read.reason.as_str(), "budget-spent:night");
        assert_eq!(Answer::Wait(read).render(), wait);
    }

    #[test]
    fn a_close_deny_refuses_non_null_work() {
        let with_work = concat!(
            r#"{"protocol":1,"type":"deny","work":"w-1","reason":"unknown-grant","#,
            r#""at":"1970-01-01T00:00:00Z","as_of":null}"#,
        );
        let refused = parse_close_answer(with_work.as_bytes());
        assert_eq!(refused, Err(Refusal::Malformed));
        let deny = Deny {
            work: Some(listed_token("w-1")),
            reason: listed_token("unknown-grant"),
            at: listed_time(0),
            as_of: None,
        };
        let read = parse_answer(with_work.as_bytes()).expect("a deny");
        assert_eq!(read, Answer::Deny(deny));
        assert_eq!(read.render(), with_work);
        let workless = concat!(
            r#"{"protocol":1,"type":"deny","work":null,"reason":"unknown-grant","#,
            r#""at":"1970-01-01T00:00:00Z","as_of":null}"#,
        );
        let close_deny = CloseDeny {
            reason: listed_token("unknown-grant"),
            at: listed_time(0),
            as_of: None,
        };
        let answer = CloseAnswer::Deny(close_deny);
        assert_eq!(answer.render(), workless);
        assert_eq!(parse_close_answer(workless.as_bytes()), Ok(answer));
        let deny = Deny {
            work: None,
            reason: listed_token("unknown-grant"),
            at: listed_time(0),
            as_of: None,
        };
        let read = parse_answer(workless.as_bytes()).expect("a deny");
        assert_eq!(read, Answer::Deny(deny));
        assert_eq!(read.render(), workless);
    }

    #[test]
    fn a_line_over_the_limit_is_line_too_long_whatever_it_holds() {
        let request = line_of_length(&request_members(), PUBLISHED_LINE_BYTES + 1);
        let lines = [
            ("0xff bytes", vec![0xff; PUBLISHED_LINE_BYTES + 1]),
            ("spaces", vec![b' '; PUBLISHED_LINE_BYTES + 1]),
            ("a padded request", request.into_bytes()),
        ];
        for (what, line) in lines {
            assert_eq!(line.len(), PUBLISHED_LINE_BYTES + 1, "{what}");
            let refused = refusals_of(&line);
            assert_eq!(refused, [Some(Refusal::LineTooLong); 4], "{what}");
        }
    }

    #[test]
    fn a_line_of_exactly_the_limit_is_read() {
        let request = request_members();
        let line = line_of_length(&request, PUBLISHED_LINE_BYTES);
        let read = parse_request(line.as_bytes());
        assert_eq!(read, Ok(listed_request()));
        let line = line_of_length(&request, PUBLISHED_LINE_BYTES + 1);
        let read = parse_request(line.as_bytes());
        assert_eq!(read, Err(Refusal::LineTooLong));
    }

    #[test]
    fn bytes_that_are_not_utf8_are_unreadable() {
        let members = owned_members(&[("protocol", "2"), ("ignored", "\"?\"")]);
        let mut line = member_line(&members).into_bytes();
        for byte in &mut line {
            if *byte == b'?' {
                *byte = 0xff;
            }
        }
        assert!(from_utf8(&line).is_err());
        assert_eq!(refusals_of(&line), [Some(Refusal::Unreadable); 4]);
    }

    #[test]
    fn a_line_break_anywhere_is_unreadable() {
        let request = request_members();
        let line = member_line(&request);
        assert_eq!(parse_request(line.as_bytes()), Ok(listed_request()));
        let broken = [
            format!("\r{line}"),
            format!("{line}\r"),
            format!("{line}\n"),
            format!("{line}\r\n"),
            gapped_line(&request, "\n"),
        ];
        for line in broken {
            assert_eq!(line.replace(['\r', '\n'], ""), member_line(&request));
            let refused = refusals_of(line.as_bytes());
            assert_eq!(refused, [Some(Refusal::Unreadable); 4], "{line:?}");
        }
    }

    #[test]
    fn text_that_is_not_one_json_object_is_unreadable() {
        let request = member_line(&request_members());
        let unclosed = request.strip_suffix('}').expect("a closed line");
        let version_one = member_line(&owned_members(&[("protocol", "1")]));
        let lines = [
            String::from("[2]"),
            format!("[{version_one}]"),
            format!("{request}{request}"),
            quoted("request"),
            String::new(),
            String::from("   "),
            unclosed.to_owned(),
        ];
        for line in lines {
            let refused = refusals_of(line.as_bytes());
            assert_eq!(refused, [Some(Refusal::Unreadable); 4], "{line:?}");
        }
    }

    #[test]
    fn a_version_that_cannot_be_read_is_unreadable() {
        let request = request_members();
        let unread = [
            "1.0",
            "1e0",
            "-0",
            "-1",
            "\"1\"",
            "null",
            "4294967296",
            "18446744073709551616",
        ];
        let mut lists: Vec<_> = unread
            .iter()
            .map(|raw| with_member(&request, "protocol", raw))
            .collect();
        lists.push(without_member(&request, "protocol"));
        let mut twice = request.clone();
        twice.push(("protocol", String::from("1")));
        lists.push(twice);
        for members in lists {
            let line = member_line(&members);
            let refused = refusals_of(line.as_bytes());
            assert_eq!(refused, [Some(Refusal::Unreadable); 4], "{line}");
        }
    }

    #[test]
    fn another_version_is_refused_as_that_before_type_or_members_are_judged() {
        let newer = owned_members(&[("protocol", "2"), ("type", "7"), ("new", "true")]);
        let zero = owned_members(&[("protocol", "0")]);
        let last = owned_members(&[("protocol", "4294967295"), ("type", "\"request\"")]);
        for (members, found) in [(newer, 2), (zero, 0), (last, u32::MAX)] {
            let line = member_line(&members);
            let refused = Some(Refusal::UnsupportedVersion { found });
            assert_eq!(refusals_of(line.as_bytes()), [refused; 4], "{line}");
        }
    }

    #[test]
    fn a_type_that_is_missing_repeated_or_not_text_is_malformed() {
        let request = request_members();
        let line = member_line(&request);
        assert_eq!(parse_request(line.as_bytes()), Ok(listed_request()));
        let mut twice = request.clone();
        twice.push(("type", quoted("request")));
        let lists = [
            without_member(&request, "type"),
            twice,
            with_member(&request, "type", "7"),
            with_member(&request, "type", "null"),
        ];
        for members in lists {
            let line = member_line(&members);
            let refused = refusals_of(line.as_bytes());
            assert_eq!(refused, [Some(Refusal::Malformed); 4], "{line}");
        }
    }

    #[test]
    fn a_type_the_exchange_does_not_have_is_unknown_type() {
        let maybe = with_member(&deny_members(), "type", &quoted("maybe"));
        let line = member_line(&maybe);
        let refused = refusals_of(line.as_bytes());
        assert_eq!(refused, [Some(Refusal::UnknownType); 4], "{line}");
        for members in members_of_each_type() {
            let line = member_line(&members);
            let read = refusals_of(line.as_bytes());
            assert_eq!(read, type_refusals(&members, None), "{line}");
        }
        let close = member_line(&close_members());
        let request = member_line(&request_members());
        let grant = member_line(&grant_members());
        let closed = member_line(&closed_members());
        let refused = [
            parse_request(close.as_bytes()).err(),
            parse_close(request.as_bytes()).err(),
            parse_close_answer(grant.as_bytes()).err(),
            parse_answer(closed.as_bytes()).err(),
        ];
        assert_eq!(refused, [Some(Refusal::UnknownType); 4]);
    }

    #[test]
    fn an_unknown_member_is_malformed() {
        for mut members in members_of_each_type() {
            let line = member_line(&members);
            let read = refusals_of(line.as_bytes());
            assert_eq!(read, type_refusals(&members, None), "{line}");
            members.push(("extra", String::from("null")));
            let line = member_line(&members);
            let read = refusals_of(line.as_bytes());
            let refused = type_refusals(&members, Some(Refusal::Malformed));
            assert_eq!(read, refused, "{line}");
        }
    }

    #[test]
    fn a_missing_member_is_malformed_even_where_null_is_allowed() {
        let left_out = [
            (request_members(), "candidates"),
            (request_members(), "expected_usd_micros"),
            (request_members(), "session"),
            (request_members(), "session_sha256"),
            (request_members(), "work"),
            (grant_members(), "agent"),
            (grant_members(), "pool"),
            (grant_members(), "pool_sha256"),
            (grant_members(), "profile"),
            (grant_members(), "as_of"),
            (wait_members(), "as_of"),
            (deny_members(), "work"),
            (deny_members(), "as_of"),
            (close_deny_members(), "work"),
            (close_deny_members(), "as_of"),
            (close_members(), "cost_usd_micros"),
            (close_members(), "tokens"),
            (close_members(), "session"),
            (close_members(), "session_sha256"),
            (close_members(), "resets_at"),
        ];
        for (members, name) in left_out {
            let whole = refusals_of(member_line(&members).as_bytes());
            assert_eq!(whole, type_refusals(&members, None), "{name}");
            let line = member_line(&without_member(&members, name));
            let read = refusals_of(line.as_bytes());
            let refused = type_refusals(&members, Some(Refusal::Malformed));
            assert_eq!(read, refused, "{name}: {line}");
        }
        let missing_candidate_fields = [
            r#"[{"model":"claude-opus","model_sha256":null}]"#,
            r#"[{"agent":"claude","model_sha256":null}]"#,
            r#"[{"agent":"claude","model":"claude-opus"}]"#,
        ];
        for candidates in missing_candidate_fields {
            let line = member_line(&with_member(&request_members(), "candidates", candidates));
            assert_eq!(
                parse_request(line.as_bytes()),
                Err(Refusal::Malformed),
                "{line}"
            );
        }
        let missing_token_fields = [
            r#"{"output":1,"cache_creation_input":null,"cache_read_input":null,"reasoning_output":null}"#,
            r#"{"input":1,"cache_creation_input":null,"cache_read_input":null,"reasoning_output":null}"#,
            r#"{"input":1,"output":null,"cache_read_input":null,"reasoning_output":null}"#,
            r#"{"input":1,"output":null,"cache_creation_input":null,"reasoning_output":null}"#,
            r#"{"input":1,"output":null,"cache_creation_input":null,"cache_read_input":null}"#,
        ];
        for tokens in missing_token_fields {
            let line = member_line(&with_member(&close_members(), "tokens", tokens));
            assert_eq!(
                parse_close(line.as_bytes()),
                Err(Refusal::Malformed),
                "{line}"
            );
        }
    }

    #[test]
    fn a_repeated_member_is_malformed() {
        let request = with_member(&request_members(), "session", &quoted("sess-1"));
        let line = member_line(&request);
        let read = parse_request(line.as_bytes()).expect("each member once");
        assert_eq!(read.session(), Some(&Name::of("sess-1")));
        for name in ["work", "session"] {
            let once = request.iter().find(|(member, _)| *member == name);
            let raw = once.map(|(_, raw)| raw.clone()).expect("listed");
            let mut twice = request.clone();
            twice.push((name, raw));
            let line = member_line(&twice);
            let read = parse_request(line.as_bytes());
            assert_eq!(read, Err(Refusal::Malformed), "{line}");
        }
    }

    #[test]
    fn a_refusal_holds_no_text_from_the_line() {
        let markers = ["zq-marker-71", "zq-value-93"];
        let request = request_members();
        let close = close_members();
        let versioned = with_member(&request, "protocol", &quoted("zq-value-93"));
        let numbered = with_member(&request, "type", "7");
        let typed = with_member(&request, "type", &quoted("zq-value-93"));
        let priced = with_member(&request, "expected_usd_micros", &quoted("zq-value-93"));
        let misnamed = with_member(&request, "work", &quoted("zq-marker-71!"));
        let misnamed = with_member(&misnamed, "session", &quoted("zq-value-93"));
        let bad_candidates = with_member(
            &request,
            "candidates",
            r#"[{"agent":"zq-marker-71!","model":"zq-value-93","model_sha256":null}]"#,
        );
        let extra_in_candidate = with_member(
            &request,
            "candidates",
            r#"[{"agent":"claude","model":"zq-value-93","model_sha256":null,"zq-marker-71":1}]"#,
        );
        let bad_tokens = with_member(
            &close,
            "tokens",
            r#"{"input":"zq-value-93","output":null,"cache_creation_input":null,"cache_read_input":null,"reasoning_output":null,"zq-marker-71":null}"#,
        );
        let bad_close_session = with_member(&close, "outcome", &quoted("not-started"));
        let bad_close_session = with_member(&bad_close_session, "grant", &quoted("zq-marker-71"));
        let bad_close_session = with_member(&bad_close_session, "session", &quoted("zq-value-93"));
        let both_close_session = with_member(&close, "session", &quoted("zq-marker-71"));
        let both_close_session = with_member(
            &both_close_session,
            "session_sha256",
            &quoted("zq-value-93"),
        );
        let req_malformed = type_refusals(&request, Some(Refusal::Malformed));
        let close_malformed = type_refusals(&close, Some(Refusal::Malformed));
        let lines = [
            (with_markers(&versioned), [Some(Refusal::Unreadable); 4]),
            (with_markers(&numbered), [Some(Refusal::Malformed); 4]),
            (with_markers(&typed), [Some(Refusal::UnknownType); 4]),
            (with_markers(&request), req_malformed),
            (with_markers(&priced), req_malformed),
            (misnamed, req_malformed),
            (bad_candidates, req_malformed),
            (extra_in_candidate, req_malformed),
            (bad_tokens, close_malformed),
            (bad_close_session, close_malformed),
            (both_close_session, close_malformed),
        ];
        for (members, refusals) in lines {
            let line = member_line(&members);
            for marker in markers {
                assert!(line.contains(marker), "{marker} in {line}");
            }
            let read = refusals_of(line.as_bytes());
            for refusal in read.into_iter().flatten() {
                let shown = format!("{refusal} {refusal:?}");
                for marker in markers {
                    assert!(!shown.contains(marker), "{marker} in {shown}");
                }
            }
            assert_eq!(read, refusals, "{line}");
        }
    }

    #[test]
    fn every_refusal_has_its_own_reason() {
        let version = Refusal::UnsupportedVersion { found: 2 };
        let refusals = [
            (Refusal::LineTooLong, "line-too-long"),
            (Refusal::Unreadable, "unreadable"),
            (version, "unsupported-version"),
            (Refusal::UnknownType, "unknown-type"),
            (Refusal::Malformed, "malformed"),
        ];
        for (refusal, reason) in refusals {
            assert_eq!(Some(refusal.reason()), Token::new(reason), "{refusal:?}");
        }
        for found in [0, 1, 2, u32::MAX] {
            let reason = Refusal::UnsupportedVersion { found }.reason();
            assert_eq!(reason.as_str(), "unsupported-version", "{found}");
        }
        let mut given: Vec<String> = refusals
            .iter()
            .map(|(refusal, _)| refusal.reason().as_str().to_owned())
            .collect();
        given.sort();
        given.dedup();
        assert_eq!(given.len(), 5);
    }

    #[test]
    fn text_is_written_in_printable_ascii_one_way() {
        let text = "\"\\\u{7f}\n\u{1b}\u{202e}\u{1f600}\u{e9}";
        let base = listed_request();
        let request = Request::new(
            base.work().clone(),
            base.class().clone(),
            base.candidates().clone(),
            base.expected(),
            Some(Name::of(text)),
        )
        .expect("single-candidate request with session");
        let written = concat!(
            r#"{"protocol":1,"type":"request","work":"w-1","class":"build","#,
            r#""candidates":[{"agent":"claude","model":"claude-opus","model_sha256":null}],"#,
            r#""expected_usd_micros":null,"#,
            r#""session":"\"\\\u007f\u000a\u001b\u202e\ud83d\ude00\u00e9","#,
            r#""session_sha256":null}"#,
        );
        let line = request.render();
        assert_eq!(line, written);
        let printable = line.bytes().all(|byte| (0x20..=0x7e).contains(&byte));
        assert!(printable, "{line}");
        assert_eq!(parse_request(line.as_bytes()), Ok(request));
    }

    #[test]
    fn text_reads_back_exactly_whatever_escapes_spell_it() {
        let request = request_members();
        let spellings = [
            (r#""\n""#, "\n"),
            (r#""\u000a""#, "\n"),
            ("\"\u{e9}\"", "\u{e9}"),
            (r#""\u00e9""#, "\u{e9}"),
        ];
        for (raw, text) in spellings {
            let line = member_line(&with_member(&request, "session", raw));
            let read = parse_request(line.as_bytes()).expect("the session reads");
            assert_eq!(read.session(), Some(&Name::of(text)), "{line}");
        }
    }

    #[test]
    fn the_longest_message_of_each_type_fits_one_line() {
        let token = listed_token(&"t".repeat(MAX_TOKEN_BYTES));
        let name = Name::of(&"\u{1}".repeat(MAX_NAME_TEXT_BYTES));
        assert_eq!(name.text().map(str::len), Some(MAX_NAME_TEXT_BYTES));
        let profile = Profile::new(&"\u{1}".repeat(MAX_PROFILE_BYTES));
        assert!(profile.is_some(), "the longest profile is built");
        let most = UsdMicros::new(MAX_USD_MICROS);
        assert!(most.is_some(), "the most dollars are built");
        let max_count = TokenCount::new(1_000_000_000_000);
        let max_usage = TokenUsage::new(max_count, max_count, max_count, max_count, max_count);
        assert!(max_usage.is_some(), "the largest token usage is built");
        let last = listed_time(LAST_SECOND);
        let single_candidate = Candidates::new(vec![Candidate {
            agent: token.clone(),
            model: name.clone(),
        }])
        .expect("one candidate");
        let resumed_request = Request::new(
            token.clone(),
            token.clone(),
            single_candidate,
            most,
            Some(name.clone()),
        )
        .expect("resumed request");
        let line = one_line(resumed_request.render());
        assert!(line.bytes().all(|byte| (0x20..=0x7e).contains(&byte)));
        assert!(line.len() <= PUBLISHED_LINE_BYTES);
        assert_eq!(parse_request(line.as_bytes()), Ok(resumed_request));
        let sixteen_candidates = Candidates::new(
            (0..16)
                .map(|i| Candidate {
                    agent: listed_token(&format!("{i:02}{}", "a".repeat(MAX_TOKEN_BYTES - 2))),
                    model: name.clone(),
                })
                .collect(),
        )
        .expect("16 distinct candidates");
        assert_eq!(sixteen_candidates.len(), 16);
        let wide_request =
            Request::new(token.clone(), token.clone(), sixteen_candidates, most, None)
                .expect("16-candidate request");
        let line = one_line(wide_request.render());
        assert!(line.bytes().all(|byte| (0x20..=0x7e).contains(&byte)));
        assert!(line.len() <= PUBLISHED_LINE_BYTES);
        assert_eq!(parse_request(line.as_bytes()), Ok(wide_request));
        let deny = Deny {
            work: Some(token.clone()),
            reason: token.clone(),
            at: last,
            as_of: Some(last),
        };
        let workless = CloseDeny {
            reason: token.clone(),
            at: last,
            as_of: Some(last),
        };
        let pool = name.clone();
        let answers = [
            Answer::Grant(Grant {
                work: token.clone(),
                grant: token.clone(),
                agent: token.clone(),
                binding: Some(Binding { pool, profile }),
                at: last,
                as_of: Some(last),
            }),
            Answer::Wait(Wait {
                work: token.clone(),
                until: last,
                reason: token.clone(),
                at: last,
                as_of: Some(last),
            }),
            Answer::Deny(deny),
        ];
        for answer in answers {
            let line = one_line(answer.render());
            assert!(line.bytes().all(|byte| (0x20..=0x7e).contains(&byte)));
            assert!(line.len() <= PUBLISHED_LINE_BYTES);
            assert_eq!(parse_answer(line.as_bytes()), Ok(answer));
        }
        let resets_at = Some(last);
        let close = Close::new(
            token.clone(),
            Outcome::Limited { resets_at },
            most,
            max_usage,
            Some(name),
        )
        .expect("longest close");
        let line = one_line(close.render());
        assert!(line.bytes().all(|byte| (0x20..=0x7e).contains(&byte)));
        assert!(line.len() <= PUBLISHED_LINE_BYTES);
        assert!(line.contains(r#""tokens":{"input":1000000000000,"output":1000000000000,"cache_creation_input":1000000000000,"cache_read_input":1000000000000,"reasoning_output":1000000000000}"#));
        assert_eq!(parse_close(line.as_bytes()), Ok(close));
        let closed = Closed {
            grant: token,
            at: last,
        };
        for answer in [CloseAnswer::Closed(closed), CloseAnswer::Deny(workless)] {
            let line = one_line(answer.render());
            assert!(line.bytes().all(|byte| (0x20..=0x7e).contains(&byte)));
            assert!(line.len() <= PUBLISHED_LINE_BYTES);
            assert_eq!(parse_close_answer(line.as_bytes()), Ok(answer));
        }
    }

    #[test]
    fn every_type_renders_to_one_line_that_reads_back_equal() {
        let by_digest = |letter: &str| Name::of(&letter.repeat(1_025));
        let sessions = [None, Some(Name::of("sess-1")), Some(by_digest("s"))];
        for model in [Name::of("claude-opus"), by_digest("m")] {
            for session in &sessions {
                for expected in [None, UsdMicros::new(2_193_900)] {
                    let candidates = Candidates::new(vec![Candidate {
                        agent: listed_token("claude"),
                        model: model.clone(),
                    }])
                    .expect("one candidate");
                    let request = Request::new(
                        listed_token("w-1"),
                        listed_token("build"),
                        candidates,
                        expected,
                        session.clone(),
                    )
                    .expect("single-candidate request");
                    let line = one_line(request.render());
                    assert_eq!(parse_request(line.as_bytes()), Ok(request), "{line}");
                }
            }
        }
        let multi = Candidates::new(vec![
            Candidate {
                agent: listed_token("claude"),
                model: Name::of("claude-opus"),
            },
            Candidate {
                agent: listed_token("codex"),
                model: by_digest("m"),
            },
        ])
        .expect("two candidates");
        let multi_request = Request::new(
            listed_token("w-1"),
            listed_token("build"),
            multi,
            UsdMicros::new(2_193_900),
            None,
        )
        .expect("multi-candidate request");
        let line = one_line(multi_request.render());
        assert_eq!(parse_request(line.as_bytes()), Ok(multi_request), "{line}");
        let bound = |pool, profile| Some(Binding { pool, profile });
        let profile = Profile::new("/home/u/.claude-b");
        let bindings = [
            None,
            bound(Name::of("claude-max-b"), None),
            bound(Name::of("claude-max-b"), profile.clone()),
            bound(by_digest("p"), profile),
        ];
        let mut answers = vec![Answer::Wait(listed_wait())];
        for binding in bindings {
            let grant = Grant {
                binding,
                ..listed_grant()
            };
            answers.push(Answer::Grant(grant));
        }
        let workless = Deny {
            work: None,
            ..listed_deny()
        };
        answers.push(Answer::Deny(listed_deny()));
        answers.push(Answer::Deny(workless));
        let reading = Some(listed_time(1_796_704_200));
        let mut close_answers = Vec::new();
        for as_of in [None, reading] {
            let deny = CloseDeny {
                as_of,
                ..listed_close_deny()
            };
            close_answers.push(CloseAnswer::Deny(deny));
        }
        for answer in answers {
            for as_of in [None, reading] {
                let answer = answer_as_of(answer.clone(), as_of);
                let line = one_line(answer.render());
                assert_eq!(parse_answer(line.as_bytes()), Ok(answer), "{line}");
            }
        }
        let reset = Some(listed_time(1_796_720_400));
        let outcomes = [
            Outcome::Held,
            Outcome::NotHeld,
            Outcome::Limited { resets_at: None },
            Outcome::Limited { resets_at: reset },
            Outcome::NotStarted,
            Outcome::Unknown,
        ];
        let token_variants = [
            None,
            TokenUsage::new(
                TokenCount::new(42_000),
                TokenCount::new(8_500),
                TokenCount::new(12_000),
                TokenCount::new(310_000),
                None,
            ),
            TokenUsage::new(
                TokenCount::new(10),
                TokenCount::new(20),
                TokenCount::new(30),
                TokenCount::new(40),
                TokenCount::new(15),
            ),
        ];
        for outcome in outcomes {
            for cost in [None, UsdMicros::new(0), UsdMicros::new(2_193_900)] {
                for &tokens in &token_variants {
                    for session in &sessions {
                        if outcome == Outcome::NotStarted && session.is_some() {
                            continue;
                        }
                        let close =
                            Close::new(listed_token("g-1"), outcome, cost, tokens, session.clone())
                                .expect("valid close");
                        let line = one_line(close.render());
                        assert_eq!(parse_close(line.as_bytes()), Ok(close), "{line}");
                    }
                }
            }
        }
        let closed = Closed {
            grant: listed_token("g-1"),
            at: listed_time(1_796_706_600),
        };
        close_answers.push(CloseAnswer::Closed(closed));
        for answer in close_answers {
            let line = one_line(answer.render());
            assert_eq!(parse_close_answer(line.as_bytes()), Ok(answer), "{line}");
        }
    }

    #[test]
    fn a_grant_binds_a_pool_or_nothing_and_never_a_profile_alone() {
        let grant = grant_members();
        let path = quoted("/home/u/.claude-b");
        let no_pool = with_member(&grant, "pool", "null");
        let line = member_line(&with_member(&no_pool, "profile", &path));
        let read = parse_answer(line.as_bytes());
        assert_eq!(read, Err(Refusal::Malformed), "{line}");
        let line = member_line(&grant);
        let Ok(Answer::Grant(pooled)) = parse_answer(line.as_bytes()) else {
            panic!("a grant with a pool and no profile reads: {line}");
        };
        let pool = Name::of("claude-max-b");
        let profile = None;
        assert_eq!(pooled.binding, Some(Binding { pool, profile }));
        let line = member_line(&with_member(&grant, "profile", &path));
        let Ok(Answer::Grant(profiled)) = parse_answer(line.as_bytes()) else {
            panic!("a grant with a pool and a profile reads: {line}");
        };
        let pool = Name::of("claude-max-b");
        let profile = Profile::new("/home/u/.claude-b");
        assert_eq!(profiled.binding, Some(Binding { pool, profile }));
        let line = member_line(&no_pool);
        let Ok(Answer::Grant(unbound)) = parse_answer(line.as_bytes()) else {
            panic!("a grant with neither reads: {line}");
        };
        assert_eq!(unbound.binding, None);
    }

    #[test]
    fn a_wait_names_its_time() {
        let wait = wait_members();
        let line = member_line(&wait);
        let Ok(Answer::Wait(read)) = parse_answer(line.as_bytes()) else {
            panic!("a wait with its time reads: {line}");
        };
        assert_eq!(read.until, listed_time(1_796_720_400));
        assert_eq!(read, listed_wait());
        let lines = [
            member_line(&with_member(&wait, "until", "null")),
            member_line(&without_member(&wait, "until")),
        ];
        for line in lines {
            let read = parse_answer(line.as_bytes());
            assert_eq!(read, Err(Refusal::Malformed), "{line}");
        }
    }

    #[test]
    fn an_answer_may_rest_on_no_dated_reading() {
        let reading = Some(listed_time(1_796_704_200));
        let dated = quoted("2026-12-08T04:30:00Z");
        let answers = [
            (Answer::Grant(listed_grant()), grant_members()),
            (Answer::Wait(listed_wait()), wait_members()),
            (Answer::Deny(listed_deny()), deny_members()),
        ];
        for (undated, members) in answers {
            let line = undated.render();
            assert!(line.contains("\"as_of\":null"), "{line}");
            assert_eq!(line, member_line(&members));
            assert_eq!(parse_answer(line.as_bytes()), Ok(undated.clone()));
            let answer = answer_as_of(undated, reading);
            let line = answer.render();
            let expected = member_line(&with_member(&members, "as_of", &dated));
            assert_eq!(line, expected);
            assert_eq!(parse_answer(line.as_bytes()), Ok(answer));
        }
    }

    #[test]
    fn only_a_limited_close_carries_a_reset() {
        let reset = quoted("2026-12-08T09:00:00Z");
        let close = with_member(&close_members(), "resets_at", &reset);
        for word in ["held", "not-held", "not-started", "unknown"] {
            let line = member_line(&with_member(&close, "outcome", &quoted(word)));
            let read = parse_close(line.as_bytes());
            assert_eq!(read, Err(Refusal::Malformed), "{line}");
        }
        let limited = with_member(&close, "outcome", &quoted("limited"));
        let at = Some(listed_time(1_796_720_400));
        for (raw, resets_at) in [(reset, at), (String::from("null"), None)] {
            let line = member_line(&with_member(&limited, "resets_at", &raw));
            let read = parse_close(line.as_bytes()).expect("a limited close");
            assert_eq!(read.outcome(), Outcome::Limited { resets_at }, "{line}");
        }
    }

    #[test]
    fn the_rendered_lines_are_the_ones_section_27_gives() {
        let section = include_str!("../../design/27_design_capacity_protocol.md");
        let in_section = |what: &str, rendered: &str| {
            let found = section.lines().any(|line| line == rendered);
            assert!(found, "no line of section 27 is the {what}: {rendered}");
        };
        let work = listed_token("run-01m9:build");
        let resumed_candidates = Candidates::new(vec![Candidate {
            agent: listed_token("claude-code"),
            model: Name::of("claude-opus-5-5"),
        }])
        .expect("one candidate");
        let request = Request::new(
            work.clone(),
            listed_token("implement"),
            resumed_candidates,
            UsdMicros::new(2_500_000),
            Some(Name::of("sess-\u{dc}NI-0042")),
        )
        .expect("resumed request");
        let fresh_candidates = Candidates::new(vec![
            Candidate {
                agent: listed_token("claude-code"),
                model: Name::of("claude-opus-5-5"),
            },
            Candidate {
                agent: listed_token("antigravity"),
                model: Name::of("claude-opus-5-5"),
            },
        ])
        .expect("two candidates");
        let fresh_request = Request::new(
            listed_token("run-01m9:implement"),
            listed_token("implement"),
            fresh_candidates,
            UsdMicros::new(2_500_000),
            None,
        )
        .expect("fresh multi-candidate request");
        let pool = Name::of("claude-max-b");
        let profile = Profile::new(r"C:\Users\ci\.claude-b");
        let grant = Answer::Grant(Grant {
            work: work.clone(),
            grant: listed_token("g-0001"),
            agent: listed_token("claude-code"),
            binding: Some(Binding { pool, profile }),
            at: listed_time(1_796_704_200),
            as_of: Some(listed_time(1_796_703_912)),
        });
        let wait = Answer::Wait(Wait {
            work: work.clone(),
            until: listed_time(1_796_720_400),
            reason: listed_token("pools-busy"),
            at: listed_time(1_796_704_200),
            as_of: None,
        });
        let deny = Answer::Deny(Deny {
            work: Some(work),
            reason: listed_token("work-open"),
            at: listed_time(1_796_704_260),
            as_of: None,
        });
        let resets_at = Some(listed_time(1_796_720_400));
        let tokens = TokenUsage::new(
            TokenCount::new(42_000),
            TokenCount::new(8_500),
            TokenCount::new(12_000),
            TokenCount::new(310_000),
            None,
        );
        let close = Close::new(
            listed_token("g-0001"),
            Outcome::Limited { resets_at },
            UsdMicros::new(2_193_900),
            tokens,
            Some(Name::of("sess-\u{dc}NI-0042")),
        )
        .expect("close");
        let closed = CloseAnswer::Closed(Closed {
            grant: listed_token("g-0001"),
            at: listed_time(1_796_706_600),
        });
        let line = request.render();
        in_section("request", &line);
        assert_eq!(parse_request(line.as_bytes()), Ok(request), "request");
        let line = fresh_request.render();
        in_section("multi-candidate request", &line);
        assert_eq!(
            parse_request(line.as_bytes()),
            Ok(fresh_request),
            "multi-candidate request"
        );
        for (what, answer) in [("grant", grant), ("wait", wait), ("deny", deny)] {
            let line = answer.render();
            in_section(what, &line);
            assert_eq!(parse_answer(line.as_bytes()), Ok(answer), "{what}");
        }
        let line = close.render();
        in_section("close", &line);
        assert_eq!(parse_close(line.as_bytes()), Ok(close), "close");
        let line = closed.render();
        in_section("closed answer", &line);
        assert_eq!(parse_close_answer(line.as_bytes()), Ok(closed), "closed");
    }

    #[test]
    fn candidates_enforce_bounds_and_unique_agents() {
        let candidate = |agent: &str, model: &str| Candidate {
            agent: listed_token(agent),
            model: Name::of(model),
        };

        assert_eq!(Candidates::new(Vec::new()), None);

        let one = candidate("claude", "claude-opus");
        let single = Candidates::new(vec![one.clone()]).expect("one candidate is valid");
        assert_eq!(single.len(), 1);
        assert!(!single.is_empty());
        assert_eq!(single.first(), &one);
        assert!(single.contains_agent(&listed_token("claude")));
        assert!(!single.contains_agent(&listed_token("codex")));

        let sixteen_vec: Vec<Candidate> = (0..16)
            .map(|i| candidate(&format!("agent-{i}"), &format!("model-{i}")))
            .collect();
        let expected_first = candidate("agent-0", "model-0");
        let sixteen = Candidates::new(sixteen_vec).expect("16 distinct candidates are valid");
        assert_eq!(sixteen.len(), 16);
        assert!(!sixteen.is_empty());
        assert_eq!(sixteen.first(), &expected_first);
        for i in 0..16 {
            assert!(sixteen.contains_agent(&listed_token(&format!("agent-{i}"))));
        }
        assert!(!sixteen.contains_agent(&listed_token("agent-16")));

        let seventeen: Vec<Candidate> = (0..17)
            .map(|i| candidate(&format!("agent-{i}"), &format!("model-{i}")))
            .collect();
        assert_eq!(Candidates::new(seventeen), None);

        let adjacent_first = vec![candidate("claude", "m1"), candidate("claude", "m2")];
        assert_eq!(Candidates::new(adjacent_first), None);

        let adjacent_rest = vec![
            candidate("claude", "m1"),
            candidate("codex", "m1"),
            candidate("codex", "m2"),
        ];
        assert_eq!(Candidates::new(adjacent_rest), None);

        let non_adjacent_first = vec![
            candidate("claude", "m1"),
            candidate("codex", "m2"),
            candidate("claude", "m3"),
        ];
        assert_eq!(Candidates::new(non_adjacent_first), None);

        let non_adjacent_rest = vec![
            candidate("claude", "m1"),
            candidate("codex", "m2"),
            candidate("copilot", "m3"),
            candidate("codex", "m4"),
        ];
        assert_eq!(Candidates::new(non_adjacent_rest), None);
    }

    #[test]
    fn candidates_preserve_order_and_reject_duplicate_agents() {
        let a = Candidate {
            agent: listed_token("claude"),
            model: Name::of("claude-opus"),
        };
        let b = Candidate {
            agent: listed_token("codex"),
            model: Name::of("gpt-5.4"),
        };
        let c = Candidate {
            agent: listed_token("copilot"),
            model: Name::of("claude-opus"),
        };

        let ab = Candidates::new(vec![a.clone(), b.clone()]).expect("[a, b] is valid");
        let ba = Candidates::new(vec![b.clone(), a.clone()]).expect("[b, a] is valid");
        assert_ne!(ab, ba);
        assert_eq!(ab.first(), &a);
        assert_eq!(ba.first(), &b);

        let abc = Candidates::new(vec![a.clone(), b.clone(), c.clone()]).expect("[a, b, c]");
        assert_eq!(abc.first(), &a);
        assert_eq!(abc.len(), 3);
        assert!(!abc.is_empty());

        let via_iter: Vec<&Candidate> = abc.iter().collect();
        assert_eq!(via_iter, vec![&a, &b, &c]);

        let mut via_for = Vec::new();
        for item in &abc {
            via_for.push(item);
        }
        assert_eq!(via_for, vec![&a, &b, &c]);

        let duplicate = Candidate {
            agent: listed_token("claude"),
            model: Name::of("claude-sonnet"),
        };
        assert_eq!(Candidates::new(vec![a.clone(), duplicate.clone()]), None);
        assert_eq!(Candidates::new(vec![a, b, duplicate]), None);
    }

    #[test]
    fn token_counts_and_usage_enforce_bounds_and_reasoning_subset() {
        let count = |n: u64| TokenCount::new(n).expect("count within MAX_TOKENS");

        let zero = count(0);
        assert_eq!(zero.get(), 0);
        let max = count(MAX_TOKENS);
        assert_eq!(max.get(), MAX_TOKENS);
        assert_eq!(TokenCount::new(MAX_TOKENS + 1), None);
        assert_eq!(TokenCount::new(u64::MAX), None);
        assert!(zero < count(1));
        assert!(count(1) < max);

        assert_eq!(TokenUsage::new(None, None, None, None, None), None);

        let only_input = TokenUsage::new(Some(zero), None, None, None, None)
            .expect("single input field is valid");
        assert_eq!(only_input.input(), Some(zero));
        assert_eq!(only_input.output(), None);
        assert_eq!(only_input.cache_creation_input(), None);
        assert_eq!(only_input.cache_read_input(), None);
        assert_eq!(only_input.reasoning_output(), None);

        let only_output = TokenUsage::new(None, Some(zero), None, None, None)
            .expect("single output field is valid");
        assert_eq!(only_output.input(), None);
        assert_eq!(only_output.output(), Some(zero));
        assert_eq!(only_output.cache_creation_input(), None);
        assert_eq!(only_output.cache_read_input(), None);
        assert_eq!(only_output.reasoning_output(), None);

        let only_cache_create = TokenUsage::new(None, None, Some(zero), None, None)
            .expect("single cache_creation_input field is valid");
        assert_eq!(only_cache_create.input(), None);
        assert_eq!(only_cache_create.output(), None);
        assert_eq!(only_cache_create.cache_creation_input(), Some(zero));
        assert_eq!(only_cache_create.cache_read_input(), None);
        assert_eq!(only_cache_create.reasoning_output(), None);

        let only_cache_read = TokenUsage::new(None, None, None, Some(zero), None)
            .expect("single cache_read_input field is valid");
        assert_eq!(only_cache_read.input(), None);
        assert_eq!(only_cache_read.output(), None);
        assert_eq!(only_cache_read.cache_creation_input(), None);
        assert_eq!(only_cache_read.cache_read_input(), Some(zero));
        assert_eq!(only_cache_read.reasoning_output(), None);

        let only_reasoning_zero = TokenUsage::new(None, None, None, None, Some(zero))
            .expect("single reasoning_output field with output None is valid");
        assert_eq!(only_reasoning_zero.input(), None);
        assert_eq!(only_reasoning_zero.output(), None);
        assert_eq!(only_reasoning_zero.cache_creation_input(), None);
        assert_eq!(only_reasoning_zero.cache_read_input(), None);
        assert_eq!(only_reasoning_zero.reasoning_output(), Some(zero));

        let reasoning_without_output =
            TokenUsage::new(Some(count(100)), None, None, None, Some(max))
                .expect("reasoning_output is accepted when output is None");
        assert_eq!(reasoning_without_output.input(), Some(count(100)));
        assert_eq!(reasoning_without_output.output(), None);
        assert_eq!(reasoning_without_output.reasoning_output(), Some(max));

        let equal = TokenUsage::new(None, Some(count(500)), None, None, Some(count(500)))
            .expect("reasoning_output == output is valid");
        assert_eq!(equal.output(), Some(count(500)));
        assert_eq!(equal.reasoning_output(), Some(count(500)));

        let equal_zero =
            TokenUsage::new(None, Some(zero), None, None, Some(zero)).expect("0 == 0 is valid");
        assert_eq!(equal_zero.output(), Some(zero));
        assert_eq!(equal_zero.reasoning_output(), Some(zero));

        let equal_max = TokenUsage::new(None, Some(max), None, None, Some(max))
            .expect("MAX_TOKENS == MAX_TOKENS is valid");
        assert_eq!(equal_max.output(), Some(max));
        assert_eq!(equal_max.reasoning_output(), Some(max));

        assert_eq!(
            TokenUsage::new(None, Some(zero), None, None, Some(count(1))),
            None
        );
        assert_eq!(
            TokenUsage::new(None, Some(count(500)), None, None, Some(count(501))),
            None
        );
        assert_eq!(
            TokenUsage::new(
                Some(count(1_000)),
                Some(count(500)),
                Some(count(10)),
                Some(count(20)),
                Some(count(501)),
            ),
            None
        );

        let all_five = TokenUsage::new(
            Some(count(10)),
            Some(count(50)),
            Some(count(20)),
            Some(count(30)),
            Some(count(40)),
        )
        .expect("all five fields with reasoning_output <= output are valid");
        assert_eq!(all_five.input(), Some(count(10)));
        assert_eq!(all_five.output(), Some(count(50)));
        assert_eq!(all_five.cache_creation_input(), Some(count(20)));
        assert_eq!(all_five.cache_read_input(), Some(count(30)));
        assert_eq!(all_five.reasoning_output(), Some(count(40)));
    }

    #[test]
    fn a_resumed_request_requires_exactly_one_candidate() {
        let one = Candidates::new(vec![Candidate {
            agent: listed_token("claude"),
            model: Name::of("claude-opus"),
        }])
        .expect("one candidate");
        let two = Candidates::new(vec![
            Candidate {
                agent: listed_token("claude"),
                model: Name::of("claude-opus"),
            },
            Candidate {
                agent: listed_token("codex"),
                model: Name::of("gpt-5"),
            },
        ])
        .expect("two candidates");
        let three = Candidates::new(vec![
            Candidate {
                agent: listed_token("claude"),
                model: Name::of("claude-opus"),
            },
            Candidate {
                agent: listed_token("codex"),
                model: Name::of("gpt-5"),
            },
            Candidate {
                agent: listed_token("copilot"),
                model: Name::of("claude-opus"),
            },
        ])
        .expect("three candidates");
        let text_session = Name::of("sess-1");
        let digest_hex = text_session.sha256();
        let digest_session = Name::from_sha256(&digest_hex).expect("valid digest");

        for candidates in [&two, &three] {
            for session in [&text_session, &digest_session] {
                assert_eq!(
                    Request::new(
                        listed_token("w-1"),
                        listed_token("build"),
                        candidates.clone(),
                        None,
                        Some(session.clone()),
                    ),
                    None
                );
            }
        }

        for session in [&text_session, &digest_session] {
            let resumed = Request::new(
                listed_token("w-1"),
                listed_token("build"),
                one.clone(),
                None,
                Some(session.clone()),
            )
            .expect("single candidate with session succeeds");
            let line = one_line(resumed.render());
            assert_eq!(parse_request(line.as_bytes()), Ok(resumed), "{line}");
        }

        let fresh_two = Request::new(listed_token("w-1"), listed_token("build"), two, None, None)
            .expect("two candidates with no session succeeds");
        let line = one_line(fresh_two.render());
        let parsed = parse_request(line.as_bytes()).expect("fresh multi-candidate parses");
        assert_eq!(parsed, fresh_two);
        assert_eq!(parsed.candidates().len(), 2);
        assert_eq!(parsed.session(), None);

        let two_raw = concat!(
            r#"[{"agent":"claude","model":"claude-opus","model_sha256":null},"#,
            r#"{"agent":"codex","model":"gpt-5","model_sha256":null}]"#,
        );
        let three_raw = concat!(
            r#"[{"agent":"claude","model":"claude-opus","model_sha256":null},"#,
            r#"{"agent":"codex","model":"gpt-5","model_sha256":null},"#,
            r#"{"agent":"copilot","model":"claude-opus","model_sha256":null}]"#,
        );
        for candidates_raw in [two_raw, three_raw] {
            let base = with_member(&request_members(), "candidates", candidates_raw);
            let with_text = with_member(&base, "session", &quoted("sess-1"));
            let with_digest = with_member(&base, "session_sha256", &quoted(&digest_hex));
            for members in [with_text, with_digest] {
                let line = member_line(&members);
                assert_eq!(
                    parse_request(line.as_bytes()),
                    Err(Refusal::Malformed),
                    "{line}"
                );
            }
        }
    }

    #[test]
    fn nested_candidates_and_tokens_reject_arrays_missing_unknown_and_duplicate_keys() {
        let candidate_array_lines = [
            r#"[["claude","opus",null]]"#,
            r#"[{"agent":"claude","model":"claude-opus","model_sha256":null},["codex","gpt-5",null]]"#,
        ];
        for raw in candidate_array_lines {
            assert!(
                serde_json::from_str::<BoundedCandidates>(raw).is_err(),
                "{raw}"
            );
            let line = member_line(&with_member(&request_members(), "candidates", raw));
            assert_eq!(
                parse_request(line.as_bytes()),
                Err(Refusal::Malformed),
                "{line}"
            );
        }

        let token_non_objects = [
            r#"[100,200,null,null,null]"#,
            "100",
            r#""tokens""#,
            "true",
            "[]",
        ];
        for raw in token_non_objects {
            let line = member_line(&with_member(&close_members(), "tokens", raw));
            assert_eq!(
                parse_close(line.as_bytes()),
                Err(Refusal::Malformed),
                "{line}"
            );
        }

        let bad_candidates_shapes = ["null", "{}", r#""claude""#, "1", "true", "[]"];
        for raw in bad_candidates_shapes {
            let line = member_line(&with_member(&request_members(), "candidates", raw));
            assert_eq!(
                parse_request(line.as_bytes()),
                Err(Refusal::Malformed),
                "{line}"
            );
        }

        let make_candidates_raw = |count: usize| -> String {
            let entries: Vec<String> = (0..count)
                .map(|i| {
                    format!(r#"{{"agent":"agent-{i}","model":"model-{i}","model_sha256":null}}"#)
                })
                .collect();
            format!("[{}]", entries.join(","))
        };
        let sixteen_raw = make_candidates_raw(16);
        let seventeen_raw = make_candidates_raw(17);

        let bounded_sixteen =
            serde_json::from_str::<BoundedCandidates>(&sixteen_raw).expect("16 candidates read");
        assert_eq!(bounded_sixteen.0.len(), 16);
        assert!(serde_json::from_str::<BoundedCandidates>(&seventeen_raw).is_err());

        let sixteen_line =
            member_line(&with_member(&request_members(), "candidates", &sixteen_raw));
        let seventeen_line = member_line(&with_member(
            &request_members(),
            "candidates",
            &seventeen_raw,
        ));
        let raw_sixteen =
            serde_json::from_str::<RawRequest>(&sixteen_line).expect("16-candidate RawRequest");
        assert_eq!(raw_sixteen.candidates.0.len(), 16);
        assert!(serde_json::from_str::<RawRequest>(&seventeen_line).is_err());

        let parsed_sixteen =
            parse_request(sixteen_line.as_bytes()).expect("16 candidates parse cleanly");
        assert_eq!(parsed_sixteen.candidates().len(), 16);
        assert_eq!(
            parse_request(seventeen_line.as_bytes()),
            Err(Refusal::Malformed)
        );

        let same_model_distinct_agents = concat!(
            r#"[{"agent":"claude","model":"shared-model","model_sha256":null},"#,
            r#"{"agent":"codex","model":"shared-model","model_sha256":null}]"#,
        );
        let line = member_line(&with_member(
            &request_members(),
            "candidates",
            same_model_distinct_agents,
        ));
        let parsed = parse_request(line.as_bytes()).expect("distinct agents may share a model");
        assert_eq!(parsed.candidates().len(), 2);

        let duplicate_agents = [
            concat!(
                r#"[{"agent":"claude","model":"m1","model_sha256":null},"#,
                r#"{"agent":"claude","model":"m2","model_sha256":null}]"#,
            ),
            concat!(
                r#"[{"agent":"claude","model":"m1","model_sha256":null},"#,
                r#"{"agent":"codex","model":"m2","model_sha256":null},"#,
                r#"{"agent":"codex","model":"m3","model_sha256":null}]"#,
            ),
            concat!(
                r#"[{"agent":"claude","model":"m1","model_sha256":null},"#,
                r#"{"agent":"codex","model":"m2","model_sha256":null},"#,
                r#"{"agent":"claude","model":"m3","model_sha256":null}]"#,
            ),
        ];
        for raw in duplicate_agents {
            let line = member_line(&with_member(&request_members(), "candidates", raw));
            assert_eq!(
                parse_request(line.as_bytes()),
                Err(Refusal::Malformed),
                "{line}"
            );
        }

        let valid_first = r#"{"agent":"claude","model":"claude-opus","model_sha256":null}"#;
        let bad_candidate_objects = [
            r#"{"model":"gpt-5","model_sha256":null}"#,
            r#"{"agent":"codex","model_sha256":null}"#,
            r#"{"agent":"codex","model":"gpt-5"}"#,
            r#"{"agent":"codex","model":"gpt-5","model_sha256":null,"extra":null}"#,
            r#"{"agent":"codex","agent":"codex","model":"gpt-5","model_sha256":null}"#,
            r#"{"agent":"codex","model":"gpt-5","model":"gpt-5","model_sha256":null}"#,
            r#"{"agent":"codex","model":"gpt-5","model_sha256":null,"model_sha256":null}"#,
            r#"{"agent":null,"model":"gpt-5","model_sha256":null}"#,
            r#"{"agent":"-codex","model":"gpt-5","model_sha256":null}"#,
        ];
        for bad in bad_candidate_objects {
            let as_first = format!("[{bad}]");
            let as_second = format!("[{valid_first},{bad}]");
            for raw in [as_first, as_second] {
                let line = member_line(&with_member(&request_members(), "candidates", &raw));
                assert_eq!(
                    parse_request(line.as_bytes()),
                    Err(Refusal::Malformed),
                    "{line}"
                );
            }
        }

        let bad_token_objects = [
            r#"{"output":1,"cache_creation_input":null,"cache_read_input":null,"reasoning_output":null}"#,
            r#"{"input":1,"cache_creation_input":null,"cache_read_input":null,"reasoning_output":null}"#,
            r#"{"input":1,"output":null,"cache_read_input":null,"reasoning_output":null}"#,
            r#"{"input":1,"output":null,"cache_creation_input":null,"reasoning_output":null}"#,
            r#"{"input":1,"output":null,"cache_creation_input":null,"cache_read_input":null}"#,
            r#"{"input":1,"output":null,"cache_creation_input":null,"cache_read_input":null,"reasoning_output":null,"extra":null}"#,
            r#"{"input":1,"input":1,"output":null,"cache_creation_input":null,"cache_read_input":null,"reasoning_output":null}"#,
            r#"{"input":1,"output":2,"output":2,"cache_creation_input":null,"cache_read_input":null,"reasoning_output":null}"#,
            r#"{"input":1,"output":null,"cache_creation_input":3,"cache_creation_input":3,"cache_read_input":null,"reasoning_output":null}"#,
            r#"{"input":1,"output":null,"cache_creation_input":null,"cache_read_input":4,"cache_read_input":4,"reasoning_output":null}"#,
            r#"{"input":1,"output":5,"cache_creation_input":null,"cache_read_input":null,"reasoning_output":5,"reasoning_output":5}"#,
        ];
        for raw in bad_token_objects {
            let line = member_line(&with_member(&close_members(), "tokens", raw));
            assert_eq!(
                parse_close(line.as_bytes()),
                Err(Refusal::Malformed),
                "{line}"
            );
        }
    }

    #[test]
    fn a_grant_requires_agent_even_when_unbound() {
        let bound_profile = Answer::Grant(Grant {
            work: listed_token("w-1"),
            grant: listed_token("g-1"),
            agent: listed_token("codex"),
            binding: Some(Binding {
                pool: Name::of("pool-x"),
                profile: Profile::new("/home/u/.codex-x"),
            }),
            at: listed_time(1_796_706_000),
            as_of: None,
        });
        let bound_digest = Answer::Grant(Grant {
            work: listed_token("w-1"),
            grant: listed_token("g-1"),
            agent: listed_token("codex"),
            binding: Some(Binding {
                pool: Name::of(&"p".repeat(1_025)),
                profile: None,
            }),
            at: listed_time(1_796_706_000),
            as_of: None,
        });
        let unbound = Answer::Grant(Grant {
            work: listed_token("w-1"),
            grant: listed_token("g-1"),
            agent: listed_token("codex"),
            binding: None,
            at: listed_time(1_796_706_000),
            as_of: None,
        });
        for answer in [bound_profile, bound_digest, unbound] {
            let line = one_line(answer.render());
            assert!(line.contains(r#""agent":"codex""#), "{line}");
            assert_eq!(parse_answer(line.as_bytes()), Ok(answer), "{line}");
        }

        let bound_members = grant_members();
        let unbound_members = with_member(&grant_members(), "pool", "null");
        let too_long_agent = quoted(&"a".repeat(129));
        for base in [&bound_members, &unbound_members] {
            let missing = member_line(&without_member(base, "agent"));
            assert_eq!(
                parse_answer(missing.as_bytes()),
                Err(Refusal::Malformed),
                "{missing}"
            );
            for bad_agent in [
                "null",
                "1",
                r#""""#,
                r#""-claude""#,
                r#""claude!""#,
                r#""claude code""#,
                too_long_agent.as_str(),
            ] {
                let line = member_line(&with_member(base, "agent", bad_agent));
                assert_eq!(
                    parse_answer(line.as_bytes()),
                    Err(Refusal::Malformed),
                    "{line}"
                );
            }
        }
    }

    #[test]
    fn token_counts_and_usage_enforce_wire_spelling_and_invariants() {
        assert_eq!(TokenCount::new(0).map(TokenCount::get), Some(0));
        assert_eq!(
            TokenCount::new(1_000_000_000_000).map(TokenCount::get),
            Some(1_000_000_000_000)
        );
        assert_eq!(TokenCount::new(1_000_000_000_001), None);

        let fields = [
            "input",
            "output",
            "cache_creation_input",
            "cache_read_input",
            "reasoning_output",
        ];
        let single_tokens_json = |target: &str, raw: &str| -> String {
            let parts: Vec<String> = fields
                .iter()
                .map(|&field| {
                    let value = if field == target { raw } else { "null" };
                    format!("\"{field}\":{value}")
                })
                .collect();
            format!("{{{}}}", parts.join(","))
        };
        let bad_spellings = [
            "1.0",
            "1.5",
            "1e3",
            "-1",
            "-0",
            r#""5""#,
            "1000000000001",
            "true",
            "{}",
            "[]",
        ];
        for field in fields {
            for raw in bad_spellings {
                let tokens = single_tokens_json(field, raw);
                let line = member_line(&with_member(&close_members(), "tokens", &tokens));
                assert_eq!(
                    parse_close(line.as_bytes()),
                    Err(Refusal::Malformed),
                    "{field}={raw}: {line}"
                );
            }
            for (raw, expected_val) in [("0", 0_u64), ("1000000000000", 1_000_000_000_000_u64)] {
                let tokens = single_tokens_json(field, raw);
                let line = member_line(&with_member(&close_members(), "tokens", &tokens));
                let parsed = parse_close(line.as_bytes()).expect("valid single token field");
                let usage = parsed.tokens().expect("tokens present");
                let got = [
                    usage.input().map(TokenCount::get),
                    usage.output().map(TokenCount::get),
                    usage.cache_creation_input().map(TokenCount::get),
                    usage.cache_read_input().map(TokenCount::get),
                    usage.reasoning_output().map(TokenCount::get),
                ];
                let want = fields.map(|f| (f == field).then_some(expected_val));
                assert_eq!(got, want, "{field}={raw}");
                assert_eq!(parsed.render(), line);
            }
        }

        let null_line = member_line(&close_members());
        let parsed_null = parse_close(null_line.as_bytes()).expect("null tokens parses");
        assert_eq!(parsed_null.tokens(), None);

        let all_null_tokens = r#"{"input":null,"output":null,"cache_creation_input":null,"cache_read_input":null,"reasoning_output":null}"#;
        let line = member_line(&with_member(&close_members(), "tokens", all_null_tokens));
        assert_eq!(parse_close(line.as_bytes()), Err(Refusal::Malformed));

        let distinct = TokenUsage::new(
            TokenCount::new(10),
            TokenCount::new(50),
            TokenCount::new(20),
            TokenCount::new(30),
            TokenCount::new(40),
        )
        .expect("five distinct counts");
        let close = Close::new(
            listed_token("g-1"),
            Outcome::Held,
            None,
            Some(distinct),
            None,
        )
        .expect("close with distinct tokens");
        let rendered = one_line(close.render());
        assert!(
            rendered.contains(
                r#""tokens":{"input":10,"output":50,"cache_creation_input":20,"cache_read_input":30,"reasoning_output":40}"#
            ),
            "{rendered}"
        );
        let parsed = parse_close(rendered.as_bytes()).expect("distinct tokens roundtrip");
        assert_eq!(parsed, close);
        assert_eq!(parsed.tokens(), Some(distinct));

        let invalid_reasoning = [
            r#"{"input":null,"output":100,"cache_creation_input":null,"cache_read_input":null,"reasoning_output":101}"#,
            r#"{"input":null,"output":0,"cache_creation_input":null,"cache_read_input":null,"reasoning_output":1}"#,
        ];
        for tokens in invalid_reasoning {
            let line = member_line(&with_member(&close_members(), "tokens", tokens));
            assert_eq!(
                parse_close(line.as_bytes()),
                Err(Refusal::Malformed),
                "{line}"
            );
        }

        let valid_reasoning = [
            (
                r#"{"input":null,"output":100,"cache_creation_input":null,"cache_read_input":null,"reasoning_output":100}"#,
                Some(100),
                Some(100),
            ),
            (
                r#"{"input":null,"output":0,"cache_creation_input":null,"cache_read_input":null,"reasoning_output":0}"#,
                Some(0),
                Some(0),
            ),
            (
                r#"{"input":null,"output":1000000000000,"cache_creation_input":null,"cache_read_input":null,"reasoning_output":1000000000000}"#,
                Some(1_000_000_000_000),
                Some(1_000_000_000_000),
            ),
            (
                r#"{"input":null,"output":null,"cache_creation_input":null,"cache_read_input":null,"reasoning_output":50}"#,
                None,
                Some(50),
            ),
        ];
        for (tokens, want_out, want_reasoning) in valid_reasoning {
            let line = member_line(&with_member(&close_members(), "tokens", tokens));
            let parsed = parse_close(line.as_bytes()).expect("valid reasoning_output");
            let usage = parsed.tokens().expect("tokens present");
            assert_eq!(usage.output().map(TokenCount::get), want_out, "{line}");
            assert_eq!(
                usage.reasoning_output().map(TokenCount::get),
                want_reasoning,
                "{line}"
            );
            assert_eq!(parsed.render(), line);
        }
    }

    #[test]
    fn a_not_started_close_refuses_a_session() {
        let text_session = Name::of("sess-1");
        let digest_hex = text_session.sha256();
        let digest_session = Name::from_sha256(&digest_hex).expect("valid digest");

        for session in [&text_session, &digest_session] {
            assert_eq!(
                Close::new(
                    listed_token("g-1"),
                    Outcome::NotStarted,
                    None,
                    None,
                    Some(session.clone()),
                ),
                None
            );
        }

        let not_started_none =
            Close::new(listed_token("g-1"), Outcome::NotStarted, None, None, None)
                .expect("not-started with no session succeeds");
        let line = one_line(not_started_none.render());
        assert_eq!(parse_close(line.as_bytes()), Ok(not_started_none));

        let base = with_member(&close_members(), "outcome", &quoted("not-started"));
        let with_text = member_line(&with_member(&base, "session", &quoted("sess-1")));
        let with_digest = member_line(&with_member(&base, "session_sha256", &quoted(&digest_hex)));
        for line in [with_text, with_digest] {
            assert_eq!(
                parse_close(line.as_bytes()),
                Err(Refusal::Malformed),
                "{line}"
            );
        }

        let allowed_outcomes = [
            Outcome::Held,
            Outcome::NotHeld,
            Outcome::Limited { resets_at: None },
            Outcome::Limited {
                resets_at: Some(listed_time(1_796_720_400)),
            },
            Outcome::Unknown,
        ];
        for outcome in allowed_outcomes {
            for session in [&text_session, &digest_session] {
                let close = Close::new(
                    listed_token("g-1"),
                    outcome,
                    None,
                    None,
                    Some(session.clone()),
                )
                .expect("non-not-started outcome accepts session");
                assert_eq!(close.session(), Some(session));
                let line = one_line(close.render());
                assert_eq!(parse_close(line.as_bytes()), Ok(close), "{line}");
            }
        }
    }

    #[test]
    fn a_close_session_follows_name_exclusivity_and_bounds() {
        let digest_hex = Name::of("sess-1").sha256();
        let both = with_member(&close_members(), "session", &quoted("sess-1"));
        let both = with_member(&both, "session_sha256", &quoted(&digest_hex));
        let line = member_line(&both);
        assert_eq!(parse_close(line.as_bytes()), Err(Refusal::Malformed));

        let too_long = quoted(&"s".repeat(1_025));
        let line = member_line(&with_member(&close_members(), "session", &too_long));
        assert_eq!(parse_close(line.as_bytes()), Err(Refusal::Malformed));

        let fits_text = "s".repeat(1_024);
        let line = member_line(&with_member(
            &close_members(),
            "session",
            &quoted(&fits_text),
        ));
        let parsed = parse_close(line.as_bytes()).expect("1024-byte close session succeeds");
        assert_eq!(parsed.session(), Some(&Name::of(&fits_text)));
        assert_eq!(parsed.render(), line);

        let short_digest = digest_hex.chars().take(63).collect::<String>();
        let long_digest = format!("{digest_hex}0");
        let upper_digest = digest_hex.to_uppercase();
        let bad_hex_digest = format!("g{}", "0".repeat(63));
        for bad in [short_digest, long_digest, upper_digest, bad_hex_digest] {
            let line = member_line(&with_member(
                &close_members(),
                "session_sha256",
                &quoted(&bad),
            ));
            assert_eq!(
                parse_close(line.as_bytes()),
                Err(Refusal::Malformed),
                "{bad}"
            );
        }

        let tricky = "\"\\\u{7f}\n\u{1b}\u{202e}\u{1f600}\u{e9}";
        let escaped = r#"\"\\\u007f\u000a\u001b\u202e\ud83d\ude00\u00e9"#;

        let multi_candidates = Candidates::new(vec![
            Candidate {
                agent: listed_token("claude"),
                model: Name::of("claude-opus"),
            },
            Candidate {
                agent: listed_token("codex"),
                model: Name::of(tricky),
            },
        ])
        .expect("two candidates with escaped model");
        let req = Request::new(
            listed_token("w-1"),
            listed_token("build"),
            multi_candidates,
            None,
            None,
        )
        .expect("request with escaped candidate model");
        let req_line = one_line(req.render());
        assert!(
            req_line.contains(&format!(r#""model":"{escaped}""#)),
            "{req_line}"
        );
        assert!(
            req_line.bytes().all(|byte| (0x20..=0x7e).contains(&byte)),
            "{req_line}"
        );
        assert_eq!(parse_request(req_line.as_bytes()), Ok(req));

        let alt_model_line = member_line(&with_member(
            &request_members(),
            "candidates",
            "[{\"agent\":\"claude\",\"model\":\"m-\u{e9}\\n\",\"model_sha256\":null}]",
        ));
        let parsed_alt_model =
            parse_request(alt_model_line.as_bytes()).expect("alternate model escapes read");
        assert_eq!(
            parsed_alt_model.candidates().first().model,
            Name::of("m-\u{e9}\n")
        );

        let close = Close::new(
            listed_token("g-1"),
            Outcome::Held,
            None,
            None,
            Some(Name::of(tricky)),
        )
        .expect("close with escaped session");
        let close_line = one_line(close.render());
        assert!(
            close_line.contains(&format!(r#""session":"{escaped}""#)),
            "{close_line}"
        );
        assert!(
            close_line.bytes().all(|byte| (0x20..=0x7e).contains(&byte)),
            "{close_line}"
        );
        assert_eq!(parse_close(close_line.as_bytes()), Ok(close));

        let alt_session_line =
            member_line(&with_member(&close_members(), "session", "\"s-\u{e9}\\n\""));
        let parsed_alt_session =
            parse_close(alt_session_line.as_bytes()).expect("alternate session escapes read");
        assert_eq!(parsed_alt_session.session(), Some(&Name::of("s-\u{e9}\n")));
    }
}
