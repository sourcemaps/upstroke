#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

#[test]
fn state_rebuilt_from_records_is_the_state_that_wrote_them() {
    let pools = [listed("claude", "pool-a", Some("/home/u/.claude-a"))];
    let mut live = Ledger::new();
    let mut history = Vec::new();
    let line = request_line("w-1", "claude");
    let granted = step_and_replay(&mut live, &mut history, &line, T1, &pools);
    let grant = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0001","agent":"claude","#,
        r#""pool":"pool-a","pool_sha256":null,"profile":"/home/u/.claude-a","#,
        r#""at":"2026-12-08T05:00:00Z","as_of":null}"#,
    );
    assert_eq!(granted, grant);
    let repeated = step_and_replay(&mut live, &mut history, &line, T1 + 60, &pools);
    assert_eq!(repeated, grant);
    let differs = request_with("w-1", "review", "claude", "claude-opus", None, None);
    let line = differs.render();
    let denied = step_and_replay(&mut live, &mut history, &line, T1 + 120, &pools);
    let expected = concat!(
        r#"{"protocol":1,"type":"deny","work":"w-1","reason":"work-open","#,
        r#""at":"2026-12-08T05:02:00Z","as_of":null}"#,
    );
    assert_eq!(denied, expected);
    let version = r#"{"protocol":2,"type":"request"}"#;
    let refused = step_and_replay(&mut live, &mut history, version, T1 + 180, &pools);
    let expected = concat!(
        r#"{"protocol":1,"type":"deny","work":null,"reason":"unsupported-version","#,
        r#""at":"2026-12-08T05:03:00Z","as_of":null}"#,
    );
    assert_eq!(refused, expected);
    let close = close_line("g-0001", limited(Some(T3)));
    let closed = step_and_replay(&mut live, &mut history, &close, T2, &pools);
    let closed_line = concat!(
        r#"{"protocol":1,"type":"closed","grant":"g-0001","#,
        r#""at":"2026-12-08T05:10:00Z"}"#,
    );
    assert_eq!(closed, closed_line);
    let replayed = Ledger::replay(&history).expect("the history replays");
    let busy = request_line("w-2", "claude");
    let held = replayed.decide(busy.as_bytes(), ts(T2 + 60), &pools);
    let expected = concat!(
        r#"{"protocol":1,"type":"wait","work":"w-2","until":"2026-12-08T05:20:00Z","#,
        r#""reason":"pools-busy","at":"2026-12-08T05:11:00Z","as_of":null}"#,
    );
    assert_eq!(held.line(), expected);
    let repeated = step_and_replay(&mut live, &mut history, &close, T2 + 120, &pools);
    assert_eq!(repeated, closed_line);
    let otherwise = close_line("g-0001", Outcome::Held);
    let denied = step_and_replay(&mut live, &mut history, &otherwise, T2 + 180, &pools);
    let expected = concat!(
        r#"{"protocol":1,"type":"deny","work":null,"reason":"closed-otherwise","#,
        r#""at":"2026-12-08T05:13:00Z","as_of":null}"#,
    );
    assert_eq!(denied, expected);
    let never = close_line("g-9999", Outcome::Held);
    let denied = step_and_replay(&mut live, &mut history, &never, T2 + 240, &pools);
    let expected = concat!(
        r#"{"protocol":1,"type":"deny","work":null,"reason":"unknown-grant","#,
        r#""at":"2026-12-08T05:14:00Z","as_of":null}"#,
    );
    assert_eq!(denied, expected);
    let waited = step_and_replay(&mut live, &mut history, &busy, T2 + 300, &pools);
    let expected = concat!(
        r#"{"protocol":1,"type":"wait","work":"w-2","until":"2026-12-08T05:20:00Z","#,
        r#""reason":"pools-busy","at":"2026-12-08T05:15:00Z","as_of":null}"#,
    );
    assert_eq!(waited, expected);
    let granted = step_and_replay(&mut live, &mut history, &busy, T3, &pools);
    let expected = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-2","grant":"g-0002","agent":"claude","#,
        r#""pool":"pool-a","pool_sha256":null,"profile":"/home/u/.claude-a","#,
        r#""at":"2026-12-08T05:20:00Z","as_of":null}"#,
    );
    assert_eq!(granted, expected);
    assert_eq!(Ledger::replay(&history), Ok(live));
}

