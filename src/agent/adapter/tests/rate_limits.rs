use super::*;

#[test]
fn rate_limit_vocabulary_covers_both_vendors() {
    for phrase in [
        "5-hour limit reached ∙ resets 6pm",
        "Weekly limit reached",
        "API error: rate_limit_error",
        "You are out of credits for this month",
        "premium request allowance exhausted",
        "HTTP 429",
    ] {
        assert!(looks_rate_limited(phrase), "should signal: {phrase}");
    }
    assert!(!looks_rate_limited("wrote the pagination cursor encoder"));
}

#[test]
fn the_observed_hit_your_five_hour_limit_message_signals() {
    assert!(looks_rate_limited(
        "You've hit your 5-hour limit · resets 5:30am (UTC)"
    ));
}

#[test]
fn a_hit_your_weekly_limit_message_signals() {
    assert!(looks_rate_limited("You've hit your weekly limit"));
}

#[test]
fn the_recorded_hit_your_session_limit_message_signals() {
    assert!(looks_rate_limited("You've hit your session limit"));
}

#[test]
fn a_hit_your_context_window_limit_message_does_not_signal() {
    let text = "You've hit your context-window limit; shorten the prompt";
    assert!(!looks_rate_limited(text), "should not signal: {text}");
}

#[test]
fn hit_your_limit_with_no_window_does_not_signal() {
    let text = "you hit your limit";
    assert!(!looks_rate_limited(text), "should not signal: {text}");
}

#[test]
fn an_hours_window_is_spelt_hour_then_limit() {
    let text = "hit your 5-hours limit";
    assert!(!looks_rate_limited(text), "should not signal: {text}");
}

#[test]
fn a_window_after_a_later_hit_your_signals() {
    let text = "the patch hit your branch, then you've hit your weekly limit";
    assert!(looks_rate_limited(text), "should signal: {text}");
}

#[test]
fn limit_before_hit_your_and_none_after_does_not_signal() {
    for text in [
        "no limit was hit; your change is in",
        "lifted the request limit before the patch hit your branch",
    ] {
        assert!(!looks_rate_limited(text), "should not signal: {text}");
    }
}

#[test]
fn hit_your_without_limit_does_not_signal() {
    assert!(!looks_rate_limited("the patch hit your branch cleanly"));
}

#[test]
fn a_session_limiter_does_not_signal() {
    let text = "The request hit your session limiter and returned an internal error.";
    assert!(!looks_rate_limited(text), "should not signal: {text}");
}

#[test]
fn a_weekly_limitation_does_not_signal() {
    let text = "you hit your weekly limitation";
    assert!(!looks_rate_limited(text), "should not signal: {text}");
}

#[test]
fn a_five_hour_limited_quota_does_not_signal() {
    let text = "you've hit your 5-hour limited quota";
    assert!(!looks_rate_limited(text), "should not signal: {text}");
}

#[test]
fn a_full_stop_after_limit_signals() {
    let text = "You've hit your session limit.";
    assert!(looks_rate_limited(text), "should signal: {text}");
}

#[test]
fn limit_at_the_very_end_of_the_text_signals() {
    let text = "You've hit your weekly limit";
    assert!(looks_rate_limited(text), "should signal: {text}");
}

#[test]
fn the_observed_hit_your_fable_limit_message_signals() {
    assert!(looks_rate_limited(FABLE), "should signal: {FABLE}");
}

#[test]
fn a_hit_your_opus_limit_message_with_a_reset_signals() {
    let text = "You've hit your Opus limit · resets 3pm (UTC)";
    assert!(looks_rate_limited(text), "should signal: {text}");
}

#[test]
fn each_claude_model_name_with_a_reset_signals() {
    for text in [
        "You've hit your Opus limit · resets 3pm (UTC)",
        "You've hit your Sonnet limit · resets 3pm (UTC)",
        "You've hit your Haiku limit · resets Nov 14, 9am (UTC)",
        "You've hit your Fable limit · resets Nov 14, 9am (UTC)",
        "you've hit your SONNET limit · resets 3pm (UTC)",
        "you've hit your haiku limit · resets 3pm (UTC)",
    ] {
        assert!(looks_rate_limited(text), "should signal: {text}");
    }
}

