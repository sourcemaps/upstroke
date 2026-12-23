#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::collections::BTreeSet;

use super::*;
use crate::capacity::protocol::Token;
use crate::catalog::known_models;

fn tok(text: &str) -> Token {
    Token::new(text).expect("valid test token")
}

fn tc(n: u64) -> Option<TokenCount> {
    Some(TokenCount::new(n).expect("valid token count"))
}

fn digest_of(model: &str) -> Name {
    Name::from_sha256(&Name::of(model).sha256()).expect("valid sha256 digest")
}

fn close_msg(outcome: Outcome, cost: Option<u64>, tokens: Option<TokenUsage>) -> Close {
    Close::new(
        tok("g-0001"),
        outcome,
        cost.map(|c| UsdMicros::new(c).expect("valid cost")),
        tokens,
        None,
    )
    .expect("valid close")
}

pub(super) fn run_prop_01_burn_evidence_e2_fixtures_disjoint_pricing_and_evidence_classes() {
    // E1 exact pricing for claude-opus-5-5: (4_000, 8_000, 200, 20_000)
    // in=100k ($0.40), cw=50k ($0.40), cr=500k ($0.10), out=20k ($0.40) => $1.30 = 1_300_000
    let opus_5_5 = Name::of("claude-opus-5-5");
    let opus_rates =
        lookup_model_rates("claude-code", &opus_5_5).expect("claude-opus-5-5 exact rates");
    assert_eq!(
        (
            opus_rates.input_nano,
            opus_rates.cache_write_nano,
            opus_rates.cache_read_nano,
            opus_rates.output_nano,
        ),
        (4_000, 8_000, 200, 20_000)
    );
    let full_tokens = TokenUsage::new(tc(100_000), tc(20_000), tc(50_000), tc(500_000), None)
        .expect("valid tokens");
    let with_reasoning =
        TokenUsage::new(tc(100_000), tc(20_000), tc(50_000), tc(500_000), tc(15_000))
            .expect("valid tokens with reasoning");
    assert_eq!(price_tokens(&full_tokens, opus_rates), Some(1_300_000));
    assert_eq!(
        price_tokens(&with_reasoning, opus_rates),
        Some(1_300_000),
        "reasoning_output is a subset of output and must never be added"
    );

    // E1 exact pricing for claude-fable-5-2: (8_000, 16_000, 200, 40_000)
    // in=100k ($0.80), cw=50k ($0.80), cr=500k ($0.10), out=20k ($0.80) => $2.50 = 2_500_000
    let fable = Name::of("claude-fable-5-2");
    let fable_rates =
        lookup_model_rates("claude-code", &fable).expect("claude-fable-5-2 exact rates");
    assert_eq!(price_tokens(&full_tokens, fable_rates), Some(2_500_000));

    // Outcome::NotStarted always maps to NotStarted even with cost and tokens present.
    let not_started = close_msg(Outcome::NotStarted, Some(1_300_000), Some(full_tokens));
    assert_eq!(
        burn_evidence("claude-code", &opus_5_5, &not_started),
        BurnEvidence::NotStarted
    );

    // claude-code with Some(c) + Some(t) + ExactModel:
    // complete tokens -> Complete(c.min(p))
    let over_reported = close_msg(Outcome::Held, Some(1_800_000), Some(full_tokens));
    assert_eq!(
        burn_evidence("claude-code", &opus_5_5, &over_reported),
        BurnEvidence::Complete(1_300_000)
    );
    let under_reported = close_msg(Outcome::Held, Some(1_100_000), Some(full_tokens));
    assert_eq!(
        burn_evidence("claude-code", &opus_5_5, &under_reported),
        BurnEvidence::Complete(1_100_000)
    );

    // Partial tokens for claude-code (missing cache_creation_input): p = 900_000.
    let partial_no_cw =
        TokenUsage::new(tc(100_000), tc(20_000), None, tc(500_000), None).expect("partial tokens");
    assert!(!tokens_complete("claude-code", &partial_no_cw));
    assert!(tokens_complete("antigravity", &partial_no_cw));
    assert_eq!(
        burn_evidence(
            "claude-code",
            &opus_5_5,
            &close_msg(Outcome::Held, Some(1_000_000), Some(partial_no_cw))
        ),
        BurnEvidence::Complete(1_000_000),
        "c >= p accepts reported cost for partial tokens"
    );
    assert_eq!(
        burn_evidence(
            "claude-code",
            &opus_5_5,
            &close_msg(Outcome::Held, Some(899_999), Some(partial_no_cw))
        ),
        BurnEvidence::Unknown,
        "c < p contradicts partial token lower bound"
    );

    // Any adapter with Some(c) and tokens == None -> Complete(c), even for unknown model.
    let unknown_model = Name::of("unlisted-future-model");
    for agent in ["claude-code", "codex", "antigravity", "copilot"] {
        assert_eq!(
            burn_evidence(
                agent,
                &unknown_model,
                &close_msg(Outcome::Held, Some(750_000), None)
            ),
            BurnEvidence::Complete(750_000)
        );
    }

    // cost == None and Some(t):
    // TierFallback -> Unknown
    assert_eq!(
        burn_evidence(
            "codex",
            &unknown_model,
            &close_msg(Outcome::Held, None, Some(full_tokens))
        ),
        BurnEvidence::Unknown
    );
    // antigravity complete (without cache_creation_input) -> Complete(p), effort-suffixed!
    let agy_opus_high = Name::of("claude-opus-5-5-high");
    assert_eq!(
        burn_evidence(
            "antigravity",
            &agy_opus_high,
            &close_msg(Outcome::Held, None, Some(partial_no_cw))
        ),
        BurnEvidence::Complete(900_000)
    );
    // antigravity missing cache_read_input -> LowerBound(p)
    let agy_partial =
        TokenUsage::new(tc(100_000), tc(20_000), None, None, None).expect("agy partial");
    assert!(!tokens_complete("antigravity", &agy_partial));
    assert_eq!(
        burn_evidence(
            "antigravity",
            &agy_opus_high,
            &close_msg(Outcome::Held, None, Some(agy_partial))
        ),
        BurnEvidence::LowerBound(800_000)
    );
    // codex missing cache_creation_input -> LowerBound(p)
    let codex_model = Name::of("gpt-6-astra");
    assert_eq!(
        burn_evidence(
            "codex",
            &codex_model,
            &close_msg(Outcome::Held, None, Some(partial_no_cw))
        ),
        BurnEvidence::LowerBound(2_500_000)
    );
    // Both None -> Unknown
    assert_eq!(
        burn_evidence("codex", &codex_model, &close_msg(Outcome::Held, None, None)),
        BurnEvidence::Unknown
    );
}

