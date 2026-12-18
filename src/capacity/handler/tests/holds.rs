#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

#[test]
fn a_limited_pool_is_passed_over_until_its_reset() {
    let pool_a = listed("claude", "pool-a", Some("/home/u/.claude-a"));
    let pool_b = listed("claude", "pool-b", Some("/home/u/.claude-b"));
    let digest = Name::of("pool-a").sha256();
    let mut digest_a = pool_a.clone();
    digest_a.binding.pool = Name::from_sha256(&digest).expect("a pool digest");
    let by_text = [pool_a, pool_b.clone()];
    let by_digest = [digest_a, pool_b];
    let mut ledger = Ledger::new();
    let line = request_line("w-1", "claude");
    let granted = decide_and_apply(&mut ledger, &line, T1, &by_text);
    let expected = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0001","agent":"claude","#,
        r#""pool":"pool-a","pool_sha256":null,"profile":"/home/u/.claude-a","#,
        r#""at":"2026-12-08T05:00:00Z","as_of":null}"#,
    );
    assert_eq!(granted, expected);
    let close = close_line("g-0001", limited(Some(T3)));
    let closed = decide_and_apply(&mut ledger, &close, T2, &by_text);
    let expected = concat!(
        r#"{"protocol":1,"type":"closed","grant":"g-0001","#,
        r#""at":"2026-12-08T05:10:00Z"}"#,
    );
    assert_eq!(closed, expected);
    let line = request_line("w-2", "claude");
    let passed_over = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-2","grant":"g-0002","agent":"claude","#,
        r#""pool":"pool-b","pool_sha256":null,"profile":"/home/u/.claude-b","#,
        r#""at":"2026-12-08T05:19:59Z","as_of":null}"#,
    );
    for pools in [&by_text, &by_digest] {
        let asked = ledger.decide(line.as_bytes(), ts(T3 - 1), pools);
        assert_eq!(asked.line(), passed_over, "{pools:?}");
    }
    let asked = ledger.decide(line.as_bytes(), ts(T3), &by_text);
    let expected = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-2","grant":"g-0002","agent":"claude","#,
        r#""pool":"pool-a","pool_sha256":null,"profile":"/home/u/.claude-a","#,
        r#""at":"2026-12-08T05:20:00Z","as_of":null}"#,
    );
    assert_eq!(asked.line(), expected);
    let asked = ledger.decide(line.as_bytes(), ts(T3), &by_digest);
    let head = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-2","grant":"g-0002","agent":"claude","#,
        r#""pool":null,"#,
    );
    let tail = r#""profile":"/home/u/.claude-a","at":"2026-12-08T05:20:00Z","as_of":null}"#;
    let expected = format!(r#"{head}"pool_sha256":"{digest}",{tail}"#);
    assert_eq!(asked.line(), expected);
}

#[test]
fn with_every_pool_limited_the_wait_is_until_the_earliest_reset() {
    let pools = [
        listed("claude", "pool-a", Some("/home/u/.claude-a")),
        listed("claude", "pool-b", Some("/home/u/.claude-b")),
    ];
    let earlier = T1 + 3_600;
    let later = T1 + 7_200;
    let mut ledger = Ledger::new();
    let line = request_line("w-1", "claude");
    let granted = decide_and_apply(&mut ledger, &line, T1, &pools);
    let expected = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0001","agent":"claude","#,
        r#""pool":"pool-a","pool_sha256":null,"profile":"/home/u/.claude-a","#,
        r#""at":"2026-12-08T05:00:00Z","as_of":null}"#,
    );
    assert_eq!(granted, expected);
    let close = close_line("g-0001", limited(Some(later)));
    let closed = decide_and_apply(&mut ledger, &close, T2, &pools);
    let expected = concat!(
        r#"{"protocol":1,"type":"closed","grant":"g-0001","#,
        r#""at":"2026-12-08T05:10:00Z"}"#,
    );
    assert_eq!(closed, expected);
    let line = request_line("w-2", "claude");
    let granted = decide_and_apply(&mut ledger, &line, T2, &pools);
    let expected = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-2","grant":"g-0002","agent":"claude","#,
        r#""pool":"pool-b","pool_sha256":null,"profile":"/home/u/.claude-b","#,
        r#""at":"2026-12-08T05:10:00Z","as_of":null}"#,
    );
    assert_eq!(granted, expected);
    let close = close_line("g-0002", limited(Some(earlier)));
    let closed = decide_and_apply(&mut ledger, &close, T2, &pools);
    let expected = concat!(
        r#"{"protocol":1,"type":"closed","grant":"g-0002","#,
        r#""at":"2026-12-08T05:10:00Z"}"#,
    );
    assert_eq!(closed, expected);
    let line = request_line("w-3", "claude");
    let waited = ledger.decide(line.as_bytes(), ts(T3), &pools);
    let expected = concat!(
        r#"{"protocol":1,"type":"wait","work":"w-3","until":"2026-12-08T06:00:00Z","#,
        r#""reason":"pools-busy","at":"2026-12-08T05:20:00Z","as_of":null}"#,
    );
    assert_eq!(waited.line(), expected);
}

