#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

pub(super) fn run_metered_standings_use_exact_sub_dollar_allowances_for_every_adapter() {
    let allowance = 300_000;
    let now = 2_000;
    for (agent, model, breadth) in [
        ("claude-code", "claude-opus-5-5", 40),
        ("codex", "gpt-6-astra", 25),
        ("copilot", "claude-opus-5", 25),
        ("antigravity", "gemini-4-neon", 11),
    ] {
        for kind in [PoolKind::Credits, PoolKind::ApiKey] {
            let pools = [PoolSpec {
                agent: agent.to_owned(),
                kind,
                monthly_allowance_micros: Some(allowance),
                monthly_spent_micros: Some(100_000),
                ..test_pool("budget", None)
            }];
            let outcome = Calibrator::new().ingest_poll(
                &PollCapture::default(),
                &LedgerView::default(),
                &pools,
                now,
            );
            let [standing] = outcome.standings.as_slice() else {
                panic!("expected one standing for {agent} {kind}");
            };
            let [budget] = standing.buckets.as_slice() else {
                panic!("expected one bucket for {agent} {kind}");
            };
            assert_eq!(
                (budget.period, budget.scope),
                (BucketPeriod::Month, BucketScope::Budget)
            );
            assert_eq!(budget.estimate.status, CalibrationStatus::Exact);
            assert_eq!(budget.estimate.size_micros, Some(allowance));
            assert_eq!(budget.estimate.lower_micros, Some(allowance));
            assert_eq!(budget.estimate.upper_micros, Some(allowance));
            assert_eq!(budget.estimate.recent_yield_micros, Some(allowance));
            assert_eq!(budget.estimate.route_capacity_micros, allowance);
            assert_eq!(budget.published_weight_micros, allowance);
            assert_eq!(
                budget.reading,
                Some(StandingReadingSpec {
                    obs_time: now,
                    received_at: now,
                    as_of_present: false,
                    used_bp: 3_334,
                    resets_at: None,
                }),
            );
        }
        assert_eq!(capability_breadth(agent, &Name::of(model)), breadth);
    }
    assert_eq!(
        BucketEstimate::exact(u64::MAX).route_capacity_micros,
        MAX_CAPACITY_MICROS
    );
    assert_eq!(
        compute_frontier(
            &[],
            WindowQuantum::WholePercent,
            allowance,
            BucketPeriod::FiveHour,
            now
        )
        .route_capacity_micros,
        MIN_CAPACITY_MICROS
    );
}

pub(super) fn run_monthly_standings_require_both_a_metered_kind_and_an_allowance() {
    let pool = |name, kind, monthly_allowance_micros| PoolSpec {
        agent: "codex".to_owned(),
        kind,
        monthly_allowance_micros,
        monthly_spent_micros: Some(100_000),
        ..test_pool(name, None)
    };
    let pools = [
        pool("subscription", PoolKind::SubscriptionWindow, Some(300_000)),
        pool("requests", PoolKind::RequestPool, Some(300_000)),
        pool("unmetered", PoolKind::Unmetered, Some(300_000)),
        pool("credits-payg", PoolKind::Credits, None),
        pool("api-payg", PoolKind::ApiKey, None),
    ];
    let outcome = Calibrator::new().ingest_poll(
        &PollCapture::default(),
        &LedgerView::default(),
        &pools,
        2_000,
    );
    let (subscription, others) = outcome
        .standings
        .split_first()
        .expect("subscription standing");
    assert_eq!(
        subscription
            .buckets
            .iter()
            .map(|b| (b.period, b.scope))
            .collect::<Vec<_>>(),
        [
            (BucketPeriod::FiveHour, BucketScope::All),
            (BucketPeriod::Week, BucketScope::All)
        ]
    );
    for standing in others {
        assert!(
            standing.buckets.is_empty(),
            "{} has no budget",
            standing.pool.name
        );
    }
}

