#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

pub(super) fn third_party_group_parses_five_hour_and_weekly_buckets_with_q2_conversion_and_resets()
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
            super::super::super::claude::TIMES_BEFORE - 1,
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

pub(super) fn third_party_group_matches_ascii_case_insensitive_claude_name_or_all_3p_bucket_ids() {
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