#[test]
fn waits_denies_and_refusals_change_nothing() {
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
    let line = request_line("w-2", "claude");
    let granted = decide_and_apply(&mut ledger, &line, T1, &pools);
    let expected = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-2","grant":"g-0002","agent":"claude","#,
        r#""pool":"pool-a","pool_sha256":null,"profile":"/home/u/.claude-a","#,
        r#""at":"2026-12-08T05:00:00Z","as_of":null}"#,
    );
    assert_eq!(granted, expected);
    let close = close_line("g-0002", limited(Some(T3)));
    let closed = decide_and_apply(&mut ledger, &close, T2, &pools);
    let expected = concat!(
        r#"{"protocol":1,"type":"closed","grant":"g-0002","#,
        r#""at":"2026-12-08T05:10:00Z"}"#,
    );
    assert_eq!(closed, expected);
    let before = ledger.clone();
    let busy = request_line("w-3", "claude");
    let waited = ledger.decide(busy.as_bytes(), ts(T2), &pools);
    let expected = concat!(
        r#"{"protocol":1,"type":"wait","work":"w-3","until":"2026-12-08T05:20:00Z","#,
        r#""reason":"pools-busy","at":"2026-12-08T05:10:00Z","as_of":null}"#,
    );
    assert_eq!(waited.line(), expected);
    let differs = request_with("w-1", "review", "claude", "claude-opus", None, None);
    let line = differs.render();
    let denied = ledger.decide(line.as_bytes(), ts(T2), &pools);
    let expected = concat!(
        r#"{"protocol":1,"type":"deny","work":"w-1","reason":"work-open","#,
        r#""at":"2026-12-08T05:10:00Z","as_of":null}"#,
    );
    assert_eq!(denied.line(), expected);
    let otherwise = close_line("g-0002", Outcome::Held);
    let close_denied = ledger.decide(otherwise.as_bytes(), ts(T2), &pools);
    let expected = concat!(
        r#"{"protocol":1,"type":"deny","work":null,"reason":"closed-otherwise","#,
        r#""at":"2026-12-08T05:10:00Z","as_of":null}"#,
    );
    assert_eq!(close_denied.line(), expected);
    let version = r#"{"protocol":2,"type":"request"}"#;
    let refused = ledger.decide(version.as_bytes(), ts(T2), &pools);
    let expected = concat!(
        r#"{"protocol":1,"type":"deny","work":null,"reason":"unsupported-version","#,
        r#""at":"2026-12-08T05:10:00Z","as_of":null}"#,
    );
    assert_eq!(refused.line(), expected);
    for record in [waited, denied, close_denied, refused] {
        let line = record.line();
        assert_eq!(ledger.apply(&record), Ok(()), "{line}");
        assert_eq!(ledger, before, "{line}");
    }
    let granted = ledger.decide(busy.as_bytes(), ts(T3), &pools);
    let expected = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-3","grant":"g-0003","agent":"claude","#,
        r#""pool":"pool-a","pool_sha256":null,"profile":"/home/u/.claude-a","#,
        r#""at":"2026-12-08T05:20:00Z","as_of":null}"#,
    );
    assert_eq!(granted.line(), expected);
}

#[test]
fn an_exact_repeat_applies_and_changes_nothing() {
    let pools = [listed("claude", "pool-a", Some("/home/u/.claude-a"))];
    let mut ledger = Ledger::new();
    let line = request_line("w-1", "claude");
    let granted = ledger.decide(line.as_bytes(), ts(T1), &pools);
    let expected = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0001","agent":"claude","#,
        r#""pool":"pool-a","pool_sha256":null,"profile":"/home/u/.claude-a","#,
        r#""at":"2026-12-08T05:00:00Z","as_of":null}"#,
    );
    assert_eq!(granted.line(), expected);
    assert_eq!(ledger.apply(&granted), Ok(()));
    let before_open = ledger.clone();
    let repeated = ledger.decide(line.as_bytes(), ts(T2), &pools);
    assert_eq!(repeated, granted);
    assert_eq!(repeated.line(), expected);
    assert_eq!(ledger.apply(&repeated), Ok(()));
    assert_eq!(ledger, before_open);
    let close = close_line("g-0001", Outcome::Held);
    let closed = ledger.decide(close.as_bytes(), ts(T2), &pools);
    let expected = concat!(
        r#"{"protocol":1,"type":"closed","grant":"g-0001","#,
        r#""at":"2026-12-08T05:10:00Z"}"#,
    );
    assert_eq!(closed.line(), expected);
    assert_eq!(ledger.apply(&closed), Ok(()));
    let before_closed = ledger.clone();
    let repeated = ledger.decide(close.as_bytes(), ts(T3), &pools);
    assert_eq!(repeated, closed);
    assert_eq!(repeated.line(), expected);
    assert_eq!(ledger.apply(&repeated), Ok(()));
    assert_eq!(ledger, before_closed);
}

