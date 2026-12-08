//! Extended notes: `docs/internals/capacity/protocol.md`

#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use sha2::{Digest, Sha256};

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
}
