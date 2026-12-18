#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

#[cfg(test)]
mod envelopes;
#[cfg(test)]
mod fractions_and_resets;
#[cfg(test)]
mod gemini_group;
#[cfg(test)]
mod third_party_errors;
#[cfg(test)]
mod third_party_parsing;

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

fn bucket(id: &str, window: &str, remaining_fraction: &str, reset_time: Option<&str>) -> String {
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
    envelopes::live_agy_1_5_31_compact_and_pretty_envelopes_parse_gemini_and_third_party_windows();
}

#[test]
fn unknown_sibling_keys_and_odd_non_gemini_groups_are_ignored_cleanly() {
    envelopes::unknown_sibling_keys_and_odd_non_gemini_groups_are_ignored_cleanly();
}

#[test]
fn remaining_fraction_converts_to_exact_hundredths_of_a_percent() {
    fractions_and_resets::remaining_fraction_converts_to_exact_hundredths_of_a_percent();
}

#[test]
fn whole_percent_edges_emit_json_integers_without_floating_point_noise() {
    fractions_and_resets::whole_percent_edges_emit_json_integers_without_floating_point_noise();
}

#[test]
fn invalid_or_missing_remaining_fraction_marks_only_that_window_unreadable() {
    fractions_and_resets::invalid_or_missing_remaining_fraction_marks_only_that_window_unreadable();
}

#[test]
fn unrepresentable_float_anywhere_in_document_voids_the_whole_read() {
    envelopes::unrepresentable_float_anywhere_in_document_voids_the_whole_read();
}

#[test]
fn replacement_character_anywhere_in_stdout_voids_the_read() {
    envelopes::replacement_character_anywhere_in_stdout_voids_the_read();
}

#[test]
fn duplicate_keys_at_any_depth_void_the_read() {
    envelopes::duplicate_keys_at_any_depth_void_the_read();
}

#[test]
fn non_object_roots_empty_stdout_and_trailing_tokens_void_the_read() {
    envelopes::non_object_roots_empty_stdout_and_trailing_tokens_void_the_read();
}

#[test]
fn missing_or_malformed_envelope_structure_voids_the_read() {
    envelopes::missing_or_malformed_envelope_structure_voids_the_read();
}

#[test]
fn non_success_string_status_reports_windows_unavailable_without_retaining_error_text() {
    envelopes::non_success_string_status_reports_windows_unavailable_without_retaining_error_text();
}

#[test]
fn zero_or_multiple_gemini_groups_void_the_read() {
    gemini_group::zero_or_multiple_gemini_groups_void_the_read();
}

#[test]
fn gemini_group_matches_ascii_case_insensitive_name_prefix_without_gemini_bucket_ids() {
    gemini_group::gemini_group_matches_ascii_case_insensitive_name_prefix_without_gemini_bucket_ids(
    );
}

#[test]
fn bucket_id_fallback_requires_non_empty_buckets_all_prefixed_with_gemini_dash() {
    gemini_group::bucket_id_fallback_requires_non_empty_buckets_all_prefixed_with_gemini_dash();
}

#[test]
fn malformed_or_duplicate_gemini_buckets_void_the_read() {
    gemini_group::malformed_or_duplicate_gemini_buckets_void_the_read();
}

#[test]
fn missing_buckets_become_absent_and_bucket_order_does_not_matter() {
    gemini_group::missing_buckets_become_absent_and_bucket_order_does_not_matter();
}

#[test]
fn absent_null_or_empty_reset_time_reads_none_and_future_rfc3339_reads_timestamp() {
    fractions_and_resets::absent_null_or_empty_reset_time_reads_none_and_future_rfc3339_reads_timestamp();
}

#[test]
fn invalid_or_out_of_range_reset_time_marks_only_that_window_unreadable() {
    fractions_and_resets::invalid_or_out_of_range_reset_time_marks_only_that_window_unreadable();
}

#[test]
fn third_party_group_parses_five_hour_and_weekly_buckets_with_q2_conversion_and_resets() {
    third_party_parsing::third_party_group_parses_five_hour_and_weekly_buckets_with_q2_conversion_and_resets();
}

#[test]
fn third_party_group_matches_ascii_case_insensitive_claude_name_or_all_3p_bucket_ids() {
    third_party_parsing::third_party_group_matches_ascii_case_insensitive_claude_name_or_all_3p_bucket_ids();
}

#[test]
fn absent_single_or_empty_third_party_buckets_stay_distinct_and_per_window_errors_isolate() {
    third_party_errors::absent_single_or_empty_third_party_buckets_stay_distinct_and_per_window_errors_isolate();
}

#[test]
fn multiple_or_malformed_third_party_groups_mark_model_windows_unreadable_without_voiding_gemini() {
    third_party_errors::multiple_or_malformed_third_party_groups_mark_model_windows_unreadable_without_voiding_gemini();
}

#[test]
fn group_matching_both_gemini_and_third_party_voids_the_read() {
    third_party_errors::group_matching_both_gemini_and_third_party_voids_the_read();
}
