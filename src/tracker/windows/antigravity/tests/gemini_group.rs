#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

pub(super) fn zero_or_multiple_gemini_groups_void_the_read() {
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

pub(super) fn gemini_group_matches_ascii_case_insensitive_name_prefix_without_gemini_bucket_ids() {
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

pub(super) fn bucket_id_fallback_requires_non_empty_buckets_all_prefixed_with_gemini_dash() {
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

pub(super) fn malformed_or_duplicate_gemini_buckets_void_the_read() {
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
        let malformed =
            format!(r#"{{"id":"gemini-other","window":{bad_window},"remaining_fraction":0.5}}"#);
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

pub(super) fn missing_buckets_become_absent_and_bucket_order_does_not_matter() {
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
