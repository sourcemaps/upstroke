use sha2::{Digest, Sha256};

use crate::util::rfc3339_utc;

pub const VERSION: u32 = 1;
pub const MAX_LINE_BYTES: usize = 1_048_576;
pub const MAX_TOKEN_BYTES: usize = 128;
pub const MAX_NAME_TEXT_BYTES: usize = 1_024;
pub const MAX_PROFILE_BYTES: usize = 98_301;
pub const MAX_USD_MICROS: u64 = 1_000_000_000_000;
/// Maximum number of offered `(agent, model)` candidates (`16`) in a [`super::Request`] (design §27).
pub const MAX_CANDIDATES: usize = 16;
/// Upper bound (`1_000_000_000_000`) on any single [`TokenCount`] reported in a [`super::Close`]
/// (design §27).
pub const MAX_TOKENS: u64 = 1_000_000_000_000;

pub(super) const LAST_SECOND: u64 = 253_402_300_799;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Token(pub(super) String);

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
pub struct Name(pub(super) NameForm);

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum NameForm {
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

    pub(super) fn text(self) -> String {
        rfc3339_utc(self.0)
    }
}

/// One offered `(agent, model)` candidate in a capacity [`super::Request`] (design §27).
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

/// Grant-local token counts reported on [`super::Close`], carrying at least one present count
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
