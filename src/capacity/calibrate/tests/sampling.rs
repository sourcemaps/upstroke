#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

pub(super) fn run_quantizer_min_movement_and_bucket_scope_mapping_match_spec() {
    assert_eq!(WindowQuantum::WholePercent.step_bp(), 100);
    assert_eq!(WindowQuantum::WholePercent.min_movement_bp(), 800);
    assert_eq!(WindowQuantum::Hundredth.step_bp(), 1);
    assert_eq!(WindowQuantum::Hundredth.min_movement_bp(), 50);

    assert_eq!(
        WindowQuantum::for_agent("antigravity"),
        WindowQuantum::Hundredth
    );
    assert_eq!(
        WindowQuantum::for_agent("claude-code"),
        WindowQuantum::WholePercent
    );
    assert_eq!(
        WindowQuantum::for_agent("codex"),
        WindowQuantum::WholePercent
    );
    assert_eq!(
        WindowQuantum::for_agent("copilot"),
        WindowQuantum::WholePercent
    );
    assert_eq!(
        WindowQuantum::for_agent("unknown"),
        WindowQuantum::WholePercent
    );

    assert_eq!(
        buckets_for_model("claude-code", &Name::of("claude-opus-5-5")),
        vec![
            (BucketPeriod::FiveHour, BucketScope::All),
            (BucketPeriod::Week, BucketScope::All),
            (BucketPeriod::Week, BucketScope::Model(ModelScope::Opus)),
        ]
    );
    assert_eq!(
        buckets_for_model("claude-code", &Name::of("claude-sonnet-5")),
        vec![
            (BucketPeriod::FiveHour, BucketScope::All),
            (BucketPeriod::Week, BucketScope::All),
            (BucketPeriod::Week, BucketScope::Model(ModelScope::Sonnet)),
        ]
    );
    assert_eq!(
        buckets_for_model("claude-code", &Name::of("claude-haiku-4-5")),
        vec![
            (BucketPeriod::FiveHour, BucketScope::All),
            (BucketPeriod::Week, BucketScope::All),
            (BucketPeriod::Week, BucketScope::Model(ModelScope::Haiku)),
        ]
    );
    assert_eq!(
        buckets_for_model("claude-code", &Name::of("claude-fable-5-2")),
        vec![
            (BucketPeriod::FiveHour, BucketScope::All),
            (BucketPeriod::Week, BucketScope::All),
            (BucketPeriod::Week, BucketScope::Model(ModelScope::Fable)),
        ]
    );
    assert_eq!(
        buckets_for_model("claude-code", &Name::of("custom-claude")),
        vec![
            (BucketPeriod::FiveHour, BucketScope::All),
            (BucketPeriod::Week, BucketScope::All),
        ]
    );
    assert_eq!(
        buckets_for_model("codex", &Name::of("gpt-6-astra")),
        vec![
            (BucketPeriod::FiveHour, BucketScope::All),
            (BucketPeriod::Week, BucketScope::All),
        ]
    );

    let gem_digest =
        Name::from_sha256(&Name::of("gemini-4-neon-xhigh").sha256()).expect("valid sha256");
    assert_eq!(
        buckets_for_model("antigravity", &Name::of("gemini-4-neon-xhigh")),
        vec![
            (BucketPeriod::FiveHour, BucketScope::Gemini),
            (BucketPeriod::Week, BucketScope::Gemini),
        ]
    );
    assert_eq!(
        buckets_for_model("antigravity", &gem_digest),
        vec![
            (BucketPeriod::FiveHour, BucketScope::Gemini),
            (BucketPeriod::Week, BucketScope::Gemini),
        ]
    );

    let tp_digest =
        Name::from_sha256(&Name::of("claude-opus-5-5-high").sha256()).expect("valid sha256");
    assert_eq!(
        buckets_for_model("antigravity", &Name::of("claude-opus-5-5-high")),
        vec![
            (
                BucketPeriod::FiveHour,
                BucketScope::Model(ModelScope::ThirdParty)
            ),
            (
                BucketPeriod::Week,
                BucketScope::Model(ModelScope::ThirdParty)
            ),
        ]
    );
    assert_eq!(
        buckets_for_model("antigravity", &tp_digest),
        vec![
            (
                BucketPeriod::FiveHour,
                BucketScope::Model(ModelScope::ThirdParty)
            ),
            (
                BucketPeriod::Week,
                BucketScope::Model(ModelScope::ThirdParty)
            ),
        ]
    );
    assert!(buckets_for_model("antigravity", &Name::of("unknown-model")).is_empty());
    assert_eq!(
        buckets_for_model("copilot", &Name::of("gpt-5-mini")),
        vec![(BucketPeriod::Month, BucketScope::Budget)]
    );
    assert!(buckets_for_model("other-agent", &Name::of("claude-opus-5-5")).is_empty());
}

