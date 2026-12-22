#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

pub(super) fn live_agy_1_5_31_compact_and_pretty_envelopes_parse_gemini_and_third_party_windows() {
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
        let five_hour_number = assert_used_percent_json(&judged.windows.five_hour, "22.6", label);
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

pub(super) fn unknown_sibling_keys_and_odd_non_gemini_groups_are_ignored_cleanly() {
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

pub(super) fn unrepresentable_float_anywhere_in_document_voids_the_whole_read() {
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
            &format!(r#""description":"5-hour third-party quota","remaining_fraction":{extreme}"#),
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

pub(super) fn replacement_character_anywhere_in_stdout_voids_the_read() {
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

pub(super) fn duplicate_keys_at_any_depth_void_the_read() {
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

pub(super) fn non_object_roots_empty_stdout_and_trailing_tokens_void_the_read() {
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

pub(super) fn missing_or_malformed_envelope_structure_voids_the_read() {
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
            String::from("{\"status\":\"SUCCESS\",\"command\":{\"name\":\"usage\",\"data\":{}}}\n"),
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

pub(super) fn non_success_string_status_reports_windows_unavailable_without_retaining_error_text() {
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
        let with_null_command =
            format!("{{\"status\":\"{status}\",\"message\":\"{SENTINEL}\",\"command\":null}}\n");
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