#[test]
fn a_context_token_or_request_limit_with_a_reset_does_not_signal() {
    for text in [
        "You've hit your context limit · resets after compaction",
        "You've hit your context limit · resets 9am (UTC)",
        "You've hit your token limit · resets 9am (UTC)",
        "You've hit your request limit · resets Nov 14, 9am (UTC)",
    ] {
        assert!(!looks_rate_limited(text), "should not signal: {text}");
    }
}

#[test]
fn a_name_that_is_not_one_of_claudes_four_with_a_reset_does_not_signal() {
    for text in [
        "You've hit your Codex limit · resets 9am (UTC)",
        "You've hit your Copilot limit · resets 9am (UTC)",
        "You've hit your Opuses limit · resets 9am (UTC)",
        "You've hit your Fables limit · resets 9am (UTC)",
    ] {
        assert!(!looks_rate_limited(text), "should not signal: {text}");
    }
}

#[test]
fn a_hit_your_token_limit_message_without_a_reset_does_not_signal() {
    for text in [
        "You've hit your token limit",
        "You've hit your context limit; shorten the prompt",
    ] {
        assert!(!looks_rate_limited(text), "should not signal: {text}");
    }
}

#[test]
fn a_model_named_limit_without_a_reset_does_not_signal() {
    let text = "You've hit your Fable limit";
    assert!(!looks_rate_limited(text), "should not signal: {text}");
}

#[test]
fn a_named_limit_whose_next_word_is_not_resets_does_not_signal() {
    for text in [
        "You've hit your token limit; the cache resets 9am (UTC)",
        "You've hit your Fable limit; the cache resets 9am (UTC)",
    ] {
        assert!(!looks_rate_limited(text), "should not signal: {text}");
    }
}

#[test]
fn a_named_limiter_with_a_reset_does_not_signal() {
    let text = "You've hit your Fable limiter · resets Nov 14, 9am (UTC)";
    assert!(!looks_rate_limited(text), "should not signal: {text}");
}

#[test]
fn a_name_of_more_than_one_word_with_a_reset_does_not_signal() {
    for text in [
        "You've hit your context window limit · resets 9am (UTC)",
        "You've hit your context-window limit · resets 9am (UTC)",
        "You've hit your Fable4 limit · resets 9am (UTC)",
    ] {
        assert!(!looks_rate_limited(text), "should not signal: {text}");
    }
}

const FIVE_HOUR: &str = "You've hit your 5-hour limit · resets 5:30am (UTC)";
const FABLE: &str = "You've hit your Fable limit · resets Nov 14, 9am (UTC)";
const HOUR: u64 = 3_600;
const DAY: u64 = 86_400;
const NOV_11_2026: u64 = 1_794_355_200;
const DEC_31_2026: u64 = 1_798_675_200;
const FEB_27_2026: u64 = 1_772_150_400;
const FEB_27_2027: u64 = 1_803_686_400;
const FEB_27_2028: u64 = 1_835_222_400;
const FEB_27_2029: u64 = 1_866_844_800;
const JAN_1_10000: u64 = 253_402_300_800;

fn reset(text: &str, now: u64) -> Option<String> {
    reset_at_from_limit_message(text, now)
}

fn after_a_limit(reset: &str) -> String {
    format!("You've hit your session limit · {reset}")
}

