#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

const OPUS: &str = "claude-opus-5-5";
const SONNET: &str = "claude-sonnet-5";

const OPUS_CAP: BucketScope = BucketScope::Model(ModelScope::Opus);
const SONNET_CAP: BucketScope = BucketScope::Model(ModelScope::Sonnet);

fn pooled_report(pools: &[PoolSpec], rows: Vec<PoolWindows>) -> PooledReport {
    let windows = pooled_snapshot(rows);
    build_pooled_report(
        pools,
        &windows,
        None,
        &pools_fingerprint_sha256(pools),
        POOLED_NOW,
    )
}

fn dated_pool(name: &str, agent: &str, allowance: u64, spent: u64) -> PoolSpec {
    PoolSpec {
        agent: agent.into(),
        kind: PoolKind::Credits,
        reserve_bp: 0,
        monthly_allowance_micros: Some(allowance),
        monthly_spent_micros: Some(spent),
        ..test_pool(name, None)
    }
}

fn test_amounts(capacity: u64, used: u32, reserve: u32) -> CapacityAmounts {
    CapacityAmounts::window(capacity, used, reserve).expect("valid capacity inputs")
}

fn whole_budget(amounts: CapacityAmounts) -> PooledBudget {
    compute_pooled_budget([(amounts, WindowQuantum::WholePercent)]).expect("positive capacity")
}

pub(super) fn run_prop_13_pooled_percentage_eight_properties_over_10000_trials() {
    let mut rng = SplitMix64::new(0x13_2026_1218);
    for _ in 0..10_000 {
        let capacity = [rng.gen_range_u64(1, 200_000), rng.gen_range_u64(1, 200_000)];
        let used = [
            u32::try_from(rng.gen_range_u64(0, 10_000)).expect("used bp"),
            u32::try_from(rng.gen_range_u64(0, 10_000)).expect("used bp"),
        ];
        let reserve = u32::try_from(rng.gen_range_u64(0, 10_000)).expect("reserve bp");
        let first = test_amounts(capacity[0], used[0], reserve).limiting(test_amounts(
            capacity[1],
            used[1],
            reserve,
        ));
        let second = test_amounts(capacity[1], used[0], reserve);
        let pool = |a, b| {
            compute_pooled_budget([
                (a, WindowQuantum::WholePercent),
                (b, WindowQuantum::WholePercent),
            ])
            .expect("positive pooled capacity")
        };
        let result = pool(first, second);

        assert!(result.open_bp <= result.left_bp && result.left_bp <= BP_SCALE);
        assert_eq!(result.used_bp + result.left_bp, BP_SCALE);
        assert_eq!(result.open_bp + result.held_bp, result.left_bp);
        assert_eq!(result, pool(second, first), "permutation symmetry");
        assert_eq!(
            whole_budget(test_amounts(capacity[0], used[0], reserve)).used_bp,
            used[0],
            "one meter preserves the vendor used basis points",
        );
        let drained = pool(
            first,
            test_amounts(capacity[1], (used[0] + 1).min(BP_SCALE), reserve),
        );
        assert!(drained.left_bp <= result.left_bp && drained.open_bp <= result.open_bp);
        let reserved = pool(first, test_amounts(capacity[1], used[0], reserve + 1));
        assert_eq!(reserved.left_bp, result.left_bp);
        assert!(reserved.open_bp <= result.open_bp);

        let [a, b] = capacity;
        let [p, q] = used.map(|used| u64::from(BP_SCALE - used));
        let reserve = u64::from(reserve);
        let weight = a.min(b) + b;
        let left = (a * p).min(b * q) + b * p;
        let open = (a * p.saturating_sub(reserve)).min(b * q.saturating_sub(reserve))
            + b * p.saturating_sub(reserve);
        assert_eq!(
            (u64::from(result.left_bp), u64::from(result.open_bp)),
            (left / weight, open / weight)
        );
        assert_eq!(result.sub_bp_left, (1..weight).contains(&left));
        assert_eq!(result.sub_bp_open, (1..weight).contains(&open));
    }

    // Fable Example 4. Pool the whole-capacity weights and their remaining
    // amounts before displaying a basis-point quotient.
    let result = compute_pooled_budget([
        (
            test_amounts(451_000_000, 3_500, 2_000),
            WindowQuantum::WholePercent,
        ),
        (
            test_amounts(549_000_000, 4_500, 2_000),
            WindowQuantum::WholePercent,
        ),
    ])
    .expect("Fable budget");
    assert_eq!(
        (result.left_bp, result.open_bp, result.held_bp),
        (5_951, 3_951, 2_000)
    );
    assert_eq!(
        render_budget(whole_budget(test_amounts(100, 4_600, 2_000))),
        "46% used (54% left: 34% open to upstroke, 20% held back)",
    );
    assert_eq!(
        render_budget(whole_budget(test_amounts(100, 9_950, 0))),
        ">99% used (<1% left: <1% open to upstroke, 0% held back)",
    );
    assert_eq!(
        render_budget(whole_budget(test_amounts(100, BP_SCALE, 0))),
        "100% used (0% left)"
    );

    let vendor =
        compute_pooled_budget([(test_amounts(100, 2_212, 2_000), WindowQuantum::Hundredth)])
            .expect("one hundredth-precision account");
    assert_eq!(
        render_budget(vendor),
        "22.12% used (77.88% left: 57.88% open to upstroke, 20.00% held back)"
    );

    let dated = dated_pool("monthly", "copilot", 20_000, 19_999);
    let report = pooled_report(&[dated], vec![]);
    let exact = model_row(&report, "gpt-5-mini")
        .standing
        .budget
        .expect("dated budget");
    assert_eq!(
        (exact.left_bp, exact.open_bp, exact.remaining_scaled),
        (0, 0, 10_000)
    );
    assert!(exact.sub_bp_left && exact.sub_bp_open);
    let rendered = render_pooled_summary(&report, false);
    assert!(
        rendered.contains(">99% used (<1% left: <1% open to upstroke, 0% held back)"),
        "{rendered}"
    );
    let extreme = ExactBudget {
        allowance: u64::MAX,
        spent: u64::MAX - 1,
    };
    assert!(whole_budget(extreme.amounts(0).expect("full-width allowance")).sub_bp_open);
}

