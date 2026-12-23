#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

fn settled_grant_burn(burn: u64, s: u64, e: u64, lag: u64, at: u64) -> u64 {
    let start = s.saturating_add(lag);
    let end = e.saturating_add(lag);
    if at <= start {
        0
    } else if at >= end {
        burn
    } else {
        let elapsed = u128::from(at - start);
        let dur = u128::from(end - start);
        let q = (u128::from(burn) * elapsed) / dur;
        u64::try_from(q).expect("settled fraction fits in u64")
    }
}

pub(super) fn run_prop_02_lower_bound_holds_over_10000_trials() {
    let mut rng = SplitMix64::new(0x0002_CAFE_BEEF_1000);
    let mut emitted_trials = 0_u64;

    for _ in 0..10_000 {
        let cap = rng.gen_range_u64(5_000_000, 500_000_000);
        let is_agy = rng.next_u64() % 2 == 0;
        let (agent, model_slug, scope) = if is_agy {
            ("antigravity", "gemini-4-neon", BucketScope::Gemini)
        } else {
            ("claude-code", "claude-opus-5-5", BucketScope::All)
        };
        let quantum = WindowQuantum::for_agent(agent);
        let mode = match rng.next_u64() % 3 {
            0 => QuantMode::Floor,
            1 => QuantMode::Round,
            _ => QuantMode::Ceil,
        };

        let key = bucket_key(agent, None, BucketPeriod::FiveHour, scope);
        let model = Name::of(model_slug);
        let resets_at = Some(50_000);
        let mut grants: Vec<(u64, u64, u64, u64, BurnEvidence)> = Vec::new();
        let mut ledger = LedgerView::default();

        let mut t = 1_000_u64;
        let n_grants = rng.gen_range_u64(3, 8);
        for seq in 1..=n_grants {
            let dur = rng.gen_range_u64(10, 250);
            let s = t;
            let e = s + dur;
            let true_burn = rng.gen_range_u64(cap / 20, cap / 6);
            let lag = rng.gen_range_u64(0, SETTLE_LAG_SECS);
            let ev = match rng.next_u64() % 10 {
                0 => BurnEvidence::Unknown,
                1 => BurnEvidence::LowerBound(true_burn / 2),
                _ => BurnEvidence::Complete(true_burn),
            };
            grants.push((s, e, true_burn, lag, ev));
            ledger.closed.push(ClosedGrantView {
                seq,
                agent: agent.to_owned(),
                pool_sha256: None,
                model: model.clone(),
                grant_at: s,
                closed_at: e,
                expected_micros: None,
                evidence: ev,
                outcome: Outcome::Held,
            });
            t = e + rng.gen_range_u64(20, 400);
        }

        // Arbitrary non-negative outside draw events.
        let mut outside: Vec<(u64, u64)> = Vec::new();
        for _ in 0..rng.gen_range_u64(0, 4) {
            let at = rng.gen_range_u64(800, t + 400);
            let amt = rng.gen_range_u64(0, cap / 4);
            outside.push((at, amt));
        }

        let meter_at = |at: u64| -> u32 {
            let mut total = 0_u128;
            for &(s, e, b, lag, _) in &grants {
                total += u128::from(settled_grant_burn(b, s, e, lag, at));
            }
            for &(at_o, amt) in &outside {
                if at >= at_o {
                    total += u128::from(amt);
                }
            }
            quantize_bp(total, cap, quantum.step_bp(), mode)
        };

        let mut sampler = BucketSampler::new();
        let reading_times = [900, 1_500, 2_500, 3_500, t + 400];
        let mut last_t = 0_u64;
        for &rt in &reading_times {
            if rt <= last_t {
                continue;
            }
            last_t = rt;
            let bp = meter_at(rt);
            sampler.ingest_reading(
                &key,
                ReadingInput {
                    obs_time: rt,
                    received_at: rt,
                    as_of_present: !is_agy,
                    used_bp: bp,
                    resets_at,
                },
                &ledger,
                rt,
            );
        }

        let samples = sampler.samples_vec();
        if !samples.is_empty() {
            emitted_trials += 1;
            let est = compute_frontier(
                &samples,
                quantum,
                shipped_prior_micros(agent, BucketPeriod::FiveHour, scope),
                BucketPeriod::FiveHour,
                last_t,
            );
            let l = est.lower_micros.expect("lower bound present with samples");
            assert!(
                l <= cap,
                "lower bound violated: l={l} > cap={cap} (agent={agent}, samples={samples:?})"
            );
        }
    }
    assert!(
        emitted_trials > 5_000,
        "expected non-vacuous emission rate, got {emitted_trials}/10000"
    );
}

