#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

#[test]
fn a_session_named_before_keeps_its_pool() {
    let pool_a = listed("claude", "pool-a", Some("/home/u/.claude-a"));
    let pool_b = listed("claude", "pool-b", Some("/home/u/.claude-b"));
    let b_first = [pool_b.clone(), pool_a.clone()];
    let pools = [pool_a, pool_b];
    let named = request_for_session("w-1", "claude", Name::of("s-1"));
    let mut ledger = Ledger::new();
    let granted = decide_and_apply(&mut ledger, &named.render(), T1, &b_first);
    let expected = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0001","agent":"claude","#,
        r#""pool":"pool-b","pool_sha256":null,"profile":"/home/u/.claude-b","#,
        r#""at":"2026-12-08T05:00:00Z","as_of":null}"#,
    );
    assert_eq!(granted, expected);
    let close = close_line("g-0001", Outcome::Held);
    let closed = decide_and_apply(&mut ledger, &close, T2, &pools);
    let expected = concat!(
        r#"{"protocol":1,"type":"closed","grant":"g-0001","#,
        r#""at":"2026-12-08T05:10:00Z"}"#,
    );
    assert_eq!(closed, expected);
    let plain = request_line("w-2", "claude");
    let asked = ledger.decide(plain.as_bytes(), ts(T3), &pools);
    let expected = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-2","grant":"g-0002","agent":"claude","#,
        r#""pool":"pool-a","pool_sha256":null,"profile":"/home/u/.claude-a","#,
        r#""at":"2026-12-08T05:20:00Z","as_of":null}"#,
    );
    assert_eq!(asked.line(), expected);
    let other = request_for_session("w-2", "claude", Name::of("s-1"));
    let line = other.render();
    let asked = ledger.decide(line.as_bytes(), ts(T3), &pools);
    let expected = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-2","grant":"g-0002","agent":"claude","#,
        r#""pool":"pool-b","pool_sha256":null,"profile":"/home/u/.claude-b","#,
        r#""at":"2026-12-08T05:20:00Z","as_of":null}"#,
    );
    assert_eq!(asked.line(), expected);
}