pub(super) fn run_render_budget_reconciles_whole_percent_split_and_preserves_sub_percent_markers() {
    for (used, reserve, expected) in [
        (
            5_500,
            50,
            "55% used (45% left: 45% open to upstroke, <1% held back)",
        ),
        (
            5_500,
            4_450,
            "55% used (45% left: <1% open to upstroke, 45% held back)",
        ),
        (
            5_500,
            1_050,
            "55% used (45% left: 34% open to upstroke, 11% held back)",
        ),
        (
            9_850,
            75,
            "99% used (1% left: <1% open to upstroke, <1% held back)",
        ),
        (
            9_950,
            50,
            ">99% used (<1% left: 0% open to upstroke, <1% held back)",
        ),
    ] {
        assert_eq!(
            render_budget(whole_budget(test_amounts(100, used, reserve))),
            expected
        );
    }
}

pub(super) fn run_request_pool_unmetered_payg_and_stale_slots_excluded_from_percent_with_coverage_disclosure()
 {
    let live = test_pool("live", None);
    let live_reply = window_report(&live, POOLED_NOW, 0, 4_600);
    let mut pools = vec![live];
    let mut replies = vec![live_reply];
    for (name, kind) in [
        ("request", PoolKind::RequestPool),
        ("unmetered", PoolKind::Unmetered),
        ("payg", PoolKind::ApiKey),
    ] {
        let pool = PoolSpec {
            kind,
            ..test_pool(name, Some(name))
        };
        // A vendor-shaped reply still cannot turn these into subscriptions.
        replies.push(window_report(&pool, POOLED_NOW, 0, 0));
        pools.push(pool);
    }
    for (name, class) in [
        ("stale", CoverageClass::Stale),
        ("missing", CoverageClass::Missing),
        ("expired", CoverageClass::Expired),
        ("unreadable-week", CoverageClass::Unreadable),
        ("unreadable-model-windows", CoverageClass::Unreadable),
        ("unreadable-model-cap", CoverageClass::Unreadable),
    ] {
        let pool = test_pool(name, Some(name));
        let mut reply = window_report(&pool, POOLED_NOW, 0, 0);
        let weekly = reply.windows.last_mut().expect("weekly reading");
        match name {
            "stale" => reply.as_of = Some(POOLED_NOW - WINDOW_FRESH_MAX_AGE_SECS - 1),
            "missing" => reply.windows.retain(|row| row.period != BucketPeriod::Week),
            "expired" => weekly.resets_at = Some(POOLED_NOW),
            "unreadable-week" => {
                weekly.state = WindowState::Unreadable;
                weekly.used_bp = None;
                weekly.resets_at = None;
            }
            "unreadable-model-windows" => {
                reply.model_windows = Some(ModelWindowsStatus::Unreadable)
            }
            "unreadable-model-cap" => {
                reply.model_windows = Some(ModelWindowsStatus::Truncated);
                reply.windows.push(WindowObservation {
                    period: BucketPeriod::Week,
                    scope: OPUS_CAP,
                    state: WindowState::Unreadable,
                    used_bp: None,
                    resets_at: None,
                });
            }
            _ => panic!("unexpected case {name}"),
        }
        // The individual fixture has no other account to hide a false positive.
        let excluded = pooled_report(std::slice::from_ref(&pool), vec![reply.clone()]);
        let mut expected = CoverageSummary::default();
        expected.record(class);
        assert_eq!(excluded.coverage, expected, "{name}");
        assert!(!excluded.has_live_windows, "{name}");
        assert!(excluded.coupling.is_empty(), "{name}");
        assert!(
            excluded
                .models
                .iter()
                .all(|row| row.standing.budget.is_none()),
            "{name}"
        );
        pools.push(pool);
        replies.push(reply);
    }
    let report = pooled_report(&pools, replies);
    assert!(report.has_live_windows);
    assert_eq!(
        report.coverage,
        CoverageSummary {
            subscription_windows: 1,
            request_pool: 1,
            unmetered: 1,
            payg: 1,
            missing: 1,
            stale: 1,
            expired: 1,
            unreadable: 3,
            ..CoverageSummary::default()
        }
    );
    assert_eq!(
        model_row(&report, OPUS)
            .standing
            .budget
            .expect("live budget")
            .left_bp,
        5_400
    );
    let rendered = render_pooled_summary(&report, false);
    assert!(rendered.contains("excluded 1 request pool, 1 unmetered, 1 undated PAYG, 1 missing, 1 stale, 1 expired, 3 unreadable"));

    for (profile, wrong_account) in [
        (None, AccountKind::Profile),
        (Some("work"), AccountKind::Default),
    ] {
        let pool = test_pool("account-kind", profile);
        let mut reply = window_report(&pool, POOLED_NOW, 0, 0);
        reply.account = Some(wrong_account);
        let mismatch = pooled_report(&[pool], vec![reply]);
        assert!(!mismatch.has_live_windows);
        assert_eq!(mismatch.coverage.missing, 1);
    }
    let pool = test_pool("fingerprint", None);
    let mut windows = pooled_snapshot(vec![window_report(&pool, POOLED_NOW, 0, 0)]);
    windows.pools_sha256 = Some("0".repeat(64));
    let fingerprint = pools_fingerprint_sha256(std::slice::from_ref(&pool));
    assert!(find_pool_snapshot(&windows, &pool, &fingerprint).is_none());
    let mismatch = build_pooled_report(&[pool], &windows, None, &fingerprint, POOLED_NOW);
    assert!(!mismatch.has_live_windows && mismatch.coupling.is_empty());
    assert_eq!(mismatch.coverage.missing, 1);

    let uncatalogued = PoolSpec {
        kind: PoolKind::ApiKey,
        ..dated_pool("external billing", "uncatalogued", 100, 50)
    };
    let exact = pooled_report(&[uncatalogued], vec![]);
    assert!(exact.models.is_empty());
    assert!(!exact.has_live_windows && exact.coupling.is_empty());
    assert_eq!(
        exact.coverage,
        CoverageSummary {
            exact: 1,
            ..CoverageSummary::default()
        }
    );
    assert!(render_pooled_summary(&exact, false).contains("1 exact monthly"));
}