pub(super) fn run_prop_03_upper_bound_holds_without_outside_draw_over_10000_trials() {
    let mut rng = SplitMix64::new(0x0003_DEAD_BEEF_2000);
    let mut upper_trials = 0_u64;

    for _ in 0..10_000 {
        let cap = rng.gen_range_u64(5_000_000, 500_000_000);
        let is_agy = rng.next_u64() % 2 == 0;
        let (agent, model_slug, scope) = if is_agy {
            (
                "antigravity",
                "claude-opus-5-5",
                BucketScope::Model(ModelScope::ThirdParty),
            )
        } else {
            ("codex", "gpt-6-astra", BucketScope::All)
        };
        let quantum = WindowQuantum::for_agent(agent);
        let mode = match rng.next_u64() % 3 {
            0 => QuantMode::Floor,
            1 => QuantMode::Round,
            _ => QuantMode::Ceil,
        };

        let key = bucket_key(agent, None, BucketPeriod::FiveHour, scope);
        let model = Name::of(model_slug);
        let mut grants: Vec<(u64, u64, u64, u64)> = Vec::new();
        let mut ledger = LedgerView::default();
        let mut sampler = BucketSampler::new();

        let mut seq = 0_u64;
        let mut t = 1_000_u64;
        let resets_at = Some(100_000);

        sampler.ingest_reading(
            &key,
            ReadingInput {
                obs_time: t,
                received_at: t,
                as_of_present: false,
                used_bp: 0,
                resets_at,
            },
            &ledger,
            t,
        );

        // Emit 3 clean intervals with zero outside draw and arbitrary settle lags.
        for _ in 0..3 {
            let interval_start = t + 20;
            let mut cursor = interval_start;
            let sub_grants = rng.gen_range_u64(1, 3);
            for _ in 0..sub_grants {
                seq += 1;
                let dur = rng.gen_range_u64(10, 120);
                let s = cursor;
                let e = s + dur;
                // Target 12%..20% total per interval so 3 intervals stay well below 100%.
                let burn = rng.gen_range_u64(cap / 14, cap / 9) / sub_grants;
                let burn = burn.max(1);
                let lag = rng.gen_range_u64(0, SETTLE_LAG_SECS);
                grants.push((s, e, burn, lag));
                ledger.closed.push(ClosedGrantView {
                    seq,
                    agent: agent.to_owned(),
                    pool_sha256: None,
                    model: model.clone(),
                    grant_at: s,
                    closed_at: e,
                    expected_micros: None,
                    evidence: BurnEvidence::Complete(burn),
                    outcome: Outcome::Held,
                });
                cursor = e + 10;
            }
            t = cursor + SETTLE_LAG_SECS + 50;
            let mut total = 0_u128;
            for &(s, e, b, lag) in &grants {
                total += u128::from(settled_grant_burn(b, s, e, lag, t));
            }
            let bp = quantize_bp(total, cap, quantum.step_bp(), mode);
            sampler.ingest_reading(
                &key,
                ReadingInput {
                    obs_time: t,
                    received_at: t,
                    as_of_present: false,
                    used_bp: bp,
                    resets_at,
                },
                &ledger,
                t,
            );
        }

        let samples = sampler.samples_vec();
        let est = compute_frontier(
            &samples,
            quantum,
            shipped_prior_micros(agent, BucketPeriod::FiveHour, scope),
            BucketPeriod::FiveHour,
            t,
        );
        if let Some(h) = est.upper_micros {
            upper_trials += 1;
            let l = est.lower_micros.expect("lower present with upper");
            assert!(l <= cap, "l={l} > cap={cap}");
            assert!(
                cap <= h,
                "upper bound violated without outside draw: cap={cap} > h={h} (samples={samples:?})"
            );
            assert!(!est.inconsistent_bounds);
        }
    }
    assert!(
        upper_trials > 8_000,
        "expected > 8000 upper-bounded trials, got {upper_trials}"
    );
}

