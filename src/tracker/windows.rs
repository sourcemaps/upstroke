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
//! are preserved verbatim, except that a Claude Code share below 0.005 is
//! written as `0`; Antigravity is the explicit conversion exception,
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
    let Placement {
        mut readings,
        slots,
        keys,
    } = place_pools(pools, runner, &snapshot);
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
                    // Each alias owns the result of the account's single request.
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

struct Placement<'a> {
    readings: Vec<PoolReading>,
    // One entry per reading. Only this read's keys give the indices meaning.
    slots: Vec<Option<usize>>,
    keys: Vec<(&'a str, Option<PathBuf>, &'a str)>,
}

fn place_pools<'a>(pools: &'a [Pool], runner: RunnerKind, snapshot: &Snapshot) -> Placement<'a> {
    let mut keys = Vec::new();
    let mut slots = Vec::new();
    let mut readings = Vec::new();
    for pool in pools {
        let (account, key) = placed(pool, runner, snapshot);
        let slot = key.and_then(|key| slot_of(&mut keys, pool.agent.as_str(), key, &pool.name));
        // The returned document owns its labels independently of the pool configuration.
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
    Placement {
        readings,
        slots,
        keys,
    }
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
mod tests;
