//! Window reader for Antigravity (`agy usage --json`).
//!
//! Parses the single JSON object printed by `agy usage --json`, reading the
//! unique Gemini group's `5h` and `weekly` buckets into `windows` and the
//! optional sibling third-party group (`"Claude and GPT models"` / `3p-*`) into
//! `model_windows` ([`ModelWindows::Read`] with [`Model::ThirdParty`] and
//! [`WindowPeriod::FiveHour`] / [`WindowPeriod::Week`], [`ModelWindows::Absent`]
//! when no third-party group is present, or [`ModelWindows::Unreadable`] when
//! multiple third-party groups appear or the third-party group's `buckets` are
//! malformed, without voiding valid primary Gemini `windows`), while carrying
//! no answer timestamp (`as_of` is `None`).
//!
//! Unlike Claude Code and Codex, whose window readers preserve each CLI's
//! reported percentage number verbatim (except that a Claude Code share below
//! 0.005 is written as `0`), Antigravity reports a remaining share
//! (`remaining_fraction` in `[0, 1]`). Under the Q2 conversion exception, this
//! reader inverts that share to `used_percent` and rounds to hundredths of a
//! percent (`bp = round((1 - share) * 10_000)`, clamped to `10_000`), emitting
//! a JSON integer when whole (`bp % 100 == 0`) and a decimal JSON number
//! otherwise.

#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use serde_json::{Map, Number, Value};

use super::{Model, ModelWindows, Reason, Window, WindowPeriod, WindowState, Windows};

pub(crate) const ARGUMENTS: [&str; 2] = ["usage", "--json"];
pub(crate) const REQUEST: &str = "";

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Judged {
    pub(crate) windows: Windows,
    pub(crate) model_windows: ModelWindows,
}

enum ThirdPartyGroup<'a> {
    Absent,
    Unique(&'a Map<String, Value>),
    Multiple,
}

pub(crate) fn judge(stdout: &str, received: u64) -> Result<Judged, Reason> {
    let root = super::claude::read_object(stdout)?;
    match root.get("status") {
        Some(Value::String(status)) if status == "SUCCESS" => {}
        Some(Value::String(_)) => return Err(Reason::CliReportsWindowsUnavailable),
        None | Some(_) => return Err(Reason::CliAnswerUnrecognised),
    }
    let Some(command) = root.get("command").and_then(Value::as_object) else {
        return Err(Reason::CliAnswerUnrecognised);
    };
    if command.get("name").and_then(Value::as_str) != Some("usage") {
        return Err(Reason::CliAnswerUnrecognised);
    }
    let Some(data) = command.get("data").and_then(Value::as_object) else {
        return Err(Reason::CliAnswerUnrecognised);
    };
    let Some(groups) = data.get("groups").and_then(Value::as_array) else {
        return Err(Reason::CliAnswerUnrecognised);
    };
    let mut gemini = None;
    let mut third_party = ThirdPartyGroup::Absent;
    for entry in groups {
        let Some(group) = entry.as_object() else {
            return Err(Reason::CliAnswerUnrecognised);
        };
        let gemini_match = is_gemini_group(group);
        let third_party_match = is_third_party_group(group);
        if gemini_match && third_party_match {
            return Err(Reason::CliAnswerUnrecognised);
        }
        if gemini_match {
            if gemini.is_some() {
                return Err(Reason::CliAnswerUnrecognised);
            }
            gemini = Some(group);
        } else if third_party_match {
            third_party = match third_party {
                ThirdPartyGroup::Absent => ThirdPartyGroup::Unique(group),
                ThirdPartyGroup::Unique(_) | ThirdPartyGroup::Multiple => ThirdPartyGroup::Multiple,
            };
        }
    }
    let Some(gemini) = gemini else {
        return Err(Reason::CliAnswerUnrecognised);
    };
    let windows = parse_group_buckets(gemini, received).ok_or(Reason::CliAnswerUnrecognised)?;
    let model_windows = match third_party {
        ThirdPartyGroup::Absent => ModelWindows::Absent,
        ThirdPartyGroup::Multiple => ModelWindows::Unreadable,
        ThirdPartyGroup::Unique(group) => match parse_group_buckets(group, received) {
            Some(parsed) => ModelWindows::Read(vec![
                Window {
                    period: WindowPeriod::FiveHour,
                    model: Model::ThirdParty,
                    state: parsed.five_hour,
                },
                Window {
                    period: WindowPeriod::Week,
                    model: Model::ThirdParty,
                    state: parsed.week,
                },
            ]),
            None => ModelWindows::Unreadable,
        },
    };
    Ok(Judged {
        windows,
        model_windows,
    })
}