fn bound_open_grant(pool: &PoolSpec, model: &str, seq: u64, grant_at: u64) -> OpenGrantView {
    OpenGrantView {
        seq,
        agent: pool.agent.to_owned(),
        pool_sha256: Some(Name::of(&pool.name).sha256()),
        model: Name::of(model),
        grant_at,
        expected_micros: None,
    }
}

fn complete_grant(open: OpenGrantView, closed_at: u64, burn: u64) -> ClosedGrantView {
    ClosedGrantView {
        seq: open.seq,
        agent: open.agent,
        pool_sha256: open.pool_sha256,
        model: open.model,
        grant_at: open.grant_at,
        closed_at,
        expected_micros: open.expected_micros,
        evidence: BurnEvidence::Complete(burn),
        outcome: Outcome::Held,
    }
}

pub(super) fn run_budget_burn_counts_eligible_bindings_once_across_same_slot_aliases() {
    for (agent, model) in [
        ("claude-code", "claude-opus-5-5"),
        ("codex", "gpt-6-astra"),
        ("copilot", "claude-opus-5"),
    ] {
        let pool = |name, kind, monthly_allowance_micros| PoolSpec {
            agent: agent.to_owned(),
            kind,
            monthly_allowance_micros,
            ..test_pool(name, Some("/shared-profile"))
        };
        let pools = [
            pool("subscription", PoolKind::SubscriptionWindow, Some(500_000)),
            pool("payg", PoolKind::ApiKey, None),
            pool("credits", PoolKind::Credits, Some(500_000)),
            pool("api-key", PoolKind::ApiKey, Some(750_000)),
        ];
        let [subscription, payg, credits, api_key] = &pools;
        let key = BucketKey {
            slot: credits.account_slot(),
            period: BucketPeriod::Month,
            scope: BucketScope::Budget,
        };
        assert!(pools.iter().all(|pool| pool.account_slot() == key.slot));
        let open = |pool, seq, at| bound_open_grant(pool, model, seq, at);
        let ledger = LedgerView {
            grants_given: 8,
            last_closed_seq: 8,
            open: vec![
                open(subscription, 1, 1_100),
                open(payg, 2, 1_130),
                open(credits, 3, 1_200),
                open(api_key, 4, 1_220),
            ],
            closed: vec![
                complete_grant(open(subscription, 5, 1_250), 1_500, 60_000),
                complete_grant(open(payg, 6, 1_270), 1_500, 70_000),
                complete_grant(open(credits, 7, 1_300), 1_500, 123_000),
                complete_grant(open(api_key, 8, 1_320), 1_700, 82_000),
            ],
        };
        let slots = grant_slots(&pools);
        let resolver = GrantResolver::Configured(&slots);
        assert_eq!(
            live_open_horizon_resolved(&key, &ledger, 2_000, resolver),
            Some(1_200)
        );
        assert_eq!(
            interval_burn_for_pools(&key, 1_000, 2_000, &ledger, 2_000, &pools),
            Some(IntervalBurn {
                lo_micros: 205_000,
                mid_micros: 205_000,
                hi_micros: 205_000,
                censored: false,
            }),
            "{agent} budget draws",
        );
    }
}