pub(super) fn run_prop_04_saturated_reading_never_anchors_or_closes_interval() {
    let key = bucket_key(
        "claude-code",
        None,
        BucketPeriod::FiveHour,
        BucketScope::All,
    );
    let model = Name::of("claude-opus-5-5");
    let mut ledger = LedgerView::default();
    let mut sampler = BucketSampler::new();

    // Saturated reading as first observation -> never anchors.
    let out = sampler.ingest_reading(
        &key,
        ReadingInput {
            obs_time: 1_000,
            received_at: 1_000,
            as_of_present: true,
            used_bp: BP_SCALE,
            resets_at: Some(19_000),
        },
        &ledger,
        1_000,
    );
    assert!(out.is_empty());
    assert_eq!(sampler.anchor, None);

    // Out-of-range reading (> 10_000) is dropped completely.
    sampler.ingest_reading(
        &key,
        ReadingInput {
            obs_time: 1_100,
            received_at: 1_100,
            as_of_present: true,
            used_bp: BP_SCALE + 1,
            resets_at: Some(19_000),
        },
        &ledger,
        1_100,
    );
    assert_eq!(sampler.readings.len(), 1);

    // New epoch with unsaturated 20% anchors properly.
    sampler.ingest_reading(
        &key,
        ReadingInput {
            obs_time: 20_000,
            received_at: 20_000,
            as_of_present: true,
            used_bp: 2_000,
            resets_at: Some(38_000),
        },
        &ledger,
        20_000,
    );
    assert_eq!(sampler.anchor.map(|a| a.used_bp), Some(2_000));

    // Large settled burn, then saturated 100% reading -> NEVER closes interval or moves anchor!
    ledger.closed.push(ClosedGrantView {
        seq: 1,
        agent: "claude-code".to_owned(),
        pool_sha256: None,
        model: model.clone(),
        grant_at: 20_100,
        closed_at: 20_400,
        expected_micros: None,
        evidence: BurnEvidence::Complete(50_000_000),
        outcome: Outcome::Held,
    });
    let emitted = sampler.ingest_reading(
        &key,
        ReadingInput {
            obs_time: 21_000,
            received_at: 21_000,
            as_of_present: true,
            used_bp: BP_SCALE,
            resets_at: Some(38_000),
        },
        &ledger,
        21_000,
    );
    assert!(
        emitted.is_empty(),
        "saturated reading must never close an interval"
    );
    assert_eq!(
        sampler.anchor.map(|a| a.obs_time),
        Some(20_000),
        "saturated reading must never replace anchor"
    );

    // Next epoch starts saturated -> old anchor cleared, new anchor stays None.
    sampler.ingest_reading(
        &key,
        ReadingInput {
            obs_time: 40_000,
            received_at: 40_000,
            as_of_present: true,
            used_bp: BP_SCALE,
            resets_at: Some(58_000),
        },
        &ledger,
        40_000,
    );
    assert_eq!(sampler.anchor, None);

    // Subsequent reset to 5% anchors cleanly and emits on next unsaturated 25% reading.
    sampler.ingest_reading(
        &key,
        ReadingInput {
            obs_time: 60_000,
            received_at: 60_000,
            as_of_present: true,
            used_bp: 500,
            resets_at: Some(78_000),
        },
        &ledger,
        60_000,
    );
    assert_eq!(sampler.anchor.map(|a| a.used_bp), Some(500));
    ledger.closed.push(ClosedGrantView {
        seq: 2,
        agent: "claude-code".to_owned(),
        pool_sha256: None,
        model,
        grant_at: 60_100,
        closed_at: 60_400,
        expected_micros: None,
        evidence: BurnEvidence::Complete(10_000_000),
        outcome: Outcome::Held,
    });
    let emitted = sampler.ingest_reading(
        &key,
        ReadingInput {
            obs_time: 61_000,
            received_at: 61_000,
            as_of_present: true,
            used_bp: 2_500,
            resets_at: Some(78_000),
        },
        &ledger,
        61_000,
    );
    assert_eq!(emitted.len(), 1);
    assert_eq!(emitted.first().map(|s| s.moved_bp), Some(2_000));
}