#[test]
fn a_grant_decided_before_a_limit_cannot_follow_it() {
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
    let second = request_line("w-2", "claude");
    let stale_g2 = ledger.decide(second.as_bytes(), ts(T1), &pools);
    let expected = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-2","grant":"g-0002","agent":"claude","#,
        r#""pool":"pool-a","pool_sha256":null,"profile":"/home/u/.claude-a","#,
        r#""at":"2026-12-08T05:00:00Z","as_of":null}"#,
    );
    assert_eq!(stale_g2.line(), expected);
    let mut unlimited = ledger.clone();
    assert_eq!(unlimited.apply(&stale_g2), Ok(()));
    let close = close_line("g-0001", limited(Some(T3)));
    let closed = decide_and_apply(&mut ledger, &close, T2, &pools);
    let expected = concat!(
        r#"{"protocol":1,"type":"closed","grant":"g-0001","#,
        r#""at":"2026-12-08T05:10:00Z"}"#,
    );
    assert_eq!(closed, expected);
    let before = ledger.clone();
    assert_eq!(ledger.apply(&stale_g2), Err(Unfollowed));
    assert_eq!(ledger, before);
    let waited = ledger.decide(second.as_bytes(), ts(T2), &pools);
    let expected = concat!(
        r#"{"protocol":1,"type":"wait","work":"w-2","until":"2026-12-08T05:20:00Z","#,
        r#""reason":"pools-busy","at":"2026-12-08T05:10:00Z","as_of":null}"#,
    );
    assert_eq!(waited.line(), expected);
}

