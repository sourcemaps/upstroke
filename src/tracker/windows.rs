//! Subscription window reader for `upstroke capacity --windows` (DESIGN.md §13).
//!
//! Supports three agents on the host runner: Claude Code, Codex, and
//! Antigravity. Before starting any CLI, the reader snapshots the process
//! environment for per-agent override and directory checks and strips every
//! variable whose name starts with one of the six prefixes `CLAUDE`,
//! `ANTHROPIC`, `CODEX`, `OPENAI`, `GEMINI`, or `GOOGLE` (matched with the
//! platform's key case).
//!
//! Claude Code and Codex report used percentages directly and their numbers
//! are preserved verbatim; Antigravity is the explicit conversion exception,
//! inverting `remaining_fraction` in `[0, 1]` to `used_percent` rounded to
//! hundredths of a percent (with whole percentages emitted as JSON integers).

#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::ffi::{OsStr, OsString};
use std::io::ErrorKind;
use std::path::PathBuf;
use std::time::Duration;

use serde::Serialize;

use crate::agent::ProcessOutput;
use crate::capacity::{Pool, PoolKind};
use crate::error::{ProcessFate, UpstrokeError};
use crate::runner::host::{HostEnvironment, HostRunner, KeyCase};
use crate::runner::{Runner, RunnerCall, RunnerRequest};
use crate::topology::events::RunnerKind;
use crate::util::rfc3339_utc;

mod antigravity;
mod claude;
mod codex;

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
    pub as_of: Option<u64>,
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

/// Rolling duration of a model-scoped quota window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowPeriod {
    FiveHour,
    Week,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Window {
    /// Rolling duration (`"five_hour"` or `"week"`) reported for this model window.
    pub period: WindowPeriod,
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
    /// Shared quota bucket across multiple hosted third-party models (such as Antigravity's Claude/GPT group), rather than a single model.
    ThirdParty,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    NotASubscriptionPool,
    NoWindowReaderForAgent,
    RunnerIsContainer,
    ProfileNotSupportedForAgent,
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

impl WindowPeriod {
    /// Wire name for this quota window period (`"five_hour"` or `"week"`).
    pub fn name(self) -> &'static str {
        match self {
            Self::FiveHour => "five_hour",
            Self::Week => "week",
        }
    }
}

impl Model {
    pub fn name(self) -> &'static str {
        match self {
            Model::Opus => "opus",
            Model::Sonnet => "sonnet",
            Model::Haiku => "haiku",
            Model::Fable => "fable",
            Model::ThirdParty => "third_party",
            Model::Unknown => "unknown",
        }
    }
}

impl Reason {
    pub const ALL: [Reason; 20] = [
        Reason::NotASubscriptionPool,
        Reason::NoWindowReaderForAgent,
        Reason::RunnerIsContainer,
        Reason::ProfileNotSupportedForAgent,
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
            Reason::RunnerIsContainer => "runner-is-container",
            Reason::ProfileNotSupportedForAgent => "profile-not-supported-for-agent",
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
                windows.push(row(window.period.name(), Some(window.model), &window.state));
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
            as_of: reading.and_then(|read| read.as_of.map(rfc3339_utc)),
            age_seconds: reading.and_then(|read| {
                read.as_of
                    .map(|as_of| read.received_at.saturating_sub(as_of))
            }),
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

pub(super) fn escape_above_ascii(text: &str) -> String {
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

pub(super) fn escape_warning(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '\\' => escaped.push_str("\\\\"),
            '\0'..='\u{1f}' => escaped.push_str(&format!("\\u{:04x}", u32::from(character))),
            _ => escaped.push(character),
        }
    }
    escape_above_ascii(&escaped)
}

pub fn host_runner(base: Vec<(OsString, OsString)>) -> HostRunner {
    HostRunner::new().with_environment(HostEnvironment::with_base(base, KeyCase::current()))
}

pub(crate) fn read<R: Runner>(
    pools: &[Pool],
    runner: RunnerKind,
    environment: Vec<(OsString, OsString)>,
    case: KeyCase,
    start: impl FnOnce(Vec<(OsString, OsString)>) -> R,
    now: &dyn Fn() -> u64,
) -> Result<Document, UpstrokeError> {
    let asked_at = now();
    let snapshot = Snapshot {
        claude: Ambient::of(
            &environment,
            case,
            &[
                "CLAUDE_CODE_OAUTH_TOKEN",
                "ANTHROPIC_API_KEY",
                "CLAUDE_SECURESTORAGE_CONFIG_DIR",
            ],
            Some("CLAUDE_CONFIG_DIR"),
        ),
        codex: Ambient::of(
            &environment,
            case,
            &["CODEX_API_KEY", "OPENAI_API_KEY", "CODEX_ACCESS_TOKEN"],
            Some("CODEX_HOME"),
        ),
        antigravity: Ambient::of(
            &environment,
            case,
            &["GEMINI_API_KEY", "GOOGLE_API_KEY"],
            None,
        ),
    };
    let stripped: Vec<(OsString, OsString)> = environment
        .into_iter()
        .filter(|(name, _)| !stripped_name(case, name))
        .collect();
    let mut keys = Vec::new();
    let mut slots = Vec::new();
    let mut readings = Vec::new();
    for pool in pools {
        let (account, key) = placed(pool, runner, &snapshot);
        let slot = key.and_then(|key| slot_of(&mut keys, pool.agent.as_str(), key, &pool.name));
        readings.push(PoolReading {
            pool: pool.name.clone(),
            agent: pool.agent.clone(),
            account,
            state: match slot {
                Ok(_) => PoolState::Unavailable(Reason::CliNotStarted),
                Err(reason) => PoolState::NotAsked(reason),
            },
        });
        slots.push(slot.ok());
    }
    if !keys.is_empty() {
        let runner = start(stripped);
        let claude = |agent: &str| agent == crate::agent::claude::ADAPTER_ID;
        let first = keys.iter().enumerate().filter(|(_, key)| claude(key.0));
        let then = keys.iter().enumerate().filter(|(_, key)| !claude(key.0));
        for (position, (agent, directory, name)) in first.chain(then) {
            let ordinal = keys
                .iter()
                .take(position)
                .filter(|(earlier, _, _)| earlier == agent)
                .count();
            let state = ask(&runner, agent, ordinal, directory.as_ref(), name, now)?;
            for (reading, slot) in readings.iter_mut().zip(&slots) {
                if *slot == Some(position) {
                    reading.state = state.clone();
                }
            }
        }
    }
    Ok(Document {
        asked_at,
        pools: readings,
    })
}

struct Snapshot {
    claude: Ambient,
    codex: Ambient,
    antigravity: Ambient,
}

struct Ambient {
    overridden: bool,
    inherited: Option<PathBuf>,
}

impl Ambient {
    fn of(
        environment: &[(OsString, OsString)],
        case: KeyCase,
        overrides: &[&str],
        directory: Option<&str>,
    ) -> Self {
        let overridden = environment.iter().any(|(name, _)| {
            overrides
                .iter()
                .copied()
                .any(|key| case.same_key(name, OsStr::new(key)))
        });
        let inherited = directory.and_then(|directory| {
            environment
                .iter()
                .find(|(name, _)| case.same_key(name, OsStr::new(directory)))
                .map(|(_, value)| PathBuf::from(value))
        });
        Ambient {
            overridden,
            inherited,
        }
    }

    fn relative(&self) -> bool {
        self.inherited
            .as_ref()
            .is_some_and(|directory| !directory.is_absolute())
    }
}

fn stripped_name(case: KeyCase, name: &OsStr) -> bool {
    let bytes = name.as_encoded_bytes();
    let prefixes = ["CLAUDE", "ANTHROPIC", "CODEX", "OPENAI", "GEMINI", "GOOGLE"];
    prefixes.into_iter().any(|prefix| {
        let Some(head) = bytes.get(..prefix.len()) else {
            return false;
        };
        match case {
            KeyCase::Sensitive => head == prefix.as_bytes(),
            KeyCase::Insensitive => head.eq_ignore_ascii_case(prefix.as_bytes()),
        }
    })
}

fn placed(
    pool: &Pool,
    runner: RunnerKind,
    snapshot: &Snapshot,
) -> (Option<Account>, Result<Option<PathBuf>, Reason>) {
    if pool.kind != PoolKind::SubscriptionWindow {
        return (None, Err(Reason::NotASubscriptionPool));
    }
    let supported = matches!(
        pool.agent.as_str(),
        crate::agent::claude::ADAPTER_ID
            | crate::agent::codex::ADAPTER_ID
            | crate::agent::antigravity::ADAPTER_ID
    );
    if !supported {
        return (None, Err(Reason::NoWindowReaderForAgent));
    }
    if runner == RunnerKind::Container {
        let account = match pool.profile {
            Some(_) => Account::Profile,
            None => Account::Default,
        };
        return (Some(account), Err(Reason::RunnerIsContainer));
    }
    match pool.agent.as_str() {
        crate::agent::codex::ADAPTER_ID => {
            let ambient = &snapshot.codex;
            if pool.profile.is_some() {
                let refused = Err(Reason::ProfileNotSupportedForAgent);
                return (Some(Account::Profile), refused);
            }
            let key = if ambient.overridden {
                Err(Reason::OverrideVariableSet)
            } else if ambient.relative() {
                Err(Reason::ProfileNotAbsolute)
            } else {
                Ok(ambient.inherited.clone())
            };
            (Some(Account::Default), key)
        }
        crate::agent::antigravity::ADAPTER_ID => {
            if pool.profile.is_some() {
                let refused = Err(Reason::ProfileNotSupportedForAgent);
                return (Some(Account::Profile), refused);
            }
            let key = if snapshot.antigravity.overridden {
                Err(Reason::OverrideVariableSet)
            } else {
                Ok(None)
            };
            (Some(Account::Default), key)
        }
        crate::agent::claude::ADAPTER_ID => {
            let ambient = &snapshot.claude;
            let overridden = ambient.overridden;
            match pool.profile.as_deref() {
                Some(profile) => (Some(Account::Profile), profile_key(profile, overridden)),
                None if overridden => (Some(Account::Default), Err(Reason::OverrideVariableSet)),
                None if ambient.relative() => {
                    (Some(Account::Default), Err(Reason::ProfileNotAbsolute))
                }
                None => (Some(Account::Default), Ok(ambient.inherited.clone())),
            }
        }
        _ => (None, Err(Reason::NoWindowReaderForAgent)),
    }
}

fn profile_key(profile: &str, overridden: bool) -> Result<Option<PathBuf>, Reason> {
    if overridden {
        return Err(Reason::OverrideVariableSet);
    }
    let directory = PathBuf::from(profile);
    if !directory.is_absolute() {
        return Err(Reason::ProfileNotAbsolute);
    }
    match std::fs::metadata(&directory) {
        Ok(metadata) if metadata.is_dir() => Ok(Some(directory)),
        Ok(_) => Err(Reason::ProfileNotADirectory),
        Err(error) if error.kind() == ErrorKind::NotFound => Err(Reason::ProfileMissing),
        Err(_) => Err(Reason::ProfileUnreadable),
    }
}

fn slot_of<'a>(
    keys: &mut Vec<(&'a str, Option<PathBuf>, &'a str)>,
    agent: &'a str,
    key: Option<PathBuf>,
    name: &'a str,
) -> Result<usize, Reason> {
    let text = key.as_deref().map(std::path::Path::as_os_str);
    let found = keys.iter().position(|(known_agent, known, _)| {
        *known_agent == agent && known.as_deref().map(std::path::Path::as_os_str) == text
    });
    if let Some(position) = found {
        return Ok(position);
    }
    let accounts = keys
        .iter()
        .filter(|(known_agent, _, _)| *known_agent == agent)
        .count();
    if accounts >= 16 {
        return Err(Reason::TooManyAccounts);
    }
    let position = keys.len();
    keys.push((agent, key, name));
    Ok(position)
}

fn ask<R: Runner>(
    runner: &R,
    agent: &str,
    ordinal: usize,
    directory: Option<&PathBuf>,
    name: &str,
    now: &dyn Fn() -> u64,
) -> Result<PoolState, UpstrokeError> {
    let Some((request, marker)) = request_for(agent, ordinal, directory) else {
        return Ok(PoolState::Unavailable(Reason::CliNotStarted));
    };
    let answer = match marker {
        Some(marker) => {
            runner.run_blocking_with(&request, RunnerCall::default().holding_input_until(marker))
        }
        None => runner.run_blocking_with(&request, RunnerCall::default()),
    };
    let received = now();
    match answer {
        Ok(output) => Ok(state_of(agent, &output, received)),
        Err(error) => match error.fate {
            ProcessFate::Unresolved => Err(unresolved(agent, name)),
            ProcessFate::NeverStarted => Ok(PoolState::Unavailable(Reason::CliNotStarted)),
            ProcessFate::Gone => Ok(PoolState::Unavailable(Reason::CliOutputLost)),
        },
    }
}

fn request_for(
    agent: &str,
    ordinal: usize,
    directory: Option<&PathBuf>,
) -> Option<(RunnerRequest, Option<&'static [u8]>)> {
    let (adapter, program, given, input, marker): (_, _, &[&str], _, _) = match agent {
        crate::agent::claude::ADAPTER_ID => (
            crate::agent::claude::ADAPTER_ID,
            crate::agent::claude::CLI,
            &claude::ARGUMENTS,
            claude::REQUEST,
            None,
        ),
        crate::agent::codex::ADAPTER_ID => (
            crate::agent::codex::ADAPTER_ID,
            crate::agent::codex::CLI,
            &codex::ARGUMENTS,
            codex::REQUEST,
            Some(codex::MARKER),
        ),
        crate::agent::antigravity::ADAPTER_ID => (
            crate::agent::antigravity::ADAPTER_ID,
            crate::agent::antigravity::CLI,
            &antigravity::ARGUMENTS,
            antigravity::REQUEST,
            None,
        ),
        _ => return None,
    };
    let arguments: Vec<String> = given.iter().copied().map(String::from).collect();
    let command = crate::agent::bin::Invocation::named(program)
        .spec(&arguments)
        .ok()?
        .stdin(input);
    let ordinal = u32::try_from(ordinal).ok()?;
    let request =
        crate::agent::probe_request(adapter, command, ordinal, Duration::from_secs(20)).ok()?;
    let request = match directory {
        Some(directory) => request.with_credential_profile(directory.clone()),
        None => request,
    };
    Some((request, marker))
}

