#![cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the judge has no caller until the window reader starts the CLI"
    )
)]
#![cfg_attr(
    test,
    allow(
        dead_code,
        reason = "no test calls the judge until its test tasks land"
    )
)]
#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::fmt;

use serde::de::{Deserialize, Deserializer, Error, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Number, Value};

use super::{Model, ModelWindows, Reason, Window, WindowState, Windows};

pub(crate) const REQUEST_ID: &str = "usage-only";
pub(crate) const MAX_ANSWER_AGE: u64 = 120;
pub(crate) const MAX_ANSWER_LEAD: u64 = 300;
pub(crate) const MAX_MODEL_WINDOWS: usize = 16;
pub(crate) const TIMES_FROM: u64 = 1_577_836_800;
pub(crate) const TIMES_BEFORE: u64 = 4_102_444_800;

struct StrictValue(Value);

struct StrictVisitor;

impl<'de> Deserialize<'de> for StrictValue {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(StrictVisitor)
    }
}

impl<'de> Visitor<'de> for StrictVisitor {
    type Value = StrictValue;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a JSON value")
    }

    fn visit_bool<E: Error>(self, value: bool) -> Result<Self::Value, E> {
        Ok(StrictValue(Value::Bool(value)))
    }

    fn visit_i64<E: Error>(self, value: i64) -> Result<Self::Value, E> {
        Ok(StrictValue(Value::Number(Number::from(value))))
    }

    fn visit_u64<E: Error>(self, value: u64) -> Result<Self::Value, E> {
        Ok(StrictValue(Value::Number(Number::from(value))))
    }

    fn visit_f64<E: Error>(self, value: f64) -> Result<Self::Value, E> {
        match Number::from_f64(value) {
            Some(number) => Ok(StrictValue(Value::Number(number))),
            None => Err(E::custom("a number no float holds")),
        }
    }

    fn visit_str<E: Error>(self, value: &str) -> Result<Self::Value, E> {
        Ok(StrictValue(Value::String(String::from(value))))
    }

    fn visit_string<E: Error>(self, value: String) -> Result<Self::Value, E> {
        Ok(StrictValue(Value::String(value)))
    }

    fn visit_unit<E: Error>(self) -> Result<Self::Value, E> {
        Ok(StrictValue(Value::Null))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
        let mut values = Vec::new();
        while let Some(StrictValue(value)) = seq.next_element::<StrictValue>()? {
            values.push(value);
        }
        Ok(StrictValue(Value::Array(values)))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let mut members = Map::new();
        while let Some(name) = map.next_key::<String>()? {
            let StrictValue(value) = map.next_value::<StrictValue>()?;
            if members.insert(name, value).is_some() {
                return Err(Error::custom("a member name repeated"));
            }
        }
        Ok(StrictValue(Value::Object(members)))
    }
}