#[test]
fn a_grant_record_the_ledger_could_not_write_is_refused() {
    let pool_a = listed("claude", "pool-a", Some("/home/u/.claude-a"));
    let pool_b = listed("claude", "pool-b", Some("/home/u/.claude-b"));
    let pools = [pool_a.clone(), pool_b.clone()];
    let b_first = [pool_b.clone(), pool_a.clone()];
    let named = request_for_session("w-1", "claude", Name::of("s-1"));
    let plain = request("w-2", "claude");
    let mut live = Ledger::new();
    let mut history: Vec<Record> = Vec::new();
    let ahead = grant_record(&plain, grant_of("w-2", "g-0002", "claude", None, T1));
    assert_unfollowed(&mut live, &history, &ahead);
    let line = named.render();
    let granted = step_and_replay(&mut live, &mut history, &line, T1, &pools);
    let expected = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0001","agent":"claude","#,
        r#""pool":"pool-a","pool_sha256":null,"profile":"/home/u/.claude-a","#,
        r#""at":"2026-12-08T05:00:00Z","as_of":null}"#,
    );
    assert_eq!(granted, expected);
    let kept = grant_of("w-1", "g-0001", "claude", Some(pool_a.binding.clone()), T1);
    let opened = grant_record(&named, kept.clone());
    assert_eq!(history.last(), Some(&opened));
    let review = request_with(
        "w-1",
        "review",
        "claude",
        "claude-opus",
        None,
        Some(Name::of("s-1")),
    );
    let second = grant_of("w-1", "g-0002", "claude", Some(pool_a.binding.clone()), T1);
    let later = Grant {
        at: ts(T2),
        ..kept.clone()
    };
    let open_work = [
        grant_record(&review, kept),
        grant_record(&review, second),
        grant_record(&named, later),
    ];
    for record in &open_work {
        assert_unfollowed(&mut live, &history, record);
    }
    let plain_line = plain.render();
    let fresh = live.decide(plain_line.as_bytes(), ts(T1), &[]);
    let expected = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-2","grant":"g-0002","agent":"claude","#,
        r#""pool":null,"pool_sha256":null,"profile":null,"#,
        r#""at":"2026-12-08T05:00:00Z","as_of":null}"#,
    );
    assert_eq!(fresh.line(), expected);
    let base = grant_of("w-2", "g-0002", "claude", None, T1);
    assert_eq!(fresh, grant_record(&plain, base.clone()));
    let reused = Grant {
        grant: tok("g-0001"),
        ..base.clone()
    };
    let skipped = Grant {
        grant: tok("g-0003"),
        ..base.clone()
    };
    let other_work = Grant {
        work: tok("w-3"),
        ..base.clone()
    };
    let dated = Grant {
        as_of: Some(ts(T1)),
        ..base
    };
    for grant in [reused, skipped, other_work] {
        assert_unfollowed(&mut live, &history, &grant_record(&plain, grant));
    }
    let dated_record = grant_record(&plain, dated);
    let mut dated_live = live.clone();
    dated_live
        .apply(&dated_record)
        .expect("a dated grant applies");
    let mut dated_history = history.clone();
    dated_history.push(dated_record);
    assert_eq!(Ledger::replay(&dated_history), Ok(dated_live));
    let close = close_line("g-0001", Outcome::Held);
    let closed = step_and_replay(&mut live, &mut history, &close, T2, &pools);
    let expected = concat!(
        r#"{"protocol":1,"type":"closed","grant":"g-0001","#,
        r#""at":"2026-12-08T05:10:00Z"}"#,
    );
    assert_eq!(closed, expected);
    let moved = request_for_session("w-2", "claude", Name::of("s-1"));
    let moved_line = moved.render();
    let placed = live.decide(moved_line.as_bytes(), ts(T3), &b_first);
    let expected = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-2","grant":"g-0002","agent":"claude","#,
        r#""pool":"pool-a","pool_sha256":null,"profile":"/home/u/.claude-a","#,
        r#""at":"2026-12-08T05:20:00Z","as_of":null}"#,
    );
    assert_eq!(placed.line(), expected);
    let on_a = grant_of("w-2", "g-0002", "claude", Some(pool_a.binding.clone()), T3);
    assert_eq!(placed, grant_record(&moved, on_a.clone()));
    let other_profile = listed("claude", "pool-a", Some("/home/u/.claude-other"));
    let places = [
        Some(pool_b.binding.clone()),
        Some(other_profile.binding),
        None,
    ];
    for binding in places {
        let grant = Grant {
            binding,
            ..on_a.clone()
        };
        assert_unfollowed(&mut live, &history, &grant_record(&moved, grant));
    }
    let unseen = request_for_session("w-1", "claude", Name::of("s-2"));
    let on_b = grant_of("w-1", "g-0002", "claude", Some(pool_b.binding.clone()), T3);
    assert_unfollowed(&mut live, &history, &grant_record(&unseen, on_b));
    let unpooled = request_for_session("w-3", "claude", Name::of("s-3"));
    let line = unpooled.render();
    let granted = step_and_replay(&mut live, &mut history, &line, T3, &[]);
    let expected = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-3","grant":"g-0002","agent":"claude","#,
        r#""pool":null,"pool_sha256":null,"profile":null,"#,
        r#""at":"2026-12-08T05:20:00Z","as_of":null}"#,
    );
    assert_eq!(granted, expected);
    let onto_pool = request_for_session("w-4", "claude", Name::of("s-3"));
    let pooled = grant_of("w-4", "g-0003", "claude", Some(pool_a.binding.clone()), T3);
    assert_unfollowed(&mut live, &history, &grant_record(&onto_pool, pooled));
}

