//! Extended notes: `docs/internals/agent/antigravity.md`
#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::path::PathBuf;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use super::bin::{self, Invocation};
use super::proc::ProcessOutput;
use super::{AgentAdapter, Caps, Discovery, TaskRun, looks_rate_limited, probe_request};
use crate::error::UpstrokeError;
use crate::ir::{Effort, Outcome, OutcomeStatus, PermissionMode, Usage};
use crate::runner::{CommandSpec, Runner};
use crate::util;

pub const ADAPTER_ID: &str = "antigravity";

const CLI: &str = "agy";

const PROBE_TIMEOUT: Duration = Duration::from_secs(60);

const INSTALL_HINT: &str =
    "Install the Antigravity CLI (`agy`) there, or select a different agent.";

const REQUIRED_FLAGS: [&str; 7] = [
    "--output-format",
    "--input-format",
    "--disable-slash-commands",
    "--model",
    "--effort",
    "--settings",
    "--resume",
];

const REQUIRED_VALUES: [(&str, &str); 2] = [
    ("--output-format", "stream-json"),
    ("--input-format", "text"),
];

mod probe_ordinal {
    pub const VERSION: u32 = 0;
    pub const HELP: u32 = 1;
}

pub struct AntigravityAdapter;

impl AgentAdapter for AntigravityAdapter {
    fn id(&self) -> &'static str {
        ADAPTER_ID
    }

    fn probe(&self, runner: &dyn Runner) -> Result<Caps, UpstrokeError> {
        let invocation = cli();
        let program = invocation.display();
        let out = runner
            .run_blocking(&probe_request(
                ADAPTER_ID,
                invocation.spec(&["--version".to_owned()])?,
                probe_ordinal::VERSION,
                PROBE_TIMEOUT,
            )?)
            .map_err(|cause| {
                bin::boundary_refused(CLI, INSTALL_HINT, &UpstrokeError::from(cause))
            })?;
        check_completed(&program, "--version", &out)?;
        let version = bin::extract_version(&out.stdout);
        if version.is_empty() {
            return Err(UpstrokeError::Agent {
                message: format!("`{program}` --version printed no version"),
            });
        }

        let help = runner.run_blocking(&probe_request(
            ADAPTER_ID,
            invocation.spec(&["--help".to_owned()])?,
            probe_ordinal::HELP,
            PROBE_TIMEOUT,
        )?)?;
        let help_text = checked_help(&program, &help)?;
        validate_help(&version, &help_text)?;
        Ok(Caps {
            version,
            json_output: true,
            session_resume: true,
            cost_reporting: false,
            read_only_mode: true,
            acp: advertises_subcommand(&help_text, "acp"),
            model_list: advertises_subcommand(&help_text, "models"),
        })
    }

    fn build(&self, run: &TaskRun) -> Result<CommandSpec, UpstrokeError> {
        cli().spec(&build_args(run)?)
    }

    fn parse(&self, out: &ProcessOutput) -> Result<Outcome, UpstrokeError> {
        Ok(parse_output(out))
    }

    fn discover(&self, _runner: &dyn Runner, _caps: &Caps) -> Result<Discovery, UpstrokeError> {
        Ok(Discovery::unknown().with_note(
            "auth state and the live model listing were not queried, because discovery for this \
             agent uses neither the network nor spend; the roster is the catalog shipped with \
             upstroke, not something confirmed here",
        ))
    }
}

fn cli() -> Invocation {
    Invocation::named(CLI)
}

fn check_completed(program: &str, flag: &str, out: &ProcessOutput) -> Result<(), UpstrokeError> {
    let failure = if out.output_limited {
        "exceeded the output limit".to_owned()
    } else if out.timed_out {
        "timed out".to_owned()
    } else if out.code != Some(0) {
        format!("exited with {:?}: {}", out.code, out.stderr.trim())
    } else {
        return Ok(());
    };
    Err(UpstrokeError::Agent {
        message: format!("`{program}` {flag} {failure}"),
    })
}

fn checked_help(program: &str, help: &ProcessOutput) -> Result<String, UpstrokeError> {
    check_completed(program, "--help", help)?;
    [&help.stdout, &help.stderr]
        .into_iter()
        .find(|stream| !stream.trim().is_empty())
        .cloned()
        .ok_or_else(|| UpstrokeError::Agent {
            message: format!("`{program}` --help printed nothing on stdout or stderr"),
        })
}