pub(super) fn run_astra_6_3_prices_disjoint_text_tokens_by_name_or_digest() {
    use BurnEvidence::{Complete, LowerBound, Unknown};

    let usage = |cache_write| {
        TokenUsage::new(tc(1_000), tc(10), cache_write, tc(100), tc(5)).expect("valid token usage")
    };
    let row = codex_rates("gpt-6.3-astra", 8_000, 10_000, 20_000, 400, 40_000);
    for name in [Name::of("gpt-6.3-astra"), digest_of("gpt-6.3-astra")] {
        assert_eq!(lookup_model_rates("codex", &name), Some(row));
        for (cost, tokens, expected) in [
            // The writes are worth 500 micros at the low rate and 1,000 at the high one.
            (None, Some(usage(tc(50))), LowerBound(8_940)),
            (None, Some(usage(tc(0))), Complete(8_440)),
            (None, Some(usage(None)), LowerBound(8_440)),
            (None, None, Unknown),
            (Some(77), Some(usage(tc(50))), Complete(77)),
        ] {
            let close = close_msg(Outcome::Held, cost, tokens);
            assert_eq!(
                burn_evidence("codex", &name, &close),
                expected,
                "{name:?}, cost {cost:?}, {tokens:?}"
            );
        }
    }
}

pub(super) fn run_pricing_table_covers_every_catalogued_model_by_text_and_sha256() {
    assert_eq!(MODEL_RATES.len(), 20);
    let mut seen = BTreeSet::new();
    for entry in MODEL_RATES {
        assert!(seen.insert(entry.model), "duplicate model {}", entry.model);
        assert!(entry.input_nano <= MAX_RATE_NANO_PER_TOKEN);
        assert!(entry.cache_write_nano <= MAX_RATE_NANO_PER_TOKEN);
        assert!(entry.cache_read_nano <= MAX_RATE_NANO_PER_TOKEN);
        assert!(entry.output_nano <= MAX_RATE_NANO_PER_TOKEN);
    }

    let catalog_models: BTreeSet<&str> = CATALOG.iter().map(|e| e.model).collect();
    assert_eq!(seen, catalog_models, "MODEL_RATES must match CATALOG 1:1");

    for entry in CATALOG {
        let text_name = Name::of(entry.model);
        let digest_name = Name::from_sha256(&text_name.sha256()).expect("valid sha256");
        let from_text =
            lookup_model_rates(entry.agent, &text_name).expect("catalogued model priced by text");
        let from_digest = lookup_model_rates(entry.agent, &digest_name)
            .expect("catalogued model priced by sha256");
        assert_eq!(from_text, from_digest);
        assert_eq!(from_text.model, entry.model);
        assert_eq!(
            rate_quality(entry.agent, &text_name),
            RateQuality::ExactModel
        );
        assert_eq!(
            rate_quality(entry.agent, &digest_name),
            RateQuality::ExactModel
        );

        if entry.agent == "antigravity" {
            for effort in Effort::ALL {
                let suffixed = format!("{}-{effort}", entry.model);
                let s_text = Name::of(&suffixed);
                let s_digest = Name::from_sha256(&s_text.sha256()).expect("valid sha256");
                assert_eq!(
                    lookup_model_rates("antigravity", &s_text),
                    Some(from_text),
                    "antigravity text {suffixed}"
                );
                assert_eq!(
                    lookup_model_rates("antigravity", &s_digest),
                    Some(from_text),
                    "antigravity sha256 {suffixed}"
                );
            }
        }
    }

    // Effort suffix stripping is Antigravity-only.
    let non_agy_suffixed = Name::of("claude-opus-5-5-high");
    let non_agy_digest =
        Name::from_sha256(&non_agy_suffixed.sha256()).expect("valid sha256 digest");
    assert_eq!(lookup_model_rates("claude-code", &non_agy_suffixed), None);
    assert_eq!(lookup_model_rates("claude-code", &non_agy_digest), None);
    assert_eq!(
        rate_quality("claude-code", &non_agy_suffixed),
        RateQuality::TierFallback
    );
}

