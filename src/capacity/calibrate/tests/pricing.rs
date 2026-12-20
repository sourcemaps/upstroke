#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::collections::BTreeSet;

use super::*;
use crate::capacity::protocol::Token;

fn tok(text: &str) -> Token {
    Token::new(text).expect("valid test token")
}

fn tc(n: u64) -> Option<TokenCount> {
    Some(TokenCount::new(n).expect("valid token count"))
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
        BurnEvidence::LowerBound(675_000)
    );
    // Both None -> Unknown
    assert_eq!(
        burn_evidence("codex", &codex_model, &close_msg(Outcome::Held, None, None)),
        BurnEvidence::Unknown
    );
}

pub(super) fn run_pricing_table_covers_every_catalogued_model_by_text_and_sha256() {
    assert_eq!(MODEL_RATES.len(), 18);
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