fn read_lines(stdout: &str) -> Result<Vec<Map<String, Value>>, Reason> {
    if stdout.contains(char::REPLACEMENT_CHARACTER) {
        return Err(Reason::CliAnswerUnrecognised);
    }
    let Some(lines) = stdout.strip_suffix('\n') else {
        return Err(Reason::CliAnswerUnrecognised);
    };
    lines
        .split('\n')
        .map(|line| match serde_json::from_str::<StrictValue>(line) {
            Ok(StrictValue(Value::Object(members))) => Ok(members),
            _ => Err(Reason::CliAnswerUnrecognised),
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Judged {
    pub(crate) as_of: u64,
    pub(crate) windows: Windows,
    pub(crate) model_windows: ModelWindows,
}

pub(crate) fn judge(stdout: &str, received: u64) -> Result<Judged, Reason> {
    let lines = read_lines(stdout)?;
    let mut candidates = lines.iter().filter_map(|line| {
        let response = line.get("response").and_then(Value::as_object)?;
        let answers = is_string(line.get("type"), "control_response")
            && is_string(response.get("request_id"), REQUEST_ID);
        answers.then_some(response)
    });
    let (Some(response), None) = (candidates.next(), candidates.next()) else {
        return Err(Reason::CliAnswerUnrecognised);
    };
    if !is_string(response.get("subtype"), "success") {
        return Err(Reason::CliAnswerUnrecognised);
    }
    let Some(payload) = response.get("response").and_then(Value::as_object) else {
        return Err(Reason::CliAnswerUnrecognised);
    };
    match payload.get("rate_limits_available") {
        Some(Value::Bool(true)) => {}
        Some(Value::Bool(false)) => return Err(Reason::CliReportsWindowsUnavailable),
        _ => return Err(Reason::CliAnswerUnrecognised),
    }
    let Some(rate_limits) = payload.get("rate_limits").and_then(Value::as_object) else {
        return Err(Reason::CliAnswerUnrecognised);
    };
    let as_of = rate_limits
        .get("seven_day_breakdown")
        .and_then(|breakdown| breakdown.get("as_of"))
        .and_then(time_in_range)
        .ok_or(Reason::CliAnswerUndated)?;
    if as_of > received.saturating_add(MAX_ANSWER_LEAD) {
        return Err(Reason::CliAnswerDatedAhead);
    }
    if as_of < received.saturating_sub(MAX_ANSWER_AGE) {
        return Err(Reason::CliAnswerStale);
    }
    let after = received.max(as_of);
    let windows = Windows {
        five_hour: judge_window(rate_limits.get("five_hour"), after),
        week: judge_window(rate_limits.get("seven_day"), after),
    };
    let model_windows = match rate_limits.get("model_scoped") {
        None | Some(Value::Null) => ModelWindows::Absent,
        Some(Value::Array(entries)) => {
            let listed: Vec<Window> = entries
                .iter()
                .take(MAX_MODEL_WINDOWS)
                .map(|entry| Window {
                    model: model_of(entry),
                    state: judge_window(Some(entry), after),
                })
                .collect();
            if entries.len() > MAX_MODEL_WINDOWS {
                ModelWindows::Truncated(listed)
            } else {
                ModelWindows::Read(listed)
            }
        }
        Some(_) => ModelWindows::Unreadable,
    };
    Ok(Judged {
        as_of,
        windows,
        model_windows,
    })
}

fn is_string(value: Option<&Value>, wanted: &str) -> bool {
    value.and_then(Value::as_str) == Some(wanted)
}

fn judge_window(value: Option<&Value>, after: u64) -> WindowState {
    let window = match value {
        None | Some(Value::Null) => return WindowState::Absent,
        Some(Value::Object(window)) => window,
        Some(_) => return WindowState::Unreadable,
    };
    let Some(Value::Number(used_percent)) = window.get("utilization") else {
        return WindowState::Unreadable;
    };
    match used_percent.as_f64() {
        Some(share) if (0.0..=100.0).contains(&share) => {}
        _ => return WindowState::Unreadable,
    }
    let resets_at = match window.get("resets_at") {
        None | Some(Value::Null) => None,
        Some(reset) => match time_in_range(reset) {
            Some(time) if time > after => Some(time),
            _ => return WindowState::Unreadable,
        },
    };
    WindowState::Read {
        used_percent: used_percent.clone(),
        resets_at,
    }
}

fn model_of(entry: &Value) -> Model {
    match entry.get("display_name") {
        Some(Value::String(name)) => model_named(name),
        _ => Model::Unknown,
    }
}

fn model_named(display_name: &str) -> Model {
    let lower = display_name.to_ascii_lowercase();
    match lower.strip_prefix("claude ").unwrap_or(lower.as_str()) {
        "opus" => Model::Opus,
        "sonnet" => Model::Sonnet,
        "haiku" => Model::Haiku,
        "fable" => Model::Fable,
        _ => Model::Unknown,
    }
}

fn time_in_range(value: &Value) -> Option<u64> {
    let time = crate::capacity::usage::unix_from_rfc3339(value.as_str()?)?;
    (TIMES_FROM..TIMES_BEFORE).contains(&time).then_some(time)
}