pub(super) fn run_opus_5_6_is_priced_at_its_exact_list_rates() {
    assert_eq!(
        lookup_model_rates("claude-code", &Name::of("claude-opus-5-6")),
        Some(anthropic_rates(
            "claude-opus-5-6",
            4_000,
            5_000,
            8_000,
            200,
            20_000
        ))
    );
}

pub(super) fn run_every_claude_model_is_priced_at_its_list_rates() {
    let priced: Vec<_> = MODEL_RATES
        .iter()
        .filter(|row| row.model.starts_with("claude-"))
        .map(|row| {
            (
                row.model,
                row.input_nano,
                row.cache_write_min_nano,
                row.cache_write_nano,
                row.cache_read_nano,
                row.output_nano,
            )
        })
        .collect();
    // Input, five-minute cache write, one-hour cache write, cache read and output.
    assert_eq!(
        priced,
        [
            ("claude-opus-5-5", 4_000, 5_000, 8_000, 200, 20_000),
            ("claude-fable-5-2", 8_000, 10_000, 16_000, 200, 40_000),
            ("claude-opus-5-6", 4_000, 5_000, 8_000, 200, 20_000),
            ("claude-opus-5", 5_000, 6_250, 10_000, 500, 25_000),
            ("claude-opus-4-8", 5_000, 6_250, 10_000, 500, 25_000),
            ("claude-sonnet-5-5", 2_000, 2_500, 4_000, 100, 10_000),
            ("claude-sonnet-5", 2_000, 2_500, 4_000, 200, 10_000),
            ("claude-sonnet-4-5", 3_000, 3_750, 6_000, 300, 15_000),
            ("claude-haiku-4-5", 1_000, 1_250, 2_000, 100, 5_000),
        ]
    );
}