#[test]
fn a_session_first_named_takes_its_works_last_pool() {
    let pool_a = listed("claude", "pool-a", Some("/home/u/.claude-a"));
    let pool_b = listed("claude", "pool-b", Some("/home/u/.claude-b"));
    let pools = [pool_a.clone(), pool_b.clone()];
    let b_first = [pool_b, pool_a];
    let named = request_for_session("w-2", "claude", Name::of("s-1"));
    let mut ledger = Ledger::new();
    let line = request_line("w-1", "claude");
    let granted = decide_and_apply(&mut ledger, &line, T1, &pools);
    let expected = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0001","agent":"claude","#,
        r#""pool":"pool-a","pool_sha256":null,"profile":"/home/u/.claude-a","#,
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
    let line = request_line("w-2", "claude");
    let granted = decide_and_apply(&mut ledger, &line, T2, &pools);
    let expected = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-2","grant":"g-0002","agent":"claude","#,
        r#""pool":"pool-b","pool_sha256":null,"profile":"/home/u/.claude-b","#,
        r#""at":"2026-12-08T05:10:00Z","as_of":null}"#,
    );
    assert_eq!(granted, expected);
    let close = close_line("g-0002", Outcome::Held);
    let closed = decide_and_apply(&mut ledger, &close, T2 + 60, &pools);
    let expected = concat!(
        r#"{"protocol":1,"type":"closed","grant":"g-0002","#,
        r#""at":"2026-12-08T05:11:00Z"}"#,
    );
    assert_eq!(closed, expected);
    let plain = request_line("w-3", "claude");
    let asked = ledger.decide(plain.as_bytes(), ts(T3), &pools);
    let expected = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-3","grant":"g-0003","agent":"claude","#,
        r#""pool":"pool-a","pool_sha256":null,"profile":"/home/u/.claude-a","#,
        r#""at":"2026-12-08T05:20:00Z","as_of":null}"#,
    );
    assert_eq!(asked.line(), expected);
    let line = named.render();
    let asked = ledger.decide(line.as_bytes(), ts(T3), &pools);
    let expected = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-2","grant":"g-0003","agent":"claude","#,
        r#""pool":"pool-b","pool_sha256":null,"profile":"/home/u/.claude-b","#,
        r#""at":"2026-12-08T05:20:00Z","as_of":null}"#,
    );
    assert_eq!(asked.line(), expected);
    let mut ledger = Ledger::new();
    for seq in 1..=9_998 {
        open_unbound(&mut ledger, seq, T1);
        close_held(&mut ledger, seq, T1);
    }
    let line = request_line("w-last", "claude");
    let granted = decide_and_apply(&mut ledger, &line, T1, &pools);
    let expected = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-last","grant":"g-9999","agent":"claude","#,
        r#""pool":"pool-a","pool_sha256":null,"profile":"/home/u/.claude-a","#,
        r#""at":"2026-12-08T05:00:00Z","as_of":null}"#,
    );
    assert_eq!(granted, expected);
    let close = close_line("g-9999", Outcome::Held);
    let closed = decide_and_apply(&mut ledger, &close, T2, &pools);
    let expected = concat!(
        r#"{"protocol":1,"type":"closed","grant":"g-9999","#,
        r#""at":"2026-12-08T05:10:00Z"}"#,
    );
    assert_eq!(closed, expected);
    let granted = decide_and_apply(&mut ledger, &line, T2, &b_first);
    let expected = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-last","grant":"g-10000","agent":"claude","#,
        r#""pool":"pool-b","pool_sha256":null,"profile":"/home/u/.claude-b","#,
        r#""at":"2026-12-08T05:10:00Z","as_of":null}"#,
    );
    assert_eq!(granted, expected);
    let close = close_line("g-10000", Outcome::Held);
    let closed = decide_and_apply(&mut ledger, &close, T2 + 60, &pools);
    let expected = concat!(
        r#"{"protocol":1,"type":"closed","grant":"g-10000","#,
        r#""at":"2026-12-08T05:11:00Z"}"#,
    );
    assert_eq!(closed, expected);
    let last = request_for_session("w-last", "claude", Name::of("s-1"));
    let line = last.render();
    let asked = ledger.decide(line.as_bytes(), ts(T3), &pools);
    let expected = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-last","grant":"g-10001","agent":"claude","#,
        r#""pool":"pool-b","pool_sha256":null,"profile":"/home/u/.claude-b","#,
        r#""at":"2026-12-08T05:20:00Z","as_of":null}"#,
    );
    assert_eq!(asked.line(), expected);
}

#[test]
fn a_sessions_own_grant_outranks_its_works_later_grant() {
    let pools = [
        listed("claude", "pool-a", Some("/home/u/.claude-a")),
        listed("claude", "pool-b", Some("/home/u/.claude-b")),
    ];
    let named = request_for_session("w-1", "claude", Name::of("s-1"));
    let named_line = named.render();
    let mut ledger = Ledger::new();
    let granted = decide_and_apply(&mut ledger, &named_line, T1, &pools);
    let expected = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0001","agent":"claude","#,
        r#""pool":"pool-a","pool_sha256":null,"profile":"/home/u/.claude-a","#,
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
    let plain = request_line("w-1", "claude");
    let granted = decide_and_apply(&mut ledger, &plain, T2, &pools);
    let expected = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0002","agent":"claude","#,
        r#""pool":"pool-b","pool_sha256":null,"profile":"/home/u/.claude-b","#,
        r#""at":"2026-12-08T05:10:00Z","as_of":null}"#,
    );
    assert_eq!(granted, expected);
    let close = close_line("g-0002", Outcome::Held);
    let closed = decide_and_apply(&mut ledger, &close, T2 + 60, &pools);
    let expected = concat!(
        r#"{"protocol":1,"type":"closed","grant":"g-0002","#,
        r#""at":"2026-12-08T05:11:00Z"}"#,
    );
    assert_eq!(closed, expected);
    let waited = ledger.decide(named_line.as_bytes(), ts(T2 + 120), &pools);
    let expected = concat!(
        r#"{"protocol":1,"type":"wait","work":"w-1","until":"2026-12-08T05:20:00Z","#,
        r#""reason":"session-pool-busy","at":"2026-12-08T05:12:00Z","as_of":null}"#,
    );
    assert_eq!(waited.line(), expected);
    let asked = ledger.decide(named_line.as_bytes(), ts(T3), &pools);
    let expected = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0003","agent":"claude","#,
        r#""pool":"pool-a","pool_sha256":null,"profile":"/home/u/.claude-a","#,
        r#""at":"2026-12-08T05:20:00Z","as_of":null}"#,
    );
    assert_eq!(asked.line(), expected);
}

