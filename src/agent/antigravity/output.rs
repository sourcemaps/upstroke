use std::fmt;
use std::marker::PhantomData;
use std::path::PathBuf;

use serde::de::value::MapAccessDeserializer;
use serde::de::{IgnoredAny, MapAccess, Visitor};
use serde::{Deserialize, Deserializer};

use super::CLI;
use crate::agent::looks_rate_limited;
use crate::agent::proc::ProcessOutput;
use crate::ir::{Outcome, OutcomeStatus, Usage};
use crate::util;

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

pub(super) fn parse_output(out: &ProcessOutput) -> Outcome {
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
