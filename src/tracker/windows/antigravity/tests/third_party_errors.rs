#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

pub(super) fn absent_single_or_empty_third_party_buckets_stay_distinct_and_per_window_errors_isolate()
 {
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
                model_windows: third_party_windows(expected_3p_5h.clone(), WindowState::Unreadable,),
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
            model_windows: third_party_windows(WindowState::Unreadable, expected_3p_weekly.clone(),),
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
                model_windows: third_party_windows(expected_3p_5h.clone(), WindowState::Unreadable,),
            }),
            "bad 3p weekly reset_time ({label})"
        );
    }
}

pub(super) fn multiple_or_malformed_third_party_groups_mark_model_windows_unreadable_without_voiding_gemini()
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

pub(super) fn group_matching_both_gemini_and_third_party_voids_the_read() {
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
    let claude_name_gemini_buckets = group("Claude and GPT models", &[&gemini_5h, &gemini_weekly]);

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
