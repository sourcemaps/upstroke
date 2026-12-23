#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

pub(super) fn run_prop_09_11_yield_adapts_within_two_samples_on_cuts_and_upgrades() {
    let prior = 40_000_000_u64;
    // 0 uncensored -> Y = None, route_capacity = (prior / 2).max(MIN_CAPACITY_MICROS)
    let est0 = compute_frontier(
        &[],
        WindowQuantum::WholePercent,
        prior,
        BucketPeriod::FiveHour,
        10_000,
    );
    assert_eq!(est0.recent_yield_micros, None);
    assert_eq!(est0.route_capacity_micros, 20_000_000);

    // 1 uncensored -> Y = m[0]
    let s1 = [make_sample(
        0, 1_000, 2_000, 20_000_000, 20_000_000, 20_000_000, false,
    )];
    let est1 = compute_frontier(
        &s1,
        WindowQuantum::WholePercent,
        prior,
        BucketPeriod::FiveHour,
        2_000,
    );
    assert_eq!(est1.recent_yield_micros, Some(100_000_000));

    // 2 uncensored -> Y = min(m[0], m[1])
    let s2 = [
        make_sample(0, 1_000, 2_000, 20_000_000, 20_000_000, 20_000_000, false),
        make_sample(
            1_000, 2_000, 2_000, 14_000_000, 14_000_000, 14_000_000, false,
        ),
    ];
    let est2 = compute_frontier(
        &s2,
        WindowQuantum::WholePercent,
        prior,
        BucketPeriod::FiveHour,
        3_000,
    );
    assert_eq!(est2.recent_yield_micros, Some(70_000_000));

    // Cut scenario ($100 -> $50): adapts within 2 samples!
    let mut cut_samples = vec![
        make_sample(0, 1_000, 2_000, 20_000_000, 20_000_000, 20_000_000, false),
        make_sample(
            1_000, 2_000, 2_000, 20_000_000, 20_000_000, 20_000_000, false,
        ),
        make_sample(
            2_000, 3_000, 2_000, 20_000_000, 20_000_000, 20_000_000, false,
        ),
    ];
    let pre_cut = compute_frontier(
        &cut_samples,
        WindowQuantum::WholePercent,
        prior,
        BucketPeriod::FiveHour,
        4_000,
    );
    assert_eq!(pre_cut.recent_yield_micros, Some(100_000_000));
    assert_eq!(pre_cut.route_capacity_micros, 100_000_000);

    // 1st post-cut sample ($50): median3(100, 100, 50) = 100 (resists single glitch)
    cut_samples.push(make_sample(
        3_000, 4_000, 2_000, 10_000_000, 10_000_000, 10_000_000, false,
    ));
    let cut1 = compute_frontier(
        &cut_samples,
        WindowQuantum::WholePercent,
        prior,
        BucketPeriod::FiveHour,
        5_000,
    );
    assert_eq!(cut1.recent_yield_micros, Some(100_000_000));

    // 2nd post-cut sample ($50): median3(100, 50, 50) = 50 -> adapted within 2 samples!
    cut_samples.push(make_sample(
        4_000, 5_000, 2_000, 10_000_000, 10_000_000, 10_000_000, false,
    ));
    let cut2_5h = compute_frontier(
        &cut_samples,
        WindowQuantum::WholePercent,
        prior,
        BucketPeriod::FiveHour,
        6_000,
    );
    let cut2_wk = compute_frontier(
        &cut_samples,
        WindowQuantum::WholePercent,
        prior,
        BucketPeriod::Week,
        6_000,
    );
    assert_eq!(cut2_5h.recent_yield_micros, Some(50_000_000));
    assert_eq!(cut2_5h.route_capacity_micros, 50_000_000);
    assert_eq!(
        cut2_wk.route_capacity_micros,
        cut2_wk.lower_micros.expect("l").min(50_000_000)
    );

    // Upgrade scenario ($50 -> $100): adapts within 2 samples!
    let mut up_samples = vec![
        make_sample(0, 1_000, 2_000, 10_000_000, 10_000_000, 10_000_000, false),
        make_sample(
            1_000, 2_000, 2_000, 10_000_000, 10_000_000, 10_000_000, false,
        ),
        make_sample(
            2_000, 3_000, 2_000, 10_000_000, 10_000_000, 10_000_000, false,
        ),
    ];
    up_samples.push(make_sample(
        3_000, 4_000, 2_000, 20_000_000, 20_000_000, 20_000_000, false,
    ));
    let up1 = compute_frontier(
        &up_samples,
        WindowQuantum::WholePercent,
        prior,
        BucketPeriod::FiveHour,
        5_000,
    );
    assert_eq!(up1.recent_yield_micros, Some(50_000_000));

    up_samples.push(make_sample(
        4_000, 5_000, 2_000, 20_000_000, 20_000_000, 20_000_000, false,
    ));
    let up2 = compute_frontier(
        &up_samples,
        WindowQuantum::WholePercent,
        prior,
        BucketPeriod::FiveHour,
        6_000,
    );
    assert_eq!(up2.recent_yield_micros, Some(100_000_000));
    assert_eq!(up2.route_capacity_micros, 100_000_000);
}