fn parse_group_buckets(group: &Map<String, Value>, received: u64) -> Option<Windows> {
    let buckets = group.get("buckets").and_then(Value::as_array)?;
    let mut five_hour = None;
    let mut week = None;
    for entry in buckets {
        let bucket = entry.as_object()?;
        let slot = match bucket.get("window").and_then(Value::as_str) {
            Some("5h") => &mut five_hour,
            Some("weekly") => &mut week,
            _ => return None,
        };
        if slot.is_some() {
            return None;
        }
        *slot = Some(window_state(bucket, received));
    }
    Some(Windows {
        five_hour: five_hour.unwrap_or(WindowState::Absent),
        week: week.unwrap_or(WindowState::Absent),
    })
}

fn is_gemini_group(group: &Map<String, Value>) -> bool {
    let by_name = group
        .get("name")
        .and_then(Value::as_str)
        .and_then(|name| name.as_bytes().get(..6))
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(b"gemini"));
    let by_buckets = group
        .get("buckets")
        .and_then(Value::as_array)
        .is_some_and(|buckets| {
            !buckets.is_empty()
                && buckets.iter().all(|bucket| {
                    bucket
                        .as_object()
                        .and_then(|object| object.get("id"))
                        .and_then(Value::as_str)
                        .is_some_and(|id| id.starts_with("gemini-"))
                })
        });
    by_name || by_buckets
}

fn is_third_party_group(group: &Map<String, Value>) -> bool {
    let by_name = group
        .get("name")
        .and_then(Value::as_str)
        .is_some_and(|name| contains_ascii_case_insensitive(name, b"claude"));
    let by_buckets = group
        .get("buckets")
        .and_then(Value::as_array)
        .is_some_and(|buckets| {
            !buckets.is_empty()
                && buckets.iter().all(|bucket| {
                    bucket
                        .as_object()
                        .and_then(|object| object.get("id"))
                        .and_then(Value::as_str)
                        .is_some_and(|id| id.starts_with("3p-"))
                })
        });
    by_name || by_buckets
}

fn contains_ascii_case_insensitive(haystack: &str, needle: &[u8]) -> bool {
    if needle.is_empty() {
        return true;
    }
    haystack
        .as_bytes()
        .windows(needle.len())
        .any(|window| window.eq_ignore_ascii_case(needle))
}

fn window_state(bucket: &Map<String, Value>, received: u64) -> WindowState {
    let Some(Value::Number(number)) = bucket.get("remaining_fraction") else {
        return WindowState::Unreadable;
    };
    let Some(share) = number
        .as_f64()
        .filter(|share| share.is_finite() && !share.is_sign_negative() && *share <= 1.0)
    else {
        return WindowState::Unreadable;
    };
    let bp = (((1.0 - share) * 10_000.0).round() as u64).min(10_000);
    let used_percent = if bp % 100 == 0 {
        Number::from(bp / 100)
    } else {
        let Some(percent) = Number::from_f64((bp as f64) / 100.0) else {
            return WindowState::Unreadable;
        };
        percent
    };
    let resets_at = match bucket.get("reset_time") {
        None | Some(Value::Null) => None,
        Some(Value::String(text)) if text.is_empty() => None,
        Some(value) => match super::claude::time_in_range(value) {
            Some(time) if time > received => Some(time),
            _ => return WindowState::Unreadable,
        },
    };
    WindowState::Read {
        used_percent,
        resets_at,
    }
}

#[cfg(test)]
mod tests;