pub(super) fn run_removed_binding_cannot_draw_from_a_matching_profile_digest() {
    let retired = PoolSpec {
        kind: PoolKind::Credits,
        monthly_allowance_micros: Some(500_000),
        ..test_pool("retired-budget", None)
    };
    let pools = [
        test_pool("subscription", Some(&retired.name)),
        PoolSpec {
            kind: PoolKind::ApiKey,
            monthly_allowance_micros: Some(750_000),
            ..test_pool("current-budget", Some(&retired.name))
        },
    ];
    let [subscription, budget] = &pools;
    let slot = subscription.account_slot();
    assert_eq!(slot, budget.account_slot());
    let open = |pool, seq, at| bound_open_grant(pool, "claude-opus-5-5", seq, at);
    let removed_open = open(&retired, 1, 1_100);
    assert_eq!(removed_open.pool_sha256, slot.account_key_sha256);
    let ledger = LedgerView {
        grants_given: 4,
        last_closed_seq: 4,
        open: vec![removed_open],
        closed: vec![
            complete_grant(open(&retired, 2, 1_200), 1_400, 180_000),
            complete_grant(open(subscription, 3, 1_300), 1_700, 100_000),
            complete_grant(open(budget, 4, 1_350), 1_650, 50_000),
        ],
    };

    let poll = |at, used_bp| {
        let windows = [(
            BucketPeriod::Week,
            BucketScope::Model(ModelScope::Opus),
            used_bp,
        )];
        capture_at(at, vec![poll_reply(subscription, at, &windows)])
    };
    let mut calibrator = Calibrator::new();
    calibrator.ingest_poll(&poll(1_000, 1_000), &ledger, &pools, 1_000);
    let outcome = calibrator.ingest_poll(&poll(2_000, 2_000), &ledger, &pools, 2_000);
    let [bucket] = outcome.calibration.buckets.as_slice() else {
        panic!("expected the sampled Opus subscription window");
    };
    assert_eq!(
        bucket.sampler.samples_vec(),
        [CalibrationSample {
            from: 1_000,
            to: 2_000,
            moved_bp: 1_000,
            lo_micros: 100_000,
            mid_micros: 100_000,
            hi_micros: 100_000,
            censored: false,
            calc_version: CALC_VERSION,
        }],
    );

    let key = BucketKey {
        slot,
        period: BucketPeriod::Month,
        scope: BucketScope::Budget,
    };
    let slots = grant_slots(&pools);
    let resolver = GrantResolver::Configured(&slots);
    assert_eq!(
        live_open_horizon_resolved(&key, &ledger, 2_000, resolver),
        None
    );
    assert_eq!(
        interval_burn_for_pools(&key, 1_000, 2_000, &ledger, 2_000, &pools),
        Some(IntervalBurn {
            lo_micros: 50_000,
            mid_micros: 50_000,
            hi_micros: 50_000,
            censored: false,
        }),
    );
}

pub(super) fn run_capability_breadth_ranks_narrower_hosted_3p_below_full_claude() {
    let agy_3p = capability_breadth("antigravity", &Name::of("claude-opus-5-5"));
    let agy_3p_high = capability_breadth("antigravity", &Name::of("claude-opus-5-5-high"));
    let agy_3p_digest = capability_breadth(
        "antigravity",
        &Name::from_sha256(&Name::of("claude-sonnet-5-5").sha256()).expect("sha256"),
    );
    let agy_gem = capability_breadth("antigravity", &Name::of("gemini-4-neon"));
    let agy_gem_xhigh = capability_breadth("antigravity", &Name::of("gemini-4-neon-xhigh"));
    let codex = capability_breadth("codex", &Name::of("gpt-6-astra"));
    let copilot = capability_breadth("copilot", &Name::of("claude-opus-5"));
    let claude = capability_breadth("claude-code", &Name::of("claude-opus-5-5"));
    let unknown_agent = capability_breadth("unknown-agent", &Name::of("claude-opus-5-5"));
    let unknown_agy = capability_breadth("antigravity", &Name::of("unknown-model"));

    assert_eq!(agy_3p, 6);
    assert_eq!(agy_3p_high, 6);
    assert_eq!(agy_3p_digest, 6);
    assert_eq!(agy_gem, 11);
    assert_eq!(agy_gem_xhigh, 11);
    assert_eq!(codex, 25);
    assert_eq!(copilot, 25);
    assert_eq!(claude, 40);
    assert_eq!(unknown_agent, u32::MAX);
    assert_eq!(unknown_agy, u32::MAX);

    assert!(agy_3p < agy_gem);
    assert!(agy_gem < codex);
    assert_eq!(codex, copilot);
    assert!(copilot < claude);
    assert!(claude < unknown_agent);
}
