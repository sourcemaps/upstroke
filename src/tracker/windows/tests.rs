#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

#[cfg(test)]
mod antigravity_fates_and_windows;
#[cfg(test)]
mod antigravity_requests;
#[cfg(test)]
mod claude_accounts;
#[cfg(test)]
mod claude_requests_and_fates;
#[cfg(test)]
mod codex_requests;
#[cfg(test)]
mod document;
#[cfg(test)]
mod harness;

const ASKED_AT: u64 = 1_796_214_060;
const RECEIVED_AT: u64 = 1_796_214_049;
const AS_OF: u64 = 1_796_214_048;

fn render(pools: Vec<PoolReading>) -> String {
    let document = Document {
        asked_at: ASKED_AT,
        pools,
    };
    document.render_json().expect("the document prints")
}

fn parse(text: &str) -> serde_json::Value {
    serde_json::from_str::<serde_json::Value>(text).expect("the printed text is JSON")
}

fn read_back(pools: Vec<PoolReading>) -> serde_json::Value {
    parse(&render(pools))
}

#[test]
fn a_document_lists_every_pool_in_file_order_with_its_state() {
    document::a_document_lists_every_pool_in_file_order_with_its_state();
}

#[test]
fn the_printed_document_holds_only_printable_ascii_and_line_feeds() {
    document::the_printed_document_holds_only_printable_ascii_and_line_feeds();
}

#[test]
fn a_json_reader_gets_back_the_exact_pool_name_astral_characters_included() {
    document::a_json_reader_gets_back_the_exact_pool_name_astral_characters_included();
}

#[test]
fn a_pool_not_read_carries_a_reason_and_no_window_time_or_age() {
    document::a_pool_not_read_carries_a_reason_and_no_window_time_or_age();
}

#[test]
fn a_read_pool_always_lists_five_hour_then_week_each_with_a_state() {
    document::a_read_pool_always_lists_five_hour_then_week_each_with_a_state();
}

#[test]
fn the_twenty_reason_codes_are_these_in_this_order_and_no_two_alike() {
    document::the_twenty_reason_codes_are_these_in_this_order_and_no_two_alike();
}

#[test]
fn times_are_rfc3339_utc_to_the_second_and_the_age_is_received_less_as_of() {
    document::times_are_rfc3339_utc_to_the_second_and_the_age_is_received_less_as_of();
}

#[test]
fn a_reading_with_no_time_prints_null_for_as_of_and_age() {
    document::a_reading_with_no_time_prints_null_for_as_of_and_age();
}

#[test]
fn a_percentage_prints_as_the_number_read_never_rounded_or_scaled() {
    document::a_percentage_prints_as_the_number_read_never_rounded_or_scaled();
}

#[test]
fn each_account_is_asked_once_and_pools_on_one_directory_share_the_reading() {
    claude_accounts::each_account_is_asked_once_and_pools_on_one_directory_share_the_reading();
}

#[test]
fn alias_order_survives_an_unasked_profile() {
    claude_accounts::alias_order_survives_an_unasked_profile();
}

#[test]
fn placement_preserves_pool_slots_and_first_names() {
    claude_accounts::placement_preserves_pool_slots_and_first_names();
}

#[test]
fn placement_keeps_schema_one_output_for_unavailable_aliases() {
    claude_accounts::placement_keeps_schema_one_output_for_unavailable_aliases();
}

#[test]
fn a_pool_is_asked_under_its_profile_and_a_default_pool_under_the_inherited_directory_or_none() {
    claude_accounts::a_pool_is_asked_under_its_profile_and_a_default_pool_under_the_inherited_directory_or_none();
}

#[test]
fn each_accounts_request_has_its_own_invocation_identity() {
    claude_accounts::each_accounts_request_has_its_own_invocation_identity();
}

#[test]
fn each_accounts_request_carries_its_own_directory() {
    claude_accounts::each_accounts_request_carries_its_own_directory();
}

#[test]
fn no_pool_is_asked_and_no_runner_is_built_while_an_override_variable_is_present() {
    claude_accounts::no_pool_is_asked_and_no_runner_is_built_while_an_override_variable_is_present(
    );
}

#[test]
fn the_runner_is_built_on_the_checked_snapshot_less_every_claude_and_anthropic_name() {
    claude_accounts::the_runner_is_built_on_the_checked_snapshot_less_every_claude_and_anthropic_name();
}