#[test]
fn the_reset_fixtures_are_the_midnights_they_are_named_for() {
    for (now, midnight) in [
        (NOV_11_2026, "2026-11-11T00:00:00Z"),
        (DEC_31_2026, "2026-12-31T00:00:00Z"),
        (FEB_27_2026, "2026-02-27T00:00:00Z"),
        (FEB_27_2027, "2027-02-27T00:00:00Z"),
        (FEB_27_2028, "2028-02-27T00:00:00Z"),
        (FEB_27_2029, "2029-02-27T00:00:00Z"),
    ] {
        assert_eq!(crate::util::rfc3339_utc(now), midnight);
    }
    assert_eq!(
        u64::try_from(crate::util::days_from_civil(10_000, 1, 1) * 86_400).ok(),
        Some(JAN_1_10000),
        "10000-01-01T00:00:00Z, counted in days since `rfc3339_utc` has no four-digit year for it"
    );
}

#[test]
fn the_observed_five_hour_message_resets_later_the_same_day() {
    assert_eq!(
        reset(FIVE_HOUR, NOV_11_2026 + 3 * HOUR).as_deref(),
        Some("2026-11-11T05:30:00Z")
    );
}

#[test]
fn the_observed_fable_message_resets_on_its_date() {
    assert_eq!(
        reset(FABLE, NOV_11_2026 + DAY + 10 * HOUR).as_deref(),
        Some("2026-11-14T09:00:00Z")
    );
}

#[test]
fn a_time_only_reset_read_just_after_itself_is_its_own() {
    let at_the_reset = NOV_11_2026 + 5 * HOUR + 30 * 60;
    for now in [at_the_reset, at_the_reset + 1, NOV_11_2026 + 6 * HOUR] {
        assert_eq!(
            reset(FIVE_HOUR, now).as_deref(),
            Some("2026-11-11T05:30:00Z"),
            "read at {}",
            crate::util::rfc3339_utc(now)
        );
    }
}

#[test]
fn a_time_only_reset_read_the_evening_before_is_the_next_mornings() {
    assert_eq!(
        reset(FIVE_HOUR, NOV_11_2026 + 20 * HOUR).as_deref(),
        Some("2026-11-12T05:30:00Z")
    );
    let halfway = NOV_11_2026 + 17 * HOUR + 30 * 60;
    assert_eq!(
        reset(FIVE_HOUR, halfway - 1).as_deref(),
        Some("2026-11-11T05:30:00Z"),
        "a second short of halfway, the morning just gone is the nearer"
    );
    assert_eq!(
        reset(FIVE_HOUR, halfway).as_deref(),
        Some("2026-11-12T05:30:00Z"),
        "halfway between two mornings, the later is taken"
    );
}

#[test]
fn twelve_am_is_midnight_and_twelve_pm_is_noon() {
    let now = NOV_11_2026 + HOUR;
    for (text, expected) in [
        ("resets 12am (UTC)", "2026-11-11T00:00:00Z"),
        ("resets 12:45am (UTC)", "2026-11-11T00:45:00Z"),
        ("resets 12pm (UTC)", "2026-11-11T12:00:00Z"),
        ("resets 12:45pm (UTC)", "2026-11-11T12:45:00Z"),
        ("resets 1am (UTC)", "2026-11-11T01:00:00Z"),
        ("resets 1pm (UTC)", "2026-11-11T13:00:00Z"),
        ("resets 11:59pm (UTC)", "2026-11-10T23:59:00Z"),
    ] {
        assert_eq!(
            reset(&after_a_limit(text), now).as_deref(),
            Some(expected),
            "{text}"
        );
    }
}

#[test]
fn a_dated_reset_is_its_own_until_the_next_years_is_nearer() {
    let the_reset = NOV_11_2026 + 3 * DAY + 9 * HOUR;
    for now in [the_reset + 11 * HOUR, the_reset + DAY, the_reset + DAY + 1] {
        assert_eq!(
            reset(FABLE, now).as_deref(),
            Some("2026-11-14T09:00:00Z"),
            "read at {}",
            crate::util::rfc3339_utc(now)
        );
    }
    let halfway = the_reset + 365 * DAY / 2;
    assert_eq!(crate::util::rfc3339_utc(halfway), "2027-05-15T21:00:00Z");
    assert_eq!(
        reset(FABLE, halfway - 1).as_deref(),
        Some("2026-11-14T09:00:00Z")
    );
    assert_eq!(
        reset(FABLE, halfway).as_deref(),
        Some("2027-11-14T09:00:00Z"),
        "halfway between two years' resets, the later is taken"
    );
}