#[test]
fn a_closed_record_the_ledger_could_not_write_is_refused() {
    let mut live = Ledger::new();
    let mut history = Vec::new();
    let first = request_line("w-1", "claude");
    let granted = step_and_replay(&mut live, &mut history, &first, T1, &[]);
    let expected = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0001","agent":"claude","#,
        r#""pool":null,"pool_sha256":null,"profile":null,"#,
        r#""at":"2026-12-08T05:00:00Z","as_of":null}"#,
    );
    assert_eq!(granted, expected);
    let second = request_line("w-2", "claude");
    let granted = step_and_replay(&mut live, &mut history, &second, T1, &[]);
    let expected = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-2","grant":"g-0002","agent":"claude","#,
        r#""pool":null,"pool_sha256":null,"profile":null,"#,
        r#""at":"2026-12-08T05:00:00Z","as_of":null}"#,
    );
    assert_eq!(granted, expected);
    let kept = close_of("g-0001", limited(Some(T3)), UsdMicros::new(1_250_000));
    let line = kept.render();
    let closed = step_and_replay(&mut live, &mut history, &line, T2, &[]);
    let expected = concat!(
        r#"{"protocol":1,"type":"closed","grant":"g-0001","#,
        r#""at":"2026-12-08T05:10:00Z"}"#,
    );
    assert_eq!(closed, expected);
    let kept_record = closed_record(kept.clone(), "g-0001", T2);
    assert_eq!(history.last(), Some(&kept_record));
    let never_given = close_of("g-0003", Outcome::Held, None);
    let still_open = close_of("g-0002", Outcome::Held, None);
    let other_outcome = close_of("g-0001", Outcome::Held, UsdMicros::new(1_250_000));
    let other_cost = close_of("g-0001", limited(Some(T3)), None);
    let later_reset = close_of(
        "g-0001",
        limited(Some(T3 + 3_600)),
        UsdMicros::new(1_250_000),
    );
    let no_reset = close_of("g-0001", limited(None), UsdMicros::new(1_250_000));
    let other_tokens = close_full(
        "g-0001",
        limited(Some(T3)),
        UsdMicros::new(1_250_000),
        TokenUsage::new(TokenCount::new(1), None, None, None, None),
        None,
    );
    let other_session = close_full(
        "g-0001",
        limited(Some(T3)),
        UsdMicros::new(1_250_000),
        None,
        Some(Name::of("s-other")),
    );
    let refused = [
        closed_record(never_given, "g-0003", T3),
        closed_record(kept.clone(), "g-0001", T3),
        closed_record(other_outcome, "g-0001", T2),
        closed_record(other_cost, "g-0001", T2),
        closed_record(later_reset, "g-0001", T2),
        closed_record(no_reset, "g-0001", T2),
        closed_record(other_tokens, "g-0001", T2),
        closed_record(other_session, "g-0001", T2),
        closed_record(still_open, "g-0001", T3),
        closed_record(kept, "g-0002", T2),
    ];
    for record in &refused {
        assert_unfollowed(&mut live, &history, record);
    }
}

