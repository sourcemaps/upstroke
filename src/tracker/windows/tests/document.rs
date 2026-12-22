#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use serde_json::json;

use super::harness::{CODEX, account_windows, members, number, percent, pool};
use super::*;

const NAME: &str = "a\u{1b}b\nc\u{202e}d\u{2028}e\u{7f}f\u{e9}g\u{1f600}h";
const AGENT: &str = "ag\u{e9}nt\u{1f600}";

fn reading(received: u64, as_of: u64, windows: Windows, models: ModelWindows) -> PoolState {
    PoolState::Read(Reading {
        received_at: received,
        as_of: Some(as_of),
        windows,
        model_windows: models,
    })
}

pub(super) fn a_document_lists_every_pool_in_file_order_with_its_state() {
    let absent = account_windows(WindowState::Absent, WindowState::Absent);
    let pools = vec![
        pool(
            "zeta",
            "claude-code",
            Some(Account::Profile),
            reading(RECEIVED_AT, AS_OF, absent, ModelWindows::Absent),
        ),
        pool(
            "alpha",
            "claude-code",
            Some(Account::Default),
            PoolState::Unavailable(Reason::CliTimedOut),
        ),
        pool(
            "mid",
            "codex",
            None,
            PoolState::NotAsked(Reason::NotASubscriptionPool),
        ),
    ];
    let value = read_back(pools);
    assert_eq!(value["schema"], 1);
    assert_eq!(members(&value, "pool"), json!(["zeta", "alpha", "mid"]));
    assert_eq!(
        members(&value, "state"),
        json!(["read", "unavailable", "not-asked"])
    );
    assert_eq!(
        members(&value, "account"),
        json!(["profile", "default", null])
    );
}

pub(super) fn the_printed_document_holds_only_printable_ascii_and_line_feeds() {
    let state = PoolState::NotAsked(Reason::NotASubscriptionPool);
    let text = render(vec![pool(NAME, "claude-code", None, state)]);
    let printable = |byte: u8| byte == b'\n' || (0x20..=0x7e).contains(&byte);
    assert!(text.bytes().all(printable), "{text}");
    assert!(text.ends_with("}\n"), "{text}");
    assert!(!text.ends_with("\n\n"), "{text}");
    assert!(text.contains("\\u001b"), "{text}");
    assert!(text.contains("\\n"), "{text}");
    assert!(text.contains("\\u202e"), "{text}");
    assert!(text.contains("\\u2028"), "{text}");
    assert!(text.contains("\\u007f"), "{text}");
    assert!(text.contains("\\u00e9"), "{text}");
    assert!(text.contains("\\ud83d\\ude00"), "{text}");
}

pub(super) fn a_json_reader_gets_back_the_exact_pool_name_astral_characters_included() {
    let state = PoolState::NotAsked(Reason::NotASubscriptionPool);
    let value = read_back(vec![pool(NAME, AGENT, None, state)]);
    assert_eq!(value["pools"][0]["pool"], NAME);
    assert_eq!(value["pools"][0]["agent"], AGENT);
}

pub(super) fn a_pool_not_read_carries_a_reason_and_no_window_time_or_age() {
    let pools = vec![
        pool(
            "stale",
            "claude-code",
            Some(Account::Default),
            PoolState::Unavailable(Reason::CliAnswerStale),
        ),
        pool(
            "overridden",
            "claude-code",
            Some(Account::Profile),
            PoolState::NotAsked(Reason::OverrideVariableSet),
        ),
    ];
    let value = read_back(pools);
    assert_eq!(value["pools"][0]["reason"], "cli-answer-stale");
    assert_eq!(value["pools"][1]["reason"], "override-variable-set");
    let printed = value["pools"].as_array().expect("an array of pools");
    assert_eq!(printed.len(), 2);
    for entry in printed {
        for member in ["received_at", "as_of", "age_seconds", "model_windows"] {
            assert_eq!(entry.get(member), Some(&json!(null)), "{member}");
        }
        assert_eq!(entry["windows"], json!([]));
    }
}

