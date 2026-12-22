#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

pub(super) fn remaining_fraction_converts_to_exact_hundredths_of_a_percent() {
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
        let number = assert_used_percent_json(&judged.windows.five_hour, expected_json, fraction);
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

pub(super) fn whole_percent_edges_emit_json_integers_without_floating_point_noise() {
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
        let number = assert_used_percent_json(&judged.windows.five_hour, expected_json, fraction);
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

pub(super) fn invalid_or_missing_remaining_fraction_marks_only_that_window_unreadable() {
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
        let stdout_bad_weekly = envelope(&[&group("Gemini models", &[&healthy_5h, &bad_weekly])]);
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
    let stdout_missing_5h = envelope(&[&group("Gemini models", &[missing_5h, &healthy_weekly])]);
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

pub(super) fn absent_null_or_empty_reset_time_reads_none_and_future_rfc3339_reads_timestamp() {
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

    let max_valid = super::super::super::claude::TIMES_BEFORE - 1;
    let upper = bucket("gemini-5h", "5h", "0.7", Some("\"2099-12-31T23:59:59Z\""));
    assert_eq!(
        judge(&envelope(&[&group("Gemini models", &[&upper])]), RECEIVED),
        Ok(judged_windows(
            read_int(30, Some(max_valid)),
            WindowState::Absent,
        ))
    );
}

pub(super) fn invalid_or_out_of_range_reset_time_marks_only_that_window_unreadable() {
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
        let stdout_bad_weekly = envelope(&[&group("Gemini models", &[&healthy_5h, &bad_weekly])]);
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
    let early_received = super::super::super::claude::TIMES_FROM - 2; // 2019-12-31T23:59:58Z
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
            read_int(30, Some(super::super::super::claude::TIMES_FROM)),
        )),
        "lower bound 2020-01-01T00:00:00Z is enforced even when timestamp > received"
    );
}