#[test]
fn what_the_host_runner_composes_for_the_cli_holds_no_claude_or_anthropic_name_but_its_directory() {
    claude_accounts::what_the_host_runner_composes_for_the_cli_holds_no_claude_or_anthropic_name_but_its_directory();
}

#[test]
fn variable_names_are_matched_as_the_host_runner_matches_them() {
    claude_accounts::variable_names_are_matched_as_the_host_runner_matches_them();
}

#[test]
fn a_profile_that_is_relative_missing_not_a_directory_or_unreadable_is_not_asked() {
    claude_accounts::a_profile_that_is_relative_missing_not_a_directory_or_unreadable_is_not_asked(
    );
}

#[test]
fn a_pool_that_is_not_a_claude_code_codex_or_antigravity_subscription_is_listed_and_not_asked() {
    claude_accounts::a_pool_that_is_not_a_claude_code_codex_or_antigravity_subscription_is_listed_and_not_asked();
}

#[test]
fn under_a_container_runner_no_pool_is_asked_and_no_runner_is_built() {
    claude_accounts::under_a_container_runner_no_pool_is_asked_and_no_runner_is_built();
}

#[test]
fn under_a_container_runner_a_profiled_pool_with_no_override_is_not_asked() {
    claude_accounts::under_a_container_runner_a_profiled_pool_with_no_override_is_not_asked();
}

#[test]
fn the_seventeenth_account_is_not_asked() {
    claude_accounts::the_seventeenth_account_is_not_asked();
}

#[test]
fn profiles_are_one_account_only_when_their_text_is_equal() {
    claude_accounts::profiles_are_one_account_only_when_their_text_is_equal();
}

#[test]
fn a_pool_with_no_profile_is_not_asked_under_an_inherited_directory_that_is_not_absolute() {
    claude_accounts::a_pool_with_no_profile_is_not_asked_under_an_inherited_directory_that_is_not_absolute();
}

#[test]
fn a_timeout_and_a_failed_exit_each_have_their_own_reason() {
    claude_requests_and_fates::a_timeout_and_a_failed_exit_each_have_their_own_reason();
}

#[test]
fn output_the_runner_limited_is_too_large_whatever_its_size() {
    claude_requests_and_fates::output_the_runner_limited_is_too_large_whatever_its_size();
}

#[test]
fn output_over_the_body_limit_is_too_large_though_the_runner_did_not_limit_it() {
    claude_requests_and_fates::output_over_the_body_limit_is_too_large_though_the_runner_did_not_limit_it();
}

#[test]
fn a_runner_error_is_read_by_its_fate() {
    claude_requests_and_fates::a_runner_error_is_read_by_its_fate();
}

#[test]
fn one_accounts_failure_does_not_stop_the_next_accounts_read() {
    claude_requests_and_fates::one_accounts_failure_does_not_stop_the_next_accounts_read();
}

#[test]
fn the_request_is_the_adapters_program_with_one_fixed_line_no_prompt_no_tool_and_no_settings() {
    claude_requests_and_fates::the_request_is_the_adapters_program_with_one_fixed_line_no_prompt_no_tool_and_no_settings();
}

#[test]
fn nothing_the_cli_or_the_runner_wrote_reaches_the_document() {
    claude_requests_and_fates::nothing_the_cli_or_the_runner_wrote_reaches_the_document();
}

#[test]
fn received_at_is_read_after_each_accounts_own_call() {
    claude_requests_and_fates::received_at_is_read_after_each_accounts_own_call();
}

#[test]
fn an_answer_600_seconds_ahead_is_refused_at_once_and_read_600_seconds_later_with_age_0() {
    claude_requests_and_fates::an_answer_600_seconds_ahead_is_refused_at_once_and_read_600_seconds_later_with_age_0();
}

#[test]
fn the_unresolved_failure_names_the_pool_as_the_document_prints_it() {
    claude_requests_and_fates::the_unresolved_failure_names_the_pool_as_the_document_prints_it();
}

#[test]
fn an_unresolved_codex_start_names_codex() {
    codex_requests::an_unresolved_codex_start_names_codex();
}

#[test]
fn a_codex_pool_is_asked_once_under_the_inherited_codex_home_or_none() {
    codex_requests::a_codex_pool_is_asked_once_under_the_inherited_codex_home_or_none();
}

#[test]
fn claudes_and_codexs_default_accounts_are_two_accounts() {
    codex_requests::claudes_and_codexs_default_accounts_are_two_accounts();
}