#[test]
fn a_dated_reset_across_a_year_end_is_next_years() {
    let now = DEC_31_2026 + 20 * HOUR;
    assert_eq!(
        reset(&after_a_limit("resets Jan 2, 9am (UTC)"), now).as_deref(),
        Some("2027-01-02T09:00:00Z")
    );
    assert_eq!(
        reset(&after_a_limit("resets 5am (UTC)"), now).as_deref(),
        Some("2027-01-01T05:00:00Z")
    );
    assert_eq!(
        reset(&after_a_limit("resets Dec 31, 11pm (UTC)"), now).as_deref(),
        Some("2026-12-31T23:00:00Z")
    );
    let dec_30 = DEC_31_2026 - DAY + 12 * HOUR;
    assert_eq!(
        reset(&after_a_limit("resets Jan 2, 9am (UTC)"), dec_30).as_deref(),
        Some("2027-01-02T09:00:00Z")
    );
}

#[test]
fn a_reset_read_just_after_a_year_end_is_last_years() {
    let now = DEC_31_2026 + DAY + 30 * 60;
    assert_eq!(crate::util::rfc3339_utc(now), "2027-01-01T00:30:00Z");
    assert_eq!(
        reset(&after_a_limit("resets Dec 31, 11pm (UTC)"), now).as_deref(),
        Some("2026-12-31T23:00:00Z")
    );
    assert_eq!(
        reset(&after_a_limit("resets 11pm (UTC)"), now).as_deref(),
        Some("2026-12-31T23:00:00Z")
    );
}

#[test]
fn feb_29_is_a_neighbouring_years_leap_day_or_none() {
    let text = &after_a_limit("resets Feb 29, 3pm (UTC)");
    for (now, expected, why) in [
        (FEB_27_2026, None, "none of 2025, 2026 and 2027 has the day"),
        (
            FEB_27_2027,
            Some("2028-02-29T15:00:00Z"),
            "2027 has no such day, the next year has",
        ),
        (
            FEB_27_2028,
            Some("2028-02-29T15:00:00Z"),
            "a leap year's own",
        ),
        (
            FEB_27_2029,
            Some("2028-02-29T15:00:00Z"),
            "2029 has no such day, the previous year has, and it is in the past",
        ),
    ] {
        assert_eq!(reset(text, now).as_deref(), expected, "{why}");
    }
}

#[test]
fn a_zone_other_than_utc_gives_none() {
    let now = NOV_11_2026;
    let text = "You've hit your 5-hour limit · resets 5:30am (Europe/London)";
    assert_eq!(reset(text, now), None, "{text}");
    for text in [
        "resets 5:30am (GMT)",
        "resets 5:30am (utc)",
        "resets 5:30am UTC",
        "resets 5:30am(UTC)",
        "resets 5:30am",
        "resets Nov 14, 9am (America/New_York)",
    ] {
        assert_eq!(reset(&after_a_limit(text), now), None, "{text}");
    }
}

#[test]
fn text_without_a_reset_gives_none() {
    for text in [
        "",
        "You've hit your session limit",
        "5-hour limit reached",
        "pool rate-limited: 5:30am (UTC)",
        "loaded presets 5:30am (UTC)",
        "reset 5:30am (UTC)",
        "resets",
    ] {
        assert_eq!(reset(text, NOV_11_2026), None, "{text}");
        let limited = after_a_limit(text);
        assert_eq!(reset(&limited, NOV_11_2026), None, "{limited}");
    }
}