pub(super) fn run_prop_07_08_continuous_load_and_six_hour_per_account_cap() {
    // --- Part 1 (prop_07): Continuous overlapping load with zero quiescent moments ---
    let key_a = bucket_key(
        "claude-code",
        Some("acct-a"),
        BucketPeriod::FiveHour,
        BucketScope::All,
    );
    let key_b = bucket_key(
        "claude-code",
        Some("acct-b"),
        BucketPeriod::FiveHour,
        BucketScope::All,
    );
    let model = Name::of("claude-opus-5-5");
    let true_cap = 100_000_000_u64; // $100
    let resets_at = Some(50_000);

    let mut ledger = LedgerView::default();
    let mut sampler_a = BucketSampler::new();
    let mut cumulative_burn = 0_u64;

    // Initial idle reading at t = 0.
    sampler_a.ingest_reading(
        &key_a,
        ReadingInput {
            obs_time: 0,
            received_at: 0,
            as_of_present: true,
            used_bp: 0,
            resets_at: None,
        },
        &ledger,
        0,
    );

    // Overlapping grants: grant k runs [k*1000 + 100, k*1000 + 500],
    // while grant k+1 ALREADY opens at k*1000 + 450 before grant k closes!
    // Readings arrive at t = 1_000, 2_000, 3_000, 4_000 (while next grant is open).
    // Never once is ledger.open empty after t = 100!
    ledger.open.push(OpenGrantView {
        seq: 1,
        agent: "claude-code".to_owned(),
        pool_sha256: Some("acct-a".to_owned()),
        model: model.clone(),
        grant_at: 100,
        expected_micros: Some(15_000_000),
    });

    for k in 0_u64..4 {
        let base = k * 1_000;
        // Open next grant BEFORE closing current grant so ledger.open is never empty.
        let next_seq = k + 2;
        let next_start = base + 1_100;
        let overlap_open = OpenGrantView {
            seq: next_seq * 10,
            agent: "claude-code".to_owned(),
            pool_sha256: Some("acct-a".to_owned()),
            model: model.clone(),
            grant_at: next_start,
            expected_micros: Some(15_000_000),
        };
        ledger.open.push(overlap_open);

        let burn = 15_000_000_u64; // $15 => 15% of $100
        cumulative_burn += burn;

        // Reading at base + 1_000 arrives while cur_open (grant_at = base + 100) is still open:
        // horizon blocks immediate emission, buffering the reading.
        let read_at = base + 1_000;
        let bp = quantize_bp(
            u128::from(cumulative_burn),
            true_cap,
            WindowQuantum::WholePercent.step_bp(),
            QuantMode::Floor,
        );
        let deferred = sampler_a.ingest_reading(
            &key_a,
            ReadingInput {
                obs_time: read_at,
                received_at: read_at,
                as_of_present: true,
                used_bp: bp,
                resets_at,
            },
            &ledger,
            read_at,
        );
        assert!(
            deferred.is_empty(),
            "reading must stay buffered while earlier grant is open"
        );

        // Close cur_open while overlap_open remains open (continuous load: never quiescent).
        let cur_open = ledger.open.remove(0);
        assert!(!ledger.open.is_empty(), "continuous load: never quiescent");
        ledger.closed.push(ClosedGrantView {
            seq: cur_open.seq,
            agent: cur_open.agent,
            pool_sha256: cur_open.pool_sha256,
            model: cur_open.model,
            grant_at: cur_open.grant_at,
            closed_at: base + 500,
            expected_micros: cur_open.expected_micros,
            evidence: BurnEvidence::Complete(burn),
            outcome: Outcome::Held,
        });

        // Now horizon advances to next_start (base + 1_100) > read_at, harvesting the buffered reading!
        let harvested = sampler_a.harvest_samples(&key_a, &ledger, next_start + 50);
        assert_eq!(harvested.len(), 1);
    }

    let samples_a = sampler_a.samples_vec();
    assert!(
        samples_a.len() >= 3,
        "continuous-load sampler must emit >= 3 samples without quiescence, got {}",
        samples_a.len()
    );
    let est_a = compute_frontier(
        &samples_a,
        WindowQuantum::WholePercent,
        40_000_000,
        BucketPeriod::FiveHour,
        5_000,
    );
    assert_eq!(est_a.status, CalibrationStatus::Consistent);
    assert_eq!(est_a.size_micros, Some(true_cap));

    // --- Part 2 (prop_08): 6-hour per-account cap & cross-account isolation ---
    let mut cap_ledger = LedgerView::default();
    // Wedged open grant on Account A starting at t = 1_000, never closes.
    cap_ledger.open.push(OpenGrantView {
        seq: 1,
        agent: "claude-code".to_owned(),
        pool_sha256: Some("acct-a".to_owned()),
        model: model.clone(),
        grant_at: 1_000,
        expected_micros: Some(5_000_000),
    });
    // Closed grant on Account A at [1_100, 1_400] for $15.
    cap_ledger.closed.push(ClosedGrantView {
        seq: 2,
        agent: "claude-code".to_owned(),
        pool_sha256: Some("acct-a".to_owned()),
        model: model.clone(),
        grant_at: 1_100,
        closed_at: 1_400,
        expected_micros: None,
        evidence: BurnEvidence::Complete(15_000_000),
        outcome: Outcome::Held,
    });
    // Closed grant on Account B at [1_100, 1_400] for $15.
    cap_ledger.closed.push(ClosedGrantView {
        seq: 3,
        agent: "claude-code".to_owned(),
        pool_sha256: Some("acct-b".to_owned()),
        model: model.clone(),
        grant_at: 1_100,
        closed_at: 1_400,
        expected_micros: None,
        evidence: BurnEvidence::Complete(15_000_000),
        outcome: Outcome::Held,
    });

    let mut samp_a = BucketSampler::new();
    let mut samp_b = BucketSampler::new();
    for (samp, k) in [(&mut samp_a, &key_a), (&mut samp_b, &key_b)] {
        samp.ingest_reading(
            k,
            ReadingInput {
                obs_time: 500,
                received_at: 500,
                as_of_present: true,
                used_bp: 0,
                resets_at: None,
            },
            &cap_ledger,
            500,
        );
        samp.ingest_reading(
            k,
            ReadingInput {
                obs_time: 2_000,
                received_at: 2_000,
                as_of_present: true,
                used_bp: 1_500,
                resets_at: Some(19_000),
            },
            &cap_ledger,
            2_000,
        );
    }

    // Before 6h cap (now = 1_000 + 21_599):
    // Account A is blocked; Account B is completely unblocked and uncensored!
    let before_cap = 1_000 + OPEN_GRANT_CAP_SECS - 1;
    assert_eq!(
        live_open_horizon(&key_a, &cap_ledger, before_cap),
        Some(1_000)
    );
    assert_eq!(live_open_horizon(&key_b, &cap_ledger, before_cap), None);
    assert!(
        samp_a
            .harvest_samples(&key_a, &cap_ledger, before_cap)
            .is_empty()
    );
    assert_eq!(samp_b.samples.len(), 1);
    assert_eq!(samp_b.samples.front().map(|s| s.censored), Some(false));

    // At 6h cap (now = 1_000 + 21_600):
    // Ledger::open is untouched; Account A unblocks and marks the overlapping interval censored!
    let at_cap = 1_000 + OPEN_GRANT_CAP_SECS;
    assert_eq!(live_open_horizon(&key_a, &cap_ledger, at_cap), None);
    let unblocked = samp_a.harvest_samples(&key_a, &cap_ledger, at_cap);
    assert_eq!(
        cap_ledger.open.len(),
        1,
        "LedgerView::open is never mutated"
    );
    assert_eq!(unblocked.len(), 1);
    assert_eq!(
        unblocked.first().map(|s| s.censored),
        Some(true),
        "interval overlapping timed-out open must be censored"
    );

    // After cap_end + SETTLE_LAG_SECS, Account A recovers and emits uncensored samples again!
    let after_cap = at_cap + SETTLE_LAG_SECS + 100;
    samp_a.ingest_reading(
        &key_a,
        ReadingInput {
            obs_time: after_cap,
            received_at: after_cap,
            as_of_present: true,
            used_bp: 0,
            resets_at: None,
        },
        &cap_ledger,
        after_cap,
    );
    cap_ledger.closed.push(ClosedGrantView {
        seq: 4,
        agent: "claude-code".to_owned(),
        pool_sha256: Some("acct-a".to_owned()),
        model,
        grant_at: after_cap + 100,
        closed_at: after_cap + 400,
        expected_micros: None,
        evidence: BurnEvidence::Complete(15_000_000),
        outcome: Outcome::Held,
    });
    let recovered = samp_a.ingest_reading(
        &key_a,
        ReadingInput {
            obs_time: after_cap + 1_000,
            received_at: after_cap + 1_000,
            as_of_present: true,
            used_bp: 1_500,
            resets_at: Some(after_cap + 18_100),
        },
        &cap_ledger,
        after_cap + 1_000,
    );
    assert_eq!(recovered.len(), 1);
    assert_eq!(
        recovered.first().map(|s| s.censored),
        Some(false),
        "intervals strictly after timed-out cap span + settle lag are uncensored"
    );
}

