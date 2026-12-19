#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;
use crate::capacity::calibrate::{Calibrator, ModelScope, PollCapture, PoolSpec};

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
    let mut ledger = Ledger::new();
    let first = request_line("w-1", "claude");
    let granted = decide_and_apply(&mut ledger, &first, T1, &[]);
    let expected = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0001","agent":"claude","#,
        r#""pool":null,"pool_sha256":null,"profile":null,"#,
        r#""at":"2026-12-08T05:00:00Z","as_of":null}"#,
    );
    assert_eq!(granted, expected);
    let close = close_line("g-0001", Outcome::Held);
    let closed = decide_and_apply(&mut ledger, &close, T2, &[]);
    let expected = concat!(
        r#"{"protocol":1,"type":"closed","grant":"g-0001","#,
        r#""at":"2026-12-08T05:10:00Z"}"#,
    );
    assert_eq!(closed, expected);
    let second = request_line("w-2", "claude");
    let granted = ledger.decide(second.as_bytes(), ts(T3), &[]);
    let expected = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-2","grant":"g-0002","agent":"claude","#,
        r#""pool":null,"pool_sha256":null,"profile":null,"#,
        r#""at":"2026-12-08T05:20:00Z","as_of":null}"#,
    );
    assert_eq!(granted.line(), expected);
}

#[test]
fn a_repeated_request_is_answered_with_the_same_grant() {
    let pools = [listed("claude", "pool-a", Some("/home/u/.claude-a"))];
    let mut ledger = Ledger::new();
    let line = request_line("w-1", "claude");
    let granted = decide_and_apply(&mut ledger, &line, T1, &pools);
    let expected = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0001","agent":"claude","#,
        r#""pool":"pool-a","pool_sha256":null,"profile":"/home/u/.claude-a","#,
        r#""at":"2026-12-08T05:00:00Z","as_of":null}"#,
    );
    assert_eq!(granted, expected);
    let repeated = ledger.decide(line.as_bytes(), ts(T2), &pools);
    assert_eq!(repeated.line(), expected);
}

#[test]
fn a_request_that_differs_for_an_open_work_is_work_open() {
    let mut ledger = Ledger::new();
    let line = request_line("w-1", "claude");
    let granted = decide_and_apply(&mut ledger, &line, T1, &[]);
    let expected = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0001","agent":"claude","#,
        r#""pool":null,"pool_sha256":null,"profile":null,"#,
        r#""at":"2026-12-08T05:00:00Z","as_of":null}"#,
    );
    assert_eq!(granted, expected);
    let differing = [
        request_with("w-1", "review", "claude", "claude-opus", None, None),
        request_with("w-1", "build", "codex", "claude-opus", None, None),
        request_with("w-1", "build", "claude", "claude-sonnet", None, None),
        request_with(
            "w-1",
            "build",
            "claude",
            "claude-opus",
            UsdMicros::new(250_000),
            None,
        ),
        request_with(
            "w-1",
            "build",
            "claude",
            "claude-opus",
            None,
            Some(Name::of("s-1")),
        ),
    ];
    let expected = concat!(
        r#"{"protocol":1,"type":"deny","work":"w-1","reason":"work-open","#,
        r#""at":"2026-12-08T05:10:00Z","as_of":null}"#,
    );
    for differs in differing {
        let line = differs.render();
        let denied = ledger.decide(line.as_bytes(), ts(T2), &[]);
        assert_eq!(denied.line(), expected, "{line}");
    }

    let mut multi_ledger = Ledger::new();
    let opened = request_candidates(
        "w-1",
        &[("claude", "claude-opus"), ("codex", "gpt-5")],
        None,
    );
    let opened_line = opened.render();
    let granted = decide_and_apply(&mut multi_ledger, &opened_line, T1, &[]);
    let expected_grant = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0001","agent":"claude","#,
        r#""pool":null,"pool_sha256":null,"profile":null,"#,
        r#""at":"2026-12-08T05:00:00Z","as_of":null}"#,
    );
    assert_eq!(granted, expected_grant);
    let repeated = multi_ledger.decide(opened_line.as_bytes(), ts(T2), &[]);
    assert_eq!(repeated.line(), expected_grant);

    let multi_differing = [
        request_candidates(
            "w-1",
            &[("codex", "gpt-5"), ("claude", "claude-opus")],
            None,
        ),
        request_candidates(
            "w-1",
            &[("claude", "claude-opus"), ("codex", "gpt-5-mini")],
            None,
        ),
        request_candidates("w-1", &[("claude", "claude-opus")], None),
        request_candidates(
            "w-1",
            &[("claude", "claude-opus"), ("copilot", "gpt-5")],
            None,
        ),
    ];
    for differs in multi_differing {
        let line = differs.render();
        let denied = multi_ledger.decide(line.as_bytes(), ts(T2), &[]);
        assert_eq!(denied.line(), expected, "{line}");
    }
}

