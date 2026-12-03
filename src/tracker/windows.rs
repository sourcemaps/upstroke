//! Extended notes: `docs/internals/tracker/windows.md`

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
use crate::runner::{Runner, RunnerRequest};
use crate::util::rfc3339_utc;

mod claude;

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

pub fn host_runner(base: Vec<(OsString, OsString)>) -> HostRunner {
    HostRunner::new().with_environment(HostEnvironment::with_base(base, KeyCase::current()))
}

pub fn read<R: Runner>(
    pools: &[Pool],
    environment: Vec<(OsString, OsString)>,
    case: KeyCase,
    start: impl FnOnce(Vec<(OsString, OsString)>) -> R,
    now: &dyn Fn() -> u64,
) -> Result<Document, UpstrokeError> {
    let asked_at = now();
    let overridden = environment.iter().any(|(name, _)| {
        ["CLAUDE_CODE_OAUTH_TOKEN", "ANTHROPIC_API_KEY"]
            .into_iter()
            .any(|key| case.same_key(name, OsStr::new(key)))
    });
    let inherited = environment
        .iter()
        .find(|(name, _)| case.same_key(name, OsStr::new("CLAUDE_CONFIG_DIR")))
        .map(|(_, value)| PathBuf::from(value));
    let stripped: Vec<(OsString, OsString)> = environment
        .into_iter()
        .filter(|(name, _)| !claude_or_anthropic(case, name))
        .collect();
    let mut keys = Vec::new();
    let mut slots = Vec::new();
    let mut readings = Vec::new();
    for pool in pools {
        let (account, key) = placed(pool, overridden, inherited.as_ref());
        let slot = key.and_then(|key| slot_of(&mut keys, key, &pool.name));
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
        for (position, (directory, name)) in keys.iter().enumerate() {
            let state = ask(&runner, position, directory.as_ref(), name, now)?;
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

fn claude_or_anthropic(case: KeyCase, name: &OsStr) -> bool {
    let bytes = name.as_encoded_bytes();
    ["CLAUDE", "ANTHROPIC"].into_iter().any(|prefix| {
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
    overridden: bool,
    inherited: Option<&PathBuf>,
) -> (Option<Account>, Result<Option<PathBuf>, Reason>) {
    if pool.kind != PoolKind::SubscriptionWindow {
        return (None, Err(Reason::NotASubscriptionPool));
    }
    if pool.agent != crate::agent::claude::ADAPTER_ID {
        return (None, Err(Reason::NoWindowReaderForAgent));
    }
    match pool.profile.as_deref() {
        Some(profile) => (Some(Account::Profile), profile_key(profile, overridden)),
        None if overridden => (Some(Account::Default), Err(Reason::OverrideVariableSet)),
        None => (Some(Account::Default), Ok(inherited.cloned())),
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
    keys: &mut Vec<(Option<PathBuf>, &'a str)>,
    key: Option<PathBuf>,
    name: &'a str,
) -> Result<usize, Reason> {
    if let Some(position) = keys.iter().position(|(known, _)| *known == key) {
        return Ok(position);
    }
    if keys.len() >= 16 {
        return Err(Reason::TooManyAccounts);
    }
    let position = keys.len();
    keys.push((key, name));
    Ok(position)
}

fn ask<R: Runner>(
    runner: &R,
    position: usize,
    directory: Option<&PathBuf>,
    name: &str,
    now: &dyn Fn() -> u64,
) -> Result<PoolState, UpstrokeError> {
    let Some(request) = request_for(position, directory) else {
        return Ok(PoolState::Unavailable(Reason::CliNotStarted));
    };
    let answer = runner.run_blocking(&request);
    let received = now();
    match answer {
        Ok(output) => Ok(state_of(&output, received)),
        Err(error) => match error.fate {
            ProcessFate::Unresolved => Err(unresolved(name)),
            ProcessFate::NeverStarted => Ok(PoolState::Unavailable(Reason::CliNotStarted)),
            ProcessFate::Gone => Ok(PoolState::Unavailable(Reason::CliOutputLost)),
        },
    }
}

fn request_for(position: usize, directory: Option<&PathBuf>) -> Option<RunnerRequest> {
    let arguments: Vec<String> = claude::ARGUMENTS.into_iter().map(String::from).collect();
    let command = crate::agent::bin::Invocation::named(crate::agent::claude::CLI)
        .spec(&arguments)
        .ok()?
        .stdin(claude::REQUEST);
    let ordinal = u32::try_from(position).ok()?;
    let request = crate::agent::probe_request(
        crate::agent::claude::ADAPTER_ID,
        command,
        ordinal,
        Duration::from_secs(20),
    )
    .ok()?;
    match directory {
        Some(directory) => Some(request.with_credential_profile(directory.clone())),
        None => Some(request),
    }
}

fn state_of(output: &ProcessOutput, received: u64) -> PoolState {
    if output.timed_out {
        return PoolState::Unavailable(Reason::CliTimedOut);
    }
    if output.output_limited || output.stdout.len() > super::transport::MAX_BODY_BYTES {
        return PoolState::Unavailable(Reason::CliOutputTooLarge);
    }
    if output.code != Some(0) {
        return PoolState::Unavailable(Reason::CliFailed);
    }
    match claude::judge(&output.stdout, received) {
        Ok(judged) => PoolState::Read(Reading {
            received_at: received,
            as_of: judged.as_of,
            windows: judged.windows,
            model_windows: judged.model_windows,
        }),
        Err(reason) => PoolState::Unavailable(reason),
    }
}

fn unresolved(name: &str) -> UpstrokeError {
    let name = escape_above_ascii(&serde_json::Value::String(name.to_owned()).to_string());
    UpstrokeError::Refused {
        message: format!(
            "the window reader started Claude Code for pool {name} and could not establish \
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
            as_of,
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
    fn the_eighteen_reason_codes_are_these_in_this_order_and_no_two_alike() {
        let codes = [
            "not-a-subscription-pool",
            "no-window-reader-for-agent",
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
        assert_eq!(distinct.len(), 18);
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
    fn a_percentage_prints_as_the_number_read_never_rounded_or_scaled() {
        let fable = Window {
            model: Model::Fable,
            state: percent(number("25.2500"), None),
        };
        let opus = Window {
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
}