#[test]
fn a_session_whose_pool_is_limited_waits_for_that_pool() {
    let pools = [
        listed("claude", "pool-a", Some("/home/u/.claude-a")),
        listed("claude", "pool-b", Some("/home/u/.claude-b")),
    ];
    let reset = T1 + 3_600;
    let named = request_for_session("w-1", "claude", Name::of("s-1"));
    let mut ledger = Ledger::new();
    let granted = decide_and_apply(&mut ledger, &named.render(), T1, &pools);
    let expected = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0001","agent":"claude","#,
        r#""pool":"pool-a","pool_sha256":null,"profile":"/home/u/.claude-a","#,
        r#""at":"2026-12-08T05:00:00Z","as_of":null}"#,
    );
    assert_eq!(granted, expected);
    let close = close_line("g-0001", limited(Some(reset)));
    let closed = decide_and_apply(&mut ledger, &close, T2, &pools);
    let expected = concat!(
        r#"{"protocol":1,"type":"closed","grant":"g-0001","#,
        r#""at":"2026-12-08T05:10:00Z"}"#,
    );
    assert_eq!(closed, expected);
    let plain = request_line("w-2", "claude");
    let asked = ledger.decide(plain.as_bytes(), ts(T3), &pools);
    let expected = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-2","grant":"g-0002","agent":"claude","#,
        r#""pool":"pool-b","pool_sha256":null,"profile":"/home/u/.claude-b","#,
        r#""at":"2026-12-08T05:20:00Z","as_of":null}"#,
    );
    assert_eq!(asked.line(), expected);
    let again = request_for_session("w-2", "claude", Name::of("s-1"));
    let line = again.render();
    let waited = ledger.decide(line.as_bytes(), ts(T3), &pools);
    let expected = concat!(
        r#"{"protocol":1,"type":"wait","work":"w-2","until":"2026-12-08T06:00:00Z","#,
        r#""reason":"session-pool-busy","at":"2026-12-08T05:20:00Z","as_of":null}"#,
    );
    assert_eq!(waited.line(), expected);
    let asked = ledger.decide(line.as_bytes(), ts(reset), &pools);
    let expected = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-2","grant":"g-0002","agent":"claude","#,
        r#""pool":"pool-a","pool_sha256":null,"profile":"/home/u/.claude-a","#,
        r#""at":"2026-12-08T06:00:00Z","as_of":null}"#,
    );
    assert_eq!(asked.line(), expected);
}