pub(super) fn run_prop_05_contamination_characterization_and_partial_identification() {
    let key = bucket_key(
        "claude-code",
        None,
        BucketPeriod::FiveHour,
        BucketScope::All,
    );
    let model = Name::of("claude-opus-5-5");

    // 1. Pure outside draw (`lo == 0 && hi == 0 && moved_bp >= 2 * Δp_min`):
    // never emits, advances anchor to R2 so subsequent clean interval calibrates cleanly.
    let mut ledger = LedgerView::default();
    let mut sampler = BucketSampler::new();
    sampler.ingest_reading(
        &key,
        ReadingInput {
            obs_time: 1_000,
            received_at: 1_000,
            as_of_present: true,
            used_bp: 1_000,
            resets_at: Some(19_000),
        },
        &ledger,
        1_000,
    );
    // Outside draw moves meter +20% (>= 2 * 800 = 1600 bp) with zero upstroke grants.
    let out = sampler.ingest_reading(
        &key,
        ReadingInput {
            obs_time: 2_000,
            received_at: 2_000,
            as_of_present: true,
            used_bp: 3_000,
            resets_at: Some(19_000),
        },
        &ledger,
        2_000,
    );
    assert!(out.is_empty(), "lo == 0 must never emit");
    assert_eq!(
        sampler.anchor.map(|a| a.obs_time),
        Some(2_000),
        "anchor advances past unattributed outside draw >= 2 * Δp_min"
    );
    // Clean $20 burn on true $100 cap moves meter +20% (30% -> 50%).
    ledger.closed.push(ClosedGrantView {
        seq: 1,
        agent: "claude-code".to_owned(),
        pool_sha256: None,
        model: model.clone(),
        grant_at: 2_100,
        closed_at: 2_400,
        expected_micros: None,
        evidence: BurnEvidence::Complete(20_000_000),
        outcome: Outcome::Held,
    });
    let emitted = sampler.ingest_reading(
        &key,
        ReadingInput {
            obs_time: 3_000,
            received_at: 3_000,
            as_of_present: true,
            used_bp: 5_000,
            resets_at: Some(19_000),
        },
        &ledger,
        3_000,
    );
    assert_eq!(emitted.len(), 1);
    assert_eq!(
        emitted.first().map(|s| (s.moved_bp, s.lo_micros)),
        Some((2_000, 20_000_000))
    );

    // 2. Partial identification under constant 50% outside draw (true C = $100, apparent = $50):
    let const_contaminated = [
        make_sample(0, 1_000, 2_000, 10_000_000, 10_000_000, 10_000_000, false),
        make_sample(
            1_000, 2_000, 2_000, 10_000_000, 10_000_000, 10_000_000, false,
        ),
        make_sample(
            2_000, 3_000, 2_000, 10_000_000, 10_000_000, 10_000_000, false,
        ),
    ];
    let est_const = compute_frontier(
        &const_contaminated,
        WindowQuantum::WholePercent,
        40_000_000,
        BucketPeriod::FiveHour,
        3_000,
    );
    assert_eq!(est_const.status, CalibrationStatus::Consistent);
    assert_eq!(est_const.size_micros, Some(50_000_000));
    assert!(est_const.lower_micros.expect("l") <= 100_000_000);

    // 3. Censored samples (unknown/lower-bound grant) supply L only, never H or Y.
    let censored_only = [
        make_sample(0, 1_000, 2_000, 18_000_000, 18_000_000, 18_000_000, true),
        make_sample(
            1_000, 2_000, 2_000, 19_000_000, 19_000_000, 19_000_000, true,
        ),
    ];
    let est_cens = compute_frontier(
        &censored_only,
        WindowQuantum::WholePercent,
        40_000_000,
        BucketPeriod::FiveHour,
        2_000,
    );
    assert_eq!(est_cens.status, CalibrationStatus::Estimating);
    assert!(est_cens.lower_micros.is_some());
    assert_eq!(est_cens.upper_micros, None);
    assert_eq!(est_cens.recent_yield_micros, None);
    assert!(est_cens.size_micros.expect("size") >= est_cens.lower_micros.expect("l"));

    // 4. Heavy contamination in 2 samples beside 3 clean samples triggers inconsistent_bounds
    //    and drops upper while preserving valid L <= true C = $100.
    let mixed = [
        make_sample(0, 1_000, 2_000, 20_000_000, 20_000_000, 20_000_000, false),
        make_sample(
            1_000, 2_000, 2_000, 20_000_000, 20_000_000, 20_000_000, false,
        ),
        make_sample(
            2_000, 3_000, 2_000, 20_000_000, 20_000_000, 20_000_000, false,
        ),
        make_sample(
            3_000, 4_000, 4_000, 10_000_000, 10_000_000, 10_000_000, false,
        ),
        make_sample(
            4_000, 5_000, 4_000, 10_000_000, 10_000_000, 10_000_000, false,
        ),
    ];
    let est_mixed = compute_frontier(
        &mixed,
        WindowQuantum::WholePercent,
        40_000_000,
        BucketPeriod::FiveHour,
        5_000,
    );
    assert!(est_mixed.inconsistent_bounds);
    assert_eq!(est_mixed.status, CalibrationStatus::Estimating);
    assert_eq!(est_mixed.upper_micros, None);
    assert!(est_mixed.lower_micros.expect("l") <= 100_000_000);
}