pub(super) fn run_model_windows_truncated_allows_present_model_and_fails_closed_for_omitted_model()
{
    let pool = test_pool("claude", None);
    let mut reply = poll_reply(
        &pool,
        POOLED_NOW,
        &[
            (BucketPeriod::FiveHour, WEEK_ALL, 500),
            (BucketPeriod::Week, WEEK_ALL, 1_000),
            (BucketPeriod::Week, OPUS_CAP, 2_500),
        ],
    );
    reply.model_windows = Some(ModelWindowsStatus::Truncated);
    let report = pooled_report(std::slice::from_ref(&pool), vec![reply.clone()]);
    assert!(report.has_live_windows);
    assert_eq!(
        model_row(&report, OPUS)
            .standing
            .budget
            .expect("present cap")
            .left_bp,
        7_500
    );
    let sonnet = model_row(&report, SONNET);
    assert!(sonnet.standing.budget.is_none());
    assert_eq!(sonnet.standing.coverage.missing, 1);
    assert!(report.coupling.iter().all(|item| matches!(
        item,
        CouplingDisclosure::Shared { models, .. } if !models.contains(&SONNET)
    )));

    reply.windows.retain(|window| window.scope != OPUS_CAP);
    for (status, eligible) in [
        (Some(ModelWindowsStatus::Truncated), false),
        (None, false),
        (Some(ModelWindowsStatus::Read), true),
        (Some(ModelWindowsStatus::Absent), true),
    ] {
        reply.model_windows = status;
        let report = pooled_report(std::slice::from_ref(&pool), vec![reply.clone()]);
        assert_eq!(report.has_live_windows, eligible, "{status:?}");
        assert_eq!(
            model_row(&report, OPUS).standing.budget.is_some(),
            eligible,
            "{status:?}"
        );
        assert_eq!(
            model_row(&report, SONNET).standing.budget.is_some(),
            eligible,
            "{status:?}"
        );
    }
}

