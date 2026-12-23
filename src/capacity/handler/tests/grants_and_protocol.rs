#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;
use crate::capacity::calibrate::{
    BucketEstimate, BucketStandingSpec, Calibrator, ModelScope, PollCapture, PoolSpec,
    StandingReadingSpec,
};

fn route(
    ledger: &Ledger,
    request: &Request,
    now: u64,
    pools: &[Listed],
    standings: &[PoolStanding],
) -> Record {
    ledger.decide_with_standings(request.render().as_bytes(), ts(now), pools, standings)
}

fn route_answer(record: &Record) -> &Answer {
    let Record::Asked { answer, .. } = record else {
        panic!("expected an answer to a request, got {record:?}");
    };
    answer
}

fn assert_bound<'a>(record: &'a Record, pool: &str) -> &'a Grant {
    let Answer::Grant(grant) = route_answer(record) else {
        panic!("expected a grant on {pool}, got {record:?}");
    };
    assert!(
        grant
            .binding
            .as_ref()
            .is_some_and(|binding| binding.pool.names(pool))
    );
    grant
}

fn assert_denied(record: &Record, reason: &str, as_of: Option<Time>) {
    let Answer::Deny(deny) = route_answer(record) else {
        panic!("expected {reason}, got {record:?}");
    };
    assert_eq!(deny.reason.as_str(), reason);
    assert_eq!(deny.as_of, as_of);
}

fn assert_wait(record: &Record, reason: &str, until: u64, as_of: Option<Time>) {
    let Answer::Wait(wait) = route_answer(record) else {
        panic!("expected {reason} until {until}, got {record:?}");
    };
    assert_eq!(wait.reason.as_str(), reason);
    assert_eq!(wait.until, ts(until));
    assert_eq!(wait.as_of, as_of);
}

fn fresh_standing(
    pool: &Listed,
    buckets: Vec<BucketStanding>,
    as_of: Option<u64>,
    received_at: u64,
) -> PoolStanding {
    PoolStanding {
        slot: AccountSlotKey {
            agent: pool.agent.clone(),
            account_key_sha256: Some(pool.binding.pool.sha256()),
        },
        policy: PoolRoutePolicy::Subscription,
        reserve_bp: 0,
        reading: StandingReading::Fresh {
            as_of: as_of.map(ts),
            received_at: ts(received_at),
            buckets,
        },
    }
}

fn meter(
    period: BucketPeriod,
    scope: BucketScope,
    used_bp: u32,
    route_capacity_micros: u64,
    reset: Option<u64>,
) -> BucketStanding {
    BucketStanding {
        period,
        scope,
        used_bp,
        monthly_spent_micros: None,
        resets_at: reset.map(ts),
        route_capacity_micros,
    }
}

fn seed_bound(ledger: &mut Ledger, request: &Request, pool: &Listed, at: u64) {
    let grant = grant_of(
        request.work().as_str(),
        &format!("g-{:04}", ledger.grants_given + 1),
        pool.agent.as_str(),
        Some(pool.binding.clone()),
        at,
    );
    ledger
        .apply(&grant_record(request, grant))
        .expect("seed bound grant");
}

#[test]
fn decide_delegates_to_decide_with_standings_and_calibration_view_reflects_open_and_closed() {
    let pools = [listed("codex", "pool-x", None)];
    let [pool] = &pools;
    let mut ledger = Ledger::new();
    let open = request_candidates(
        "open",
        &[("claude-code", "claude-opus-5-5"), ("codex", "gpt-6-astra")],
        None,
    );
    let record = route(&ledger, &open, T1, &pools, &[]);
    assert_eq!(
        ledger.decide(open.render().as_bytes(), ts(T1), &pools),
        record
    );
    assert_bound(&record, "pool-x");
    ledger.apply(&record).expect("first grant applies");

    let unbound = request_with("unbound", "build", "copilot", "gpt-5-mini", None, None);
    let given = route(&ledger, &unbound, T1, &pools, &[]);
    ledger.apply(&given).expect("unbound grant applies");
    let closed_request = request_with(
        "closed",
        "review",
        "codex",
        "gpt-5-codex",
        UsdMicros::new(73),
        None,
    );
    seed_bound(&mut ledger, &closed_request, pool, T1);
    let closed = close_of("g-0003", Outcome::Held, UsdMicros::new(50));
    ledger
        .apply(&closed_record(closed, "g-0003", T2))
        .expect("bound close applies");
    let not_started = close_of("g-0002", Outcome::NotStarted, UsdMicros::new(23));
    ledger
        .apply(&closed_record(not_started, "g-0002", T3))
        .expect("unbound close applies");

    let digest = pool.binding.pool.sha256();
    assert_eq!(
        ledger.calibration_view(),
        LedgerView {
            grants_given: 3,
            last_closed_seq: 3,
            open: vec![OpenGrantView {
                seq: 1,
                agent: "codex".to_owned(),
                pool_sha256: Some(digest.clone()),
                model: Name::of("gpt-6-astra"),
                grant_at: T1,
                expected_micros: None,
            }],
            closed: vec![
                ClosedGrantView {
                    seq: 3,
                    agent: "codex".to_owned(),
                    pool_sha256: Some(digest),
                    model: Name::of("gpt-5-codex"),
                    grant_at: T1,
                    closed_at: T2,
                    expected_micros: Some(73),
                    evidence: BurnEvidence::Complete(50),
                    outcome: Outcome::Held,
                },
                ClosedGrantView {
                    seq: 2,
                    agent: "copilot".to_owned(),
                    pool_sha256: None,
                    model: Name::of("gpt-5-mini"),
                    grant_at: T1,
                    closed_at: T3,
                    expected_micros: None,
                    evidence: BurnEvidence::NotStarted,
                    outcome: Outcome::NotStarted,
                },
            ],
        }
    );

    // Keep fit and reset times equal so warmth alone can override pool order.
    for (agent, model, window) in [
        ("claude-code", "claude-opus-5-5", 3_600),
        ("codex", "gpt-6-astra", 300),
    ] {
        let pools = [listed(agent, "first", None), listed(agent, "later", None)];
        let [_, later] = &pools;
        let standings = pools.each_ref().map(|pool| {
            fresh_standing(
                pool,
                vec![meter(
                    BucketPeriod::Week,
                    BucketScope::All,
                    0,
                    DEFAULT_NEED_MICROS * 4,
                    Some(T3 + 120),
                )],
                Some(T2),
                T2,
            )
        });
        let ask = request_with("ask", "build", agent, model, None, None);
        let seed = request_with("seed", "build", agent, model, None, None);
        for (at, winner) in [
            (T3 - window, "later"),
            (T3 - window - 1, "first"),
            (T3 + 1, "first"),
        ] {
            let mut ledger = Ledger::new();
            seed_bound(&mut ledger, &seed, later, at);
            assert_bound(&route(&ledger, &ask, T3, &pools, &standings), winner);
        }
        for (outcome, winner) in [(Outcome::Held, "later"), (Outcome::NotStarted, "first")] {
            let mut ledger = Ledger::new();
            seed_bound(&mut ledger, &seed, later, T3 - window - 10);
            let close = close_of("g-0001", outcome, UsdMicros::new(0));
            ledger
                .apply(&closed_record(close, "g-0001", T3 - window))
                .expect("seed close");
            assert_bound(&route(&ledger, &ask, T3, &pools, &standings), winner);
        }
    }
}

#[test]
fn source1_hold_propagates_across_aliases_sharing_an_account_slot() {
    let pools = [
        listed("codex", "held-first", None),
        listed("codex", "held-last", None),
        listed("codex", "alias", None),
    ];
    let mut ledger = Ledger::new();
    let session = Name::of("alias-session");
    let initial = request_for_session("initial", "codex", session.clone());
    seed_bound(&mut ledger, &initial, &pools[2], T1);
    let mut standings = pools
        .each_ref()
        .map(|pool| fresh_standing(pool, Vec::new(), None, T1));
    let shared_slot = standings[0].slot.clone();
    let longest = T3 + 120;
    for (index, until) in [(0, T3 + 60), (1, longest)] {
        let work = format!("held-{index}");
        seed_bound(&mut ledger, &request(&work, "codex"), &pools[index], T1);
        let id = format!("g-{:04}", ledger.grants_given);
        let close = close_of(&id, limited(Some(until)), None);
        ledger
            .apply(&closed_record(close, &id, T2))
            .expect("record the hold");
    }
    for standing in &mut standings {
        standing.slot = shared_slot.clone();
        standing.reading = StandingReading::Unavailable;
    }
    let ordinary = request("next", "codex");
    let resumed = request_for_session("resumed", "codex", session);
    assert_wait(
        &route(&ledger, &ordinary, T3, &pools, &standings),
        "pools-busy",
        longest,
        None,
    );
    assert_wait(
        &route(&ledger, &resumed, T3, &pools, &standings),
        "session-pool-busy",
        longest,
        None,
    );
    assert_bound(
        &route(&ledger, &resumed, longest, &pools, &standings),
        "alias",
    );

    // A pool on another account is eligible while the shared account is held.
    standings[2].slot.account_key_sha256 = Some("separate-account".to_owned());
    assert_bound(&route(&ledger, &ordinary, T3, &pools, &standings), "alias");
}

#[test]
fn prop_15_16_reserve_floor_scale_invariance_all_bucket_pending_draw_and_payg_gate() {
    let pools = [
        listed("claude-code", "first", None),
        listed("claude-code", "second", None),
    ];
    let agent = "claude-code";
    let model = "claude-opus-5-5";
    let candidate_buckets = [
        (BucketPeriod::FiveHour, BucketScope::All),
        (BucketPeriod::Week, BucketScope::All),
        (BucketPeriod::Week, BucketScope::Model(ModelScope::Opus)),
    ];
    let empty = Ledger::new();
    let one_micro = request_with("ask", "build", agent, model, UsdMicros::new(1), None);
    for scale in [1, 100, 1_000] {
        let ask = request_with(
            "ask",
            "build",
            agent,
            model,
            UsdMicros::new(250 * scale),
            None,
        );
        let mut standings = [2_000, 3_000].map(|size| {
            fresh_standing(
                &pools[0],
                vec![meter(
                    BucketPeriod::Week,
                    BucketScope::All,
                    6_000,
                    size * scale,
                    None,
                )],
                Some(T1),
                T1,
            )
        });
        standings[1].slot.account_key_sha256 = Some(pools[1].binding.pool.sha256());
        for standing in &mut standings {
            standing.reserve_bp = 3_000;
        }
        assert_bound(&route(&empty, &ask, T2, &pools, &standings), "second");
        // Even a positive basis-point remainder can floor to zero micro-dollars.
        standings[0].reading = fresh_standing(
            &pools[0],
            vec![meter(BucketPeriod::Week, BucketScope::All, 6_999, 1, None)],
            Some(T1),
            T1,
        )
        .reading;
        assert_denied(
            &route(&empty, &one_micro, T2, &pools[..1], &standings[..1]),
            "pools-exhausted",
            Some(ts(T1)),
        );
    }

    let ask = request_with("ask", "build", agent, model, None, None);
    let [first, second] = pools;
    let alias_pools = [second, first];
    let [alias_pool, original_pool] = &alias_pools;
    for expected in [None, UsdMicros::new(50)] {
        let mut ledger = Ledger::new();
        let in_flight = request_with("in-flight", "build", agent, model, expected, None);
        seed_bound(&mut ledger, &in_flight, original_pool, T1);
        let reset = T3 + 60;
        let burn = expected.map_or(DEFAULT_NEED_MICROS, UsdMicros::get);
        // Keep separate ledger snapshots for the open, unknown-burn and known-burn cases.
        let mut closed = ledger.clone();
        let close = close_of("g-0001", Outcome::Held, None);
        closed
            .apply(&closed_record(close, "g-0001", T2))
            .expect("unknown burn close");
        let mut known = ledger.clone();
        let close = close_of("g-0001", Outcome::Held, UsdMicros::new(burn));
        known
            .apply(&closed_record(close, "g-0001", T2))
            .expect("known burn close");
        for limiting_bucket in candidate_buckets {
            let buckets = candidate_buckets
                .into_iter()
                .map(|(period, scope)| {
                    let size = if (period, scope) == limiting_bucket {
                        burn
                    } else {
                        burn + 1
                    };
                    meter(period, scope, 0, size, Some(reset))
                })
                .collect();
            let alias = fresh_standing(alias_pool, buckets, Some(T2), T2);
            // Both subscriptions share a slot. Exhaust the original so only the alias can grant.
            let original = fresh_standing(
                alias_pool,
                vec![meter(
                    BucketPeriod::Week,
                    BucketScope::All,
                    BP_SCALE,
                    1,
                    None,
                )],
                Some(T2),
                T2,
            );
            let standings = [alias, original];
            for source in [&ledger, &closed, &known] {
                assert_wait(
                    &route(source, &ask, T3, &alias_pools, &standings),
                    "pools-busy",
                    reset,
                    Some(ts(T2)),
                );
            }
        }
    }

    let paid_pools = std::slice::from_ref(original_pool);
    let mut paid = fresh_standing(
        original_pool,
        vec![meter(
            BucketPeriod::Week,
            BucketScope::All,
            0,
            DEFAULT_NEED_MICROS,
            None,
        )],
        Some(T1),
        T1,
    );
    paid.policy = PoolRoutePolicy::Payg {
        paid_authorized: false,
    };
    assert_denied(
        &route(&empty, &ask, T2, paid_pools, std::slice::from_ref(&paid)),
        "pools-exhausted",
        None,
    );
    paid.policy = PoolRoutePolicy::Payg {
        paid_authorized: true,
    };
    assert_bound(&route(&empty, &ask, T2, paid_pools, &[paid]), "first");
}

