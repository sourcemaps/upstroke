//! Adapter for the Antigravity CLI (`agy`), which runs Google's Gemini models as upstroke agents.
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
/// Only the Gemini bases `gemini-4-neon`, `gemini-4-hydrogen` and `gemini-4-carbon` are checked.
/// Their names may fix an effort with a suffix such as `-high`; every other model accepts any
/// effort, and `None` asks for none.
///
/// # Errors
///
/// Returns `UpstrokeError::Refused` when:
/// - the effort the name fixes or, without a suffix, the requested `effort` is one the base does
///   not support: `gemini-4-carbon` supports `low`, `medium` and `high`, and the other two also
///   `xhigh`;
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
        "gemini-4-carbon" => Some(&[Effort::Low, Effort::Medium, Effort::High]),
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
mod tests {
    use std::sync::mpsc::{Sender, channel};

    use serde_json::{Value, json};

    use super::*;
    use crate::agent::AuthState;
    use crate::ir::WorkerProfile;
    use crate::runner::contract::tests::InlineRunner;
    use crate::runner::{RunnerError, RunnerRequest};

    const HELP: &str = concat!(
        "Usage of agy:\n",
        "  --disable-slash-commands        Disable slash command and skill expansion ",
        "in print mode\n",
        "  --effort                        Reasoning effort for the current CLI session ",
        "(none|low|medium|high|xhigh|max)\n",
        "  --input-format                  Input format for print mode (text, stream-json). ",
        "stream-json reads one NDJSON message per line from stdin and runs a turn for each; ",
        "it requires --output-format stream-json (default text)\n",
        "  --model                         Model for the current CLI session\n",
        "  --output-format                 Output format for print mode ",
        "(text, json, stream-json) (default text)\n",
        "  --resume                        Alias for --conversation\n",
        "  --settings                      Settings for this session only, never saved: ",
        "a JSON object of settings.json keys, inline or as a file path\n",
        "\nAvailable subcommands:\n",
        "  acp             Start the Agent Client Protocol (ACP) stdio server\n",
        "  models          List available models\n",
    );

    struct ScriptedAgy {
        version: Option<ProcessOutput>,
        help: ProcessOutput,
        asked: Sender<RunnerRequest>,
    }

    impl InlineRunner for ScriptedAgy {
        fn run_inline(&self, request: &RunnerRequest) -> Result<ProcessOutput, RunnerError> {
            self.asked
                .send(request.clone())
                .expect("the test still holds the receiver");
            assert_eq!(request.command.program, "agy");
            let answer = match request.command.args.join(" ").as_str() {
                "--version" => self.version.clone(),
                "--help" => Some(self.help.clone()),
                other => panic!("`agy {other}` is not scripted"),
            };
            answer.ok_or_else(|| {
                let cause = UpstrokeError::Agent {
                    message: "nothing of that name is in this boundary".to_owned(),
                };
                RunnerError::never_started(&request.invocation, cause)
            })
        }
    }

    fn answered(stdout: &str, stderr: &str) -> ProcessOutput {
        ProcessOutput {
            code: Some(0),
            stdout: stdout.to_owned(),
            stderr: stderr.to_owned(),
            duration: Duration::from_millis(7),
            timed_out: false,
            output_limited: false,
        }
    }

    fn known_version() -> Option<ProcessOutput> {
        Some(answered("1.5.30\n", ""))
    }

    fn certified() -> Caps {
        Caps {
            version: "1.5.30".to_owned(),
            json_output: true,
            session_resume: true,
            cost_reporting: false,
            read_only_mode: true,
            acp: true,
            model_list: true,
        }
    }

    fn probe(
        version: Option<ProcessOutput>,
        help: ProcessOutput,
    ) -> (Result<Caps, UpstrokeError>, Vec<RunnerRequest>) {
        let (asked, requests) = channel();
        let agy = ScriptedAgy {
            version,
            help,
            asked,
        };
        let caps = AntigravityAdapter.probe(&agy);
        (caps, requests.try_iter().collect())
    }

    fn refusal(version: Option<ProcessOutput>, help: ProcessOutput, asked: usize) -> String {
        let (caps, requests) = probe(version, help);
        assert_eq!(requests.len(), asked, "a refused probe asks nothing more");
        caps.expect_err("this probe must be refused").to_string()
    }

    fn assert_missing(help: &str, missing: &str) {
        let message = refusal(known_version(), answered("", help), 2);
        assert!(message.contains("agy 1.5.30 does not"), "{message}");
        let expected = format!("this adapter requires: {missing}. Refusing");
        assert!(message.contains(&expected), "{message}");
    }

    fn assert_certified(help: &str) {
        let (caps, _) = probe(known_version(), answered("", help));
        assert_eq!(caps.expect("this help certifies"), certified(), "{help}");
    }

    #[test]
    fn the_version_and_help_probes_carry_distinct_identities_in_order() {
        assert_ne!(probe_ordinal::VERSION, probe_ordinal::HELP);
        let (caps, requests) = probe(known_version(), answered("", HELP));
        caps.expect("the scripted CLI certifies");
        let ids: Vec<String> = requests
            .iter()
            .map(|request| request.invocation.render())
            .collect();
        assert_eq!(ids, ["p.agent-antigravity.o0", "p.agent-antigravity.o1"]);
        let flags: Vec<String> = requests
            .iter()
            .map(|request| request.command.args.join(" "))
            .collect();
        assert_eq!(flags, ["--version", "--help"]);
    }

    #[test]
    fn help_printed_only_on_stderr_certifies_the_cli() {
        for help in [
            answered("", HELP),
            answered(" \n", HELP),
            answered(HELP, "a warning"),
        ] {
            let (caps, _) = probe(known_version(), help);
            assert_eq!(caps.expect("this help certifies"), certified());
        }

        let renamed = HELP
            .replace("  acp ", "  agent ")
            .replace("  models ", "  plugin ");
        let (caps, _) = probe(known_version(), answered("", &renamed));
        let caps = caps.expect("neither subcommand is required");
        assert!(!caps.acp && !caps.model_list, "{caps:?}");
    }

    #[test]
    fn a_boundary_without_the_cli_is_refused_by_name() {
        let message = refusal(None, answered("", HELP), 1);
        for said in [
            "`agy` could not be executed by the runner this run uses",
            "nothing of that name is in this boundary",
            "installed inside the boundary that executes it",
            INSTALL_HINT,
        ] {
            assert!(message.contains(said), "{message}");
        }
    }