pub(super) fn run_future_dated_alias_does_not_shadow_fresh_alias_in_pooled_report() {
    let fresh = test_pool("fresh", None);
    let future = PoolSpec {
        reserve_bp: 2_000,
        ..test_pool("future", None)
    };
    let fresh_reply = window_report(&fresh, POOLED_NOW - 10, 0, 4_600);
    let mut future_reply = window_report(&future, POOLED_NOW, BP_SCALE, BP_SCALE);
    future_reply.as_of = Some(POOLED_NOW + CLOCK_AHEAD_MAX_SECS + 1);
    let report = pooled_report(&[future, fresh], vec![future_reply, fresh_reply]);
    assert_eq!(report.coverage.subscription_windows, 1);
    for model in [OPUS, SONNET] {
        let standing = model_row(&report, model).standing;
        let budget = standing.budget.expect("eligible fresh alias");
        assert_eq!(
            (budget.used_bp, budget.open_bp, budget.held_bp),
            (4_600, 3_400, 2_000)
        );
        assert_eq!(
            standing.burst,
            BurstReadiness {
                ready_accounts: 1,
                total_accounts: 1,
                next: None
            }
        );
    }

    let small = dated_pool("small", "copilot", 100, 50);
    let large = PoolSpec {
        reserve_bp: 2_000,
        ..dated_pool("large", "copilot", 200, 100)
    };
    let metered = pooled_report(&[small, large], vec![]);
    assert_eq!(metered.coverage.exact, 1);
    let budget = model_row(&metered, "gpt-5-mini")
        .standing
        .budget
        .expect("deduplicated metered slot");
    assert_eq!(
        (budget.left_bp, budget.open_bp, budget.held_bp),
        (5_000, 3_000, 2_000)
    );
}