#[test]
fn resumed_sessions_ignore_reserve_and_exhausted_listed_pools_never_grant_unbound() {
    let pools = [listed("codex", "sticky", Some("/profile"))];
    let session = Name::of("sticky-session");
    let mut ledger = Ledger::new();
    let prior = request_for_session("prior", "codex", session.clone());
    seed_bound(&mut ledger, &prior, &pools[0], T1);
    let resume = request_for_session("resume", "codex", session);
    let next = request_candidates(
        "next",
        &[("claude-code", "claude-opus-5-5"), ("codex", "gpt-5-codex")],
        None,
    );
    let five = meter(
        BucketPeriod::FiveHour,
        BucketScope::All,
        BP_SCALE - 1,
        1,
        None,
    );
    let unrelated = meter(BucketPeriod::Month, BucketScope::Budget, BP_SCALE, 1, None);
    let mut standings = [fresh_standing(
        &pools[0],
        vec![five, unrelated],
        Some(T1),
        T1,
    )];
    standings[0].reserve_bp = 100;
    let bound = route(&ledger, &resume, T2, &pools, &standings);
    assert_eq!(assert_bound(&bound, "sticky").as_of, Some(ts(T1)));
    assert_denied(
        &route(&ledger, &next, T2, &pools, &standings),
        "pools-exhausted",
        Some(ts(T1)),
    );

    let mut five = BucketStanding {
        used_bp: BP_SCALE,
        resets_at: Some(ts(T3 + 60)),
        ..five
    };
    let week = meter(BucketPeriod::Week, BucketScope::All, BP_SCALE, 1, Some(T3));
    standings[0].reading = fresh_standing(&pools[0], vec![five, week], Some(T1), T1).reading;
    assert_wait(
        &route(&ledger, &resume, T2, &pools, &standings),
        "session-pool-busy",
        T3 + 60,
        Some(ts(T1)),
    );
    five.resets_at = Some(ts(T2));
    standings[0].reading = fresh_standing(&pools[0], vec![five, week], Some(T1), T1).reading;
    assert_denied(
        &route(&ledger, &resume, T2, &pools, &standings),
        "session-pool-exhausted",
        Some(ts(T1)),
    );
    assert_denied(
        &route(&ledger, &next, T2, &pools, &standings),
        "pools-exhausted",
        Some(ts(T1)),
    );
}

#[test]
fn a_session_uses_the_first_matching_pool_entry_even_with_a_different_profile() {
    let original = listed("codex", "shared-pool", Some("/original"));
    let mut ledger = Ledger::new();
    let session = Name::of("prior-session");
    seed_bound(
        &mut ledger,
        &request_for_session("prior", "codex", session.clone()),
        &original,
        T1,
    );
    let mut other_profile = listed("codex", "shared-pool", Some("/other"));
    other_profile.binding.pool =
        Name::from_sha256(&original.binding.pool.sha256()).expect("pool digest is valid");
    let pools = [other_profile, original];
    let standings = pools
        .each_ref()
        .map(|pool| fresh_standing(pool, Vec::new(), Some(T1), T1));
    let resumed = request_for_session("resumed", "codex", session);
    assert_denied(
        &route(&ledger, &resumed, T2, &pools, &standings),
        "session-pool-gone",
        None,
    );
}

fn offline_unit_optimum(deadlines: &[u64; 3], arrivals: &[u64], used: u8) -> usize {
    let Some((&at, rest)) = arrivals.split_first() else {
        return 0;
    };
    let mut best = offline_unit_optimum(deadlines, rest, used);
    for (pool, &deadline) in deadlines.iter().enumerate() {
        let bit = 1 << pool;
        if at < deadline && used & bit == 0 {
            best = best.max(1 + offline_unit_optimum(deadlines, rest, used | bit));
        }
    }
    best
}

#[test]
fn prop_17_unrounded_t11_earliest_expiry_matches_offline_optimum_over_8750_instances() {
    let pools = [
        listed("codex", "pool-a", None),
        listed("codex", "pool-b", None),
        listed("codex", "pool-c", None),
    ];
    let requests = ["unit-1", "unit-2", "unit-3", "unit-4"].map(|work| {
        request_with(
            work,
            "build",
            "codex",
            "gpt-6-astra",
            UsdMicros::new(1),
            None,
        )
    });
    let mut timelines = Vec::new();
    for a in 0..5 {
        for b in a..5 {
            for c in b..5 {
                for d in c..5 {
                    timelines.push([a, b, c, d]);
                }
            }
        }
    }
    let mut instances = 0;
    for a in 1..=5 {
        for b in 1..=5 {
            for c in 1..=5 {
                let deadlines = [a, b, c];
                for arrivals in &timelines {
                    let raw = offline_unit_optimum(&deadlines, arrivals, 0);
                    let mut ledger = Ledger::new();
                    let mut accepted = 0;
                    for (request, &arrival) in requests.iter().zip(arrivals) {
                        let standings: Vec<_> = pools
                            .iter()
                            .zip(deadlines)
                            .map(|(pool, deadline)| {
                                let used = u32::from(arrival >= deadline) * BP_SCALE;
                                let bucket = meter(
                                    BucketPeriod::Week,
                                    BucketScope::All,
                                    used,
                                    1,
                                    Some(T1 + deadline * 60),
                                );
                                fresh_standing(pool, vec![bucket], Some(T1), T1)
                            })
                            .collect();
                        let record = route(&ledger, request, T1 + arrival * 60, &pools, &standings);
                        if let Answer::Grant(grant) = route_answer(&record) {
                            assert!(grant.binding.is_some());
                            ledger.apply(&record).expect("unit grant applies");
                            accepted += 1;
                        }
                    }
                    assert_eq!(
                        accepted, raw,
                        "deadlines={deadlines:?}, arrivals={arrivals:?}"
                    );
                    instances += 1;
                }
            }
        }
    }
    assert_eq!(instances, 8_750);

    let standings: Vec<_> = pools
        .iter()
        .zip([(30, 120), (40, 60)])
        .map(|(pool, (short, long))| {
            fresh_standing(
                pool,
                vec![
                    meter(
                        BucketPeriod::FiveHour,
                        BucketScope::All,
                        0,
                        1,
                        Some(T1 + short),
                    ),
                    meter(BucketPeriod::Week, BucketScope::All, 0, 1, Some(T1 + long)),
                ],
                Some(T1),
                T1,
            )
        })
        .collect();
    assert_bound(
        &route(&Ledger::new(), &requests[0], T1, &pools[..2], &standings),
        "pool-b",
    );
}

#[test]
fn prop_18_breadth_and_warmth_break_exact_deadline_ties() {
    let model = "claude-opus-5-5";
    let ask = request_candidates(
        "ask",
        &[("claude-code", model), ("antigravity", model)],
        None,
    );
    let pools = [
        listed("claude-code", "broad", None),
        listed("antigravity", "narrow", None),
    ];
    let end = Some(T3 + 120);
    let readings = [
        fresh_standing(
            &pools[0],
            vec![meter(
                BucketPeriod::Week,
                BucketScope::All,
                0,
                DEFAULT_NEED_MICROS,
                end,
            )],
            Some(T2),
            T2,
        ),
        fresh_standing(
            &pools[1],
            vec![meter(
                BucketPeriod::Week,
                BucketScope::Model(ModelScope::ThirdParty),
                0,
                DEFAULT_NEED_MICROS,
                end,
            )],
            Some(T2),
            T2,
        ),
    ];
    assert_bound(
        &route(&Ledger::new(), &ask, T3, &pools, &readings),
        "narrow",
    );

    for (agent, model, window) in [
        ("claude-code", "claude-opus-5-5", 3_600),
        ("codex", "gpt-6-astra", 300),
    ] {
        let pools = [listed(agent, "first", None), listed(agent, "later", None)];
        let standings = pools.each_ref().map(|pool| {
            fresh_standing(
                pool,
                vec![meter(
                    BucketPeriod::Week,
                    BucketScope::All,
                    0,
                    DEFAULT_NEED_MICROS * 4,
                    end,
                )],
                Some(T2),
                T2,
            )
        });
        let ask = request_with("ask", "build", agent, model, None, None);
        let seed = request_with("seed", "build", agent, model, None, None);
        for (at, winner) in [
            (T3 - window, "later"),
            (T3 - window - 1, "first"),
            (T3 + 1, "first"),
        ] {
            let mut ledger = Ledger::new();
            seed_bound(&mut ledger, &seed, &pools[1], at);
            assert_bound(&route(&ledger, &ask, T3, &pools, &standings), winner);
        }
        for (outcome, winner) in [(Outcome::Held, "later"), (Outcome::NotStarted, "first")] {
            let mut ledger = Ledger::new();
            seed_bound(&mut ledger, &seed, &pools[1], T3 - window - 10);
            let close = close_of("g-0001", outcome, UsdMicros::new(0));
            ledger
                .apply(&closed_record(close, "g-0001", T3 - window))
                .expect("seed close");
            assert_bound(&route(&ledger, &ask, T3, &pools, &standings), winner);
        }
    }
}

#[test]
fn prop_21_determinism_bucket_order_independence_as_of_and_replay_with_non_null_as_of() {
    let pools = [
        listed("codex", "longer", None),
        listed("codex", "earlier", None),
    ];
    let mut readings = [
        fresh_standing(
            &pools[0],
            vec![
                meter(
                    BucketPeriod::FiveHour,
                    BucketScope::All,
                    0,
                    DEFAULT_NEED_MICROS,
                    Some(T3 + 30),
                ),
                meter(
                    BucketPeriod::Week,
                    BucketScope::All,
                    0,
                    DEFAULT_NEED_MICROS,
                    Some(T3 + 120),
                ),
            ],
            Some(T1),
            T3,
        ),
        fresh_standing(
            &pools[1],
            vec![
                meter(
                    BucketPeriod::FiveHour,
                    BucketScope::All,
                    0,
                    DEFAULT_NEED_MICROS,
                    Some(T3 + 45),
                ),
                meter(
                    BucketPeriod::Week,
                    BucketScope::All,
                    0,
                    DEFAULT_NEED_MICROS,
                    Some(T3 + 60),
                ),
            ],
            Some(T2),
            T3,
        ),
    ];
    let ask = request("next", "codex");
    let mut ledger = Ledger::new();
    let record = route(&ledger, &ask, T3, &pools, &readings);
    assert_eq!(assert_bound(&record, "earlier").as_of, Some(ts(T1)));
    for standing in &mut readings {
        if let StandingReading::Fresh { buckets, .. } = &mut standing.reading {
            buckets.reverse();
        }
    }
    assert_eq!(route(&ledger, &ask, T3, &pools, &readings), record);
    let mut mixed = readings;
    if let StandingReading::Fresh { as_of, .. } = &mut mixed[0].reading {
        *as_of = None;
    }
    assert_eq!(
        assert_bound(&route(&ledger, &ask, T3, &pools, &mixed), "earlier").as_of,
        None
    );
    mixed[0].reading = StandingReading::Unavailable;
    assert_eq!(
        assert_bound(&route(&ledger, &ask, T3, &pools, &mixed), "earlier").as_of,
        None
    );

    ledger.apply(&record).expect("the dated grant applies");
    let replayed = Ledger::replay(std::slice::from_ref(&record)).expect("the dated grant replays");
    assert_eq!(replayed, ledger);
    assert_eq!(route(&replayed, &ask, T3 + 1, &[], &[]), record);
}