#[test]
fn malformed_hours_minutes_months_and_days_give_none() {
    for text in [
        "resets 0am (UTC)",
        "resets 13am (UTC)",
        "resets 13pm (UTC)",
        "resets 123am (UTC)",
        "resets -5am (UTC)",
        "resets +5am (UTC)",
        "resets 5 am (UTC)",
        "resets 5AM (UTC)",
        "resets 5 (UTC)",
        "resets :30am (UTC)",
        "resets 5:60am (UTC)",
        "resets 5:99am (UTC)",
        "resets 5:3am (UTC)",
        "resets 5:300am (UTC)",
        "resets 5:am (UTC)",
        "resets 5.30am (UTC)",
        "resets Noc 14, 9am (UTC)",
        "resets nov 14, 9am (UTC)",
        "resets November 14, 9am (UTC)",
        "resets Sept 14, 9am (UTC)",
        "resets Nov 31, 9am (UTC)",
        "resets Apr 31, 9am (UTC)",
        "resets Feb 30, 9am (UTC)",
        "resets Nov 0, 9am (UTC)",
        "resets Nov 100, 9am (UTC)",
        "resets Nov , 9am (UTC)",
        "resets Nov 14 9am (UTC)",
        "resets Nov 14,9am (UTC)",
        "resets Nov 14, 13pm (UTC)",
        "resets Nov 14, (UTC)",
    ] {
        assert_eq!(reset(&after_a_limit(text), NOV_11_2026), None, "{text}");
    }
}

#[test]
fn the_reset_after_the_limit_is_read_not_an_earlier_unrelated_one() {
    let now = NOV_11_2026 + 3 * HOUR;
    for text in [
        "MCP cache resets 9am (UTC)\nYou've hit your 5-hour limit · resets 5:30am (UTC)",
        "MCP cache resets 9am (UTC)\r\nYou've hit your 5-hour limit · resets 5:30am (UTC)\r\n",
        "You've hit your 5-hour limit · resets 5:30am (UTC)\nMCP cache resets 9am (UTC)",
        "resets 9am (UTC)\nYou've hit your session limit; resets 5:30am (UTC)",
        "You've hit your context-window limit · resets 9am (UTC)\n\
         You've hit your 5-hour limit · resets 5:30am (UTC)",
        "the patch hit your branch; the cache resets 9am (UTC)\n\
         You've hit your 5-hour limit · resets 5:30am (UTC)",
    ] {
        assert_eq!(
            reset(text, now).as_deref(),
            Some("2026-11-11T05:30:00Z"),
            "{text:?}"
        );
    }
    assert_eq!(
        reset(
            &format!("MCP cache resets 9am (UTC)\n{FABLE}"),
            NOV_11_2026 + DAY + 10 * HOUR
        )
        .as_deref(),
        Some("2026-11-14T09:00:00Z")
    );
}

#[test]
fn several_resets_and_none_after_a_limit_give_none() {
    for text in [
        "resets 5am (UTC), then resets 7am (UTC)",
        "resets Nov 14, 9am (UTC); resets 5am (UTC)",
        "MCP cache resets 9am (UTC)\nYou've hit your session limit; the queue resets 5:30am (UTC)",
        "MCP cache resets 9am (UTC)\nYou've hit your context-window limit · resets 5:30am (UTC)",
    ] {
        assert_eq!(reset(text, NOV_11_2026), None, "{text:?}");
    }
}

#[test]
fn a_reset_beginning_the_line_after_a_limit_with_none_is_the_limits() {
    let now = NOV_11_2026 + 3 * HOUR;
    for text in [
        "You've hit your session limit\nresets 5:30am (UTC)",
        "You've hit your session limit.\r\nresets 5:30am (UTC)\r\n",
        "You've hit your 5-hour limit; try again later\nresets 5:30am (UTC)",
        "MCP cache resets 9am (UTC)\nYou've hit your session limit\nresets 5:30am (UTC)",
        "You've hit your session limit\nresets 5:30am (UTC)\nMCP cache resets 9am (UTC)",
    ] {
        assert_eq!(
            reset(text, now).as_deref(),
            Some("2026-11-11T05:30:00Z"),
            "{text:?}"
        );
    }
    assert_eq!(
        reset(
            "You've hit your Fable limit\nresets Nov 14, 9am (UTC)",
            NOV_11_2026 + DAY + 10 * HOUR
        )
        .as_deref(),
        Some("2026-11-14T09:00:00Z")
    );
}