#[test]
fn a_grant_closed_not_started_places_no_session() {
    let pool_a = listed("claude", "pool-a", Some("/home/u/.claude-a"));
    let pool_b = listed("claude", "pool-b", Some("/home/u/.claude-b"));
    let pool_c = listed("claude", "pool-c", Some("/home/u/.claude-c"));
    let a_first = [pool_a.clone(), pool_b.clone()];
    let b_first = [pool_b.clone(), pool_a.clone()];
    let c_first = [pool_c, pool_a, pool_b];
    let named = request_for_session("w-1", "claude", Name::of("s-1"));
    let named_line = named.render();
    let mut ledger = Ledger::new();
    let granted = decide_and_apply(&mut ledger, &named_line, T1, &b_first);
    let expected = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0001","agent":"claude","#,
        r#""pool":"pool-b","pool_sha256":null,"profile":"/home/u/.claude-b","#,
        r#""at":"2026-12-08T05:00:00Z","as_of":null}"#,
    );
    assert_eq!(granted, expected);
    let close = close_line("g-0001", Outcome::NotStarted);
    let closed = decide_and_apply(&mut ledger, &close, T2, &a_first);
    let expected = concat!(
        r#"{"protocol":1,"type":"closed","grant":"g-0001","#,
        r#""at":"2026-12-08T05:10:00Z"}"#,
    );
    assert_eq!(closed, expected);
    let other = request_for_session("w-2", "claude", Name::of("s-1"));
    let line = other.render();
    let asked = ledger.decide(line.as_bytes(), ts(T3), &a_first);
    let expected = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-2","grant":"g-0002","agent":"claude","#,
        r#""pool":"pool-a","pool_sha256":null,"profile":"/home/u/.claude-a","#,
        r#""at":"2026-12-08T05:20:00Z","as_of":null}"#,
    );
    assert_eq!(asked.line(), expected);
    let mut ledger = Ledger::new();
    let line = request_line("w-1", "claude");
    let granted = decide_and_apply(&mut ledger, &line, T1, &a_first);
    let expected = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0001","agent":"claude","#,
        r#""pool":"pool-a","pool_sha256":null,"profile":"/home/u/.claude-a","#,
        r#""at":"2026-12-08T05:00:00Z","as_of":null}"#,
    );
    assert_eq!(granted, expected);
    let close = close_line("g-0001", Outcome::Held);
    let closed = decide_and_apply(&mut ledger, &close, T2, &a_first);
    let expected = concat!(
        r#"{"protocol":1,"type":"closed","grant":"g-0001","#,
        r#""at":"2026-12-08T05:10:00Z"}"#,
    );
    assert_eq!(closed, expected);
    let granted = decide_and_apply(&mut ledger, &line, T2, &b_first);
    let expected = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0002","agent":"claude","#,
        r#""pool":"pool-b","pool_sha256":null,"profile":"/home/u/.claude-b","#,
        r#""at":"2026-12-08T05:10:00Z","as_of":null}"#,
    );
    assert_eq!(granted, expected);
    let close = close_line("g-0002", Outcome::NotStarted);
    let closed = decide_and_apply(&mut ledger, &close, T2 + 60, &b_first);
    let expected = concat!(
        r#"{"protocol":1,"type":"closed","grant":"g-0002","#,
        r#""at":"2026-12-08T05:11:00Z"}"#,
    );
    assert_eq!(closed, expected);
    let unstarted = request_line("w-2", "claude");
    let granted = decide_and_apply(&mut ledger, &unstarted, T2 + 60, &b_first);
    let expected = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-2","grant":"g-0003","agent":"claude","#,
        r#""pool":"pool-b","pool_sha256":null,"profile":"/home/u/.claude-b","#,
        r#""at":"2026-12-08T05:11:00Z","as_of":null}"#,
    );
    assert_eq!(granted, expected);
    let close = close_line("g-0003", Outcome::NotStarted);
    let closed = decide_and_apply(&mut ledger, &close, T2 + 120, &b_first);
    let expected = concat!(
        r#"{"protocol":1,"type":"closed","grant":"g-0003","#,
        r#""at":"2026-12-08T05:12:00Z"}"#,
    );
    assert_eq!(closed, expected);
    let asked = ledger.decide(named_line.as_bytes(), ts(T3), &c_first);
    let expected = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0004","agent":"claude","#,
        r#""pool":"pool-a","pool_sha256":null,"profile":"/home/u/.claude-a","#,
        r#""at":"2026-12-08T05:20:00Z","as_of":null}"#,
    );
    assert_eq!(asked.line(), expected);
    let fresh = request_for_session("w-2", "claude", Name::of("s-2"));
    let line = fresh.render();
    let asked = ledger.decide(line.as_bytes(), ts(T3), &c_first);
    let expected = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-2","grant":"g-0004","agent":"claude","#,
        r#""pool":"pool-c","pool_sha256":null,"profile":"/home/u/.claude-c","#,
        r#""at":"2026-12-08T05:20:00Z","as_of":null}"#,
    );
    assert_eq!(asked.line(), expected);

    let mixed_pools = [
        listed("codex", "pool-x", Some("/home/u/.codex-x")),
        listed("claude", "pool-a", Some("/home/u/.claude-a")),
    ];
    let mut cross_ledger = Ledger::new();
    let codex_req = request_for_session("w-1", "codex", Name::of("s-ns"));
    let granted = decide_and_apply(&mut cross_ledger, &codex_req.render(), T1, &mixed_pools);
    let expected_codex = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0001","agent":"codex","#,
        r#""pool":"pool-x","pool_sha256":null,"profile":"/home/u/.codex-x","#,
        r#""at":"2026-12-08T05:00:00Z","as_of":null}"#,
    );
    assert_eq!(granted, expected_codex);
    let close = close_line("g-0001", Outcome::NotStarted);
    let _ = decide_and_apply(&mut cross_ledger, &close, T2, &mixed_pools);
    let claude_req = request_for_session("w-2", "claude", Name::of("s-ns"));
    let record = cross_ledger.decide(claude_req.render().as_bytes(), ts(T3), &mixed_pools);
    let expected_claude = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-2","grant":"g-0002","agent":"claude","#,
        r#""pool":"pool-a","pool_sha256":null,"profile":"/home/u/.claude-a","#,
        r#""at":"2026-12-08T05:20:00Z","as_of":null}"#,
    );
    assert_eq!(record.line(), expected_claude);
    assert_eq!(cross_ledger.apply(&record), Ok(()));

    let digest_hex = Name::of("s-bad").sha256();
    let wire_not_started_text = concat!(
        r#"{"protocol":1,"type":"close","grant":"g-0002","outcome":"not-started","#,
        r#""cost_usd_micros":null,"tokens":null,"session":"s-bad","session_sha256":null,"#,
        r#""resets_at":null}"#,
    );
    let wire_not_started_digest = format!(
        concat!(
            r#"{{"protocol":1,"type":"close","grant":"g-0002","outcome":"not-started","#,
            r#""cost_usd_micros":null,"tokens":null,"session":null,"session_sha256":"{}","#,
            r#""resets_at":null}}"#,
        ),
        digest_hex
    );
    for raw in [wire_not_started_text, wire_not_started_digest.as_str()] {
        let refused = cross_ledger.decide(raw.as_bytes(), ts(T3), &mixed_pools);
        assert_eq!(
            refused,
            Record::Refused {
                refusal: Refusal::Malformed,
                at: ts(T3),
            },
            "{raw}"
        );
    }
}