#[test]
fn calibrated_readings_preserve_receipt_time_and_use_the_pool_settlement_cutoff() {
    let pools = [listed("codex", "calibrated", None)];
    let pool = PoolSpec {
        name: "calibrated".to_owned(),
        agent: "codex".to_owned(),
        kind: PoolKind::SubscriptionWindow,
        profile: None,
        reserve_bp: 0,
        monthly_allowance_micros: None,
        monthly_spent_micros: None,
        usable: true,
        held: false,
    };
    let mut spec = PoolStandingSpec {
        slot: pool.account_slot(),
        pool,
        buckets: Vec::new(),
    };
    let mut ledger = Ledger::new();
    let ask = request("next", "codex");
    seed_bound(&mut ledger, &request("prior", "codex"), &pools[0], T1);
    let size = calibrate::MIN_CAPACITY_MICROS;
    let close = close_of("g-0001", Outcome::Held, UsdMicros::new(size));
    ledger
        .apply(&closed_record(close, "g-0001", T2))
        .expect("record the burn");

    let receipt = T2 + SETTLE_LAG_SECS;
    let dated = receipt - 1;
    spec.buckets = vec![
        BucketStandingSpec {
            period: BucketPeriod::FiveHour,
            scope: BucketScope::All,
            reading: Some(StandingReadingSpec {
                used_bp: 0,
                obs_time: dated,
                received_at: receipt + 1,
                as_of_present: true,
                resets_at: None,
            }),
            estimate: BucketEstimate::exact(size),
            published_weight_micros: size,
        },
        BucketStandingSpec {
            period: BucketPeriod::Week,
            scope: BucketScope::All,
            reading: Some(StandingReadingSpec {
                used_bp: 0,
                obs_time: receipt,
                received_at: receipt,
                as_of_present: true,
                resets_at: None,
            }),
            estimate: BucketEstimate::exact(size),
            published_weight_micros: size,
        },
    ];
    let both_dated = PoolStanding::from_calibrated(&spec).expect("two dated readings convert");
    let StandingReading::Fresh {
        as_of,
        received_at,
        buckets,
    } = &both_dated.reading
    else {
        panic!("expected dated buckets");
    };
    assert_eq!((*as_of, *received_at), (Some(ts(dated)), ts(receipt)));
    assert_eq!(buckets.len(), 2);
    assert_denied(
        &route(&ledger, &ask, T3, &pools, &[both_dated]),
        "pools-exhausted",
        Some(ts(dated)),
    );

    for idx in [1, 0] {
        let reading = spec.buckets[idx].reading.as_mut().expect("fresh bucket");
        reading.as_of_present = false;
        reading.obs_time = reading.received_at;
        let standing = PoolStanding::from_calibrated(&spec).expect("undated buckets convert");
        let StandingReading::Fresh {
            as_of,
            received_at,
            buckets,
        } = &standing.reading
        else {
            panic!("expected fresh undated buckets");
        };
        assert_eq!((*as_of, *received_at), (None, ts(receipt)));
        assert_eq!(buckets.len(), 2);
        // A close exactly at received_at minus the settle lag is settled.
        let grant = route(&ledger, &ask, T3, &pools, &[standing]);
        assert_eq!(assert_bound(&grant, "calibrated").as_of, None);
    }

    let valid = spec.buckets[0].reading.expect("fresh bucket");
    for invalid in [
        StandingReadingSpec {
            received_at: u64::MAX,
            ..valid
        },
        StandingReadingSpec {
            obs_time: u64::MAX,
            as_of_present: true,
            ..valid
        },
        StandingReadingSpec {
            resets_at: Some(u64::MAX),
            ..valid
        },
    ] {
        spec.buckets[0].reading = Some(invalid);
        assert_eq!(PoolStanding::from_calibrated(&spec), None);
    }
    for bucket in &mut spec.buckets {
        bucket.reading = None;
    }
    assert!(matches!(
        PoolStanding::from_calibrated(&spec),
        Some(PoolStanding {
            reading: StandingReading::Unavailable,
            ..
        })
    ));
    spec.pool.kind = PoolKind::ApiKey;
    let payg = PoolStanding::from_calibrated(&spec).expect("unbudgeted API pool converts");
    assert_eq!(
        payg.policy,
        PoolRoutePolicy::Payg {
            paid_authorized: false
        }
    );
    spec.pool.monthly_allowance_micros = Some(size);
    let budgeted = PoolStanding::from_calibrated(&spec).expect("budgeted API pool converts");
    assert_eq!(budgeted.policy, PoolRoutePolicy::Budgeted);
    spec.slot.agent = "invalid agent".to_owned();
    assert_eq!(PoolStanding::from_calibrated(&spec), None);
}

#[test]
fn checked_pending_draw_overflow_blocks_the_bucket() {
    let pools = [listed("codex", "pool", None)];
    let key = (BucketPeriod::Week, BucketScope::All);
    let standings = [fresh_standing(
        &pools[0],
        vec![meter(key.0, key.1, 0, u64::MAX, None)],
        Some(T1),
        T1,
    )];
    let tested = RoutePools::new(&pools, &standings);
    let cutoff = T1 - SETTLE_LAG_SECS;
    for (case, mut draw) in [
        (
            "open sum",
            BucketDraw {
                open: add_draw(Some(u128::MAX), Some(1)),
                closed: Vec::new(),
            },
        ),
        (
            "open plus closed",
            BucketDraw {
                open: Some(u128::MAX),
                closed: vec![(T1, Some(1))],
            },
        ),
        (
            "closed sum",
            BucketDraw {
                open: Some(0),
                closed: vec![(T2, Some(1)), (T1, Some(u128::MAX))],
            },
        ),
    ] {
        draw.sum_closed();
        assert_eq!(draw.unsettled_draw(cutoff), None);
        let (_, pool) = tested.iter().next().expect("one listed pool");
        let mut activity = RoutingActivity::default();
        activity.draws.insert((pool.slot, key), draw);
        let open = activity.effective_open(pool.slot, key, u128::from(u64::MAX), cutoff);
        assert_eq!(open, 0, "{case} overflow");
        assert!(matches!(
            route_fit(&pool, &[key], &activity, 1, ts(T1), None),
            RouteFit::Blocked(None)
        ));
    }

    let mut out_of_order = BucketDraw {
        open: Some(0),
        closed: vec![(T2, Some(1)), (T1, Some(u128::MAX))],
    };
    out_of_order.sum_closed();
    assert_eq!(out_of_order.unsettled_draw(T1), Some(1));
    assert_eq!(out_of_order.unsettled_draw(T2), Some(0));
}

#[test]
fn median_of_positive_complete_and_lower_bound_burn_changes_fit_rank() {
    let mut ledger = Ledger::new();
    let model = "claude-opus-5-5";
    let class = "build";
    let first = request_with("first", class, "claude-code", model, None, None);
    let second = request_with("second", class, "claude-code", model, None, None);
    for request in [&first, &second] {
        let grant = route(&ledger, request, T1, &[], &[]);
        ledger.apply(&grant).expect("unbound source of class burn");
    }
    let complete = 1_000_000;
    let first_close = close_of("g-0001", Outcome::Held, UsdMicros::new(complete));
    ledger
        .apply(&closed_record(first_close, "g-0001", T1))
        .expect("complete burn");
    let tokens = TokenUsage::new(TokenCount::new(1_000_000), None, None, None, None)
        .expect("partial input count");
    let second_close = close_full("g-0002", Outcome::Held, None, Some(tokens), None);
    let BurnEvidence::LowerBound(lower) =
        calibrate::burn_evidence("claude-code", &Name::of(model), &second_close)
    else {
        panic!("partial priced tokens must give a lower bound");
    };
    ledger
        .apply(&closed_record(second_close, "g-0002", T1))
        .expect("lower-bound burn");
    let midpoint = (complete + lower) / 2;
    assert!(midpoint > DEFAULT_NEED_MICROS);

    let pools = [
        listed("codex", "early", None),
        listed("codex", "large", None),
    ];
    let ask = request_with("fit", class, "codex", "gpt-6-astra", None, None);
    for (capacity, winner) in [(midpoint - 1, "large"), (midpoint, "early")] {
        let standings: Vec<_> = pools
            .iter()
            .zip([(capacity, T3 + 60), (lower, T3 + 120)])
            .map(|(pool, (size, reset))| {
                fresh_standing(
                    pool,
                    vec![meter(
                        BucketPeriod::Week,
                        BucketScope::All,
                        0,
                        size,
                        Some(reset),
                    )],
                    Some(T2),
                    T2,
                )
            })
            .collect();
        assert_bound(&route(&ledger, &ask, T3, &pools, &standings), winner);
    }
}

#[test]
fn a_burn_under_a_micro_dollar_leaves_the_default_need() {
    let (agent, model) = ("claude-code", "claude-opus-5-6");
    let prior = request_with("prior", "build", agent, model, None, None);
    let mut ledger = Ledger::new();
    let granted = route(&ledger, &prior, T1, &[], &[]);
    ledger.apply(&granted).expect("the unbound grant applies");
    // One cache read is worth 0.2 micros, so the burn rounds down to zero.
    let count = TokenCount::new;
    let tokens = TokenUsage::new(count(0), count(0), count(0), count(1), None);
    let close = close_full("g-0001", Outcome::Held, UsdMicros::new(2), tokens, None);
    let closed = closed_record(close, "g-0001", T1);
    ledger.apply(&closed).expect("the held close applies");

    let (agent, model) = ("codex", "gpt-6-astra");
    let pools = [listed(agent, "early", None), listed(agent, "large", None)];
    let [early, large] = &pools;
    let ask = request_with("fit", "build", agent, model, None, None);
    let need = DEFAULT_NEED_MICROS;
    // `early` resets first, so it wins only if it covers the need.
    for (capacity, winner) in [(need, "early"), (need - 1, "large")] {
        let windows = [(early, capacity, T3 + 60), (large, need, T3 + 120)];
        let standings = windows.map(|(pool, size, reset)| {
            let week = meter(BucketPeriod::Week, BucketScope::All, 0, size, Some(reset));
            fresh_standing(pool, vec![week], Some(T2), T2)
        });
        assert_bound(&route(&ledger, &ask, T3, &pools, &standings), winner);
    }
}

#[test]
fn a_burn_lower_bound_enters_the_class_median_without_its_forecast() {
    let (agent, model) = ("codex", "gpt-6.2-astra");
    let forecast = UsdMicros::new(5_000_000);
    let prior = request_with("prior", "build", agent, model, forecast, None);
    let mut partial = Ledger::new();
    let granted = route(&partial, &prior, T1, &[], &[]);
    partial.apply(&granted).expect("lower-bound grant applies");
    let tokens = TokenUsage::new(TokenCount::new(187_500), None, None, None, None)
        .expect("lower-bound input count");
    let close = close_full("g-0001", Outcome::Held, None, Some(tokens), None);
    let evidence = calibrate::burn_evidence(agent, &Name::of(model), &close);
    assert_eq!(evidence, BurnEvidence::LowerBound(1_500_000), "lower bound");
    let closed = closed_record(close, "g-0001", T1);
    partial.apply(&closed).expect("lower-bound close applies");
    let replayed = Ledger::replay(&[granted, closed]).expect("lower-bound history replays");
    assert_eq!(replayed, partial, "lower bound");

    let closes = [(1, Some(400_000), 100_001)];
    let (unknown, evidence) = replay_budget_closes("claude-code", "claude-opus-5-5", &closes);
    assert_eq!(evidence, [BurnEvidence::Unknown], "unknown burn");

    let pools = [listed(agent, "early", None), listed(agent, "large", None)];
    let [early, large] = &pools;
    let ask = request_with("fit", "build", agent, model, None, None);
    // `early` resets first, so it wins if it covers the need and loses to `large` one
    // micro below it. Unknown burn gives no median, so that need is the $2 default.
    for (case, ledger, capacity, winner) in [
        ("lower bound", &partial, 1_500_000, early),
        ("lower bound", &partial, 1_499_999, large),
        ("unknown burn", &unknown, 2_000_000, early),
        ("unknown burn", &unknown, 1_999_999, large),
    ] {
        let windows = [(early, capacity, T3 + 60), (large, 5_000_000, T3 + 120)];
        let standings = windows.map(|(pool, size, reset)| {
            let week = meter(BucketPeriod::Week, BucketScope::All, 0, size, Some(reset));
            fresh_standing(pool, vec![week], Some(T2), T2)
        });
        let record = route(ledger, &ask, T3, &pools, &standings);
        let Answer::Grant(grant) = route_answer(&record) else {
            panic!("{case}, early capacity {capacity}: expected a grant, got {record:?}");
        };
        assert_eq!(
            grant.binding.as_ref(),
            Some(&winner.binding),
            "{case}, early capacity {capacity}"
        );
    }

    let week = |used_bp, size, reset| {
        let (period, scope) = (BucketPeriod::Week, BucketScope::All);
        meter(period, scope, used_bp, size, reset)
    };
    let bound_pools = ["prior", "early", "large"].map(|name| listed(agent, name, None));
    let [bound_pool, ..] = &bound_pools;
    let case = "lower bound on a listed pool";
    let mut bound = Ledger::new();
    let granted = route(&bound, &prior, T1, std::slice::from_ref(bound_pool), &[]);
    let expected = budget_grant(bound_pool, &prior, "g-0001", T1);
    assert_eq!(granted, expected, "{case}");
    bound.apply(&granted).expect(case);
    let close = close_full("g-0001", Outcome::Held, None, Some(tokens), None);
    let evidence = calibrate::burn_evidence(agent, &Name::of(model), &close);
    assert_eq!(evidence, BurnEvidence::LowerBound(1_500_000), "{case}");
    let closed = closed_record(close, "g-0001", T2);
    bound.apply(&closed).expect(case);
    let replayed = Ledger::replay(&[granted, closed]).expect(case);
    assert_eq!(replayed, bound, "{case}");
    let used_up = vec![week(BP_SCALE, 5_000_000, None)];
    let bound_reading = fresh_standing(bound_pool, used_up, Some(T2), T2);

    let (agent, model) = ("claude-code", "claude-opus-5-5");
    let unknown_pools = ["budget", "early", "large"].map(|name| listed(agent, name, None));
    let [budget, ..] = &unknown_pools;
    let unknown_reading = budget_reading(budget, 999, SUB_DOLLAR_ALLOWANCE_MICROS);
    let unknown_ask = request_with("fit", "build", agent, model, None, None);

    // Here each close also draws on its own listed pool, which is used up. The choice
    // between the other two shows the need, and what the close draws must not enter it.
    for (case, ledger, request, pools, reading, (now, read_at), need) in [
        (
            case,
            &bound,
            &ask,
            &bound_pools,
            bound_reading,
            (T3, T2),
            1_500_000,
        ),
        (
            "unknown burn on a listed pool",
            &unknown,
            &unknown_ask,
            &unknown_pools,
            unknown_reading,
            (1_010, 999),
            2_000_000,
        ),
    ] {
        let [_, early, large] = pools;
        let weekly = |pool, capacity, reset| {
            let window = week(0, capacity, Some(reset));
            fresh_standing(pool, vec![window], Some(read_at), read_at)
        };
        let mut standings = [
            reading,
            weekly(early, need, now + 60),
            weekly(large, 5_000_000, now + 120),
        ];
        for (capacity, winner) in [(need, early), (need - 1, large)] {
            let [_, early_reading, _] = &mut standings;
            *early_reading = weekly(early, capacity, now + 60);
            let record = route(ledger, request, now, pools, &standings);
            let Answer::Grant(grant) = route_answer(&record) else {
                panic!("{case}, early capacity {capacity}: expected a grant, got {record:?}");
            };
            assert_eq!(
                grant.binding.as_ref(),
                Some(&winner.binding),
                "{case}, early capacity {capacity}"
            );
        }
    }
}