#[test]
fn a_limited_close_with_no_reset_holds_its_pool_600_seconds() {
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
    let close = close_line("g-0001", limited(None));
    let closed = decide_and_apply(&mut ledger, &close, T2, &pools);
    let expected = concat!(
        r#"{"protocol":1,"type":"closed","grant":"g-0001","#,
        r#""at":"2026-12-08T05:10:00Z"}"#,
    );
    assert_eq!(closed, expected);
    let line = request_line("w-2", "claude");
    let waited = ledger.decide(line.as_bytes(), ts(T2 + 599), &pools);
    let expected = concat!(
        r#"{"protocol":1,"type":"wait","work":"w-2","until":"2026-12-08T05:20:00Z","#,
        r#""reason":"pools-busy","at":"2026-12-08T05:19:59Z","as_of":null}"#,
    );
    assert_eq!(waited.line(), expected);
    let granted = decide_and_apply(&mut ledger, &line, T2 + 600, &pools);
    let expected = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-2","grant":"g-0002","agent":"claude","#,
        r#""pool":"pool-a","pool_sha256":null,"profile":"/home/u/.claude-a","#,
        r#""at":"2026-12-08T05:20:00Z","as_of":null}"#,
    );
    assert_eq!(granted, expected);
    let near_end = 253_402_300_798;
    let close = close_line("g-0002", limited(None));
    let closed = decide_and_apply(&mut ledger, &close, near_end, &pools);
    let expected = concat!(
        r#"{"protocol":1,"type":"closed","grant":"g-0002","#,
        r#""at":"9999-12-31T23:59:58Z"}"#,
    );
    assert_eq!(closed, expected);
    let line = request_line("w-3", "claude");
    let asked = ledger.decide(line.as_bytes(), ts(near_end), &pools);
    let expected = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-3","grant":"g-0003","agent":"claude","#,
        r#""pool":"pool-a","pool_sha256":null,"profile":"/home/u/.claude-a","#,
        r#""at":"9999-12-31T23:59:58Z","as_of":null}"#,
    );
    assert_eq!(asked.line(), expected);
    let asked = ledger.decide(line.as_bytes(), ts(near_end + 1), &pools);
    let expected = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-3","grant":"g-0003","agent":"claude","#,
        r#""pool":"pool-a","pool_sha256":null,"profile":"/home/u/.claude-a","#,
        r#""at":"9999-12-31T23:59:59Z","as_of":null}"#,
    );
    assert_eq!(asked.line(), expected);
}