#[test]
fn a_session_whose_pool_is_not_listed_is_denied() {
    let pool_a = listed("claude", "pool-a", Some("/home/u/.claude-a"));
    let pool_b = listed("claude", "pool-b", Some("/home/u/.claude-b"));
    let only_b = [pool_b.clone()];
    let other_agent = [
        listed("codex", "pool-a", Some("/home/u/.claude-a")),
        pool_b.clone(),
    ];
    let other_profile = [
        listed("claude", "pool-a", Some("/home/u/.claude-other")),
        pool_b.clone(),
    ];
    let no_profile = [listed("claude", "pool-a", None), pool_b.clone()];
    let placed = [pool_a, pool_b];
    let named = request_for_session("w-1", "claude", Name::of("s-1"));
    let named_line = named.render();
    let other = request_for_session("w-2", "claude", Name::of("s-1"));
    let line = other.render();
    let close = close_line("g-0001", Outcome::Held);
    let closed_line = concat!(
        r#"{"protocol":1,"type":"closed","grant":"g-0001","#,
        r#""at":"2026-12-08T05:10:00Z"}"#,
    );
    let gone = concat!(
        r#"{"protocol":1,"type":"deny","work":"w-2","reason":"session-pool-gone","#,
        r#""at":"2026-12-08T05:20:00Z","as_of":null}"#,
    );
    let mut ledger = Ledger::new();
    let granted = decide_and_apply(&mut ledger, &named_line, T1, &placed);
    let expected = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0001","agent":"claude","#,
        r#""pool":"pool-a","pool_sha256":null,"profile":"/home/u/.claude-a","#,
        r#""at":"2026-12-08T05:00:00Z","as_of":null}"#,
    );
    assert_eq!(granted, expected);
    let closed = decide_and_apply(&mut ledger, &close, T2, &placed);
    assert_eq!(closed, closed_line);
    let lists: [&[Listed]; 4] = [&only_b, &other_agent, &other_profile, &no_profile];
    for pools in lists {
        let denied = ledger.decide(line.as_bytes(), ts(T3), pools);
        assert_eq!(denied.line(), gone, "{pools:?}");
    }
    let mut ledger = Ledger::new();
    let granted = decide_and_apply(&mut ledger, &named_line, T1, &no_profile);
    let expected = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0001","agent":"claude","#,
        r#""pool":"pool-a","pool_sha256":null,"profile":null,"#,
        r#""at":"2026-12-08T05:00:00Z","as_of":null}"#,
    );
    assert_eq!(granted, expected);
    let closed = decide_and_apply(&mut ledger, &close, T2, &no_profile);
    assert_eq!(closed, closed_line);
    let denied = ledger.decide(line.as_bytes(), ts(T3), &placed);
    assert_eq!(denied.line(), gone);
}