pub(super) fn a_read_pool_always_lists_five_hour_then_week_each_with_a_state() {
    let fable = Window {
        period: WindowPeriod::Week,
        model: Model::Fable,
        state: percent(serde_json::Number::from(37_u64), Some(1_796_644_800)),
    };
    let max_a = |models: ModelWindows| {
        let account = account_windows(WindowState::Absent, WindowState::Unreadable);
        let state = reading(RECEIVED_AT, AS_OF, account, models);
        vec![pool("max-a", "claude-code", Some(Account::Profile), state)]
    };
    let expected = r#"{
  "schema": 1,
  "asked_at": "2026-12-02T12:21:00Z",
  "pools": [
    {
      "pool": "max-a",
      "agent": "claude-code",
      "account": "profile",
      "state": "read",
      "reason": null,
      "received_at": "2026-12-02T12:20:49Z",
      "as_of": "2026-12-02T12:20:48Z",
      "age_seconds": 1,
      "model_windows": "read",
      "windows": [
        {
          "window": "five_hour",
          "model": null,
          "state": "absent",
          "used_percent": null,
          "resets_at": null
        },
        {
          "window": "week",
          "model": null,
          "state": "unreadable",
          "used_percent": null,
          "resets_at": null
        },
        {
          "window": "week",
          "model": "fable",
          "state": "read",
          "used_percent": 37,
          "resets_at": "2026-12-07T12:00:00Z"
        }
      ]
    }
  ]
}
"#;
    let text = render(max_a(ModelWindows::Read(vec![fable.clone()])));
    assert_eq!(text, expected);
    for (models, shown, count) in [
        (ModelWindows::Absent, "absent", 2),
        (ModelWindows::Unreadable, "unreadable", 2),
        (ModelWindows::Truncated(vec![fable]), "truncated", 3),
    ] {
        let value = read_back(max_a(models));
        let entry = &value["pools"][0];
        assert_eq!(entry["model_windows"], shown);
        let windows = entry["windows"].as_array().expect("an array of windows");
        assert_eq!(windows.len(), count);
        assert_eq!(windows[0]["window"], "five_hour");
        assert_eq!(windows[0]["state"], "absent");
        assert_eq!(windows[1]["window"], "week");
        assert_eq!(windows[1]["state"], "unreadable");
        for window in &windows[2..] {
            assert_eq!(window["model"], "fable");
        }
    }
}

pub(super) fn the_twenty_reason_codes_are_these_in_this_order_and_no_two_alike() {
    let codes = [
        "not-a-subscription-pool",
        "no-window-reader-for-agent",
        "runner-is-container",
        "profile-not-supported-for-agent",
        "override-variable-set",
        "profile-not-absolute",
        "profile-missing",
        "profile-not-a-directory",
        "profile-unreadable",
        "too-many-accounts",
        "cli-not-started",
        "cli-timed-out",
        "cli-failed",
        "cli-output-too-large",
        "cli-output-lost",
        "cli-answer-unrecognised",
        "cli-reports-windows-unavailable",
        "cli-answer-undated",
        "cli-answer-stale",
        "cli-answer-dated-ahead",
    ];
    let printed = Reason::ALL.map(Reason::code);
    assert_eq!(printed, codes);
    let distinct = printed.iter().collect::<std::collections::BTreeSet<_>>();
    assert_eq!(distinct.len(), 20);
    for (reason, code) in Reason::ALL.into_iter().zip(codes) {
        let state = PoolState::NotAsked(reason);
        let value = read_back(vec![pool("p", "claude-code", None, state)]);
        assert_eq!(value["pools"][0]["reason"], code);
    }
}

pub(super) fn times_are_rfc3339_utc_to_the_second_and_the_age_is_received_less_as_of() {
    let early = account_windows(
        percent(serde_json::Number::from(70_u64), Some(1_796_220_600)),
        percent(serde_json::Number::from(74_u64), None),
    );
    let late = account_windows(WindowState::Absent, WindowState::Absent);
    let pools = vec![
        pool(
            "p1",
            "claude-code",
            Some(Account::Profile),
            reading(RECEIVED_AT, 1_796_213_989, early, ModelWindows::Absent),
        ),
        pool(
            "p2",
            "claude-code",
            Some(Account::Profile),
            reading(RECEIVED_AT, 1_796_214_054, late, ModelWindows::Absent),
        ),
    ];
    let value = read_back(pools);
    assert_eq!(value["asked_at"], "2026-12-02T12:21:00Z");
    let first = &value["pools"][0];
    assert_eq!(first["received_at"], "2026-12-02T12:20:49Z");
    assert_eq!(first["as_of"], "2026-12-02T12:19:49Z");
    assert_eq!(first["age_seconds"], 60);
    assert_eq!(first["windows"][0]["window"], "five_hour");
    assert_eq!(first["windows"][0]["resets_at"], "2026-12-02T14:10:00Z");
    assert_eq!(first["windows"][1]["window"], "week");
    assert_eq!(first["windows"][1]["resets_at"], json!(null));
    assert_eq!(value["pools"][1]["age_seconds"], 0);
}

