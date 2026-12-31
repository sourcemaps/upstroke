#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::capacity::PoolKind;
use crate::capacity::usage::unix_from_rfc3339;
use crate::error::UpstrokeError;
use crate::ir::{Effort, Outcome, WorkerProfile};
use crate::runner::invocation::InvocationId;
use crate::runner::{AgentId, CommandSpec, ExecutionRole, ProbeTarget, Runner, RunnerRequest};

use super::proc::ProcessOutput;
use super::{antigravity, claude, codex, copilot};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthState {
    Authenticated,
    NotAuthenticated,
    Unknown,
}

impl std::fmt::Display for AuthState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Authenticated => "signed in",
            Self::NotAuthenticated => {
                "NOT signed in — log in with the vendor's own CLI before running"
            }
            Self::Unknown => "auth state could not be determined",
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Discovery {
    pub auth: AuthState,
    pub models: Vec<String>,
    pub shape: Option<PoolKind>,
    pub notes: Vec<String>,
}

impl Discovery {
    pub fn unknown() -> Self {
        Self {
            auth: AuthState::Unknown,
            models: Vec::new(),
            shape: None,
            notes: Vec::new(),
        }
    }

    pub fn with_note(mut self, note: impl Into<String>) -> Self {
        self.notes.push(note.into());
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Caps {
    pub version: String,
    pub json_output: bool,
    pub session_resume: bool,
    pub cost_reporting: bool,
    pub read_only_mode: bool,
    pub acp: bool,
    pub model_list: bool,
    /// Every model the CLI lists, or `None` for an agent whose CLI gives no such list. It is
    /// evidence of the moment it was probed, so it is never written out or read back.
    #[serde(skip)]
    pub models: Option<Vec<ListedModel>>,
}

/// One entry of the model list an agent's CLI prints.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListedModel {
    /// The exact name, as `--model` takes it.
    pub name: String,
    /// The levels the model supports, each once, without those Upstroke does not know.
    pub efforts: Vec<Effort>,
    /// The retirement time as the CLI printed it, which need not be a readable time.
    pub retirement_at: Option<String>,
}

/// Checks that `agent` can run `model` at `effort`, by what its probe reported in `caps`.
///
/// Only Codex gives a list to check, so every other agent passes. A list may name a model twice,
/// and one entry that is retired or lacks the effort is enough to refuse.
///
/// # Errors
///
/// Returns the reason as one sentence without a full stop when the probe reported no list, or when
/// the list lacks the exact name, gives a retirement time at or before `now_unix`, or lacks the
/// effort. A retirement time that is missing or cannot be read is no evidence of a retirement.
pub fn check_binding(
    agent: &str,
    caps: Option<&Caps>,
    model: &str,
    effort: Effort,
    now_unix: u64,
) -> Result<(), String> {
    if agent != codex::ADAPTER_ID {
        return Ok(());
    }
    let Some((version, models)) =
        caps.and_then(|caps| Some((&caps.version, caps.models.as_ref()?)))
    else {
        return Err("the Codex CLI reported no model list".to_owned());
    };
    let entries: Vec<&ListedModel> = models.iter().filter(|entry| entry.name == model).collect();
    if entries.is_empty() {
        return Err(format!("codex {version} does not list model `{model}`"));
    }
    let retired_on = entries
        .iter()
        .filter_map(|entry| entry.retirement_at.as_deref())
        .find(|printed| unix_from_rfc3339(printed).is_some_and(|at| at <= now_unix));
    if let Some(printed) = retired_on {
        return Err(format!("model `{model}` was retired on {printed}"));
    }
    if entries.iter().any(|entry| !entry.efforts.contains(&effort)) {
        return Err(format!(
            "codex {version} lists model `{model}` without the effort level `{effort}`"
        ));
    }
    Ok(())
}

#[derive(Debug, Clone)]
pub struct TaskRun {
    pub prompt: String,
    pub profile: WorkerProfile,
    pub workspace: PathBuf,
    pub gate_cmds: Vec<String>,
    pub resume_session: Option<String>,
    pub settings_path: Option<PathBuf>,
    /// The files outside its checkout that this attempt is ordered to write; empty for a
    /// reviewer.
    pub ordered_artifacts: Vec<PathBuf>,
}

#[must_use]
pub fn probe_workspace() -> PathBuf {
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

pub fn probe_request(
    agent: &str,
    command: CommandSpec,
    ordinal: u32,
    timeout: Duration,
) -> Result<RunnerRequest, UpstrokeError> {
    let agent = AgentId::new(agent);
    Ok(RunnerRequest {
        command,
        workspace: probe_workspace(),
        role: ExecutionRole::Probe(ProbeTarget::Agent(agent.clone())),
        timeout,
        agent: Some(agent.clone()),
        invocation: InvocationId::probe(ProbeTarget::Agent(agent), ordinal)?,
        credential_profile: None,
    })
}

pub trait AgentAdapter: Send + Sync {
    fn id(&self) -> &'static str;
    fn probe(&self, runner: &dyn Runner) -> Result<Caps, UpstrokeError>;
    fn build(&self, run: &TaskRun) -> Result<CommandSpec, UpstrokeError>;
    fn parse(&self, out: &ProcessOutput) -> Result<Outcome, UpstrokeError>;

    fn discover(&self, _runner: &dyn Runner, _caps: &Caps) -> Result<Discovery, UpstrokeError> {
        Ok(Discovery::unknown())
    }

    fn stdin_payload<'a>(&self, run: &'a TaskRun) -> &'a str {
        &run.prompt
    }