#[test]
fn apply_grant_enforces_path_b_candidate_unbound_agent_and_session_invariants() {
    let claude_a = listed("claude", "pool-a", Some("/home/u/.claude-a"));
    let codex_x = listed("codex", "pool-x", Some("/home/u/.codex-x"));
    let pools = [claude_a.clone(), codex_x.clone()];

    let mut live = Ledger::new();
    let mut history = Vec::new();
    let _ = step_and_replay(
        &mut live,
        &mut history,
        &request_line("w-bound", "claude"),
        T1,
        &pools,
    );
    let close_bound = close_full(
        "g-0001",
        Outcome::Held,
        None,
        None,
        Some(Name::of("s-bound")),
    );
    let _ = step_and_replay(&mut live, &mut history, &close_bound.render(), T2, &pools);

    let _ = step_and_replay(
        &mut live,
        &mut history,
        &request_line("w-unbound", "claude"),
        T1,
        &[],
    );
    let close_unbound = close_full(
        "g-0002",
        Outcome::Held,
        None,
        None,
        Some(Name::of("s-unbound")),
    );
    let _ = step_and_replay(&mut live, &mut history, &close_unbound.render(), T2, &[]);

    let open_multi = request_candidates(
        "w-open",
        &[("claude", "claude-opus"), ("codex", "gpt-5")],
        None,
    );
    let _ = step_and_replay(&mut live, &mut history, &open_multi.render(), T2, &pools);

    let fresh_multi = request_candidates(
        "w-next",
        &[("claude", "claude-opus"), ("codex", "gpt-5")],
        None,
    );
    for binding in [Some(claude_a.binding.clone()), None] {
        let unknown_agent = grant_of("w-next", "g-0004", "copilot", binding, T3);
        assert_unfollowed(
            &mut live,
            &history,
            &grant_record(&fresh_multi, unknown_agent),
        );
    }

    let unbound_second = grant_of("w-next", "g-0004", "codex", None, T3);
    assert_unfollowed(
        &mut live,
        &history,
        &grant_record(&fresh_multi, unbound_second),
    );

    let mut ok_unbound_first = live.clone();
    let unbound_first = grant_of("w-next", "g-0004", "claude", None, T3);
    assert_eq!(
        ok_unbound_first.apply(&grant_record(&fresh_multi, unbound_first)),
        Ok(())
    );
    let mut ok_bound_second = live.clone();
    let bound_second = grant_of(
        "w-next",
        "g-0004",
        "codex",
        Some(codex_x.binding.clone()),
        T3,
    );
    assert_eq!(
        ok_bound_second.apply(&grant_record(&fresh_multi, bound_second)),
        Ok(())
    );

    let reordered_open = request_candidates(
        "w-open",
        &[("codex", "gpt-5"), ("claude", "claude-opus")],
        None,
    );
    let kept_open_grant = grant_of(
        "w-open",
        "g-0003",
        "claude",
        Some(claude_a.binding.clone()),
        T2,
    );
    let wrong_open_agent = grant_of(
        "w-open",
        "g-0003",
        "codex",
        Some(claude_a.binding.clone()),
        T2,
    );
    assert_unfollowed(
        &mut live,
        &history,
        &grant_record(&reordered_open, kept_open_grant),
    );
    assert_unfollowed(
        &mut live,
        &history,
        &grant_record(&open_multi, wrong_open_agent),
    );

    let codex_on_bound = request_for_session("w-next", "codex", Name::of("s-bound"));
    for binding in [Some(codex_x.binding.clone()), None] {
        let mismatch = grant_of("w-next", "g-0004", "codex", binding, T3);
        assert_unfollowed(
            &mut live,
            &history,
            &grant_record(&codex_on_bound, mismatch),
        );
    }

    let codex_on_unbound = request_for_session("w-next", "codex", Name::of("s-unbound"));
    for binding in [None, Some(codex_x.binding)] {
        let mismatch = grant_of("w-next", "g-0004", "codex", binding, T3);
        assert_unfollowed(
            &mut live,
            &history,
            &grant_record(&codex_on_unbound, mismatch),
        );
    }

    let claude_on_bound = request_for_session("w-next", "claude", Name::of("s-bound"));
    let wrong_grant_agent = grant_of(
        "w-next",
        "g-0004",
        "codex",
        Some(claude_a.binding.clone()),
        T3,
    );
    assert_unfollowed(
        &mut live,
        &history,
        &grant_record(&claude_on_bound, wrong_grant_agent),
    );
    let mismatched_req_and_grant = grant_of(
        "w-next",
        "g-0004",
        "claude",
        Some(claude_a.binding.clone()),
        T3,
    );
    assert_unfollowed(
        &mut live,
        &history,
        &grant_record(&codex_on_bound, mismatched_req_and_grant),
    );

    let far = T1 + 10 * 365 * 86_400;
    let mut evicted = Ledger::new();
    let _ = decide_and_apply(&mut evicted, &request_line("w-1", "claude"), T1, &pools);
    let _ = decide_and_apply(
        &mut evicted,
        &close_line("g-0001", limited(Some(far))),
        T2,
        &pools,
    );
    for seq in 2..=4_097_u64 {
        open_unbound(&mut evicted, seq, T3);
        close_held(&mut evicted, seq, T3);
    }
    let post_eviction_req = request("w-post", "claude");
    let post_eviction_grant = grant_of("w-post", "g-4098", "claude", Some(claude_a.binding), T3);
    let before = evicted.clone();
    assert_eq!(
        evicted.apply(&grant_record(&post_eviction_req, post_eviction_grant)),
        Err(Unfollowed)
    );
    assert_eq!(evicted, before);
}