/// Model, input, lowest cache write, highest cache write, cache read, output and
/// `short_request_max`.
type ListedRow = (&'static str, u64, u64, u64, u64, u64, Option<u64>);

fn listed_rows(wanted: impl Fn(&str) -> bool) -> Vec<ListedRow> {
    MODEL_RATES
        .iter()
        .filter(|row| wanted(row.model))
        .map(|row| {
            (
                row.model,
                row.input_nano,
                row.cache_write_min_nano,
                row.cache_write_nano,
                row.cache_read_nano,
                row.output_nano,
                row.short_request_max,
            )
        })
        .collect()
}

pub(super) fn run_every_codex_model_is_priced_at_its_list_rates() {
    let codex = known_models("codex");
    let limit = Some(272_000);
    // Input, 30-minute cache write, 12-hour cache write, cache read and output.
    assert_eq!(
        listed_rows(|model| codex.contains(&model)),
        [
            ("gpt-5.6-sol", 5_000, 6_250, 12_500, 500, 30_000, limit),
            ("gpt-6-astra", 10_000, 12_500, 25_000, 1_000, 50_000, limit),
            ("gpt-6.2-sol", 2_000, 2_500, 5_000, 100, 10_000, limit),
            ("gpt-6.2-astra", 8_000, 10_000, 20_000, 400, 40_000, limit),
            ("gpt-6.3-astra", 8_000, 10_000, 20_000, 400, 40_000, limit),
        ]
    );
}

pub(super) fn run_a_codex_close_that_may_hold_a_long_request_is_a_lower_bound() {
    use BurnEvidence::{Complete, LowerBound};

    let evidence = |agent, model, (input, cache_read), cost| {
        let tokens = TokenUsage::new(tc(input), tc(10), tc(0), tc(cache_read), None)
            .expect("valid token usage");
        let close = close_msg(Outcome::Held, cost, Some(tokens));
        burn_evidence(agent, &Name::of(model), &close)
    };
    // Input and cache reads: 272,000 tokens in all, then one more.
    let (at_limit, over_limit) = ((271_900, 100), (271_901, 100));
    for (counts, cost, expected) in [
        (at_limit, None, Complete(2_175_640)),
        (over_limit, None, LowerBound(2_175_648)),
        ((1_000, 271_000), None, Complete(116_800)),
        ((1_000, 271_001), None, LowerBound(116_800)),
        (over_limit, Some(77), Complete(77)),
    ] {
        let actual = evidence("codex", "gpt-6.3-astra", counts, cost);
        assert_eq!(actual, expected, "{counts:?}, cost {cost:?}");
    }
    for model in known_models("codex") {
        let pair = [at_limit, over_limit].map(|counts| evidence("codex", model, counts, None));
        assert!(
            matches!(pair, [Complete(_), LowerBound(_)]),
            "{model}: {pair:?}"
        );
    }
    // This row has no limit.
    let unlimited = evidence("copilot", "gpt-5.3-codex", over_limit, None);
    assert_eq!(unlimited, Complete(475_984));
}

pub(super) fn run_a_reported_cost_is_capped_at_the_highest_price_its_counts_can_have() {
    use BurnEvidence::Complete;

    // Model, input, output, cache reads, cost and evidence.
    for (model, input, output, cache_read, cost, expected) in [
        // Within the request limit the cap is at the listed rates.
        ("gpt-6.3-astra", 200_000, 1_000, 0, 1_640_000, 1_640_000),
        ("gpt-6.3-astra", 200_000, 1_000, 0, 1_640_001, 1_640_000),
        // One request may have held all 300,000 tokens, at long-request rates.
        ("gpt-6.3-astra", 300_000, 1_000, 0, 4_860_000, 4_860_000),
        ("gpt-6.3-astra", 300_000, 1_000, 0, 4_860_001, 4_860_000),
        ("gpt-6.2-astra", 300_000, 1_000, 0, 4_860_000, 4_860_000),
        ("gpt-6.2-astra", 300_000, 1_000, 0, 4_860_001, 4_860_000),
        // One cache read is worth a fifth of a micro-dollar, which rounds down.
        ("claude-opus-5-6", 0, 0, 1, 1, 0),
        ("claude-opus-5-6", 0, 0, 1, 2, 0),
    ] {
        let tokens = TokenUsage::new(tc(input), tc(output), tc(0), tc(cache_read), None)
            .expect("valid token usage");
        let close = close_msg(Outcome::Held, Some(cost), Some(tokens));
        assert_eq!(
            burn_evidence("claude-code", &Name::of(model), &close),
            Complete(expected),
            "{model}, cost {cost}, {tokens:?}"
        );
    }
}

pub(super) fn run_a_cost_is_dropped_only_when_the_lowest_price_of_its_counts_is_over_the_limit() {
    use BurnEvidence::{Complete, Unknown};

    // Model and cost.
    let gemini = ("gemini-3.1-pro", 600_000_000_000);
    let opus = ("claude-opus-5-6", 800_000_000_000);
    // Input, cache writes and evidence.
    for ((model, cost), input, writes, expected) in [
        // A million input tokens cost $2 in short requests and $4 in long ones.
        (gemini, 300_000_000_000, 0, Complete(600_000_000_000)),
        (gemini, 500_000_000_000, 0, Complete(600_000_000_000)),
        (gemini, 500_000_000_001, 0, Unknown),
        // A million writes cost $5 if kept for five minutes and $8 for an hour.
        (opus, 0, 150_000_000_000, Complete(800_000_000_000)),
        (opus, 0, 200_000_000_000, Complete(800_000_000_000)),
        (opus, 0, 200_000_000_001, Unknown),
    ] {
        let tokens =
            TokenUsage::new(tc(input), tc(0), tc(writes), tc(0), None).expect("valid token usage");
        let close = close_msg(Outcome::Held, Some(cost), Some(tokens));
        assert_eq!(
            burn_evidence("claude-code", &Name::of(model), &close),
            expected,
            "{model}, cost {cost}, {tokens:?}"
        );
    }
}

pub(super) fn run_a_lowest_price_is_rounded_down_before_it_is_compared_with_the_limit() {
    use BurnEvidence::{Complete, Unknown};

    // Input, cache writes, cache reads and evidence.
    for (input, writes, reads, expected) in [
        // The input or the writes alone are worth exactly $1,000,000 at the lowest
        // rates, and each cache read adds 0.2 micro-dollars.
        (250_000_000_000, 0, 4, Complete(800_000_000_000)),
        (250_000_000_000, 0, 5, Unknown),
        (0, 200_000_000_000, 4, Complete(800_000_000_000)),
        (0, 200_000_000_000, 5, Unknown),
    ] {
        let tokens = TokenUsage::new(tc(input), tc(0), tc(writes), tc(reads), None)
            .expect("valid token usage");
        let close = close_msg(Outcome::Held, Some(800_000_000_000), Some(tokens));
        assert_eq!(
            burn_evidence("claude-code", &Name::of("claude-opus-5-6"), &close),
            expected,
            "{tokens:?}"
        );
    }
}

pub(super) fn run_reasoning_tokens_are_priced_as_output_only_when_the_total_is_missing() {
    use BurnEvidence::{Complete, LowerBound, Unknown};

    // Agent, model and input.
    let codex = ("codex", "gpt-6.2-sol", tc(160_000));
    let opus = ("claude-code", "claude-opus-5-6", tc(1_000));
    // Cost, output, reasoning and evidence.
    for ((agent, model, input), cost, output, reasoning, expected) in [
        // The input is worth 320,000 micros and 8,000 output tokens are worth 80,000.
        (codex, None, None, tc(8_000), LowerBound(400_000)),
        (codex, None, tc(8_000), tc(8_000), Complete(400_000)),
        (codex, None, tc(8_000), None, Complete(400_000)),
        // The counts are worth at least 24,000 micros, so a lower cost contradicts them.
        (opus, Some(23_999), None, tc(1_000), Unknown),
        (opus, Some(24_000), None, tc(1_000), Complete(24_000)),
    ] {
        let tokens =
            TokenUsage::new(input, output, tc(0), tc(0), reasoning).expect("valid token usage");
        let close = close_msg(Outcome::Held, cost, Some(tokens));
        assert_eq!(
            burn_evidence(agent, &Name::of(model), &close),
            expected,
            "{model}, cost {cost:?}, {tokens:?}"
        );
    }
}

pub(super) fn run_every_gemini_model_is_priced_at_its_list_rates() {
    use BurnEvidence::{Complete, LowerBound};

    let limit = Some(200_000);
    // Input, the one cache-write rate twice, cache read and output.
    assert_eq!(
        listed_rows(|model| model.starts_with("gemini-")),
        [
            ("gemini-3.1-pro", 2_000, 2_000, 2_000, 200, 12_000, limit),
            ("gemini-4-hydrogen", 1_500, 1_500, 1_500, 75, 7_500, None),
            ("gemini-4-carbon", 4_000, 4_000, 4_000, 200, 20_000, None),
            ("gemini-4-neon", 3_000, 3_000, 3_000, 150, 15_000, None),
        ]
    );
    for (input, cache_write, expected) in [
        (200_000, 0, Complete(400_120)),
        (200_001, 0, LowerBound(400_122)),
        // Cache writes count towards the limit too.
        (100_000, 100_001, LowerBound(400_122)),
    ] {
        let tokens = TokenUsage::new(tc(input), tc(10), tc(cache_write), tc(0), None)
            .expect("valid token usage");
        let close = close_msg(Outcome::Held, None, Some(tokens));
        assert_eq!(
            burn_evidence("copilot", &Name::of("gemini-3.1-pro"), &close),
            expected,
            "{tokens:?}"
        );
    }
}

pub(super) fn run_every_long_request_rate_is_its_list_price() {
    let long: Vec<_> = MODEL_RATES
        .into_iter()
        .filter(|row| row.short_request_max.is_some())
        .map(long_request_rates)
        .map(|row| {
            (
                row.model,
                row.input_nano,
                row.cache_write_min_nano,
                row.cache_write_nano,
                row.cache_read_nano,
                row.output_nano,
            )
        })
        .collect();
    // Input, lowest cache write, highest cache write, cache read and output.
    assert_eq!(
        long,
        [
            ("gpt-5.6-sol", 10_000, 12_500, 25_000, 1_000, 45_000),
            ("gpt-6-astra", 20_000, 25_000, 50_000, 2_000, 75_000),
            ("gpt-6.2-sol", 4_000, 5_000, 10_000, 200, 15_000),
            ("gpt-6.2-astra", 16_000, 20_000, 40_000, 800, 60_000),
            ("gpt-6.3-astra", 16_000, 20_000, 40_000, 800, 60_000),
            ("gemini-3.1-pro", 4_000, 4_000, 4_000, 400, 18_000),
        ]
    );
}

pub(super) fn run_only_claude_and_codex_models_have_two_cache_write_rates() {
    let codex = known_models("codex");
    for row in MODEL_RATES {
        assert_eq!(
            row.cache_write_min_nano != row.cache_write_nano,
            row.model.starts_with("claude-") || codex.contains(&row.model),
            "{}",
            row.model
        );
    }
}

pub(super) fn run_cache_writes_kept_for_an_unknown_time_prove_only_the_five_minute_price() {
    use BurnEvidence::{Complete, LowerBound, Unknown};

    let usage = |input, output, cache_write, cache_read| {
        TokenUsage::new(input, output, cache_write, cache_read, None).expect("valid token usage")
    };
    // The writes are worth $0.50 if kept for five minutes and $0.80 for an hour.
    let complete = usage(tc(1_000), tc(1_000), tc(100_000), tc(0));
    let writes = |count| usage(None, None, tc(count), None);
    let no_writes = usage(tc(1_000), tc(1_000), tc(0), tc(0));
    for (cost, tokens, expected) in [
        (None, complete, LowerBound(524_000)),
        (None, writes(100_000), LowerBound(500_000)),
        (None, no_writes, Complete(24_000)),
        (Some(524_000), complete, Complete(524_000)),
        (Some(824_000), complete, Complete(824_000)),
        (Some(524_000), writes(100_000), Complete(524_000)),
        (Some(500_000), writes(100_000), Complete(500_000)),
        (Some(499_999), writes(100_000), Unknown),
        // Only the one-hour price is over the cap, then both prices are.
        (None, writes(150_000_000_000), LowerBound(750_000_000_000)),
        (None, writes(1_000_000_000_000), Unknown),
    ] {
        let close = close_msg(Outcome::Held, cost, Some(tokens));
        assert_eq!(
            burn_evidence("claude-code", &Name::of("claude-opus-5-6"), &close),
            expected,
            "cost {cost:?}, {tokens:?}"
        );
    }
}

pub(super) fn run_a_cache_write_is_a_lower_bound_even_if_its_prices_round_to_the_same_amount() {
    use BurnEvidence::{Complete, LowerBound};

    // Cache writes and evidence.
    for (writes, expected) in [
        // Worth 105,000.8 micros.
        (0, Complete(105_000)),
        // Worth 105,002.05 micros if kept for five minutes and 105,002.8 for an hour.
        (1, LowerBound(105_002)),
    ] {
        let tokens = TokenUsage::new(tc(100_000), tc(1_000), tc(writes), tc(8), None)
            .expect("valid token usage");
        let close = close_msg(Outcome::Held, None, Some(tokens));
        assert_eq!(
            burn_evidence("claude-code", &Name::of("claude-haiku-4-5"), &close),
            expected,
            "{writes} cache writes"
        );
    }
}

pub(super) fn run_a_sonnet_close_is_checked_against_the_list_price_of_its_input() {
    // Worth $0.20 at $2 per million tokens.
    let input = TokenUsage::new(tc(100_000), None, None, None, None).expect("valid input tokens");
    for model in ["claude-sonnet-5-5", "claude-sonnet-5"] {
        for (cost, expected) in [
            (None, BurnEvidence::LowerBound(200_000)),
            (Some(250_000), BurnEvidence::Complete(250_000)),
        ] {
            let close = close_msg(Outcome::Held, cost, Some(input));
            assert_eq!(
                burn_evidence("claude-code", &Name::of(model), &close),
                expected,
                "{model} with cost {cost:?}"
            );
        }
    }
}

pub(super) fn run_an_antigravity_digest_prices_and_draws_like_its_text() {
    for entry in MODEL_RATES {
        let (text, digest) = (Name::of(entry.model), digest_of(entry.model));
        assert_eq!(
            lookup_model_rates("antigravity", &digest),
            Some(entry),
            "{}",
            entry.model
        );
        assert_eq!(
            buckets_for_model("antigravity", &digest),
            buckets_for_model("antigravity", &text),
            "{}",
            entry.model
        );
    }
}

pub(super) fn run_an_antigravity_digest_of_an_unlisted_model_has_unknown_breadth() {
    let breadth = |model| capability_breadth("antigravity", &digest_of(model));
    assert_eq!(breadth("claude-opus-5-6"), u32::MAX);
    assert_eq!(breadth("claude-opus-5-5"), 6);
    // An effort suffix still resolves to its model.
    assert_eq!(breadth("gemini-4-neon-xhigh"), 11);
    for entry in MODEL_RATES {
        let listed = CATALOG
            .iter()
            .any(|row| row.agent == "antigravity" && row.model == entry.model);
        let text = capability_breadth("antigravity", &Name::of(entry.model));
        let expected = if listed { text } else { u32::MAX };
        assert_eq!(breadth(entry.model), expected, "{}", entry.model);
    }
}

pub(super) fn run_a_claude_code_digest_of_an_unlisted_model_draws_the_same_buckets_as_its_text() {
    let model = "claude-sonnet-5-5";
    assert_eq!(lookup("claude-code", model), None);
    for name in [Name::of(model), digest_of(model)] {
        assert_eq!(
            buckets_for_model("claude-code", &name),
            [
                (BucketPeriod::FiveHour, BucketScope::All),
                (BucketPeriod::Week, BucketScope::All),
                (BucketPeriod::Week, BucketScope::Model(ModelScope::Sonnet)),
            ],
            "{name:?}"
        );
    }
}

pub(super) fn run_checked_u128_overflow_and_max_derived_price_boundaries_never_panic_or_truncate() {
    // Exact MAX_GRANT_BURN_MICROS boundary: 1_000_000_000_000 tokens * 1_000 nano / 1_000 = 10^12
    let exact_rates = rates("boundary-exact", 1_000, 0, 0, 0);
    let max_in = TokenUsage::new(tc(1_000_000_000_000), None, None, None, None)
        .expect("MAX_TOKENS is valid");
    assert_eq!(
        price_tokens(&max_in, exact_rates),
        Some(MAX_GRANT_BURN_MICROS)
    );

    // One micro-dollar past MAX_GRANT_BURN_MICROS -> None
    let over_by_one =
        TokenUsage::new(tc(1_000_000_000_000), tc(1), None, None, None).expect("valid tokens");
    let over_rates = rates("boundary-over", 1_000, 0, 0, 1_000);
    assert_eq!(price_tokens(&over_by_one, over_rates), None);

    // Max tokens on all 4 fields at MAX_RATE_NANO_PER_TOKEN -> None (never wraps/panics)
    let huge_tokens = TokenUsage::new(
        tc(1_000_000_000_000),
        tc(1_000_000_000_000),
        tc(1_000_000_000_000),
        tc(1_000_000_000_000),
        None,
    )
    .expect("valid huge tokens");
    let max_rates = rates(
        "max-rates",
        MAX_RATE_NANO_PER_TOKEN,
        MAX_RATE_NANO_PER_TOKEN,
        MAX_RATE_NANO_PER_TOKEN,
        MAX_RATE_NANO_PER_TOKEN,
    );
    assert_eq!(price_tokens(&huge_tokens, max_rates), None);

    // Rate above MAX_RATE_NANO_PER_TOKEN -> None
    let bad_rate = rates("bad", MAX_RATE_NANO_PER_TOKEN + 1, 0, 0, 0);
    let one_tok = TokenUsage::new(tc(1), None, None, None, None).expect("1 token");
    assert_eq!(price_tokens(&one_tok, bad_rate), None);
    assert_eq!(
        price_tokens(&one_tok, rates("max-u64", u64::MAX, 0, 0, 0)),
        None
    );

    // claude-code with cost + overflowing tokens -> Unknown
    let opus_5_5 = Name::of("claude-opus-5-5");
    assert_eq!(
        burn_evidence(
            "claude-code",
            &opus_5_5,
            &close_msg(Outcome::Held, Some(100_000), Some(huge_tokens))
        ),
        BurnEvidence::Unknown
    );

    // interval_burn overflow across grants -> returns None instead of panicking or wrapping
    let key = bucket_key(
        "claude-code",
        None,
        BucketPeriod::FiveHour,
        BucketScope::All,
    );
    let overflow_ledger = LedgerView {
        grants_given: 2,
        last_closed_seq: 2,
        open: Vec::new(),
        closed: vec![
            ClosedGrantView {
                seq: 1,
                agent: "claude-code".to_owned(),
                pool_sha256: None,
                model: opus_5_5.clone(),
                grant_at: 100,
                closed_at: 200,
                expected_micros: None,
                evidence: BurnEvidence::Complete(u64::MAX),
                outcome: Outcome::Held,
            },
            ClosedGrantView {
                seq: 2,
                agent: "claude-code".to_owned(),
                pool_sha256: None,
                model: opus_5_5,
                grant_at: 250,
                closed_at: 350,
                expected_micros: None,
                evidence: BurnEvidence::Complete(1),
                outcome: Outcome::Held,
            },
        ],
    };
    assert_eq!(interval_burn(&key, 0, 1_000, &overflow_ledger, 1_000), None);

    // Extreme compute_frontier samples & timestamps never panic or exceed MAX_CAPACITY_MICROS
    let extreme_samples = [
        make_sample(
            0,
            1_000,
            800,
            MAX_GRANT_BURN_MICROS,
            MAX_GRANT_BURN_MICROS,
            MAX_GRANT_BURN_MICROS,
            false,
        ),
        make_sample(
            1_000,
            2_000,
            800,
            MAX_GRANT_BURN_MICROS,
            MAX_GRANT_BURN_MICROS,
            MAX_GRANT_BURN_MICROS,
            false,
        ),
        make_sample(
            2_000,
            3_000,
            800,
            MAX_GRANT_BURN_MICROS,
            MAX_GRANT_BURN_MICROS,
            MAX_GRANT_BURN_MICROS,
            false,
        ),
    ];
    let est = compute_frontier(
        &extreme_samples,
        WindowQuantum::WholePercent,
        MAX_CAPACITY_MICROS,
        BucketPeriod::FiveHour,
        3_000,
    );
    assert_eq!(est.size_micros, Some(MAX_CAPACITY_MICROS));
    assert_eq!(est.lower_micros, Some(MAX_CAPACITY_MICROS));
    assert_eq!(est.upper_micros, Some(MAX_CAPACITY_MICROS));
    assert!(est.route_capacity_micros <= MAX_CAPACITY_MICROS);

    // Extreme stability gate & weekly prior scaling never overflow
    assert_eq!(maybe_republish_weight(Some(u64::MAX), u64::MAX), None);
    assert_eq!(maybe_republish_weight(Some(u64::MAX), 0), Some(0));
    let (wk_prior, _) = weekly_prior_micros(
        "claude-code",
        BucketScope::All,
        Some(&est),
        &[RatioPair {
            from: 0,
            to: 1_000,
            moved_5h_bp: 1_000,
            moved_week_bp: 10,
            ratio_millis: MAX_RATIO_MILLIS,
        }],
        3_000,
    );
    assert_eq!(wk_prior, MAX_CAPACITY_MICROS);
}