#[test]
fn a_closed_work_may_ask_again() {
    let mut ledger = Ledger::new();
    let line = request_line("w-1", "claude");
    let granted = decide_and_apply(&mut ledger, &line, T1, &[]);
    let expected = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0001","agent":"claude","#,
        r#""pool":null,"pool_sha256":null,"profile":null,"#,
        r#""at":"2026-12-08T05:00:00Z","as_of":null}"#,
    );
    assert_eq!(granted, expected);
    let close = close_line("g-0001", Outcome::Held);
    let closed = decide_and_apply(&mut ledger, &close, T2, &[]);
    let expected = concat!(
        r#"{"protocol":1,"type":"closed","grant":"g-0001","#,
        r#""at":"2026-12-08T05:10:00Z"}"#,
    );
    assert_eq!(closed, expected);
    let other = request_with(
        "w-1",
        "review",
        "codex",
        "claude-sonnet",
        UsdMicros::new(250_000),
        Some(Name::of("s-1")),
    );
    let expected_claude = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0002","agent":"claude","#,
        r#""pool":null,"pool_sha256":null,"profile":null,"#,
        r#""at":"2026-12-08T05:20:00Z","as_of":null}"#,
    );
    let expected_codex = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0002","agent":"codex","#,
        r#""pool":null,"pool_sha256":null,"profile":null,"#,
        r#""at":"2026-12-08T05:20:00Z","as_of":null}"#,
    );
    for (again, expected) in [(line, expected_claude), (other.render(), expected_codex)] {
        let asked = ledger.decide(again.as_bytes(), ts(T3), &[]);
        assert_eq!(asked.line(), expected, "{again}");
    }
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
    let mut ledger = Ledger::new();
    let line = request_line("w-1", "claude");
    let granted = decide_and_apply(&mut ledger, &line, T1, &[]);
    let expected = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0001","agent":"claude","#,
        r#""pool":null,"pool_sha256":null,"profile":null,"#,
        r#""at":"2026-12-08T05:00:00Z","as_of":null}"#,
    );
    assert_eq!(granted, expected);
    let later = T1 + 10 * 365 * 86_400;
    let repeated = ledger.decide(line.as_bytes(), ts(later), &[]);
    assert_eq!(repeated.line(), expected);
    let close = close_line("g-0001", Outcome::Held);
    let closed = ledger.decide(close.as_bytes(), ts(later), &[]);
    let expected = concat!(
        r#"{"protocol":1,"type":"closed","grant":"g-0001","#,
        r#""at":"2036-12-05T05:00:00Z"}"#,
    );
    assert_eq!(closed.line(), expected);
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
        ("claude-code", "claude-opus-5-5", PoolKind::ApiKey),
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
        let ordinary = request_with("ordinary", "build", agent, model, None, None);
        let resume = request_with("resume", "build", agent, model, None, Some(session));
        let mut open = Ledger::new();
        let _ = decide_and_apply(&mut open, &first.render(), T1, &pools);

        let mut closed = open.clone();
        let close = close_of("g-0001", Outcome::Held, UsdMicros::new(draw));
        let closed_at = T2 - SETTLE_LAG_SECS + 1;
        closed
            .apply(&closed_record(close, "g-0001", closed_at))
            .expect("close the budget grant");

        for (case, ledger, now, spent, exhausted) in [
            ("spend alone", &closed, T2 + 1, allowance, true),
            ("open draw", &open, T2, draw, true),
            ("close after cutoff", &closed, T2, draw, true),
            ("close at cutoff", &closed, T2 + 1, draw, false),
        ] {
            spec.monthly_spent_micros = Some(spent);
            let standings = monthly_test_standings(ledger, std::slice::from_ref(&spec), now);
            for (request, reason) in [
                (&ordinary, "pools-exhausted"),
                (&resume, "session-pool-exhausted"),
            ] {
                match monthly_answer(ledger, request, now, &pools, &standings) {
                    Answer::Deny(deny) if exhausted => {
                        assert_eq!(deny.reason.as_str(), reason, "{agent} {case}");
                        assert_eq!(deny.as_of, None);
                    }
                    Answer::Grant(grant) if !exhausted => {
                        assert_eq!(
                            grant.binding.as_ref(),
                            Some(&pool.binding),
                            "{agent} {case}"
                        );
                    }
                    answer => {
                        panic!("{agent} {case} for {}: {answer:?}", request.work().as_str())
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
    let pools = ["budget", "alias", "subscription"].map(|name| listed(agent, name, Some(profile)));
    let [budget, alias, subscription] = &pools;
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
    ];
    let [budget_spec, alias_spec, subscription_spec] = &specs;
    let slot = subscription_spec.account_slot();
    assert_eq!(slot, budget_spec.account_slot());
    assert_eq!(slot, alias_spec.account_slot());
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
    ] {
        let close = close_of(id, Outcome::Held, UsdMicros::new(burn));
        closed
            .apply(&closed_record(close, id, T2))
            .expect("close the grant");
    }

    let ordinary = request("ordinary", 1, None);
    let resume = request("resume", 1, Some(session));
    for ledger in [&open, &closed] {
        // The 120,000 draw leaves headroom at the first spend and exhausts both aliases at the second.
        for (spent, ordinary_pool, resumes) in
            [(200_000, budget, true), (280_000, subscription, false)]
        {
            let [budget_spec, alias_spec, _] = &mut specs;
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