fn validate_help(version: &str, help: &str) -> Result<(), UpstrokeError> {
    let flags = REQUIRED_FLAGS
        .into_iter()
        .filter(|flag| !super::advertises_flag(help, flag))
        .map(str::to_owned);
    let values = REQUIRED_VALUES
        .into_iter()
        .filter(|(flag, value)| !option_advertises(help, flag, value))
        .map(|(flag, value)| format!("{flag} {value}"));
    let efforts = super::missing_effort_levels(help)
        .into_iter()
        .map(|effort| format!("--effort {effort}"));
    let missing: Vec<String> = flags.chain(values).chain(efforts).collect();
    if missing.is_empty() {
        return Ok(());
    }
    Err(UpstrokeError::Agent {
        message: format!(
            "{CLI} {version} does not advertise what this adapter requires: {}. Refusing before \
             spend, because known-good behavior is pinned per version — upgrade upstroke or pin \
             an older {CLI}.",
            missing.join(", ")
        ),
    })
}

fn option_advertises(help: &str, flag: &str, value: &str) -> bool {
    let declarations = help.lines().filter(|line| declares(line, flag));
    let Some(column) = declarations.map(indent).min() else {
        return false;
    };
    let mut in_block = false;
    help.lines().any(|line| {
        if indent(line) <= column || line.trim_start().starts_with('-') {
            in_block = indent(line) == column && declares(line, flag);
        }
        in_block && names_value(line, value)
    })
}

fn declares(line: &str, flag: &str) -> bool {
    let mut names = line.trim_start().split([' ', '\t', ',', '=', ':']);
    names.next() == Some(flag)
}

fn indent(line: &str) -> usize {
    line.len() - line.trim_start().len()
}

fn names_value(line: &str, value: &str) -> bool {
    line.split(|character: char| !character.is_ascii_alphanumeric() && character != '-')
        .any(|token| token == value)
}

fn advertises_subcommand(help: &str, name: &str) -> bool {
    help.lines()
        .skip_while(|line| line.trim() != "Available subcommands:")
        .skip(1)
        .take_while(|line| line.starts_with(char::is_whitespace))
        .any(|line| line.split_whitespace().next() == Some(name))
}

pub fn build_args(run: &TaskRun) -> Result<Vec<String>, UpstrokeError> {
    let profile = &run.profile;
    let effort = resolve_effort(&profile.model, profile.effort)?;
    let mut args = vec![
        "--output-format".to_owned(),
        "stream-json".to_owned(),
        "--input-format".to_owned(),
        "text".to_owned(),
        "--disable-slash-commands".to_owned(),
        "--model".to_owned(),
        profile.model.clone(),
    ];
    if let Some(effort) = effort {
        args.push("--effort".to_owned());
        args.push(effort.to_string());
    }
    args.push("--settings".to_owned());
    args.push(session_settings(run)?);
    if let Some(session) = &run.resume_session {
        args.push("--resume".to_owned());
        args.push(session.clone());
    }
    args.extend(profile.extra_args.iter().cloned());
    Ok(args)
}

fn resolve_effort(model: &str, effort: Option<Effort>) -> Result<Option<Effort>, UpstrokeError> {
    let (base, pinned) = match pinned_effort(model) {
        Some((base, pinned)) => (base, Some(pinned)),
        None => (model, None),
    };
    let Some(supported) = supported_efforts(base) else {
        return Ok(effort);
    };
    let requested = pinned.or(effort);
    if let Some(level) = requested.filter(|level| !supported.contains(level)) {
        return Err(UpstrokeError::Refused {
            message: format!(
                "antigravity model `{model}` does not support effort `{level}`; supported levels: \
                 {}. Pin `{base}` with effort {} instead.",
                join_levels(supported.iter(), ", "),
                join_levels(supported.iter().rev().take(2), " or ")
            ),
        });
    }
    match (pinned, effort) {
        (Some(pinned), Some(asked)) if pinned != asked => Err(UpstrokeError::Refused {
            message: format!(
                "antigravity model `{model}` fixes effort `{pinned}`, which conflicts with the \
                 requested effort `{asked}`. Pin the unsuffixed base model `{base}` instead and \
                 choose the effort separately; supported levels: {}.",
                join_levels(supported.iter(), ", ")
            ),
        }),
        (Some(_), _) => Ok(None),
        (None, _) => Ok(effort),
    }
}