#[test]
fn a_later_limit_never_shortens_a_hold() {
    let pools = [listed("claude", "pool-a", Some("/home/u/.claude-a"))];
    let mut ledger = Ledger::new();
    let given = [
        concat!(
            r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0001","agent":"claude","#,
            r#""pool":"pool-a","pool_sha256":null,"profile":"/home/u/.claude-a","#,
            r#""at":"2026-12-08T05:00:00Z","as_of":null}"#,
        ),
        concat!(
            r#"{"protocol":1,"type":"grant","work":"w-2","grant":"g-0002","agent":"claude","#,
            r#""pool":"pool-a","pool_sha256":null,"profile":"/home/u/.claude-a","#,
            r#""at":"2026-12-08T05:00:00Z","as_of":null}"#,
        ),
        concat!(
            r#"{"protocol":1,"type":"grant","work":"w-3","grant":"g-0003","agent":"claude","#,
            r#""pool":"pool-a","pool_sha256":null,"profile":"/home/u/.claude-a","#,
            r#""at":"2026-12-08T05:00:00Z","as_of":null}"#,
        ),
    ];
    for (work, expected) in ["w-1", "w-2", "w-3"].into_iter().zip(given) {
        let line = request_line(work, "claude");
        let granted = decide_and_apply(&mut ledger, &line, T1, &pools);
        assert_eq!(granted, expected);
    }
    let line = request_line("w-4", "claude");
    let close = close_line("g-0001", limited(Some(T1 + 3_600)));
    let closed = decide_and_apply(&mut ledger, &close, T2, &pools);
    let expected = concat!(
        r#"{"protocol":1,"type":"closed","grant":"g-0001","#,
        r#""at":"2026-12-08T05:10:00Z"}"#,
    );
    assert_eq!(closed, expected);
    let held_to_mid = concat!(
        r#"{"protocol":1,"type":"wait","work":"w-4","until":"2026-12-08T06:00:00Z","#,
        r#""reason":"pools-busy","at":"2026-12-08T05:20:00Z","as_of":null}"#,
    );
    let waited = ledger.decide(line.as_bytes(), ts(T3), &pools);
    assert_eq!(waited.line(), held_to_mid);
    let close = close_line("g-0002", limited(Some(T1 + 1_800)));
    let closed = decide_and_apply(&mut ledger, &close, T2 + 60, &pools);
    let expected = concat!(
        r#"{"protocol":1,"type":"closed","grant":"g-0002","#,
        r#""at":"2026-12-08T05:11:00Z"}"#,
    );
    assert_eq!(closed, expected);
    let waited = ledger.decide(line.as_bytes(), ts(T3), &pools);
    assert_eq!(waited.line(), held_to_mid);
    let close = close_line("g-0003", limited(Some(T1 + 7_200)));
    let closed = decide_and_apply(&mut ledger, &close, T2 + 120, &pools);
    let expected = concat!(
        r#"{"protocol":1,"type":"closed","grant":"g-0003","#,
        r#""at":"2026-12-08T05:12:00Z"}"#,
    );
    assert_eq!(closed, expected);
    let waited = ledger.decide(line.as_bytes(), ts(T3), &pools);
    let expected = concat!(
        r#"{"protocol":1,"type":"wait","work":"w-4","until":"2026-12-08T07:00:00Z","#,
        r#""reason":"pools-busy","at":"2026-12-08T05:20:00Z","as_of":null}"#,
    );
    assert_eq!(waited.line(), expected);
}

