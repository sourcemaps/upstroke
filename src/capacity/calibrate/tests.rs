#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

#[cfg(test)]
mod bounds;
#[cfg(test)]
mod estimates;
#[cfg(test)]
mod pooled;
#[cfg(test)]
mod pricing;
#[cfg(test)]
mod production_guard;
#[cfg(test)]
mod sampling;
#[cfg(test)]
mod snapshots;
#[cfg(test)]
mod standings;

const POOLED_NOW: u64 = 10_000;
const WEEK_ALL: BucketScope = BucketScope::All;

fn pooled_snapshot(pools: Vec<PoolWindows>) -> WindowsSnapshot {
    capture_at(POOLED_NOW, pools)
        .windows
        .expect("captured windows")
}

fn model_row<'a>(report: &'a PooledReport, model: &str) -> &'a PooledModel {
    report
        .models
        .iter()
        .find(|row| row.model == model)
        .expect("model row")
}

fn window_report(pool: &PoolSpec, time: u64, short_bp: u32, week_bp: u32) -> PoolWindows {
    poll_reply(
        pool,
        time,
        &[
            (BucketPeriod::FiveHour, WEEK_ALL, short_bp),
            (BucketPeriod::Week, WEEK_ALL, week_bp),
        ],
    )
}

fn test_pool(name: &str, profile: Option<&str>) -> PoolSpec {
    PoolSpec {
        name: name.to_owned(),
        agent: "claude-code".to_owned(),
        kind: PoolKind::SubscriptionWindow,
        profile: profile.map(str::to_owned),
        reserve_bp: 1_000,
        monthly_allowance_micros: None,
        monthly_spent_micros: None,
        usable: true,
        held: false,
    }
}

fn capture_at(now: u64, pools: Vec<PoolWindows>) -> PollCapture {
    PollCapture {
        windows: Some(WindowsSnapshot {
            schema: SNAPSHOT_SCHEMA,
            asked_at: now,
            pools_sha256: None,
            snapshot_gen: None,
            pools,
        }),
    }
}

fn poll_reply(
    pool: &PoolSpec,
    obs: u64,
    windows: &[(BucketPeriod, BucketScope, u32)],
) -> PoolWindows {
    PoolWindows {
        pool: pool.name.clone(),
        agent: pool.agent.clone(),
        account: Some(pool.account_kind()),
        state: PoolWindowsState::Read,
        reason: None,
        received_at: Some(obs),
        as_of: Some(obs),
        model_windows: Some(ModelWindowsStatus::Read),
        windows: windows
            .iter()
            .map(|&(period, scope, used_bp)| WindowObservation {
                period,
                scope,
                state: WindowState::Read,
                used_bp: Some(used_bp),
                resets_at: Some(50_000),
            })
            .collect(),
    }
}

/// Deterministic SplitMix64 PRNG (zero external RNG dependencies).
struct SplitMix64 {
    state: u64,
}

impl SplitMix64 {
    const fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn gen_range_u64(&mut self, lo: u64, hi_inclusive: u64) -> u64 {
        assert!(lo <= hi_inclusive, "invalid range {lo}..={hi_inclusive}");
        let span = hi_inclusive - lo;
        if span == u64::MAX {
            return self.next_u64();
        }
        lo + (self.next_u64() % (span + 1))
    }
}

#[derive(Clone, Copy)]
enum QuantMode {
    Floor,
    Round,
    Ceil,
}

fn quantize_bp(burn_micros: u128, capacity_micros: u64, delta: u32, mode: QuantMode) -> u32 {
    let cap = u128::from(capacity_micros);
    let d = u128::from(delta);
    let num = burn_micros.saturating_mul(u128::from(BP_SCALE));
    let den = cap.saturating_mul(d);
    let steps = match mode {
        QuantMode::Floor => num / den,
        QuantMode::Ceil => {
            let q = num / den;
            let r = num % den;
            if r > 0 { q + 1 } else { q }
        }
        QuantMode::Round => (num.saturating_mul(2).saturating_add(den)) / (den * 2),
    };
    let bp = steps.saturating_mul(d).min(u128::from(BP_SCALE));
    u32::try_from(bp).expect("bp clamped to BP_SCALE fits in u32")
}

fn bucket_key(
    agent: &str,
    account_key: Option<&str>,
    period: BucketPeriod,
    scope: BucketScope,
) -> BucketKey {
    BucketKey {
        slot: AccountSlot {
            agent: agent.to_owned(),
            account_key_sha256: account_key.map(str::to_owned),
        },
        period,
        scope,
    }
}

fn make_sample(
    from: u64,
    to: u64,
    moved_bp: u32,
    lo_micros: u64,
    mid_micros: u64,
    hi_micros: u64,
    censored: bool,
) -> CalibrationSample {
    CalibrationSample {
        from,
        to,
        moved_bp,
        lo_micros,
        mid_micros,
        hi_micros,
        censored,
        calc_version: CALC_VERSION,
    }
}

