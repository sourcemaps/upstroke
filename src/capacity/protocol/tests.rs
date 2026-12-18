#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

#[cfg(test)]
mod close;
#[cfg(test)]
mod fixtures;
#[cfg(test)]
mod framing;
#[cfg(test)]
mod requests;
#[cfg(test)]
mod roundtrip;
#[cfg(test)]
mod values_and_answers;

use self::fixtures::*;

#[test]
fn a_token_is_one_to_128_listed_characters() {
    values_and_answers::a_token_is_one_to_128_listed_characters();
}

#[test]
fn a_name_is_text_when_it_fits_and_its_digest_past_that() {
    values_and_answers::a_name_is_text_when_it_fits_and_its_digest_past_that();
}

#[test]
fn a_name_given_both_ways_or_as_text_past_the_bound_is_malformed() {
    values_and_answers::a_name_given_both_ways_or_as_text_past_the_bound_is_malformed();
}

#[test]
fn a_digest_names_the_text_it_was_made_from() {
    values_and_answers::a_digest_names_the_text_it_was_made_from();
}

#[test]
fn a_digest_is_sixty_four_lowercase_hex_digits() {
    values_and_answers::a_digest_is_sixty_four_lowercase_hex_digits();
}

#[test]
fn a_profile_is_one_to_98301_bytes() {
    values_and_answers::a_profile_is_one_to_98301_bytes();
}

#[test]
fn dollars_are_whole_millionths_on_the_wire() {
    values_and_answers::dollars_are_whole_millionths_on_the_wire();
}

#[test]
fn a_known_zero_cost_is_zero_and_an_unknown_one_is_null() {
    values_and_answers::a_known_zero_cost_is_zero_and_an_unknown_one_is_null();
}

#[test]
fn a_recorded_dollar_figure_becomes_whole_millionths_by_one_rule() {
    values_and_answers::a_recorded_dollar_figure_becomes_whole_millionths_by_one_rule();
}

#[test]
fn a_time_reads_only_in_the_one_spelling_it_is_written_in() {
    values_and_answers::a_time_reads_only_in_the_one_spelling_it_is_written_in();
}

#[test]
fn a_time_past_9999_cannot_be_built() {
    values_and_answers::a_time_past_9999_cannot_be_built();
}

#[test]
fn an_outcome_is_one_of_the_five_written_here() {
    values_and_answers::an_outcome_is_one_of_the_five_written_here();
}

#[test]
fn an_unknown_reason_code_is_kept_as_given() {
    values_and_answers::an_unknown_reason_code_is_kept_as_given();
}

#[test]
fn a_close_deny_refuses_non_null_work() {
    values_and_answers::a_close_deny_refuses_non_null_work();
}

#[test]
fn a_line_over_the_limit_is_line_too_long_whatever_it_holds() {
    framing::a_line_over_the_limit_is_line_too_long_whatever_it_holds();
}

#[test]
fn a_line_of_exactly_the_limit_is_read() {
    framing::a_line_of_exactly_the_limit_is_read();
}

#[test]
fn bytes_that_are_not_utf8_are_unreadable() {
    framing::bytes_that_are_not_utf8_are_unreadable();
}

#[test]
fn a_line_break_anywhere_is_unreadable() {
    framing::a_line_break_anywhere_is_unreadable();
}

#[test]
fn text_that_is_not_one_json_object_is_unreadable() {
    framing::text_that_is_not_one_json_object_is_unreadable();
}

#[test]
fn a_version_that_cannot_be_read_is_unreadable() {
    framing::a_version_that_cannot_be_read_is_unreadable();
}

#[test]
fn another_version_is_refused_as_that_before_type_or_members_are_judged() {
    framing::another_version_is_refused_as_that_before_type_or_members_are_judged();
}

#[test]
fn a_type_that_is_missing_repeated_or_not_text_is_malformed() {
    framing::a_type_that_is_missing_repeated_or_not_text_is_malformed();
}

#[test]
fn a_type_the_exchange_does_not_have_is_unknown_type() {
    framing::a_type_the_exchange_does_not_have_is_unknown_type();
}

#[test]
fn an_unknown_member_is_malformed() {
    framing::an_unknown_member_is_malformed();
}

#[test]
fn a_missing_member_is_malformed_even_where_null_is_allowed() {
    framing::a_missing_member_is_malformed_even_where_null_is_allowed();
}

#[test]
fn a_repeated_member_is_malformed() {
    framing::a_repeated_member_is_malformed();
}

#[test]
fn a_refusal_holds_no_text_from_the_line() {
    framing::a_refusal_holds_no_text_from_the_line();
}

#[test]
fn every_refusal_has_its_own_reason() {
    framing::every_refusal_has_its_own_reason();
}

#[test]
fn text_is_written_in_printable_ascii_one_way() {
    roundtrip::text_is_written_in_printable_ascii_one_way();
}

#[test]
fn text_reads_back_exactly_whatever_escapes_spell_it() {
    roundtrip::text_reads_back_exactly_whatever_escapes_spell_it();
}

#[test]
fn the_longest_message_of_each_type_fits_one_line() {
    roundtrip::the_longest_message_of_each_type_fits_one_line();
}

#[test]
fn every_type_renders_to_one_line_that_reads_back_equal() {
    roundtrip::every_type_renders_to_one_line_that_reads_back_equal();
}

#[test]
fn a_grant_binds_a_pool_or_nothing_and_never_a_profile_alone() {
    values_and_answers::a_grant_binds_a_pool_or_nothing_and_never_a_profile_alone();
}

#[test]
fn a_wait_names_its_time() {
    values_and_answers::a_wait_names_its_time();
}

#[test]
fn an_answer_may_rest_on_no_dated_reading() {
    values_and_answers::an_answer_may_rest_on_no_dated_reading();
}

#[test]
fn only_a_limited_close_carries_a_reset() {
    close::only_a_limited_close_carries_a_reset();
}

#[test]
fn the_rendered_lines_are_the_ones_section_27_gives() {
    roundtrip::the_rendered_lines_are_the_ones_section_27_gives();
}

#[test]
fn candidates_enforce_bounds_and_unique_agents() {
    requests::candidates_enforce_bounds_and_unique_agents();
}

#[test]
fn candidates_preserve_order_and_reject_duplicate_agents() {
    requests::candidates_preserve_order_and_reject_duplicate_agents();
}

#[test]
fn token_counts_and_usage_enforce_bounds_and_reasoning_subset() {
    close::token_counts_and_usage_enforce_bounds_and_reasoning_subset();
}

#[test]
fn a_resumed_request_requires_exactly_one_candidate() {
    requests::a_resumed_request_requires_exactly_one_candidate();
}

#[test]
fn nested_candidates_and_tokens_reject_arrays_missing_unknown_and_duplicate_keys() {
    requests::nested_candidates_and_tokens_reject_arrays_missing_unknown_and_duplicate_keys();
}

#[test]
fn a_grant_requires_agent_even_when_unbound() {
    values_and_answers::a_grant_requires_agent_even_when_unbound();
}

#[test]
fn token_counts_and_usage_enforce_wire_spelling_and_invariants() {
    close::token_counts_and_usage_enforce_wire_spelling_and_invariants();
}

#[test]
fn a_not_started_close_refuses_a_session() {
    close::a_not_started_close_refuses_a_session();
}

#[test]
fn a_close_session_follows_name_exclusivity_and_bounds() {
    close::a_close_session_follows_name_exclusivity_and_bounds();
}
