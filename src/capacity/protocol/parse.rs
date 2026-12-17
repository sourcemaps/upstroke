use std::fmt;
use std::marker::PhantomData;
use std::str::from_utf8;

use serde::Deserialize;
use serde::de::value::MapAccessDeserializer;
use serde::de::{self, Deserializer, MapAccess, SeqAccess, Visitor};
use thiserror::Error;

use crate::topology::events::strict::required;

use super::super::usage::unix_from_rfc3339;
use super::types::{
    Candidate, Candidates, MAX_CANDIDATES, MAX_LINE_BYTES, MAX_NAME_TEXT_BYTES, Name, Profile,
    Time, Token, TokenCount, TokenUsage, UsdMicros, VERSION,
};
use super::{
    Answer, Binding, Close, CloseAnswer, CloseDeny, Closed, Deny, Grant, Outcome, Request, Wait,
};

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

pub(super) struct BoundedCandidates(pub(super) Vec<RawCandidate>);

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
pub(super) struct RawCandidate {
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
pub(super) struct RawRequest {
    protocol: u32,
    #[serde(rename = "type")]
    kind: String,
    work: String,
    class: String,
    pub(super) candidates: BoundedCandidates,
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
