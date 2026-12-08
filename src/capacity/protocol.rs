//! Extended notes: `docs/internals/capacity/protocol.md`

#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use sha2::{Digest, Sha256};

use crate::util::rfc3339_utc;

pub const VERSION: u32 = 1;
pub const MAX_LINE_BYTES: usize = 1_048_576;
pub const MAX_TOKEN_BYTES: usize = 128;
pub const MAX_NAME_TEXT_BYTES: usize = 1_024;
pub const MAX_PROFILE_BYTES: usize = 98_301;
pub const MAX_USD_MICROS: u64 = 1_000_000_000_000;

// The unix second of 9999-12-31T23:59:59Z.
const LAST_SECOND: u64 = 253_402_300_799;

#[derive(Debug, Clone, PartialEq, Eq)]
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

// Each byte of the digest as two lowercase hex digits, the high half first.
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
        // At or above zero, `round` takes an exact half up.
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub work: Token,
    pub class: Token,
    pub agent: Token,
    pub model: Name,
    pub expected: Option<UsdMicros>,
    pub session: Option<Name>,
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Close {
    pub grant: Token,
    pub outcome: Outcome,
    pub cost: Option<UsdMicros>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Closed {
    pub grant: Token,
    pub at: Time,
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
    Deny(Deny),
}

impl Request {
    pub fn render(&self) -> String {
        let mut line = Line::open("request");
        line.text("work", Some(self.work.as_str()));
        line.text("class", Some(self.class.as_str()));
        line.text("agent", Some(self.agent.as_str()));
        line.name("model", "model_sha256", Some(&self.model));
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
    pub fn render(&self) -> String {
        let mut line = Line::open("close");
        line.text("grant", Some(self.grant.as_str()));
        line.text("outcome", Some(self.outcome.word()));
        line.number("cost_usd_micros", self.cost.map(UsdMicros::get));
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
        let mut line = Line::open("deny");
        line.text("work", self.work.as_ref().map(Token::as_str));
        line.text("reason", Some(self.reason.as_str()));
        line.time("at", Some(self.at));
        line.time("as_of", self.as_of);
        line.close()
    }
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

// One message line as it is written: its members in order, joined by a comma, each name and
// value joined by a colon, and no whitespace outside a string.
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

    // A name's two members: the text and null, null and the digest, or null and null.
    fn name(&mut self, member: &str, digest_member: &str, value: Option<&Name>) {
        let (text, digest) = match value {
            Some(Name(NameForm::Text(text))) => (Some(text.as_str()), None),
            Some(Name(NameForm::Digest(digest))) => (None, Some(digest.as_str())),
            None => (None, None),
        };
        self.text(member, text);
        self.text(digest_member, digest);
    }

    fn close(mut self) -> String {
        self.0.push('}');
        self.0
    }
}

// Every string of a line, quoted: a quotation mark or a backslash after a backslash, each
// character outside U+0020 to U+007E as a backslash, `u` and four lowercase hex digits for each
// of its UTF-16 code units, and every other character as itself. No short escape.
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