#[test]
fn a_pool_reopens_only_after_every_blocker_and_wait_uses_the_earliest_pool() {
    let pools = [
        listed("codex", "held", None),
        listed("codex", "other", None),
    ];
    let mut ledger = Ledger::new();
    seed_bound(&mut ledger, &request("limit", "codex"), &pools[0], T1);
    let close = close_of("g-0001", limited(Some(T3 + 150)), None);
    ledger
        .apply(&closed_record(close, "g-0001", T1))
        .expect("record source 1 hold");
    let five = meter(
        BucketPeriod::FiveHour,
        BucketScope::All,
        BP_SCALE,
        1,
        Some(T3 + 60),
    );
    let week = meter(
        BucketPeriod::Week,
        BucketScope::All,
        BP_SCALE,
        1,
        Some(T3 + 120),
    );
    let mut standings = [
        fresh_standing(&pools[0], vec![five, week], Some(T2), T2),
        fresh_standing(&pools[1], vec![week], Some(T2), T2),
    ];
    let ask = request("new", "codex");
    let waited = route(&ledger, &ask, T3, &pools, &standings);
    assert_wait(&waited, "pools-busy", T3 + 120, Some(ts(T2)));
    standings[1].policy = PoolRoutePolicy::Payg {
        paid_authorized: false,
    };
    let waited = route(&ledger, &ask, T3, &pools, &standings);
    assert_wait(&waited, "pools-busy", T3 + 150, Some(ts(T2)));
    let no_reset = BucketStanding {
        resets_at: None,
        ..week
    };
    standings[0].reading = fresh_standing(&pools[0], vec![five, no_reset], Some(T2), T2).reading;
    assert_denied(
        &route(&ledger, &ask, T3, &pools, &standings),
        "pools-exhausted",
        Some(ts(T2)),
    );
}

#[test]
fn the_first_listed_pool_of_the_agent_is_granted() {
    let pools = [
        listed("codex", "pool-x", Some("/home/u/.codex-x")),
        listed("claude", "pool-a", Some("/home/u/.claude-a")),
        listed("claude", "pool-b", Some("/home/u/.claude-b")),
    ];
    let mut ledger = Ledger::new();
    let line = request_line("w-1", "claude");
    let granted = decide_and_apply(&mut ledger, &line, T1, &pools);
    let expected = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0001","agent":"claude","#,
        r#""pool":"pool-a","pool_sha256":null,"profile":"/home/u/.claude-a","#,
        r#""at":"2026-12-08T05:00:00Z","as_of":null}"#,
    );
    assert_eq!(granted, expected);
}

#[test]
fn a_pool_with_no_profile_is_granted_with_a_null_profile() {
    let pools = [
        listed("claude", "pool-a", None),
        listed("claude", "pool-b", Some("/home/u/.claude-b")),
    ];
    let mut ledger = Ledger::new();
    let line = request_line("w-1", "claude");
    let granted = decide_and_apply(&mut ledger, &line, T1, &pools);
    let expected = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0001","agent":"claude","#,
        r#""pool":"pool-a","pool_sha256":null,"profile":null,"#,
        r#""at":"2026-12-08T05:00:00Z","as_of":null}"#,
    );
    assert_eq!(granted, expected);
}

#[test]
fn an_agent_with_no_listed_pool_is_granted_no_pool() {
    let other = [listed("codex", "pool-x", Some("/home/u/.codex-x"))];
    let lists: [&[Listed]; 2] = [&other, &[]];
    let line = request_line("w-1", "claude");
    let expected = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0001","agent":"claude","#,
        r#""pool":null,"pool_sha256":null,"profile":null,"#,
        r#""at":"2026-12-08T05:00:00Z","as_of":null}"#,
    );
    for pools in lists {
        let mut ledger = Ledger::new();
        let granted = decide_and_apply(&mut ledger, &line, T1, pools);
        assert_eq!(granted, expected, "{pools:?}");
    }
}

#[test]
fn grant_ids_count_every_grant_given() {
    super::closes_and_bounds::run_grant_ids_count_every_grant_given();
}

#[test]
fn a_repeated_request_is_answered_with_the_same_grant() {
    super::closes_and_bounds::run_a_repeated_request_is_answered_with_the_same_grant();
}

#[test]
fn a_request_that_differs_for_an_open_work_is_work_open() {
    super::closes_and_bounds::run_a_request_that_differs_for_an_open_work_is_work_open();
}

#[test]
fn a_closed_work_may_ask_again() {
    super::closes_and_bounds::run_a_closed_work_may_ask_again();
}

#[test]
fn a_line_no_reader_takes_is_denied_with_the_readers_reason() {
    let ledger = Ledger::new();
    let at = ts(T1);
    let long = "x".repeat(MAX_LINE_BYTES + 1);
    let refused = ledger.decide(long.as_bytes(), at, &[]);
    let expected = concat!(
        r#"{"protocol":1,"type":"deny","work":null,"reason":"line-too-long","#,
        r#""at":"2026-12-08T05:00:00Z","as_of":null}"#,
    );
    assert_eq!(refused.line(), expected);
    let refused = ledger.decide(&[0xff], at, &[]);
    let expected = concat!(
        r#"{"protocol":1,"type":"deny","work":null,"reason":"unreadable","#,
        r#""at":"2026-12-08T05:00:00Z","as_of":null}"#,
    );
    assert_eq!(refused.line(), expected);
    let version = r#"{"protocol":2,"type":"request"}"#;
    let refused = ledger.decide(version.as_bytes(), at, &[]);
    let refusal = Refusal::UnsupportedVersion { found: 2 };
    assert_eq!(refused, Record::Refused { refusal, at });
    let expected = concat!(
        r#"{"protocol":1,"type":"deny","work":null,"reason":"unsupported-version","#,
        r#""at":"2026-12-08T05:00:00Z","as_of":null}"#,
    );
    assert_eq!(refused.line(), expected);
    let malformed = concat!(
        r#"{"protocol":1,"type":"deny","work":null,"reason":"malformed","#,
        r#""at":"2026-12-08T05:00:00Z","as_of":null}"#,
    );
    let untyped = r#"{"protocol":1}"#;
    let refused = ledger.decide(untyped.as_bytes(), at, &[]);
    assert_eq!(refused.line(), malformed);
    let grant = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0001","agent":"claude","#,
        r#""pool":null,"pool_sha256":null,"profile":null,"#,
        r#""at":"2026-12-08T05:00:00Z","as_of":null}"#,
    );
    let refused = ledger.decide(grant.as_bytes(), at, &[]);
    let expected = concat!(
        r#"{"protocol":1,"type":"deny","work":null,"reason":"unknown-type","#,
        r#""at":"2026-12-08T05:00:00Z","as_of":null}"#,
    );
    assert_eq!(refused.line(), expected);
    let line = request_line("w-1", "claude");
    let body = line.strip_suffix('}').expect("a closed request line");
    let unknown = format!(r#"{body},"color":"red"}}"#);
    let refused = ledger.decide(unknown.as_bytes(), at, &[]);
    assert_eq!(refused.line(), malformed);
    let close = r#"{"protocol":1,"type":"close","grant":"g-0001"}"#;
    let refused = ledger.decide(close.as_bytes(), at, &[]);
    let refusal = Refusal::Malformed;
    assert_eq!(refused, Record::Refused { refusal, at });
    assert_eq!(refused.line(), malformed);
}

#[test]
fn a_close_is_read_when_the_request_reader_calls_its_type_unknown() {
    let mut ledger = Ledger::new();
    let line = request_line("w-1", "claude");
    let granted = decide_and_apply(&mut ledger, &line, T1, &[]);
    let expected = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0001","agent":"claude","#,
        r#""pool":null,"pool_sha256":null,"profile":null,"#,
        r#""at":"2026-12-08T05:00:00Z","as_of":null}"#,
    );
    assert_eq!(granted, expected);
    let close = close_of("g-0001", Outcome::Held, UsdMicros::new(1_250_000));
    let line = close.render();
    let record = ledger.decide(line.as_bytes(), ts(T2), &[]);
    let closed = Closed {
        grant: tok("g-0001"),
        at: ts(T2),
    };
    let answer = CloseAnswer::Closed(closed);
    assert_eq!(record, Record::Closed { close, answer });
    let expected = concat!(
        r#"{"protocol":1,"type":"closed","grant":"g-0001","#,
        r#""at":"2026-12-08T05:10:00Z"}"#,
    );
    assert_eq!(record.line(), expected);
}

#[test]
fn no_decision_depends_on_a_grants_age() {
    super::closes_and_bounds::run_no_decision_depends_on_a_grants_age();
}

