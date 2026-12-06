//! Extended notes: `docs/internals/tracker/windows/codex.md`

#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use serde_json::{Map, Value};

use super::{ModelWindows, Reason, WindowState, Windows};

const READ_ID: &str = "upstroke-windows-read";
const FIVE_HOUR_MINUTES: u64 = 300;
const WEEK_MINUTES: u64 = 10_080;

pub(crate) const ARGUMENTS: [&str; 1] = ["app-server"];
pub(crate) const REQUEST: &str = concat!(
    r#"{"id":"upstroke-windows-hello","method":"initialize","params":{"clientInfo":{"name":"upstroke","title":null,"version":""#,
    env!("CARGO_PKG_VERSION"),
    r#""},"capabilities":null}}"#,
    "\n",
    r#"{"method":"initialized"}"#,
    "\n",
    r#"{"id":"upstroke-windows-read","method":"account/rateLimits"#,
    r#"/read","params":{"excludeResetCreditDetails":true}}"#,
    "\n",
);
// In a JSON line these bytes can only be a member whose name is `id` (or ends in a quote and
// `id`) holding the read's id.
pub(crate) const MARKER: &[u8] = br#""id":"upstroke-windows-read""#;

// The judge gives no time: `Judged` has no time field, so a Codex reading has no `as_of`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Judged {
    pub(crate) windows: Windows,
    pub(crate) model_windows: ModelWindows,
}

pub(crate) fn judge(stdout: &str, received: u64) -> Result<Judged, Reason> {
    let lines = super::claude::read_lines(stdout)?;
    // The answer is the one line with the read's id and no `method` member.
    let mut answers = lines.iter().filter(|line| {
        line.get("id").and_then(Value::as_str) == Some(READ_ID) && !line.contains_key("method")
    });
    let (Some(answer), None) = (answers.next(), answers.next()) else {
        return Err(Reason::CliAnswerUnrecognised);
    };
    // An error is reported by its kind alone; no text from it is kept.
    let result = match (present(answer.get("result")), present(answer.get("error"))) {
        (Some(Value::Object(result)), None) => result,
        (None, Some(Value::Object(_))) => return Err(Reason::CliReportsWindowsUnavailable),
        _ => return Err(Reason::CliAnswerUnrecognised),
    };
    let Some(limits) = result.get("rateLimits").and_then(Value::as_object) else {
        return Err(Reason::CliAnswerUnrecognised);
    };
    // Each window is named by its duration, not by the member that holds it.
    let mut five_hour = None;
    let mut week = None;
    for name in ["primary", "secondary"] {
        let Some(window) = present(limits.get(name)) else {
            continue;
        };
        let Some(window) = window.as_object() else {
            return Err(Reason::CliAnswerUnrecognised);
        };
        let kind = match window.get("windowDurationMins").and_then(Value::as_u64) {
            Some(FIVE_HOUR_MINUTES) => &mut five_hour,
            Some(WEEK_MINUTES) => &mut week,
            _ => return Err(Reason::CliAnswerUnrecognised),
        };
        if kind.is_some() {
            return Err(Reason::CliAnswerUnrecognised);
        }
        *kind = Some(window_state(window, received));
    }
    Ok(Judged {
        windows: Windows {
            five_hour: five_hour.unwrap_or(WindowState::Absent),
            week: week.unwrap_or(WindowState::Absent),
        },
        model_windows: model_windows(result.get("rateLimitsByLimitId")),
    })
}

// A member that is absent or `null` is not there.
fn present(value: Option<&Value>) -> Option<&Value> {
    value.filter(|value| !value.is_null())
}

fn window_state(window: &Map<String, Value>, received: u64) -> WindowState {
    let used_percent = match window.get("usedPercent") {
        Some(Value::Number(number)) if number.as_u64().is_some_and(|value| value <= 100) => {
            number.clone()
        }
        _ => return WindowState::Unreadable,
    };
    // `received` is used only here, to judge that a reset is still to come.
    let resets_at = match present(window.get("resetsAt")) {
        None => None,
        Some(value) => match value.as_u64() {
            Some(seconds)
                if (super::claude::TIMES_FROM..super::claude::TIMES_BEFORE).contains(&seconds)
                    && seconds > received =>
            {
                Some(seconds)
            }
            _ => return WindowState::Unreadable,
        },
    };
    WindowState::Read {
        used_percent,
        resets_at,
    }
}

// Only whether a lone bucket names a model is read; no bucket is kept or printed.
fn model_windows(buckets: Option<&Value>) -> ModelWindows {
    let Some(buckets) = present(buckets) else {
        return ModelWindows::Absent;
    };
    let Some(buckets) = buckets.as_object() else {
        return ModelWindows::Unreadable;
    };
    let mut each = buckets.values();
    match (each.next(), each.next()) {
        (None, _) => ModelWindows::Absent,
        (Some(Value::Object(bucket)), None) if present(bucket.get("normalModelSlug")).is_none() => {
            ModelWindows::Absent
        }
        _ => ModelWindows::Unreadable,
    }
}