#[test]
fn an_unseen_session_of_an_unseen_work_gets_the_ordinary_rule() {
    let pools = [
        listed("codex", "pool-x", Some("/home/u/.codex-x")),
        listed("claude", "pool-a", Some("/home/u/.claude-a")),
        listed("claude", "pool-b", Some("/home/u/.claude-b")),
    ];
    let named = request_for_session("w-1", "claude", Name::of("s-1"));
    let mut ledger = Ledger::new();
    let granted = decide_and_apply(&mut ledger, &named.render(), T1, &pools);
    let expected = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0001","agent":"claude","#,
        r#""pool":"pool-a","pool_sha256":null,"profile":"/home/u/.claude-a","#,
        r#""at":"2026-12-08T05:00:00Z","as_of":null}"#,
    );
    assert_eq!(granted, expected);
}

#[test]
fn a_session_is_one_agents() {
    let pool_a = listed("claude", "pool-a", Some("/home/u/.claude-a"));
    let pool_b = listed("claude", "pool-b", Some("/home/u/.claude-b"));
    let a_first = [pool_a.clone(), pool_b.clone()];
    let b_first = [pool_b, pool_a];
    let codex = [
        listed("codex", "pool-x", Some("/home/u/.codex-x")),
        listed("codex", "pool-b", Some("/home/u/.codex-b")),
    ];
    let on_b = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0001","agent":"claude","#,
        r#""pool":"pool-b","pool_sha256":null,"profile":"/home/u/.claude-b","#,
        r#""at":"2026-12-08T05:00:00Z","as_of":null}"#,
    );
    let closed_line = concat!(
        r#"{"protocol":1,"type":"closed","grant":"g-0001","#,
        r#""at":"2026-12-08T05:10:00Z"}"#,
    );
    let close = close_line("g-0001", Outcome::Held);
    let place = |session: Name| {
        let named = request_for_session("w-1", "claude", session);
        let mut ledger = Ledger::new();
        let granted = decide_and_apply(&mut ledger, &named.render(), T1, &b_first);
        assert_eq!(granted, on_b);
        let closed = decide_and_apply(&mut ledger, &close, T2, &b_first);
        assert_eq!(closed, closed_line);
        ledger
    };
    let ledger = place(Name::of("sess-1"));
    let other = request_for_session("w-2", "codex", Name::of("sess-1"));
    let line = other.render();
    let asked = ledger.decide(line.as_bytes(), ts(T3), &codex);
    let expected = concat!(
        r#"{"protocol":1,"type":"deny","work":"w-2","reason":"session-agent-mismatch","#,
        r#""at":"2026-12-08T05:20:00Z","as_of":null}"#,
    );
    assert!(
        matches!(
            asked,
            Record::Asked {
                answer: Answer::Deny(_),
                ..
            }
        ),
        "{asked:?}"
    );
    assert_eq!(asked.line(), expected);
    let first = Name::from_sha256(&"1".repeat(64)).expect("a digest");
    let second = Name::from_sha256(&"2".repeat(64)).expect("a digest");
    let ledger = place(first);
    let other = request_for_session("w-2", "claude", second);
    let line = other.render();
    let asked = ledger.decide(line.as_bytes(), ts(T3), &a_first);
    let expected = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-2","grant":"g-0002","agent":"claude","#,
        r#""pool":"pool-a","pool_sha256":null,"profile":"/home/u/.claude-a","#,
        r#""at":"2026-12-08T05:20:00Z","as_of":null}"#,
    );
    assert_eq!(asked.line(), expected);
    let text = Name::of("sess-mixed");
    let digest = Name::from_sha256(&text.sha256()).expect("a digest");
    let ledger = place(text);
    let other = request_for_session("w-2", "claude", digest);
    let line = other.render();
    let asked = ledger.decide(line.as_bytes(), ts(T3), &a_first);
    let expected = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-2","grant":"g-0002","agent":"claude","#,
        r#""pool":"pool-b","pool_sha256":null,"profile":"/home/u/.claude-b","#,
        r#""at":"2026-12-08T05:20:00Z","as_of":null}"#,
    );
    assert_eq!(asked.line(), expected);
}