#[test]
fn the_handlers_lines_are_the_ones_section_27_gives() {
    let section = include_str!("../../../../design/27_design_capacity_protocol.md");
    let in_section = |what: &str, rendered: &str| {
        let found = section.lines().any(|line| line == rendered);
        assert!(found, "no line of section 27 is the {what}: {rendered}");
    };
    let at = 1_796_704_200;
    let until = 1_796_720_400;
    let pools = [listed("claude", "pool-a", Some("/home/u/.claude-a"))];
    let moved = [listed("claude", "pool-b", Some("/home/u/.claude-b"))];
    let build = request_for_session("run-01m9:build", "claude", Name::of("s-1"));
    let mut ledger = Ledger::new();
    let granted = decide_and_apply(&mut ledger, &build.render(), at, &pools);
    let expected = concat!(
        r#"{"protocol":1,"type":"grant","work":"run-01m9:build","grant":"g-0001","#,
        r#""agent":"claude","pool":"pool-a","pool_sha256":null,"profile":"/home/u/.claude-a","#,
        r#""at":"2026-12-08T04:30:00Z","as_of":null}"#,
    );
    assert_eq!(granted, expected);
    let close = close_line("g-0001", limited(Some(until)));
    let closed = decide_and_apply(&mut ledger, &close, at, &pools);
    let expected = concat!(
        r#"{"protocol":1,"type":"closed","grant":"g-0001","#,
        r#""at":"2026-12-08T04:30:00Z"}"#,
    );
    assert_eq!(closed, expected);
    let line = request_line("run-01m9:test", "claude");
    let waited = decide_and_apply(&mut ledger, &line, at, &pools);
    in_section("pools-busy wait", &waited);
    let read = parse_answer(waited.as_bytes());
    assert!(read.is_ok(), "pools-busy wait: {read:?}");
    let resume = request_for_session("run-01m9:resume", "claude", Name::of("s-1"));
    let line = resume.render();
    let busy = decide_and_apply(&mut ledger, &line, at, &pools);
    in_section("session-pool-busy wait", &busy);
    let read = parse_answer(busy.as_bytes());
    assert!(read.is_ok(), "session-pool-busy wait: {read:?}");
    let gone = decide_and_apply(&mut ledger, &line, at, &moved);
    in_section("session-pool-gone deny", &gone);
    let read = parse_answer(gone.as_bytes());
    assert!(read.is_ok(), "session-pool-gone deny: {read:?}");
    let mismatch_req = request_for_session("run-01m9:resume", "codex", Name::of("s-1"));
    let mismatch = decide_and_apply(&mut ledger, &mismatch_req.render(), at, &pools);
    in_section("session-agent-mismatch deny", &mismatch);
    let read = parse_answer(mismatch.as_bytes());
    assert!(read.is_ok(), "session-agent-mismatch deny: {read:?}");
    let close = close_line("g-0002", Outcome::Held);
    let unknown = decide_and_apply(&mut ledger, &close, at, &pools);
    in_section("unknown-grant close deny", &unknown);
    let read = parse_close_answer(unknown.as_bytes());
    assert!(read.is_ok(), "unknown-grant close deny: {read:?}");

    let dated_pools = [listed("claude-code", "pool-a", Some("/home/u/.claude-a"))];
    let mut dated = Ledger::new();
    let build = request_for_session("run-01m9:build", "claude-code", Name::of("s-1"));
    let initial = route(&dated, &build, at, &dated_pools, &[]);
    dated
        .apply(&initial)
        .expect("seed session for the dated deny");
    let [pool] = &dated_pools;
    let observed = at - 288;
    let standings = [fresh_standing(
        pool,
        vec![meter(
            BucketPeriod::Week,
            BucketScope::All,
            BP_SCALE,
            1,
            None,
        )],
        Some(observed),
        at,
    )];
    let ordinary = request("run-01m9:test", "claude-code");
    let sticky = request_for_session("run-01m9:resume", "claude-code", Name::of("s-1"));
    for (request, reason) in [
        (&ordinary, "pools-exhausted"),
        (&sticky, "session-pool-exhausted"),
    ] {
        let record = route(&dated, request, at, &dated_pools, &standings);
        assert_denied(&record, reason, Some(ts(observed)));
        let denied = record.line();
        in_section(reason, &denied);
        assert!(parse_answer(denied.as_bytes()).is_ok(), "{denied}");
    }

    for seq in 2..=4_097 {
        open_unbound(&mut ledger, seq, at);
    }
    let line = request_line("run-01m9:next", "claude");
    let full = decide_and_apply(&mut ledger, &line, at, &pools);
    in_section("grants-full deny", &full);
    let read = parse_answer(full.as_bytes());
    assert!(read.is_ok(), "grants-full deny: {read:?}");
}

const SUB_DOLLAR_ALLOWANCE_MICROS: u64 = 400_000;

fn monthly_test_pool(agent: &str, name: &str, kind: PoolKind, profile: Option<&str>) -> PoolSpec {
    PoolSpec {
        agent: agent.to_owned(),
        name: name.to_owned(),
        kind,
        profile: profile.map(str::to_owned),
        reserve_bp: 0,
        monthly_allowance_micros: Some(SUB_DOLLAR_ALLOWANCE_MICROS),
        monthly_spent_micros: Some(0),
        usable: true,
        held: false,
    }
}

fn monthly_test_standings(ledger: &Ledger, specs: &[PoolSpec], now: u64) -> Vec<PoolStanding> {
    Calibrator::new()
        .ingest_poll(
            &PollCapture::default(),
            &ledger.calibration_view(),
            specs,
            now,
        )
        .standings
        .iter()
        .map(|spec| PoolStanding::from_calibrated(spec).expect("a calibrated standing"))
        .collect()
}

fn monthly_answer(
    ledger: &Ledger,
    request: &Request,
    now: u64,
    pools: &[Listed],
    standings: &[PoolStanding],
) -> Answer {
    let record =
        ledger.decide_with_standings(request.render().as_bytes(), ts(now), pools, standings);
    let Record::Asked { answer, .. } = record else {
        panic!("expected an answer to a budget request, got {record:?}");
    };
    answer
}

