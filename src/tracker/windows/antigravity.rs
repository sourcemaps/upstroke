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
mod tests {
    use super::*;

    const RECEIVED: u64 = 1_797_379_200; // 2026-12-16T00:00:00Z
    const FIVE_HOUR_RESET: &str = "\"2026-12-16T05:00:00Z\"";
    const FIVE_HOUR_RESET_UNIX: u64 = 1_797_397_200;
    const WEEKLY_RESET: &str = "\"2026-12-23T00:00:00Z\"";
    const WEEKLY_RESET_UNIX: u64 = 1_797_984_000;
    const LIVE_RECEIVED: u64 = 1_797_364_800; // 2026-12-15T20:00:00Z
    const LIVE_FIVE_HOUR_RESET_UNIX: u64 = 1_797_377_381; // 2026-12-15T23:29:41Z
    const LIVE_WEEKLY_RESET_UNIX: u64 = 1_797_820_181; // 2026-12-21T02:29:41Z
    const LIVE_THIRD_PARTY_WEEKLY_RESET_UNIX: u64 = 1_797_613_566; // 2026-12-18T17:06:06Z

    // Reconstructed from the 2026-12-15 `agy 1.5.31 usage --json` record. The top-level keys,
    // status and zero counters, group names and order, bucket IDs and order, `remaining_fraction`
    // values, and `reset_time` timestamps (including its absence on `3p-5h`) match the recorded
    // answer verbatim; display strings (`response`, `description`) and `usage` token field names
    // are sanitized placeholders.
    const LIVE_COMPACT: &str = concat!(
        r#"{"status":"SUCCESS","conversation_id":"","duration_seconds":0,"num_turns":0,"#,
        r#""response":"","usage":{"input_tokens":0,"output_tokens":0},"#,
        r#""command":{"name":"usage","data":{"description":"Account quota usage","groups":["#,
        r#"{"name":"Gemini Models","buckets":["#,
        r#"{"id":"gemini-weekly","window":"weekly","description":"Weekly Gemini quota","#,
        r#""remaining_fraction":0.3874211609363556,"reset_time":"2026-12-21T02:29:41Z"},"#,
        r#"{"id":"gemini-5h","window":"5h","description":"5-hour Gemini quota","#,
        r#""remaining_fraction":0.7739789485931396,"reset_time":"2026-12-15T23:29:41Z"}"#,
        r#"]},"#,
        r#"{"name":"Claude and GPT models","buckets":["#,
        r#"{"id":"3p-weekly","window":"weekly","description":"Weekly third-party quota","#,
        r#""remaining_fraction":1,"reset_time":"2026-12-18T17:06:06Z"},"#,
        r#"{"id":"3p-5h","window":"5h","description":"5-hour third-party quota","#,
        r#""remaining_fraction":1}"#,
        r#"]}]}}}"#,
        "\n",
    );

    fn bucket(
        id: &str,
        window: &str,
        remaining_fraction: &str,
        reset_time: Option<&str>,
    ) -> String {
        match reset_time {
            Some(reset) => format!(
                r#"{{"id":"{id}","window":"{window}","remaining_fraction":{remaining_fraction},"reset_time":{reset}}}"#
            ),
            None => format!(
                r#"{{"id":"{id}","window":"{window}","remaining_fraction":{remaining_fraction}}}"#
            ),
        }
    }