pub(super) fn run_five_hour_alias_is_independent_of_sibling_eligibility() {
    let opus = test_pool("opus", None);
    let sibling = PoolSpec {
        reserve_bp: 2_000,
        ..test_pool("sibling", None)
    };
    let five_reset = POOLED_NOW + 300;
    let weekly_reset = POOLED_NOW + 1_200;
    let mut older = poll_reply(
        &opus,
        POOLED_NOW - 100,
        &[
            (BucketPeriod::FiveHour, WEEK_ALL, 500),
            (BucketPeriod::Week, WEEK_ALL, 4_600),
            (BucketPeriod::Week, OPUS_CAP, 1_000),
        ],
    );
    older.model_windows = Some(ModelWindowsStatus::Truncated);
    for (keep_fable, five_used, week_used, left_bp, open_bp, ready_accounts, next) in [
        (true, BP_SCALE, 4_600, 9_000, 6_800, 0, Some(five_reset)),
        (false, 0, 4_000, 9_000, 7_000, 1, None),
        (false, 0, 8_100, 3_800, 0, 0, Some(weekly_reset)),
    ] {
        let mut rows = vec![
            (BucketPeriod::FiveHour, WEEK_ALL, five_used),
            (BucketPeriod::Week, WEEK_ALL, week_used),
            (BucketPeriod::Week, SONNET_CAP, 1_000),
        ];
        if keep_fable {
            rows.push((
                BucketPeriod::Week,
                BucketScope::Model(ModelScope::Fable),
                1_000,
            ));
        }
        let mut newer = poll_reply(&sibling, POOLED_NOW, &rows);
        newer.model_windows = Some(ModelWindowsStatus::Truncated);
        for window in &mut newer.windows {
            window.resets_at = Some(if window.period == BucketPeriod::FiveHour {
                five_reset
            } else {
                weekly_reset
            });
        }
        let pools = [opus.clone(), sibling.clone()];
        let before = pooled_report(&pools, vec![older.clone(), newer.clone()]);
        newer.windows.retain(|window| window.scope != SONNET_CAP);
        let after = pooled_report(&pools, vec![older.clone(), newer]);
        assert!(model_row(&before, SONNET).standing.budget.is_some());
        assert!(model_row(&after, SONNET).standing.budget.is_none());
        let standing = model_row(&before, OPUS).standing;
        assert_eq!(standing, model_row(&after, OPUS).standing);
        let budget = standing
            .budget
            .expect("older alias has the eligible Opus cap");
        assert_eq!(
            (budget.left_bp, budget.open_bp, budget.held_bp),
            (left_bp, open_bp, left_bp - open_bp),
            "weekly meter at {week_used} bp used",
        );
        assert_eq!(
            standing.burst,
            BurstReadiness {
                ready_accounts,
                total_accounts: 1,
                next
            }
        );
        if next == Some(weekly_reset) {
            let summary = render_pooled_summary(&after, false);
            assert!(
                summary.contains("burst 0 of 1 ready, next 03:06Z"),
                "{summary}"
            );
        }
    }
}

pub(super) fn run_model_cap_from_alias_with_expired_week_all_cannot_block_a_live_route() {
    let older = test_pool("older", None);
    let expired = PoolSpec {
        reserve_bp: 2_000,
        ..test_pool("expired", None)
    };
    let windows = |pool, time, opus| {
        poll_reply(
            pool,
            time,
            &[
                (BucketPeriod::FiveHour, WEEK_ALL, 0),
                (BucketPeriod::Week, WEEK_ALL, 2_000),
                (BucketPeriod::Week, OPUS_CAP, opus),
            ],
        )
    };
    let eligible = windows(&older, POOLED_NOW - 30, 1_000);
    let mut newer = windows(&expired, POOLED_NOW, BP_SCALE);
    let weekly = newer
        .windows
        .iter_mut()
        .find(|window| window.period == BucketPeriod::Week && window.scope == WEEK_ALL)
        .expect("weekly account meter");
    weekly.resets_at = Some(POOLED_NOW);
    let report = pooled_report(&[older, expired], vec![eligible, newer]);
    let standing = model_row(&report, OPUS).standing;
    let budget = standing.budget.expect("older alias remains eligible");
    assert_eq!((budget.left_bp, budget.open_bp), (9_000, 7_000));
    assert_eq!(
        standing.burst,
        BurstReadiness {
            ready_accounts: 1,
            total_accounts: 1,
            next: None
        }
    );
}