fn state_of(agent: &str, output: &ProcessOutput, received: u64) -> PoolState {
    if output.timed_out {
        return PoolState::Unavailable(Reason::CliTimedOut);
    }
    if output.output_limited || output.stdout.len() > super::transport::MAX_BODY_BYTES {
        return PoolState::Unavailable(Reason::CliOutputTooLarge);
    }
    if output.code != Some(0) {
        return PoolState::Unavailable(Reason::CliFailed);
    }
    let reading = match agent {
        crate::agent::claude::ADAPTER_ID => {
            claude::judge(&output.stdout, received).map(|judged| Reading {
                received_at: received,
                as_of: Some(judged.as_of),
                windows: judged.windows,
                model_windows: judged.model_windows,
            })
        }
        crate::agent::codex::ADAPTER_ID => {
            codex::judge(&output.stdout, received).map(|judged| Reading {
                received_at: received,
                as_of: None,
                windows: judged.windows,
                model_windows: judged.model_windows,
            })
        }
        crate::agent::antigravity::ADAPTER_ID => {
            antigravity::judge(&output.stdout, received).map(|judged| Reading {
                received_at: received,
                as_of: None,
                windows: judged.windows,
                model_windows: judged.model_windows,
            })
        }
        _ => Err(Reason::NoWindowReaderForAgent),
    };
    match reading {
        Ok(reading) => PoolState::Read(reading),
        Err(reason) => PoolState::Unavailable(reason),
    }
}

