//! Adapter for the Antigravity CLI (`agy`), which runs Google's Gemini 4 and hosted Claude 5.5
//! models as upstroke agents.
#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::fmt;
use std::marker::PhantomData;
use std::path::PathBuf;
use std::time::Duration;

use serde::de::value::MapAccessDeserializer;
use serde::de::{IgnoredAny, MapAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};

use super::bin::{self, Invocation};
use super::proc::ProcessOutput;
use super::{AgentAdapter, Caps, Discovery, TaskRun, looks_rate_limited, probe_request};
use crate::error::UpstrokeError;
use crate::ir::{Effort, Outcome, OutcomeStatus, PermissionMode, Usage};
use crate::runner::{CommandSpec, Runner};
use crate::util;

/// The agent id that selects this adapter: `AgentAdapter::id` returns it and `agent::by_id`
/// matches it.
pub const ADAPTER_ID: &str = "antigravity";

pub(crate) const CLI: &str = "agy";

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

const OWNED_FLAGS: [&str; 20] = [
    "dangerously-skip-permissions",
    "settings",
    "mode",
    "sandbox",
    "model",
    "effort",
    "output-format",
    "input-format",
    "disable-slash-commands",
    "resume",
    "conversation",
    "continue",
    "print",
    "prompt",
    "prompt-interactive",
    "p",
    "r",
    "c",
    "i",
    "m",
];

const MAX_INLINE_SETTINGS_BYTES: usize = 8_192;

/// Each argument counts as its UTF-8 length plus 2. Windows quoting at most doubles that, which
/// leaves room for the program path in the 32,767 characters Windows allows a command line.
const MAX_ARGUMENT_BYTES: usize = 16_000;

mod probe_ordinal {
    pub const VERSION: u32 = 0;
    pub const HELP: u32 = 1;
}

/// The `AgentAdapter` for the Antigravity CLI (`agy`).
///
/// Probing runs `agy --version` and `agy --help`, and refuses the CLI unless both finish cleanly,
/// a version is printed, and the help advertises every flag and value this adapter passes and
/// every effort level. A built command carries the run's permissions inline as `--settings` JSON,
/// so no settings file is written, and the prompt goes on standard input. Parsing reads the
/// `stream-json` events; discovery starts no process.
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
    let column = option_column(help);
    let flags = REQUIRED_FLAGS
        .into_iter()
        .filter(|flag| !help.lines().any(|line| declares(line, column, flag)))
        .map(str::to_owned);
    let values = REQUIRED_VALUES
        .into_iter()
        .filter(|(flag, value)| !option_advertises(help, flag, value))
        .map(|(flag, value)| format!("{flag} {value}"));
    let efforts = Effort::ALL
        .into_iter()
        .map(|effort| effort.to_string())
        .filter(|level| !option_advertises(help, "--effort", level))
        .map(|level| format!("--effort {level}"));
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

/// Whether `value` is a whole item of the first parenthesised list in the entry that declares
/// `flag`. The prose around that list and any later list can name a value the option rejects.
fn option_advertises(help: &str, flag: &str, value: &str) -> bool {
    let column = option_column(help);
    let mut lines = help
        .lines()
        .skip_while(|line| !declares(line, column, flag));
    let declaration = lines.next();
    let continuation =
        lines.take_while(|line| indent(line) > column && !line.trim_start().starts_with('-'));
    let entry: Vec<&str> = declaration.into_iter().chain(continuation).collect();
    entry
        .join(" ")
        .split_once('(')
        .and_then(|(_, rest)| rest.split_once(')'))
        .is_some_and(|(choices, _)| choices.split([',', '|']).any(|item| item.trim() == value))
}

fn option_column(help: &str) -> usize {
    help.lines()
        .filter(|line| line.trim_start().starts_with('-'))
        .map(indent)
        .min()
        .unwrap_or_default()
}