fn pinned_effort(model: &str) -> Option<(&str, Effort)> {
    let (base, suffix) = model.rsplit_once('-')?;
    supported_efforts(base)?;
    let pinned = Effort::ALL
        .into_iter()
        .find(|effort| effort.to_string() == suffix)?;
    Some((base, pinned))
}

fn supported_efforts(base: &str) -> Option<&'static [Effort]> {
    match base {
        "gemini-4-neon" | "gemini-4-hydrogen" => {
            Some(&[Effort::Low, Effort::Medium, Effort::High, Effort::XHigh])
        }
        "gemini-4-carbon" => Some(&[Effort::Low, Effort::Medium, Effort::High]),
        _ => None,
    }
}

fn join_levels<'a>(levels: impl Iterator<Item = &'a Effort>, separator: &str) -> String {
    levels
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(separator)
}

#[derive(Serialize)]
struct SessionSettings {
    #[serde(rename = "toolPermission")]
    tool_permission: &'static str,
    permissions: Permissions,
}

#[derive(Serialize)]
struct Permissions {
    #[serde(skip_serializing_if = "Option::is_none")]
    allow: Option<Vec<String>>,
    deny: [&'static str; 2],
}

fn session_settings(run: &TaskRun) -> Result<String, UpstrokeError> {
    let gates = run.gate_cmds.iter();
    let permissions = match run.profile.permissions {
        PermissionMode::ReadOnly => Permissions {
            allow: None,
            deny: ["write_file(*)", "command(*)"],
        },
        PermissionMode::Edit => Permissions {
            allow: Some(gates.map(|gate| format!("command({gate})")).collect()),
            deny: ["command(curl)", "command(wget)"],
        },
    };
    let settings = SessionSettings {
        tool_permission: "request-review",
        permissions,
    };
    serde_json::to_string(&settings).map_err(|error| UpstrokeError::Agent {
        message: format!("the `{CLI}` session settings could not be serialized: {error}"),
    })
}

#[derive(Deserialize)]
struct StreamEvent {
    event: Option<String>,
    conversation_id: Option<String>,
    result: Option<ResultPayload>,
}

#[derive(Deserialize)]
struct ResultPayload {
    conversation_id: Option<String>,
    status: Option<String>,
    response: Option<String>,
    error: Option<String>,
    num_turns: Option<u32>,
    usage: Option<RawUsage>,
    denied_actions: Option<Vec<DeniedAction>>,
}

#[derive(Deserialize)]
struct RawUsage {
    input_tokens: Option<u64>,
    output_tokens: Option<u64>,
    cache_read_tokens: Option<u64>,
    thinking_tokens: Option<u64>,
}

#[derive(Deserialize)]
struct DeniedAction {
    action: Option<String>,
    display_name: Option<String>,
}

enum Conversation {
    Unset,
    Seen(String),
    Conflict,
}

impl Conversation {
    fn observe(self, id: Option<&str>) -> Self {
        let Some(id) = present(id) else {
            return self;
        };
        match self {
            Self::Unset => Self::Seen(id.to_owned()),
            Self::Seen(seen) if seen == id => Self::Seen(seen),
            Self::Seen(_) | Self::Conflict => Self::Conflict,
        }
    }