pub(super) fn run_prop_06_bounded_outlier_influence_and_th13_inverted_bounds_torture() {
    let clean = vec![
        make_sample(0, 1_000, 2_000, 20_000_000, 20_000_000, 20_000_000, false),
        make_sample(
            1_000, 2_000, 2_000, 20_000_000, 20_000_000, 20_000_000, false,
        ),
        make_sample(
            2_000, 3_000, 2_000, 20_000_000, 20_000_000, 20_000_000, false,
        ),
        make_sample(
            3_000, 4_000, 2_000, 20_000_000, 20_000_000, 20_000_000, false,
        ),
    ];
    let base = compute_frontier(
        &clean,
        WindowQuantum::WholePercent,
        40_000_000,
        BucketPeriod::FiveHour,
        5_000,
    );
    assert_eq!(base.status, CalibrationStatus::Consistent);
    assert_eq!(base.size_micros, Some(100_000_000));

    // 1 extreme high outlier has zero effect on L, H, and size.
    let mut with_high = clean.clone();
    with_high.push(make_sample(
        4_000,
        5_000,
        1_000,
        50_000_000_000,
        50_000_000_000,
        50_000_000_000,
        false,
    ));
    let est_high = compute_frontier(
        &with_high,
        WindowQuantum::WholePercent,
        40_000_000,
        BucketPeriod::FiveHour,
        5_000,
    );
    assert_eq!(est_high.status, CalibrationStatus::Consistent);
    assert_eq!(est_high.size_micros, base.size_micros);
    assert_eq!(est_high.lower_micros, base.lower_micros);
    assert_eq!(est_high.upper_micros, base.upper_micros);

    // 1 extreme low outlier has zero effect on L, H, and size.
    let mut with_low = clean.clone();
    with_low.push(make_sample(
        4_000, 5_000, 5_000, 1_000_000, 1_000_000, 1_000_000, false,
    ));
    let est_low = compute_frontier(
        &with_low,
        WindowQuantum::WholePercent,
        40_000_000,
        BucketPeriod::FiveHour,
        5_000,
    );
    assert_eq!(est_low.status, CalibrationStatus::Consistent);
    assert_eq!(est_low.size_micros, base.size_micros);
    assert_eq!(est_low.lower_micros, base.lower_micros);
    assert_eq!(est_low.upper_micros, base.upper_micros);

    // Both 1 high and 1 low outlier simultaneously -> still exact baseline!
    let mut with_both = with_high;
    with_both.push(make_sample(
        5_000, 6_000, 5_000, 1_000_000, 1_000_000, 1_000_000, false,
    ));
    let est_both = compute_frontier(
        &with_both,
        WindowQuantum::WholePercent,
        40_000_000,
        BucketPeriod::FiveHour,
        6_000,
    );
    assert_eq!(est_both.status, CalibrationStatus::Consistent);
    assert_eq!(est_both.size_micros, base.size_micros);

    // TH-13 inverted bounds torture: 500 randomized adversarial trials, zero panics.
    let mut rng = SplitMix64::new(0x0006_7413_BEEF_CAFE);
    let mut inverted_seen = 0_u32;
    for _ in 0..500 {
        let count = usize::try_from(rng.gen_range_u64(0, 12)).expect("small count");
        let quantum = if rng.next_u64() % 2 == 0 {
            WindowQuantum::WholePercent
        } else {
            WindowQuantum::Hundredth
        };
        let prior = rng.gen_range_u64(MIN_CAPACITY_MICROS, MAX_CAPACITY_MICROS);
        let period = match rng.next_u64() % 3 {
            0 => BucketPeriod::FiveHour,
            1 => BucketPeriod::Week,
            _ => BucketPeriod::Month,
        };
        let mut samples = Vec::with_capacity(count);
        for i in 0..count {
            let from = u64::try_from(i).expect("idx") * 1_000;
            let to = from + rng.gen_range_u64(1, 900);
            let moved_bp = u32::try_from(
                rng.gen_range_u64(u64::from(quantum.min_movement_bp()), u64::from(BP_SCALE)),
            )
            .expect("moved_bp");
            let lo = rng.gen_range_u64(1_000, 200_000_000);
            let hi = lo.saturating_add(rng.gen_range_u64(0, lo / 3));
            let mid = rng.gen_range_u64(lo, hi);
            let censored = rng.next_u64() % 5 == 0;
            samples.push(make_sample(from, to, moved_bp, lo, mid, hi, censored));
        }
        let est = compute_frontier(&samples, quantum, prior, period, 20_000);
        assert!(est.route_capacity_micros >= MIN_CAPACITY_MICROS);
        assert!(est.route_capacity_micros <= MAX_CAPACITY_MICROS);
        if est.inconsistent_bounds {
            inverted_seen += 1;
            let l = est.lower_micros.expect("l present on inversion");
            assert_eq!(est.status, CalibrationStatus::Estimating);
            assert_eq!(est.upper_micros, None);
            assert_eq!(est.size_micros, Some(l.max(prior)));
        } else if let (Some(l), Some(h)) = (est.lower_micros, est.upper_micros) {
            assert!(l <= h);
            let size = est.size_micros.expect("size present");
            assert!((l..=h).contains(&size));
        }
    }
    assert!(
        inverted_seen > 50,
        "torture suite must hit inverted TH-13 paths, got {inverted_seen}"
    );
}