fn brute_force_joint(scopes: &QuotaScopes, amount: impl Fn(CapacityAmounts) -> u128) -> u128 {
    let mut best = 0;
    for a in 0..=6 {
        for b in 0..=6 {
            for c in 0..=6 {
                if scopes.iter().all(|(models, &cap)| {
                    [("A", a), ("B", b), ("C", c)]
                        .into_iter()
                        .filter(|(model, _)| models.contains(model))
                        .map(|(_, work)| work)
                        .sum::<u128>()
                        <= amount(cap)
                }) {
                    best = best.max(a + b + c);
                }
            }
        }
    }
    best
}

fn coupling_fixture(scopes: impl IntoIterator<Item = ModelSet>) -> CouplingAccount {
    let scopes = scopes
        .into_iter()
        .map(|models| (models, test_amounts(100, 2_212, 0)))
        .collect();
    CouplingAccount {
        scopes,
        hundredth_models: ModelSet::new(),
    }
}

pub(super) fn run_prop_14_laminar_shared_coupling_matches_brute_force_and_rejects_crossing_scopes()
{
    let mut rng = SplitMix64::new(0x14_2026_1218);
    let all: ModelSet = ["A", "B", "C"].into();
    let ab: ModelSet = ["A", "B"].into();
    let bc: ModelSet = ["B", "C"].into();
    for trial in 0..1_000 {
        let mut scopes = QuotaScopes::new();
        let root = trial % 2 == 0;
        for members in [&["A"][..], &["B"], &["C"], &["A", "B"], &["A", "B", "C"]] {
            let keep = match members.len() {
                1 if !root => true,
                3 => root,
                _ => rng.gen_range_u64(0, 1) == 1,
            };
            if keep {
                let weight = rng.gen_range_u64(0, 6);
                let remaining = rng.gen_range_u64(0, weight);
                let open = rng.gen_range_u64(0, remaining);
                scopes.insert(
                    members.iter().copied().collect(),
                    CapacityAmounts {
                        weight: u128::from(weight),
                        remaining_scaled: u128::from(remaining),
                        open_scaled: u128::from(open),
                    },
                );
            }
        }
        let joint = laminar_joint(&scopes, &all).expect("small laminar family");
        assert_eq!(joint.weight, brute_force_joint(&scopes, |cap| cap.weight));
        assert_eq!(
            joint.remaining_scaled,
            brute_force_joint(&scopes, |cap| cap.remaining_scaled)
        );
        assert_eq!(
            joint.open_scaled,
            brute_force_joint(&scopes, |cap| cap.open_scaled)
        );
    }

    for accounts in [
        vec![coupling_fixture([ab.clone(), bc.clone()])],
        vec![coupling_fixture([ab]), coupling_fixture([bc])],
    ] {
        let crossing = coupling_disclosures(&accounts, &[]);
        assert_eq!(
            crossing,
            vec![CouplingDisclosure::NonLaminar {
                models: vec!["A", "B", "C"]
            }]
        );
        let report = PooledReport {
            has_live_windows: true,
            coverage: CoverageSummary::default(),
            models: vec![],
            coupling: crossing,
            note: None,
            verbose_pools: vec![],
        };
        let rendered = render_pooled_summary(&report, false);
        assert!(
            rendered.contains("shared: A, B, C draw on overlapping quotas"),
            "{rendered}"
        );
        assert!(!rendered.contains('%'), "{rendered}");
    }

    let account_a = test_pool("haiku and fable", None);
    let account_b = test_pool("fable and sonnet", Some("profile"));
    let fable = BucketScope::Model(ModelScope::Fable);
    let haiku = BucketScope::Model(ModelScope::Haiku);
    let replies = [(&account_a, haiku), (&account_b, SONNET_CAP)]
        .into_iter()
        .map(|(pool, other)| {
            let mut reply = poll_reply(
                pool,
                POOLED_NOW,
                &[
                    (BucketPeriod::Week, WEEK_ALL, 500),
                    (BucketPeriod::Week, fable, 500),
                    (BucketPeriod::Week, other, 500),
                ],
            );
            reply.model_windows = Some(ModelWindowsStatus::Truncated);
            reply
        })
        .collect();
    let report = pooled_report(&[account_a, account_b], replies);
    assert_eq!(
        report.coupling,
        vec![CouplingDisclosure::NonLaminar {
            models: vec![
                "claude-fable-5-2",
                "claude-haiku-4-5",
                "claude-sonnet-4-5",
                SONNET
            ]
        }],
    );
    let rendered = render_pooled_summary(&report, false);
    let shared = rendered
        .lines()
        .find(|line| line.starts_with("shared: "))
        .expect("cross-slot disclosure");
    assert!(!shared.contains('%'), "{rendered}");

    let google = PoolSpec {
        agent: "antigravity".into(),
        ..test_pool("google", None)
    };
    let reply = poll_reply(
        &google,
        POOLED_NOW,
        &[
            (BucketPeriod::FiveHour, BucketScope::Gemini, 0),
            (BucketPeriod::Week, BucketScope::Gemini, 2_212),
        ],
    );
    let report = pooled_report(&[google], vec![reply]);
    let gemini = model_row(&report, "gemini-4-neon")
        .standing
        .budget
        .expect("Gemini quota");
    assert_eq!(gemini.left_bp, 7_788);
    let [CouplingDisclosure::Shared { joint, .. }] = report.coupling.as_slice() else {
        panic!("expected a single shared Gemini quota");
    };
    assert_eq!(joint.left_bp, gemini.left_bp);
    assert_eq!(joint.quantum, WindowQuantum::Hundredth);
    for verbose in [false, true] {
        let rendered = render_pooled_summary(&report, verbose);
        assert!(
            rendered.contains("gemini-4-neon: 22.12% used (77.88% left"),
            "{rendered}"
        );
        assert!(
            rendered.contains("77.88% left in all, not 77.88% each"),
            "{rendered}"
        );
    }
}