    fn materialize_permissions(
        &self,
        _profile: &WorkerProfile,
        _gate_cmds: &[String],
        _dir: &std::path::Path,
        _stem: &str,
    ) -> Result<Option<PathBuf>, UpstrokeError> {
        Ok(None)
    }
}

pub trait AdapterSource {
    fn get(&self, id: &str) -> Option<&dyn AgentAdapter>;

    fn shared(&self) -> Option<Arc<dyn AdapterSource + Send + Sync>> {
        None
    }
}

pub struct BuiltinAdapters;

impl AdapterSource for BuiltinAdapters {
    fn get(&self, id: &str) -> Option<&dyn AgentAdapter> {
        by_id(id).map(|a| a as &dyn AgentAdapter)
    }

    fn shared(&self) -> Option<Arc<dyn AdapterSource + Send + Sync>> {
        Some(Arc::new(Self))
    }
}

pub static ADAPTERS: &[&dyn AgentAdapter] = &[
    &claude::ClaudeCodeAdapter,
    &copilot::CopilotAdapter,
    &codex::CodexAdapter,
    &antigravity::AntigravityAdapter,
];

pub fn by_id(id: &str) -> Option<&'static dyn AgentAdapter> {
    ADAPTERS.iter().copied().find(|a| a.id() == id)
}

pub(crate) fn missing_effort_levels(help: &str) -> Vec<Effort> {
    let mut block = String::new();
    let mut collecting = false;
    for line in help.lines() {
        if !collecting {
            if line.contains("--effort") {
                collecting = true;
                block.push_str(line);
                block.push('\n');
            }
            continue;
        }
        if line.trim_start().starts_with('-') {
            break;
        }
        block.push_str(line);
        block.push('\n');
    }
    if !collecting {
        return Effort::ALL.to_vec();
    }

    let advertised: Vec<Effort> = block
        .split(|character: char| !character.is_ascii_alphanumeric())
        .filter_map(Effort::parse)
        .collect();
    Effort::ALL
        .into_iter()
        .filter(|effort| !advertised.contains(effort))
        .collect()
}

pub(crate) fn advertises_flag(help: &str, flag: &str) -> bool {
    help.split(|character: char| character.is_whitespace() || character == ',')
        .map(|token| token.split(['=', ':']).next().unwrap_or(token))
        .any(|name| name == flag)
}

pub fn looks_rate_limited(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    [
        "usage limit",
        "rate limit",
        "rate_limit",
        "limit reached",
        "limit exceeded",
        "overloaded",
        "quota exceeded",
        "insufficient credits",
        "out of credits",
        "premium request",
        "monthly limit",
        "429",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
        || hits_a_quota_window(&lower)
}

fn hits_a_quota_window(lower: &str) -> bool {
    lower
        .split("hit your ")
        .skip(1)
        .any(|after| after_a_quota_window(after).is_some())
}

fn after_a_quota_window(after: &str) -> Option<&str> {
    let hours = after.trim_start_matches(|character: char| character.is_ascii_digit());
    if hours.len() < after.len() {
        return hours.strip_prefix("-hour").and_then(after_a_whole_limit);
    }
    let window_end = after.trim_start_matches(|character: char| character.is_ascii_lowercase());
    let after_limit = after_a_whole_limit(window_end)?;
    let window = after.get(..after.len().checked_sub(window_end.len())?)?;
    match window {
        "session" | "weekly" => Some(after_limit),
        "opus" | "sonnet" | "haiku" | "fable" if when_it_resets(after_limit).is_some() => {
            Some(after_limit)
        }
        _ => None,
    }
}

fn after_a_whole_limit(window_end: &str) -> Option<&str> {
    window_end.strip_prefix(" limit").filter(|after_limit| {
        !after_limit
            .starts_with(|character: char| character.is_ascii_alphanumeric() || character == '_')
    })
}

fn when_it_resets(after_limit: &str) -> Option<&str> {
    after_limit
        .trim_start_matches(|character: char| !(character.is_alphanumeric() || character == '_'))
        .strip_prefix("resets ")
}

pub fn names_a_quota_limit(text: &str) -> bool {
    !matches!(the_limits_reset(text), LimitsReset::NoLimit)
}

pub fn reset_at_from_limit_message(text: &str, now_unix: u64) -> Option<String> {
    let LimitsReset::Reset(reset) = the_limits_reset(text) else {
        return None;
    };
    let (date, time) = match leading_month(reset) {
        Some((month, rest)) => {
            let (day, rest) = leading_digits(rest)?;
            let rest = rest.strip_prefix(", ")?;
            (Some((month, day)), rest)
        }
        None => (None, reset),
    };
    let (second_of_day, zone) = time_of_day(time)?;
    if !zone.starts_with(" (UTC)") {
        return None;
    }

    let now = i64::try_from(now_unix).ok()?;
    let today = now.div_euclid(86_400);
    let days = match date {
        None => [today.checked_sub(1)?, today, today.checked_add(1)?].map(Some),
        Some((month, day)) => {
            let (year, _, _) = crate::util::civil_from_days(today);
            [year.checked_sub(1)?, year, year.checked_add(1)?]
                .map(|year| epoch_day(year, month, day))
        }
    };
    let mut nearest: Option<i64> = None;
    for day in days.into_iter().flatten() {
        let at = day.checked_mul(86_400)?.checked_add(second_of_day)?;
        if nearest.is_none_or(|best| at.abs_diff(now) <= best.abs_diff(now)) {
            nearest = Some(at);
        }
    }
    let nearest = nearest?;
    let (year, _, _) = crate::util::civil_from_days(nearest.div_euclid(86_400));
    if !(0..=9_999).contains(&year) {
        return None;
    }
    Some(crate::util::rfc3339_utc(u64::try_from(nearest).ok()?))
}

enum LimitsReset<'a> {
    NoLimit,
    NoReset,
    Reset(&'a str),
}

fn the_limits_reset(text: &str) -> LimitsReset<'_> {
    let lower = text.to_ascii_lowercase();
    let mut found = LimitsReset::NoLimit;
    let mut line_start = 0;
    let mut lines = text.split_inclusive('\n').peekable();
    while let Some(line) = lines.next() {
        let lower_from_line = lower.get(line_start..).unwrap_or_default();
        line_start += line.len();
        let mut after_the_last = None;
        for after_limit in after_each_limit_on(without_its_ending(line), lower_from_line) {
            if let Some(reset) = when_it_resets(after_limit) {
                return LimitsReset::Reset(reset);
            }
            after_the_last = Some(after_limit);
        }
        let Some(after_the_last) = after_the_last else {
            continue;
        };
        found = LimitsReset::NoReset;
        if carries_a_reset(after_the_last) {
            continue;
        }
        if let Some(reset) = lines
            .peek()
            .copied()
            .map(without_its_ending)
            .and_then(|next_line| next_line.strip_prefix("resets "))
        {
            return LimitsReset::Reset(reset);
        }
    }
    found
}