    fn unfinished(stdout: &str, stderr: &str) -> [(ProcessOutput, &'static str); 4] {
        let out = || answered(stdout, stderr);
        let (mut limited, mut late, mut failed, mut killed) = (out(), out(), out(), out());
        limited.output_limited = true;
        late.timed_out = true;
        failed.code = Some(2);
        killed.code = None;
        [
            (limited, "exceeded the output limit"),
            (late, "timed out"),
            (failed, "exited with Some(2)"),
            (killed, "exited with None"),
        ]
    }

    #[test]
    fn a_probe_command_that_does_not_finish_cleanly_is_refused() {
        for (version, why) in unfinished("1.5.30\n", "") {
            let message = refusal(Some(version), answered("", HELP), 1);
            let expected = format!("`agy` --version {why}");
            assert!(message.contains(&expected), "{message}");
        }
        for (help, why) in unfinished("", HELP) {
            let message = refusal(known_version(), help, 2);
            let expected = format!("`agy` --help {why}");
            assert!(message.contains(&expected), "{message}");
        }
    }

    #[test]
    fn a_probe_command_that_prints_nothing_is_refused() {
        for silent in [answered("", "1.5.30"), answered(" \n", "")] {
            let message = refusal(Some(silent), answered("", HELP), 1);
            assert!(message.contains("printed no version"), "{message}");
        }
        for silent in [answered("", ""), answered(" \n", "\n")] {
            let message = refusal(known_version(), silent, 2);
            assert!(message.contains("--help printed nothing"), "{message}");
        }
    }

    #[test]
    fn help_without_a_required_flag_is_refused_by_name() {
        for (flag, also) in [
            ("--output-format", ", --output-format stream-json"),
            ("--input-format", ", --input-format text"),
            ("--disable-slash-commands", ""),
            ("--model", ""),
            (
                "--effort",
                ", --effort low, --effort medium, --effort high, --effort xhigh, --effort max",
            ),
            ("--settings", ""),
            ("--resume", ""),
        ] {
            let help = HELP.replace(flag, "--other");
            assert_missing(&help, &format!("{flag}{also}"));
        }
        for level in ["low", "medium", "high", "xhigh", "max"] {
            let narrowed = HELP.replace(&format!("|{level}"), "");
            assert_missing(&narrowed, &format!("--effort {level}"));
        }
    }

    #[test]
    fn an_option_must_advertise_its_value_in_its_own_block() {
        let narrowed = HELP.replace("(text, json, stream-json)", "(text, json)");
        assert!(narrowed.contains("requires --output-format stream-json"));
        assert_missing(&narrowed, "--output-format stream-json");
        let wrapped = narrowed.replace("requires --output", "requires\n        --output");
        assert_missing(&wrapped, "--output-format stream-json");
        let reference = "json), like\n        --input-format stream-json";
        let borrowed = HELP.replace("json, stream-json)", reference);
        assert_missing(&borrowed, "--output-format stream-json");

        let no_text = HELP
            .replace("(text, stream-json)", "(stream-json)")
            .replace("stream-json (default text)", "stream-json");
        assert_missing(&no_text, "--input-format text");

        let own_block = HELP.replace("Output format", "\n        Output format");
        validate_help("1.5.30", &own_block).expect("a wrapped description is the option's own");
    }

    #[test]
    fn a_longer_name_does_not_advertise_the_value_inside_it() {
        for longer in ["stream-json_v2", "my_stream-json"] {
            let renamed = format!("(text, json, {longer})");
            let help = HELP.replace("(text, json, stream-json)", &renamed);
            assert_missing(&help, "--output-format stream-json");
        }
        assert_missing(&HELP.replace("|max)", "|max_2)"), "--effort max");
    }

    #[test]
    fn only_an_item_of_the_first_parenthesised_list_advertises_a_value() {
        let listed = "(text, json, stream-json) (default text)";
        for described in [
            "(text, json); stream-json was removed",
            "(text, json) (default stream-json)",
            "stream-json was removed (text, json)",
            "(text, json, once stream-json)",
            "(text, json, stream-json",
            "(text, json,\n  stream-json)",
            "(text, json,\n        --input-format, stream-json)",
        ] {
            let help = HELP.replace(listed, described);
            assert_missing(&help, "--output-format stream-json");
        }

        let only_the_default = HELP.replace("(text, stream-json)", "(stream-json)");
        assert!(only_the_default.contains("stream-json (default text)"));
        assert_missing(&only_the_default, "--input-format text");
    }

    #[test]
    fn a_list_wrapped_across_lines_advertises_its_values() {
        for wrapped in [
            "\n        (text, json, stream-json)",
            "(text, json,\n        stream-json)",
            "(text,\n   json,\n        stream-json\n    )",
        ] {
            assert_certified(&HELP.replace("(text, json, stream-json)", wrapped));
        }
        assert_certified(&HELP.replace("medium|high", "medium|\n        high"));
    }

    #[test]
    fn an_option_is_declared_by_each_comma_separated_name_that_opens_its_entry() {
        let named = |names: &str| HELP.replace("  --model ", &format!("  {names} "));
        for names in [
            "-m, --model",
            "-m,--model",
            "--model, -m",
            "-m, --llm, --model=NAME",
            "-m, --model: NAME",
        ] {
            assert_certified(&named(names));
        }
        for names in [
            "--other --model",
            "--other, name, --model",
            "--other NAME, --model",
            "--other=NAME, --model",
        ] {
            assert_missing(&named(names), "--model");
        }
        assert_certified(&HELP.replace("  --output-format ", "  -o, --output-format "));
    }

    #[test]
    fn a_mention_in_another_options_description_declares_nothing() {
        let renamed = HELP
            .replace("--resume ", "--reopen ")
            .replace("Model for", "With --resume, the model for");
        let wrapped = HELP
            .replace("  --output-format ", "  --format ")
            .replace("requires --output", "requires\n        --output");
        let levels = "Like --effort (low|medium|high|xhigh|max), disable";
        let narrowed = HELP.replace("|xhigh", "").replace("Disable", levels);
        for (help, missing) in [
            (renamed, "--resume"),
            (wrapped, "--output-format, --output-format stream-json"),
            (narrowed, "--effort xhigh"),
        ] {
            let mentioned = |flag: &&str| crate::agent::advertises_flag(&help, flag);
            assert!(REQUIRED_FLAGS.iter().all(mentioned), "{help}");
            assert_eq!(crate::agent::missing_effort_levels(&help), [], "{help}");
            assert_missing(&help, missing);
        }
    }

    fn task_run(permissions: PermissionMode) -> TaskRun {
        TaskRun {
            prompt: "Do the thing.".to_owned(),
            profile: WorkerProfile {
                name: "impl-mid".to_owned(),
                agent: ADAPTER_ID.to_owned(),
                model: "gemini-4-carbon".to_owned(),
                pool: "antigravity".to_owned(),
                permissions,
                effort: Some(Effort::Medium),
                max_turns: Some(30),
                extra_args: Vec::new(),
            },
            workspace: PathBuf::from("."),
            gate_cmds: vec!["cargo test".to_owned()],
            resume_session: None,
            settings_path: None,
        }
    }

    fn built(run: &TaskRun) -> Vec<String> {
        build_args(run).expect("this run builds")
    }

    fn flags_and_settings(run: &TaskRun) -> (Vec<String>, Value) {
        let mut args = built(run);
        let settings = args.pop().expect("an argument vector is never empty");
        let settings = serde_json::from_str(&settings).expect("the settings are JSON");
        (args, settings)
    }

    #[test]
    fn an_edit_run_is_granted_exactly_its_gate_commands() {
        let mut run = task_run(PermissionMode::Edit);
        let (flags, settings) = flags_and_settings(&run);
        let expected = "--output-format stream-json --input-format text --disable-slash-commands \
                        --model gemini-4-carbon --effort medium --settings";
        assert_eq!(flags, expected.split(' ').collect::<Vec<_>>());
        let mut expected = json!({
            "toolPermission": "request-review",
            "permissions": {
                "allow": ["command(cargo test)"],
                "deny": ["command(curl)", "command(wget)"],
            },
        });
        assert_eq!(settings, expected);

        run.gate_cmds.clear();
        expected["permissions"]["allow"] = json!([]);
        assert_eq!(flags_and_settings(&run).1, expected);
    }

    #[test]
    fn a_read_only_run_may_neither_write_nor_run_commands() {
        let (_, settings) = flags_and_settings(&task_run(PermissionMode::ReadOnly));
        let expected = json!({
            "toolPermission": "request-review",
            "permissions": { "deny": ["write_file(*)", "command(*)"] },
        });
        assert_eq!(settings, expected, "and nothing is allowed");
    }

    #[test]
    fn no_run_bypasses_permissions_or_takes_its_prompt_from_a_flag() {
        for permissions in [PermissionMode::Edit, PermissionMode::ReadOnly] {
            let args = built(&task_run(permissions));
            for flag in ["--dangerously-skip-permissions", "--mode", "--print", "-p"] {
                let emitted = args.iter().any(|arg| arg.split('=').next() == Some(flag));
                assert!(!emitted, "{permissions:?} emitted {flag}: {args:?}");
            }
        }
    }

    #[test]
    fn the_prompt_travels_on_stdin_and_not_in_the_built_command() {
        let run = task_run(PermissionMode::Edit);
        assert_eq!(AntigravityAdapter.stdin_payload(&run), "Do the thing.");
        let spec = AntigravityAdapter.build(&run).expect("this run builds");
        assert!(spec.stdin.is_empty(), "the runner adds the payload");
        assert_eq!(spec.program, "agy");
        assert_eq!(spec.args, built(&run));
        assert!(!spec.args.contains(&run.prompt), "{spec:?}");
    }

    #[test]
    fn a_resumed_session_and_extra_arguments_follow_the_settings() {
        let mut run = task_run(PermissionMode::Edit);
        let mut expected = built(&run);
        assert!(!expected.contains(&"--resume".to_owned()), "{expected:?}");

        run.resume_session = Some("conversation-7".to_owned());
        expected.extend(["--resume", "conversation-7"].map(str::to_owned));
        assert_eq!(built(&run), expected);

        run.profile.extra_args = ["--add-dir", "a shared dir", "", "--modeled", "model"]
            .map(str::to_owned)
            .to_vec();
        expected.extend_from_slice(&run.profile.extra_args);
        assert_eq!(built(&run), expected);
    }

    fn refused(run: &TaskRun) -> String {
        match AntigravityAdapter.build(run) {
            Err(UpstrokeError::Refused { message }) => message,
            other => panic!("this run was not refused: {other:?}"),
        }
    }

    #[test]
    fn an_extra_argument_may_not_name_a_flag_this_adapter_owns() {
        let owned = "dangerously-skip-permissions settings mode sandbox model effort \
                     output-format input-format disable-slash-commands resume conversation \
                     continue print prompt prompt-interactive p r c i m";
        let mut run = task_run(PermissionMode::ReadOnly);
        for name in owned.split(' ') {
            for flag in [format!("--{name}"), format!("-{name}")] {
                for arg in [flag.clone(), format!("{flag}=a-value")] {
                    run.profile.extra_args = vec!["--add-dir".to_owned(), arg];
                    let message = refused(&run);
                    assert!(message.contains(&format!("`{flag}`")), "{message}");
                    assert!(!message.contains("a-value"), "{message}");
                }
            }
        }
    }

    #[test]
    fn a_gate_command_that_would_change_its_rule_is_refused_for_an_edit_run() {
        let reviewer = task_run(PermissionMode::ReadOnly);
        for gate in ["*", "cargo *", "echo )", "", " \t", "a\nb", "a\rb"] {
            let mut run = task_run(PermissionMode::Edit);
            run.gate_cmds.push(gate.to_owned());
            let message = refused(&run);
            assert!(message.contains(&format!("{gate:?}")), "{message}");

            run.profile.permissions = PermissionMode::ReadOnly;
            assert_eq!(built(&run), built(&reviewer), "no rule names {gate:?}");
        }
    }

    #[test]
    fn settings_over_the_inline_bound_are_refused_with_their_length() {
        let mut run = task_run(PermissionMode::Edit);
        run.gate_cmds = vec!["x".repeat(8_078)];
        assert_eq!(built(&run).last().map(String::len), Some(8_192));
        run.gate_cmds[0].push('x');
        let one_over = refused(&run);

        run.gate_cmds = (0..160)
            .map(|index| format!("echo {index} {}", "x".repeat(900)))
            .collect();
        for (message, length) in [(one_over, "8193"), (refused(&run), "147352")] {
            assert!(message.contains(length), "{message}");
            assert!(message.contains("8192"), "{message}");
        }
    }

    fn extra(argument: String) -> TaskRun {
        let mut run = task_run(PermissionMode::Edit);
        run.profile.extra_args = vec![argument];
        run
    }

    fn resumed(session: String) -> TaskRun {
        let mut run = task_run(PermissionMode::Edit);
        run.resume_session = Some(session);
        run
    }

    #[test]
    fn arguments_are_passed_at_their_byte_bound_and_refused_one_byte_over() {
        let emoji = "\u{1F600}".repeat(3_934);
        for (at_the_bound, one_over) in [
            (extra("x".repeat(15_738)), extra("x".repeat(15_739))),
            (extra(format!("{emoji}xx")), extra(format!("{emoji}xxx"))),
            (resumed("x".repeat(15_728)), resumed("x".repeat(15_729))),
        ] {
            let args = built(&at_the_bound);
            let counted: usize = args.iter().map(|arg| arg.len() + 2).sum();
            assert_eq!(counted, 16_000);

            let message = refused(&one_over);
            for said in [
                "16001 bytes",
                "at most 16000",
                "on every system",
                "leaves room for the program path",
                "Shorten the gate commands or `extra_args`",
                "select a different agent",
            ] {
                assert!(message.contains(said), "{message}");
            }
        }
    }

    #[test]
    fn a_run_that_leaves_no_room_for_a_windows_program_path_is_refused() {
        let quoted = |pairs: usize| {
            let mut run = task_run(PermissionMode::Edit);
            run.gate_cmds = vec![format!("echo {}", "\"\"".repeat(pairs))];
            run
        };
        for (run, length, bound) in [
            (extra("x".repeat(32_495)), "32757", "16000"),
            (resumed("x".repeat(32_486)), "32758", "16000"),
            (quoted(4_062), "16367", "8192"),
            (quoted(4_066), "16383", "8192"),
        ] {
            let message = refused(&run);
            assert!(message.contains(length), "{message}");
            assert!(message.contains(bound), "{message}");
        }
    }

    fn model_flags(model: &str, effort: Option<Effort>) -> Result<String, UpstrokeError> {
        let mut run = task_run(PermissionMode::Edit);
        run.profile.model = model.to_owned();
        run.profile.effort = effort;
        let args = AntigravityAdapter.build(&run)?.args;
        Ok(args[5..args.len() - 2].join(" "))
    }

    fn effort_refusal(model: &str, effort: Option<Effort>) -> String {
        let validated = validate_effort(model, effort);
        match (validated, model_flags(model, effort)) {
            (
                Err(UpstrokeError::Refused { message }),
                Err(UpstrokeError::Refused { message: built }),
            ) => {
                assert_eq!(message, built, "a build refuses as validation does");
                message
            }
            other => panic!("{model} with {effort:?} was not refused twice: {other:?}"),
        }
    }

    #[test]
    fn each_effort_a_model_supports_is_forwarded_verbatim() {
        let spelled = ["low", "medium", "high", "xhigh", "max"];
        for (model, supported) in [
            ("gemini-4-neon", 4),
            ("gemini-4-hydrogen", 4),
            ("gemini-4-carbon", 3),
            ("a-model", 5),
        ] {
            validate_effort(model, None).expect("no effort is asked for");
            let flags = model_flags(model, None).expect("no effort is asked for");
            assert_eq!(flags, format!("--model {model}"));
            for (effort, level) in Effort::ALL.into_iter().zip(spelled).take(supported) {
                validate_effort(model, Some(effort)).expect("a supported effort");
                let flags = model_flags(model, Some(effort)).expect("a supported effort");
                assert_eq!(flags, format!("--model {model} --effort {level}"));
            }
        }
        for effort in [None, Some(Effort::High)] {
            validate_effort("gemini-4-neon-high", effort).expect("the pinned effort");
            let flags = model_flags("gemini-4-neon-high", effort).expect("the pinned effort");
            assert_eq!(flags, "--model gemini-4-neon-high");
        }
    }

    #[test]
    fn an_effort_a_model_lacks_is_refused_with_the_levels_it_has() {
        for (base, effort, levels) in [
            ("gemini-4-neon", Effort::Max, "low, medium, high, xhigh"),
            ("gemini-4-hydrogen", Effort::Max, "low, medium, high, xhigh"),
            ("gemini-4-carbon", Effort::XHigh, "low, medium, high"),
            ("gemini-4-carbon", Effort::Max, "low, medium, high"),
        ] {
            let pin = format!("{base}-{effort}");
            for (model, asked) in [(base, Some(effort)), (pin.as_str(), None)] {
                let expected = format!(
                    "antigravity model `{model}` does not support effort `{effort}`; supported \
                     levels: {levels}. Set a supported effort in `[routing.effort]` or `[[pins]]` \
                     for `{base}`; if both set an effort, `[routing.effort]` wins."
                );
                assert_eq!(effort_refusal(model, asked), expected);
            }
        }
    }

    #[test]
    fn a_request_that_contradicts_a_pinned_effort_is_refused() {
        let message = effort_refusal("gemini-4-neon-high", Some(Effort::Low));
        for said in [
            "model `gemini-4-neon-high` fixes effort `high`",
            "requested effort `low`",
            "Pin the unsuffixed base model `gemini-4-neon` instead",
        ] {
            assert!(message.contains(said), "{message}");
        }
    }

    #[test]
    fn discovery_asks_nothing_and_permissions_need_no_file() {
        let (asked, requests) = channel();
        let agy = ScriptedAgy {
            version: None,
            help: answered("", ""),
            asked,
        };
        let discovery = AntigravityAdapter
            .discover(&agy, &certified())
            .expect("discovery answers without the CLI");
        assert_eq!(requests.try_iter().count(), 0, "no process was requested");
        assert_eq!(discovery.auth, AuthState::Unknown);
        assert!(discovery.models.is_empty(), "{:?}", discovery.models);
        assert!(discovery.notes.iter().any(|note| !note.trim().is_empty()));

        let run = task_run(PermissionMode::Edit);
        let written = AntigravityAdapter
            .materialize_permissions(&run.profile, &run.gate_cmds, &run.workspace, "stem")
            .expect("nothing is written, so nothing fails");
        assert_eq!(written, None);
    }

    fn opened(id: &str) -> Value {
        json!({ "event": "init", "conversation_id": id })
    }

    fn ended(result: &Value) -> Value {
        json!({ "event": "result", "result": result })
    }

    fn streamed(events: &[Value]) -> ProcessOutput {
        let lines: Vec<String> = events.iter().map(Value::to_string).collect();
        answered(&lines.join("\n"), "")
    }

    fn succeeded(response: &str) -> ProcessOutput {
        let result = json!({ "status": "SUCCESS", "response": response });
        streamed(&[opened("c-1"), ended(&result)])
    }

    fn parsed(out: &ProcessOutput) -> (Outcome, String) {
        let outcome = AntigravityAdapter.parse(out).expect("any output parses");
        let detail = outcome.detail.clone().unwrap_or_default();
        (outcome, detail)
    }

    #[test]
    fn a_successful_stream_is_read_through_diagnostic_noise() {
        let init = opened("c-1");
        let step = json!({ "event": "step_update", "step_update": { "text": "Reading." } });
        let other = json!({ "event": "progress", "conversation_id": "c-2", "result": "half" });
        let unnamed = json!({ "conversation_id": 7, "result": null });
        let result = ended(&json!({
            "conversation_id": "c-1",
            "status": "SUCCESS",
            "response": "\n  Added the parser.\n",
            "num_turns": 3,
            "usage": {
                "input_tokens": 1200,
                "output_tokens": 340,
                "cache_read_tokens": 900,
                "thinking_tokens": 75,
            },
        }));
        for stdout in [
            format!("{init}\n{step}\n{result}\n"),
            format!("Loading settings...\nwarning: {{not json\n\n{init}\n{step}\n{result}\n"),
            format!("{init}\nretrying\n{step}\n{other}\n{unnamed}\n{result}\n  \n"),
        ] {
            let (outcome, _) = parsed(&answered(&stdout, "a warning"));
            assert_eq!(outcome.status, OutcomeStatus::Completed, "{stdout}");
            assert_eq!(outcome.detail.as_deref(), Some("Added the parser."));
            assert_eq!(outcome.session_id.as_deref(), Some("c-1"));
            assert!(outcome.cost_usd.is_none(), "{:?}", outcome.cost_usd);
            let usage = Usage {
                input_tokens: Some(1200),
                output_tokens: Some(340),
                cache_creation_input_tokens: None,
                cache_read_input_tokens: Some(900),
                num_turns: Some(3),
                reasoning_output_tokens: Some(75),
            };
            assert_eq!(outcome.usage, Some(usage), "{stdout}");
            assert_eq!(outcome.duration, Duration::from_millis(7));
        }
    }

    #[test]
    fn a_stream_without_a_terminal_result_is_an_agent_error_on_exit_zero() {
        let (outcome, detail) = parsed(&streamed(&[opened("c-1")]));
        assert_eq!(outcome.status, OutcomeStatus::AgentError, "{detail}");
        assert_eq!(detail, "missing terminal result event in `agy` output");
    }

    #[test]
    fn an_event_after_the_last_result_leaves_the_turn_unfinished() {
        let result = ended(&json!({ "status": "SUCCESS", "response": VERDICT }));
        let step = json!({ "event": "step_update", "step_update": { "text": "Reading." } });
        for trailing in [
            vec![opened("b"), step.clone()],
            vec![opened("b")],
            vec![step],
            vec![json!({ "event": "progress" })],
            vec![json!({ "event": 7 })],
        ] {
            let events = [vec![opened("a"), result.clone()], trailing].concat();
            let (outcome, detail) = parsed(&streamed(&events));
            assert_eq!(outcome.status, OutcomeStatus::AgentError, "{events:?}");
            assert_eq!(detail, "missing terminal result event in `agy` output");
            assert_eq!(crate::review::parse_verdict(&detail), None, "{detail}");
        }
    }

    #[test]
    fn any_line_after_the_result_leaves_the_turn_unfinished() {
        let result = ended(&json!({
            "status": "SUCCESS",
            "response": VERDICT,
            "usage": { "input_tokens": 1200 },
        }));
        let (sole, _) = parsed(&answered(&result.to_string(), ""));
        assert_eq!(sole.status, OutcomeStatus::Completed);
        assert!(sole.usage.is_some(), "only the trailing line differs below");

        let unnamed = json!({ "conversation_id": 7, "result": null });
        let refused = json!({ "status": "ERROR", "error": "not signed in" });
        let null = json!({ "event": null, "result": refused });
        let listed = json!([{ "event": "step_update" }]);
        for trailing in [
            unnamed.to_string(),
            null.to_string(),
            listed.to_string(),
            "goodbye".to_owned(),
        ] {
            for stdout in [
                format!("{result}\n{trailing}\n"),
                format!("{result}\n{result}\n{trailing}\n"),
            ] {
                let (outcome, detail) = parsed(&answered(&stdout, ""));
                assert_eq!(outcome.status, OutcomeStatus::AgentError, "{stdout}");
                assert_eq!(detail, "missing terminal result event in `agy` output");
                assert!(outcome.usage.is_none(), "{stdout}");
                assert_eq!(crate::review::parse_verdict(&detail), None, "{detail}");
            }
        }
    }

    #[test]
    fn noise_before_the_result_is_harmless() {
        let result = ended(&json!({ "status": "SUCCESS", "response": "Done." }));
        for noise in [
            "{}",
            r#"{"event": 7}"#,
            r#"{"event": 1e400}"#,
            r#"{"event": true}"#,
            r#"{"event": ["result"], "result": null}"#,
            r#"{"event": {"name": "result"}, "result": null}"#,
            r#"{"event": null, "result": {"denied_actions": [{"action": "read"}]}}"#,
            r#"{"event": "progress", "conversation_id": "c-2", "result": 1e400}"#,
            r#"{"event": "init", "conversation_id": 1e400}"#,
            r#"[{"event": "result", "result": null}]"#,
        ] {
            let stdout = format!("{}\n{noise}\n{result}", opened("c-1"));
            let (outcome, detail) = parsed(&answered(&stdout, ""));
            assert_eq!(outcome.status, OutcomeStatus::Completed, "{noise}");
            assert_eq!(detail, "Done.", "{noise}");
            assert_eq!(outcome.session_id.as_deref(), Some("c-1"), "{noise}");
        }
    }

    #[test]
    fn a_stream_with_two_results_fails_with_no_usage() {
        let first = json!({
            "status": "SUCCESS",
            "response": VERDICT,
            "usage": { "input_tokens": 11 },
        });
        let second = json!({
            "status": "SUCCESS",
            "response": "Done.",
            "usage": { "output_tokens": 5 },
        });
        let step = json!({ "event": "step_update", "step_update": { "text": "Reading." } });
        for (reopened, session) in [("b", None), ("a", Some("a"))] {
            let events = [
                opened("a"),
                ended(&first),
                opened(reopened),
                step.clone(),
                ended(&second),
            ];
            let (outcome, detail) = parsed(&streamed(&events));
            assert_eq!(outcome.status, OutcomeStatus::AgentError, "{detail}");
            assert_eq!(detail, "agy printed more than one result event");
            assert!(outcome.usage.is_none(), "{:?}", outcome.usage);
            assert_eq!(outcome.session_id.as_deref(), session, "then {reopened}");
            assert_eq!(crate::review::parse_verdict(&detail), None, "{detail}");
        }
    }

    #[test]
    fn an_event_that_cannot_be_read_fails_the_attempt() {
        let unread = "agy printed an event that could not be read";
        let repeated = "agy printed more than one result event";
        let denied = "agy denied the agent's actions, but the denial list could not be read";
        let exited = "agy exited with Some(1)";
        let success = ended(&json!({ "status": "SUCCESS", "response": "Done." }));
        let no_payload = vec![
            "{\"event\": \"result\"".to_owned(),
            ended(&Value::Null).to_string(),
            json!({ "event": "result" }).to_string(),
            ended(&json!([null, "SUCCESS", "array answer", null, 1, null, []])).to_string(),
        ];
        let malformed_field = vec![
            ended(&json!({ "status": "SUCCESS", "error": 7 })).to_string(),
            ended(&json!({ "status": "SUCCESS", "usage": [1, 2, 3, 4] })).to_string(),
        ];
        let malformed_denials = vec![
            ended(&json!({ "status": "SUCCESS", "denied_actions": "command" })).to_string(),
            ended(&json!({ "status": "SUCCESS", "denied_actions": {} })).to_string(),
        ];
        for (lines, last, first, failed) in [
            (no_payload, unread, unread, exited),
            (malformed_field, unread, repeated, exited),
            (malformed_denials, denied, denied, denied),
        ] {
            for unreadable in lines {
                for (stdout, said) in [
                    (format!("{success}\n{unreadable}"), last),
                    (format!("{unreadable}\n{success}"), first),
                    (unreadable, last),
                ] {
                    let mut out = answered(&stdout, "");
                    for (code, said) in [(Some(0), said), (Some(1), failed)] {
                        out.code = code;
                        let (outcome, detail) = parsed(&out);
                        assert_eq!(outcome.status, OutcomeStatus::AgentError, "{stdout}");
                        assert_eq!(detail, said, "{stdout}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_malformed_field_hides_neither_a_denial_nor_a_quota_error() {
        let unread = "agy printed an event that could not be read";
        let success = json!({ "status": "SUCCESS", "response": "Done." });
        let denied = json!({ "status": "ERROR", "denied_actions": [{ "action": "command" }] });
        let exhausted = json!({ "status": "ERROR", "error": "RESOURCE_EXHAUSTED" });
        for (field, malformed) in [
            ("conversation_id", json!(7)),
            ("status", json!(["SUCCESS"])),
            ("response", json!({ "text": "Done." })),
            ("num_turns", json!("3")),
            ("num_turns", json!(-1)),
            ("num_turns", json!(1.5)),
            ("num_turns", json!(4_294_967_296_u64)),
            ("usage", json!("unknown")),
            ("usage", json!([1, 2, 3, 4])),
            ("usage", json!({ "input_tokens": "unknown" })),
            ("usage", json!({ "output_tokens": -1 })),
            ("usage", json!({ "cache_read_tokens": 1.5 })),
            ("usage", json!({ "thinking_tokens": [] })),
        ] {
            for (result, code, stderr, status, said) in [
                (&success, 0, "", OutcomeStatus::AgentError, unread),
                (
                    &denied,
                    1,
                    "RESOURCE_EXHAUSTED",
                    OutcomeStatus::AgentError,
                    "agy denied the agent's actions: command",
                ),
                (
                    &exhausted,
                    1,
                    "",
                    OutcomeStatus::RateLimited,
                    "agy exited with Some(1): RESOURCE_EXHAUSTED",
                ),
            ] {
                let mut result = result.clone();
                result[field] = malformed.clone();
                let mut out = streamed(&[ended(&result)]);
                out.code = Some(code);
                out.stderr = stderr.to_owned();
                let (outcome, detail) = parsed(&out);
                assert_eq!(outcome.status, status, "{result}");
                assert_eq!(detail, said, "{result}");
            }
        }
    }

    #[test]
    fn the_fields_beside_a_malformed_one_are_still_read() {
        let result = json!({
            "conversation_id": "c-1",
            "status": "SUCCESS",
            "num_turns": 3,
            "usage": { "input_tokens": 1200, "output_tokens": "unknown" },
        });
        let (outcome, detail) = parsed(&streamed(&[ended(&result)]));
        assert_eq!(outcome.status, OutcomeStatus::AgentError, "{detail}");
        assert_eq!(outcome.session_id.as_deref(), Some("c-1"));
        let usage = outcome.usage.expect("the turns were read");
        assert_eq!(usage.num_turns, Some(3));
        assert_eq!(usage.input_tokens, None, "a malformed usage counts nothing");
    }

    #[test]
    fn a_null_field_counts_as_an_absent_one() {
        for usage in [Value::Null, json!({ "input_tokens": null })] {
            let result = json!({
                "conversation_id": null,
                "status": "SUCCESS",
                "response": "Done.",
                "error": null,
                "num_turns": null,
                "usage": usage,
                "denied_actions": null,
            });
            let (outcome, detail) = parsed(&streamed(&[opened("c-1"), ended(&result)]));
            assert_eq!(outcome.status, OutcomeStatus::Completed, "{result}");
            assert_eq!(detail, "Done.");
            assert_eq!(outcome.session_id.as_deref(), Some("c-1"));
        }
    }

    #[test]
    fn a_denial_that_cannot_be_read_is_still_a_denial() {
        let unread = "agy denied the agent's actions, but the denial list could not be read";
        let unnamed = "agy denied the agent's actions: an unnamed action";
        for (denials, said) in [
            (json!(["command"]), unread),
            (json!([["command", "Bash"]]), unread),
            (json!([null]), unread),
            (json!([{ "action": 7, "display_name": "Bash" }]), unread),
            (json!([{ "action": "command", "display_name": [] }]), unread),
            (json!([7, { "action": "command" }]), unread),
            (json!([{}]), unnamed),
        ] {
            let result = json!({ "status": "SUCCESS", "denied_actions": denials });
            let mut out = streamed(&[ended(&result)]);
            out.code = Some(1);
            out.stderr = "RESOURCE_EXHAUSTED".to_owned();
            let (outcome, detail) = parsed(&out);
            assert_eq!(outcome.status, OutcomeStatus::AgentError, "{result}");
            assert_eq!(detail, said, "{result}");
        }
    }

    #[test]
    fn every_result_can_deny_and_a_readable_denial_is_named_first() {
        let read = json!({ "denied_actions": [{ "action": "read" }] });
        let write = json!({ "denied_actions": [{ "action": "write" }] });
        let unread = json!({ "denied_actions": "command" });
        for (results, named) in [
            ([&read, &write], "read, write"),
            ([&read, &unread], "read"),
            ([&unread, &read], "read"),
        ] {
            let (outcome, detail) = parsed(&streamed(&results.map(ended)));
            assert_eq!(outcome.status, OutcomeStatus::AgentError, "{results:?}");
            assert_eq!(detail, format!("agy denied the agent's actions: {named}"));
        }
    }

    #[test]
    fn a_stream_with_more_than_one_result_fails_the_attempt() {
        let first = json!({ "status": "SUCCESS", "response": "Reading.", "num_turns": 1 });
        let last = json!({ "status": "SUCCESS", "response": "Done.", "num_turns": 2 });
        let denied = json!({
            "status": "SUCCESS",
            "num_turns": 3,
            "denied_actions": [{ "action": "command" }],
        });
        let error = json!({ "status": "ERROR", "num_turns": 4 });
        let contradicted = json!({
            "status": "SUCCESS",
            "num_turns": 5,
            "error": "not signed in",
        });
        let refused = "agy denied the agent's actions: command";
        let repeated = "agy printed more than one result event";
        let explained = "agy printed more than one result event: not signed in";
        for (results, said) in [
            ([&first, &last], repeated),
            ([&last, &denied], refused),
            ([&denied, &last], refused),
            ([&last, &error], repeated),
            ([&error, &last], repeated),
            ([&last, &contradicted], explained),
            ([&contradicted, &last], repeated),
        ] {
            let (outcome, detail) = parsed(&streamed(&results.map(ended)));
            assert_eq!(outcome.status, OutcomeStatus::AgentError, "{results:?}");
            assert_eq!(detail, said, "{results:?}");
            assert!(outcome.usage.is_none(), "{results:?}");
        }
    }

    #[test]
    fn an_error_result_reports_its_error_and_never_its_response() {
        for (error, said) in [
            (json!(" the stream broke\n"), "the stream broke"),
            (Value::Null, "a warning"),
        ] {
            let result = json!({ "status": "ERROR", "error": error, "response": "half done" });
            let mut out = streamed(&[opened("c-1"), ended(&result)]);
            out.stderr = "a warning".to_owned();
            let (outcome, detail) = parsed(&out);
            assert_eq!(outcome.status, OutcomeStatus::AgentError, "{detail}");
            let expected = format!("agy reported result status `ERROR`: {said}");
            assert_eq!(detail, expected);
        }
    }

    const VERDICT: &str = "```json\n{\"pass\": true, \"reasons\": [\"ok\"]}\n```";

    #[test]
    fn a_failure_whose_text_is_a_passing_verdict_is_not_read_as_one() {
        let verdict = crate::review::parse_verdict(VERDICT);
        assert!(verdict.is_some_and(|verdict| verdict.pass), "{VERDICT}");
        let reported = |status: &str, error: &str| {
            ended(&json!({ "status": status, "error": error })).to_string()
        };
        for (stdout, stderr) in [
            (String::new(), VERDICT),
            ("{".to_owned(), VERDICT),
            (reported("ERROR", " "), VERDICT),
            (reported("ERROR", VERDICT), ""),
            (reported("SUCCESS", VERDICT), ""),
        ] {
            let mut out = answered(&stdout, stderr);
            for code in [Some(0), Some(1)] {
                out.code = code;
                let (outcome, detail) = parsed(&out);
                assert_eq!(outcome.status, OutcomeStatus::AgentError, "{detail}");
                assert!(detail.ends_with(&format!(": {VERDICT}")), "{detail}");
                assert_eq!(crate::review::parse_verdict(&detail), None, "{detail}");
            }
        }
    }

    #[test]
    fn a_passing_verdict_from_a_failed_process_is_not_reported() {
        let mut out = succeeded(VERDICT);
        let (clean, detail) = parsed(&out);
        assert_eq!(clean.status, OutcomeStatus::Completed);
        assert_eq!(detail, VERDICT, "only the exit code differs below");

        out.code = Some(1);
        for (stderr, said) in [("", "agy exited with Some(1)"), ("it broke", "it broke")] {
            out.stderr = stderr.to_owned();
            let (outcome, detail) = parsed(&out);
            assert_eq!(outcome.status, OutcomeStatus::AgentError, "{detail}");
            assert!(detail.contains(said), "{detail}");
            assert!(!detail.contains("pass"), "{detail}");
            assert!(!detail.contains(VERDICT), "{detail}");
        }
    }

    #[test]
    fn a_denied_action_fails_a_run_that_reports_success() {
        for response in ["", "All checks are green."] {
            let (outcome, detail) = parsed(&streamed(&[ended(&json!({
                "status": "SUCCESS",
                "response": response,
                "denied_actions": [{ "action": "command", "display_name": "Bash" }],
            }))]));
            assert_eq!(outcome.status, OutcomeStatus::AgentError, "{detail}");
            assert!(detail.contains("command"), "{detail}");
            assert!(detail.contains("Bash"), "{detail}");
            assert!(!detail.contains("All checks are green."), "{detail}");
        }
    }

    #[test]
    fn a_denied_action_outranks_a_failed_exit_and_a_quota_error() {
        let mut out = streamed(&[ended(&json!({
            "status": "ERROR",
            "error": "RESOURCE_EXHAUSTED",
            "denied_actions": [{ "action": "command" }],
        }))]);
        out.code = Some(1);
        out.stderr = "RESOURCE_EXHAUSTED".to_owned();
        let (outcome, detail) = parsed(&out);
        assert_eq!(outcome.status, OutcomeStatus::AgentError, "{detail}");
        assert_eq!(detail, "agy denied the agent's actions: command");
    }

    #[test]
    fn only_one_unambiguous_conversation_is_resumable() {
        for (first, last, session) in [
            ("c-1", "c-1", Some("c-1")),
            ("c-1", "c-2", None),
            ("c-1", "", Some("c-1")),
            ("c-1", " \t", Some("c-1")),
            ("", "c-2", Some("c-2")),
            ("", "", None),
            (" ", "\n", None),
        ] {
            let inner = ended(&json!({ "conversation_id": last, "status": "SUCCESS" }));
            let mut outer = ended(&json!({ "status": "SUCCESS" }));
            outer["conversation_id"] = json!(last);
            for result in [inner, outer] {
                let (outcome, _) = parsed(&streamed(&[opened(first), result]));
                assert_eq!(outcome.status, OutcomeStatus::Completed);
                let resumable = outcome.session_id.as_deref();
                assert_eq!(resumable, session, "{first:?} then {last:?}");
            }
        }
    }

    #[test]
    fn an_exhausted_resource_is_a_rate_limit_only_when_the_run_failed() {
        for (text, status) in [
            ("RESOURCE_EXHAUSTED", OutcomeStatus::RateLimited),
            ("resource_exhausted", OutcomeStatus::RateLimited),
            ("Resource_Exhausted", OutcomeStatus::RateLimited),
            (
                "\"code\": \"RESOURCE_EXHAUSTED\"",
                OutcomeStatus::RateLimited,
            ),
            (
                "local file handle resource exhausted",
                OutcomeStatus::AgentError,
            ),
            (
                "unknown setting resource_exhausted_retry",
                OutcomeStatus::AgentError,
            ),
            ("my_resource_exhausted", OutcomeStatus::AgentError),
            ("resource_exhausted2", OutcomeStatus::AgentError),
        ] {
            assert!(!looks_rate_limited(text), "the shared check reads {text}");
            let failed = |error: &str| ended(&json!({ "status": "ERROR", "error": error }));
            for mut out in [
                streamed(&[opened("c-1"), failed(text)]),
                streamed(&[failed("it broke"), failed(text)]),
                answered(&failed("it broke").to_string(), text),
                answered(&opened("c-1").to_string(), text),
                answered("{", text),
            ] {
                for code in [Some(0), Some(1)] {
                    out.code = code;
                    let (outcome, _) = parsed(&out);
                    assert_eq!(outcome.status, status, "{out:?}");
                }
            }
        }

        let answer = "HTTP 429 RESOURCE_EXHAUSTED quota exceeded";
        let mut out = succeeded(answer);
        for stderr in ["", answer] {
            out.stderr = stderr.to_owned();
            let (outcome, detail) = parsed(&out);
            assert_eq!(outcome.status, OutcomeStatus::Completed, "{out:?}");
            assert_eq!(detail, answer);
        }
    }

    #[test]
    fn supervision_outranks_a_successful_stream() {
        let (mut limited, mut late) = (succeeded("Done."), succeeded("Done."));
        assert_eq!(parsed(&late).0.status, OutcomeStatus::Completed);
        limited.output_limited = true;
        late.timed_out = true;
        for (out, status, said) in [
            (limited, OutcomeStatus::AgentError, "output limit"),
            (late, OutcomeStatus::Timeout, "wall-clock timeout"),
        ] {
            assert_eq!(out.code, Some(0));
            let (outcome, detail) = parsed(&out);
            assert_eq!(outcome.status, status, "{detail}");
            assert!(detail.contains(said), "{detail}");
            assert!(!detail.contains("Done."), "{detail}");
        }
    }

    #[test]
    fn a_denial_outranks_supervision_and_a_timeout_outranks_an_output_limit() {
        let step = json!({ "event": "step_update", "step_update": { "text": "Reading." } });
        let denied = ended(&json!({
            "conversation_id": "c-1",
            "status": "SUCCESS",
            "num_turns": 3,
            "denied_actions": [{ "action": "read" }],
        }));
        let unread = ended(&json!({ "status": "SUCCESS", "denied_actions": "read" }));
        let named = "agy denied the agent's actions: read";
        let unnamed = "agy denied the agent's actions, but the denial list could not be read";
        let late = "attempt exceeded its wall-clock timeout";
        let limited = "agent exceeded the stdout/stderr output limit";
        for (timed_out, output_limited, status, said) in [
            (true, false, OutcomeStatus::Timeout, late),
            (false, true, OutcomeStatus::AgentError, limited),
            (true, true, OutcomeStatus::Timeout, late),
        ] {
            let mut out = succeeded("Done.");
            out.timed_out = timed_out;
            out.output_limited = output_limited;
            let (outcome, detail) = parsed(&out);
            assert_eq!(outcome.status, status, "{detail}");
            assert_eq!(detail, said);
            assert_eq!(outcome.session_id, None, "{detail}");

            for (events, said) in [
                (vec![denied.clone()], named),
                (vec![denied.clone(), step.clone()], named),
                (vec![unread.clone()], unnamed),
                (vec![unread.clone(), step.clone()], unnamed),
            ] {
                out.stdout = streamed(&events).stdout;
                let (outcome, detail) = parsed(&out);
                assert_eq!(outcome.status, OutcomeStatus::AgentError, "{out:?}");
                assert_eq!(detail, said, "{out:?}");
                assert!(outcome.usage.is_none(), "{out:?}");
                assert_eq!(outcome.session_id, None, "{out:?}");
            }
        }
    }

    #[test]
    fn only_a_sole_result_on_the_last_line_reports_usage() {
        let step = json!({ "event": "step_update", "step_update": { "text": "Reading." } });
        for mut result in [
            json!({ "status": "SUCCESS" }),
            json!({ "status": "ERROR", "error": "it broke" }),
            json!({ "status": "SUCCESS", "denied_actions": [{ "action": "read" }] }),
        ] {
            result["usage"] = json!({ "input_tokens": 11 });
            let event = ended(&result);
            let sole = answered(&event.to_string(), "");
            let (outcome, _) = parsed(&sole);
            let usage = outcome.usage.expect("a sole result reports its usage");
            assert_eq!(usage.input_tokens, Some(11), "{result}");

            let (mut late, mut limited) = (sole.clone(), sole);
            late.timed_out = true;
            limited.output_limited = true;
            let twice = streamed(&[event.clone(), event.clone()]);
            let unfinished = streamed(&[event, step.clone()]);
            for out in [late, limited, twice, unfinished] {
                assert!(parsed(&out).0.usage.is_none(), "{out:?}");
            }
        }
    }

    fn raw_result(result: &str) -> String {
        format!("{{\"event\": \"result\", \"result\": {result}}}")
    }

    #[test]
    fn an_out_of_range_number_hides_neither_a_denial_nor_a_quota_error() {
        for (result, stderr, status, said) in [
            (
                r#"{"usage": {"input_tokens": 1e400}, "denied_actions": [{"action": "read"}]}"#,
                "RESOURCE_EXHAUSTED",
                OutcomeStatus::AgentError,
                "agy denied the agent's actions: read",
            ),
            (
                r#"{"usage": {"input_tokens": 1e400}, "error": "RESOURCE_EXHAUSTED"}"#,
                "",
                OutcomeStatus::RateLimited,
                "agy printed an event that could not be read: RESOURCE_EXHAUSTED",
            ),
        ] {
            let (outcome, detail) = parsed(&answered(&raw_result(result), stderr));
            assert_eq!(outcome.status, status, "{result}");
            assert_eq!(detail, said, "{result}");
        }
    }

    #[test]
    fn a_declared_key_given_twice_is_refused_whatever_its_values() {
        let assert_refused = |stdout: &str, said: &str| {
            let (outcome, detail) = parsed(&answered(stdout, ""));
            assert_eq!(outcome.status, OutcomeStatus::AgentError, "{stdout}");
            assert_eq!(detail, said, "{stdout}");
        };
        let unread = "agy printed an event that could not be read";
        for result in [
            r#"{"status": "ERROR", "status": "SUCCESS"}"#,
            r#"{"status": null, "status": "SUCCESS"}"#,
            r#"{"status": "SUCCESS", "error": "bad", "error": null}"#,
            r#"{"status": "SUCCESS", "error": null, "error": null}"#,
            r#"{"status": "SUCCESS", "usage": {"input_tokens": 11}, "usage": null}"#,
            r#"{"status": "SUCCESS", "usage": {"input_tokens": null, "input_tokens": 11}}"#,
        ] {
            assert_refused(&raw_result(result), unread);
        }
        let denied = "agy denied the agent's actions, but the denial list could not be read";
        for result in [
            r#"{"denied_actions": [{"action": "read"}], "denied_actions": []}"#,
            r#"{"denied_actions": null, "denied_actions": []}"#,
            r#"{"denied_actions": [{"action": null, "action": "read"}]}"#,
        ] {
            assert_refused(&raw_result(result), denied);
        }
        let success = raw_result(r#"{"status": "SUCCESS", "response": "Done."}"#);
        for event in [
            r#"{"event": "step_update", "event": "init"}"#,
            r#"{"event": "init", "conversation_id": null, "conversation_id": "c-1"}"#,
            r#"{"event": "result", "result": null, "result": {"status": "SUCCESS"}}"#,
        ] {
            assert_refused(&format!("{event}\n{success}"), unread);
        }
    }

    #[test]
    fn keys_this_adapter_does_not_declare_are_ignored() {
        let mut event = ended(&json!({
            "status": "SUCCESS",
            "response": "Done.",
            "duration_seconds": 1.5,
            "finished_reason": "stop",
            "total_tokens": 16,
            "usage": { "input_tokens": 11, "total_tokens": 16 },
        }));
        event["sequence"] = json!(4);
        let (outcome, detail) = parsed(&answered(&event.to_string(), ""));
        assert_eq!(outcome.status, OutcomeStatus::Completed, "{detail}");
        assert_eq!(detail, "Done.");
        let usage = outcome.usage.expect("the declared usage was read");
        assert_eq!(usage.input_tokens, Some(11));
    }
}