pub(super) fn a_reading_with_no_time_prints_null_for_as_of_and_age() {
    let windows = account_windows(
        WindowState::Absent,
        percent(serde_json::Number::from(40_u64), Some(1_796_644_800)),
    );
    let state = PoolState::Read(Reading {
        received_at: RECEIVED_AT,
        as_of: None,
        windows,
        model_windows: ModelWindows::Absent,
    });
    let value = read_back(vec![pool("codex", CODEX, Some(Account::Default), state)]);
    let entry = &value["pools"][0];
    assert_eq!(entry["agent"], CODEX);
    assert_eq!(entry["state"], "read");
    assert_eq!(entry["received_at"], "2026-12-02T12:20:49Z");
    assert_eq!(entry.get("as_of"), Some(&json!(null)));
    assert_eq!(entry.get("age_seconds"), Some(&json!(null)));
    assert_eq!(entry["model_windows"], "absent");
    let expected = json!([
        {
            "window": "five_hour",
                "model": null,
            "state": "absent",
            "used_percent": null,
            "resets_at": null
        },
        {
            "window": "week",
            "model": null,
            "state": "read",
            "used_percent": 40,
            "resets_at": "2026-12-07T12:00:00Z"
        }
    ]);
    assert_eq!(entry["windows"], expected);
}

pub(super) fn a_percentage_prints_as_the_number_read_never_rounded_or_scaled() {
    let fable = Window {
        period: WindowPeriod::Week,
        model: Model::Fable,
        state: percent(number("25.2500"), None),
    };
    let opus = Window {
        period: WindowPeriod::Week,
        model: Model::Opus,
        state: percent(number("70.0"), None),
    };
    let five_hour = percent(number("70"), None);
    let week = percent(number("25.25"), None);
    let account = account_windows(five_hour, week);
    let models = ModelWindows::Read(vec![fable, opus]);
    let state = reading(RECEIVED_AT, AS_OF, account, models);
    let printed = render(vec![pool("p", "claude-code", None, state)]);
    let lines: Vec<&str> = printed
        .lines()
        .filter(|line| line.contains("\"used_percent\""))
        .collect();
    let expected = [
        "          \"used_percent\": 70,",
        "          \"used_percent\": 25.25,",
        "          \"used_percent\": 25.25,",
        "          \"used_percent\": 70.0,",
    ];
    assert_eq!(lines, expected);
    let value = parse(&printed);
    let windows = &value["pools"][0]["windows"];
    assert_eq!(windows[0]["used_percent"].as_u64(), Some(70));
    assert_eq!(windows[1]["used_percent"].as_f64(), Some(25.25));
    assert_eq!(windows[2]["used_percent"].as_f64(), Some(25.25));
    assert_eq!(windows[3]["used_percent"].as_u64(), None);
    assert_eq!(windows[3]["used_percent"].as_f64(), Some(70.0));
}

pub(super) fn a_warning_doubles_each_backslash_so_an_escape_and_its_literal_text_differ() {
    let accented = escape_warning("[pools.\u{e9}]");
    assert_eq!(accented, "[pools.\\u00e9]");
    let literal = escape_warning("[pools.\\u00e9]");
    assert_eq!(literal, "[pools.\\\\u00e9]");
    assert_ne!(accented, literal, "an escape and its literal text collide");
}

pub(super) fn a_warning_holds_printable_ascii_only_so_one_line_changes_nothing() {
    let mut cases: Vec<(String, String)> = ('\0'..='\u{1f}')
        .chain(['\u{7f}'])
        .map(|character| {
            let escaped = format!("a\\u{:04x}b", u32::from(character));
            (format!("a{character}b"), escaped)
        })
        .collect();
    for (text, escaped) in [
        ("a\tb", "a\\u0009b"),
        ("a\u{7}b", "a\\u0007b"),
        ("a\u{1b}b", "a\\u001bb"),
        ("a\u{7f}b", "a\\u007fb"),
        ("a\u{202e}b", "a\\u202eb"),
        ("a\u{1f600}b", "a\\ud83d\\ude00b"),
        ("a b", "a b"),
    ] {
        cases.push((text.to_owned(), escaped.to_owned()));
    }
    for (text, expected) in &cases {
        let escaped = escape_warning(text);
        assert_eq!(&escaped, expected, "{text:?}");
        assert!(
            escaped.bytes().all(|byte| (0x20..=0x7e).contains(&byte)),
            "{text:?} escapes to a byte outside 0x20 to 0x7e: {escaped:?}"
        );
        let line = crate::util::terminal::one_line(escaped.clone());
        assert_eq!(line, escaped, "one_line changed the escape of {text:?}");
    }
}