#[test]
fn a_reset_no_limit_gives_is_not_read() {
    for text in [
        "MCP cache resets 5:30am (UTC)",
        "pool rate-limited: MCP cache resets 9am (UTC)",
        "You've hit your session limit\n\nMCP cache resets 9am (UTC)",
        "You've hit your session limit\nsee the log\nMCP cache resets 9am (UTC)",
        "You've hit your session limit\n\nresets 9am (UTC)",
        "You've hit your session limit\nMCP cache resets 9am (UTC)",
        "You've hit your session limit; the queue resets 5:30am (UTC)",
        "You've hit your session limit; the queue resets 5:30am (UTC)\nresets 9am (UTC)",
        "MCP cache resets 9am (UTC) · You've hit your session limit",
    ] {
        assert_eq!(reset(text, NOV_11_2026 + 3 * HOUR), None, "{text:?}");
    }
}

#[test]
fn names_a_quota_limit_recognises_the_limits_a_reset_is_read_from() {
    for text in [
        "You've hit your session limit",
        "You've hit your 5-hour limit - resets 5:30am (Europe/London)",
        "MCP cache resets 9am (UTC)\nYou've hit your weekly limit.",
        FABLE,
    ] {
        assert!(names_a_quota_limit(text), "{text:?}");
    }
    for text in [
        "",
        "MCP cache resets 9am (UTC)",
        "pool rate-limited: request failed",
        "5-hour limit reached",
        "You've hit your context-window limit · resets 9am (UTC)",
        "You've hit your Fable limit",
    ] {
        assert!(!names_a_quota_limit(text), "{text:?}");
    }
}

#[test]
fn a_malformed_reset_after_the_limit_is_not_passed_over() {
    for text in [
        "You've hit your 5-hour limit · resets 13am (UTC)\nMCP cache resets 9am (UTC)",
        "MCP cache resets 9am (UTC)\nYou've hit your 5-hour limit · resets 5:30am (Europe/London)",
        "You've hit your 5-hour limit · resets 5:30am (Europe/London)\nresets 9am (UTC)",
        "You've hit your 5-hour limit · resets 5:30am (Europe/London)\n\
         You've hit your weekly limit · resets Nov 14, 9am (UTC)",
        "You've hit your session limit\nresets 13am (UTC)\nMCP cache resets 9am (UTC)",
        "resets 13am (UTC), then resets 7am (UTC)",
    ] {
        assert_eq!(reset(text, NOV_11_2026), None, "{text:?}");
    }
}

// About 5 MB on one line. Read linearly, all four answers take under a
// second in a debug build; reading the rest of the line again at each of the
// 200,000 limits ran past the 30 seconds (measured) and would take hours. The
// reading runs on its own thread so the test fails at the bound, not after.
#[test]
fn a_line_of_many_limits_is_read_in_time_linear_in_its_length() {
    let many = "hit your session limit x ".repeat(200_000);
    let with_a_reset = format!("{many}hit your weekly limit · resets 5:30am (UTC)");
    let (sender, answers) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let now = NOV_11_2026 + 3 * HOUR;
        let _ = sender.send((
            names_a_quota_limit(&many),
            looks_rate_limited(&many),
            reset(&many, now),
            reset(&with_a_reset, now),
        ));
    });
    let answered = answers
        .recv_timeout(Duration::from_secs(30))
        .expect("a 5 MB line of limits is read well inside 30 seconds");
    assert_eq!(
        answered,
        (true, true, None, Some("2026-11-11T05:30:00Z".to_owned()))
    );
}