#[test]
fn sub_dollar_spend_and_unsettled_draw_can_exhaust_both_admission_paths() {
    for (agent, model, kind) in [
        ("codex", "gpt-6-astra", PoolKind::Credits),
        ("codex", "gpt-6-astra", PoolKind::ApiKey),
        ("claude-code", "claude-opus-5-5", PoolKind::Credits),
        ("claude-code", "claude-opus-5-5", PoolKind::ApiKey),
        ("copilot", "gpt-5-mini", PoolKind::Credits),
        ("copilot", "gpt-5-mini", PoolKind::ApiKey),
    ] {
        let pools = [listed(agent, "budget", None)];
        let [pool] = &pools;
        let mut spec = monthly_test_pool(agent, "budget", kind, None);
        let session = Name::of("budget-session");
        let allowance = SUB_DOLLAR_ALLOWANCE_MICROS;
        let draw = allowance / 2;
        let first = request_with(
            "first",
            "build",
            agent,
            model,
            UsdMicros::new(draw),
            Some(session.clone()),
        );
        let next_cost = UsdMicros::new(1);
        let ordinary = request_with("ordinary", "build", agent, model, next_cost, None);
        let resume = request_with("resume", "build", agent, model, next_cost, Some(session));
        let mut open = Ledger::new();
        spec.monthly_spent_micros = Some(draw);
        let standings = monthly_test_standings(&open, std::slice::from_ref(&spec), T1);
        let initial = route(&open, &first, T1, &pools, &standings);
        let grant = assert_bound(&initial, "budget");
        assert_eq!(
            grant.binding.as_ref(),
            Some(&pool.binding),
            "{agent} {kind}"
        );
        open.apply(&initial)
            .expect("record the affordable prior grant");

        // Both closes use the same poll receipt as their settlement reference.
        let cutoff = T2 - SETTLE_LAG_SECS;
        let [settled, retained] = [cutoff, cutoff + 1].map(|closed_at| {
            // Each snapshot closes the same initial grant at a different time.
            let mut closed = open.clone();
            let id = grant.grant.as_str();
            let close = close_of(id, Outcome::Held, UsdMicros::new(draw));
            closed
                .apply(&closed_record(close, id, closed_at))
                .expect("close the budget grant");
            closed
        });

        // The affordable draws leave one micro of headroom after a single charge.
        for (case, ledger, spent, exhausted) in [
            ("spend alone", &settled, allowance, true),
            ("open draw", &open, draw, true),
            ("affordable open draw", &open, draw - 1, false),
            ("close after cutoff", &retained, draw, true),
            ("close at cutoff", &settled, draw, false),
            ("affordable retained close", &retained, draw - 1, false),
        ] {
            spec.monthly_spent_micros = Some(spent);
            let standings = monthly_test_standings(ledger, std::slice::from_ref(&spec), T2);
            for (request, reason) in [
                (&ordinary, "pools-exhausted"),
                (&resume, "session-pool-exhausted"),
            ] {
                match monthly_answer(ledger, request, T3, &pools, &standings) {
                    Answer::Deny(deny) if exhausted => {
                        assert_eq!(deny.reason.as_str(), reason, "{agent} {kind} {case}");
                        assert_eq!(deny.as_of, None, "{agent} {kind} {case}");
                    }
                    Answer::Grant(grant) if !exhausted => {
                        assert_eq!(
                            grant.binding.as_ref(),
                            Some(&pool.binding),
                            "{agent} {kind} {case}"
                        );
                        assert_eq!(grant.as_of, None, "{agent} {kind} {case}");
                    }
                    answer => {
                        panic!(
                            "{agent} {kind} {case} for {}, expected exhaustion {exhausted}, got {answer:?}",
                            request.work().as_str()
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn monthly_draw_follows_the_grants_bound_pool_once_across_aliases() {
    let agent = "copilot";
    let profile = "retired-budget";
    let pools =
        ["budget", "alias", "subscription", "payg"].map(|name| listed(agent, name, Some(profile)));
    let [budget, alias, subscription, payg] = &pools;
    let retired = listed(agent, profile, None);
    let mut specs = [
        monthly_test_pool(agent, "budget", PoolKind::Credits, Some(profile)),
        monthly_test_pool(agent, "alias", PoolKind::ApiKey, Some(profile)),
        monthly_test_pool(
            agent,
            "subscription",
            PoolKind::SubscriptionWindow,
            Some(profile),
        ),
        monthly_test_pool(agent, "payg", PoolKind::ApiKey, Some(profile)),
    ];
    let [budget_spec, alias_spec, subscription_spec, payg_spec] = &specs;
    let slot = subscription_spec.account_slot();
    assert_eq!(slot, budget_spec.account_slot());
    assert_eq!(slot, alias_spec.account_slot());
    assert_eq!(slot, payg_spec.account_slot());
    assert_eq!(slot.account_key_sha256, Some(retired.binding.pool.sha256()));

    let retired_spec = monthly_test_pool(agent, profile, PoolKind::Credits, None);
    let session = Name::of("alias-session");
    let model = "claude-opus-5";
    let request = |work, burn, session| {
        request_with(work, "build", agent, model, UsdMicros::new(burn), session)
    };
    let draw = 120_000;
    let excluded_draw = 200_000;
    let mut open = Ledger::new();
    for (pool, spec, work, burn, named) in [
        (alias, alias_spec, "place", 0, Some(session.clone())),
        (budget, budget_spec, "metered", draw, None),
        (subscription, subscription_spec, "sub", excluded_draw, None),
        (&retired, &retired_spec, "retired", excluded_draw, None),
        (payg, payg_spec, "before-payg", excluded_draw, None),
    ] {
        let standings = monthly_test_standings(&open, std::slice::from_ref(spec), T1);
        let placement = open.decide_with_standings(
            request(work, burn, named).render().as_bytes(),
            ts(T1),
            std::slice::from_ref(pool),
            &standings,
        );
        assert!(
            matches!(&placement, Record::Asked { answer: Answer::Grant(grant), .. }
            if grant.binding.as_ref() == Some(&pool.binding)),
            "{placement:?}"
        );
        open.apply(&placement).expect("seed a bound grant");
    }
    let mut closed = open.clone();
    for (id, burn) in [
        ("g-0002", draw),
        ("g-0003", excluded_draw),
        ("g-0004", excluded_draw),
        ("g-0005", excluded_draw),
    ] {
        let close = close_of(id, Outcome::Held, UsdMicros::new(burn));
        closed
            .apply(&closed_record(close, id, T2))
            .expect("close the grant");
    }

    // This listed alias loses its allowance while its grant is still in the ledger.
    let [_, _, _, payg_spec] = &mut specs;
    payg_spec.monthly_allowance_micros = None;
    payg_spec.monthly_spent_micros = None;
    let ordinary = request("ordinary", 1, None);
    let resume = request("resume", 1, Some(session));
    for ledger in [&open, &closed] {
        // At the first spend, one 120,000 draw leaves room. Charging it twice
        // or adding any excluded draw would exhaust both budget aliases.
        for (spent, ordinary_pool, resumes) in
            [(200_000, budget, true), (280_000, subscription, false)]
        {
            let [budget_spec, alias_spec, _, _] = &mut specs;
            budget_spec.monthly_spent_micros = Some(spent);
            alias_spec.monthly_spent_micros = Some(spent);
            let standings = monthly_test_standings(ledger, &specs, T2);
            let answer = monthly_answer(ledger, &ordinary, T2, &pools, &standings);
            let Answer::Grant(grant) = answer else {
                panic!("expected an ordinary grant at spend {spent}, got {answer:?}");
            };
            assert_eq!(
                grant.binding.as_ref(),
                Some(&ordinary_pool.binding),
                "spend {spent}"
            );
            match monthly_answer(ledger, &resume, T2, &pools, &standings) {
                Answer::Grant(grant) if resumes => {
                    assert_eq!(grant.binding.as_ref(), Some(&alias.binding));
                }
                Answer::Deny(deny) if !resumes => {
                    assert_eq!(deny.reason.as_str(), "session-pool-exhausted");
                    assert_eq!(deny.as_of, None);
                }
                answer => panic!("unexpected session answer at spend {spent}: {answer:?}"),
            }
        }
    }
}

#[test]
fn monthly_admission_preserves_the_last_micro_of_exact_headroom() {
    let agent = "codex";
    let model = "gpt-6-astra";
    let pools = [listed(agent, "budget", None)];
    let [pool] = &pools;
    let mut spec = monthly_test_pool(agent, "budget", PoolKind::Credits, None);
    let session = Name::of("budget-session");
    let ask = |work, cost, session| {
        request_with(work, "build", agent, model, UsdMicros::new(cost), session)
    };
    let ordinary = ask("ordinary", 1, None);
    let resume = ask("resume", 1, Some(session.clone()));

    for (spent_with_headroom, draw) in [(200_001, 199_998), (399_999, 0)] {
        let prior = ask("prior", draw, Some(session.clone()));
        let mut ledger = Ledger::new();
        let _ = decide_and_apply(&mut ledger, &prior.render(), T1, &pools);

        for (spent, reserve, ordinary_fits, resume_fits) in [
            (spent_with_headroom, 0, true, true),
            (spent_with_headroom + 1, 0, false, false),
            (spent_with_headroom, 1, false, true),
            (spent_with_headroom + 1, 1, false, false),
        ] {
            spec.monthly_spent_micros = Some(spent);
            spec.reserve_bp = reserve;
            let standings = monthly_test_standings(&ledger, std::slice::from_ref(&spec), T2);
            for (request, fits, reason) in [
                (&ordinary, ordinary_fits, "pools-exhausted"),
                (&resume, resume_fits, "session-pool-exhausted"),
            ] {
                match monthly_answer(&ledger, request, T2, &pools, &standings) {
                    Answer::Grant(grant) if fits => {
                        assert_eq!(grant.binding.as_ref(), Some(&pool.binding));
                    }
                    Answer::Deny(deny) if !fits => {
                        assert_eq!(deny.reason.as_str(), reason);
                        assert_eq!(deny.as_of, None);
                    }
                    answer => panic!(
                        "{} at spend {spent}, draw {draw}, and reserve {reserve}, expected grant {fits}, got {answer:?}",
                        request.work().as_str()
                    ),
                }
            }
        }
    }
}

#[test]
fn equally_affordable_monthly_pools_still_rank_by_model_breadth() {
    let pools = [
        listed("claude-code", "broader", None),
        listed("codex", "narrower", None),
    ];
    let specs = [
        monthly_test_pool("claude-code", "broader", PoolKind::Credits, None),
        monthly_test_pool("codex", "narrower", PoolKind::ApiKey, None),
    ]
    .map(|spec| PoolSpec {
        monthly_allowance_micros: Some(DEFAULT_NEED_MICROS),
        ..spec
    });
    let ask = request_candidates(
        "breadth",
        &[("claude-code", "claude-opus-5-5"), ("codex", "gpt-6-astra")],
        None,
    );
    let ledger = Ledger::new();
    let standings = monthly_test_standings(&ledger, &specs, T1);
    assert_bound(&route(&ledger, &ask, T2, &pools, &standings), "narrower");
}

#[test]
fn monthly_projection_keeps_the_budget_policy_and_distinguishes_unknown_from_zero() {
    let ledger = Ledger::new();
    let cap = SUB_DOLLAR_ALLOWANCE_MICROS;
    for kind in [PoolKind::Credits, PoolKind::ApiKey] {
        let mut spec = monthly_test_pool("codex", "budget", kind, Some("profile"));
        for (allowance, spent, projected) in [
            (cap, None, None),
            (cap, Some(0), Some(0)),
            (cap, Some(1), Some(1)),
            (0, Some(0), Some(0)),
            // A clamped bucket cannot carry the exact spend for a larger allowance.
            (u64::MAX, Some(0), None),
        ] {
            spec.monthly_allowance_micros = Some(allowance);
            spec.monthly_spent_micros = spent;
            let standings = monthly_test_standings(&ledger, std::slice::from_ref(&spec), T1);
            let [standing] = standings.as_slice() else {
                panic!("expected one budget standing");
            };
            assert_eq!(standing.policy, PoolRoutePolicy::Budgeted);
            assert_eq!(standing.slot.agent, tok("codex"));
            assert_eq!(
                standing.slot.account_key_sha256,
                spec.account_slot().account_key_sha256
            );
            match &standing.reading {
                StandingReading::Unavailable => assert_eq!(spent, None),
                StandingReading::Fresh {
                    as_of,
                    received_at,
                    buckets,
                } => {
                    assert!(spent.is_some());
                    assert_eq!((*as_of, *received_at), (None, ts(T1)));
                    let [bucket] = buckets.as_slice() else {
                        panic!("expected one monthly bucket");
                    };
                    assert_eq!(bucket.key(), (BucketPeriod::Month, BucketScope::Budget));
                    assert_eq!(bucket.monthly_spent_micros, projected);
                    assert_eq!(bucket.resets_at, None);
                }
            }
        }
    }
}

fn apply_and_replay_budget(
    ledger: &mut Ledger,
    history: &mut Vec<Record>,
    record: Record,
    expected: Record,
) {
    assert_eq!(record, expected);
    ledger.apply(&record).expect("the budget decision applies");
    history.push(record);
    assert_eq!(
        Ledger::replay(history).expect("budget decisions replay"),
        *ledger
    );
}

fn budget_grant(pool: &Listed, request: &Request, id: &str, now: u64) -> Record {
    // The expected record owns its binding independently of the live listing.
    let grant = grant_of(
        request.work().as_str(),
        id,
        pool.agent.as_str(),
        Some(pool.binding.clone()),
        now,
    );
    grant_record(request, grant)
}

fn budget_denial(request: Request, reason: &str, at: u64) -> Record {
    let answer = Answer::Deny(Deny {
        work: Some(tok(request.work().as_str())),
        reason: tok(reason),
        at: ts(at),
        as_of: None,
    });
    Record::Asked { request, answer }
}

fn seed_budget_session(pool: &Listed, spec: &PoolSpec, seed: &Request) -> (Ledger, Vec<Record>) {
    let mut ledger = Ledger::new();
    let mut history = Vec::new();
    let readings = monthly_test_standings(&ledger, std::slice::from_ref(spec), T1);
    let initial = route(&ledger, seed, T1, std::slice::from_ref(pool), &readings);
    let expected = budget_grant(pool, seed, "g-0001", T1);
    apply_and_replay_budget(&mut ledger, &mut history, initial, expected);
    (ledger, history)
}

// Skips the calibrator so that only the receipt, spend and draw decide a placement.
fn budget_reading(pool: &Listed, receipt: u64, spend: u64) -> PoolStanding {
    let allowance = SUB_DOLLAR_ALLOWANCE_MICROS;
    let bucket = BucketStanding {
        monthly_spent_micros: Some(spend),
        ..meter(BucketPeriod::Month, BucketScope::Budget, 0, allowance, None)
    };
    PoolStanding {
        policy: PoolRoutePolicy::Budgeted,
        ..fresh_standing(pool, vec![bucket], None, receipt)
    }
}

// Each close is a forecast, a reported cost and an input token count. The last
// one reports the session `retained`.
fn replay_budget_closes(
    agent: &str,
    model: &str,
    closes: &[(u64, Option<u64>, u64)],
) -> (Ledger, Vec<BurnEvidence>) {
    let pools = [listed(agent, "budget", None)];
    let [pool] = &pools;
    let readings = [budget_reading(pool, 999, 0)];
    let micros = |amount| UsdMicros::new(amount).expect("a listed amount");
    let mut ledger = Ledger::new();
    let mut history = Vec::new();
    let mut evidence = Vec::new();
    for ((seq, at), &(forecast, cost, input)) in (1..).zip((1_000..).step_by(2)).zip(closes) {
        let id = format!("g-{seq:04}");
        let work = format!("prior-{seq}");
        let request = request_with(&work, "build", agent, model, Some(micros(forecast)), None);
        let granted = route(&ledger, &request, at, &pools, &readings);
        let expected = budget_grant(pool, &request, &id, at);
        apply_and_replay_budget(&mut ledger, &mut history, granted, expected);

        let tokens = TokenUsage::new(TokenCount::new(input), None, None, None, None)
            .expect("a listed input count");
        let session = (seq == closes.len()).then(|| Name::of("retained"));
        let close = close_full(&id, Outcome::Held, cost.map(micros), Some(tokens), session);
        evidence.push(calibrate::burn_evidence(agent, &Name::of(model), &close));
        let closed = ledger.decide(close.render().as_bytes(), ts(at + 1), &pools);
        let expected = closed_record(close, &id, at + 1);
        apply_and_replay_budget(&mut ledger, &mut history, closed, expected);
    }
    let replayed = Ledger::replay(&history).expect("the budget history replays");
    assert_eq!(replayed, ledger);
    (replayed, evidence)
}

// Returns the complete records of an ordinary and a retained-session placement,
// then the records expected.
fn budget_placements(
    ledger: &Ledger,
    agent: &str,
    model: &str,
    (now, receipt, spend): (u64, u64, u64),
    admitted: bool,
) -> ([Record; 2], [Record; 2]) {
    let pools = [listed(agent, "budget", None)];
    let [pool] = &pools;
    let readings = [budget_reading(pool, receipt, spend)];
    let ask = |work, session| request_with(work, "build", agent, model, UsdMicros::new(1), session);
    let ordinary = ask("ordinary", None);
    let resume = ask("resume", Some(Name::of("retained")));
    let actual = [&ordinary, &resume].map(|request| route(ledger, request, now, &pools, &readings));
    let expected = if admitted {
        let next = format!("g-{:04}", ledger.grants_given + 1);
        [&ordinary, &resume].map(|request| budget_grant(pool, request, &next, now))
    } else {
        [
            budget_denial(ordinary, "pools-exhausted", now),
            budget_denial(resume, "session-pool-exhausted", now),
        ]
    };
    (actual, expected)
}

fn assert_budget_placements(
    ledger: &Ledger,
    agent: &str,
    model: &str,
    (now, receipt, spend): (u64, u64, u64),
    admitted: bool,
) {
    let (actual, expected) =
        budget_placements(ledger, agent, model, (now, receipt, spend), admitted);
    assert_eq!(
        actual, expected,
        "now {now}, receipt {receipt}, spend {spend}"
    );
}

// As `assert_budget_placements`, with the case in the failure message.
fn assert_budget_placements_case(
    case: &str,
    ledger: &Ledger,
    agent: &str,
    model: &str,
    (now, receipt, spend): (u64, u64, u64),
    admitted: bool,
) {
    let (actual, expected) =
        budget_placements(ledger, agent, model, (now, receipt, spend), admitted);
    assert_eq!(
        actual, expected,
        "{case}: now {now}, receipt {receipt}, spend {spend}"
    );
}

#[test]
fn an_unsettled_close_of_unknown_burn_draws_its_largest_known_amount() {
    let (agent, model) = ("claude-code", "claude-opus-5-5");
    // The input alone is worth 400,004 micros, more than either reported cost.
    let (ledger, evidence) = replay_budget_closes(agent, model, &[(1, Some(400_000), 100_001)]);
    assert_eq!(evidence, [BurnEvidence::Unknown]);
    for (reading, admitted) in [
        ((1_010, 999, 0), false),
        ((1_303, 999, 0), false),
        ((1_300, 1_300, 0), false),
        ((1_301, 1_301, 400_000), false),
        ((1_301, 1_301, 399_999), true),
    ] {
        assert_budget_placements(&ledger, agent, model, reading, admitted);
    }

    // This cost leaves one micro of the allowance, so only the token price can deny.
    let (ledger, evidence) = replay_budget_closes(agent, model, &[(1, Some(399_999), 100_001)]);
    assert_eq!(evidence, [BurnEvidence::Unknown]);
    assert_budget_placements(&ledger, agent, model, (1_010, 999, 0), false);

    // The forecast is the whole allowance, over the cost and the input's 100,000 micros.
    let case = "forecast over token price and cost";
    let (ledger, evidence) = replay_budget_closes(agent, model, &[(400_000, Some(1), 25_000)]);
    assert_eq!(evidence, [BurnEvidence::Unknown], "{case}");
    assert_budget_placements_case(case, &ledger, agent, model, (1_010, 999, 0), false);
}

#[test]
fn a_retained_close_draws_its_largest_amount_and_never_the_sum() {
    // Each close must draw exactly half of the allowance. The third one's tokens
    // are worth that much, which its evidence does not show.
    for (case, agent, model, close, expected) in [
        (
            "forecast over lower bound",
            "codex",
            "gpt-6.2-astra",
            (200_000, None, 12_500),
            BurnEvidence::LowerBound(100_000),
        ),
        (
            "lower bound over forecast",
            "codex",
            "gpt-6.2-astra",
            (100_000, None, 25_000),
            BurnEvidence::LowerBound(200_000),
        ),
        (
            "token price over cost and forecast",
            "claude-code",
            "claude-opus-5-5",
            (100_000, Some(150_000), 50_000),
            BurnEvidence::Unknown,
        ),
        (
            "forecast over token price and cost",
            "claude-code",
            "claude-opus-5-5",
            (200_000, Some(1), 25_000),
            BurnEvidence::Unknown,
        ),
    ] {
        let (ledger, evidence) = replay_budget_closes(agent, model, &[close]);
        assert_eq!(evidence, [expected], "{case}");
        assert_budget_placements_case(case, &ledger, agent, model, (1_010, 999, 199_999), true);
        assert_budget_placements_case(case, &ledger, agent, model, (1_010, 999, 200_000), false);
    }

    // An ordinary placement draws the forecast; the retained session resumes on `used_bp`.
    let (case, agent, model) = ("subscription forecast", "codex", "gpt-6.2-astra");
    let pools = [listed(agent, "sub", None)];
    let [pool] = &pools;
    let week = meter(BucketPeriod::Week, BucketScope::All, 0, 1_000_000, None);
    let readings = [fresh_standing(pool, vec![week], Some(999), 999)];
    let ask = |work, micros, session| request_with(work, "build", agent, model, micros, session);
    let granted_on = |request: &Request, id: &str, at| {
        let binding = Some(pool.binding.clone());
        let mut grant = grant_of(request.work().as_str(), id, agent, binding, at);
        grant.as_of = Some(ts(999));
        grant_record(request, grant)
    };
    let session = Some(Name::of("sub-retained"));
    let mut ledger = Ledger::new();
    let prior = ask("prior", UsdMicros::new(1_000_000), None);
    let granted = route(&ledger, &prior, 1_000, &pools, &readings);
    assert_eq!(granted, granted_on(&prior, "g-0001", 1_000), "{case}");
    ledger.apply(&granted).expect(case);
    let input = TokenUsage::new(TokenCount::new(12_500), None, None, None, None).expect(case);
    let close = close_full("g-0001", Outcome::Held, None, Some(input), session.clone());
    let evidence = calibrate::burn_evidence(agent, &Name::of(model), &close);
    assert_eq!(evidence, BurnEvidence::LowerBound(100_000), "{case}");
    let closed = ledger.decide(close.render().as_bytes(), ts(1_001), &pools);
    assert_eq!(closed, closed_record(close, "g-0001", 1_001), "{case}");
    ledger.apply(&closed).expect(case);
    let replayed = Ledger::replay(&[granted, closed]).expect(case);
    assert_eq!(replayed, ledger, "{case}");
    let ordinary = ask("ordinary", UsdMicros::new(1), None);
    let denied = route(&ledger, &ordinary, 1_010, &pools, &readings);
    let deny = Deny {
        work: Some(tok("ordinary")),
        reason: tok("pools-exhausted"),
        at: ts(1_010),
        as_of: Some(ts(999)),
    };
    assert_eq!(route_answer(&denied), &Answer::Deny(deny), "{case}");
    let resume = ask("resume", UsdMicros::new(1), session);
    let resumed = route(&ledger, &resume, 1_010, &pools, &readings);
    assert_eq!(resumed, granted_on(&resume, "g-0002", 1_010), "{case}");
}

#[test]
fn two_partial_closes_on_one_budget_each_draw_their_own_largest_amount() {
    let (agent, model) = ("codex", "gpt-6.2-astra");
    let case = "two partial closes";
    // The first close draws its forecast and the second its lower bound, 200,000
    // each. Taking the larger of the summed forecasts and the summed lower bounds
    // instead would draw 300,000 and leave room.
    let closes = [(200_000, None, 1), (100_000, None, 25_000)];
    let (ledger, evidence) = replay_budget_closes(agent, model, &closes);
    let expected = [
        BurnEvidence::LowerBound(8),
        BurnEvidence::LowerBound(200_000),
    ];
    assert_eq!(evidence, expected, "{case}");
    assert_budget_placements_case(case, &ledger, agent, model, (1_010, 999, 0), false);
}

#[test]
fn a_partial_close_draws_nothing_once_its_spend_settles() {
    let (agent, model) = ("codex", "gpt-6.2-astra");
    // The forecast is the whole allowance, and the close at 1,001 settles at 1,301.
    let (ledger, evidence) = replay_budget_closes(agent, model, &[(400_000, None, 1)]);
    assert_eq!(evidence, [BurnEvidence::LowerBound(8)], "partial close");
    for (case, instant, admitted) in [
        ("unsettled partial close", (1_300, 1_300, 0), false),
        ("settled partial close", (1_301, 1_301, 399_999), true),
        ("spend alone", (1_301, 1_301, 400_000), false),
    ] {
        assert_budget_placements_case(case, &ledger, agent, model, instant, admitted);
    }
}

#[test]
fn a_complete_close_with_cache_writes_draws_its_one_hour_price() {
    let agent = "claude-code";
    let pools = [listed(agent, "budget", None)];
    let [pool] = &pools;
    let count = TokenCount::new;
    // Every close was forecast at the whole allowance and reports no cost.
    let retain = |model: &str, tokens: Option<TokenUsage>| {
        let session = Some(Name::of("retained"));
        let close = close_full("g-0001", Outcome::Held, None, tokens, session);
        let evidence = calibrate::burn_evidence(agent, &Name::of(model), &close);
        let forecast = UsdMicros::new(SUB_DOLLAR_ALLOWANCE_MICROS);
        let prior = request_with("prior", "build", agent, model, forecast, None);
        let readings = [budget_reading(pool, 999, 0)];
        let mut ledger = Ledger::new();
        let granted = route(&ledger, &prior, 1_000, &pools, &readings);
        ledger.apply(&granted).expect("the budget grant applies");
        let closed = ledger.decide(close.render().as_bytes(), ts(1_001), &pools);
        ledger.apply(&closed).expect("the budget close applies");
        (ledger, evidence)
    };

    // Worth 74,000 micros if the writes were kept for five minutes, 104,000 for an hour.
    let model = "claude-opus-5-6";
    let tokens = TokenUsage::new(count(1_000), count(1_000), count(10_000), count(0), None);
    let (ledger, evidence) = retain(model, tokens);
    assert_eq!(evidence, BurnEvidence::LowerBound(74_000));
    assert_budget_placements(&ledger, agent, model, (1_010, 999, 295_999), true);
    assert_budget_placements(&ledger, agent, model, (1_010, 999, 296_000), false);

    // Both prices are over the burn cap: $1.25M for five minutes, $2M for an hour.
    let model = "claude-opus-5-5";
    let writes = count(250_000_000_000);
    let tokens = TokenUsage::new(count(0), count(0), writes, count(0), None);
    let (ledger, evidence) = retain(model, tokens);
    assert_eq!(evidence, BurnEvidence::Unknown);
    for (allowance, admitted) in [(2_000_000_000_000, false), (2_000_000_000_001, true)] {
        let bucket = BucketStanding {
            monthly_spent_micros: Some(0),
            ..meter(BucketPeriod::Month, BucketScope::Budget, 0, allowance, None)
        };
        let readings = [PoolStanding {
            policy: PoolRoutePolicy::Budgeted,
            ..fresh_standing(pool, vec![bucket], None, 999)
        }];
        // The expected records do not depend on the allowance the helper reads.
        let (_, expected) = budget_placements(&ledger, agent, model, (1_010, 999, 0), admitted);
        let actual = expected.each_ref().map(|record| {
            let Record::Asked { request, .. } = record else {
                panic!("expected a placement, got {record:?}");
            };
            route(&ledger, request, 1_010, &pools, &readings)
        });
        assert_eq!(actual, expected, "allowance {allowance}");
    }
}

#[test]
fn a_close_over_the_request_limit_draws_its_long_request_price() {
    use BurnEvidence::{Complete, LowerBound};

    let (codex, gemini) = (("codex", "gpt-6.3-astra"), ("copilot", "gemini-3.1-pro"));
    let count = TokenCount::new;
    // Cache writes, cache reads, evidence and the highest spend that still grants. Each
    // pair of closes is at its model's limit, then one cache read over it. The prices over
    // the limits have a fraction of a micro-dollar.
    for ((agent, model), writes, reads, expected, spend) in [
        (codex, 0, 271_000, Complete(116_800), 283_199),
        (codex, 0, 271_001, LowerBound(116_800), 166_598),
        (codex, 1_000, 270_000, LowerBound(126_400), 263_599),
        (codex, 1_000, 270_001, LowerBound(126_400), 127_398),
        (gemini, 0, 199_000, Complete(41_920), 358_079),
        (gemini, 0, 199_001, LowerBound(41_920), 316_218),
    ] {
        let case = format!("{model}, {writes} cache writes, {reads} cache reads");
        let pools = [listed(agent, "budget", None)];
        let [pool] = &pools;
        let tokens = TokenUsage::new(count(1_000), count(10), count(writes), count(reads), None);
        let session = Some(Name::of("retained"));
        let close = close_full("g-0001", Outcome::Held, None, tokens, session);
        let evidence = calibrate::burn_evidence(agent, &Name::of(model), &close);
        assert_eq!(evidence, expected, "{case}");

        // Every close was forecast at the whole allowance and reports no cost.
        let forecast = UsdMicros::new(SUB_DOLLAR_ALLOWANCE_MICROS);
        let prior = request_with("prior", "build", agent, model, forecast, None);
        let readings = [budget_reading(pool, 999, 0)];
        let mut ledger = Ledger::new();
        let granted = route(&ledger, &prior, 1_000, &pools, &readings);
        ledger.apply(&granted).expect("the budget grant applies");
        let closed = ledger.decide(close.render().as_bytes(), ts(1_001), &pools);
        ledger.apply(&closed).expect("the budget close applies");
        for (spend, admitted) in [(spend, true), (spend + 1, false)] {
            let reading = (1_010, 999, spend);
            assert_budget_placements_case(&case, &ledger, agent, model, reading, admitted);
        }
    }
}

#[test]
fn a_draw_rounds_a_token_price_up_and_evidence_rounds_it_down() {
    use BurnEvidence::{Complete, LowerBound, Unknown};

    let (codex, gemini) = (("codex", "gpt-6.3-astra"), ("copilot", "gemini-3.1-pro"));
    let count = TokenCount::new;
    // `rest` is the input, output and cache-write count.
    let usage = |reads, rest| TokenUsage::new(rest, rest, rest, count(reads), None);

    // Complete counts within the request limit are worth 200.8 micros.
    let tokens = usage(1_004, count(0));
    assert_close_draws(gemini, None, tokens, Complete(200), 201);

    // Complete counts over the limit are worth 217,600.8 micros at the long-request rates.
    let tokens = usage(272_001, count(0));
    assert_close_draws(codex, None, tokens, LowerBound(108_800), 217_601);

    // Partial counts are worth at least 400.4 micros.
    let tokens = usage(1_001, None);
    assert_close_draws(codex, None, tokens, LowerBound(400), 401);

    // Partial counts are worth at least 1,000.2 micros, more than the reported cost.
    let opus = ("claude-code", "claude-opus-5-6");
    let tokens = usage(5_001, None);
    assert_close_draws(opus, Some(999), tokens, Unknown, 1_001);

    // One cache read is worth 0.2 micros, which caps the reported cost.
    let tokens = usage(1, count(0));
    assert_close_draws(opus, Some(2), tokens, Complete(0), 1);
}

#[test]
fn a_partial_close_draws_reasoning_tokens_as_output_when_the_total_is_missing() {
    let count = TokenCount::new;
    // The input is worth 320,000 micros and the reasoning tokens at least 80,000, which is
    // the whole allowance.
    let tokens = TokenUsage::new(count(160_000), None, count(0), count(0), count(8_000));
    let expected = BurnEvidence::LowerBound(400_000);
    assert_close_draws(("codex", "gpt-6.2-sol"), None, tokens, expected, 400_000);
}

// Checks the evidence of one held close, then that it draws exactly `draw` micros.
fn assert_close_draws(
    (agent, model): (&str, &str),
    cost: Option<u64>,
    tokens: Option<TokenUsage>,
    expected: BurnEvidence,
    draw: u64,
) {
    let case = format!("{agent}, {model}, cost {cost:?}, counts {tokens:?}");
    let cost = cost.map(|micros| UsdMicros::new(micros).expect("a listed cost"));
    let session = Some(Name::of("retained"));
    let close = close_full("g-0001", Outcome::Held, cost, tokens, session);
    let evidence = calibrate::burn_evidence(agent, &Name::of(model), &close);
    assert_eq!(evidence, expected, "{case}");

    // The forecast is one micro, so only the close can draw more.
    let pools = [listed(agent, "budget", None)];
    let [pool] = &pools;
    let readings = [budget_reading(pool, 999, 0)];
    let prior = request_with("prior", "build", agent, model, UsdMicros::new(1), None);
    let mut ledger = Ledger::new();
    let granted = route(&ledger, &prior, 1_000, &pools, &readings);
    ledger.apply(&granted).expect(&case);
    let closed = ledger.decide(close.render().as_bytes(), ts(1_001), &pools);
    ledger.apply(&closed).expect(&case);

    let left = SUB_DOLLAR_ALLOWANCE_MICROS - draw;
    assert_budget_placements_case(&case, &ledger, agent, model, (1_010, 999, left), false);
    if left != 0 {
        let reading = (1_010, 999, left - 1);
        assert_budget_placements_case(&case, &ledger, agent, model, reading, true);
    }
}

#[test]
fn a_retained_close_draws_its_cache_writes_at_the_lowest_listed_rate() {
    let (agent, model) = ("claude-code", "claude-opus-5-6");
    // The writes are worth at least 250,000 micros, one more than the reported cost.
    let cost = UsdMicros::new(249_999);
    let writes = TokenUsage::new(None, None, TokenCount::new(50_000), None, None);
    let session = Some(Name::of("retained"));
    let close = close_full("g-0001", Outcome::Held, cost, writes, session);
    let evidence = calibrate::burn_evidence(agent, &Name::of(model), &close);
    assert_eq!(evidence, BurnEvidence::Unknown);

    let pools = [listed(agent, "budget", None)];
    let [pool] = &pools;
    let readings = [budget_reading(pool, 999, 0)];
    let prior = request_with("prior", "build", agent, model, UsdMicros::new(1), None);
    let mut ledger = Ledger::new();
    let granted = route(&ledger, &prior, 1_000, &pools, &readings);
    ledger.apply(&granted).expect("the budget grant applies");
    let closed = ledger.decide(close.render().as_bytes(), ts(1_001), &pools);
    ledger.apply(&closed).expect("the budget close applies");
    assert_budget_placements(&ledger, agent, model, (1_010, 999, 149_999), true);
    assert_budget_placements(&ledger, agent, model, (1_010, 999, 150_000), false);
}

#[test]
fn a_token_price_past_the_burn_cap_still_draws() {
    let (agent, model) = ("claude-code", "claude-opus-5-5");
    let (ledger, evidence) = replay_budget_closes(agent, model, &[(1, None, 250_000_000_001)]);
    assert_eq!(evidence, [BurnEvidence::Unknown]);
    assert_budget_placements(&ledger, agent, model, (1_010, 999, 0), false);

    // The input is worth four micros over the cap. Clamping that price would leave
    // room at the first allowance; adding the forecast would leave none at the second.
    let case = "token price over the cap";
    let pools = [listed(agent, "budget", None)];
    let [pool] = &pools;
    for (over_cap, admitted) in [(4, false), (5, true)] {
        let allowance = calibrate::MAX_GRANT_BURN_MICROS + over_cap;
        let bucket = BucketStanding {
            monthly_spent_micros: Some(0),
            ..meter(BucketPeriod::Month, BucketScope::Budget, 0, allowance, None)
        };
        let readings = [PoolStanding {
            policy: PoolRoutePolicy::Budgeted,
            ..fresh_standing(pool, vec![bucket], None, 999)
        }];
        // The expected records do not depend on the allowance the helper reads.
        let (_, expected) = budget_placements(&ledger, agent, model, (1_010, 999, 0), admitted);
        let actual = expected.each_ref().map(|record| {
            let Record::Asked { request, .. } = record else {
                panic!("{case}: expected a placement, got {record:?}");
            };
            route(&ledger, request, 1_010, &pools, &readings)
        });
        assert_eq!(actual, expected, "{case}: allowance {allowance}");
    }
}

fn exercise_unknown_budget(session: Option<&str>, reason: &str) {
    for (agent, model) in [
        ("codex", "gpt-6-astra"),
        ("claude-code", "claude-opus-5-5"),
        ("copilot", "gpt-5-mini"),
    ] {
        for kind in [PoolKind::Credits, PoolKind::ApiKey] {
            let pools = [listed(agent, "budget", Some("profile"))];
            let [pool] = &pools;
            let mut spec = monthly_test_pool(agent, "budget", kind, Some("profile"));
            let ask = |work, forecast| {
                request_with(work, "build", agent, model, forecast, session.map(Name::of))
            };
            let seed = ask("seed", UsdMicros::new(0));
            let (mut ledger, mut history) = if session.is_some() {
                seed_budget_session(pool, &spec, &seed)
            } else {
                (Ledger::new(), Vec::new())
            };

            // Missing from the outset or withdrawn by the supplier when no longer trusted.
            spec.monthly_spent_micros = None;
            let unknown = monthly_test_standings(&ledger, std::slice::from_ref(&spec), T2);
            if session.is_some() {
                let repeat = route(&ledger, &seed, T2, &pools, &unknown);
                let expected = budget_grant(pool, &seed, "g-0001", T1);
                apply_and_replay_budget(&mut ledger, &mut history, repeat, expected);
            }
            for (work, forecast) in [
                ("zero", UsdMicros::new(0)),
                ("default", None),
                ("tiny", UsdMicros::new(1)),
                ("large", UsdMicros::new(2_000_000)),
            ] {
                let request = ask(work, forecast);
                let actual = route(&ledger, &request, T2, &pools, &unknown);
                let expected = budget_denial(request, reason, T2);
                apply_and_replay_budget(&mut ledger, &mut history, actual, expected);
            }

            // Measured zero restores positive headroom, even for an oversized forecast.
            spec.monthly_spent_micros = Some(0);
            let known = monthly_test_standings(&ledger, std::slice::from_ref(&spec), T3);
            let request = ask("restored", UsdMicros::new(2_000_000));
            let actual = route(&ledger, &request, T3, &pools, &known);
            let next = if session.is_some() {
                "g-0002"
            } else {
                "g-0001"
            };
            apply_and_replay_budget(
                &mut ledger,
                &mut history,
                actual,
                budget_grant(pool, &request, next, T3),
            );
            let request = ask("pending", UsdMicros::new(1));
            let actual = route(&ledger, &request, T3, &pools, &known);
            let expected = budget_denial(request, reason, T3);
            apply_and_replay_budget(&mut ledger, &mut history, actual, expected);
        }
    }
}

#[test]
fn ordinary_budget_requires_actual_spend_even_for_a_zero_forecast() {
    exercise_unknown_budget(None, "pools-exhausted");
}

#[test]
fn a_bound_session_requires_actual_spend_after_the_supplier_withdraws_it() {
    exercise_unknown_budget(Some("budget-session"), "session-pool-exhausted");
}

fn codex_budget_request(work: &str, session: Option<&str>) -> Request {
    request_with(
        work,
        "build",
        "codex",
        "gpt-6-astra",
        UsdMicros::new(0),
        session.map(Name::of),
    )
}

#[test]
fn a_partial_budget_cannot_supply_spend_a_reset_or_a_reading_time() {
    let pools = [
        listed("codex", "budget", Some("a")),
        listed("codex", "alternative", Some("b")),
    ];
    let [pool, other] = &pools;
    let spec = monthly_test_pool("codex", "budget", PoolKind::Credits, Some("a"));
    let seed = codex_budget_request("seed", Some("bound"));
    let (ledger, _) = seed_budget_session(pool, &spec, &seed);
    let ordinary = codex_budget_request("next", None);
    let resume = codex_budget_request("resume", Some("bound"));
    let partial = meter(
        BucketPeriod::Month,
        BucketScope::Budget,
        0,
        SUB_DOLLAR_ALLOWANCE_MICROS,
        Some(T3),
    );
    let exact = BucketStanding {
        monthly_spent_micros: Some(0),
        ..partial
    };
    let wrong_scope = BucketStanding {
        scope: BucketScope::All,
        ..exact
    };
    let wrong_period = BucketStanding {
        period: BucketPeriod::Week,
        ..exact
    };
    let healthy = meter(BucketPeriod::Week, BucketScope::All, 0, 3_000_000, Some(T3));
    for buckets in [
        vec![],
        vec![wrong_scope, wrong_period],
        vec![partial],
        vec![wrong_scope, partial],
        vec![exact, partial],
        vec![BucketStanding {
            used_bp: BP_SCALE,
            ..partial
        }],
    ] {
        let mut budget = monthly_test_standings(&ledger, std::slice::from_ref(&spec), T1)
            .pop()
            .expect("a budget projection");
        budget.reading = fresh_standing(pool, buckets, Some(T1), T1).reading;
        budget.reserve_bp = 100;
        let mut standings = [budget, fresh_standing(other, vec![healthy], Some(T1), T1)];
        let [first, _] = &standings;
        let lone = route(
            &ledger,
            &ordinary,
            T2,
            std::slice::from_ref(pool),
            std::slice::from_ref(first),
        );
        assert_denied(&lone, "pools-exhausted", None);
        let resumed = route(&ledger, &resume, T2, &pools, &standings);
        assert_denied(&resumed, "session-pool-exhausted", None);
        let selected = route(&ledger, &ordinary, T2, &pools, &standings);
        assert_eq!(assert_bound(&selected, "alternative").as_of, None);

        // Only the independent subscription can contribute a reset or enter rank 2.
        let [_, alternative] = &mut standings;
        alternative.reading = fresh_standing(
            other,
            vec![BucketStanding {
                used_bp: BP_SCALE,
                resets_at: Some(ts(T3 + 30)),
                ..healthy
            }],
            Some(T1),
            T1,
        )
        .reading;
        assert_wait(
            &route(&ledger, &ordinary, T2, &pools, &standings),
            "pools-busy",
            T3 + 30,
            None,
        );
        let [_, alternative] = &mut standings;
        alternative.reading = StandingReading::Unavailable;
        assert_bound(
            &route(&ledger, &ordinary, T2, &pools, &standings),
            "alternative",
        );
    }
}

#[test]
fn unknown_budget_obeys_slot_hold_until_expiry_and_cannot_borrow_alias_spend() {
    let pools = ["budget", "alias"].map(|name| listed("codex", name, Some("a")));
    let [pool, alias] = &pools;
    let mut budget = monthly_test_pool("codex", "budget", PoolKind::Credits, Some("a"));
    let mut sibling = monthly_test_pool("codex", "alias", PoolKind::ApiKey, Some("a"));
    let seed = codex_budget_request("seed", Some("bound"));
    let (mut ledger, mut history) = seed_budget_session(pool, &budget, &seed);
    let until = T3 + 21;
    let close = close_of("g-0001", limited(Some(until)), UsdMicros::new(0));
    let actual = ledger.decide(close.render().as_bytes(), ts(T2), &pools);
    apply_and_replay_budget(
        &mut ledger,
        &mut history,
        actual,
        closed_record(close, "g-0001", T2),
    );
    let ordinary = codex_budget_request("next", None);
    let resume = codex_budget_request("resume", Some("bound"));

    // An exhausted known budget has its own indefinite blocker in ordinary placement.
    budget.monthly_spent_micros = budget.monthly_allowance_micros;
    let exhausted = monthly_test_standings(&ledger, std::slice::from_ref(&budget), T3);
    let single = std::slice::from_ref(pool);
    assert_denied(
        &route(&ledger, &ordinary, T3, single, &exhausted),
        "pools-exhausted",
        None,
    );
    assert_wait(
        &route(&ledger, &resume, T3, single, &exhausted),
        "session-pool-busy",
        until,
        None,
    );

    budget.monthly_spent_micros = None;
    sibling.monthly_spent_micros = None;
    let mut specs = [budget, sibling];
    let unknown = monthly_test_standings(&ledger, &specs, until - 1);
    let [first, second] = unknown.as_slice() else {
        panic!("both budget standings are present");
    };
    assert_eq!(first.slot, second.slot);
    for (request, busy, exhausted) in [
        (ordinary, "pools-busy", "pools-exhausted"),
        (resume, "session-pool-busy", "session-pool-exhausted"),
    ] {
        let held = route(&ledger, &request, until - 1, &pools, &unknown);
        let expected = Answer::Wait(Wait {
            work: tok(request.work().as_str()),
            reason: tok(busy),
            until: ts(until),
            at: ts(until - 1),
            as_of: None,
        });
        assert_eq!(route_answer(&held), &expected);
        ledger.apply(&held).expect("held budget waits");
        history.push(held);
        let restarted = Ledger::replay(&history).expect("the hold replays");
        assert_eq!(restarted, ledger);
        let expired = route(&restarted, &request, until, &pools, &unknown);
        apply_and_replay_budget(
            &mut ledger,
            &mut history,
            expired,
            budget_denial(request, exhausted, until),
        );
    }

    // One measured alias cannot lift the hold or authorize a different binding.
    let [_, second] = &mut specs;
    second.monthly_spent_micros = Some(0);
    let measured = monthly_test_standings(&ledger, &specs, until - 1);
    let next = codex_budget_request("other", None);
    assert_wait(
        &route(&ledger, &next, until - 1, &pools, &measured),
        "pools-busy",
        until,
        None,
    );
    let resume = codex_budget_request("again", Some("bound"));
    let denied = route(&ledger, &resume, until, &pools, &measured);
    apply_and_replay_budget(
        &mut ledger,
        &mut history,
        denied,
        budget_denial(resume, "session-pool-exhausted", until),
    );
    let selected = route(&ledger, &next, until, &pools, &measured);
    apply_and_replay_budget(
        &mut ledger,
        &mut history,
        selected,
        budget_grant(alias, &next, "g-0002", until),
    );
}