pub(super) fn run_prop_10_shadow_cut_detector_24h_span_restoration_and_zero_admission_mutation() {
    let quantum = WindowQuantum::WholePercent;
    let prior = 40_000_000_u64;
    let mut shadow = ShadowTelemetry::new();

    // Pre-cut baseline at $100 (l_full ≈ $95.2M).
    let mut samples = vec![
        make_sample(0, 1_000, 2_000, 20_000_000, 20_000_000, 20_000_000, false),
        make_sample(
            1_000, 2_000, 2_000, 20_000_000, 20_000_000, 20_000_000, false,
        ),
        make_sample(
            2_000, 3_000, 2_000, 20_000_000, 20_000_000, 20_000_000, false,
        ),
    ];

    // 2 post-cut samples over > 24h -> still < 3 samples, no detection.
    samples.push(make_sample(
        10_000, 11_000, 2_000, 10_000_000, 10_000_000, 10_000_000, false,
    ));
    samples.push(make_sample(
        99_000, 100_000, 2_000, 10_000_000, 10_000_000, 10_000_000, false,
    ));
    let est_2 = compute_frontier(&samples, quantum, prior, BucketPeriod::FiveHour, 101_000);
    let est_2_before = est_2;
    shadow.observe(&samples, quantum, &est_2, 101_000);
    assert_eq!(est_2, est_2_before);
    assert_eq!(shadow.candidate_cut, None);

    // 3 post-cut samples spanning < 24h (86_399s) -> no detection.
    let short_samples = vec![
        make_sample(0, 1_000, 2_000, 20_000_000, 20_000_000, 20_000_000, false),
        make_sample(
            1_000, 2_000, 2_000, 20_000_000, 20_000_000, 20_000_000, false,
        ),
        make_sample(
            10_000, 11_000, 2_000, 10_000_000, 10_000_000, 10_000_000, false,
        ),
        make_sample(
            50_000, 51_000, 2_000, 10_000_000, 10_000_000, 10_000_000, false,
        ),
        make_sample(
            96_000,
            11_000 + SHADOW_CUT_MIN_SPAN_SECS - 1,
            2_000,
            10_000_000,
            10_000_000,
            10_000_000,
            false,
        ),
    ];
    let est_short = compute_frontier(
        &short_samples,
        quantum,
        prior,
        BucketPeriod::FiveHour,
        100_000,
    );
    shadow.observe(&short_samples, quantum, &est_short, 100_000);
    assert_eq!(
        shadow.candidate_cut, None,
        "< 24h span must not detect a cut"
    );

    // 3rd post-cut sample crossing 24h span -> CandidateCut detected!
    samples.push(make_sample(
        101_000, 102_000, 2_000, 10_000_000, 10_000_000, 10_000_000, false,
    ));
    let est_cut = compute_frontier(&samples, quantum, prior, BucketPeriod::FiveHour, 103_000);
    let est_cut_snapshot = est_cut;
    shadow.observe(&samples, quantum, &est_cut, 103_000);
    assert_eq!(
        est_cut, est_cut_snapshot,
        "shadow telemetry never mutates BucketEstimate"
    );
    let cut = shadow
        .candidate_cut
        .as_ref()
        .expect("candidate cut detected");
    assert_eq!(cut.sample_count, 3);
    assert_eq!(cut.clean_streak, 0);
    assert_eq!(shadow.cut_detections, 1);
    assert!(
        u128::from(cut.h_run_micros) * AGREEMENT_NUM
            < u128::from(cut.l_full_micros) * AGREEMENT_DEN
    );

    // Idempotent re-observation does not double-count detections.
    shadow.observe(&samples, quantum, &est_cut, 103_000);
    assert_eq!(shadow.cut_detections, 1);

    // 1 clean sample -> cut stays active with clean_streak == 1.
    samples.push(make_sample(
        105_000, 106_000, 2_000, 20_000_000, 20_000_000, 20_000_000, false,
    ));
    let est_r1 = compute_frontier(&samples, quantum, prior, BucketPeriod::FiveHour, 107_000);
    shadow.observe(&samples, quantum, &est_r1, 107_000);
    assert_eq!(
        shadow.candidate_cut.as_ref().map(|c| c.clean_streak),
        Some(1),
        "1 clean sample must not restore yet"
    );
    assert_eq!(shadow.cut_restorations, 0);

    // 2nd consecutive clean sample -> restores candidate_cut to None!
    samples.push(make_sample(
        108_000, 109_000, 2_000, 20_000_000, 20_000_000, 20_000_000, false,
    ));
    let est_r2 = compute_frontier(&samples, quantum, prior, BucketPeriod::FiveHour, 110_000);
    shadow.observe(&samples, quantum, &est_r2, 110_000);
    assert_eq!(shadow.candidate_cut, None, "2 clean samples restore");
    assert_eq!(shadow.cut_restorations, 1);

    // Shadow error ring is bounded to MAX_SHADOW_ERRORS.
    for i in 0..25_u64 {
        shadow.record_error(1_000 + i, 50_000_000, 45_000_000 + i);
    }
    assert_eq!(shadow.errors.len(), MAX_SHADOW_ERRORS);
    assert_eq!(shadow.errors.front().map(|e| e.at), Some(1_009));
    assert_eq!(shadow.errors.back().map(|e| e.at), Some(1_024));
}