#[test]
fn a_works_session_fallback_is_one_agents() {
    let claude_a = listed("claude", "pool-a", Some("/home/u/.claude-a"));
    let codex_x = listed("codex", "pool-x", Some("/home/u/.codex-x"));
    let mixed = [claude_a, codex_x.clone()];
    let codex_with_a = [
        codex_x,
        listed("codex", "pool-a", Some("/home/u/.claude-a")),
    ];
    let mut ledger = Ledger::new();
    let line = request_line("w-1", "claude");
    let granted = decide_and_apply(&mut ledger, &line, T1, &mixed);
    let expected = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0001","agent":"claude","#,
        r#""pool":"pool-a","pool_sha256":null,"profile":"/home/u/.claude-a","#,
        r#""at":"2026-12-08T05:00:00Z","as_of":null}"#,
    );
    assert_eq!(granted, expected);
    let close = close_line("g-0001", Outcome::Held);
    let closed = decide_and_apply(&mut ledger, &close, T2, &mixed);
    let expected = concat!(
        r#"{"protocol":1,"type":"closed","grant":"g-0001","#,
        r#""at":"2026-12-08T05:10:00Z"}"#,
    );
    assert_eq!(closed, expected);
    let named = request_for_session("w-1", "codex", Name::of("s-1"));
    let line = named.render();
    let expected = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0002","agent":"codex","#,
        r#""pool":"pool-x","pool_sha256":null,"profile":"/home/u/.codex-x","#,
        r#""at":"2026-12-08T05:20:00Z","as_of":null}"#,
    );
    for pools in [&mixed, &codex_with_a] {
        let asked = ledger.decide(line.as_bytes(), ts(T3), pools);
        assert_eq!(asked.line(), expected, "{pools:?}");
    }
}

#[test]
fn a_session_on_the_default_login_stays_there() {
    let pools = [listed("claude", "pool-a", Some("/home/u/.claude-a"))];
    let named = request_for_session("w-1", "claude", Name::of("s-1"));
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
    let granted = decide_and_apply(&mut ledger, &named.render(), T3, &pools);
    let expected = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0002","agent":"claude","#,
        r#""pool":null,"pool_sha256":null,"profile":null,"#,
        r#""at":"2026-12-08T05:20:00Z","as_of":null}"#,
    );
    assert_eq!(granted, expected);
    let close = close_line("g-0002", Outcome::Held);
    let closed = decide_and_apply(&mut ledger, &close, T3 + 60, &pools);
    let expected = concat!(
        r#"{"protocol":1,"type":"closed","grant":"g-0002","#,
        r#""at":"2026-12-08T05:21:00Z"}"#,
    );
    assert_eq!(closed, expected);
    let plain = request_line("w-2", "claude");
    let asked = ledger.decide(plain.as_bytes(), ts(T3 + 120), &pools);
    let expected = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-2","grant":"g-0003","agent":"claude","#,
        r#""pool":"pool-a","pool_sha256":null,"profile":"/home/u/.claude-a","#,
        r#""at":"2026-12-08T05:22:00Z","as_of":null}"#,
    );
    assert_eq!(asked.line(), expected);
    let other = request_for_session("w-2", "claude", Name::of("s-1"));
    let line = other.render();
    let asked = ledger.decide(line.as_bytes(), ts(T3 + 120), &pools);
    let expected = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-2","grant":"g-0003","agent":"claude","#,
        r#""pool":null,"pool_sha256":null,"profile":null,"#,
        r#""at":"2026-12-08T05:22:00Z","as_of":null}"#,
    );
    assert_eq!(asked.line(), expected);
}