#[test]
fn only_a_limited_close_holds_a_pool() {
    let pools = [listed("claude", "pool-a", Some("/home/u/.claude-a"))];
    let line = request_line("w-1", "claude");
    let again = request_line("w-2", "claude");
    let given = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0001","agent":"claude","#,
        r#""pool":"pool-a","pool_sha256":null,"profile":"/home/u/.claude-a","#,
        r#""at":"2026-12-08T05:00:00Z","as_of":null}"#,
    );
    let closed_line = concat!(
        r#"{"protocol":1,"type":"closed","grant":"g-0001","#,
        r#""at":"2026-12-08T05:10:00Z"}"#,
    );
    let granted_again = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-2","grant":"g-0002","agent":"claude","#,
        r#""pool":"pool-a","pool_sha256":null,"profile":"/home/u/.claude-a","#,
        r#""at":"2026-12-08T05:10:00Z","as_of":null}"#,
    );
    let outcomes = [
        Outcome::Held,
        Outcome::NotHeld,
        Outcome::NotStarted,
        Outcome::Unknown,
    ];
    for outcome in outcomes {
        let mut ledger = Ledger::new();
        let granted = decide_and_apply(&mut ledger, &line, T1, &pools);
        assert_eq!(granted, given);
        let close = close_line("g-0001", outcome);
        let closed = decide_and_apply(&mut ledger, &close, T2, &pools);
        assert_eq!(closed, closed_line, "{close}");
        let asked = ledger.decide(again.as_bytes(), ts(T2), &pools);
        assert_eq!(asked.line(), granted_again, "{close}");
    }
    let mut ledger = Ledger::new();
    let granted = decide_and_apply(&mut ledger, &line, T1, &[]);
    let unbound = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0001","agent":"claude","#,
        r#""pool":null,"pool_sha256":null,"profile":null,"#,
        r#""at":"2026-12-08T05:00:00Z","as_of":null}"#,
    );
    assert_eq!(granted, unbound);
    let close = close_line("g-0001", limited(Some(T3)));
    let closed = decide_and_apply(&mut ledger, &close, T2, &pools);
    assert_eq!(closed, closed_line);
    let asked = ledger.decide(again.as_bytes(), ts(T2), &pools);
    assert_eq!(asked.line(), granted_again);
}

#[test]
fn a_limited_close_whose_reset_has_passed_holds_600_seconds() {
    let pools = [listed("claude", "pool-a", Some("/home/u/.claude-a"))];
    let line = request_line("w-1", "claude");
    let again = request_line("w-2", "claude");
    let given = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0001","agent":"claude","#,
        r#""pool":"pool-a","pool_sha256":null,"profile":"/home/u/.claude-a","#,
        r#""at":"2026-12-08T05:00:00Z","as_of":null}"#,
    );
    let closed_line = concat!(
        r#"{"protocol":1,"type":"closed","grant":"g-0001","#,
        r#""at":"2026-12-08T05:10:00Z"}"#,
    );
    let waited = concat!(
        r#"{"protocol":1,"type":"wait","work":"w-2","until":"2026-12-08T05:20:00Z","#,
        r#""reason":"pools-busy","at":"2026-12-08T05:19:59Z","as_of":null}"#,
    );
    let granted_again = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-2","grant":"g-0002","agent":"claude","#,
        r#""pool":"pool-a","pool_sha256":null,"profile":"/home/u/.claude-a","#,
        r#""at":"2026-12-08T05:20:00Z","as_of":null}"#,
    );
    for reset in [T2, T1] {
        let mut ledger = Ledger::new();
        let granted = decide_and_apply(&mut ledger, &line, T1, &pools);
        assert_eq!(granted, given);
        let close = close_line("g-0001", limited(Some(reset)));
        let closed = decide_and_apply(&mut ledger, &close, T2, &pools);
        assert_eq!(closed, closed_line, "{close}");
        let asked = ledger.decide(again.as_bytes(), ts(T2 + 599), &pools);
        assert_eq!(asked.line(), waited, "{close}");
        let asked = ledger.decide(again.as_bytes(), ts(T2 + 600), &pools);
        assert_eq!(asked.line(), granted_again, "{close}");
    }
}