#[test]
fn arbitrary_non_ascii_text_never_panics() {
    let texts = [
        "resets ５am (UTC)",
        "resets 5:3０am (UTC)",
        "resets Növ 14, 9am (UTC)",
        "resets Nov 1４, 9am (UTC)",
        "resets 9ám (UTC)",
        "resets 9am (ＵＴＣ)",
        "resets 9am\u{a0}(UTC)",
        "resets ·",
        "resets é",
        "·resets·5am·(UTC)",
        "制限に達しました · resets 5:30am (UTC)",
        "🙂resets 5am (UTC)",
        "\u{0}resets \u{0}",
        "制限 hit your 5-hour limit ·\u{a0}resets 5:30am (UTC)\n🙂resets 9am (UTC)",
        "hit your Fäble limit · resets 9am (UTC)\r\nhit your 5-hour limit · résets 5am",
        "HIT YOUR 5-HOUR LIMIT · RESETS 5:30AM (UTC)",
        "hit your 5-hour limit · resets",
        "hit your ",
    ];
    for now in [0, NOV_11_2026, DEC_31_2026, u64::MAX / 2, u64::MAX] {
        for text in texts.iter().chain([FIVE_HOUR, FABLE].iter()) {
            let _ = reset(text, now);
        }
        for message in [FIVE_HOUR, FABLE] {
            for (index, _) in message.char_indices() {
                let prefix = message.get(..index).unwrap_or_default();
                assert_eq!(reset(prefix, now), None, "{prefix:?}");
                let suffix = message.get(index..).unwrap_or_default();
                let _ = reset(suffix, now);
            }
        }
    }
    assert_eq!(
        reset(&after_a_limit("resets 5:3０am (UTC)"), NOV_11_2026),
        None
    );
    assert_eq!(
        reset("制限に達しました · resets 5:30am (UTC)", NOV_11_2026),
        None
    );
    assert_eq!(
        reset(
            "制限に達しました · You've hit your 5-hour limit · resets 5:30am (UTC)",
            NOV_11_2026
        )
        .as_deref(),
        Some("2026-11-11T05:30:00Z")
    );
    assert_eq!(reset(FIVE_HOUR, u64::MAX), None);
    assert_eq!(reset(FABLE, u64::MAX), None);
}

#[test]
fn a_reset_in_the_year_10000_gives_none() {
    assert_eq!(reset(FIVE_HOUR, JAN_1_10000), None);
    for (text, now) in [
        ("resets 5:30am (UTC)", JAN_1_10000 - HOUR),
        ("resets Jan 1, 9am (UTC)", JAN_1_10000),
        ("resets Jan 2, 9am (UTC)", JAN_1_10000 - DAY / 2),
    ] {
        assert_eq!(reset(&after_a_limit(text), now), None, "{text}");
    }
}

#[test]
fn a_reset_on_the_last_day_of_9999_is_four_digits() {
    let dec_31_9999 = JAN_1_10000 - DAY;
    for (text, now, expected) in [
        (
            FIVE_HOUR.to_owned(),
            dec_31_9999 + 3 * HOUR,
            "9999-12-31T05:30:00Z",
        ),
        (
            after_a_limit("resets 11:59pm (UTC)"),
            JAN_1_10000 - 1,
            "9999-12-31T23:59:00Z",
        ),
        (
            after_a_limit("resets Dec 31, 11pm (UTC)"),
            dec_31_9999 + 12 * HOUR,
            "9999-12-31T23:00:00Z",
        ),
        (
            after_a_limit("resets Dec 31, 11pm (UTC)"),
            JAN_1_10000 + 30 * 60,
            "9999-12-31T23:00:00Z",
        ),
        (
            after_a_limit("resets 11pm (UTC)"),
            JAN_1_10000 + 30 * 60,
            "9999-12-31T23:00:00Z",
        ),
    ] {
        assert_eq!(reset(&text, now).as_deref(), Some(expected), "{text}");
    }
}