pub(super) fn run_shipped_priors_t3_ratio_chain_and_five_percent_stability_gate() {
    // Shipped priors stay in domain bounds and obey 8x 5h-to-week ratio.
    for (agent, scope) in [
        ("claude-code", BucketScope::All),
        ("codex", BucketScope::All),
        ("antigravity", BucketScope::Gemini),
        ("antigravity", BucketScope::Model(ModelScope::ThirdParty)),
    ] {
        let p5 = shipped_prior_micros(agent, BucketPeriod::FiveHour, scope);
        let pw = shipped_prior_micros(agent, BucketPeriod::Week, scope);
        assert!((MIN_CAPACITY_MICROS..=MAX_CAPACITY_MICROS).contains(&p5));
        assert!((MIN_CAPACITY_MICROS..=MAX_CAPACITY_MICROS).contains(&pw));
        assert_eq!(pw, p5 * DEFAULT_WEEK_TO_5H_RATIO_MILLIS / 1_000);
    }

    // T3 aligned ratio pairs: validation, capping at 12, and outlier-resistant median.
    let mut pairs = VecDeque::new();
    assert_eq!(
        record_ratio_pair(&mut pairs, 0, 1_000, 700, 100, WindowQuantum::WholePercent),
        None,
        "5h movement below Δp_min rejected"
    );
    assert_eq!(
        record_ratio_pair(&mut pairs, 0, 1_000, 800, 900, WindowQuantum::WholePercent),
        None,
        "ratio < MIN_RATIO_MILLIS rejected"
    );
    assert_eq!(
        record_ratio_pair(&mut pairs, 0, 1_000, 10_000, 1, WindowQuantum::Hundredth),
        None,
        "ratio > MAX_RATIO_MILLIS rejected"
    );

    for i in 0..15_u64 {
        let from = i * 1_000;
        let to = from + 500;
        // Alternating 10x and 10x with one extreme 50x pair early (evicted) and one retained.
        let (m5, mw) = if i == 14 { (5_000, 100) } else { (2_000, 200) };
        let rec = record_ratio_pair(&mut pairs, from, to, m5, mw, WindowQuantum::WholePercent);
        assert!(rec.is_some());
    }
    assert_eq!(pairs.len(), MAX_RATIO_PAIRS_PER_ACCOUNT);
    let pairs_slice: Vec<RatioPair> = pairs.iter().copied().collect();
    assert_eq!(
        effective_ratio_millis(&pairs_slice, 20_000),
        Some(10_000),
        "median resists single 50x outlier"
    );

    // 4-step weekly C0 chain:
    let est_5h_prior = compute_frontier(
        &[],
        WindowQuantum::WholePercent,
        40_000_000,
        BucketPeriod::FiveHour,
        20_000,
    );
    let est_5h_measured = compute_frontier(
        &[
            make_sample(0, 1_000, 2_000, 12_000_000, 12_000_000, 12_000_000, false),
            make_sample(
                1_000, 2_000, 2_000, 12_000_000, 12_000_000, 12_000_000, false,
            ),
            make_sample(
                2_000, 3_000, 2_000, 12_000_000, 12_000_000, 12_000_000, false,
            ),
        ],
        WindowQuantum::WholePercent,
        40_000_000,
        BucketPeriod::FiveHour,
        20_000,
    );
    assert_eq!(est_5h_measured.size_micros, Some(60_000_000));

    // Step 1: measured 5h ($60) * measured T3 ratio (10x) = $600
    assert_eq!(
        weekly_prior_micros(
            "claude-code",
            BucketScope::All,
            Some(&est_5h_measured),
            &pairs_slice,
            20_000
        ),
        (600_000_000, WeeklyPriorStep::Measured5hAndMeasuredRatio)
    );
    // Step 2: measured 5h ($60) * default 8x = $480
    assert_eq!(
        weekly_prior_micros(
            "claude-code",
            BucketScope::All,
            Some(&est_5h_measured),
            &[],
            20_000
        ),
        (480_000_000, WeeklyPriorStep::Measured5hAndDefaultRatio)
    );
    // Step 3: shipped 5h ($40) * measured T3 ratio (10x) = $400
    assert_eq!(
        weekly_prior_micros(
            "claude-code",
            BucketScope::All,
            Some(&est_5h_prior),
            &pairs_slice,
            20_000
        ),
        (400_000_000, WeeklyPriorStep::Shipped5hAndMeasuredRatio)
    );
    // Step 4: shipped weekly prior ($320)
    assert_eq!(
        weekly_prior_micros("claude-code", BucketScope::All, None, &[], 20_000),
        (320_000_000, WeeklyPriorStep::ShippedWeeklyPrior)
    );

    // > 5% integer stability gate
    assert_eq!(maybe_republish_weight(None, 100_000_000), Some(100_000_000));
    assert_eq!(maybe_republish_weight(Some(100_000_000), 105_000_000), None);
    assert_eq!(
        maybe_republish_weight(Some(100_000_000), 105_000_001),
        Some(105_000_001)
    );
    assert_eq!(maybe_republish_weight(Some(100_000_000), 95_000_000), None);
    assert_eq!(
        maybe_republish_weight(Some(100_000_000), 94_999_999),
        Some(94_999_999)
    );
    assert_eq!(maybe_republish_weight(Some(0), 0), None);
    assert_eq!(maybe_republish_weight(Some(0), 1), Some(1));
}