/// Whether `line` opens an option's entry and `flag` is one of its names: the dash words,
/// separated by commas, that the entry starts with.
fn declares(line: &str, column: usize, flag: &str) -> bool {
    if indent(line) != column {
        return false;
    }
    for word in line.split(',').map(str::trim_start) {
        let name = word
            .split(|character: char| character.is_whitespace() || matches!(character, '=' | ':'))
            .next();
        if name == Some(flag) {
            return true;
        }
        // Another name follows only where a comma ends this one.
        if !word.starts_with('-') || name != Some(word) {
            return false;
        }
    }
    false
}

fn indent(line: &str) -> usize {
    line.len() - line.trim_start().len()
}

fn advertises_subcommand(help: &str, name: &str) -> bool {
    help.lines()
        .skip_while(|line| line.trim() != "Available subcommands:")
        .skip(1)
        .take_while(|line| line.starts_with(char::is_whitespace))
        .any(|line| line.split_whitespace().next() == Some(name))
}

/// Builds the arguments `agy` runs with for `run`; neither the program name nor the prompt is
/// among them.
///
/// In order: `--output-format stream-json`, `--input-format text`, `--disable-slash-commands`,
/// `--model` with the profile's model, `--effort` when the profile asks for one and the model's
/// name does not fix it, `--settings` with the session settings as inline JSON, `--resume` for a
/// resumed session, and last the profile's `extra_args` as given. The settings set
/// `toolPermission` to `request-review`; they deny a read-only run every file write and command,
/// and allow an edit run exactly its gate commands while denying `curl` and `wget`.
///
/// # Errors
///
/// Returns `UpstrokeError::Refused` when:
/// - `validate_effort` refuses the profile's model and effort;
/// - an `extra_args` entry names a flag this adapter reserves, such as `--model`, `--settings`,
///   `--resume` or `-p`, with one dash or two and with or without `=value`;
/// - an edit run has a gate command that is blank or contains `*`, `)`, a carriage return or a
///   line feed;
/// - the session settings are longer than 8,192 bytes;
/// - the arguments come to more than 16,000 bytes, each counted as its UTF-8 length plus 2; the
///   program path is not counted, and the bound is checked on every system so that Windows quoting
///   leaves room for it.
///
/// Returns `UpstrokeError::Agent` if the session settings cannot be serialized.
pub fn build_args(run: &TaskRun) -> Result<Vec<String>, UpstrokeError> {
    let profile = &run.profile;
    validate_effort(&profile.model, profile.effort)?;
    if let Some(flag) = profile.extra_args.iter().find_map(|arg| owned_flag(arg)) {
        return Err(UpstrokeError::Refused {
            message: format!(
                "profile `{}` passes `{flag}` in `extra_args`, but the antigravity adapter alone \
                 decides a run's permissions, mode, sandbox, model, effort, formats, session and \
                 prompt. Remove that argument.",
                profile.name
            ),
        });
    }
    let mut args = vec![
        "--output-format".to_owned(),
        "stream-json".to_owned(),
        "--input-format".to_owned(),
        "text".to_owned(),
        "--disable-slash-commands".to_owned(),
        "--model".to_owned(),
        profile.model.clone(),
    ];
    if let Some(effort) = resolve_effort(&profile.model, profile.effort)? {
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
    let total: usize = args.iter().map(|arg| arg.len().saturating_add(2)).sum();
    if total > MAX_ARGUMENT_BYTES {
        return Err(UpstrokeError::Refused {
            message: format!(
                "the `{CLI}` arguments come to {total} bytes, each counted as its length plus 2, \
                 and at most {MAX_ARGUMENT_BYTES} are passed. The bound applies on every system, \
                 so that Windows quoting leaves room for the program path. Shorten the gate \
                 commands or `extra_args`, or select a different agent."
            ),
        });
    }
    Ok(args)
}

fn owned_flag(arg: &str) -> Option<&str> {
    let flag = arg.split('=').next()?;
    let name = flag.strip_prefix("--").or_else(|| flag.strip_prefix('-'))?;
    OWNED_FLAGS.contains(&name).then_some(flag)
}

/// Checks that `model` can run at `effort` on the Antigravity CLI: the check `build_args` makes
/// first, available without a `TaskRun`.
///
/// Only the five catalogued bases `gemini-4-neon`, `gemini-4-hydrogen`, `gemini-4-carbon`,
/// `claude-opus-5-5`, and `claude-sonnet-5-5` are checked. Their names may fix an effort with a
/// suffix such as `-high`; every other model accepts any effort, and `None` asks for none.
///
/// # Errors
///
/// Returns `UpstrokeError::Refused` when:
/// - the effort the name fixes or, without a suffix, the requested `effort` is one the base does
///   not support: `gemini-4-neon` and `gemini-4-hydrogen` support `low`, `medium`, `high`, and
///   `xhigh`, while `gemini-4-carbon`, `claude-opus-5-5`, and `claude-sonnet-5-5` support `low`,
///   `medium`, and `high`;
/// - the name fixes one effort and `effort` requests a different one.
pub(crate) fn validate_effort(model: &str, effort: Option<Effort>) -> Result<(), UpstrokeError> {
    resolve_effort(model, effort).map(|_| ())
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
                 {}. Set a supported effort in `[routing.effort]` or `[[pins]]` for `{base}`; if \
                 both set an effort, `[routing.effort]` wins.",
                join_levels(supported)
            ),
        });
    }
    match (pinned, effort) {
        (Some(pinned), Some(asked)) if pinned != asked => Err(UpstrokeError::Refused {
            message: format!(
                "antigravity model `{model}` fixes effort `{pinned}`, which conflicts with the \
                 requested effort `{asked}`. Pin the unsuffixed base model `{base}` instead and \
                 choose the effort separately; supported levels: {}.",
                join_levels(supported)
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
        "gemini-4-carbon" | "claude-opus-5-5" | "claude-sonnet-5-5" => {
            Some(&[Effort::Low, Effort::Medium, Effort::High])
        }
        _ => None,
    }
}

fn join_levels(levels: &[Effort]) -> String {
    levels
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(", ")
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
    let rules = run.gate_cmds.iter().map(|gate| gate_rule(gate));
    let permissions = match run.profile.permissions {
        PermissionMode::ReadOnly => Permissions {
            allow: None,
            deny: ["write_file(*)", "command(*)"],
        },
        PermissionMode::Edit => Permissions {
            allow: Some(rules.collect::<Result<_, _>>()?),
            deny: ["command(curl)", "command(wget)"],
        },
    };
    let settings = SessionSettings {
        tool_permission: "request-review",
        permissions,
    };
    let text = serde_json::to_string(&settings).map_err(|error| UpstrokeError::Agent {
        message: format!("the `{CLI}` session settings could not be serialized: {error}"),
    })?;
    if text.len() > MAX_INLINE_SETTINGS_BYTES {
        return Err(UpstrokeError::Refused {
            message: format!(
                "the `{CLI}` session settings are {} bytes long, and at most \
                 {MAX_INLINE_SETTINGS_BYTES} are passed on a command line. Shorten the gate \
                 commands, or select a different agent.",
                text.len()
            ),
        });
    }
    Ok(text)
}

fn gate_rule(gate: &str) -> Result<String, UpstrokeError> {
    if gate.trim().is_empty() || gate.contains(['*', ')', '\r', '\n']) {
        return Err(UpstrokeError::Refused {
            message: format!(
                "the gate command {gate:?} cannot be allowed to an antigravity agent: a blank \
                 one, or one that holds `*`, `)` or a line break, changes what its rule \
                 `command(<gate>)` allows. Change it, for example by moving it into a script, or \
                 select a different agent."
            ),
        });
    }
    Ok(format!("command({gate})"))
}

/// A value read only from a JSON object: serde alone would also read a derived struct from a JSON
/// array, by position.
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

/// The keys an event line declares, none of which it may repeat. Each type parameter is what its
/// key's value is read as; `IgnoredAny` skips any JSON value, even a number no type can hold.
#[derive(Deserialize)]
struct Envelope<E = IgnoredAny, C = IgnoredAny, R = IgnoredAny> {
    event: Option<E>,
    conversation_id: Option<C>,
    result: Option<R>,
}

type ResultEnvelope<T> = Envelope<IgnoredAny, IgnoredAny, Object<T>>;

#[derive(Deserialize)]
struct DenialsPayload {
    denied_actions: Option<Vec<Object<DeniedAction>>>,
}

#[derive(Deserialize)]
struct DeniedAction {
    action: Option<String>,
    display_name: Option<String>,
}

#[derive(Deserialize)]
struct ErrorPayload {
    error: Option<String>,
}

#[derive(Deserialize)]
struct UsagePayload {
    usage: Option<Object<RawUsage>>,
}

#[derive(Deserialize)]
struct RawUsage {
    input_tokens: Option<u64>,
    output_tokens: Option<u64>,
    cache_read_tokens: Option<u64>,
    thinking_tokens: Option<u64>,
}

#[derive(Default, Deserialize)]
struct SummaryPayload {
    conversation_id: Option<String>,
    status: Option<String>,
    response: Option<String>,
    num_turns: Option<u32>,
}

#[derive(Default)]
enum Conversation {
    #[default]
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
    let stream = read_stream(&out.stdout);
    let (status, detail) = classify(out, &stream);
    let mut outcome = Outcome {
        status,
        diff: String::new(),
        detail,
        session_id: None,
        usage: None,
        cost_usd: None,
        transcript_path: PathBuf::new(),
        duration: out.duration,
    };
    if out.timed_out || out.output_limited {
        return outcome;
    }

    if stream.last_line_is_result && stream.result_count == 1 {
        outcome.usage = reported_usage(&stream);
    }
    outcome.session_id = stream.conversation.resumable();
    outcome
}

#[derive(Default)]
struct Stream {
    conversation: Conversation,
    readable: bool,
    denied: Vec<String>,
    unreadable_denial: bool,
    result_count: usize,
    last_line_is_result: bool,
    last_error: Option<String>,
    last_usage: Option<RawUsage>,
    last_summary: SummaryPayload,
}

fn read_stream(stdout: &str) -> Stream {
    let mut stream = Stream {
        readable: true,
        ..Stream::default()
    };
    let mut last_result = None;
    let lines = stdout.lines().map(str::trim);
    for line in lines.filter(|line| !line.is_empty()) {
        last_result = None;
        if !line.starts_with('{') {
            continue;
        }
        if read_object::<Envelope>(line).is_none() {
            stream.readable = false;
            continue;
        }
        let name = read_event_name(line);
        if !matches!(name.as_deref(), Some("init" | "result")) {
            continue;
        }
        let id = read_event_conversation(line);
        stream.conversation = stream.conversation.observe(id.as_deref());
        if name.as_deref() == Some("init") {
            continue;
        }
        if read_payload::<IgnoredAny>(line).is_none() {
            stream.readable = false;
            continue;
        }
        stream.result_count += 1;
        match read_payload::<DenialsPayload>(line) {
            Some(payload) => {
                let items = payload.denied_actions.unwrap_or_default();
                let names = items.iter().map(|Object(item)| denied_name(item));
                stream.denied.extend(names);
            }
            None => stream.unreadable_denial = true,
        }
        last_result = Some(line);
    }

    let Some(line) = last_result else {
        return stream;
    };
    stream.last_line_is_result = true;
    match read_payload::<ErrorPayload>(line) {
        Some(payload) => stream.last_error = payload.error,
        None => stream.readable = false,
    }
    match read_payload::<UsagePayload>(line) {
        Some(payload) => stream.last_usage = payload.usage.map(|Object(usage)| usage),
        None => stream.readable = false,
    }
    match read_payload::<SummaryPayload>(line) {
        Some(summary) => {
            let id = summary.conversation_id.as_deref();
            stream.conversation = stream.conversation.observe(id);
            stream.last_summary = summary;
        }
        None => stream.readable = false,
    }
    stream
}

fn read_object<'de, T: Deserialize<'de>>(line: &'de str) -> Option<T> {
    let Object(value) = serde_json::from_str::<Object<T>>(line).ok()?;
    Some(value)
}

fn read_event_name(line: &str) -> Option<String> {
    read_object::<Envelope<String>>(line)?.event
}

fn read_event_conversation(line: &str) -> Option<String> {
    read_object::<Envelope<IgnoredAny, String>>(line)?.conversation_id
}

fn read_payload<'de, T: Deserialize<'de>>(line: &'de str) -> Option<T> {
    let Object(payload) = read_object::<ResultEnvelope<T>>(line)?.result?;
    Some(payload)
}

fn reported_usage(stream: &Stream) -> Option<Usage> {
    let raw = stream.last_usage.as_ref();
    let num_turns = stream.last_summary.num_turns;
    if raw.is_none() && num_turns.is_none() {
        return None;
    }
    Some(Usage {
        input_tokens: raw.and_then(|usage| usage.input_tokens),
        output_tokens: raw.and_then(|usage| usage.output_tokens),
        cache_creation_input_tokens: None,
        cache_read_input_tokens: raw.and_then(|usage| usage.cache_read_tokens),
        num_turns,
        reasoning_output_tokens: raw.and_then(|usage| usage.thinking_tokens),
    })
}

fn classify(out: &ProcessOutput, stream: &Stream) -> (OutcomeStatus, Option<String>) {
    if !stream.denied.is_empty() {
        let denied = stream.denied.join(", ");
        let detail = format!("{CLI} denied the agent's actions: {denied}");
        return (OutcomeStatus::AgentError, Some(detail));
    }
    if stream.unreadable_denial {
        let detail =
            format!("{CLI} denied the agent's actions, but the denial list could not be read");
        return (OutcomeStatus::AgentError, Some(detail));
    }
    if out.timed_out {
        let detail = "attempt exceeded its wall-clock timeout".to_owned();
        return (OutcomeStatus::Timeout, Some(detail));
    }
    if out.output_limited {
        let detail = "agent exceeded the stdout/stderr output limit".to_owned();
        return (OutcomeStatus::AgentError, Some(detail));
    }

    let error = stream.last_error.as_deref();
    let failure = if out.code != Some(0) {
        Some(format!("{CLI} exited with {:?}", out.code))
    } else if !stream.readable {
        Some(format!("{CLI} printed an event that could not be read"))
    } else if !stream.last_line_is_result {
        Some(format!("missing terminal result event in `{CLI}` output"))
    } else if stream.result_count > 1 {
        Some(format!("{CLI} printed more than one result event"))
    } else {
        failed_result(stream.last_summary.status.as_deref(), error)
    };
    if let Some(failure) = failure {
        return failed(error, out.stderr.trim(), failure);
    }

    let response = present(stream.last_summary.response.as_deref());
    (OutcomeStatus::Completed, response.map(str::to_owned))
}

fn failed_result(status: Option<&str>, error: Option<&str>) -> Option<String> {
    let named = present(status).unwrap_or("none");
    let reported = format!("{CLI} reported result status `{named}`");
    if status != Some("SUCCESS") {
        return Some(reported);
    }
    present(error).map(|_| format!("{reported} with an error"))
}

fn failed(error: Option<&str>, stderr: &str, failure: String) -> (OutcomeStatus, Option<String>) {
    let error = present(error);
    let limited = error.is_some_and(is_rate_limited) || is_rate_limited(stderr);
    let status = if limited {
        OutcomeStatus::RateLimited
    } else {
        OutcomeStatus::AgentError
    };
    let text = match error {
        Some(error) => error.to_owned(),
        None => util::tail(stderr, 2000),
    };
    let detail = if text.is_empty() {
        failure
    } else {
        format!("{failure}: {text}")
    };
    (status, Some(detail))
}

fn is_rate_limited(text: &str) -> bool {
    looks_rate_limited(text)
        || text
            .split(|character: char| !character.is_ascii_alphanumeric() && character != '_')
            .any(|token| token.eq_ignore_ascii_case("resource_exhausted"))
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

#[cfg(test)]
mod tests;