fn unresolved(agent: &str, name: &str) -> UpstrokeError {
    let cli = match agent {
        crate::agent::claude::ADAPTER_ID => "Claude Code",
        crate::agent::codex::ADAPTER_ID => "Codex",
        crate::agent::antigravity::ADAPTER_ID => "Antigravity",
        _ => "the CLI",
    };
    let name = escape_above_ascii(&serde_json::Value::String(name.to_owned()).to_string());
    UpstrokeError::Refused {
        message: format!(
            "the window reader started {cli} for pool {name} and could not establish \
             that every process of that start has ended; one may still be running. No \
             document was printed"
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const NAME: &str = "a\u{1b}b\nc\u{202e}d\u{2028}e\u{7f}f\u{e9}g\u{1f600}h";
    const AGENT: &str = "ag\u{e9}nt\u{1f600}";
    const ASKED_AT: u64 = 1_796_214_060;
    const RECEIVED_AT: u64 = 1_796_214_049;
    const AS_OF: u64 = 1_796_214_048;

    fn pool(name: &str, agent: &str, account: Option<Account>, state: PoolState) -> PoolReading {
        PoolReading {
            pool: String::from(name),
            agent: String::from(agent),
            account,
            state,
        }
    }

    fn reading(received: u64, as_of: u64, windows: Windows, models: ModelWindows) -> PoolState {
        PoolState::Read(Reading {
            received_at: received,
            as_of: Some(as_of),
            windows,
            model_windows: models,
        })
    }

    fn account_windows(five_hour: WindowState, week: WindowState) -> Windows {
        Windows { five_hour, week }
    }

    fn percent(used_percent: serde_json::Number, resets_at: Option<u64>) -> WindowState {
        WindowState::Read {
            used_percent,
            resets_at,
        }
    }

    fn number(text: &str) -> serde_json::Number {
        serde_json::from_str::<serde_json::Number>(text).expect("the text is a JSON number")
    }

    fn render(pools: Vec<PoolReading>) -> String {
        let document = Document {
            asked_at: ASKED_AT,
            pools,
        };
        document.render_json().expect("the document prints")
    }

    fn parse(text: &str) -> serde_json::Value {
        serde_json::from_str::<serde_json::Value>(text).expect("the printed text is JSON")
    }

    fn read_back(pools: Vec<PoolReading>) -> serde_json::Value {
        parse(&render(pools))
    }

    fn members(value: &serde_json::Value, key: &str) -> serde_json::Value {
        let printed = value["pools"].as_array().expect("an array of pools");
        printed
            .iter()
            .map(|entry| entry.get(key).expect("the member is printed").clone())
            .collect()
    }

    #[test]
    fn a_document_lists_every_pool_in_file_order_with_its_state() {
        let absent = account_windows(WindowState::Absent, WindowState::Absent);
        let pools = vec![
            pool(
                "zeta",
                "claude-code",
                Some(Account::Profile),
                reading(RECEIVED_AT, AS_OF, absent, ModelWindows::Absent),
            ),
            pool(
                "alpha",
                "claude-code",
                Some(Account::Default),
                PoolState::Unavailable(Reason::CliTimedOut),
            ),
            pool(
                "mid",
                "codex",
                None,
                PoolState::NotAsked(Reason::NotASubscriptionPool),
            ),
        ];
        let value = read_back(pools);
        assert_eq!(value["schema"], 1);
        assert_eq!(members(&value, "pool"), json!(["zeta", "alpha", "mid"]));
        assert_eq!(
            members(&value, "state"),
            json!(["read", "unavailable", "not-asked"])
        );
        assert_eq!(
            members(&value, "account"),
            json!(["profile", "default", null])
        );
    }

    #[test]
    fn the_printed_document_holds_only_printable_ascii_and_line_feeds() {
        let state = PoolState::NotAsked(Reason::NotASubscriptionPool);
        let text = render(vec![pool(NAME, "claude-code", None, state)]);
        let printable = |byte: u8| byte == b'\n' || (0x20..=0x7e).contains(&byte);
        assert!(text.bytes().all(printable), "{text}");
        assert!(text.ends_with("}\n"), "{text}");
        assert!(!text.ends_with("\n\n"), "{text}");
        assert!(text.contains("\\u001b"), "{text}");
        assert!(text.contains("\\n"), "{text}");
        assert!(text.contains("\\u202e"), "{text}");
        assert!(text.contains("\\u2028"), "{text}");
        assert!(text.contains("\\u007f"), "{text}");
        assert!(text.contains("\\u00e9"), "{text}");
        assert!(text.contains("\\ud83d\\ude00"), "{text}");
    }

    #[test]
    fn a_json_reader_gets_back_the_exact_pool_name_astral_characters_included() {
        let state = PoolState::NotAsked(Reason::NotASubscriptionPool);
        let value = read_back(vec![pool(NAME, AGENT, None, state)]);
        assert_eq!(value["pools"][0]["pool"], NAME);
        assert_eq!(value["pools"][0]["agent"], AGENT);
    }

    #[test]
    fn a_pool_not_read_carries_a_reason_and_no_window_time_or_age() {
        let pools = vec![
            pool(
                "stale",
                "claude-code",
                Some(Account::Default),
                PoolState::Unavailable(Reason::CliAnswerStale),
            ),
            pool(
                "overridden",
                "claude-code",
                Some(Account::Profile),
                PoolState::NotAsked(Reason::OverrideVariableSet),
            ),
        ];
        let value = read_back(pools);
        assert_eq!(value["pools"][0]["reason"], "cli-answer-stale");
        assert_eq!(value["pools"][1]["reason"], "override-variable-set");
        let printed = value["pools"].as_array().expect("an array of pools");
        assert_eq!(printed.len(), 2);
        for entry in printed {
            for member in ["received_at", "as_of", "age_seconds", "model_windows"] {
                assert_eq!(entry.get(member), Some(&json!(null)), "{member}");
            }
            assert_eq!(entry["windows"], json!([]));
        }
    }

    #[test]
    fn a_read_pool_always_lists_five_hour_then_week_each_with_a_state() {
        let fable = Window {
            period: WindowPeriod::Week,
            model: Model::Fable,
            state: percent(serde_json::Number::from(37_u64), Some(1_796_644_800)),
        };
        let max_a = |models: ModelWindows| {
            let account = account_windows(WindowState::Absent, WindowState::Unreadable);
            let state = reading(RECEIVED_AT, AS_OF, account, models);
            vec![pool("max-a", "claude-code", Some(Account::Profile), state)]
        };
        let expected = r#"{
  "schema": 1,
  "asked_at": "2026-12-02T12:21:00Z",
  "pools": [
    {
      "pool": "max-a",
      "agent": "claude-code",
      "account": "profile",
      "state": "read",
      "reason": null,
      "received_at": "2026-12-02T12:20:49Z",
      "as_of": "2026-12-02T12:20:48Z",
      "age_seconds": 1,
      "model_windows": "read",
      "windows": [
        {
          "window": "five_hour",
          "model": null,
          "state": "absent",
          "used_percent": null,
          "resets_at": null
        },
        {
          "window": "week",
          "model": null,
          "state": "unreadable",
          "used_percent": null,
          "resets_at": null
        },
        {
          "window": "week",
          "model": "fable",
          "state": "read",
          "used_percent": 37,
          "resets_at": "2026-12-07T12:00:00Z"
        }
      ]
    }
  ]
}
"#;
        let text = render(max_a(ModelWindows::Read(vec![fable.clone()])));
        assert_eq!(text, expected);
        for (models, shown, count) in [
            (ModelWindows::Absent, "absent", 2),
            (ModelWindows::Unreadable, "unreadable", 2),
            (ModelWindows::Truncated(vec![fable]), "truncated", 3),
        ] {
            let value = read_back(max_a(models));
            let entry = &value["pools"][0];
            assert_eq!(entry["model_windows"], shown);
            let windows = entry["windows"].as_array().expect("an array of windows");
            assert_eq!(windows.len(), count);
            assert_eq!(windows[0]["window"], "five_hour");
            assert_eq!(windows[0]["state"], "absent");
            assert_eq!(windows[1]["window"], "week");
            assert_eq!(windows[1]["state"], "unreadable");
            for window in &windows[2..] {
                assert_eq!(window["model"], "fable");
            }
        }
    }

    #[test]
    fn the_twenty_reason_codes_are_these_in_this_order_and_no_two_alike() {
        let codes = [
            "not-a-subscription-pool",
            "no-window-reader-for-agent",
            "runner-is-container",
            "profile-not-supported-for-agent",
            "override-variable-set",
            "profile-not-absolute",
            "profile-missing",
            "profile-not-a-directory",
            "profile-unreadable",
            "too-many-accounts",
            "cli-not-started",
            "cli-timed-out",
            "cli-failed",
            "cli-output-too-large",
            "cli-output-lost",
            "cli-answer-unrecognised",
            "cli-reports-windows-unavailable",
            "cli-answer-undated",
            "cli-answer-stale",
            "cli-answer-dated-ahead",
        ];
        let printed = Reason::ALL.map(Reason::code);
        assert_eq!(printed, codes);
        let distinct = printed.iter().collect::<std::collections::BTreeSet<_>>();
        assert_eq!(distinct.len(), 20);
        for (reason, code) in Reason::ALL.into_iter().zip(codes) {
            let state = PoolState::NotAsked(reason);
            let value = read_back(vec![pool("p", "claude-code", None, state)]);
            assert_eq!(value["pools"][0]["reason"], code);
        }
    }

    #[test]
    fn times_are_rfc3339_utc_to_the_second_and_the_age_is_received_less_as_of() {
        let early = account_windows(
            percent(serde_json::Number::from(70_u64), Some(1_796_220_600)),
            percent(serde_json::Number::from(74_u64), None),
        );
        let late = account_windows(WindowState::Absent, WindowState::Absent);
        let pools = vec![
            pool(
                "p1",
                "claude-code",
                Some(Account::Profile),
                reading(RECEIVED_AT, 1_796_213_989, early, ModelWindows::Absent),
            ),
            pool(
                "p2",
                "claude-code",
                Some(Account::Profile),
                reading(RECEIVED_AT, 1_796_214_054, late, ModelWindows::Absent),
            ),
        ];
        let value = read_back(pools);
        assert_eq!(value["asked_at"], "2026-12-02T12:21:00Z");
        let first = &value["pools"][0];
        assert_eq!(first["received_at"], "2026-12-02T12:20:49Z");
        assert_eq!(first["as_of"], "2026-12-02T12:19:49Z");
        assert_eq!(first["age_seconds"], 60);
        assert_eq!(first["windows"][0]["window"], "five_hour");
        assert_eq!(first["windows"][0]["resets_at"], "2026-12-02T14:10:00Z");
        assert_eq!(first["windows"][1]["window"], "week");
        assert_eq!(first["windows"][1]["resets_at"], json!(null));
        assert_eq!(value["pools"][1]["age_seconds"], 0);
    }

    #[test]
    fn a_reading_with_no_time_prints_null_for_as_of_and_age() {
        let windows = account_windows(
            WindowState::Absent,
            percent(serde_json::Number::from(40_u64), Some(1_796_644_800)),
        );
        let state = PoolState::Read(Reading {
            received_at: RECEIVED_AT,
            as_of: None,
            windows,
            model_windows: ModelWindows::Absent,
        });
        let value = read_back(vec![pool("codex", CODEX, Some(Account::Default), state)]);
        let entry = &value["pools"][0];
        assert_eq!(entry["agent"], CODEX);
        assert_eq!(entry["state"], "read");
        assert_eq!(entry["received_at"], "2026-12-02T12:20:49Z");
        assert_eq!(entry.get("as_of"), Some(&json!(null)));
        assert_eq!(entry.get("age_seconds"), Some(&json!(null)));
        assert_eq!(entry["model_windows"], "absent");
        let expected = json!([
            {
                "window": "five_hour",
                "model": null,
                "state": "absent",
                "used_percent": null,
                "resets_at": null
            },
            {
                "window": "week",
                "model": null,
                "state": "read",
                "used_percent": 40,
                "resets_at": "2026-12-07T12:00:00Z"
            }
        ]);
        assert_eq!(entry["windows"], expected);
    }

    #[test]
    fn a_percentage_prints_as_the_number_read_never_rounded_or_scaled() {
        let fable = Window {
            period: WindowPeriod::Week,
            model: Model::Fable,
            state: percent(number("25.2500"), None),
        };
        let opus = Window {
            period: WindowPeriod::Week,
            model: Model::Opus,
            state: percent(number("70.0"), None),
        };
        let five_hour = percent(number("70"), None);
        let week = percent(number("25.25"), None);
        let account = account_windows(five_hour, week);
        let models = ModelWindows::Read(vec![fable, opus]);
        let state = reading(RECEIVED_AT, AS_OF, account, models);
        let printed = render(vec![pool("p", "claude-code", None, state)]);
        let lines: Vec<&str> = printed
            .lines()
            .filter(|line| line.contains("\"used_percent\""))
            .collect();
        let expected = [
            "          \"used_percent\": 70,",
            "          \"used_percent\": 25.25,",
            "          \"used_percent\": 25.25,",
            "          \"used_percent\": 70.0,",
        ];
        assert_eq!(lines, expected);
        let value = parse(&printed);
        let windows = &value["pools"][0]["windows"];
        assert_eq!(windows[0]["used_percent"].as_u64(), Some(70));
        assert_eq!(windows[1]["used_percent"].as_f64(), Some(25.25));
        assert_eq!(windows[2]["used_percent"].as_f64(), Some(25.25));
        assert_eq!(windows[3]["used_percent"].as_u64(), None);
        assert_eq!(windows[3]["used_percent"].as_f64(), Some(70.0));
    }

    use std::collections::{BTreeSet, VecDeque};
    use std::path::MAIN_SEPARATOR;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{Mutex, PoisonError};

    use crate::agent::claude::ADAPTER_ID;
    use crate::runner::{AgentId, RunFuture, RunnerCall, RunnerError};

    const SENTINEL: &str = "HOST-ROLES-GET-EVERY-AMBIENT-CREDENTIAL";

    const CHECKED: [(&str, &str); 7] = [
        ("PATH", "/sentinel/bin"),
        ("CODEX_HOME", "/sentinel/codex"),
        ("OPENAI_API_KEY", SENTINEL),
        ("CLAUDE_CONFIG_DIR", "/sentinel/claude"),
        ("CLAUDE_TRACE", "1"),
        ("CLAUDEX", "1"),
        ("ANTHROPIC_BASE_URL", "https://sentinel.example"),
    ];

    type Call = (RunnerRequest, Option<Vec<u8>>);

    struct Recorded<'a> {
        requests: &'a Mutex<Vec<Call>>,
        outcomes: Mutex<VecDeque<Result<ProcessOutput, RunnerError>>>,
        clock: &'a AtomicU64,
        step: u64,
    }

    impl Runner for Recorded<'_> {
        fn run<'a>(&'a self, request: &'a RunnerRequest, call: RunnerCall<'a>) -> RunFuture<'a> {
            let marker = call.into_parts().input_marker.map(<[u8]>::to_vec);
            Box::pin(async move {
                self.requests
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push((request.clone(), marker));
                self.clock.fetch_add(self.step, Ordering::SeqCst);
                self.outcomes
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .pop_front()
                    .expect("an outcome is left for each request")
            })
        }
    }

    struct Asked {
        result: Result<Document, UpstrokeError>,
        started: Vec<Vec<(OsString, OsString)>>,
        requests: Vec<RunnerRequest>,
        markers: Vec<Option<Vec<u8>>>,
    }

    fn claude_pool(name: &str, profile: Option<&str>) -> Pool {
        Pool {
            name: String::from(name),
            kind: PoolKind::SubscriptionWindow,
            agent: String::from(ADAPTER_ID),
            window: Some(Duration::from_secs(5 * 3_600)),
            weekly: true,
            sources: Vec::new(),
            safety_margin: crate::capacity::DEFAULT_SAFETY_MARGIN,
            reserve: crate::capacity::DEFAULT_RESERVE,
            monthly_allowance: crate::capacity::Allowance::Auto,
            endpoint: None,
            profile: profile.map(String::from),
            usage: None,
            usable: true,
        }
    }

    fn output(code: Option<i32>, stdout: &str) -> ProcessOutput {
        ProcessOutput {
            code,
            stdout: String::from(stdout),
            stderr: String::new(),
            duration: Duration::ZERO,
            timed_out: false,
            output_limited: false,
        }
    }

    fn answer(as_of: u64) -> String {
        let five_hour = json!({"utilization": 70, "resets_at": rfc3339_utc(as_of + 3_600)});
        let week = json!({"utilization": 74, "resets_at": rfc3339_utc(as_of + 604_800)});
        let line = json!({
            "type": "control_response",
            "response": {
                "subtype": "success",
                "request_id": claude::REQUEST_ID,
                "response": {
                    "rate_limits_available": true,
                    "rate_limits": {
                        "five_hour": five_hour,
                        "seven_day": week,
                        "seven_day_breakdown": {"as_of": rfc3339_utc(as_of)}
                    }
                }
            }
        });
        format!("{line}\n")
    }

    fn directory(parts: &[&str]) -> String {
        let mut path = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        for part in parts {
            path.push(part);
        }
        let text = path.into_os_string().into_string();
        text.expect("the manifest directory is Unicode")
    }

    fn environment(pairs: &[(&str, &str)]) -> Vec<(OsString, OsString)> {
        pairs
            .iter()
            .map(|&(name, value)| (OsString::from(name), OsString::from(value)))
            .collect()
    }

    fn answered(count: usize) -> Vec<Result<ProcessOutput, RunnerError>> {
        (0..count)
            .map(|_| Ok(output(Some(0), &answer(ASKED_AT))))
            .collect()
    }

    fn profiled(parts: &[&str]) -> Vec<Pool> {
        let mut pools = Vec::new();
        for (index, &part) in parts.iter().enumerate() {
            let name = format!("pool-{index}");
            let profile = directory(&[part]);
            pools.push(claude_pool(&name, Some(profile.as_str())));
        }
        pools
    }

    fn under(parts: &[&str]) -> Vec<Option<PathBuf>> {
        parts
            .iter()
            .map(|&part| Some(PathBuf::from(directory(&[part]))))
            .collect()
    }

    fn ask_with(
        pools: &[Pool],
        variables: &[(&str, &str)],
        case: KeyCase,
        outcomes: Vec<Result<ProcessOutput, RunnerError>>,
        step: u64,
    ) -> Asked {
        ask_under(RunnerKind::Host, pools, variables, case, outcomes, step)
    }

    fn ask_under(
        runner: RunnerKind,
        pools: &[Pool],
        variables: &[(&str, &str)],
        case: KeyCase,
        outcomes: Vec<Result<ProcessOutput, RunnerError>>,
        step: u64,
    ) -> Asked {
        let requests = Mutex::new(Vec::new());
        let clock = AtomicU64::new(ASKED_AT);
        let recorded = Recorded {
            requests: &requests,
            outcomes: Mutex::new(VecDeque::from(outcomes)),
            clock: &clock,
            step,
        };
        let mut started = Vec::new();
        let start = |given: Vec<(OsString, OsString)>| {
            started.push(given);
            recorded
        };
        let now = || clock.load(Ordering::SeqCst);
        let result = read(pools, runner, environment(variables), case, start, &now);
        let seen = requests
            .into_inner()
            .unwrap_or_else(PoisonError::into_inner);
        let (requests, markers) = seen.into_iter().unzip();
        Asked {
            result,
            started,
            requests,
            markers,
        }
    }

    fn received_at(reading: &PoolReading) -> u64 {
        let PoolState::Read(got) = &reading.state else {
            panic!("pool {} is not read: {:?}", reading.pool, reading.state);
        };
        got.received_at
    }

    fn received(document: &Document) -> Vec<u64> {
        document.pools.iter().map(received_at).collect()
    }

    fn states(document: &Document) -> Vec<PoolState> {
        document
            .pools
            .iter()
            .map(|reading| reading.state.clone())
            .collect()
    }

    fn accounts(document: &Document) -> Vec<Option<Account>> {
        document
            .pools
            .iter()
            .map(|reading| reading.account)
            .collect()
    }

    fn credential_profiles(requests: &[RunnerRequest]) -> Vec<Option<PathBuf>> {
        requests
            .iter()
            .map(|request| request.credential_profile.clone())
            .collect()
    }

    fn values_of(pairs: &[(OsString, OsString)], name: &str) -> Vec<OsString> {
        pairs
            .iter()
            .filter(|(held, _)| held == name)
            .map(|(_, value)| value.clone())
            .collect()
    }

    const CODEX: &str = crate::agent::codex::ADAPTER_ID;

    fn codex_pool(name: &str, profile: Option<&str>) -> Pool {
        Pool {
            agent: String::from(CODEX),
            ..claude_pool(name, profile)
        }
    }

    fn codex_answer(percent: u64) -> String {
        let hello = json!({"id": "upstroke-windows-hello", "result": {"platformOs": "linux"}});
        let week = json!({"usedPercent": percent, "windowDurationMins": 10_080});
        let limits = json!({"primary": week, "secondary": null});
        let read = json!({"id": "upstroke-windows-read", "result": {"rateLimits": limits}});
        format!("{hello}\n{read}\n")
    }

    fn codex_answered(count: usize) -> Vec<Result<ProcessOutput, RunnerError>> {
        (0..count)
            .map(|_| Ok(output(Some(0), &codex_answer(40))))
            .collect()
    }

    fn printed(document: &Document, key: &str) -> serde_json::Value {
        let text = document.render_json().expect("the document prints");
        members(&parse(&text), key)
    }

    #[test]
    fn each_account_is_asked_once_and_pools_on_one_directory_share_the_reading() {
        let src = directory(&["src"]);
        let mut pools = profiled(&["src", "docs", "src"]);
        pools.push(claude_pool("default", None));
        let inherited = [("CLAUDE_CONFIG_DIR", src.as_str())];
        let asked = ask_with(&pools, &inherited, KeyCase::Sensitive, answered(2), 1);
        let document = asked.result.expect("the four pools are read");
        let expected = under(&["src", "docs"]);
        assert_eq!(credential_profiles(&asked.requests), expected);
        let expected = [ASKED_AT + 1, ASKED_AT + 2, ASKED_AT + 1, ASKED_AT + 1];
        assert_eq!(received(&document), expected);
        assert_eq!(document.pools[0].state, document.pools[2].state);
        assert_eq!(document.pools[0].state, document.pools[3].state);
        let expected = [
            Some(Account::Profile),
            Some(Account::Profile),
            Some(Account::Profile),
            Some(Account::Default),
        ];
        assert_eq!(accounts(&document), expected);
        assert_eq!(document.asked_at, ASKED_AT);
    }

    #[test]
    fn a_pool_is_asked_under_its_profile_and_a_default_pool_under_the_inherited_directory_or_none()
    {
        let src = directory(&["src"]);
        let docs = directory(&["docs"]);
        let pools = [
            claude_pool("profiled", Some(src.as_str())),
            claude_pool("default", None),
        ];
        let inherited = [("CLAUDE_CONFIG_DIR", docs.as_str())];
        let asked = ask_with(&pools, &inherited, KeyCase::Sensitive, answered(2), 1);
        let document = asked.result.expect("both pools are read");
        assert_eq!(received(&document), [ASKED_AT + 1, ASKED_AT + 2]);
        let expected = under(&["src", "docs"]);
        assert_eq!(credential_profiles(&asked.requests), expected);
        let agent = Some(AgentId::new(ADAPTER_ID));
        for request in &asked.requests {
            assert_eq!(request.agent, agent);
        }
        let expected = [Some(Account::Profile), Some(Account::Default)];
        assert_eq!(accounts(&document), expected);
        let asked = ask_with(&pools, &[], KeyCase::Sensitive, answered(2), 1);
        let document = asked.result.expect("both pools are read");
        assert_eq!(received(&document), [ASKED_AT + 1, ASKED_AT + 2]);
        let expected = [Some(PathBuf::from(src.as_str())), None];
        assert_eq!(credential_profiles(&asked.requests), expected);
    }

    #[test]
    fn each_accounts_request_has_its_own_invocation_identity() {
        let pools = profiled(&["src", "docs", "design"]);
        let asked = ask_with(&pools, &[], KeyCase::Sensitive, answered(3), 1);
        let document = asked.result.expect("the three pools are read");
        let expected = [ASKED_AT + 1, ASKED_AT + 2, ASKED_AT + 3];
        assert_eq!(received(&document), expected);
        assert_eq!(asked.requests.len(), 3);
        let identities: BTreeSet<_> = asked
            .requests
            .iter()
            .map(|request| &request.invocation)
            .collect();
        assert_eq!(identities.len(), 3);
    }

    #[test]
    fn each_accounts_request_carries_its_own_directory() {
        let pools = profiled(&["src", "docs", "src", "design"]);
        let asked = ask_with(&pools, &[], KeyCase::Sensitive, answered(3), 1);
        let document = asked.result.expect("the four pools are read");
        let expected = under(&["src", "docs", "design"]);
        assert_eq!(credential_profiles(&asked.requests), expected);
        let expected = [ASKED_AT + 1, ASKED_AT + 2, ASKED_AT + 1, ASKED_AT + 3];
        assert_eq!(received(&document), expected);
    }

    #[test]
    fn no_pool_is_asked_and_no_runner_is_built_while_an_override_variable_is_present() {
        let src = directory(&["src"]);
        let pools = [
            claude_pool("profiled", Some(src.as_str())),
            claude_pool("default", None),
        ];
        let overridden = PoolState::NotAsked(Reason::OverrideVariableSet);
        let expected = [
            pool(
                "profiled",
                ADAPTER_ID,
                Some(Account::Profile),
                overridden.clone(),
            ),
            pool("default", ADAPTER_ID, Some(Account::Default), overridden),
        ];
        let cases = [
            ("CLAUDE_CODE_OAUTH_TOKEN", "set", KeyCase::Sensitive),
            ("CLAUDE_CODE_OAUTH_TOKEN", "", KeyCase::Sensitive),
            ("ANTHROPIC_API_KEY", "set", KeyCase::Sensitive),
            ("ANTHROPIC_API_KEY", "", KeyCase::Sensitive),
            ("CLAUDE_SECURESTORAGE_CONFIG_DIR", "set", KeyCase::Sensitive),
            ("CLAUDE_SECURESTORAGE_CONFIG_DIR", "", KeyCase::Sensitive),
            ("claude_code_oauth_token", "", KeyCase::Insensitive),
            ("anthropic_api_key", "", KeyCase::Insensitive),
            ("claude_securestorage_config_dir", "", KeyCase::Insensitive),
        ];
        for (name, value, case) in cases {
            let variables = [(name, value)];
            let asked = ask_with(&pools, &variables, case, answered(2), 1);
            let document = asked.result.expect("the read succeeds");
            let label = format!("{name}={value:?} under {case:?}");
            assert_eq!(document.pools, expected, "{label}");
            assert!(asked.started.is_empty(), "{label}");
            assert!(asked.requests.is_empty(), "{label}");
        }
    }

    #[test]
    fn the_runner_is_built_on_the_checked_snapshot_less_every_claude_and_anthropic_name() {
        let src = directory(&["src"]);
        let pools = [claude_pool("profiled", Some(src.as_str()))];
        let asked = ask_with(&pools, &CHECKED, KeyCase::Sensitive, answered(1), 1);
        let document = asked.result.expect("the pool is read");
        assert_eq!(received(&document), [ASKED_AT + 1]);
        assert_eq!(asked.started, [environment(&CHECKED[..1])]);
    }

    #[test]
    fn what_the_host_runner_composes_for_the_cli_holds_no_claude_or_anthropic_name_but_its_directory()
     {
        let src = directory(&["src"]);
        let pools = [claude_pool("profiled", Some(src.as_str()))];
        let asked = ask_with(&pools, &CHECKED, KeyCase::Sensitive, answered(1), 1);
        let document = asked.result.expect("the pool is read");
        assert_eq!(received(&document), [ASKED_AT + 1]);
        assert_eq!(asked.started.len(), 1);
        assert_eq!(asked.requests.len(), 1);
        let request = &asked.requests[0];
        let runner = host_runner(asked.started[0].clone());
        let role = &request.role;
        let agent = request.agent.as_ref();
        let profile = request.credential_profile.as_deref();
        let composed = runner.environment().compose(role, agent, profile, &[]);
        let composed = composed.expect("the host runner composes the environment");
        let names: Vec<String> = composed
            .iter()
            .map(|(name, _)| name.to_string_lossy().into_owned())
            .filter(|name| name.starts_with("CLAUDE") || name.starts_with("ANTHROPIC"))
            .collect();
        assert_eq!(names, ["CLAUDE_CONFIG_DIR"]);
        let config = values_of(&composed, "CLAUDE_CONFIG_DIR");
        assert_eq!(config, [OsString::from(src.as_str())]);
        let path = values_of(&composed, "PATH");
        assert_eq!(path, [OsString::from("/sentinel/bin")]);
        assert!(values_of(&composed, "OPENAI_API_KEY").is_empty());
        assert!(values_of(&composed, "CODEX_HOME").is_empty());
    }

    #[test]
    fn variable_names_are_matched_as_the_host_runner_matches_them() {
        let docs = directory(&["docs"]);
        let pools = [claude_pool("default", None)];
        let token = ("claude_code_oauth_token", "set");
        let lower = [
            ("PATH", "/sentinel/bin"),
            ("anthropic_base_url", "https://sentinel.example"),
            ("claude_trace", "1"),
            ("claude_config_dir", docs.as_str()),
        ];
        let overridden = [token, lower[0]];
        let asked = ask_with(&pools, &overridden, KeyCase::Insensitive, Vec::new(), 1);
        let document = asked.result.expect("the read succeeds");
        let expected = [PoolState::NotAsked(Reason::OverrideVariableSet)];
        assert_eq!(states(&document), expected);
        assert!(asked.started.is_empty());
        assert!(asked.requests.is_empty());
        let asked = ask_with(&pools, &lower, KeyCase::Insensitive, answered(1), 1);
        let document = asked.result.expect("the pool is read");
        assert_eq!(received(&document), [ASKED_AT + 1]);
        assert_eq!(asked.started, [environment(&lower[..1])]);
        let expected = [Some(PathBuf::from(docs.as_str()))];
        assert_eq!(credential_profiles(&asked.requests), expected);
        let sensitive = [token, lower[0], lower[1], lower[2], lower[3]];
        let asked = ask_with(&pools, &sensitive, KeyCase::Sensitive, answered(1), 1);
        let document = asked.result.expect("the pool is read");
        assert_eq!(received(&document), [ASKED_AT + 1]);
        assert_eq!(asked.started, [environment(&sensitive)]);
        assert_eq!(credential_profiles(&asked.requests), [None::<PathBuf>]);
    }

    #[test]
    fn a_profile_that_is_relative_missing_not_a_directory_or_unreadable_is_not_asked() {
        let temporary =
            std::path::absolute(std::env::temp_dir()).expect("the temporary directory is absolute");
        let nearest = temporary
            .ancestors()
            .find(|ancestor| ancestor.to_str().is_some())
            .expect("an absolute path's root is Unicode");
        let checkout = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let tag = "windows-missing-profile";
        let tree = match crate::rundir::scratch_tree::acquire(nearest, tag) {
            Ok(tree) => tree,
            Err(first) => match crate::rundir::scratch_tree::acquire(&checkout, tag) {
                Ok(tree) => tree,
                Err(second) => panic!(
                    "a scratch tree for `{tag}`: under {}: {first:?}; under {}: {second:?}",
                    nearest.display(),
                    checkout.display()
                ),
            },
        };
        let missing = tree.path().join("no-such-profile");
        let missing_text = missing
            .to_str()
            .expect("a Unicode parent and an ASCII name make a Unicode path");
        let profiles = [
            String::from("src"),
            String::from(missing_text),
            directory(&["Cargo.toml"]),
            directory(&["a\0b"]),
        ];
        let pools: Vec<Pool> = profiles
            .iter()
            .map(|profile| claude_pool("profiled", Some(profile.as_str())))
            .collect();
        let asked = ask_with(&pools, &[], KeyCase::Sensitive, Vec::new(), 1);
        let document = asked.result.expect("the read succeeds");
        let expected = [
            PoolState::NotAsked(Reason::ProfileNotAbsolute),
            PoolState::NotAsked(Reason::ProfileMissing),
            PoolState::NotAsked(Reason::ProfileNotADirectory),
            PoolState::NotAsked(Reason::ProfileUnreadable),
        ];
        assert_eq!(states(&document), expected);
        assert_eq!(accounts(&document), [Some(Account::Profile); 4]);
        assert!(asked.started.is_empty());
        assert!(asked.requests.is_empty());
        assert!(missing.starts_with(tree.path()));
        drop(tree);
    }

    #[test]
    fn a_pool_that_is_not_a_claude_code_codex_or_antigravity_subscription_is_listed_and_not_asked()
    {
        let src = directory(&["src"]);
        let credits = Pool {
            kind: PoolKind::Credits,
            ..claude_pool("credits", Some(src.as_str()))
        };
        let copilot = Pool {
            agent: String::from(crate::agent::copilot::ADAPTER_ID),
            ..claude_pool("copilot-window", Some(src.as_str()))
        };
        let pools = [credits, copilot];
        let asked = ask_with(&pools, &[], KeyCase::Sensitive, Vec::new(), 1);
        let document = asked.result.expect("the read succeeds");
        let expected = [
            pool(
                "credits",
                ADAPTER_ID,
                None,
                PoolState::NotAsked(Reason::NotASubscriptionPool),
            ),
            pool(
                "copilot-window",
                crate::agent::copilot::ADAPTER_ID,
                None,
                PoolState::NotAsked(Reason::NoWindowReaderForAgent),
            ),
        ];
        assert_eq!(document.pools, expected);
        assert!(asked.started.is_empty());
        assert!(asked.requests.is_empty());
    }

    #[test]
    fn under_a_container_runner_no_pool_is_asked_and_no_runner_is_built() {
        let src = directory(&["src"]);
        let credits = Pool {
            kind: PoolKind::Credits,
            ..claude_pool("credits", Some(src.as_str()))
        };
        let codex = Pool {
            agent: String::from("codex"),
            ..claude_pool("codex-window", Some(src.as_str()))
        };
        let pools = [
            claude_pool("profiled", Some(src.as_str())),
            claude_pool("default", None),
            credits,
            codex,
        ];
        let keys = [("ANTHROPIC_API_KEY", "set")];
        let container = RunnerKind::Container;
        let asked = ask_under(container, &pools, &keys, KeyCase::Sensitive, Vec::new(), 1);
        let document = asked.result.expect("the read succeeds");
        let expected = [
            PoolState::NotAsked(Reason::RunnerIsContainer),
            PoolState::NotAsked(Reason::RunnerIsContainer),
            PoolState::NotAsked(Reason::NotASubscriptionPool),
            PoolState::NotAsked(Reason::RunnerIsContainer),
        ];
        assert_eq!(states(&document), expected);
        let expected = [
            Some(Account::Profile),
            Some(Account::Default),
            None,
            Some(Account::Profile),
        ];
        assert_eq!(accounts(&document), expected);
        assert!(asked.started.is_empty());
        assert!(asked.requests.is_empty());
    }

    #[test]
    fn under_a_container_runner_a_profiled_pool_with_no_override_is_not_asked() {
        let src = directory(&["src"]);
        let unreadable = directory(&["a\0b"]);
        let pools = [
            claude_pool("profiled", Some(src.as_str())),
            claude_pool("relative", Some("src")),
            claude_pool("unreadable", Some(unreadable.as_str())),
        ];
        let container = RunnerKind::Container;
        let asked = ask_under(container, &pools, &[], KeyCase::Sensitive, answered(1), 1);
        let document = asked.result.expect("the read succeeds");
        let not_asked = PoolState::NotAsked(Reason::RunnerIsContainer);
        let expected: Vec<PoolReading> = ["profiled", "relative", "unreadable"]
            .into_iter()
            .map(|name| pool(name, ADAPTER_ID, Some(Account::Profile), not_asked.clone()))
            .collect();
        assert_eq!(document.pools, expected);
        assert!(asked.started.is_empty());
        assert!(asked.requests.is_empty());
    }

    #[test]
    fn the_seventeenth_account_is_not_asked() {
        let mut parts = vec!["src"];
        let mut pools = Vec::new();
        for index in 0..17 {
            let name = format!("pool-{index}");
            let profile = directory(&parts);
            pools.push(claude_pool(&name, Some(profile.as_str())));
            parts.extend(["..", "src"]);
        }
        let first = directory(&["src"]);
        pools.push(claude_pool("again", Some(first.as_str())));
        let asked = ask_with(&pools, &[], KeyCase::Sensitive, answered(16), 1);
        let document = asked.result.expect("the read succeeds");
        assert_eq!(asked.requests.len(), 16);
        let expected: Vec<u64> = (1..=16).map(|step| ASKED_AT + step).collect();
        let sixteen: Vec<u64> = document.pools[..16].iter().map(received_at).collect();
        assert_eq!(sixteen, expected);
        let seventeenth = &document.pools[16];
        assert_eq!(seventeenth.account, Some(Account::Profile));
        let too_many = PoolState::NotAsked(Reason::TooManyAccounts);
        assert_eq!(seventeenth.state, too_many);
        assert_eq!(document.pools[17].state, document.pools[0].state);
    }

    #[test]
    fn profiles_are_one_account_only_when_their_text_is_equal() {
        let ask_two = |first: &str, second: &str| {
            let pools = [
                claude_pool("first", Some(first)),
                claude_pool("second", Some(second)),
            ];
            let asked = ask_with(&pools, &[], KeyCase::Sensitive, answered(2), 1);
            let document = asked.result.expect("the pools are read");
            let texts: Vec<OsString> = credential_profiles(&asked.requests)
                .into_iter()
                .map(|profile| profile.expect("each request names a directory"))
                .map(PathBuf::into_os_string)
                .collect();
            (texts, received(&document))
        };
        let src = directory(&["src"]);
        let (texts, times) = ask_two(&src, &src);
        assert_eq!(texts, [src.as_str()]);
        assert_eq!(times, [ASKED_AT + 1; 2]);
        let separated = format!("{src}{MAIN_SEPARATOR}");
        let (texts, times) = ask_two(&src, &separated);
        assert_eq!(texts, [src.as_str(), separated.as_str()]);
        assert_eq!(times, [ASKED_AT + 1, ASKED_AT + 2]);
        let around = directory(&["docs", "..", "src"]);
        let (texts, times) = ask_two(&around, &src);
        assert_eq!(texts, [around.as_str(), src.as_str()]);
        assert_eq!(times, [ASKED_AT + 1, ASKED_AT + 2]);
    }

    #[test]
    fn a_pool_with_no_profile_is_not_asked_under_an_inherited_directory_that_is_not_absolute() {
        let pools = [claude_pool("default", None)];
        let relative = [("CLAUDE_CONFIG_DIR", "src")];
        let asked = ask_with(&pools, &relative, KeyCase::Sensitive, answered(1), 1);
        let document = asked.result.expect("the read succeeds");
        let not_absolute = PoolState::NotAsked(Reason::ProfileNotAbsolute);
        let expected = pool("default", ADAPTER_ID, Some(Account::Default), not_absolute);
        assert_eq!(document.pools, [expected]);
        assert!(asked.started.is_empty());
        assert!(asked.requests.is_empty());
        let docs = directory(&["docs"]);
        let absolute = [("CLAUDE_CONFIG_DIR", docs.as_str())];
        let asked = ask_with(&pools, &absolute, KeyCase::Sensitive, answered(1), 1);
        let document = asked.result.expect("the pool is read");
        assert_eq!(received(&document), [ASKED_AT + 1]);
        assert_eq!(credential_profiles(&asked.requests), under(&["docs"]));
        let empty = [("CLAUDE_CONFIG_DIR", "")];
        let asked = ask_with(&pools, &empty, KeyCase::Sensitive, answered(1), 1);
        let document = asked.result.expect("the read succeeds");
        let not_absolute = PoolState::NotAsked(Reason::ProfileNotAbsolute);
        let expected = pool("default", ADAPTER_ID, Some(Account::Default), not_absolute);
        assert_eq!(document.pools, [expected]);
        assert!(asked.started.is_empty());
        assert!(asked.requests.is_empty());
    }

    #[test]
    fn a_timeout_and_a_failed_exit_each_have_their_own_reason() {
        let text = answer(ASKED_AT);
        let timed_out = |code: Option<i32>| ProcessOutput {
            timed_out: true,
            ..output(code, &text)
        };
        let outcomes = vec![
            Ok(timed_out(Some(0))),
            Ok(timed_out(None)),
            Ok(output(Some(1), &text)),
            Ok(output(None, &text)),
        ];
        let pools = profiled(&["src", "docs", "design", "effects"]);
        let asked = ask_with(&pools, &[], KeyCase::Sensitive, outcomes, 1);
        let document = asked.result.expect("the read succeeds");
        let expected = [
            PoolState::Unavailable(Reason::CliTimedOut),
            PoolState::Unavailable(Reason::CliTimedOut),
            PoolState::Unavailable(Reason::CliFailed),
            PoolState::Unavailable(Reason::CliFailed),
        ];
        assert_eq!(states(&document), expected);
        assert_eq!(asked.requests.len(), 4);
    }

    #[test]
    fn output_the_runner_limited_is_too_large_whatever_its_size() {
        let text = answer(ASKED_AT);
        let limited = |code: Option<i32>| ProcessOutput {
            output_limited: true,
            ..output(code, &text)
        };
        let outcomes = vec![Ok(limited(Some(0))), Ok(limited(None))];
        let pools = profiled(&["src", "docs"]);
        let asked = ask_with(&pools, &[], KeyCase::Sensitive, outcomes, 1);
        let document = asked.result.expect("the read succeeds");
        let too_large = PoolState::Unavailable(Reason::CliOutputTooLarge);
        assert_eq!(states(&document), [too_large.clone(), too_large]);
    }

    #[test]
    fn output_over_the_body_limit_is_too_large_though_the_runner_did_not_limit_it() {
        let limit = crate::tracker::transport::MAX_BODY_BYTES;
        let over = format!("\u{e9}{}", "a".repeat(limit - 1));
        assert_eq!(over.len(), limit + 1);
        assert_eq!(over.chars().count(), limit);
        let exact = "a".repeat(limit);
        assert_eq!(exact.len(), limit);
        let outcomes = vec![Ok(output(Some(0), &over)), Ok(output(Some(0), &exact))];
        let pools = profiled(&["src", "docs"]);
        let asked = ask_with(&pools, &[], KeyCase::Sensitive, outcomes, 1);
        let document = asked.result.expect("the read succeeds");
        let too_large = PoolState::Unavailable(Reason::CliOutputTooLarge);
        assert_eq!(document.pools[0].state, too_large);
        assert_ne!(document.pools[1].state, too_large);
    }

    #[test]
    fn a_runner_error_is_read_by_its_fate() {
        let target = crate::runner::ProbeTarget::Agent(AgentId::new(ADAPTER_ID));
        let invocation = crate::runner::InvocationId::probe(target, 0);
        let invocation = invocation.expect("a probe identity");
        let failed = |fate: ProcessFate| -> Result<ProcessOutput, RunnerError> {
            let source = UpstrokeError::Refused {
                message: String::from("the runner could not run the CLI"),
            };
            Err(RunnerError::new(&invocation, fate, source))
        };
        let never_started = failed(ProcessFate::NeverStarted);
        let gone = failed(ProcessFate::Gone);
        let outcomes = vec![never_started, gone];
        let pools = profiled(&["src", "docs"]);
        let asked = ask_with(&pools, &[], KeyCase::Sensitive, outcomes, 1);
        let document = asked.result.expect("the read succeeds");
        let expected = [
            PoolState::Unavailable(Reason::CliNotStarted),
            PoolState::Unavailable(Reason::CliOutputLost),
        ];
        assert_eq!(states(&document), expected);
        assert_eq!(asked.requests.len(), 2);
    }

    #[test]
    fn one_accounts_failure_does_not_stop_the_next_accounts_read() {
        let target = crate::runner::ProbeTarget::Agent(AgentId::new(ADAPTER_ID));
        let invocation = crate::runner::InvocationId::probe(target, 0);
        let invocation = invocation.expect("a probe identity");
        let source = UpstrokeError::Refused {
            message: String::from("the CLI did not start"),
        };
        let never_started = RunnerError::new(&invocation, ProcessFate::NeverStarted, source);
        let timed_out = ProcessOutput {
            timed_out: true,
            ..output(Some(0), &answer(ASKED_AT))
        };
        let fresh = output(Some(0), &answer(ASKED_AT));
        let outcomes = vec![Err(never_started), Ok(timed_out), Ok(fresh)];
        let pools = profiled(&["src", "docs", "design"]);
        let asked = ask_with(&pools, &[], KeyCase::Sensitive, outcomes, 1);
        let document = asked.result.expect("the read succeeds");
        assert_eq!(asked.requests.len(), 3);
        let not_started = PoolState::Unavailable(Reason::CliNotStarted);
        assert_eq!(document.pools[0].state, not_started);
        let too_slow = PoolState::Unavailable(Reason::CliTimedOut);
        assert_eq!(document.pools[1].state, too_slow);
        assert_eq!(received_at(&document.pools[2]), ASKED_AT + 3);
    }

    #[test]
    fn the_request_is_the_adapters_program_with_one_fixed_line_no_prompt_no_tool_and_no_settings() {
        let pools = profiled(&["src"]);
        let asked = ask_with(&pools, &[], KeyCase::Sensitive, answered(1), 1);
        let document = asked.result.expect("the pool is read");
        assert_eq!(received(&document), [ASKED_AT + 1]);
        assert_eq!(asked.requests.len(), 1);
        let request = &asked.requests[0];
        let cli = crate::agent::bin::Invocation::named(crate::agent::claude::CLI);
        let spec = cli.spec(&[]).expect("the program resolves");
        let arguments = [
            "-p",
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
            "--verbose",
            "--no-session-persistence",
            "--strict-mcp-config",
            "--tools",
            "",
            "--setting-sources",
            "",
        ];
        assert_eq!(claude::ARGUMENTS, arguments);
        let command = &request.command;
        assert_eq!(command.program, spec.program);
        assert_eq!(command.args, claude::ARGUMENTS);
        assert!(command.env.is_empty());
        assert_eq!(command.stdin, claude::REQUEST.as_bytes());
        let whole_line = b"{\"type\":\"control_request\",\"request_id\":\"usage-only\",\
                           \"request\":{\"subtype\":\"get_usage\",\"skip_behaviors\":true}}\n";
        assert_eq!(command.stdin, whole_line);
        assert!(command.settings_file.is_none());
        assert_eq!(request.timeout, Duration::from_secs(20));
        let line = claude::REQUEST.strip_suffix('\n');
        let line = line.expect("the request ends with a line feed");
        assert!(!line.contains('\n'), "{line}");
        let value: serde_json::Value = serde_json::from_str(line).expect("the line is JSON");
        assert!(value.is_object(), "{value}");
        assert_eq!(value["request_id"], claude::REQUEST_ID);
        assert_eq!(value["request"]["subtype"], "get_usage");
    }

    #[test]
    fn nothing_the_cli_or_the_runner_wrote_reaches_the_document() {
        let sentinels = [
            "SENTINEL-ON-THE-CLIS-STANDARD-ERROR",
            "SENTINEL-ON-THE-CLIS-STANDARD-OUTPUT",
            "SENTINEL-IN-THE-RUNNERS-ERROR",
        ];
        let target = crate::runner::ProbeTarget::Agent(AgentId::new(ADAPTER_ID));
        let invocation = crate::runner::InvocationId::probe(target, 0);
        let invocation = invocation.expect("a probe identity");
        let fresh = ProcessOutput {
            stderr: String::from(sentinels[0]),
            ..output(Some(0), &answer(ASKED_AT))
        };
        let failed = output(Some(1), sentinels[1]);
        let source = UpstrokeError::Refused {
            message: String::from(sentinels[2]),
        };
        let gone = RunnerError::new(&invocation, ProcessFate::Gone, source);
        let outcomes = vec![Ok(fresh), Ok(failed), Err(gone)];
        let pools = profiled(&["src", "docs", "design"]);
        let asked = ask_with(&pools, &[], KeyCase::Sensitive, outcomes, 1);
        let document = asked.result.expect("the read succeeds");
        assert_eq!(received_at(&document.pools[0]), ASKED_AT + 1);
        let exited = PoolState::Unavailable(Reason::CliFailed);
        assert_eq!(document.pools[1].state, exited);
        let lost = PoolState::Unavailable(Reason::CliOutputLost);
        assert_eq!(document.pools[2].state, lost);
        let text = document.render_json().expect("the document prints");
        for sentinel in sentinels {
            assert!(!text.contains(sentinel), "{sentinel}: {text}");
        }
    }

    #[test]
    fn received_at_is_read_after_each_accounts_own_call() {
        let pools = profiled(&["src", "docs"]);
        let asked = ask_with(&pools, &[], KeyCase::Sensitive, answered(2), 5);
        let document = asked.result.expect("both pools are read");
        assert_eq!(document.asked_at, ASKED_AT);
        assert_eq!(received(&document), [ASKED_AT + 5, ASKED_AT + 10]);
    }

    #[test]
    fn an_answer_600_seconds_ahead_is_refused_at_once_and_read_600_seconds_later_with_age_0() {
        let cached = output(Some(0), &answer(ASKED_AT + 600));
        let ahead = PoolState::Unavailable(Reason::CliAnswerDatedAhead);
        assert_eq!(
            state_of(crate::agent::claude::ADAPTER_ID, &cached, ASKED_AT),
            ahead
        );
        let later = state_of(crate::agent::claude::ADAPTER_ID, &cached, ASKED_AT + 600);
        let PoolState::Read(got) = &later else {
            panic!("the answer is not read 600 seconds later: {later:?}");
        };
        assert_eq!(got.received_at, ASKED_AT + 600);
        assert_eq!(got.as_of, Some(ASKED_AT + 600));
        let printed = pool("cached", ADAPTER_ID, Some(Account::Profile), later);
        let value = read_back(vec![printed]);
        assert_eq!(value["pools"][0]["age_seconds"], 0);
    }

    #[test]
    fn the_unresolved_failure_names_the_pool_as_the_document_prints_it() {
        let name = "a\"b\nc\u{202e}d\u{2028}e";
        let src = directory(&["src"]);
        let docs = directory(&["docs"]);
        let pools = [
            claude_pool(name, Some(src.as_str())),
            claude_pool("next", Some(docs.as_str())),
        ];
        let target = crate::runner::ProbeTarget::Agent(AgentId::new(ADAPTER_ID));
        let invocation = crate::runner::InvocationId::probe(target, 0);
        let invocation = invocation.expect("a probe identity");
        let source = UpstrokeError::Refused {
            message: String::from("the runner could not tell whether the CLI ended"),
        };
        let undecided = RunnerError::new(&invocation, ProcessFate::Unresolved, source);
        let fresh = output(Some(0), &answer(ASKED_AT));
        let outcomes = vec![Err(undecided), Ok(fresh)];
        let asked = ask_with(&pools, &[], KeyCase::Sensitive, outcomes, 1);
        assert_eq!(asked.requests.len(), 1);
        let refused = asked.result.expect_err("the read is refused");
        assert!(matches!(refused, UpstrokeError::Refused { .. }));
        let json = serde_json::Value::String(String::from(name)).to_string();
        let shown = escape_above_ascii(&json);
        assert_eq!(shown, r#""a\"b\nc\u202ed\u2028e""#);
        let expected = format!(
            "the window reader started Claude Code for pool {shown} and could not establish \
             that every process of that start has ended; one may still be running. No \
             document was printed"
        );
        assert_eq!(refused.to_string(), expected);
    }

    #[test]
    fn an_unresolved_codex_start_names_codex() {
        let name = "codex-window";
        let pools = [codex_pool(name, None)];
        let target = crate::runner::ProbeTarget::Agent(AgentId::new(CODEX));
        let invocation = crate::runner::InvocationId::probe(target, 0);
        let invocation = invocation.expect("a probe identity");
        let source = UpstrokeError::Refused {
            message: String::from("the runner could not tell whether the CLI ended"),
        };
        let undecided = RunnerError::new(&invocation, ProcessFate::Unresolved, source);
        let outcomes = vec![Err(undecided)];
        let asked = ask_with(&pools, &[], KeyCase::Sensitive, outcomes, 1);
        assert_eq!(asked.requests.len(), 1);
        let refused = asked.result.expect_err("the read is refused");
        assert!(matches!(refused, UpstrokeError::Refused { .. }));
        let shown = serde_json::Value::String(String::from(name)).to_string();
        assert_eq!(shown, r#""codex-window""#);
        let expected = format!(
            "the window reader started Codex for pool {shown} and could not establish \
             that every process of that start has ended; one may still be running. No \
             document was printed"
        );
        let message = refused.to_string();
        assert_eq!(message, expected);
        assert!(!message.contains("Claude Code"), "{message}");
    }

    #[test]
    fn a_codex_pool_is_asked_once_under_the_inherited_codex_home_or_none() {
        let pools = [codex_pool("first", None), codex_pool("second", None)];
        let docs = directory(&["docs"]);
        let home = [("CODEX_HOME", docs.as_str())];
        let asked = ask_with(&pools, &home, KeyCase::Sensitive, codex_answered(2), 1);
        let document = asked.result.expect("both pools are read");
        assert_eq!(credential_profiles(&asked.requests), under(&["docs"]));
        assert_eq!(received(&document), [ASKED_AT + 1; 2]);
        assert_eq!(document.pools[0].state, document.pools[1].state);
        let asked = ask_with(&pools, &[], KeyCase::Sensitive, codex_answered(2), 1);
        let document = asked.result.expect("both pools are read");
        assert_eq!(credential_profiles(&asked.requests), [None::<PathBuf>]);
        assert_eq!(received(&document), [ASKED_AT + 1; 2]);
        let expected = json!(["default", "default"]);
        assert_eq!(printed(&document, "account"), expected);
    }

    #[test]
    fn claudes_and_codexs_default_accounts_are_two_accounts() {
        let pools = [claude_pool("claude", None), codex_pool("codex", None)];
        let mut outcomes = answered(1);
        outcomes.extend(codex_answered(1));
        let asked = ask_with(&pools, &[], KeyCase::Sensitive, outcomes, 1);
        let document = asked.result.expect("both pools are read");
        assert_eq!(received(&document), [ASKED_AT + 1, ASKED_AT + 2]);
        let agents: Vec<Option<AgentId>> = asked
            .requests
            .iter()
            .map(|request| request.agent.clone())
            .collect();
        let expected = [ADAPTER_ID, CODEX].map(|agent| Some(AgentId::new(agent)));
        assert_eq!(agents, expected);
        let expected = [None::<PathBuf>, None];
        assert_eq!(credential_profiles(&asked.requests), expected);
    }

    #[test]
    fn a_codex_pool_that_names_a_profile_is_not_asked() {
        let src = directory(&["src"]);
        let pools = [codex_pool("profiled", Some(src.as_str()))];
        let refused = PoolState::NotAsked(Reason::ProfileNotSupportedForAgent);
        let expected = [pool("profiled", CODEX, Some(Account::Profile), refused)];
        let none: &[(&str, &str)] = &[];
        let key: &[(&str, &str)] = &[("CODEX_API_KEY", "set")];
        for keys in [none, key] {
            let asked = ask_with(&pools, keys, KeyCase::Sensitive, codex_answered(1), 1);
            let document = asked.result.expect("the read succeeds");
            assert_eq!(document.pools, expected, "{keys:?}");
            assert!(asked.started.is_empty(), "{keys:?}");
            assert!(asked.requests.is_empty(), "{keys:?}");
        }
    }

    #[test]
    fn a_codex_pool_is_not_asked_under_a_container_runner_or_a_relative_codex_home() {
        let lone = [codex_pool("codex", None)];
        let container = RunnerKind::Container;
        let outcomes = codex_answered(1);
        let asked = ask_under(container, &lone, &[], KeyCase::Sensitive, outcomes, 1);
        let document = asked.result.expect("the read succeeds");
        let expected = json!(["runner-is-container"]);
        assert_eq!(printed(&document, "reason"), expected);
        assert!(asked.started.is_empty());
        assert!(asked.requests.is_empty());
        let pools = [claude_pool("claude", None), codex_pool("codex", None)];
        for home in ["relative-home", ""] {
            let mut outcomes = answered(1);
            outcomes.extend(codex_answered(1));
            let variables = [("CODEX_HOME", home)];
            let asked = ask_with(&pools, &variables, KeyCase::Sensitive, outcomes, 1);
            let document = asked.result.expect("the read succeeds");
            let expected = json!([null, "profile-not-absolute"]);
            assert_eq!(printed(&document, "reason"), expected, "{home:?}");
            assert_eq!(received_at(&document.pools[0]), ASKED_AT + 1, "{home:?}");
            assert_eq!(asked.requests.len(), 1, "{home:?}");
        }
    }

    #[test]
    fn each_agents_override_names_stop_its_own_pools_only() {
        let pools = [claude_pool("claude", None), codex_pool("codex", None)];
        let key = [("ANTHROPIC_API_KEY", "set")];
        let asked = ask_with(&pools, &key, KeyCase::Sensitive, codex_answered(1), 1);
        let document = asked.result.expect("the read succeeds");
        let expected = json!(["override-variable-set", null]);
        assert_eq!(printed(&document, "reason"), expected);
        assert_eq!(received_at(&document.pools[1]), ASKED_AT + 1);
        assert_eq!(asked.requests.len(), 1);
        let key = [("CODEX_ACCESS_TOKEN", "set")];
        let asked = ask_with(&pools, &key, KeyCase::Sensitive, answered(1), 1);
        let document = asked.result.expect("the read succeeds");
        let expected = json!([null, "override-variable-set"]);
        assert_eq!(printed(&document, "reason"), expected);
        assert_eq!(received_at(&document.pools[0]), ASKED_AT + 1);
        assert_eq!(asked.requests.len(), 1);
    }

    #[test]
    fn each_codex_stop_name_stops_codex_pools_alone_empty_and_in_lower_case() {
        let pools = [codex_pool("codex", None)];
        let overridden = [PoolState::NotAsked(Reason::OverrideVariableSet)];
        for name in ["CODEX_API_KEY", "OPENAI_API_KEY", "CODEX_ACCESS_TOKEN"] {
            let lower = name.to_ascii_lowercase();
            for (key, value, case) in [
                (name, "set", KeyCase::Sensitive),
                (name, "", KeyCase::Sensitive),
                (lower.as_str(), "set", KeyCase::Insensitive),
            ] {
                let variables = [(key, value)];
                let asked = ask_with(&pools, &variables, case, codex_answered(1), 1);
                let document = asked.result.expect("the read succeeds");
                let label = format!("{key}={value:?} under {case:?}");
                assert_eq!(states(&document), overridden, "{label}");
                assert!(asked.started.is_empty(), "{label}");
                assert!(asked.requests.is_empty(), "{label}");
            }
            let key = [(lower.as_str(), "set")];
            let asked = ask_with(&pools, &key, KeyCase::Sensitive, codex_answered(1), 1);
            let document = asked.result.expect("the pool is read");
            assert_eq!(received(&document), [ASKED_AT + 1], "{lower}");
            assert_eq!(asked.requests.len(), 1, "{lower}");
        }
    }

    #[test]
    fn the_runner_is_built_once_on_the_snapshot_less_the_six_prefixes() {
        let docs = directory(&["docs"]);
        let snapshot = [
            ("PATH", "/sentinel/bin"),
            ("CODEX_HOME", docs.as_str()),
            ("CODEX_SANDBOX", "seatbelt"),
            ("OPENAI_BASE_URL", "https://sentinel.example"),
            ("CLAUDE_TRACE", "1"),
            ("ANTHROPIC_BASE_URL", "https://sentinel.example"),
            ("GEMINI_TRACE", "1"),
            ("GOOGLE_CLOUD_PROJECT", "sentinel"),
        ];
        let pools = [claude_pool("claude", None), codex_pool("codex", None)];
        let mut outcomes = answered(1);
        outcomes.extend(codex_answered(1));
        let asked = ask_with(&pools, &snapshot, KeyCase::Sensitive, outcomes, 1);
        let document = asked.result.expect("both pools are read");
        assert_eq!(received(&document), [ASKED_AT + 1, ASKED_AT + 2]);
        assert_eq!(asked.started, [environment(&snapshot[..1])]);
        let expected = [None, Some(PathBuf::from(docs.as_str()))];
        assert_eq!(credential_profiles(&asked.requests), expected);
    }

    #[test]
    fn the_codex_request_is_the_adapters_program_three_fixed_lines_and_a_held_input() {
        let docs = directory(&["docs"]);
        let home = [("CODEX_HOME", docs.as_str())];
        let pools = [codex_pool("codex", None)];
        let asked = ask_with(&pools, &home, KeyCase::Sensitive, codex_answered(1), 1);
        let document = asked.result.expect("the pool is read");
        assert_eq!(received(&document), [ASKED_AT + 1]);
        assert_eq!(asked.requests.len(), 1);
        let request = &asked.requests[0];
        let cli = crate::agent::bin::Invocation::named(crate::agent::codex::CLI);
        let spec = cli.spec(&[]).expect("the program resolves");
        let command = &request.command;
        assert_eq!(command.program, spec.program);
        assert_eq!(command.args, ["app-server"]);
        assert!(command.env.is_empty());
        assert!(command.settings_file.is_none());
        assert_eq!(request.timeout, Duration::from_secs(20));
        assert_eq!(credential_profiles(&asked.requests), under(&["docs"]));
        let target = crate::runner::ProbeTarget::Agent(AgentId::new(CODEX));
        let invocation = crate::runner::InvocationId::probe(target, 0);
        assert_eq!(request.invocation, invocation.expect("a probe identity"));
        let hello = concat!(
            r#"{"id":"upstroke-windows-hello","method":"initialize","params":"#,
            r#"{"clientInfo":{"name":"upstroke","title":null,"version":""#,
            env!("CARGO_PKG_VERSION"),
            r#""},"capabilities":null}}"#,
        );
        let initialized = r#"{"method":"initialized"}"#;
        let rate_limits = concat!(
            r#"{"id":"upstroke-windows-read","method":"account/rateLimits/read","#,
            r#""params":{"excludeResetCreditDetails":true}}"#,
        );
        let whole = format!("{hello}\n{initialized}\n{rate_limits}\n");
        assert_eq!(command.stdin, whole.as_bytes());
        let text = std::str::from_utf8(&command.stdin);
        let text = text.expect("the input is UTF-8");
        let body = text.strip_suffix('\n');
        let body = body.expect("the input ends with a line feed");
        let sent: Vec<&str> = body.split('\n').collect();
        assert_eq!(sent, [hello, initialized, rate_limits]);
        for line in sent {
            let value: serde_json::Value = serde_json::from_str(line).expect("the line is JSON");
            assert!(value.is_object(), "{value}");
        }
        let marker: &[u8] = br#""id":"upstroke-windows-read""#;
        assert_eq!(marker.len(), 28);
        assert_eq!(asked.markers, [Some(marker.to_vec())]);
    }

    #[test]
    fn a_claude_code_request_holds_no_input() {
        let pools = [claude_pool("claude", None), codex_pool("codex", None)];
        let mut outcomes = answered(1);
        outcomes.extend(codex_answered(1));
        let asked = ask_with(&pools, &[], KeyCase::Sensitive, outcomes, 1);
        let document = asked.result.expect("both pools are read");
        assert_eq!(received(&document), [ASKED_AT + 1, ASKED_AT + 2]);
        let agents: Vec<Option<AgentId>> = asked
            .requests
            .iter()
            .map(|request| request.agent.clone())
            .collect();
        let expected = [ADAPTER_ID, CODEX].map(|agent| Some(AgentId::new(agent)));
        assert_eq!(agents, expected);
        assert_eq!(asked.markers, [None, Some(codex::MARKER.to_vec())]);
    }

    #[test]
    fn claude_accounts_are_asked_before_codexs_and_each_agent_numbers_its_own() {
        let mut pools = vec![codex_pool("codex", None)];
        pools.extend(profiled(&["src", "docs"]));
        let mut outcomes = answered(2);
        outcomes.extend(codex_answered(1));
        let asked = ask_with(&pools, &[], KeyCase::Sensitive, outcomes, 1);
        let agents: Vec<Option<AgentId>> = asked
            .requests
            .iter()
            .map(|request| request.agent.clone())
            .collect();
        let claude = Some(AgentId::new(ADAPTER_ID));
        let codex = Some(AgentId::new(CODEX));
        assert_eq!(agents, [claude.clone(), claude, codex]);
        let identity = |agent: &str, ordinal: u32| {
            let target = crate::runner::ProbeTarget::Agent(AgentId::new(agent));
            let invocation = crate::runner::InvocationId::probe(target, ordinal);
            invocation.expect("a probe identity")
        };
        let identities: Vec<crate::runner::InvocationId> = asked
            .requests
            .iter()
            .map(|request| request.invocation.clone())
            .collect();
        let expected = [
            identity(ADAPTER_ID, 0),
            identity(ADAPTER_ID, 1),
            identity(CODEX, 0),
        ];
        assert_eq!(identities, expected);
        let document = asked.result.expect("the three pools are read");
        let expected = json!(["codex", "pool-0", "pool-1"]);
        assert_eq!(printed(&document, "pool"), expected);
        let expected = [ASKED_AT + 3, ASKED_AT + 1, ASKED_AT + 2];
        assert_eq!(received(&document), expected);
        let codex_read = output(Some(0), &codex_answer(40));
        let claude_read = output(Some(0), &answer(ASKED_AT));
        let expected = [
            state_of(CODEX, &codex_read, ASKED_AT + 3),
            state_of(ADAPTER_ID, &claude_read, ASKED_AT + 1),
            state_of(ADAPTER_ID, &claude_read, ASKED_AT + 2),
        ];
        assert_eq!(states(&document), expected);
    }

    #[test]
    fn sixteen_claude_accounts_are_asked_with_a_codex_pool_first_or_last() {
        let too_many = PoolState::NotAsked(Reason::TooManyAccounts);
        let times: Vec<u64> = (1..=16).map(|step| ASKED_AT + step).collect();
        for codex_first in [true, false] {
            let mut parts = vec!["src"];
            let mut pools = Vec::new();
            for index in 0..17 {
                let name = format!("pool-{index}");
                let profile = directory(&parts);
                pools.push(claude_pool(&name, Some(profile.as_str())));
                parts.extend(["..", "src"]);
            }
            let codex = codex_pool("codex", None);
            let (codex_at, claude_at) = if codex_first {
                pools.insert(0, codex);
                (0, 1)
            } else {
                pools.push(codex);
                (17, 0)
            };
            let mut outcomes = answered(16);
            outcomes.extend(codex_answered(1));
            let asked = ask_with(&pools, &[], KeyCase::Sensitive, outcomes, 1);
            let label = format!("the Codex pool first: {codex_first}");
            assert_eq!(asked.requests.len(), 17, "{label}");
            let agents: Vec<Option<AgentId>> = asked
                .requests
                .iter()
                .map(|request| request.agent.clone())
                .collect();
            let mut expected = vec![Some(AgentId::new(ADAPTER_ID)); 16];
            expected.push(Some(AgentId::new(CODEX)));
            assert_eq!(agents, expected, "{label}");
            let document = asked.result.expect("the read succeeds");
            let claude = &document.pools[claude_at..claude_at + 17];
            let sixteen: Vec<u64> = claude[..16].iter().map(received_at).collect();
            assert_eq!(sixteen, times, "{label}");
            assert_eq!(claude[16].account, Some(Account::Profile), "{label}");
            assert_eq!(claude[16].state, too_many, "{label}");
            let codex = &document.pools[codex_at];
            assert_eq!(codex.agent, CODEX, "{label}");
            assert_eq!(received_at(codex), ASKED_AT + 17, "{label}");
        }
    }

    #[test]
    fn a_warning_doubles_each_backslash_so_an_escape_and_its_literal_text_differ() {
        let accented = escape_warning("[pools.\u{e9}]");
        assert_eq!(accented, "[pools.\\u00e9]");
        let literal = escape_warning("[pools.\\u00e9]");
        assert_eq!(literal, "[pools.\\\\u00e9]");
        assert_ne!(accented, literal, "an escape and its literal text collide");
    }

    #[test]
    fn a_warning_holds_printable_ascii_only_so_one_line_changes_nothing() {
        let mut cases: Vec<(String, String)> = ('\0'..='\u{1f}')
            .chain(['\u{7f}'])
            .map(|character| {
                let escaped = format!("a\\u{:04x}b", u32::from(character));
                (format!("a{character}b"), escaped)
            })
            .collect();
        for (text, escaped) in [
            ("a\tb", "a\\u0009b"),
            ("a\u{7}b", "a\\u0007b"),
            ("a\u{1b}b", "a\\u001bb"),
            ("a\u{7f}b", "a\\u007fb"),
            ("a\u{202e}b", "a\\u202eb"),
            ("a\u{1f600}b", "a\\ud83d\\ude00b"),
            ("a b", "a b"),
        ] {
            cases.push((text.to_owned(), escaped.to_owned()));
        }
        for (text, expected) in &cases {
            let escaped = escape_warning(text);
            assert_eq!(&escaped, expected, "{text:?}");
            assert!(
                escaped.bytes().all(|byte| (0x20..=0x7e).contains(&byte)),
                "{text:?} escapes to a byte outside 0x20 to 0x7e: {escaped:?}"
            );
            let line = crate::util::terminal::one_line(escaped.clone());
            assert_eq!(line, escaped, "one_line changed the escape of {text:?}");
        }
    }

    const ANTIGRAVITY: &str = crate::agent::antigravity::ADAPTER_ID;
    const ANTIGRAVITY_FIVE_HOUR_REMAINING: f64 = 0.773_978_948_593_139_6;
    const ANTIGRAVITY_WEEKLY_REMAINING: f64 = 0.387_421_160_936_355_6;

    fn antigravity_pool(name: &str, profile: Option<&str>) -> Pool {
        Pool {
            agent: String::from(ANTIGRAVITY),
            ..claude_pool(name, profile)
        }
    }

    fn antigravity_answer(five_hour_remaining: f64, weekly_remaining: f64) -> String {
        let five_hour_reset = rfc3339_utc(ASKED_AT + 3_600);
        let weekly_reset = rfc3339_utc(ASKED_AT + 604_800);
        let envelope = json!({
            "status": "SUCCESS",
            "usage": {"input_tokens": 0, "output_tokens": 0},
            "command": {
                "name": "usage",
                "description": "Quota usage",
                "data": {
                    "description": "Model quota usage",
                    "groups": [
                        {
                            "name": "Gemini models",
                            "buckets": [
                                {
                                    "id": "gemini-5h",
                                    "window": "5h",
                                    "remaining_fraction": five_hour_remaining,
                                    "reset_time": five_hour_reset,
                                },
                                {
                                    "id": "gemini-weekly",
                                    "window": "weekly",
                                    "remaining_fraction": weekly_remaining,
                                    "reset_time": weekly_reset,
                                },
                            ],
                        },
                        {
                            "name": "Claude and GPT models",
                            "buckets": [
                                {
                                    "id": "3p-5h",
                                    "window": "5h",
                                    "remaining_fraction": 1,
                                },
                                {
                                    "id": "3p-weekly",
                                    "window": "weekly",
                                    "remaining_fraction": 1,
                                },
                            ],
                        },
                    ],
                },
            },
        });
        format!("{envelope}\n")
    }

    fn antigravity_answered(count: usize) -> Vec<Result<ProcessOutput, RunnerError>> {
        let text = antigravity_answer(
            ANTIGRAVITY_FIVE_HOUR_REMAINING,
            ANTIGRAVITY_WEEKLY_REMAINING,
        );
        (0..count).map(|_| Ok(output(Some(0), &text))).collect()
    }

    #[test]
    fn the_antigravity_request_runs_agy_usage_json_with_empty_input_and_stripped_environment() {
        let snapshot = [
            ("HOME", "/sentinel/home"),
            ("PATH", "/sentinel/bin"),
            ("GEMINI_API_BASE", "https://gemini.sentinel.example"),
            ("GOOGLE_CLOUD_PROJECT", "sentinel-project"),
            ("CLAUDE_TRACE", "1"),
            ("ANTHROPIC_BASE_URL", "https://anthropic.sentinel.example"),
            ("CODEX_HOME", "/sentinel/codex"),
            ("OPENAI_BASE_URL", "https://openai.sentinel.example"),
        ];
        let pools = [antigravity_pool("antigravity", None)];
        let asked = ask_with(
            &pools,
            &snapshot,
            KeyCase::Sensitive,
            antigravity_answered(1),
            1,
        );
        let document = asked.result.expect("the Antigravity pool is read");
        assert_eq!(received(&document), [ASKED_AT + 1]);
        assert_eq!(asked.started, [environment(&snapshot[..2])]);
        assert_eq!(asked.requests.len(), 1);
        let request = &asked.requests[0];
        let cli = crate::agent::bin::Invocation::named(crate::agent::antigravity::CLI);
        let spec = cli.spec(&[]).expect("the Antigravity program resolves");
        assert_eq!(spec.program, "agy");
        let command = &request.command;
        assert_eq!(command.program, spec.program);
        assert_eq!(antigravity::ARGUMENTS, ["usage", "--json"]);
        assert_eq!(command.args, ["usage", "--json"]);
        assert!(command.env.is_empty());
        assert!(command.stdin.is_empty());
        assert_eq!(command.stdin, b"");
        assert!(command.settings_file.is_none());
        assert_eq!(request.timeout, Duration::from_secs(20));
        assert_eq!(asked.markers, [None]);
        assert!(request.credential_profile.is_none());
        assert_eq!(request.agent, Some(AgentId::new(ANTIGRAVITY)));
        let target = crate::runner::ProbeTarget::Agent(AgentId::new(ANTIGRAVITY));
        let invocation = crate::runner::InvocationId::probe(target, 0).expect("a probe identity");
        assert_eq!(request.invocation, invocation);

        let lower = [
            ("HOME", "/sentinel/home"),
            ("PATH", "/sentinel/bin"),
            ("gemini_api_base", "https://gemini.sentinel.example"),
            ("google_cloud_project", "sentinel-project"),
        ];
        let asked = ask_with(
            &pools,
            &lower,
            KeyCase::Insensitive,
            antigravity_answered(1),
            1,
        );
        let document = asked.result.expect("the Antigravity pool is read");
        assert_eq!(received(&document), [ASKED_AT + 1]);
        assert_eq!(asked.started, [environment(&lower[..2])]);

        let asked = ask_with(
            &pools,
            &lower,
            KeyCase::Sensitive,
            antigravity_answered(1),
            1,
        );
        let document = asked.result.expect("the Antigravity pool is read");
        assert_eq!(received(&document), [ASKED_AT + 1]);
        assert_eq!(asked.started, [environment(&lower)]);
    }

    #[test]
    fn two_default_antigravity_pools_share_one_agy_call_and_reading() {
        let pools = [
            antigravity_pool("first", None),
            antigravity_pool("second", None),
        ];
        let asked = ask_with(&pools, &[], KeyCase::Sensitive, antigravity_answered(2), 1);
        let document = asked.result.expect("both Antigravity pools are read");
        assert_eq!(asked.requests.len(), 1);
        assert_eq!(credential_profiles(&asked.requests), [None::<PathBuf>]);
        assert_eq!(received(&document), [ASKED_AT + 1; 2]);
        assert_eq!(document.pools[0].state, document.pools[1].state);
        let expected_read = state_of(
            ANTIGRAVITY,
            &output(
                Some(0),
                &antigravity_answer(
                    ANTIGRAVITY_FIVE_HOUR_REMAINING,
                    ANTIGRAVITY_WEEKLY_REMAINING,
                ),
            ),
            ASKED_AT + 1,
        );
        assert_eq!(document.pools[0].state, expected_read);
        assert_eq!(
            accounts(&document),
            [Some(Account::Default), Some(Account::Default)]
        );
        assert_eq!(printed(&document, "account"), json!(["default", "default"]));
    }

    #[test]
    fn claude_codex_and_antigravity_default_accounts_are_three_separate_accounts() {
        let pools = [
            antigravity_pool("agy", None),
            codex_pool("codex", None),
            claude_pool("claude", None),
        ];
        let mut outcomes = answered(1);
        outcomes.extend(antigravity_answered(1));
        outcomes.extend(codex_answered(1));
        let asked = ask_with(&pools, &[], KeyCase::Sensitive, outcomes, 1);
        let document = asked.result.expect("all three default pools are read");
        assert_eq!(asked.requests.len(), 3);
        let agents: Vec<Option<AgentId>> = asked
            .requests
            .iter()
            .map(|request| request.agent.clone())
            .collect();
        let expected_agents =
            [ADAPTER_ID, ANTIGRAVITY, CODEX].map(|agent| Some(AgentId::new(agent)));
        assert_eq!(agents, expected_agents);
        let identity = |agent: &str, ordinal: u32| {
            let target = crate::runner::ProbeTarget::Agent(AgentId::new(agent));
            crate::runner::InvocationId::probe(target, ordinal).expect("a probe identity")
        };
        let identities: Vec<crate::runner::InvocationId> = asked
            .requests
            .iter()
            .map(|request| request.invocation.clone())
            .collect();
        assert_eq!(
            identities,
            [
                identity(ADAPTER_ID, 0),
                identity(ANTIGRAVITY, 0),
                identity(CODEX, 0),
            ]
        );
        assert_eq!(
            credential_profiles(&asked.requests),
            [None::<PathBuf>, None, None]
        );
        assert_eq!(asked.markers, [None, None, Some(codex::MARKER.to_vec())]);
        assert_eq!(accounts(&document), [Some(Account::Default); 3]);
        assert_eq!(
            received(&document),
            [ASKED_AT + 2, ASKED_AT + 3, ASKED_AT + 1]
        );

        let text = document.render_json().expect("the document prints");
        assert!(text.contains("\"used_percent\": 22.6,"), "{text}");
        assert!(text.contains("\"used_percent\": 61.26,"), "{text}");
        let value = parse(&text);
        assert_eq!(members(&value, "pool"), json!(["agy", "codex", "claude"]));
        let entry = &value["pools"][0];
        assert_eq!(entry["pool"], "agy");
        assert_eq!(entry["agent"], ANTIGRAVITY);
        assert_eq!(entry["account"], "default");
        assert_eq!(entry["state"], "read");
        assert_eq!(entry.get("reason"), Some(&json!(null)));
        assert_eq!(entry["received_at"], rfc3339_utc(ASKED_AT + 2));
        assert_eq!(entry.get("as_of"), Some(&json!(null)));
        assert_eq!(entry.get("age_seconds"), Some(&json!(null)));
        assert_eq!(entry["model_windows"], "read");
        let expected_windows = json!([
            {
                "window": "five_hour",
                "model": null,
                "state": "read",
                "used_percent": 22.6,
                "resets_at": rfc3339_utc(ASKED_AT + 3_600),
            },
            {
                "window": "week",
                "model": null,
                "state": "read",
                "used_percent": 61.26,
                "resets_at": rfc3339_utc(ASKED_AT + 604_800),
            },
            {
                "window": "five_hour",
                "model": "third_party",
                "state": "read",
                "used_percent": 0,
                "resets_at": null,
            },
            {
                "window": "week",
                "model": "third_party",
                "state": "read",
                "used_percent": 0,
                "resets_at": null,
            }
        ]);
        assert_eq!(entry["windows"], expected_windows);
        assert_eq!(entry["windows"][0]["used_percent"].as_u64(), None);
        assert_eq!(entry["windows"][0]["used_percent"].as_f64(), Some(22.6));
        assert_eq!(entry["windows"][1]["used_percent"].as_u64(), None);
        assert_eq!(entry["windows"][1]["used_percent"].as_f64(), Some(61.26));
        assert_eq!(entry["windows"][2]["used_percent"].as_u64(), Some(0));
        assert_eq!(entry["windows"][3]["used_percent"].as_u64(), Some(0));
    }

    #[test]
    fn an_antigravity_pool_that_names_a_profile_is_not_asked() {
        let src = directory(&["src"]);
        let pools = [antigravity_pool("profiled", Some(src.as_str()))];
        let refused = PoolState::NotAsked(Reason::ProfileNotSupportedForAgent);
        let expected = [pool(
            "profiled",
            ANTIGRAVITY,
            Some(Account::Profile),
            refused,
        )];
        let none: &[(&str, &str)] = &[];
        let gemini_key: &[(&str, &str)] = &[("GEMINI_API_KEY", "set")];
        let google_key: &[(&str, &str)] = &[("GOOGLE_API_KEY", "set")];
        for keys in [none, gemini_key, google_key] {
            let asked = ask_with(&pools, keys, KeyCase::Sensitive, antigravity_answered(1), 1);
            let document = asked.result.expect("the read succeeds");
            assert_eq!(document.pools, expected, "{keys:?}");
            assert!(asked.started.is_empty(), "{keys:?}");
            assert!(asked.requests.is_empty(), "{keys:?}");
        }
    }

    #[test]
    fn each_antigravity_stop_name_stops_antigravity_pools_empty_and_in_lower_case() {
        let pools = [antigravity_pool("antigravity", None)];
        let overridden = [pool(
            "antigravity",
            ANTIGRAVITY,
            Some(Account::Default),
            PoolState::NotAsked(Reason::OverrideVariableSet),
        )];
        for name in ["GEMINI_API_KEY", "GOOGLE_API_KEY"] {
            let lower = name.to_ascii_lowercase();
            for (key, value, case) in [
                (name, "set", KeyCase::Sensitive),
                (name, "", KeyCase::Sensitive),
                (lower.as_str(), "set", KeyCase::Insensitive),
                (lower.as_str(), "", KeyCase::Insensitive),
            ] {
                let variables = [(key, value)];
                let asked = ask_with(&pools, &variables, case, antigravity_answered(1), 1);
                let document = asked.result.expect("the read succeeds");
                let label = format!("{key}={value:?} under {case:?}");
                assert_eq!(document.pools, overridden, "{label}");
                assert!(asked.started.is_empty(), "{label}");
                assert!(asked.requests.is_empty(), "{label}");
            }
            let key = [(lower.as_str(), "set")];
            let asked = ask_with(&pools, &key, KeyCase::Sensitive, antigravity_answered(1), 1);
            let document = asked.result.expect("the Antigravity pool is read");
            assert_eq!(received(&document), [ASKED_AT + 1], "{lower}");
            assert_eq!(asked.started.len(), 1, "{lower}");
            assert_eq!(asked.requests.len(), 1, "{lower}");
        }
    }

    #[test]
    fn antigravity_override_names_and_other_agents_override_names_are_isolated() {
        let pools = [
            claude_pool("claude", None),
            codex_pool("codex", None),
            antigravity_pool("antigravity", None),
        ];
        let request_agents = |requests: &[RunnerRequest]| -> Vec<Option<AgentId>> {
            requests
                .iter()
                .map(|request| request.agent.clone())
                .collect()
        };

        for name in ["GEMINI_API_KEY", "GOOGLE_API_KEY"] {
            let mut outcomes = answered(1);
            outcomes.extend(codex_answered(1));
            let asked = ask_with(&pools, &[(name, "set")], KeyCase::Sensitive, outcomes, 1);
            let document = asked.result.expect("the read succeeds");
            assert_eq!(
                printed(&document, "reason"),
                json!([null, null, "override-variable-set"]),
                "{name}"
            );
            assert_eq!(received_at(&document.pools[0]), ASKED_AT + 1, "{name}");
            assert_eq!(received_at(&document.pools[1]), ASKED_AT + 2, "{name}");
            assert_eq!(
                document.pools[2].state,
                PoolState::NotAsked(Reason::OverrideVariableSet),
                "{name}"
            );
            assert_eq!(
                request_agents(&asked.requests),
                [Some(AgentId::new(ADAPTER_ID)), Some(AgentId::new(CODEX))],
                "{name}"
            );
        }

        let mut outcomes = codex_answered(1);
        outcomes.extend(antigravity_answered(1));
        let asked = ask_with(
            &pools,
            &[("ANTHROPIC_API_KEY", "set")],
            KeyCase::Sensitive,
            outcomes,
            1,
        );
        let document = asked.result.expect("the read succeeds");
        assert_eq!(
            printed(&document, "reason"),
            json!(["override-variable-set", null, null])
        );
        assert_eq!(
            document.pools[0].state,
            PoolState::NotAsked(Reason::OverrideVariableSet)
        );
        assert_eq!(received_at(&document.pools[1]), ASKED_AT + 1);
        assert_eq!(received_at(&document.pools[2]), ASKED_AT + 2);
        assert_eq!(
            request_agents(&asked.requests),
            [Some(AgentId::new(CODEX)), Some(AgentId::new(ANTIGRAVITY))]
        );

        let mut outcomes = answered(1);
        outcomes.extend(antigravity_answered(1));
        let asked = ask_with(
            &pools,
            &[("OPENAI_API_KEY", "set")],
            KeyCase::Sensitive,
            outcomes,
            1,
        );
        let document = asked.result.expect("the read succeeds");
        assert_eq!(
            printed(&document, "reason"),
            json!([null, "override-variable-set", null])
        );
        assert_eq!(received_at(&document.pools[0]), ASKED_AT + 1);
        assert_eq!(
            document.pools[1].state,
            PoolState::NotAsked(Reason::OverrideVariableSet)
        );
        assert_eq!(received_at(&document.pools[2]), ASKED_AT + 2);
        assert_eq!(
            request_agents(&asked.requests),
            [
                Some(AgentId::new(ADAPTER_ID)),
                Some(AgentId::new(ANTIGRAVITY))
            ]
        );
    }

    #[test]
    fn under_a_container_runner_antigravity_pools_are_not_asked() {
        let src = directory(&["src"]);
        let pools = [
            antigravity_pool("default", None),
            antigravity_pool("profiled", Some(src.as_str())),
        ];
        let not_asked = PoolState::NotAsked(Reason::RunnerIsContainer);
        let expected = [
            pool(
                "default",
                ANTIGRAVITY,
                Some(Account::Default),
                not_asked.clone(),
            ),
            pool("profiled", ANTIGRAVITY, Some(Account::Profile), not_asked),
        ];
        let none: &[(&str, &str)] = &[];
        let gemini_key: &[(&str, &str)] = &[("GEMINI_API_KEY", "set")];
        let google_key: &[(&str, &str)] = &[("GOOGLE_API_KEY", "set")];
        for keys in [none, gemini_key, google_key] {
            let asked = ask_under(
                RunnerKind::Container,
                &pools,
                keys,
                KeyCase::Sensitive,
                antigravity_answered(2),
                1,
            );
            let document = asked.result.expect("the read succeeds");
            assert_eq!(document.pools, expected, "{keys:?}");
            assert!(asked.started.is_empty(), "{keys:?}");
            assert!(asked.requests.is_empty(), "{keys:?}");
        }
    }

    #[test]
    fn antigravity_subprocess_failure_fates_map_to_their_unavailable_reasons() {
        let pools = [antigravity_pool("antigravity", None)];
        let valid = antigravity_answer(
            ANTIGRAVITY_FIVE_HOUR_REMAINING,
            ANTIGRAVITY_WEEKLY_REMAINING,
        );
        let limit = crate::tracker::transport::MAX_BODY_BYTES;
        let over = format!("\u{e9}{}", "a".repeat(limit - 1));
        assert_eq!(over.len(), limit + 1);
        let target = crate::runner::ProbeTarget::Agent(AgentId::new(ANTIGRAVITY));
        let invocation = crate::runner::InvocationId::probe(target, 0).expect("a probe identity");
        let failed = |fate: ProcessFate| -> Result<ProcessOutput, RunnerError> {
            let source = UpstrokeError::Refused {
                message: String::from("the runner could not run the CLI"),
            };
            Err(RunnerError::new(&invocation, fate, source))
        };
        let cases = [
            (
                "non-zero exit",
                Ok(output(Some(1), &valid)),
                Reason::CliFailed,
            ),
            ("signal exit", Ok(output(None, &valid)), Reason::CliFailed),
            (
                "timed out with zero exit",
                Ok(ProcessOutput {
                    timed_out: true,
                    ..output(Some(0), &valid)
                }),
                Reason::CliTimedOut,
            ),
            (
                "timed out without exit code",
                Ok(ProcessOutput {
                    timed_out: true,
                    ..output(None, &valid)
                }),
                Reason::CliTimedOut,
            ),
            (
                "output limited with zero exit",
                Ok(ProcessOutput {
                    output_limited: true,
                    ..output(Some(0), &valid)
                }),
                Reason::CliOutputTooLarge,
            ),
            (
                "output limited without exit code",
                Ok(ProcessOutput {
                    output_limited: true,
                    ..output(None, &valid)
                }),
                Reason::CliOutputTooLarge,
            ),
            (
                "stdout over body limit",
                Ok(output(Some(0), &over)),
                Reason::CliOutputTooLarge,
            ),
            (
                "never started",
                failed(ProcessFate::NeverStarted),
                Reason::CliNotStarted,
            ),
            ("gone", failed(ProcessFate::Gone), Reason::CliOutputLost),
        ];
        for (label, outcome, reason) in cases {
            let asked = ask_with(&pools, &[], KeyCase::Sensitive, vec![outcome], 1);
            let document = asked.result.expect("the read succeeds");
            assert_eq!(asked.requests.len(), 1, "{label}");
            let expected = [pool(
                "antigravity",
                ANTIGRAVITY,
                Some(Account::Default),
                PoolState::Unavailable(reason),
            )];
            assert_eq!(document.pools, expected, "{label}");
        }
    }

    #[test]
    fn an_unresolved_antigravity_start_names_antigravity() {
        let name = "antigravity-window";
        let pools = [antigravity_pool(name, None), codex_pool("next", None)];
        let target = crate::runner::ProbeTarget::Agent(AgentId::new(ANTIGRAVITY));
        let invocation = crate::runner::InvocationId::probe(target, 0).expect("a probe identity");
        let source = UpstrokeError::Refused {
            message: String::from("the runner could not tell whether the CLI ended"),
        };
        let undecided = RunnerError::new(&invocation, ProcessFate::Unresolved, source);
        let outcomes = vec![Err(undecided), Ok(output(Some(0), &codex_answer(40)))];
        let asked = ask_with(&pools, &[], KeyCase::Sensitive, outcomes, 1);
        assert_eq!(asked.requests.len(), 1);
        assert_eq!(asked.requests[0].agent, Some(AgentId::new(ANTIGRAVITY)));
        let refused = asked.result.expect_err("the read is refused");
        assert!(matches!(refused, UpstrokeError::Refused { .. }));
        let shown = serde_json::Value::String(String::from(name)).to_string();
        assert_eq!(shown, r#""antigravity-window""#);
        let expected = format!(
            "the window reader started Antigravity for pool {shown} and could not establish \
             that every process of that start has ended; one may still be running. No \
             document was printed"
        );
        let message = refused.to_string();
        assert_eq!(message, expected);
        assert!(message.contains("Antigravity"), "{message}");
        assert!(!message.contains("Claude Code"), "{message}");
        assert!(!message.contains("Codex"), "{message}");
    }

    #[test]
    fn model_windows_render_their_own_period_and_third_party_model_label() {
        assert_eq!(WindowPeriod::FiveHour.name(), "five_hour");
        assert_eq!(WindowPeriod::Week.name(), "week");
        assert_eq!(Model::ThirdParty.name(), "third_party");

        let five_hour_3p = Window {
            period: WindowPeriod::FiveHour,
            model: Model::ThirdParty,
            state: percent(number("44.24"), Some(1_796_220_600)),
        };
        let week_3p = Window {
            period: WindowPeriod::Week,
            model: Model::ThirdParty,
            state: percent(number("22.12"), Some(1_796_644_800)),
        };
        let account = account_windows(
            percent(number("22.6"), Some(1_796_220_600)),
            percent(number("61.26"), Some(1_796_644_800)),
        );
        let state = PoolState::Read(Reading {
            received_at: RECEIVED_AT,
            as_of: None,
            windows: account.clone(),
            model_windows: ModelWindows::Read(vec![five_hour_3p.clone(), week_3p]),
        });
        let value = read_back(vec![pool(
            "antigravity",
            ANTIGRAVITY,
            Some(Account::Default),
            state,
        )]);
        let entry = &value["pools"][0];
        assert_eq!(entry["model_windows"], "read");
        let expected_windows = json!([
            {
                "window": "five_hour",
                "model": null,
                "state": "read",
                "used_percent": 22.6,
                "resets_at": "2026-12-02T14:10:00Z",
            },
            {
                "window": "week",
                "model": null,
                "state": "read",
                "used_percent": 61.26,
                "resets_at": "2026-12-07T12:00:00Z",
            },
            {
                "window": "five_hour",
                "model": "third_party",
                "state": "read",
                "used_percent": 44.24,
                "resets_at": "2026-12-02T14:10:00Z",
            },
            {
                "window": "week",
                "model": "third_party",
                "state": "read",
                "used_percent": 22.12,
                "resets_at": "2026-12-07T12:00:00Z",
            },
        ]);
        assert_eq!(entry["windows"], expected_windows);

        let truncated_state = PoolState::Read(Reading {
            received_at: RECEIVED_AT,
            as_of: None,
            windows: account,
            model_windows: ModelWindows::Truncated(vec![five_hour_3p]),
        });
        let truncated_value = read_back(vec![pool(
            "antigravity",
            ANTIGRAVITY,
            Some(Account::Default),
            truncated_state,
        )]);
        let truncated_entry = &truncated_value["pools"][0];
        assert_eq!(truncated_entry["model_windows"], "truncated");
        let truncated_windows = truncated_entry["windows"]
            .as_array()
            .expect("an array of windows");
        assert_eq!(truncated_windows.len(), 3);
        assert_eq!(
            truncated_windows.get(2),
            Some(&json!({
                "window": "five_hour",
                "model": "third_party",
                "state": "read",
                "used_percent": 44.24,
                "resets_at": "2026-12-02T14:10:00Z",
            }))
        );
    }

    #[test]
    fn antigravity_read_round_trips_third_party_absent_and_unreadable_states() {
        let pools = [antigravity_pool("antigravity", None)];
        let gemini_5h_reset = rfc3339_utc(ASKED_AT + 3_600);
        let gemini_week_reset = rfc3339_utc(ASKED_AT + 604_800);
        let third_party_5h_reset = rfc3339_utc(ASKED_AT + 7_200);
        let third_party_week_reset = rfc3339_utc(ASKED_AT + 432_000);
        let gemini_group = json!({
            "name": "Gemini models",
            "buckets": [
                {
                    "id": "gemini-5h",
                    "window": "5h",
                    "remaining_fraction": ANTIGRAVITY_FIVE_HOUR_REMAINING,
                    "reset_time": gemini_5h_reset,
                },
                {
                    "id": "gemini-weekly",
                    "window": "weekly",
                    "remaining_fraction": ANTIGRAVITY_WEEKLY_REMAINING,
                    "reset_time": gemini_week_reset,
                },
            ],
        });
        let wrap = |groups: serde_json::Value| {
            format!(
                "{}\n",
                json!({
                    "status": "SUCCESS",
                    "command": {
                        "name": "usage",
                        "data": {
                            "groups": groups,
                        },
                    },
                })
            )
        };

        let with_third_party = wrap(json!([
            gemini_group,
            {
                "name": "Claude and GPT models",
                "buckets": [
                    {
                        "id": "3p-5h",
                        "window": "5h",
                        "remaining_fraction": 0.5576,
                        "reset_time": third_party_5h_reset,
                    },
                    {
                        "id": "3p-weekly",
                        "window": "weekly",
                        "remaining_fraction": 0.7788,
                        "reset_time": third_party_week_reset,
                    },
                ],
            },
        ]));
        let asked = ask_with(
            &pools,
            &[],
            KeyCase::Sensitive,
            vec![Ok(output(Some(0), &with_third_party))],
            1,
        );
        let document = asked.result.expect("Antigravity with 3p group is read");
        let text = document.render_json().expect("the document prints");
        let value = parse(&text);
        let entry = &value["pools"][0];
        assert_eq!(entry["state"], "read");
        assert_eq!(entry["model_windows"], "read");
        assert_eq!(
            entry["windows"],
            json!([
                {
                    "window": "five_hour",
                    "model": null,
                    "state": "read",
                    "used_percent": 22.6,
                    "resets_at": gemini_5h_reset,
                },
                {
                    "window": "week",
                    "model": null,
                    "state": "read",
                    "used_percent": 61.26,
                    "resets_at": gemini_week_reset,
                },
                {
                    "window": "five_hour",
                    "model": "third_party",
                    "state": "read",
                    "used_percent": 44.24,
                    "resets_at": third_party_5h_reset,
                },
                {
                    "window": "week",
                    "model": "third_party",
                    "state": "read",
                    "used_percent": 22.12,
                    "resets_at": third_party_week_reset,
                },
            ])
        );

        let expected_gemini_rows = json!([
            {
                "window": "five_hour",
                "model": null,
                "state": "read",
                "used_percent": 22.6,
                "resets_at": gemini_5h_reset,
            },
            {
                "window": "week",
                "model": null,
                "state": "read",
                "used_percent": 61.26,
                "resets_at": gemini_week_reset,
            },
        ]);

        let gemini_only = wrap(json!([gemini_group]));
        let asked = ask_with(
            &pools,
            &[],
            KeyCase::Sensitive,
            vec![Ok(output(Some(0), &gemini_only))],
            1,
        );
        let document = asked.result.expect("Gemini-only Antigravity is read");
        let value = parse(&document.render_json().expect("the document prints"));
        let entry = &value["pools"][0];
        assert_eq!(entry["state"], "read");
        assert_eq!(entry["model_windows"], "absent");
        assert_eq!(entry["windows"], expected_gemini_rows);

        let malformed_third_party = wrap(json!([
            gemini_group,
            {
                "name": "Claude and GPT models",
                "buckets": [
                    {
                        "id": "3p-5h",
                        "window": "5h",
                        "remaining_fraction": 0.5576,
                    },
                    {
                        "id": "3p-5h-dup",
                        "window": "5h",
                        "remaining_fraction": 0.7788,
                    },
                ],
            },
        ]));
        let asked = ask_with(
            &pools,
            &[],
            KeyCase::Sensitive,
            vec![Ok(output(Some(0), &malformed_third_party))],
            1,
        );
        let document = asked
            .result
            .expect("Antigravity with malformed 3p group still reads Gemini");
        let value = parse(&document.render_json().expect("the document prints"));
        let entry = &value["pools"][0];
        assert_eq!(entry["state"], "read");
        assert_eq!(entry["model_windows"], "unreadable");
        assert_eq!(entry["windows"], expected_gemini_rows);
    }
}