pub(super) fn run_astra_6_3_shares_codex_windows_and_efforts_without_adding_capacity() {
    let model = "gpt-6.3-astra";
    let codex = PoolSpec {
        agent: "codex".into(),
        ..test_pool("codex", None)
    };
    let reply = window_report(&codex, POOLED_NOW, 0, 3_000);
    let report = pooled_report(&[codex], vec![reply]);
    let astra = model_row(&report, model);
    assert_eq!(astra.standing, model_row(&report, "gpt-6.2-sol").standing);
    assert_eq!(astra.standing.burst.total_accounts, 1);
    assert!(astra.strata.is_empty());
    for effort in Effort::ALL {
        assert!(route_supports_stratum("codex", model, effort), "{effort}");
    }
    let shared: Vec<_> = report
        .coupling
        .iter()
        .filter_map(|item| match item {
            CouplingDisclosure::Shared { models, joint } if models.contains(&model) => Some(*joint),
            _ => None,
        })
        .collect();
    let [joint] = shared.as_slice() else {
        panic!("expected a single shared Codex quota");
    };
    assert_eq!(joint.left_bp, 7_000);
    assert_eq!(astra.standing.budget, Some(*joint));
}

pub(super) fn run_burst_readiness_and_xhigh_max_strata_appear_only_when_routes_differ() {
    let held = PoolSpec {
        reserve_bp: BP_SCALE,
        ..test_pool("reserved", None)
    };
    let held_reply = window_report(&held, POOLED_NOW, 0, 0);
    assert!(
        held_reply
            .windows
            .iter()
            .all(|row| row.resets_at.is_some_and(|reset| reset > POOLED_NOW))
    );
    let report = pooled_report(&[held], vec![held_reply]);
    let standing = model_row(&report, OPUS).standing;
    assert_eq!(
        standing.burst,
        BurstReadiness {
            ready_accounts: 0,
            total_accounts: 1,
            next: None
        }
    );
    assert_eq!(
        standing.budget.expect("fully reserved live quota").open_bp,
        0
    );
    let rendered = render_pooled_summary(&report, false);
    assert!(rendered.contains("burst 0 of 1 ready"), "{rendered}");
    assert!(!rendered.contains("next "), "{rendered}");

    let claude = test_pool("claude", None);
    let google = PoolSpec {
        agent: "antigravity".into(),
        ..test_pool("google", None)
    };
    let codex = PoolSpec {
        agent: "codex".into(),
        ..test_pool("codex", None)
    };
    let third_party = BucketScope::Model(ModelScope::ThirdParty);
    let replies = vec![
        window_report(&claude, POOLED_NOW, 0, 2_000),
        window_report(&codex, POOLED_NOW, 0, 3_000),
        poll_reply(
            &google,
            POOLED_NOW,
            &[
                (BucketPeriod::FiveHour, BucketScope::Gemini, 0),
                (BucketPeriod::Week, BucketScope::Gemini, 4_000),
                (BucketPeriod::FiveHour, third_party, 0),
                (BucketPeriod::Week, third_party, 5_000),
            ],
        ),
    ];
    let report = pooled_report(&[claude, codex, google], replies);
    let opus = model_row(&report, OPUS);
    assert_eq!(opus.standing.burst.total_accounts, 2);
    let [(Effort::XHigh, xhigh), (Effort::Max, max)] = opus.strata.as_slice() else {
        panic!("Opus has two restricted strata");
    };
    for restricted in [xhigh, max] {
        assert_eq!(restricted.burst.total_accounts, 1);
        assert_eq!(
            restricted
                .budget
                .expect("catalogued Claude Code route")
                .left_bp,
            8_000
        );
    }
    let neon = model_row(&report, "gemini-4-neon");
    assert_eq!(neon.standing.burst.total_accounts, 1);
    let [(Effort::Max, max)] = neon.strata.as_slice() else {
        panic!("Neon supports XHigh but not Max");
    };
    assert!(max.budget.is_none());
    let sol = model_row(&report, "gpt-6.2-sol");
    assert!(sol.strata.is_empty());
    assert!(sol.standing.budget.is_some());
    let rendered = render_pooled_summary(&report, false);
    assert!(rendered.contains("  xhigh: 20% used"), "{rendered}");
    assert!(
        rendered.contains("  max: no compatible capacity reading"),
        "{rendered}"
    );
    for effort in [Effort::XHigh, Effort::Max] {
        assert!(route_supports_stratum("claude-code", OPUS, effort));
        assert!(route_supports_stratum("codex", "gpt-6.2-sol", effort));
        assert!(route_supports_stratum("copilot", "gpt-5-mini", effort));
        assert!(!route_supports_stratum("antigravity", OPUS, effort));
    }
    assert!(route_supports_stratum(
        "antigravity",
        "gemini-4-neon",
        Effort::XHigh
    ));
    assert!(!route_supports_stratum(
        "antigravity",
        "gemini-4-neon",
        Effort::Max
    ));

    // A base row can have compatible capacity before its route is known
    // to the catalog. Only catalogued routes qualify for these strata.
    let new_codex = PoolSpec {
        agent: "codex".into(),
        ..test_pool("unlisted model", None)
    };
    let external = dated_pool("unlisted agent", "external", 100, 25);
    for (pool, model) in [(new_codex, "new-codex-model"), (external, "gpt-6.2-sol")] {
        let windows = pooled_snapshot(vec![window_report(&pool, POOLED_NOW, 0, 2_000)]);
        let fingerprint = pools_fingerprint_sha256(std::slice::from_ref(&pool));
        let snapshot = find_pool_snapshot(&windows, &pool, &fingerprint);
        let aliases = AccountAliases {
            reserve_bp: pool.reserve_bp,
            aliases: vec![PoolAlias::classify(&pool, snapshot, POOLED_NOW)],
        };
        let slot = pool.account_slot();
        let projected = project_slot(&slot, &aliases, [model], None, POOLED_NOW);
        let row = pooled_model(model, &[projected]);
        assert!(row.standing.budget.is_some());
        assert_eq!(
            row.strata
                .iter()
                .map(|(effort, _)| *effort)
                .collect::<Vec<_>>(),
            [Effort::XHigh, Effort::Max]
        );
        assert!(
            row.strata
                .iter()
                .all(|(_, standing)| standing.budget.is_none())
        );
    }
}
