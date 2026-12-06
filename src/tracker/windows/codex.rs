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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Number, json};

    // 2026-12-05T00:00:00Z, inside `TIMES_FROM..TIMES_BEFORE`.
    const RECEIVED: u64 = 1_796_428_800;
    const INITIALIZE_ID: &str = "upstroke-windows-hello";
    const WEEK_PERCENT: u64 = 40;

    // One line of output: the value's JSON text, ended by a line feed.
    fn line(value: Value) -> String {
        format!("{value}\n")
    }

    // The app server's output: the given lines, each already ended by a line feed, in order.
    fn stdout_of(lines: &[&str]) -> String {
        lines.concat()
    }

    // A line with the read's id followed by the given members, each written `"name":value`.
    fn read_reply(members: &[&str]) -> String {
        let id = format!("\"id\":\"{READ_ID}\"");
        let written: Vec<&str> = std::iter::once(id.as_str())
            .chain(members.iter().copied())
            .collect();
        format!("{{{}}}\n", written.join(","))
    }

    // A well-formed answer to the read: its `result` holds the given `rateLimits` and, when one
    // is given, the given `rateLimitsByLimitId`.
    fn read_answer(rate_limits: Value, by_limit_id: Option<Value>) -> String {
        let result = match by_limit_id {
            Some(buckets) => json!({"rateLimits": rate_limits, "rateLimitsByLimitId": buckets}),
            None => json!({"rateLimits": rate_limits}),
        };
        read_reply(&[&format!("\"result\":{result}")])
    }

    // A week window at the given percentage, with no reset.
    fn week_window(used_percent: u64) -> Value {
        json!({"usedPercent": used_percent, "windowDurationMins": 10_080, "resetsAt": null})
    }

    // A `rateLimits` whose one window is a week at the given percentage.
    fn week_limits(used_percent: u64) -> Value {
        json!({"primary": week_window(used_percent), "secondary": null})
    }

    // What the judge reads from an answer whose `rateLimits` is `week_limits(used_percent)`.
    fn week_read_at(used_percent: u64) -> Judged {
        Judged {
            windows: Windows {
                five_hour: WindowState::Absent,
                week: WindowState::Read {
                    used_percent: Number::from(used_percent),
                    resets_at: None,
                },
            },
            model_windows: ModelWindows::Absent,
        }
    }

    // A notification the app server writes unasked: a status change with the given `params`,
    // and no id of its own.
    fn notification(params: Value) -> String {
        line(json!({
            "method": "account/statusChanged",
            "params": params,
            "emittedAtMs": RECEIVED * 1_000
        }))
    }

    // Whether the text holds `MARKER`'s bytes, as the runner looks for them in a line.
    fn holds_marker(text: &str) -> bool {
        text.as_bytes()
            .windows(MARKER.len())
            .any(|bytes| bytes == MARKER)
    }

    #[test]
    fn the_answer_is_the_one_response_that_carries_the_reads_id() {
        let hello = line(json!({
            "id": INITIALIZE_ID,
            "result": {
                "codexHome": "/home/user/.codex",
                "platformFamily": "unix",
                "platformOs": "linux",
                "userAgent": "codex_cli_rs/0.172.0 (Ubuntu 24.4.0; x86_64) (upstroke; 0.1.0)",
                "rateLimits": week_limits(75)
            }
        }));
        let status = notification(json!({"status": "ready"}));
        let buckets = json!({"codex": {"limitId": "codex", "normalModelSlug": null}});
        let answer = read_answer(week_limits(WEEK_PERCENT), Some(buckets));
        let stdout = stdout_of(&[&hello, &status, &answer]);
        assert_eq!(judge(&stdout, RECEIVED), Ok(week_read_at(WEEK_PERCENT)));
        // The initialize answer's own window is readable: under the read's id it would be read.
        let renamed = hello.replace(INITIALIZE_ID, READ_ID);
        assert_eq!(judge(&renamed, RECEIVED), Ok(week_read_at(75)));
    }

    #[test]
    fn two_responses_to_the_read_are_no_answer() {
        let first = read_answer(week_limits(WEEK_PERCENT), None);
        let second = read_answer(week_limits(60), None);
        assert_eq!(judge(&first, RECEIVED), Ok(week_read_at(WEEK_PERCENT)));
        assert_eq!(judge(&second, RECEIVED), Ok(week_read_at(60)));
        for stdout in [
            stdout_of(&[&first, &second]),
            stdout_of(&[&second, &first]),
            stdout_of(&[&first, &first]),
        ] {
            let judged = judge(&stdout, RECEIVED);
            assert_eq!(judged, Err(Reason::CliAnswerUnrecognised), "{stdout}");
        }
    }

    #[test]
    fn a_line_with_a_method_is_not_the_answer() {
        let result = json!({"rateLimits": week_limits(90)});
        let method = r#""method":"account/rateLimits/read""#;
        let with_method = read_reply(&[method, &format!("\"result\":{result}")]);
        let answer = read_answer(week_limits(WEEK_PERCENT), None);
        for stdout in [
            stdout_of(&[&with_method, &answer]),
            stdout_of(&[&answer, &with_method]),
        ] {
            let judged = judge(&stdout, RECEIVED);
            assert_eq!(judged, Ok(week_read_at(WEEK_PERCENT)), "{stdout}");
        }
        let alone = judge(&with_method, RECEIVED);
        assert_eq!(alone, Err(Reason::CliAnswerUnrecognised));
    }

    #[test]
    fn a_notification_whose_params_hold_the_reads_id_is_not_the_answer() {
        let echoed = notification(json!({"id": "upstroke-windows-read"}));
        assert!(holds_marker(&echoed), "{echoed}");
        let status = notification(json!({"status": "ready"}));
        assert!(!holds_marker(&status), "{status}");
        let answer = read_answer(week_limits(WEEK_PERCENT), None);
        assert!(holds_marker(&answer), "{answer}");
        let stdout = stdout_of(&[&echoed, &answer]);
        assert_eq!(judge(&stdout, RECEIVED), Ok(week_read_at(WEEK_PERCENT)));
    }

    #[test]
    fn an_error_response_reports_windows_unavailable_and_keeps_none_of_its_text() {
        let error = r#""error":{"code":-32603,"message":"QX7 SECRET TEXT"}"#;
        let result_object = json!({"rateLimits": week_limits(WEEK_PERCENT)});
        let result = format!("\"result\":{result_object}");
        let read = judge(&read_reply(&[&result]), RECEIVED);
        assert_eq!(read, Ok(week_read_at(WEEK_PERCENT)));
        let unavailable = Err(Reason::CliReportsWindowsUnavailable);
        for stdout in [
            read_reply(&[error]),
            read_reply(&[error, r#""result":null"#]),
        ] {
            assert!(stdout.contains("QX7 SECRET TEXT"), "{stdout}");
            let judged = judge(&stdout, RECEIVED);
            assert_eq!(judged, unavailable, "{stdout}");
            let text = format!("{judged:?}");
            assert!(!text.contains("QX7"), "{text}");
        }
        for stdout in [
            read_reply(&[error, &result]),
            read_reply(&[]),
            read_reply(&[r#""result":null"#, r#""error":null"#]),
            read_reply(&[r#""error":null"#]),
            read_reply(&[r#""error":"QX7 SECRET TEXT""#]),
            read_reply(&[r#""result":[]"#]),
            read_reply(&[r#""result":7"#]),
        ] {
            let judged = judge(&stdout, RECEIVED);
            assert_eq!(judged, Err(Reason::CliAnswerUnrecognised), "{stdout}");
            let text = format!("{judged:?}");
            assert!(!text.contains("QX7"), "{text}");
        }
    }

    #[test]
    fn a_line_that_is_not_one_json_object_or_repeats_a_member_voids_the_read() {
        let answer = read_answer(week_limits(WEEK_PERCENT), None);
        assert_eq!(judge(&answer, RECEIVED), Ok(week_read_at(WEEK_PERCENT)));
        for bad in [
            "codex app-server: listening on standard input",
            r#"[{"method":"initialized"}]"#,
            r#"{"id":"x","id":"y"}"#,
            r#"{"id":"x","id":"x"}"#,
        ] {
            let bad_line = format!("{bad}\n");
            let stdout = stdout_of(&[&bad_line, &answer]);
            let judged = judge(&stdout, RECEIVED);
            assert_eq!(judged, Err(Reason::CliAnswerUnrecognised), "{bad}");
        }
    }

    #[test]
    fn output_with_the_replacement_character_or_no_final_line_feed_is_no_answer() {
        let with_plan = |plan: &str| {
            let primary = week_window(WEEK_PERCENT);
            let limits = json!({"primary": primary, "secondary": null, "planType": plan});
            read_answer(limits, None)
        };
        let answer = with_plan("plus");
        assert_eq!(judge(&answer, RECEIVED), Ok(week_read_at(WEEK_PERCENT)));
        let unended = answer
            .strip_suffix('\n')
            .expect("the answer ends in a line feed");
        let replaced = with_plan("pl\u{fffd}s");
        assert!(replaced.contains(char::REPLACEMENT_CHARACTER), "{replaced}");
        for stdout in [unended, replaced.as_str()] {
            let judged = judge(stdout, RECEIVED);
            assert_eq!(judged, Err(Reason::CliAnswerUnrecognised), "{stdout}");
        }
    }

    #[test]
    fn the_initialize_id_does_not_hold_the_reads_id() {
        let mut lines = REQUEST.lines();
        let (Some(initialize), Some(initialized), Some(read), None) =
            (lines.next(), lines.next(), lines.next(), lines.next())
        else {
            panic!("the request is not three lines: {REQUEST}");
        };
        let id_of = |text: &str| {
            let value = serde_json::from_str::<Value>(text).expect("each request line is JSON");
            value.get("id").and_then(Value::as_str).map(String::from)
        };
        let hello = id_of(initialize).expect("the initialize request has an id");
        assert_eq!(hello, INITIALIZE_ID);
        assert_eq!(id_of(initialized), None);
        let read_id = id_of(read).expect("the read has an id");
        assert_eq!(read_id, READ_ID);
        for earlier in [initialize, initialized] {
            assert!(!holds_marker(earlier), "{earlier}");
            assert!(!earlier.contains("upstroke-windows-read"), "{earlier}");
        }
        assert!(holds_marker(read), "{read}");
        assert!(!hello.contains(read_id.as_str()), "{hello} holds {read_id}");
        assert!(!read_id.contains(hello.as_str()), "{read_id} holds {hello}");
    }
}
