//! Window reader for Antigravity (`agy usage --json`).
//!
//! Parses the single JSON object printed by `agy usage --json` and reads the
//! unique Gemini group's `5h` and `weekly` buckets, ignoring third-party
//! sibling groups (`model_windows` is always [`ModelWindows::Absent`]) and
//! carrying no answer timestamp (`as_of` is `None`).
//!
//! Unlike Claude Code and Codex, whose window readers preserve each CLI's
//! reported percentage number verbatim, Antigravity reports a remaining share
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

use super::{ModelWindows, Reason, WindowState, Windows};

pub(crate) const ARGUMENTS: [&str; 2] = ["usage", "--json"];
pub(crate) const REQUEST: &str = "";

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Judged {
    pub(crate) windows: Windows,
    pub(crate) model_windows: ModelWindows,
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
    for entry in groups {
        let Some(group) = entry.as_object() else {
            return Err(Reason::CliAnswerUnrecognised);
        };
        if is_gemini_group(group) {
            if gemini.is_some() {
                return Err(Reason::CliAnswerUnrecognised);
            }
            gemini = Some(group);
        }
    }
    let Some(gemini) = gemini else {
        return Err(Reason::CliAnswerUnrecognised);
    };
    let Some(buckets) = gemini.get("buckets").and_then(Value::as_array) else {
        return Err(Reason::CliAnswerUnrecognised);
    };
    let mut five_hour = None;
    let mut week = None;
    for entry in buckets {
        let Some(bucket) = entry.as_object() else {
            return Err(Reason::CliAnswerUnrecognised);
        };
        let slot = match bucket.get("window").and_then(Value::as_str) {
            Some("5h") => &mut five_hour,
            Some("weekly") => &mut week,
            _ => return Err(Reason::CliAnswerUnrecognised),
        };
        if slot.is_some() {
            return Err(Reason::CliAnswerUnrecognised);
        }
        *slot = Some(window_state(bucket, received));
    }
    Ok(Judged {
        windows: Windows {
            five_hour: five_hour.unwrap_or(WindowState::Absent),
            week: week.unwrap_or(WindowState::Absent),
        },
        model_windows: ModelWindows::Absent,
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
mod tests {
    use super::*;

    const RECEIVED: u64 = 1_797_379_200; // 2026-12-16T00:00:00Z

    #[test]
    fn live_agy_1_5_31_compact_envelope_reads_gemini_buckets_and_ignores_3p() {
        let stdout = concat!(
            r#"{"status":"SUCCESS","usage":{"input_tokens":0,"output_tokens":0},"#,
            r#""command":{"name":"usage","description":"Quota usage","data":{"groups":["#,
            r#"{"name":"Gemini models","buckets":["#,
            r#"{"id":"gemini-5h","window":"5h","remaining_fraction":0.7,"reset_time":"2026-12-16T05:00:00Z"},"#,
            r#"{"id":"gemini-weekly","window":"weekly","remaining_fraction":0.6525,"reset_time":"2026-12-23T00:00:00Z"}"#,
            r#"]},"#,
            r#"{"name":"Claude and GPT models","buckets":["#,
            r#"{"id":"3p-5h","window":"5h","remaining_fraction":0,"reset_time":"2026-12-16T01:00:00Z"},"#,
            r#"{"id":"3p-weekly","window":"weekly","remaining_fraction":1,"reset_time":""}"#,
            r#"]}]}}}"#,
            "\n",
        );
        let judged = judge(stdout, RECEIVED).expect("the live agy 1.5.31 envelope parses");
        let expected = Judged {
            windows: Windows {
                five_hour: WindowState::Read {
                    used_percent: Number::from(30_u64),
                    resets_at: Some(1_797_397_200),
                },
                week: WindowState::Read {
                    used_percent: Number::from_f64(34.75).expect("34.75 is finite"),
                    resets_at: Some(1_797_984_000),
                },
            },
            model_windows: ModelWindows::Absent,
        };
        assert_eq!(judged, expected);
    }
}