#[test]
fn prop_13_pooled_percentage_eight_properties_over_10000_trials() {
    pooled::run_prop_13_pooled_percentage_eight_properties_over_10000_trials();
}

#[test]
fn render_budget_reconciles_whole_percent_split_and_preserves_sub_percent_markers() {
    pooled::run_render_budget_reconciles_whole_percent_split_and_preserves_sub_percent_markers();
}

#[test]
fn request_pool_unmetered_payg_and_stale_slots_excluded_from_percent_with_coverage_disclosure() {
    pooled::run_request_pool_unmetered_payg_and_stale_slots_excluded_from_percent_with_coverage_disclosure();
}

#[test]
fn model_windows_truncated_allows_present_model_and_fails_closed_for_omitted_model() {
    pooled::run_model_windows_truncated_allows_present_model_and_fails_closed_for_omitted_model();
}

#[test]
fn future_dated_alias_does_not_shadow_fresh_alias_in_pooled_report() {
    pooled::run_future_dated_alias_does_not_shadow_fresh_alias_in_pooled_report();
}

#[test]
fn five_hour_alias_is_independent_of_sibling_eligibility() {
    pooled::run_five_hour_alias_is_independent_of_sibling_eligibility();
}

#[test]
fn model_cap_from_alias_with_expired_week_all_cannot_block_a_live_route() {
    pooled::run_model_cap_from_alias_with_expired_week_all_cannot_block_a_live_route();
}

#[test]
fn prop_14_laminar_shared_coupling_matches_brute_force_and_rejects_crossing_scopes() {
    pooled::run_prop_14_laminar_shared_coupling_matches_brute_force_and_rejects_crossing_scopes();
}

#[test]
fn astra_6_3_shares_codex_windows_and_efforts_without_adding_capacity() {
    pooled::run_astra_6_3_shares_codex_windows_and_efforts_without_adding_capacity();
}

#[test]
fn burst_readiness_and_xhigh_max_strata_appear_only_when_routes_differ() {
    pooled::run_burst_readiness_and_xhigh_max_strata_appear_only_when_routes_differ();
}

#[test]
fn pooled_loader_checks_identity_generations_and_bounded_snapshot_fallbacks() {
    snapshots::run_pooled_loader_checks_identity_generations_and_bounded_snapshot_fallbacks();
}

#[test]
fn prop_22_strict_codecs_reject_arrays_duplicates_bad_versions_and_enforce_lru_1mib_bound() {
    snapshots::run_prop_22_strict_codecs_reject_arrays_duplicates_bad_versions_and_enforce_lru_1mib_bound();
}

#[test]
fn metered_standings_use_exact_sub_dollar_allowances_for_every_adapter() {
    standings::run_metered_standings_use_exact_sub_dollar_allowances_for_every_adapter();
}

#[test]
fn monthly_standings_require_both_a_metered_kind_and_an_allowance() {
    standings::run_monthly_standings_require_both_a_metered_kind_and_an_allowance();
}

#[test]
fn budget_burn_counts_eligible_bindings_once_across_same_slot_aliases() {
    standings::run_budget_burn_counts_eligible_bindings_once_across_same_slot_aliases();
}

#[test]
fn removed_binding_cannot_draw_from_a_matching_profile_digest() {
    standings::run_removed_binding_cannot_draw_from_a_matching_profile_digest();
}

#[test]
fn prop_23_production_code_contains_no_floats_clocks_or_tracker_identifier() {
    production_guard::run_prop_23_production_code_contains_no_floats_clocks_or_tracker_identifier();
}

#[test]
fn prop_01_burn_evidence_e2_fixtures_disjoint_pricing_and_evidence_classes() {
    pricing::run_prop_01_burn_evidence_e2_fixtures_disjoint_pricing_and_evidence_classes();
}

#[test]
fn astra_6_3_prices_disjoint_text_tokens_by_name_or_digest() {
    pricing::run_astra_6_3_prices_disjoint_text_tokens_by_name_or_digest();
}

#[test]
fn pricing_table_covers_every_catalogued_model_by_text_and_sha256() {
    pricing::run_pricing_table_covers_every_catalogued_model_by_text_and_sha256();
}

#[test]
fn opus_5_6_is_priced_at_its_exact_list_rates() {
    pricing::run_opus_5_6_is_priced_at_its_exact_list_rates();
}

#[test]
fn every_claude_model_is_priced_at_its_list_rates() {
    pricing::run_every_claude_model_is_priced_at_its_list_rates();
}

#[test]
fn every_codex_model_is_priced_at_its_list_rates() {
    pricing::run_every_codex_model_is_priced_at_its_list_rates();
}

#[test]
fn a_codex_close_that_may_hold_a_long_request_is_a_lower_bound() {
    pricing::run_a_codex_close_that_may_hold_a_long_request_is_a_lower_bound();
}

#[test]
fn a_reported_cost_is_capped_at_the_highest_price_its_counts_can_have() {
    pricing::run_a_reported_cost_is_capped_at_the_highest_price_its_counts_can_have();
}

