#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use serde::Serialize;

use crate::util::rfc3339_utc;

pub const SCHEMA: u64 = 1;

#[derive(Debug, Clone, PartialEq)]
pub struct Document {
    pub asked_at: u64,
    pub pools: Vec<PoolReading>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PoolReading {
    pub pool: String,
    pub agent: String,
    pub account: Option<Account>,
    pub state: PoolState,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Account {
    Profile,
    Default,
}

#[derive(Debug, Clone, PartialEq)]
pub enum PoolState {
    Read(Reading),
    Unavailable(Reason),
    NotAsked(Reason),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Reading {
    pub received_at: u64,
    pub as_of: u64,
    pub windows: Windows,
    pub model_windows: ModelWindows,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Windows {
    pub five_hour: WindowState,
    pub week: WindowState,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ModelWindows {
    Read(Vec<Window>),
    Truncated(Vec<Window>),
    Absent,
    Unreadable,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Window {
    pub model: Model,
    pub state: WindowState,
}

#[derive(Debug, Clone, PartialEq)]
pub enum WindowState {
    Read {
        used_percent: serde_json::Number,
        resets_at: Option<u64>,
    },
    Unreadable,
    Absent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Model {
    Opus,
    Sonnet,
    Haiku,
    Fable,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    NotASubscriptionPool,
    NoWindowReaderForAgent,
    OverrideVariableSet,
    ProfileNotAbsolute,
    ProfileMissing,
    ProfileNotADirectory,
    ProfileUnreadable,
    TooManyAccounts,
    CliNotStarted,
    CliTimedOut,
    CliFailed,
    CliOutputTooLarge,
    CliOutputLost,
    CliAnswerUnrecognised,
    CliReportsWindowsUnavailable,
    CliAnswerUndated,
    CliAnswerStale,
    CliAnswerDatedAhead,
}

impl Model {
    pub fn name(self) -> &'static str {
        match self {
            Model::Opus => "opus",
            Model::Sonnet => "sonnet",
            Model::Haiku => "haiku",
            Model::Fable => "fable",
            Model::Unknown => "unknown",
        }
    }
}

impl Reason {
    pub const ALL: [Reason; 18] = [
        Reason::NotASubscriptionPool,
        Reason::NoWindowReaderForAgent,
        Reason::OverrideVariableSet,
        Reason::ProfileNotAbsolute,
        Reason::ProfileMissing,
        Reason::ProfileNotADirectory,
        Reason::ProfileUnreadable,
        Reason::TooManyAccounts,
        Reason::CliNotStarted,
        Reason::CliTimedOut,
        Reason::CliFailed,
        Reason::CliOutputTooLarge,
        Reason::CliOutputLost,
        Reason::CliAnswerUnrecognised,
        Reason::CliReportsWindowsUnavailable,
        Reason::CliAnswerUndated,
        Reason::CliAnswerStale,
        Reason::CliAnswerDatedAhead,
    ];

    pub fn code(self) -> &'static str {
        match self {
            Reason::NotASubscriptionPool => "not-a-subscription-pool",
            Reason::NoWindowReaderForAgent => "no-window-reader-for-agent",
            Reason::OverrideVariableSet => "override-variable-set",
            Reason::ProfileNotAbsolute => "profile-not-absolute",
            Reason::ProfileMissing => "profile-missing",
            Reason::ProfileNotADirectory => "profile-not-a-directory",
            Reason::ProfileUnreadable => "profile-unreadable",
            Reason::TooManyAccounts => "too-many-accounts",
            Reason::CliNotStarted => "cli-not-started",
            Reason::CliTimedOut => "cli-timed-out",
            Reason::CliFailed => "cli-failed",
            Reason::CliOutputTooLarge => "cli-output-too-large",
            Reason::CliOutputLost => "cli-output-lost",
            Reason::CliAnswerUnrecognised => "cli-answer-unrecognised",
            Reason::CliReportsWindowsUnavailable => "cli-reports-windows-unavailable",
            Reason::CliAnswerUndated => "cli-answer-undated",
            Reason::CliAnswerStale => "cli-answer-stale",
            Reason::CliAnswerDatedAhead => "cli-answer-dated-ahead",
        }
    }
}

impl Document {
    pub fn render_json(&self) -> Result<String, serde_json::Error> {
        let printed = PrintedDocument {
            schema: SCHEMA,
            asked_at: rfc3339_utc(self.asked_at),
            pools: self.pools.iter().map(PrintedPool::from).collect(),
        };
        let json = serde_json::to_string_pretty(&printed)?;
        let mut text = escape_above_ascii(&json);
        text.push('\n');
        Ok(text)
    }
}

#[derive(Serialize)]
struct PrintedDocument<'a> {
    schema: u64,
    asked_at: String,
    pools: Vec<PrintedPool<'a>>,
}

#[derive(Serialize)]
struct PrintedPool<'a> {
    pool: &'a str,
    agent: &'a str,
    account: Option<&'static str>,
    state: &'static str,
    reason: Option<&'static str>,
    received_at: Option<String>,
    as_of: Option<String>,
    age_seconds: Option<u64>,
    model_windows: Option<&'static str>,
    windows: Vec<PrintedWindow<'a>>,
}

#[derive(Serialize)]
struct PrintedWindow<'a> {
    window: &'static str,
    model: Option<&'static str>,
    state: &'static str,
    used_percent: Option<&'a serde_json::Number>,
    resets_at: Option<String>,
}

impl<'a> From<&'a PoolReading> for PrintedPool<'a> {
    fn from(pool: &'a PoolReading) -> Self {
        let row = |window: &'static str, model: Option<Model>, state: &'a WindowState| {
            let (state, used_percent, resets_at) = match state {
                WindowState::Read {
                    used_percent,
                    resets_at,
                } => ("read", Some(used_percent), resets_at.map(rfc3339_utc)),
                WindowState::Unreadable => ("unreadable", None, None),
                WindowState::Absent => ("absent", None, None),
            };
            PrintedWindow {
                window,
                model: model.map(Model::name),
                state,
                used_percent,
                resets_at,
            }
        };
        let (state, reason, reading) = match &pool.state {
            PoolState::Read(reading) => ("read", None, Some(reading)),
            PoolState::Unavailable(reason) => ("unavailable", Some(reason.code()), None),
            PoolState::NotAsked(reason) => ("not-asked", Some(reason.code()), None),
        };
        let mut windows = Vec::new();
        if let Some(read) = reading {
            windows.push(row("five_hour", None, &read.windows.five_hour));
            windows.push(row("week", None, &read.windows.week));
            let listed = match &read.model_windows {
                ModelWindows::Read(listed) | ModelWindows::Truncated(listed) => Some(listed),
                ModelWindows::Absent | ModelWindows::Unreadable => None,
            };
            for window in listed.into_iter().flatten() {
                windows.push(row("week", Some(window.model), &window.state));
            }
        }
        PrintedPool {
            pool: &pool.pool,
            agent: &pool.agent,
            account: pool.account.map(|account| match account {
                Account::Profile => "profile",
                Account::Default => "default",
            }),
            state,
            reason,
            received_at: reading.map(|read| rfc3339_utc(read.received_at)),
            as_of: reading.map(|read| rfc3339_utc(read.as_of)),
            age_seconds: reading.map(|read| read.received_at.saturating_sub(read.as_of)),
            model_windows: reading.map(|read| match read.model_windows {
                ModelWindows::Read(_) => "read",
                ModelWindows::Truncated(_) => "truncated",
                ModelWindows::Absent => "absent",
                ModelWindows::Unreadable => "unreadable",
            }),
            windows,
        }
    }
}

fn escape_above_ascii(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for character in text.chars() {
        if u32::from(character) < 0x7f {
            escaped.push(character);
        } else {
            let mut units = [0; 2];
            for unit in character.encode_utf16(&mut units) {
                escaped.push_str(&format!("\\u{unit:04x}"));
            }
        }
    }
    escaped
}