#[test]
fn a_hold_is_one_agents_pool() {
    let pools = [
        listed("claude-code", "shared-pool", Some("/home/u/.claude")),
        listed("codex", "shared-pool", Some("/home/u/.codex")),
    ];
    let mut ledger = Ledger::new();
    let line = request_line("w-1", "claude-code");
    let granted = decide_and_apply(&mut ledger, &line, T1, &pools);
    let expected = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0001","agent":"claude-code","#,
        r#""pool":"shared-pool","pool_sha256":null,"profile":"/home/u/.claude","#,
        r#""at":"2026-12-08T05:00:00Z","as_of":null}"#,
    );
    assert_eq!(granted, expected);
    let close = close_line("g-0001", limited(Some(T3)));
    let closed = decide_and_apply(&mut ledger, &close, T2, &pools);
    let expected = concat!(
        r#"{"protocol":1,"type":"closed","grant":"g-0001","#,
        r#""at":"2026-12-08T05:10:00Z"}"#,
    );
    assert_eq!(closed, expected);
    let line = request_line("w-2", "claude-code");
    let waited = ledger.decide(line.as_bytes(), ts(T2), &pools);
    let expected = concat!(
        r#"{"protocol":1,"type":"wait","work":"w-2","until":"2026-12-08T05:20:00Z","#,
        r#""reason":"pools-busy","at":"2026-12-08T05:10:00Z","as_of":null}"#,
    );
    assert_eq!(waited.line(), expected);
    let line = request_line("w-3", "codex");
    let granted = ledger.decide(line.as_bytes(), ts(T2), &pools);
    let expected = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-3","grant":"g-0002","agent":"codex","#,
        r#""pool":"shared-pool","pool_sha256":null,"profile":"/home/u/.codex","#,
        r#""at":"2026-12-08T05:10:00Z","as_of":null}"#,
    );
    assert_eq!(granted.line(), expected);
}