#[test]
fn a_cost_is_dropped_only_when_the_lowest_price_of_its_counts_is_over_the_limit() {
    pricing::run_a_cost_is_dropped_only_when_the_lowest_price_of_its_counts_is_over_the_limit();
}

#[test]
fn a_lowest_price_is_rounded_down_before_it_is_compared_with_the_limit() {
    pricing::run_a_lowest_price_is_rounded_down_before_it_is_compared_with_the_limit();
}

#[test]
fn reasoning_tokens_are_priced_as_output_only_when_the_total_is_missing() {
    pricing::run_reasoning_tokens_are_priced_as_output_only_when_the_total_is_missing();
}

#[test]
fn every_gemini_model_is_priced_at_its_list_rates() {
    pricing::run_every_gemini_model_is_priced_at_its_list_rates();
}

#[test]
fn every_long_request_rate_is_its_list_price() {
    pricing::run_every_long_request_rate_is_its_list_price();
}

#[test]
fn only_claude_and_codex_models_have_two_cache_write_rates() {
    pricing::run_only_claude_and_codex_models_have_two_cache_write_rates();
}

#[test]
fn cache_writes_kept_for_an_unknown_time_prove_only_the_five_minute_price() {
    pricing::run_cache_writes_kept_for_an_unknown_time_prove_only_the_five_minute_price();
}

#[test]
fn a_cache_write_is_a_lower_bound_even_if_its_prices_round_to_the_same_amount() {
    pricing::run_a_cache_write_is_a_lower_bound_even_if_its_prices_round_to_the_same_amount();
}

#[test]
fn a_sonnet_close_is_checked_against_the_list_price_of_its_input() {
    pricing::run_a_sonnet_close_is_checked_against_the_list_price_of_its_input();
}

#[test]
fn an_antigravity_digest_prices_and_draws_like_its_text() {
    pricing::run_an_antigravity_digest_prices_and_draws_like_its_text();
}

#[test]
fn an_antigravity_digest_of_an_unlisted_model_has_unknown_breadth() {
    pricing::run_an_antigravity_digest_of_an_unlisted_model_has_unknown_breadth();
}

#[test]
fn a_claude_code_digest_of_an_unlisted_model_draws_the_same_buckets_as_its_text() {
    pricing::run_a_claude_code_digest_of_an_unlisted_model_draws_the_same_buckets_as_its_text();
}

#[test]
fn checked_u128_overflow_and_max_derived_price_boundaries_never_panic_or_truncate() {
    pricing::run_checked_u128_overflow_and_max_derived_price_boundaries_never_panic_or_truncate();
}

#[test]
fn quantizer_min_movement_and_bucket_scope_mapping_match_spec() {
    sampling::run_quantizer_min_movement_and_bucket_scope_mapping_match_spec();
}

#[test]
fn prop_02_lower_bound_holds_over_10000_trials() {
    bounds::run_prop_02_lower_bound_holds_over_10000_trials();
}

#[test]
fn prop_03_upper_bound_holds_without_outside_draw_over_10000_trials() {
    bounds::run_prop_03_upper_bound_holds_without_outside_draw_over_10000_trials();
}

#[test]
fn prop_04_saturated_reading_never_anchors_or_closes_interval() {
    sampling::run_prop_04_saturated_reading_never_anchors_or_closes_interval();
}

#[test]
fn prop_05_contamination_characterization_and_partial_identification() {
    bounds::run_prop_05_contamination_characterization_and_partial_identification();
}

#[test]
fn prop_06_bounded_outlier_influence_and_th13_inverted_bounds_torture() {
    bounds::run_prop_06_bounded_outlier_influence_and_th13_inverted_bounds_torture();
}

#[test]
fn prop_07_08_continuous_load_and_six_hour_per_account_cap() {
    sampling::run_prop_07_08_continuous_load_and_six_hour_per_account_cap();
}

#[test]
fn prop_09_11_yield_adapts_within_two_samples_on_cuts_and_upgrades() {
    estimates::run_prop_09_11_yield_adapts_within_two_samples_on_cuts_and_upgrades();
}

#[test]
fn prop_10_shadow_cut_detector_24h_span_restoration_and_zero_admission_mutation() {
    estimates::run_prop_10_shadow_cut_detector_24h_span_restoration_and_zero_admission_mutation();
}

#[test]
fn prop_12_epoch_jitter_falling_meter_and_clock_regression_hardening() {
    sampling::run_prop_12_epoch_jitter_falling_meter_and_clock_regression_hardening();
}

#[test]
fn shipped_priors_t3_ratio_chain_and_five_percent_stability_gate() {
    estimates::run_shipped_priors_t3_ratio_chain_and_five_percent_stability_gate();
}

#[test]
fn capability_breadth_ranks_narrower_hosted_3p_below_full_claude() {
    standings::run_capability_breadth_ranks_narrower_hosted_3p_below_full_claude();
}