#[test]
fn a_codex_pool_that_names_a_profile_is_not_asked() {
    codex_requests::a_codex_pool_that_names_a_profile_is_not_asked();
}

#[test]
fn a_codex_pool_is_not_asked_under_a_container_runner_or_a_relative_codex_home() {
    codex_requests::a_codex_pool_is_not_asked_under_a_container_runner_or_a_relative_codex_home();
}

#[test]
fn each_agents_override_names_stop_its_own_pools_only() {
    codex_requests::each_agents_override_names_stop_its_own_pools_only();
}

#[test]
fn each_codex_stop_name_stops_codex_pools_alone_empty_and_in_lower_case() {
    codex_requests::each_codex_stop_name_stops_codex_pools_alone_empty_and_in_lower_case();
}

#[test]
fn the_runner_is_built_once_on_the_snapshot_less_the_six_prefixes() {
    codex_requests::the_runner_is_built_once_on_the_snapshot_less_the_six_prefixes();
}

#[test]
fn the_codex_request_is_the_adapters_program_three_fixed_lines_and_a_held_input() {
    codex_requests::the_codex_request_is_the_adapters_program_three_fixed_lines_and_a_held_input();
}

#[test]
fn a_claude_code_request_holds_no_input() {
    codex_requests::a_claude_code_request_holds_no_input();
}

#[test]
fn claude_accounts_are_asked_before_codexs_and_each_agent_numbers_its_own() {
    codex_requests::claude_accounts_are_asked_before_codexs_and_each_agent_numbers_its_own();
}

#[test]
fn sixteen_claude_accounts_are_asked_with_a_codex_pool_first_or_last() {
    codex_requests::sixteen_claude_accounts_are_asked_with_a_codex_pool_first_or_last();
}

#[test]
fn a_warning_doubles_each_backslash_so_an_escape_and_its_literal_text_differ() {
    document::a_warning_doubles_each_backslash_so_an_escape_and_its_literal_text_differ();
}

#[test]
fn a_warning_holds_printable_ascii_only_so_one_line_changes_nothing() {
    document::a_warning_holds_printable_ascii_only_so_one_line_changes_nothing();
}

#[test]
fn the_antigravity_request_runs_agy_usage_json_with_empty_input_and_stripped_environment() {
    antigravity_requests::the_antigravity_request_runs_agy_usage_json_with_empty_input_and_stripped_environment();
}

#[test]
fn two_default_antigravity_pools_share_one_agy_call_and_reading() {
    antigravity_requests::two_default_antigravity_pools_share_one_agy_call_and_reading();
}

#[test]
fn claude_codex_and_antigravity_default_accounts_are_three_separate_accounts() {
    antigravity_requests::claude_codex_and_antigravity_default_accounts_are_three_separate_accounts(
    );
}

#[test]
fn an_antigravity_pool_that_names_a_profile_is_not_asked() {
    antigravity_requests::an_antigravity_pool_that_names_a_profile_is_not_asked();
}

#[test]
fn each_antigravity_stop_name_stops_antigravity_pools_empty_and_in_lower_case() {
    antigravity_requests::each_antigravity_stop_name_stops_antigravity_pools_empty_and_in_lower_case();
}

#[test]
fn antigravity_override_names_and_other_agents_override_names_are_isolated() {
    antigravity_requests::antigravity_override_names_and_other_agents_override_names_are_isolated();
}

#[test]
fn under_a_container_runner_antigravity_pools_are_not_asked() {
    antigravity_requests::under_a_container_runner_antigravity_pools_are_not_asked();
}

#[test]
fn antigravity_subprocess_failure_fates_map_to_their_unavailable_reasons() {
    antigravity_fates_and_windows::antigravity_subprocess_failure_fates_map_to_their_unavailable_reasons();
}

#[test]
fn an_unresolved_antigravity_start_names_antigravity() {
    antigravity_fates_and_windows::an_unresolved_antigravity_start_names_antigravity();
}

#[test]
fn model_windows_render_their_own_period_and_third_party_model_label() {
    antigravity_fates_and_windows::model_windows_render_their_own_period_and_third_party_model_label();
}

#[test]
fn antigravity_read_round_trips_third_party_absent_and_unreadable_states() {
    antigravity_fates_and_windows::antigravity_read_round_trips_third_party_absent_and_unreadable_states();
}