    fn resumable(self) -> Option<String> {
        match self {
            Self::Seen(id) => Some(id),
            Self::Unset | Self::Conflict => None,
        }
    }
}

fn present(text: Option<&str>) -> Option<&str> {
    text.map(str::trim).filter(|text| !text.is_empty())
}

fn parse_output(out: &ProcessOutput) -> Outcome {
    let mut outcome = Outcome {
        status: OutcomeStatus::AgentError,
        diff: String::new(),
        detail: None,
        session_id: None,
        usage: None,
        cost_usd: None,
        transcript_path: PathBuf::new(),
        duration: out.duration,
    };

    if out.output_limited {
        outcome.status = OutcomeStatus::AgentError;
        outcome.detail = Some("agent exceeded the stdout/stderr output limit".to_owned());
        return outcome;
    }

    if out.timed_out {
        outcome.status = OutcomeStatus::Timeout;
        outcome.detail = Some("attempt exceeded its wall-clock timeout".to_owned());
        return outcome;
    }

    let (conversation, result) = read_stream(&out.stdout);
    outcome.session_id = conversation.resumable();
    outcome.usage = result.as_ref().and_then(reported_usage);
    (outcome.status, outcome.detail) = classify(out, result.as_ref());
    outcome
}

fn read_stream(stdout: &str) -> (Conversation, Option<ResultPayload>) {
    let mut conversation = Conversation::Unset;
    let mut terminal = None;
    let events = stdout
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .filter_map(|line| serde_json::from_str::<StreamEvent>(line).ok());
    for event in events {
        let result = match event.event.as_deref() {
            Some("init") => None,
            Some("result") => event.result,
            _ => continue,
        };
        conversation = conversation.observe(event.conversation_id.as_deref());
        if let Some(result) = result {
            conversation = conversation.observe(result.conversation_id.as_deref());
            terminal = Some(result);
        }
    }
    (conversation, terminal)
}

fn reported_usage(result: &ResultPayload) -> Option<Usage> {
    let raw = result.usage.as_ref();
    if raw.is_none() && result.num_turns.is_none() {
        return None;
    }
    Some(Usage {
        input_tokens: raw.and_then(|usage| usage.input_tokens),
        output_tokens: raw.and_then(|usage| usage.output_tokens),
        cache_creation_input_tokens: None,
        cache_read_input_tokens: raw.and_then(|usage| usage.cache_read_tokens),
        num_turns: result.num_turns,
        reasoning_output_tokens: raw.and_then(|usage| usage.thinking_tokens),
    })
}

fn classify(
    out: &ProcessOutput,
    result: Option<&ResultPayload>,
) -> (OutcomeStatus, Option<String>) {
    let stderr = out.stderr.trim();
    let error = result.and_then(|result| present(result.error.as_deref()));
    if out.code != Some(0) {
        return failed(error, stderr, format!("{CLI} exited with {:?}", out.code));
    }

    let Some(result) = result else {
        let missing = format!("missing terminal result event in `{CLI}` output");
        let detail = if stderr.is_empty() {
            missing
        } else {
            format!("{missing}: {}", util::tail(stderr, 2000))
        };
        return (failure_status(None, stderr), Some(detail));
    };

    let denied = result.denied_actions.as_deref().unwrap_or_default();
    if !denied.is_empty() {
        let names: Vec<String> = denied.iter().map(denied_name).collect();
        let detail = format!("{CLI} denied the agent's actions: {}", names.join(", "));
        return (OutcomeStatus::AgentError, Some(detail));
    }

    if result.status.as_deref() != Some("SUCCESS") {
        let status = present(result.status.as_deref()).unwrap_or("none");
        let fallback = format!("{CLI} reported result status `{status}`, not `SUCCESS`");
        return failed(error, stderr, fallback);
    }

    let response = present(result.response.as_deref()).map(str::to_owned);
    (OutcomeStatus::Completed, response)
}

fn failed(error: Option<&str>, stderr: &str, fallback: String) -> (OutcomeStatus, Option<String>) {
    let detail = match error {
        Some(error) => error.to_owned(),
        None if stderr.is_empty() => fallback,
        None => util::tail(stderr, 2000),
    };
    (failure_status(error, stderr), Some(detail))
}

fn failure_status(error: Option<&str>, stderr: &str) -> OutcomeStatus {
    if error.is_some_and(is_rate_limited) || is_rate_limited(stderr) {
        OutcomeStatus::RateLimited
    } else {
        OutcomeStatus::AgentError
    }
}

fn is_rate_limited(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    looks_rate_limited(text)
        || lower.contains("resource exhausted")
        || lower.contains("resource_exhausted")
}

fn denied_name(denied: &DeniedAction) -> String {
    let action = present(denied.action.as_deref());
    let display_name = present(denied.display_name.as_deref());
    match (action, display_name) {
        (Some(action), Some(display_name)) => format!("{action} ({display_name})"),
        (Some(name), None) | (None, Some(name)) => name.to_owned(),
        (None, None) => "an unnamed action".to_owned(),
    }
}