    fn group(name: &str, buckets: &[&str]) -> String {
        format!(r#"{{"name":"{name}","buckets":[{}]}}"#, buckets.join(","))
    }

    fn envelope(groups: &[&str]) -> String {
        format!(
            r#"{{"status":"SUCCESS","command":{{"name":"usage","data":{{"groups":[{}]}}}}}}"#,
            groups.join(",")
        ) + "\n"
    }

    fn swap_once(text: &str, from: &str, to: &str) -> String {
        assert_eq!(text.matches(from).count(), 1, "{from} in {text}");
        text.replace(from, to)
    }

    fn read_int(used_percent: u64, resets_at: Option<u64>) -> WindowState {
        WindowState::Read {
            used_percent: Number::from(used_percent),
            resets_at,
        }
    }

    fn read_number(text: &str, resets_at: Option<u64>) -> WindowState {
        let used_percent =
            serde_json::from_str::<Number>(text).expect("expected text is a JSON number");
        WindowState::Read {
            used_percent,
            resets_at,
        }
    }

    fn judged_windows(five_hour: WindowState, week: WindowState) -> Judged {
        Judged {
            windows: Windows { five_hour, week },
            model_windows: ModelWindows::Absent,
        }
    }

    fn third_party_windows(five_hour: WindowState, week: WindowState) -> ModelWindows {
        ModelWindows::Read(vec![
            Window {
                period: WindowPeriod::FiveHour,
                model: Model::ThirdParty,
                state: five_hour,
            },
            Window {
                period: WindowPeriod::Week,
                model: Model::ThirdParty,
                state: week,
            },
        ])
    }

    fn assert_used_percent_json<'a>(
        state: &'a WindowState,
        expected_json: &str,
        context: &str,
    ) -> &'a Number {
        let WindowState::Read { used_percent, .. } = state else {
            panic!("expected WindowState::Read for {context}, got {state:?}");
        };
        let serialized =
            serde_json::to_string(used_percent).expect("serde_json::Number serializes as JSON");
        assert_eq!(serialized, expected_json, "serialized JSON for {context}");
        assert_eq!(
            used_percent.to_string(),
            expected_json,
            "Display text for {context}"
        );
        used_percent
    }

    #[test]
    fn live_agy_1_5_31_compact_and_pretty_envelopes_parse_gemini_and_third_party_windows() {
        assert!(LIVE_COMPACT.ends_with('\n'));
        assert_eq!(LIVE_COMPACT.lines().count(), 1);
        let parsed: Value =
            serde_json::from_str(LIVE_COMPACT).expect("live agy 1.5.31 fixture is valid JSON");
        let pretty = format!(
            "{}\n",
            serde_json::to_string_pretty(&parsed).expect("live fixture pretty-prints")
        );
        assert!(pretty.lines().count() > 1, "{pretty}");
        let compact_without_newline = LIVE_COMPACT
            .strip_suffix('\n')
            .expect("live fixture ends in a line feed");

        let expected_model_windows = third_party_windows(
            read_int(0, None),
            read_int(0, Some(LIVE_THIRD_PARTY_WEEKLY_RESET_UNIX)),
        );
        let expected = Judged {
            windows: Windows {
                five_hour: read_number("22.6", Some(LIVE_FIVE_HOUR_RESET_UNIX)),
                week: read_number("61.26", Some(LIVE_WEEKLY_RESET_UNIX)),
            },
            model_windows: expected_model_windows.clone(),
        };
        for (label, stdout) in [
            ("compact with newline", LIVE_COMPACT),
            ("compact without newline", compact_without_newline),
            ("pretty multi-line", pretty.as_str()),
        ] {
            let judged = judge(stdout, LIVE_RECEIVED).expect(label);
            assert_eq!(judged, expected, "{label}");
            assert_eq!(judged.model_windows, expected_model_windows, "{label}");
            let five_hour_number =
                assert_used_percent_json(&judged.windows.five_hour, "22.6", label);
            assert_eq!(five_hour_number.as_u64(), None, "{label}");
            let week_number = assert_used_percent_json(&judged.windows.week, "61.26", label);
            assert_eq!(week_number.as_u64(), None, "{label}");
            let ModelWindows::Read(listed) = &judged.model_windows else {
                panic!("expected ModelWindows::Read for {label}, got {judged:?}");
            };
            let first = listed.first().expect("3p five_hour row");
            let second = listed.get(1).expect("3p week row");
            let three_p_5h = assert_used_percent_json(&first.state, "0", label);
            assert_eq!(three_p_5h.as_u64(), Some(0), "{label}");
            let three_p_week = assert_used_percent_json(&second.state, "0", label);
            assert_eq!(three_p_week.as_u64(), Some(0), "{label}");
        }
    }

    #[test]
    fn unknown_sibling_keys_and_odd_non_gemini_groups_are_ignored_cleanly() {
        let five_hour = bucket("gemini-5h", "5h", "0.7", Some(FIVE_HOUR_RESET));
        let weekly = bucket("gemini-weekly", "weekly", "0.6525", Some(WEEKLY_RESET));
        let baseline = envelope(&[&group("Gemini models", &[&five_hour, &weekly])]);
        let expected = judge(&baseline, RECEIVED).expect("minimal Gemini envelope parses");

        let odd_before = concat!(
            r#"{"name":"Claude and GPT models","extra_group":true,"#,
            r#""buckets":["#,
            r#"{"id":"3p-daily","window":"daily","remaining_fraction":-99.5,"reset_time":"soon"},"#,
            r#"{"id":"3p-dup-a","window":"5h","remaining_fraction":"bad","reset_time":12345},"#,
            r#"{"id":"3p-dup-b","window":"5h","remaining_fraction":null},"#,
            r#"null"#,
            r#"]}"#,
        );
        let gemini_with_extras = concat!(
            r#"{"name":"Gemini models","description":"Gemini quota family","extra_group":{"k":1},"#,
            r#""buckets":["#,
            r#"{"id":"gemini-5h","window":"5h","description":"5h rolling","model_ids":["gemini"],"#,
            r#""extra_bucket":null,"remaining_fraction":0.7,"reset_time":"2026-12-16T05:00:00Z"},"#,
            r#"{"id":"gemini-weekly","window":"weekly","description":"weekly rolling","#,
            r#""extra_bucket":[1,2],"remaining_fraction":0.6525,"reset_time":"2026-12-23T00:00:00Z"}"#,
            r#"]}"#,
        );
        let odd_missing_buckets = r#"{"name":"Experimental models","tier":"preview"}"#;
        let odd_non_array_buckets = r#"{"name":"Legacy models","buckets":"not-an-array"}"#;
        let odd_unnamed_empty = r#"{"buckets":[]}"#;

        let wrap_augmented = |groups: &[&str]| {
            format!(
                concat!(
                    r#"{{"status":"SUCCESS","usage":{{"input_tokens":12,"output_tokens":34}},"#,
                    r#""as_of":"2020-01-01T00:00:00Z","extra_root":{{"nested":[1,null]}},"#,
                    r#""command":{{"name":"usage","description":"Quota usage","version":"1.5.31","#,
                    r#""extra_command":true,"data":{{"description":"Account quota","#,
                    r#""account_tier":"pro","extra_data":[1,"x"],"groups":[{}]}}}}}}"#,
                    "\n",
                ),
                groups.join(","),
            )
        };

        let unrelated_only = wrap_augmented(&[
            gemini_with_extras,
            odd_missing_buckets,
            odd_non_array_buckets,
            odd_unnamed_empty,
        ]);
        let judged = judge(&unrelated_only, RECEIVED)
            .expect("unknown sibling keys and unrelated non-Gemini groups are ignored");
        assert_eq!(judged, expected);
        assert_eq!(judged.model_windows, ModelWindows::Absent);

        let with_malformed_3p = wrap_augmented(&[
            odd_before,
            gemini_with_extras,
            odd_missing_buckets,
            odd_non_array_buckets,
            odd_unnamed_empty,
        ]);
        let judged_malformed = judge(&with_malformed_3p, RECEIVED)
            .expect("malformed third-party group does not void valid primary Gemini windows");
        assert_eq!(judged_malformed.windows, expected.windows);
        assert_eq!(judged_malformed.model_windows, ModelWindows::Unreadable);
    }

    #[test]
    fn remaining_fraction_converts_to_exact_hundredths_of_a_percent() {
        let cases = [
            ("0.9980140924453735", "0.2"),
            ("0.9920561909675598", "0.79"),
            ("0.3874211609363556", "61.26"),
            ("0.7739789485931396", "22.6"),
            ("0.99994", "0.01"),
            ("0.00006", "99.99"),
        ];
        for (fraction, expected_json) in cases {
            let five_hour = bucket("gemini-5h", "5h", fraction, Some(FIVE_HOUR_RESET));
            let stdout = envelope(&[&group("Gemini models", &[&five_hour])]);
            let judged = judge(&stdout, RECEIVED)
                .unwrap_or_else(|reason| panic!("{fraction} failed with {reason:?}"));
            assert_eq!(judged.windows.week, WindowState::Absent, "{fraction}");
            assert_eq!(judged.model_windows, ModelWindows::Absent, "{fraction}");
            let number =
                assert_used_percent_json(&judged.windows.five_hour, expected_json, fraction);
            assert_eq!(
                number.as_u64(),
                None,
                "{fraction} must serialize as decimal"
            );
            assert_eq!(
                judged.windows.five_hour,
                read_number(expected_json, Some(FIVE_HOUR_RESET_UNIX)),
                "{fraction}"
            );
        }
    }

    #[test]
    fn whole_percent_edges_emit_json_integers_without_floating_point_noise() {
        let cases = [
            ("1", 0_u64, "0"),
            ("1.0", 0_u64, "0"),
            ("0", 100_u64, "100"),
            ("0.0", 100_u64, "100"),
            ("0.7", 30_u64, "30"),
            ("0.99999", 0_u64, "0"),
            ("0.00001", 100_u64, "100"),
        ];
        for (fraction, expected_int, expected_json) in cases {
            let five_hour = bucket("gemini-5h", "5h", fraction, None);
            let stdout = envelope(&[&group("Gemini models", &[&five_hour])]);
            let judged = judge(&stdout, RECEIVED)
                .unwrap_or_else(|reason| panic!("{fraction} failed with {reason:?}"));
            let number =
                assert_used_percent_json(&judged.windows.five_hour, expected_json, fraction);
            assert_eq!(
                number.as_u64(),
                Some(expected_int),
                "{fraction} must produce JSON integer {expected_int}"
            );
            assert!(
                !number.to_string().contains('.'),
                "{fraction} produced decimal text {number}"
            );
            assert_eq!(
                judged,
                judged_windows(read_int(expected_int, None), WindowState::Absent),
                "{fraction}"
            );
        }
    }

    #[test]
    fn invalid_or_missing_remaining_fraction_marks_only_that_window_unreadable() {
        let healthy_5h = bucket("gemini-5h", "5h", "0.7", Some(FIVE_HOUR_RESET));
        let healthy_weekly = bucket("gemini-weekly", "weekly", "0.7", Some(WEEKLY_RESET));
        let expected_healthy_5h = read_int(30, Some(FIVE_HOUR_RESET_UNIX));
        let expected_healthy_weekly = read_int(30, Some(WEEKLY_RESET_UNIX));

        let invalid_values = [
            "-0", "-0.0", "-0.01", "1.01", "null", "\"0.5\"", "true", "[]", "{}",
        ];
        for invalid in invalid_values {
            let bad_5h = bucket("gemini-5h", "5h", invalid, Some(FIVE_HOUR_RESET));
            if invalid == "-0" {
                assert!(
                    bad_5h.contains(r#""remaining_fraction":-0,"#),
                    "literal -0 must be preserved: {bad_5h}"
                );
            }
            let stdout_bad_5h = envelope(&[&group("Gemini models", &[&bad_5h, &healthy_weekly])]);
            assert_eq!(
                judge(&stdout_bad_5h, RECEIVED),
                Ok(judged_windows(
                    WindowState::Unreadable,
                    expected_healthy_weekly.clone(),
                )),
                "bad 5h remaining_fraction={invalid}"
            );

            let bad_weekly = bucket("gemini-weekly", "weekly", invalid, Some(WEEKLY_RESET));
            if invalid == "-0" {
                assert!(
                    bad_weekly.contains(r#""remaining_fraction":-0,"#),
                    "literal -0 must be preserved: {bad_weekly}"
                );
            }
            let stdout_bad_weekly =
                envelope(&[&group("Gemini models", &[&healthy_5h, &bad_weekly])]);
            assert_eq!(
                judge(&stdout_bad_weekly, RECEIVED),
                Ok(judged_windows(
                    expected_healthy_5h.clone(),
                    WindowState::Unreadable,
                )),
                "bad weekly remaining_fraction={invalid}"
            );
        }

        let missing_5h = r#"{"id":"gemini-5h","window":"5h","reset_time":"2026-12-16T05:00:00Z"}"#;
        let stdout_missing_5h =
            envelope(&[&group("Gemini models", &[missing_5h, &healthy_weekly])]);
        assert_eq!(
            judge(&stdout_missing_5h, RECEIVED),
            Ok(judged_windows(
                WindowState::Unreadable,
                expected_healthy_weekly,
            )),
            "missing 5h remaining_fraction"
        );

        let missing_weekly =
            r#"{"id":"gemini-weekly","window":"weekly","reset_time":"2026-12-23T00:00:00Z"}"#;
        let stdout_missing_weekly =
            envelope(&[&group("Gemini models", &[&healthy_5h, missing_weekly])]);
        assert_eq!(
            judge(&stdout_missing_weekly, RECEIVED),
            Ok(judged_windows(expected_healthy_5h, WindowState::Unreadable)),
            "missing weekly remaining_fraction"
        );
    }

    #[test]
    fn unrepresentable_float_anywhere_in_document_voids_the_whole_read() {
        assert!(judge(LIVE_COMPACT, LIVE_RECEIVED).is_ok());
        for extreme in ["1e400", "-1e400"] {
            let in_gemini_fraction = swap_once(
                LIVE_COMPACT,
                r#""remaining_fraction":0.7739789485931396"#,
                &format!(r#""remaining_fraction":{extreme}"#),
            );
            let in_gemini_extra = swap_once(
                LIVE_COMPACT,
                r#""description":"5-hour Gemini quota""#,
                &format!(r#""description":"5-hour Gemini quota","overflow":{extreme}"#),
            );
            let in_3p_group = swap_once(
                LIVE_COMPACT,
                r#""description":"5-hour third-party quota","remaining_fraction":1"#,
                &format!(
                    r#""description":"5-hour third-party quota","remaining_fraction":{extreme}"#
                ),
            );
            let in_top_level_usage = swap_once(
                LIVE_COMPACT,
                r#""input_tokens":0"#,
                &format!(r#""input_tokens":{extreme}"#),
            );
            for (label, stdout) in [
                ("gemini bucket remaining_fraction", in_gemini_fraction),
                ("gemini bucket unread field", in_gemini_extra),
                ("3p group", in_3p_group),
                ("top-level usage", in_top_level_usage),
            ] {
                assert_eq!(
                    judge(&stdout, LIVE_RECEIVED),
                    Err(Reason::CliAnswerUnrecognised),
                    "{extreme} in {label}"
                );
            }
        }
    }

    #[test]
    fn replacement_character_anywhere_in_stdout_voids_the_read() {
        assert!(judge(LIVE_COMPACT, LIVE_RECEIVED).is_ok());
        let cases = [
            (
                "top-level field",
                swap_once(
                    LIVE_COMPACT,
                    r#""status":"SUCCESS","#,
                    "\"status\":\"SUCCESS\",\"note\":\"a\u{fffd}b\",",
                ),
            ),
            (
                "command.data.description",
                swap_once(
                    LIVE_COMPACT,
                    r#""Account quota usage""#,
                    "\"Account \u{fffd} usage\"",
                ),
            ),
            (
                "gemini bucket description",
                swap_once(
                    LIVE_COMPACT,
                    r#""5-hour Gemini quota""#,
                    "\"5-hour \u{fffd} quota\"",
                ),
            ),
            (
                "3p group name",
                swap_once(
                    LIVE_COMPACT,
                    r#""Claude and GPT models""#,
                    "\"Claude and \u{fffd} models\"",
                ),
            ),
            (
                "error status envelope",
                String::from("{\"status\":\"ERROR\",\"message\":\"bad \u{fffd} utf8\"}\n"),
            ),
        ];
        for (label, stdout) in cases {
            assert!(
                stdout.contains(char::REPLACEMENT_CHARACTER),
                "{label} must contain U+FFFD"
            );
            assert_eq!(
                judge(&stdout, LIVE_RECEIVED),
                Err(Reason::CliAnswerUnrecognised),
                "{label}"
            );
        }
    }

    #[test]
    fn duplicate_keys_at_any_depth_void_the_read() {
        assert!(judge(LIVE_COMPACT, LIVE_RECEIVED).is_ok());
        let cases = [
            (
                "root duplicate status (same value)",
                swap_once(
                    LIVE_COMPACT,
                    r#"{"status":"SUCCESS","#,
                    r#"{"status":"SUCCESS","status":"SUCCESS","#,
                ),
            ),
            (
                "root duplicate status (different value)",
                swap_once(
                    LIVE_COMPACT,
                    r#"{"status":"SUCCESS","#,
                    r#"{"status":"ERROR","status":"SUCCESS","#,
                ),
            ),
            (
                "root duplicate unread key",
                swap_once(
                    LIVE_COMPACT,
                    r#""usage":{"input_tokens":0,"output_tokens":0}"#,
                    r#""usage":{"input_tokens":0,"output_tokens":0},"usage":{}"#,
                ),
            ),
            (
                "command duplicate name",
                swap_once(
                    LIVE_COMPACT,
                    r#""name":"usage","#,
                    r#""name":"usage","name":"usage","#,
                ),
            ),
            (
                "command.data duplicate description",
                swap_once(
                    LIVE_COMPACT,
                    r#""description":"Account quota usage","#,
                    r#""description":"Account quota usage","description":"Again","#,
                ),
            ),
            (
                "gemini group duplicate name",
                swap_once(
                    LIVE_COMPACT,
                    r#""name":"Gemini Models","#,
                    r#""name":"Gemini Models","name":"Gemini Models","#,
                ),
            ),
            (
                "3p group duplicate name",
                swap_once(
                    LIVE_COMPACT,
                    r#""name":"Claude and GPT models","#,
                    r#""name":"Claude and GPT models","name":"Other","#,
                ),
            ),
            (
                "gemini bucket duplicate remaining_fraction",
                swap_once(
                    LIVE_COMPACT,
                    r#""remaining_fraction":0.7739789485931396,"#,
                    r#""remaining_fraction":0.7739789485931396,"remaining_fraction":0.5,"#,
                ),
            ),
            (
                "3p bucket duplicate id",
                swap_once(
                    LIVE_COMPACT,
                    r#""id":"3p-5h","#,
                    r#""id":"3p-5h","id":"3p-5h","#,
                ),
            ),
        ];
        for (label, stdout) in cases {
            assert_eq!(
                judge(&stdout, LIVE_RECEIVED),
                Err(Reason::CliAnswerUnrecognised),
                "{label}"
            );
        }
    }

    #[test]
    fn non_object_roots_empty_stdout_and_trailing_tokens_void_the_read() {
        assert!(judge(LIVE_COMPACT, LIVE_RECEIVED).is_ok());
        let trimmed = LIVE_COMPACT
            .strip_suffix('\n')
            .expect("live fixture ends in a line feed");
        let cases = [
            String::from("[]"),
            String::from("[]\n"),
            String::from("\"ok\""),
            String::from("\"ok\"\n"),
            String::from("42"),
            String::from("42\n"),
            String::from("true"),
            String::from("false"),
            String::from("null"),
            String::from(""),
            String::from("   \n"),
            String::from("not json\n"),
            format!("{trimmed} trailing\n"),
            format!("{trimmed} 1\n"),
            format!("{trimmed}{{}}\n"),
            format!("{LIVE_COMPACT}{LIVE_COMPACT}"),
            format!("{trimmed}{trimmed}"),
            format!("{LIVE_COMPACT}extra"),
        ];
        for stdout in cases {
            assert_eq!(
                judge(&stdout, LIVE_RECEIVED),
                Err(Reason::CliAnswerUnrecognised),
                "{stdout:?}"
            );
        }
    }

    #[test]
    fn missing_or_malformed_envelope_structure_voids_the_read() {
        let five_hour = bucket("gemini-5h", "5h", "0.7", Some(FIVE_HOUR_RESET));
        let gemini = group("Gemini models", &[&five_hour]);
        let valid = envelope(&[&gemini]);
        assert!(judge(&valid, RECEIVED).is_ok());

        let mut cases: Vec<(&str, String)> = vec![
            ("empty root object", String::from("{}\n")),
            (
                "missing status with valid command",
                swap_once(&valid, r#""status":"SUCCESS","#, ""),
            ),
            (
                "missing command",
                String::from("{\"status\":\"SUCCESS\"}\n"),
            ),
            (
                "missing command.name",
                swap_once(&valid, r#""name":"usage","#, ""),
            ),
            (
                "missing command.data",
                String::from("{\"status\":\"SUCCESS\",\"command\":{\"name\":\"usage\"}}\n"),
            ),
            (
                "missing command.data.groups",
                String::from(
                    "{\"status\":\"SUCCESS\",\"command\":{\"name\":\"usage\",\"data\":{}}}\n",
                ),
            ),
        ];

        for bad_status in ["null", "1", "true", "false", "[]", "{}"] {
            cases.push((
                "non-string status",
                swap_once(
                    &valid,
                    r#""status":"SUCCESS""#,
                    &format!(r#""status":{bad_status}"#),
                ),
            ));
        }
        for bad_command in ["null", "[]", "\"usage\"", "42", "true"] {
            cases.push((
                "non-object command",
                format!("{{\"status\":\"SUCCESS\",\"command\":{bad_command}}}\n"),
            ));
        }
        for bad_name in [
            "\"status\"",
            "\"USAGE\"",
            "\"\"",
            "\"usage \"",
            "null",
            "1",
            "true",
            "[]",
            "{}",
        ] {
            cases.push((
                "wrong or non-string command.name",
                swap_once(
                    &valid,
                    r#""name":"usage""#,
                    &format!(r#""name":{bad_name}"#),
                ),
            ));
        }
        for bad_data in ["null", "[]", "\"data\"", "1", "true"] {
            cases.push((
                "non-object command.data",
                format!(
                    "{{\"status\":\"SUCCESS\",\"command\":{{\"name\":\"usage\",\"data\":{bad_data}}}}}\n"
                ),
            ));
        }
        for bad_groups in ["null", "{}", "\"groups\"", "1", "true"] {
            cases.push((
                "non-array groups",
                format!(
                    "{{\"status\":\"SUCCESS\",\"command\":{{\"name\":\"usage\",\"data\":{{\"groups\":{bad_groups}}}}}}}\n"
                ),
            ));
        }
        for bad_entry in ["null", "[]", "\"Gemini models\"", "42", "true"] {
            cases.push(("non-object group entry alone", envelope(&[bad_entry])));
            cases.push((
                "non-object group entry before gemini",
                envelope(&[bad_entry, &gemini]),
            ));
            cases.push((
                "non-object group entry after gemini",
                envelope(&[&gemini, bad_entry]),
            ));
        }

        for (label, stdout) in cases {
            assert_eq!(
                judge(&stdout, RECEIVED),
                Err(Reason::CliAnswerUnrecognised),
                "{label}: {stdout}"
            );
        }
    }

    #[test]
    fn non_success_string_status_reports_windows_unavailable_without_retaining_error_text() {
        const SENTINEL: &str = "QX7-ANTIGRAVITY-SECRET-DIAGNOSTIC";
        assert!(judge(LIVE_COMPACT, LIVE_RECEIVED).is_ok());

        for status in ["ERROR", "FAILED", "UNAVAILABLE", "success", ""] {
            let without_command =
                format!("{{\"status\":\"{status}\",\"error\":{{\"message\":\"{SENTINEL}\"}}}}\n");
            let with_valid_command = swap_once(
                LIVE_COMPACT,
                r#""status":"SUCCESS""#,
                &format!(r#""status":"{status}","message":"{SENTINEL}""#),
            );
            let with_null_command = format!(
                "{{\"status\":\"{status}\",\"message\":\"{SENTINEL}\",\"command\":null}}\n"
            );
            for (shape, stdout) in [
                ("without command", without_command),
                ("with valid command", with_valid_command),
                ("with null command", with_null_command),
            ] {
                assert!(stdout.contains(SENTINEL), "{status} ({shape})");
                let judged = judge(&stdout, LIVE_RECEIVED);
                assert_eq!(
                    judged,
                    Err(Reason::CliReportsWindowsUnavailable),
                    "{status} ({shape})"
                );
                let debug = format!("{judged:?}");
                assert!(!debug.contains("QX7"), "{status} ({shape}): {debug}");
                assert!(!debug.contains(SENTINEL), "{status} ({shape}): {debug}");
            }
        }
    }

    #[test]
    fn zero_or_multiple_gemini_groups_void_the_read() {
        let three_p = group(
            "Claude and GPT models",
            &[
                &bucket("3p-5h", "5h", "1", None),
                &bucket("3p-weekly", "weekly", "1", None),
            ],
        );
        let gemini_named_only = group(
            "Gemini models",
            &[&bucket("slot-5h", "5h", "0.7", Some(FIVE_HOUR_RESET))],
        );
        let gemini_named_second = group(
            "Gemini Pro",
            &[&bucket("slot-weekly", "weekly", "0.5", Some(WEEKLY_RESET))],
        );
        let gemini_named_empty = group("GEMINI", &[]);
        let gemini_by_ids_a = group(
            "Primary Models",
            &[&bucket("gemini-5h", "5h", "0.7", Some(FIVE_HOUR_RESET))],
        );
        let gemini_by_ids_b = group(
            "Secondary Models",
            &[&bucket(
                "gemini-weekly",
                "weekly",
                "0.5",
                Some(WEEKLY_RESET),
            )],
        );
        let short_prefix = group(
            "gemin",
            &[&bucket("slot-5h", "5h", "0.7", Some(FIVE_HOUR_RESET))],
        );
        let multibyte_at_six = group(
            "gemin\u{00e9}",
            &[&bucket("slot-5h", "5h", "0.7", Some(FIVE_HOUR_RESET))],
        );
        let non_prefix = group(
            "My Gemini Models",
            &[&bucket("slot-5h", "5h", "0.7", Some(FIVE_HOUR_RESET))],
        );

        let cases = [
            ("empty groups", envelope(&[])),
            ("only 3p group", envelope(&[&three_p])),
            ("5-char prefix gemin", envelope(&[&short_prefix])),
            (
                "multibyte char spanning byte 6",
                envelope(&[&multibyte_at_six]),
            ),
            ("gemini not at prefix", envelope(&[&non_prefix])),
            (
                "two by name",
                envelope(&[&gemini_named_only, &gemini_named_second]),
            ),
            (
                "two by name with second empty",
                envelope(&[&gemini_named_only, &gemini_named_empty]),
            ),
            (
                "one by name then one by gemini- bucket IDs",
                envelope(&[&gemini_named_only, &gemini_by_ids_a]),
            ),
            (
                "one by gemini- bucket IDs then one by name",
                envelope(&[&gemini_by_ids_a, &gemini_named_only]),
            ),
            (
                "two by gemini- bucket IDs",
                envelope(&[&gemini_by_ids_a, &gemini_by_ids_b]),
            ),
            (
                "three gemini groups",
                envelope(&[&gemini_named_only, &gemini_named_second, &gemini_by_ids_a]),
            ),
        ];
        for (label, stdout) in cases {
            assert_eq!(
                judge(&stdout, RECEIVED),
                Err(Reason::CliAnswerUnrecognised),
                "{label}"
            );
        }
    }

    #[test]
    fn gemini_group_matches_ascii_case_insensitive_name_prefix_without_gemini_bucket_ids() {
        let five_hour = bucket("slot-5h", "5h", "0.7", Some(FIVE_HOUR_RESET));
        let weekly = bucket("slot-weekly", "weekly", "0.5", Some(WEEKLY_RESET));
        let three_p = group(
            "Claude and GPT models",
            &[&bucket("3p-5h", "5h", "1", None)],
        );
        let expected = Judged {
            windows: Windows {
                five_hour: read_int(30, Some(FIVE_HOUR_RESET_UNIX)),
                week: read_int(50, Some(WEEKLY_RESET_UNIX)),
            },
            model_windows: third_party_windows(read_int(0, None), WindowState::Absent),
        };

        for name in [
            "Gemini models",
            "GEMINI Models",
            "gemini",
            "GeMiNi",
            "gemini-pro",
        ] {
            let stdout = envelope(&[&three_p, &group(name, &[&five_hour, &weekly])]);
            assert_eq!(judge(&stdout, RECEIVED), Ok(expected.clone()), "{name}");
        }
    }

    #[test]
    fn bucket_id_fallback_requires_non_empty_buckets_all_prefixed_with_gemini_dash() {
        let gemini_5h = bucket("gemini-5h", "5h", "0.7", Some(FIVE_HOUR_RESET));
        let gemini_weekly = bucket("gemini-weekly", "weekly", "0.5", Some(WEEKLY_RESET));
        let three_p = group(
            "Claude and GPT models",
            &[&bucket("3p-5h", "5h", "1", None)],
        );

        let primary_both = envelope(&[
            &three_p,
            &group("Primary Models", &[&gemini_5h, &gemini_weekly]),
        ]);
        assert_eq!(
            judge(&primary_both, RECEIVED),
            Ok(Judged {
                windows: Windows {
                    five_hour: read_int(30, Some(FIVE_HOUR_RESET_UNIX)),
                    week: read_int(50, Some(WEEKLY_RESET_UNIX)),
                },
                model_windows: third_party_windows(read_int(0, None), WindowState::Absent),
            })
        );

        let primary_one = envelope(&[&group("Primary Models", &[&gemini_5h])]);
        let expected_5h_only = judged_windows(
            read_int(30, Some(FIVE_HOUR_RESET_UNIX)),
            WindowState::Absent,
        );
        assert_eq!(judge(&primary_one, RECEIVED), Ok(expected_5h_only.clone()));

        let missing_name = envelope(&[&format!(r#"{{"buckets":[{gemini_5h}]}}"#)]);
        assert_eq!(judge(&missing_name, RECEIVED), Ok(expected_5h_only.clone()));

        let null_name = envelope(&[&format!(r#"{{"name":null,"buckets":[{gemini_5h}]}}"#)]);
        assert_eq!(judge(&null_name, RECEIVED), Ok(expected_5h_only));

        let other_weekly = bucket("other-weekly", "weekly", "0.5", Some(WEEKLY_RESET));
        let missing_id =
            r#"{"window":"weekly","remaining_fraction":0.5,"reset_time":"2026-12-23T00:00:00Z"}"#;
        let numeric_id = r#"{"id":42,"window":"weekly","remaining_fraction":0.5}"#;
        let null_id = r#"{"id":null,"window":"weekly","remaining_fraction":0.5}"#;
        let no_dash_id = bucket("gemini", "5h", "0.7", Some(FIVE_HOUR_RESET));
        let uppercase_id = bucket("GEMINI-5h", "5h", "0.7", Some(FIVE_HOUR_RESET));
        let non_prefix_id = bucket("x-gemini-5h", "5h", "0.7", Some(FIVE_HOUR_RESET));

        let rejected = [
            ("empty buckets", group("Primary Models", &[])),
            (
                "one bucket lacks gemini- prefix",
                group("Primary Models", &[&gemini_5h, &other_weekly]),
            ),
            (
                "one bucket missing id",
                group("Primary Models", &[&gemini_5h, missing_id]),
            ),
            (
                "one bucket numeric id",
                group("Primary Models", &[&gemini_5h, numeric_id]),
            ),
            (
                "one bucket null id",
                group("Primary Models", &[&gemini_5h, null_id]),
            ),
            ("id without dash", group("Primary Models", &[&no_dash_id])),
            (
                "uppercase GEMINI- id",
                group("Primary Models", &[&uppercase_id]),
            ),
            (
                "gemini- not at start of id",
                group("Primary Models", &[&non_prefix_id]),
            ),
            (
                "non-object bucket alongside gemini- bucket",
                group("Primary Models", &[&gemini_5h, "null"]),
            ),
        ];
        for (label, candidate) in rejected {
            assert_eq!(
                judge(&envelope(&[&candidate]), RECEIVED),
                Err(Reason::CliAnswerUnrecognised),
                "{label}"
            );
        }
    }

    #[test]
    fn malformed_or_duplicate_gemini_buckets_void_the_read() {
        let valid_5h = bucket("gemini-5h", "5h", "0.7", Some(FIVE_HOUR_RESET));
        let valid_weekly = bucket("gemini-weekly", "weekly", "0.5", Some(WEEKLY_RESET));
        let second_5h = bucket("gemini-5h-dup", "5h", "0.6", Some(FIVE_HOUR_RESET));
        let second_weekly = bucket("gemini-weekly-dup", "weekly", "0.4", Some(WEEKLY_RESET));

        let mut cases: Vec<(&str, String)> = vec![
            (
                "missing buckets field",
                envelope(&[r#"{"name":"Gemini models"}"#]),
            ),
            (
                "duplicate 5h alone",
                envelope(&[&group("Gemini models", &[&valid_5h, &second_5h])]),
            ),
            (
                "duplicate 5h with weekly",
                envelope(&[&group(
                    "Gemini models",
                    &[&valid_5h, &valid_weekly, &second_5h],
                )]),
            ),
            (
                "duplicate weekly alone",
                envelope(&[&group("Gemini models", &[&valid_weekly, &second_weekly])]),
            ),
            (
                "duplicate weekly with 5h",
                envelope(&[&group(
                    "Gemini models",
                    &[&valid_5h, &valid_weekly, &second_weekly],
                )]),
            ),
            (
                "missing window field",
                envelope(&[&group(
                    "Gemini models",
                    &[r#"{"id":"gemini-5h","remaining_fraction":0.7}"#],
                )]),
            ),
            (
                "missing window alongside valid sibling",
                envelope(&[&group(
                    "Gemini models",
                    &[
                        &valid_5h,
                        r#"{"id":"gemini-weekly","remaining_fraction":0.5}"#,
                    ],
                )]),
            ),
        ];

        for bad_buckets in ["null", "{}", "\"5h\"", "42", "true"] {
            cases.push((
                "non-array buckets",
                envelope(&[&format!(
                    r#"{{"name":"Gemini models","buckets":{bad_buckets}}}"#
                )]),
            ));
        }
        for bad_entry in ["null", "[]", "\"5h\"", "42", "true"] {
            cases.push((
                "non-object bucket alone",
                envelope(&[&group("Gemini models", &[bad_entry])]),
            ));
            cases.push((
                "non-object bucket beside valid bucket",
                envelope(&[&group("Gemini models", &[&valid_5h, bad_entry])]),
            ));
        }
        for bad_window in [
            "\"daily\"",
            "\"5H\"",
            "\"WEEKLY\"",
            "\"week\"",
            "\"\"",
            "\"5h \"",
            "null",
            "5",
            "true",
            "[]",
            "{}",
        ] {
            let malformed = format!(
                r#"{{"id":"gemini-other","window":{bad_window},"remaining_fraction":0.5}}"#
            );
            cases.push((
                "invalid window alone",
                envelope(&[&group("Gemini models", &[&malformed])]),
            ));
            cases.push((
                "invalid window beside valid bucket",
                envelope(&[&group("Gemini models", &[&valid_5h, &malformed])]),
            ));
        }

        for (label, stdout) in cases {
            assert_eq!(
                judge(&stdout, RECEIVED),
                Err(Reason::CliAnswerUnrecognised),
                "{label}: {stdout}"
            );
        }
    }

    #[test]
    fn missing_buckets_become_absent_and_bucket_order_does_not_matter() {
        let five_hour = bucket("gemini-5h", "5h", "0.7", Some(FIVE_HOUR_RESET));
        let weekly = bucket("gemini-weekly", "weekly", "0.5", Some(WEEKLY_RESET));
        let expected_5h = read_int(30, Some(FIVE_HOUR_RESET_UNIX));
        let expected_weekly = read_int(50, Some(WEEKLY_RESET_UNIX));

        let weekly_only = envelope(&[&group("Gemini models", &[&weekly])]);
        assert_eq!(
            judge(&weekly_only, RECEIVED),
            Ok(judged_windows(WindowState::Absent, expected_weekly.clone()))
        );

        let five_hour_only = envelope(&[&group("Gemini models", &[&five_hour])]);
        assert_eq!(
            judge(&five_hour_only, RECEIVED),
            Ok(judged_windows(expected_5h.clone(), WindowState::Absent))
        );

        let empty_buckets = envelope(&[&group("Gemini models", &[])]);
        assert_eq!(
            judge(&empty_buckets, RECEIVED),
            Ok(judged_windows(WindowState::Absent, WindowState::Absent))
        );

        let reversed = envelope(&[&group("Gemini models", &[&weekly, &five_hour])]);
        assert_eq!(
            judge(&reversed, RECEIVED),
            Ok(judged_windows(expected_5h, expected_weekly))
        );
    }

    #[test]
    fn absent_null_or_empty_reset_time_reads_none_and_future_rfc3339_reads_timestamp() {
        for (fraction, expected_percent) in [("1", 0_u64), ("0.7", 30_u64)] {
            for (label, reset_time) in [
                ("absent", None),
                ("null", Some("null")),
                ("empty string", Some("\"\"")),
            ] {
                let five_hour = bucket("gemini-5h", "5h", fraction, reset_time);
                let stdout = envelope(&[&group("Gemini models", &[&five_hour])]);
                assert_eq!(
                    judge(&stdout, RECEIVED),
                    Ok(judged_windows(
                        read_int(expected_percent, None),
                        WindowState::Absent,
                    )),
                    "fraction={fraction}, reset_time={label}"
                );
            }
        }

        for (label, reset_time) in [
            ("utc received + 1", "\"2026-12-16T00:00:01Z\""),
            ("fractional received + 1", "\"2026-12-16T00:00:01.999999Z\""),
            ("offset received + 1", "\"2026-12-16T01:00:01+01:00\""),
        ] {
            let five_hour = bucket("gemini-5h", "5h", "0.7", Some(reset_time));
            let stdout = envelope(&[&group("Gemini models", &[&five_hour])]);
            assert_eq!(
                judge(&stdout, RECEIVED),
                Ok(judged_windows(
                    read_int(30, Some(RECEIVED + 1)),
                    WindowState::Absent,
                )),
                "{label}"
            );
        }

        let max_valid = super::super::claude::TIMES_BEFORE - 1;
        let upper = bucket("gemini-5h", "5h", "0.7", Some("\"2099-12-31T23:59:59Z\""));
        assert_eq!(
            judge(&envelope(&[&group("Gemini models", &[&upper])]), RECEIVED),
            Ok(judged_windows(
                read_int(30, Some(max_valid)),
                WindowState::Absent,
            ))
        );
    }

    #[test]
    fn invalid_or_out_of_range_reset_time_marks_only_that_window_unreadable() {
        let healthy_5h = bucket("gemini-5h", "5h", "0.7", Some(FIVE_HOUR_RESET));
        let healthy_weekly = bucket("gemini-weekly", "weekly", "0.7", Some(WEEKLY_RESET));
        let expected_healthy_5h = read_int(30, Some(FIVE_HOUR_RESET_UNIX));
        let expected_healthy_weekly = read_int(30, Some(WEEKLY_RESET_UNIX));

        let invalid_resets = [
            ("equal to received", "\"2026-12-16T00:00:00Z\""),
            (
                "fractional equal to received",
                "\"2026-12-16T00:00:00.999Z\"",
            ),
            ("before received", "\"2026-12-15T23:59:59Z\""),
            ("before 2020-01-01T00:00:00Z", "\"2019-12-31T23:59:59Z\""),
            ("at 2100-01-01T00:00:00Z", "\"2100-01-01T00:00:00Z\""),
            ("after 2100-01-01T00:00:00Z", "\"2100-01-01T00:00:01Z\""),
            ("malformed text", "\"soon\""),
            ("whitespace string", "\" \""),
            ("nonexistent calendar date", "\"2026-02-30T00:00:00Z\""),
            ("unix integer", "1796220600"),
            ("boolean true", "true"),
            ("boolean false", "false"),
            ("array", "[]"),
            ("object", "{}"),
        ];
        for (label, reset_time) in invalid_resets {
            let bad_5h = bucket("gemini-5h", "5h", "0.7", Some(reset_time));
            let stdout_bad_5h = envelope(&[&group("Gemini models", &[&bad_5h, &healthy_weekly])]);
            assert_eq!(
                judge(&stdout_bad_5h, RECEIVED),
                Ok(judged_windows(
                    WindowState::Unreadable,
                    expected_healthy_weekly.clone(),
                )),
                "bad 5h reset_time ({label})"
            );

            let bad_weekly = bucket("gemini-weekly", "weekly", "0.7", Some(reset_time));
            let stdout_bad_weekly =
                envelope(&[&group("Gemini models", &[&healthy_5h, &bad_weekly])]);
            assert_eq!(
                judge(&stdout_bad_weekly, RECEIVED),
                Ok(judged_windows(
                    expected_healthy_5h.clone(),
                    WindowState::Unreadable,
                )),
                "bad weekly reset_time ({label})"
            );
        }

        // Pin the 2020-01-01T00:00:00Z lower bound independently of `received`:
        // `2019-12-31T23:59:59Z` is strictly after `early_received` yet must still fail.
        let early_received = super::super::claude::TIMES_FROM - 2; // 2019-12-31T23:59:58Z
        let before_floor = bucket("gemini-5h", "5h", "0.7", Some("\"2019-12-31T23:59:59Z\""));
        let at_floor = bucket(
            "gemini-weekly",
            "weekly",
            "0.7",
            Some("\"2020-01-01T00:00:00Z\""),
        );
        let stdout = envelope(&[&group("Gemini models", &[&before_floor, &at_floor])]);
        assert_eq!(
            judge(&stdout, early_received),
            Ok(judged_windows(
                WindowState::Unreadable,
                read_int(30, Some(super::super::claude::TIMES_FROM)),
            )),
            "lower bound 2020-01-01T00:00:00Z is enforced even when timestamp > received"
        );
    }

    #[test]
    fn third_party_group_parses_five_hour_and_weekly_buckets_with_q2_conversion_and_resets() {
        let gemini = group(
            "Gemini models",
            &[
                &bucket("gemini-5h", "5h", "0.7", Some(FIVE_HOUR_RESET)),
                &bucket("gemini-weekly", "weekly", "0.5", Some(WEEKLY_RESET)),
            ],
        );
        let expected_gemini = Windows {
            five_hour: read_int(30, Some(FIVE_HOUR_RESET_UNIX)),
            week: read_int(50, Some(WEEKLY_RESET_UNIX)),
        };

        let three_p_5h = bucket("3p-5h", "5h", "0.5576", Some(FIVE_HOUR_RESET));
        let three_p_weekly = bucket("3p-weekly", "weekly", "0.7788", Some(WEEKLY_RESET));
        let forward_3p = group("Claude and GPT models", &[&three_p_5h, &three_p_weekly]);
        let reversed_3p = group("Claude and GPT models", &[&three_p_weekly, &three_p_5h]);
        let expected = Judged {
            windows: expected_gemini.clone(),
            model_windows: third_party_windows(
                read_number("44.24", Some(FIVE_HOUR_RESET_UNIX)),
                read_number("22.12", Some(WEEKLY_RESET_UNIX)),
            ),
        };
        for (label, stdout) in [
            (
                "gemini then 3p [5h, weekly]",
                envelope(&[&gemini, &forward_3p]),
            ),
            (
                "gemini then 3p [weekly, 5h]",
                envelope(&[&gemini, &reversed_3p]),
            ),
            (
                "3p [5h, weekly] then gemini",
                envelope(&[&forward_3p, &gemini]),
            ),
            (
                "3p [weekly, 5h] then gemini",
                envelope(&[&reversed_3p, &gemini]),
            ),
        ] {
            let judged = judge(&stdout, RECEIVED).expect(label);
            assert_eq!(judged, expected, "{label}");
            let ModelWindows::Read(listed) = &judged.model_windows else {
                panic!("expected ModelWindows::Read for {label}, got {judged:?}");
            };
            let first = listed.first().expect("3p five_hour row");
            let second = listed.get(1).expect("3p week row");
            assert_eq!(first.period, WindowPeriod::FiveHour, "{label}");
            assert_eq!(first.model, Model::ThirdParty, "{label}");
            assert_eq!(second.period, WindowPeriod::Week, "{label}");
            assert_eq!(second.model, Model::ThirdParty, "{label}");
            let five_hour_number = assert_used_percent_json(&first.state, "44.24", label);
            assert_eq!(five_hour_number.as_u64(), None, "{label}");
            let week_number = assert_used_percent_json(&second.state, "22.12", label);
            assert_eq!(week_number.as_u64(), None, "{label}");
        }

        let whole_edges = [
            ("1", 0_u64, "0"),
            ("1.0", 0_u64, "0"),
            ("0", 100_u64, "100"),
            ("0.0", 100_u64, "100"),
            ("0.7", 30_u64, "30"),
            ("0.99999", 0_u64, "0"),
            ("0.00001", 100_u64, "100"),
        ];
        for (fraction, expected_int, expected_json) in whole_edges {
            let b_5h = bucket("3p-5h", "5h", fraction, None);
            let b_week = bucket("3p-weekly", "weekly", fraction, None);
            let stdout = envelope(&[&gemini, &group("Claude and GPT models", &[&b_5h, &b_week])]);
            let judged = judge(&stdout, RECEIVED)
                .unwrap_or_else(|reason| panic!("{fraction} failed with {reason:?}"));
            assert_eq!(
                judged,
                Judged {
                    windows: expected_gemini.clone(),
                    model_windows: third_party_windows(
                        read_int(expected_int, None),
                        read_int(expected_int, None),
                    ),
                },
                "{fraction}"
            );
            let ModelWindows::Read(listed) = &judged.model_windows else {
                panic!("expected ModelWindows::Read for {fraction}");
            };
            for window in listed {
                let number = assert_used_percent_json(&window.state, expected_json, fraction);
                assert_eq!(
                    number.as_u64(),
                    Some(expected_int),
                    "{fraction} must produce JSON integer {expected_int}"
                );
                assert!(
                    !number.to_string().contains('.'),
                    "{fraction} produced decimal text {number}"
                );
            }
        }

        for (label, reset_time) in [
            ("absent", None),
            ("null", Some("null")),
            ("empty string", Some("\"\"")),
        ] {
            let b_5h = bucket("3p-5h", "5h", "1", reset_time);
            let b_week = bucket("3p-weekly", "weekly", "0.7", reset_time);
            let stdout = envelope(&[&gemini, &group("Claude and GPT models", &[&b_5h, &b_week])]);
            assert_eq!(
                judge(&stdout, RECEIVED),
                Ok(Judged {
                    windows: expected_gemini.clone(),
                    model_windows: third_party_windows(read_int(0, None), read_int(30, None)),
                }),
                "idle reset_time={label}"
            );
        }

        for (label, reset_time, expected_unix) in [
            ("utc received + 1", "\"2026-12-16T00:00:01Z\"", RECEIVED + 1),
            (
                "fractional received + 1",
                "\"2026-12-16T00:00:01.999999Z\"",
                RECEIVED + 1,
            ),
            (
                "offset received + 1",
                "\"2026-12-16T01:00:01+01:00\"",
                RECEIVED + 1,
            ),
            (
                "upper bound 2099-12-31T23:59:59Z",
                "\"2099-12-31T23:59:59Z\"",
                super::super::claude::TIMES_BEFORE - 1,
            ),
        ] {
            let b_5h = bucket("3p-5h", "5h", "0.5576", Some(reset_time));
            let b_week = bucket("3p-weekly", "weekly", "0.7788", Some(reset_time));
            let stdout = envelope(&[&gemini, &group("Claude and GPT models", &[&b_5h, &b_week])]);
            assert_eq!(
                judge(&stdout, RECEIVED),
                Ok(Judged {
                    windows: expected_gemini.clone(),
                    model_windows: third_party_windows(
                        read_number("44.24", Some(expected_unix)),
                        read_number("22.12", Some(expected_unix)),
                    ),
                }),
                "future reset_time={label}"
            );
        }
    }

    #[test]
    fn third_party_group_matches_ascii_case_insensitive_claude_name_or_all_3p_bucket_ids() {
        let gemini = group(
            "Gemini models",
            &[
                &bucket("gemini-5h", "5h", "0.7", Some(FIVE_HOUR_RESET)),
                &bucket("gemini-weekly", "weekly", "0.5", Some(WEEKLY_RESET)),
            ],
        );
        let expected_gemini = Windows {
            five_hour: read_int(30, Some(FIVE_HOUR_RESET_UNIX)),
            week: read_int(50, Some(WEEKLY_RESET_UNIX)),
        };

        let generic_5h = bucket("slot-5h", "5h", "0.6", Some(FIVE_HOUR_RESET));
        let generic_weekly = bucket("slot-weekly", "weekly", "0.8", Some(WEEKLY_RESET));
        let expected_matched = Judged {
            windows: expected_gemini.clone(),
            model_windows: third_party_windows(
                read_int(40, Some(FIVE_HOUR_RESET_UNIX)),
                read_int(20, Some(WEEKLY_RESET_UNIX)),
            ),
        };
        for name in [
            "Claude and GPT models",
            "CLAUDE",
            "claude",
            "cLaUdE",
            "Partner Claude & GPT",
            "Third-party (ClAuDe)",
            "prefix\u{00e9}Claude",
        ] {
            let stdout = envelope(&[&gemini, &group(name, &[&generic_5h, &generic_weekly])]);
            assert_eq!(
                judge(&stdout, RECEIVED),
                Ok(expected_matched.clone()),
                "matching name={name}"
            );
        }

        let expected_absent = Judged {
            windows: expected_gemini.clone(),
            model_windows: ModelWindows::Absent,
        };
        for name in [
            "Claud",
            "Claud\u{00e9}",
            "GPT models",
            "Third-party models",
            "",
        ] {
            let stdout = envelope(&[&gemini, &group(name, &[&generic_5h, &generic_weekly])]);
            assert_eq!(
                judge(&stdout, RECEIVED),
                Ok(expected_absent.clone()),
                "non-matching name={name}"
            );
        }

        let id_5h = bucket("3p-5h", "5h", "0.6", Some(FIVE_HOUR_RESET));
        let id_weekly = bucket("3p-weekly", "weekly", "0.8", Some(WEEKLY_RESET));
        let fallback_both_named = group("Third-party", &[&id_5h, &id_weekly]);
        let fallback_both_unnamed = format!(r#"{{"buckets":[{id_5h},{id_weekly}]}}"#);
        let fallback_both_null_name = format!(r#"{{"name":null,"buckets":[{id_5h},{id_weekly}]}}"#);
        for (label, candidate) in [
            ("Third-party named", fallback_both_named),
            ("unnamed", fallback_both_unnamed),
            ("null name", fallback_both_null_name),
        ] {
            assert_eq!(
                judge(&envelope(&[&gemini, &candidate]), RECEIVED),
                Ok(expected_matched.clone()),
                "3p- fallback ({label})"
            );
        }

        let fallback_one = group("Third-party", &[&id_5h]);
        assert_eq!(
            judge(&envelope(&[&gemini, &fallback_one]), RECEIVED),
            Ok(Judged {
                windows: expected_gemini,
                model_windows: third_party_windows(
                    read_int(40, Some(FIVE_HOUR_RESET_UNIX)),
                    WindowState::Absent,
                ),
            })
        );

        let other_weekly = bucket("other-weekly", "weekly", "0.8", Some(WEEKLY_RESET));
        let missing_id =
            r#"{"window":"weekly","remaining_fraction":0.8,"reset_time":"2026-12-23T00:00:00Z"}"#;
        let numeric_id = r#"{"id":42,"window":"weekly","remaining_fraction":0.8}"#;
        let null_id = r#"{"id":null,"window":"weekly","remaining_fraction":0.8}"#;
        let uppercase_id = bucket("3P-5h", "5h", "0.6", Some(FIVE_HOUR_RESET));
        let no_dash_id = bucket("3p", "5h", "0.6", Some(FIVE_HOUR_RESET));
        let non_prefix_id = bucket("x-3p-5h", "5h", "0.6", Some(FIVE_HOUR_RESET));

        let rejected = [
            ("empty buckets", group("Third-party", &[])),
            ("uppercase 3P- id", group("Third-party", &[&uppercase_id])),
            ("3p id without dash", group("Third-party", &[&no_dash_id])),
            (
                "3p- not at start of id",
                group("Third-party", &[&non_prefix_id]),
            ),
            (
                "mixed 3p- and other- ids",
                group("Third-party", &[&id_5h, &other_weekly]),
            ),
            (
                "one bucket missing id",
                group("Third-party", &[&id_5h, missing_id]),
            ),
            (
                "one bucket numeric id",
                group("Third-party", &[&id_5h, numeric_id]),
            ),
            (
                "one bucket null id",
                group("Third-party", &[&id_5h, null_id]),
            ),
            (
                "non-object bucket alongside 3p- bucket",
                group("Third-party", &[&id_5h, "null"]),
            ),
        ];
        for (label, candidate) in rejected {
            assert_eq!(
                judge(&envelope(&[&gemini, &candidate]), RECEIVED),
                Ok(expected_absent.clone()),
                "rejected fallback: {label}"
            );
        }
    }

    #[test]
    fn absent_single_or_empty_third_party_buckets_stay_distinct_and_per_window_errors_isolate() {
        let gemini = group(
            "Gemini models",
            &[
                &bucket("gemini-5h", "5h", "0.7", Some(FIVE_HOUR_RESET)),
                &bucket("gemini-weekly", "weekly", "0.5", Some(WEEKLY_RESET)),
            ],
        );
        let expected_gemini = Windows {
            five_hour: read_int(30, Some(FIVE_HOUR_RESET_UNIX)),
            week: read_int(50, Some(WEEKLY_RESET_UNIX)),
        };
        let healthy_3p_5h = bucket("3p-5h", "5h", "0.5576", Some(FIVE_HOUR_RESET));
        let healthy_3p_weekly = bucket("3p-weekly", "weekly", "0.7788", Some(WEEKLY_RESET));
        let expected_3p_5h = read_number("44.24", Some(FIVE_HOUR_RESET_UNIX));
        let expected_3p_weekly = read_number("22.12", Some(WEEKLY_RESET_UNIX));

        assert_eq!(
            judge(&envelope(&[&gemini]), RECEIVED),
            Ok(Judged {
                windows: expected_gemini.clone(),
                model_windows: ModelWindows::Absent,
            }),
            "zero 3p groups yields ModelWindows::Absent"
        );
        assert_eq!(
            judge(
                &envelope(&[&gemini, &group("Claude and GPT models", &[&healthy_3p_5h])]),
                RECEIVED,
            ),
            Ok(Judged {
                windows: expected_gemini.clone(),
                model_windows: third_party_windows(expected_3p_5h.clone(), WindowState::Absent),
            }),
            "5h-only 3p group leaves week Absent"
        );
        assert_eq!(
            judge(
                &envelope(&[
                    &gemini,
                    &group("Claude and GPT models", &[&healthy_3p_weekly]),
                ]),
                RECEIVED,
            ),
            Ok(Judged {
                windows: expected_gemini.clone(),
                model_windows: third_party_windows(WindowState::Absent, expected_3p_weekly.clone()),
            }),
            "weekly-only 3p group leaves five_hour Absent"
        );
        assert_eq!(
            judge(
                &envelope(&[&gemini, &group("Claude and GPT models", &[])]),
                RECEIVED,
            ),
            Ok(Judged {
                windows: expected_gemini.clone(),
                model_windows: third_party_windows(WindowState::Absent, WindowState::Absent),
            }),
            "empty 3p buckets yields [FiveHour(Absent), Week(Absent)]"
        );

        let invalid_fractions = [
            "-0", "-0.0", "-0.01", "1.01", "null", "\"0.5\"", "true", "[]", "{}",
        ];
        for invalid in invalid_fractions {
            let bad_5h = bucket("3p-5h", "5h", invalid, Some(FIVE_HOUR_RESET));
            let stdout_bad_5h = envelope(&[
                &gemini,
                &group("Claude and GPT models", &[&bad_5h, &healthy_3p_weekly]),
            ]);
            assert_eq!(
                judge(&stdout_bad_5h, RECEIVED),
                Ok(Judged {
                    windows: expected_gemini.clone(),
                    model_windows: third_party_windows(
                        WindowState::Unreadable,
                        expected_3p_weekly.clone(),
                    ),
                }),
                "bad 3p 5h remaining_fraction={invalid}"
            );

            let bad_weekly = bucket("3p-weekly", "weekly", invalid, Some(WEEKLY_RESET));
            let stdout_bad_weekly = envelope(&[
                &gemini,
                &group("Claude and GPT models", &[&healthy_3p_5h, &bad_weekly]),
            ]);
            assert_eq!(
                judge(&stdout_bad_weekly, RECEIVED),
                Ok(Judged {
                    windows: expected_gemini.clone(),
                    model_windows: third_party_windows(
                        expected_3p_5h.clone(),
                        WindowState::Unreadable,
                    ),
                }),
                "bad 3p weekly remaining_fraction={invalid}"
            );
        }

        let missing_5h = r#"{"id":"3p-5h","window":"5h","reset_time":"2026-12-16T05:00:00Z"}"#;
        assert_eq!(
            judge(
                &envelope(&[
                    &gemini,
                    &group("Claude and GPT models", &[missing_5h, &healthy_3p_weekly]),
                ]),
                RECEIVED,
            ),
            Ok(Judged {
                windows: expected_gemini.clone(),
                model_windows: third_party_windows(
                    WindowState::Unreadable,
                    expected_3p_weekly.clone(),
                ),
            }),
            "missing 3p 5h remaining_fraction"
        );
        let missing_weekly =
            r#"{"id":"3p-weekly","window":"weekly","reset_time":"2026-12-23T00:00:00Z"}"#;
        assert_eq!(
            judge(
                &envelope(&[
                    &gemini,
                    &group("Claude and GPT models", &[&healthy_3p_5h, missing_weekly]),
                ]),
                RECEIVED,
            ),
            Ok(Judged {
                windows: expected_gemini.clone(),
                model_windows: third_party_windows(expected_3p_5h.clone(), WindowState::Unreadable),
            }),
            "missing 3p weekly remaining_fraction"
        );

        let invalid_resets = [
            ("equal to received", "\"2026-12-16T00:00:00Z\""),
            ("before received", "\"2026-12-15T23:59:59Z\""),
            ("before 2020-01-01T00:00:00Z", "\"2019-12-31T23:59:59Z\""),
            ("at 2100-01-01T00:00:00Z", "\"2100-01-01T00:00:00Z\""),
            ("malformed text", "\"soon\""),
            ("whitespace string", "\" \""),
            ("unix integer", "1796220600"),
            ("boolean true", "true"),
            ("array", "[]"),
            ("object", "{}"),
        ];
        for (label, reset_time) in invalid_resets {
            let bad_5h = bucket("3p-5h", "5h", "0.5576", Some(reset_time));
            let stdout_bad_5h = envelope(&[
                &gemini,
                &group("Claude and GPT models", &[&bad_5h, &healthy_3p_weekly]),
            ]);
            assert_eq!(
                judge(&stdout_bad_5h, RECEIVED),
                Ok(Judged {
                    windows: expected_gemini.clone(),
                    model_windows: third_party_windows(
                        WindowState::Unreadable,
                        expected_3p_weekly.clone(),
                    ),
                }),
                "bad 3p 5h reset_time ({label})"
            );

            let bad_weekly = bucket("3p-weekly", "weekly", "0.7788", Some(reset_time));
            let stdout_bad_weekly = envelope(&[
                &gemini,
                &group("Claude and GPT models", &[&healthy_3p_5h, &bad_weekly]),
            ]);
            assert_eq!(
                judge(&stdout_bad_weekly, RECEIVED),
                Ok(Judged {
                    windows: expected_gemini.clone(),
                    model_windows: third_party_windows(
                        expected_3p_5h.clone(),
                        WindowState::Unreadable,
                    ),
                }),
                "bad 3p weekly reset_time ({label})"
            );
        }
    }

    #[test]
    fn multiple_or_malformed_third_party_groups_mark_model_windows_unreadable_without_voiding_gemini()
     {
        let gemini = group(
            "Gemini models",
            &[
                &bucket("gemini-5h", "5h", "0.7", Some(FIVE_HOUR_RESET)),
                &bucket("gemini-weekly", "weekly", "0.5", Some(WEEKLY_RESET)),
            ],
        );
        let expected = Ok(Judged {
            windows: Windows {
                five_hour: read_int(30, Some(FIVE_HOUR_RESET_UNIX)),
                week: read_int(50, Some(WEEKLY_RESET_UNIX)),
            },
            model_windows: ModelWindows::Unreadable,
        });

        let valid_5h = bucket("3p-5h", "5h", "0.5576", Some(FIVE_HOUR_RESET));
        let valid_weekly = bucket("3p-weekly", "weekly", "0.7788", Some(WEEKLY_RESET));
        let second_5h = bucket("3p-5h-dup", "5h", "0.6", Some(FIVE_HOUR_RESET));
        let second_weekly = bucket("3p-weekly-dup", "weekly", "0.4", Some(WEEKLY_RESET));

        let by_name_a = group(
            "Claude models",
            &[&bucket("slot-5h", "5h", "0.5576", Some(FIVE_HOUR_RESET))],
        );
        let by_name_b = group(
            "Claude and GPT models",
            &[&bucket(
                "slot-weekly",
                "weekly",
                "0.7788",
                Some(WEEKLY_RESET),
            )],
        );
        let by_name_empty = group("CLAUDE", &[]);
        let by_ids_a = group("Partner A", &[&valid_5h]);
        let by_ids_b = group("Partner B", &[&valid_weekly]);

        let mut cases: Vec<(&str, String)> = vec![
            (
                "two 3p groups by name",
                envelope(&[&gemini, &by_name_a, &by_name_b]),
            ),
            (
                "two 3p groups by name with second empty",
                envelope(&[&gemini, &by_name_a, &by_name_empty]),
            ),
            (
                "two 3p groups by 3p- bucket IDs",
                envelope(&[&gemini, &by_ids_a, &by_ids_b]),
            ),
            (
                "one 3p group by name then one by 3p- IDs",
                envelope(&[&gemini, &by_name_a, &by_ids_a]),
            ),
            (
                "one 3p group by 3p- IDs then one by name",
                envelope(&[&by_ids_a, &gemini, &by_name_a]),
            ),
            (
                "three 3p groups",
                envelope(&[&gemini, &by_name_a, &by_name_b, &by_ids_a]),
            ),
            (
                "missing buckets field",
                envelope(&[&gemini, r#"{"name":"Claude and GPT models"}"#]),
            ),
            (
                "duplicate 5h alone",
                envelope(&[
                    &gemini,
                    &group("Claude and GPT models", &[&valid_5h, &second_5h]),
                ]),
            ),
            (
                "duplicate 5h on unnamed 3p- group",
                envelope(&[
                    &gemini,
                    &format!(r#"{{"buckets":[{valid_5h},{second_5h}]}}"#),
                ]),
            ),
            (
                "duplicate 5h with weekly",
                envelope(&[
                    &gemini,
                    &group(
                        "Claude and GPT models",
                        &[&valid_5h, &valid_weekly, &second_5h],
                    ),
                ]),
            ),
            (
                "duplicate weekly alone",
                envelope(&[
                    &gemini,
                    &group("Claude and GPT models", &[&valid_weekly, &second_weekly]),
                ]),
            ),
            (
                "duplicate weekly with 5h",
                envelope(&[
                    &gemini,
                    &group(
                        "Claude and GPT models",
                        &[&valid_5h, &valid_weekly, &second_weekly],
                    ),
                ]),
            ),
            (
                "missing window field alone",
                envelope(&[
                    &gemini,
                    &group(
                        "Claude and GPT models",
                        &[r#"{"id":"3p-5h","remaining_fraction":0.5576}"#],
                    ),
                ]),
            ),
            (
                "missing window field beside valid sibling",
                envelope(&[
                    &gemini,
                    &group(
                        "Claude and GPT models",
                        &[
                            &valid_5h,
                            r#"{"id":"3p-weekly","remaining_fraction":0.7788}"#,
                        ],
                    ),
                ]),
            ),
        ];

        for bad_buckets in ["null", "{}", "\"5h\"", "42", "true"] {
            cases.push((
                "non-array buckets",
                envelope(&[
                    &gemini,
                    &format!(r#"{{"name":"Claude and GPT models","buckets":{bad_buckets}}}"#),
                ]),
            ));
        }
        for bad_entry in ["null", "[]", "\"5h\"", "42", "true"] {
            cases.push((
                "non-object bucket alone",
                envelope(&[&gemini, &group("Claude and GPT models", &[bad_entry])]),
            ));
            cases.push((
                "non-object bucket beside valid bucket",
                envelope(&[
                    &gemini,
                    &group("Claude and GPT models", &[&valid_5h, bad_entry]),
                ]),
            ));
        }
        for bad_window in [
            "\"daily\"",
            "\"5H\"",
            "\"WEEKLY\"",
            "\"week\"",
            "\"\"",
            "\"5h \"",
            "null",
            "5",
            "true",
            "[]",
            "{}",
        ] {
            let malformed =
                format!(r#"{{"id":"3p-other","window":{bad_window},"remaining_fraction":0.5}}"#);
            cases.push((
                "invalid window alone",
                envelope(&[&gemini, &group("Claude and GPT models", &[&malformed])]),
            ));
            cases.push((
                "invalid window beside valid bucket",
                envelope(&[
                    &gemini,
                    &group("Claude and GPT models", &[&valid_5h, &malformed]),
                ]),
            ));
        }

        for (label, stdout) in cases {
            assert_eq!(judge(&stdout, RECEIVED), expected, "{label}: {stdout}");
        }
    }

    #[test]
    fn group_matching_both_gemini_and_third_party_voids_the_read() {
        let valid_gemini = group(
            "Gemini models",
            &[
                &bucket("gemini-5h", "5h", "0.7", Some(FIVE_HOUR_RESET)),
                &bucket("gemini-weekly", "weekly", "0.5", Some(WEEKLY_RESET)),
            ],
        );
        let generic_5h = bucket("slot-5h", "5h", "0.7", Some(FIVE_HOUR_RESET));
        let three_p_5h = bucket("3p-5h", "5h", "0.5576", Some(FIVE_HOUR_RESET));
        let three_p_weekly = bucket("3p-weekly", "weekly", "0.7788", Some(WEEKLY_RESET));
        let gemini_5h = bucket("gemini-5h", "5h", "0.7", Some(FIVE_HOUR_RESET));
        let gemini_weekly = bucket("gemini-weekly", "weekly", "0.5", Some(WEEKLY_RESET));

        let both_by_name = group("Gemini and Claude models", &[&generic_5h]);
        let both_by_name_mixed = group("GEMINI + cLaUdE", &[]);
        let gemini_name_3p_bucket = group("Gemini models", &[&three_p_5h]);
        let gemini_name_3p_buckets = group("Gemini models", &[&three_p_5h, &three_p_weekly]);
        let claude_name_gemini_bucket = group("Claude models", &[&gemini_5h]);
        let claude_name_gemini_buckets =
            group("Claude and GPT models", &[&gemini_5h, &gemini_weekly]);

        let cases = [
            ("Gemini and Claude by name", envelope(&[&both_by_name])),
            (
                "mixed-case Gemini and Claude empty",
                envelope(&[&both_by_name_mixed]),
            ),
            (
                "Gemini name with 3p-5h",
                envelope(&[&gemini_name_3p_bucket]),
            ),
            (
                "Gemini name with 3p-5h and 3p-weekly",
                envelope(&[&gemini_name_3p_buckets]),
            ),
            (
                "Claude name with gemini-5h",
                envelope(&[&claude_name_gemini_bucket]),
            ),
            (
                "Claude name with gemini-5h and gemini-weekly",
                envelope(&[&claude_name_gemini_buckets]),
            ),
            (
                "ambiguous group after valid Gemini group",
                envelope(&[&valid_gemini, &claude_name_gemini_bucket]),
            ),
            (
                "ambiguous group before valid Gemini group",
                envelope(&[&gemini_name_3p_bucket, &valid_gemini]),
            ),
        ];
        for (label, stdout) in cases {
            assert_eq!(
                judge(&stdout, RECEIVED),
                Err(Reason::CliAnswerUnrecognised),
                "{label}"
            );
        }
    }
}