#[test]
fn an_active_hold_survives_closed_eviction_and_prunes_on_expiry() {
    let pool_a = listed("claude", "pool-a", Some("/home/u/.claude-a"));
    let digest = Name::of("pool-a").sha256();
    let mut pool_a_digest = pool_a.clone();
    pool_a_digest.binding.pool = Name::from_sha256(&digest).expect("a pool digest");
    let pools = [pool_a.clone()];
    let digest_pools = [pool_a_digest];
    let shorter = T1 + 7_200;
    let far = T1 + 10 * 365 * 86_400;

    let mut live = Ledger::new();
    let mut history = Vec::new();
    let record_step = |live: &mut Ledger,
                       history: &mut Vec<Record>,
                       line: &str,
                       now: u64,
                       listed_pools: &[Listed]| {
        let record = live.decide(line.as_bytes(), ts(now), listed_pools);
        live.apply(&record).expect("decision applies");
        let rendered = record.line();
        history.push(record);
        rendered
    };

    let g1 = record_step(
        &mut live,
        &mut history,
        &request_line("w-1", "claude"),
        T1,
        &pools,
    );
    let expected_g1 = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0001","agent":"claude","#,
        r#""pool":"pool-a","pool_sha256":null,"profile":"/home/u/.claude-a","#,
        r#""at":"2026-12-08T05:00:00Z","as_of":null}"#,
    );
    assert_eq!(g1, expected_g1);
    let g2 = record_step(
        &mut live,
        &mut history,
        &request_line("w-2", "claude"),
        T1,
        &pools,
    );
    let expected_g2 = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-2","grant":"g-0002","agent":"claude","#,
        r#""pool":"pool-a","pool_sha256":null,"profile":"/home/u/.claude-a","#,
        r#""at":"2026-12-08T05:00:00Z","as_of":null}"#,
    );
    assert_eq!(g2, expected_g2);

    let g1_close = close_line("g-0001", limited(Some(far)));
    let _ = record_step(&mut live, &mut history, &g1_close, T2, &pools);

    for seq in 3..=4_098_u64 {
        let asked = request(&format!("w-fill-{seq:04}"), "codex");
        let grant = grant_of(
            &format!("w-fill-{seq:04}"),
            &format!("g-{seq:04}"),
            "codex",
            None,
            T3,
        );
        let ask_rec = grant_record(&asked, grant);
        live.apply(&ask_rec).expect("filler grant applies");
        history.push(ask_rec);
        let close = close_of(&format!("g-{seq:04}"), Outcome::Held, None);
        let close_rec = closed_record(close, &format!("g-{seq:04}"), T3);
        live.apply(&close_rec).expect("filler close applies");
        history.push(close_rec);
    }

    let evicted = live.decide(g1_close.as_bytes(), ts(T3), &pools);
    let expected_unknown = concat!(
        r#"{"protocol":1,"type":"deny","work":null,"reason":"unknown-grant","#,
        r#""at":"2026-12-08T05:20:00Z","as_of":null}"#,
    );
    assert_eq!(evicted.line(), expected_unknown);

    let expected_wait_t3 = concat!(
        r#"{"protocol":1,"type":"wait","work":"w-check","until":"2036-12-05T05:00:00Z","#,
        r#""reason":"pools-busy","at":"2026-12-08T05:20:00Z","as_of":null}"#,
    );
    for candidate_pools in [&pools, &digest_pools] {
        let waited = live.decide(
            request_line("w-check", "claude").as_bytes(),
            ts(T3),
            candidate_pools,
        );
        assert_eq!(waited.line(), expected_wait_t3, "{candidate_pools:?}");
    }

    let forged_req = request("w-check", "claude");
    let forged_grant = grant_of(
        "w-check",
        "g-4099",
        "claude",
        Some(pool_a.binding.clone()),
        T3,
    );
    let before = live.clone();
    assert_eq!(
        live.apply(&grant_record(&forged_req, forged_grant)),
        Err(Unfollowed)
    );
    assert_eq!(live, before);
    assert_eq!(Ledger::replay(&history), Ok(live.clone()));

    let shorter_close = close_line("g-0002", limited(Some(shorter)));
    let _ = record_step(&mut live, &mut history, &shorter_close, T3 + 60, &pools);
    let still_far = live.decide(
        request_line("w-check", "claude").as_bytes(),
        ts(shorter),
        &pools,
    );
    let expected_still_far = concat!(
        r#"{"protocol":1,"type":"wait","work":"w-check","until":"2036-12-05T05:00:00Z","#,
        r#""reason":"pools-busy","at":"2026-12-08T07:00:00Z","as_of":null}"#,
    );
    assert_eq!(still_far.line(), expected_still_far);
    assert_eq!(Ledger::replay(&history), Ok(live.clone()));

    let _ = record_step(
        &mut live,
        &mut history,
        &request_line("w-pre-expiry", "codex"),
        far - 2,
        &[],
    );
    let _ = record_step(
        &mut live,
        &mut history,
        &close_line("g-4099", Outcome::Held),
        far - 1,
        &[],
    );
    assert!(!live.active_holds.is_empty());
    let still_held = live.decide(
        request_line("w-check", "claude").as_bytes(),
        ts(far - 1),
        &pools,
    );
    let expected_pre_expiry = concat!(
        r#"{"protocol":1,"type":"wait","work":"w-check","until":"2036-12-05T05:00:00Z","#,
        r#""reason":"pools-busy","at":"2036-12-05T04:59:59Z","as_of":null}"#,
    );
    assert_eq!(still_held.line(), expected_pre_expiry);

    let _ = record_step(
        &mut live,
        &mut history,
        &request_line("w-prune", "codex"),
        far - 1,
        &[],
    );
    let _ = record_step(
        &mut live,
        &mut history,
        &close_line("g-4100", Outcome::Held),
        far,
        &[],
    );
    assert!(live.active_holds.is_empty());
    assert_eq!(Ledger::replay(&history), Ok(live.clone()));

    let granted_at_far = live.decide(
        request_line("w-after-far", "claude").as_bytes(),
        ts(far),
        &pools,
    );
    let expected_at_far = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-after-far","grant":"g-4101","agent":"claude","#,
        r#""pool":"pool-a","pool_sha256":null,"profile":"/home/u/.claude-a","#,
        r#""at":"2036-12-05T05:00:00Z","as_of":null}"#,
    );
    assert_eq!(granted_at_far.line(), expected_at_far);

    let granted_at_t3 = live.decide(request_line("w-at-t3", "claude").as_bytes(), ts(T3), &pools);
    let expected_at_t3 = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-at-t3","grant":"g-4101","agent":"claude","#,
        r#""pool":"pool-a","pool_sha256":null,"profile":"/home/u/.claude-a","#,
        r#""at":"2026-12-08T05:20:00Z","as_of":null}"#,
    );
    assert_eq!(granted_at_t3.line(), expected_at_t3);
}