pub(super) fn run_prop_12_epoch_jitter_falling_meter_and_clock_regression_hardening() {
    let key = bucket_key(
        "claude-code",
        None,
        BucketPeriod::FiveHour,
        BucketScope::All,
    );
    let model = Name::of("claude-opus-5-5");
    let mut ledger = LedgerView::default();
    let mut sampler = BucketSampler::new();

    // Clean idle start (0%, resets_at = None) -> epoch 0.
    sampler.ingest_reading(
        &key,
        ReadingInput {
            obs_time: 1_000,
            received_at: 1_000,
            as_of_present: true,
            used_bp: 0,
            resets_at: None,
        },
        &ledger,
        1_000,
    );
    assert_eq!(sampler.readings.back().map(|r| r.epoch), Some(0));

    // obs_new <= obs_prev (equal and regressed) are dropped.
    for bad_obs in [1_000, 999, 0] {
        sampler.ingest_reading(
            &key,
            ReadingInput {
                obs_time: bad_obs,
                received_at: 1_100,
                as_of_present: true,
                used_bp: 500,
                resets_at: Some(19_000),
            },
            &ledger,
            1_100,
        );
    }
    assert_eq!(sampler.readings.len(), 1);

    // as_of dated > CLOCK_AHEAD_MAX_SECS ahead of received_at is dropped; exact 300s accepted.
    sampler.ingest_reading(
        &key,
        ReadingInput {
            obs_time: 1_501,
            received_at: 1_200,
            as_of_present: true,
            used_bp: 500,
            resets_at: Some(19_000),
        },
        &ledger,
        1_200,
    );
    assert_eq!(sampler.readings.len(), 1);

    // Clean idle -> active transition keeps epoch 0!
    sampler.ingest_reading(
        &key,
        ReadingInput {
            obs_time: 1_500,
            received_at: 1_200,
            as_of_present: true,
            used_bp: 1_000,
            resets_at: Some(19_000),
        },
        &ledger,
        1_200,
    );
    assert_eq!(sampler.readings.back().map(|r| r.epoch), Some(0));

    // Reset jitter <= 120s keeps epoch 0.
    sampler.ingest_reading(
        &key,
        ReadingInput {
            obs_time: 1_600,
            received_at: 1_600,
            as_of_present: true,
            used_bp: 1_200,
            resets_at: Some(19_120),
        },
        &ledger,
        1_600,
    );
    assert_eq!(sampler.readings.back().map(|r| r.epoch), Some(0));

    // Reset jitter == 121s starts epoch 1.
    sampler.ingest_reading(
        &key,
        ReadingInput {
            obs_time: 1_700,
            received_at: 1_700,
            as_of_present: true,
            used_bp: 1_400,
            resets_at: Some(19_241),
        },
        &ledger,
        1_700,
    );
    assert_eq!(sampler.readings.back().map(|r| r.epoch), Some(1));

    // Falling meter ALWAYS starts a new epoch even with identical resets_at.
    sampler.ingest_reading(
        &key,
        ReadingInput {
            obs_time: 1_800,
            received_at: 1_800,
            as_of_present: true,
            used_bp: 1_300,
            resets_at: Some(19_241),
        },
        &ledger,
        1_800,
    );
    assert_eq!(sampler.readings.back().map(|r| r.epoch), Some(2));

    // Disappearing resets_at starts a new epoch.
    sampler.ingest_reading(
        &key,
        ReadingInput {
            obs_time: 1_900,
            received_at: 1_900,
            as_of_present: true,
            used_bp: 1_300,
            resets_at: None,
        },
        &ledger,
        1_900,
    );
    assert_eq!(sampler.readings.back().map(|r| r.epoch), Some(3));

    // Non-idle (used_bp > 0, resets_at = None) -> Some(r) is NOT a clean idle transition.
    sampler.ingest_reading(
        &key,
        ReadingInput {
            obs_time: 2_000,
            received_at: 2_000,
            as_of_present: true,
            used_bp: 1_500,
            resets_at: Some(20_000),
        },
        &ledger,
        2_000,
    );
    assert_eq!(sampler.readings.back().map(|r| r.epoch), Some(4));

    // Zero-duration and reversed-clock grants in interval_burn never divide by zero or panic.
    ledger.closed.push(ClosedGrantView {
        seq: 1,
        agent: "claude-code".to_owned(),
        pool_sha256: None,
        model: model.clone(),
        grant_at: 1_200,
        closed_at: 1_200, // zero duration inside [1_000, 1_700]
        expected_micros: None,
        evidence: BurnEvidence::Complete(4_000_000),
        outcome: Outcome::Held,
    });
    ledger.closed.push(ClosedGrantView {
        seq: 2,
        agent: "claude-code".to_owned(),
        pool_sha256: None,
        model: model.clone(),
        grant_at: 1_850,
        closed_at: 1_850, // zero duration in (t2 - Λ, t2]
        expected_micros: None,
        evidence: BurnEvidence::Complete(2_000_000),
        outcome: Outcome::Held,
    });
    ledger.closed.push(ClosedGrantView {
        seq: 3,
        agent: "claude-code".to_owned(),
        pool_sha256: None,
        model,
        grant_at: 1_500,
        closed_at: 1_300, // reversed clock (closed_at < grant_at)
        expected_micros: None,
        evidence: BurnEvidence::Complete(1_000_000),
        outcome: Outcome::Held,
    });
    let burn = interval_burn(&key, 1_000, 2_000, &ledger, 2_000).expect("valid interval burn");
    assert_eq!(burn.lo_micros, 4_000_000, "reversed clock never adds to lo");
    assert_eq!(burn.mid_micros, 7_000_000);
    assert_eq!(burn.hi_micros, 7_000_000);
    assert!(burn.lo_micros <= burn.mid_micros && burn.mid_micros <= burn.hi_micros);
}