fn after_each_limit_on<'text>(
    line: &'text str,
    lower_from_line: &str,
) -> impl Iterator<Item = &'text str> {
    lower_from_line
        .get(..line.len())
        .unwrap_or_default()
        .match_indices("hit your ")
        .filter_map(move |(at, needle)| {
            let after_limit = lower_from_line
                .get(at + needle.len()..)
                .and_then(after_a_quota_window)?;
            line.get(lower_from_line.len().checked_sub(after_limit.len())?..)
        })
}

fn without_its_ending(line: &str) -> &str {
    let Some(line) = line.strip_suffix('\n') else {
        return line;
    };
    line.strip_suffix('\r').unwrap_or(line)
}

fn carries_a_reset(text: &str) -> bool {
    text.match_indices("resets ").any(|(at, _)| {
        text.get(..at).is_some_and(|before| {
            !before
                .ends_with(|character: char| character.is_ascii_alphanumeric() || character == '_')
        })
    })
}

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

fn leading_month(text: &str) -> Option<(i64, &str)> {
    MONTHS.iter().zip(1..).find_map(|(name, number)| {
        text.strip_prefix(name)
            .and_then(|rest| rest.strip_prefix(' '))
            .map(|rest| (number, rest))
    })
}

fn leading_digits(text: &str) -> Option<(i64, &str)> {
    let length = text
        .find(|character: char| !character.is_ascii_digit())
        .unwrap_or(text.len());
    if !(1..=2).contains(&length) {
        return None;
    }
    let (digits, rest) = text.split_at_checked(length)?;
    Some((digits.parse().ok()?, rest))
}

fn time_of_day(text: &str) -> Option<(i64, &str)> {
    let (hour, rest) = leading_digits(text)?;
    let (minute, rest) = match rest.strip_prefix(':') {
        Some(after) => {
            let (minute, rest) = leading_digits(after)?;
            if after.len() - rest.len() != 2 {
                return None;
            }
            (minute, rest)
        }
        None => (0, rest),
    };
    let (afternoon, rest) = match (rest.strip_prefix("am"), rest.strip_prefix("pm")) {
        (Some(rest), _) => (false, rest),
        (None, Some(rest)) => (true, rest),
        (None, None) => return None,
    };
    if !(1..=12).contains(&hour) || !(0..=59).contains(&minute) {
        return None;
    }
    let hour = hour % 12 + if afternoon { 12 } else { 0 };
    Some((hour * 3600 + minute * 60, rest))
}

fn epoch_day(year: i64, month: i64, day: i64) -> Option<i64> {
    let days = crate::util::days_from_civil(year, month, day);
    (crate::util::civil_from_days(days) == (year, month, day)).then_some(days)
}

#[cfg(test)]
mod built_program_tests;
#[cfg(test)]
mod probe_identity_tests;
#[cfg(test)]
mod tests;
