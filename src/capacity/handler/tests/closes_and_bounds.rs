#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

#[test]
fn the_ledger_keeps_4096_closed_grants() {
    let evict = [listed("claude-code", "p-evict", None)];
    let mut ledger = Ledger::new();
    let keep = request_line("w-keep", "claude");
    let granted = decide_and_apply(&mut ledger, &keep, T1, &evict);
    let expected = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-keep","grant":"g-0001","agent":"claude","#,
        r#""pool":null,"pool_sha256":null,"profile":null,"#,
        r#""at":"2026-12-08T05:00:00Z","as_of":null}"#,
    );
    assert_eq!(granted, expected);
    let named = request_for_session("w-evict", "claude-code", Name::of("s-evict"));
    let granted = decide_and_apply(&mut ledger, &named.render(), T1, &evict);
    let expected = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-evict","grant":"g-0002","#,
        r#""agent":"claude-code","pool":"p-evict","pool_sha256":null,"profile":null,"#,
        r#""at":"2026-12-08T05:00:00Z","as_of":null}"#,
    );
    assert_eq!(granted, expected);
    let far = T1 + 10 * 365 * 86_400;
    let evicted = close_line("g-0002", limited(Some(far)));
    let closed = decide_and_apply(&mut ledger, &evicted, T2, &evict);
    let expected = concat!(
        r#"{"protocol":1,"type":"closed","grant":"g-0002","#,
        r#""at":"2026-12-08T05:10:00Z"}"#,
    );
    assert_eq!(closed, expected);
    let kept = close_line("g-0001", Outcome::Held);
    let closed = decide_and_apply(&mut ledger, &kept, T2 + 60, &evict);
    let kept_line = concat!(
        r#"{"protocol":1,"type":"closed","grant":"g-0001","#,
        r#""at":"2026-12-08T05:11:00Z"}"#,
    );
    assert_eq!(closed, kept_line);
    for seq in 3..=4_097 {
        open_unbound(&mut ledger, seq, T3);
        close_held(&mut ledger, seq, T3);
    }
    let denied = ledger.decide(evicted.as_bytes(), ts(T3), &evict);
    let expected = concat!(
        r#"{"protocol":1,"type":"deny","work":null,"reason":"unknown-grant","#,
        r#""at":"2026-12-08T05:20:00Z","as_of":null}"#,
    );
    assert_eq!(denied.line(), expected);
    let repeated = ledger.decide(kept.as_bytes(), ts(T3), &evict);
    assert_eq!(repeated.line(), kept_line);
    let line = request_line("w-new", "claude");
    let asked = ledger.decide(line.as_bytes(), ts(T3), &evict);
    let expected = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-new","grant":"g-4098","agent":"claude","#,
        r#""pool":null,"pool_sha256":null,"profile":null,"#,
        r#""at":"2026-12-08T05:20:00Z","as_of":null}"#,
    );
    assert_eq!(asked.line(), expected);
    let line = request_line("w-after", "claude-code");
    let asked = ledger.decide(line.as_bytes(), ts(T3), &evict);
    let expected = concat!(
        r#"{"protocol":1,"type":"wait","work":"w-after","until":"2036-12-05T05:00:00Z","#,
        r#""reason":"pools-busy","at":"2026-12-08T05:20:00Z","as_of":null}"#,
    );
    assert_eq!(asked.line(), expected);
    let pools = [
        listed("claude-code", "p-other", None),
        listed("claude-code", "p-evict", None),
    ];
    let again = request_for_session("w-session", "claude-code", Name::of("s-evict"));
    let line = again.render();
    let asked = ledger.decide(line.as_bytes(), ts(T3), &pools);
    let expected = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-session","grant":"g-4098","#,
        r#""agent":"claude-code","pool":"p-other","pool_sha256":null,"profile":null,"#,
        r#""at":"2026-12-08T05:20:00Z","as_of":null}"#,
    );
    assert_eq!(asked.line(), expected);
}

#[test]
fn a_full_ledger_denies_a_new_work() {
    let pools = [listed("claude-code", "pool-a", None)];
    let mut ledger = Ledger::new();
    for seq in 1..=4_096 {
        open_unbound(&mut ledger, seq, T1);
    }
    let line = request_line("w-full", "claude");
    let denied = ledger.decide(line.as_bytes(), ts(T2), &pools);
    let expected = concat!(
        r#"{"protocol":1,"type":"deny","work":"w-full","reason":"grants-full","#,
        r#""at":"2026-12-08T05:10:00Z","as_of":null}"#,
    );
    assert_eq!(denied.line(), expected);
    let repeat = request_line("w-4096", "claude");
    let repeated = ledger.decide(repeat.as_bytes(), ts(T2), &pools);
    let expected = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-4096","grant":"g-4096","agent":"claude","#,
        r#""pool":null,"pool_sha256":null,"profile":null,"#,
        r#""at":"2026-12-08T05:00:00Z","as_of":null}"#,
    );
    assert_eq!(repeated.line(), expected);
    let grant = Grant {
        work: tok("w-full"),
        grant: tok("g-4097"),
        agent: tok("claude"),
        binding: None,
        at: ts(T2),
        as_of: None,
    };
    let record = Record::Asked {
        request: request("w-full", "claude"),
        answer: Answer::Grant(grant),
    };
    let before = ledger.clone();
    assert_eq!(ledger.apply(&record), Err(Unfollowed));
    assert_eq!(ledger, before);
    let close = close_line("g-0001", Outcome::Held);
    let closed = decide_and_apply(&mut ledger, &close, T2, &pools);
    let expected = concat!(
        r#"{"protocol":1,"type":"closed","grant":"g-0001","#,
        r#""at":"2026-12-08T05:10:00Z"}"#,
    );
    assert_eq!(closed, expected);
    let granted = ledger.decide(line.as_bytes(), ts(T2), &pools);
    let expected = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-full","grant":"g-4097","agent":"claude","#,
        r#""pool":null,"pool_sha256":null,"profile":null,"#,
        r#""at":"2026-12-08T05:10:00Z","as_of":null}"#,
    );
    assert_eq!(granted.line(), expected);
    let busy = request_for_session("w-busy", "claude-code", Name::of("s-busy"));
    let granted = decide_and_apply(&mut ledger, &busy.render(), T2, &pools);
    let expected = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-busy","grant":"g-4097","#,
        r#""agent":"claude-code","pool":"pool-a","pool_sha256":null,"profile":null,"#,
        r#""at":"2026-12-08T05:10:00Z","as_of":null}"#,
    );
    assert_eq!(granted, expected);
    let far = T1 + 10 * 365 * 86_400;
    let close = close_line("g-4097", limited(Some(far)));
    let closed = decide_and_apply(&mut ledger, &close, T2, &pools);
    let expected = concat!(
        r#"{"protocol":1,"type":"closed","grant":"g-4097","#,
        r#""at":"2026-12-08T05:10:00Z"}"#,
    );
    assert_eq!(closed, expected);
    let plain = request("w-next", "claude-code");
    let named = request_for_session("w-next", "claude-code", Name::of("s-busy"));
    let plain_line = plain.render();
    let named_line = named.render();
    let waited = ledger.decide(plain_line.as_bytes(), ts(T3), &pools);
    let expected = concat!(
        r#"{"protocol":1,"type":"wait","work":"w-next","until":"2036-12-05T05:00:00Z","#,
        r#""reason":"pools-busy","at":"2026-12-08T05:20:00Z","as_of":null}"#,
    );
    assert_eq!(waited.line(), expected);
    let waited = ledger.decide(named_line.as_bytes(), ts(T3), &pools);
    let expected = concat!(
        r#"{"protocol":1,"type":"wait","work":"w-next","until":"2036-12-05T05:00:00Z","#,
        r#""reason":"session-pool-busy","at":"2026-12-08T05:20:00Z","as_of":null}"#,
    );
    assert_eq!(waited.line(), expected);
    open_unbound(&mut ledger, 4_098, T3);
    let expected = concat!(
        r#"{"protocol":1,"type":"deny","work":"w-next","reason":"grants-full","#,
        r#""at":"2026-12-08T05:20:00Z","as_of":null}"#,
    );
    for line in [plain_line, named_line] {
        let denied = ledger.decide(line.as_bytes(), ts(T3), &pools);
        assert_eq!(denied.line(), expected, "{line}");
    }
}

#[test]
fn a_repeated_close_is_answered_with_the_first_closed() {
    let mut ledger = Ledger::new();
    let line = request_line("w-1", "claude");
    let granted = decide_and_apply(&mut ledger, &line, T1, &[]);
    let expected = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0001","agent":"claude","#,
        r#""pool":null,"pool_sha256":null,"profile":null,"#,
        r#""at":"2026-12-08T05:00:00Z","as_of":null}"#,
    );
    assert_eq!(granted, expected);
    let close = close_of("g-0001", limited(Some(T3)), UsdMicros::new(1_250_000));
    let close = close.render();
    let closed = decide_and_apply(&mut ledger, &close, T1, &[]);
    let expected = concat!(
        r#"{"protocol":1,"type":"closed","grant":"g-0001","#,
        r#""at":"2026-12-08T05:00:00Z"}"#,
    );
    assert_eq!(closed, expected);
    let repeated = ledger.decide(close.as_bytes(), ts(T2), &[]);
    assert_eq!(repeated.line(), expected);
}

#[test]
fn a_close_that_differs_is_closed_otherwise_and_changes_nothing() {
    let mut ledger = Ledger::new();
    let line = request_line("w-1", "claude");
    let granted = decide_and_apply(&mut ledger, &line, T1, &[]);
    let expected = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0001","agent":"claude","#,
        r#""pool":null,"pool_sha256":null,"profile":null,"#,
        r#""at":"2026-12-08T05:00:00Z","as_of":null}"#,
    );
    assert_eq!(granted, expected);
    let first = close_of("g-0001", limited(Some(T3)), None);
    let close = first.render();
    let closed = decide_and_apply(&mut ledger, &close, T2, &[]);
    let expected = concat!(
        r#"{"protocol":1,"type":"closed","grant":"g-0001","#,
        r#""at":"2026-12-08T05:10:00Z"}"#,
    );
    assert_eq!(closed, expected);
    let sample_tokens =
        TokenUsage::new(TokenCount::new(100), TokenCount::new(50), None, None, None);
    let other_tokens = TokenUsage::new(TokenCount::new(100), TokenCount::new(51), None, None, None);
    let differing = [
        close_of("g-0001", Outcome::Held, None),
        close_of("g-0001", limited(Some(T3)), UsdMicros::new(0)),
        close_of("g-0001", limited(Some(T3 + 3_600)), None),
        close_of("g-0001", limited(None), None),
        close_full("g-0001", limited(Some(T3)), None, sample_tokens, None),
        close_full(
            "g-0001",
            limited(Some(T3)),
            None,
            None,
            Some(Name::of("s-1")),
        ),
    ];
    let before = ledger.clone();
    let expected = concat!(
        r#"{"protocol":1,"type":"deny","work":null,"reason":"closed-otherwise","#,
        r#""at":"2026-12-08T05:20:00Z","as_of":null}"#,
    );
    for differs in differing {
        let line = differs.render();
        let record = ledger.decide(line.as_bytes(), ts(T3), &[]);
        assert_eq!(record.line(), expected, "{line}");
        assert_eq!(ledger.apply(&record), Ok(()), "{line}");
        assert_eq!(ledger, before, "{line}");
    }

    let mut rich_ledger = Ledger::new();
    let _ = decide_and_apply(&mut rich_ledger, &line, T1, &[]);
    let rich_close = close_full(
        "g-0001",
        Outcome::Held,
        None,
        sample_tokens,
        Some(Name::of("s-1")),
    );
    let rich_line = rich_close.render();
    let rich_closed = decide_and_apply(&mut rich_ledger, &rich_line, T2, &[]);
    assert_eq!(rich_closed, closed);
    let repeated = rich_ledger.decide(rich_line.as_bytes(), ts(T3), &[]);
    assert_eq!(repeated.line(), closed);
    let rich_before = rich_ledger.clone();
    let rich_differing = [
        close_full("g-0001", Outcome::Held, None, None, Some(Name::of("s-1"))),
        close_full(
            "g-0001",
            Outcome::Held,
            None,
            other_tokens,
            Some(Name::of("s-1")),
        ),
        close_full("g-0001", Outcome::Held, None, sample_tokens, None),
        close_full(
            "g-0001",
            Outcome::Held,
            None,
            sample_tokens,
            Some(Name::of("s-2")),
        ),
    ];
    for differs in rich_differing {
        let line = differs.render();
        let record = rich_ledger.decide(line.as_bytes(), ts(T3), &[]);
        assert_eq!(record.line(), expected, "{line}");
        assert_eq!(rich_ledger.apply(&record), Ok(()), "{line}");
        assert_eq!(rich_ledger, rich_before, "{line}");
    }
}

#[test]
fn a_close_of_a_grant_never_given_is_unknown_grant() {
    let close = close_line("g-9999", Outcome::Held);
    let unknown = concat!(
        r#"{"protocol":1,"type":"deny","work":null,"reason":"unknown-grant","#,
        r#""at":"2026-12-08T05:20:00Z","as_of":null}"#,
    );
    let empty = Ledger::new();
    let denied = empty.decide(close.as_bytes(), ts(T3), &[]);
    assert_eq!(denied.line(), unknown);
    let mut ledger = Ledger::new();
    let line = request_line("w-1", "claude");
    let granted = decide_and_apply(&mut ledger, &line, T1, &[]);
    let expected = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0001","agent":"claude","#,
        r#""pool":null,"pool_sha256":null,"profile":null,"#,
        r#""at":"2026-12-08T05:00:00Z","as_of":null}"#,
    );
    assert_eq!(granted, expected);
    let line = request_line("w-2", "claude");
    let granted = decide_and_apply(&mut ledger, &line, T1, &[]);
    let expected = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-2","grant":"g-0002","agent":"claude","#,
        r#""pool":null,"pool_sha256":null,"profile":null,"#,
        r#""at":"2026-12-08T05:00:00Z","as_of":null}"#,
    );
    assert_eq!(granted, expected);
    let first = close_line("g-0001", Outcome::Held);
    let closed = decide_and_apply(&mut ledger, &first, T2, &[]);
    let expected = concat!(
        r#"{"protocol":1,"type":"closed","grant":"g-0001","#,
        r#""at":"2026-12-08T05:10:00Z"}"#,
    );
    assert_eq!(closed, expected);
    let denied = ledger.decide(close.as_bytes(), ts(T3), &[]);
    assert_eq!(denied.line(), unknown);
}

#[test]
fn a_closes_deny_names_no_work() {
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
    let differs = close_line("g-0001", Outcome::NotHeld);
    let never_given = close_line("g-9999", Outcome::Held);
    let otherwise = concat!(
        r#"{"protocol":1,"type":"deny","work":null,"reason":"closed-otherwise","#,
        r#""at":"2026-12-08T05:20:00Z","as_of":null}"#,
    );
    let unknown = concat!(
        r#"{"protocol":1,"type":"deny","work":null,"reason":"unknown-grant","#,
        r#""at":"2026-12-08T05:20:00Z","as_of":null}"#,
    );
    let denies = [
        (differs, "closed-otherwise", otherwise),
        (never_given, "unknown-grant", unknown),
    ];
    for (close, reason, expected) in denies {
        let record = ledger.decide(close.as_bytes(), ts(T3), &[]);
        let line = record.line();
        assert!(line.contains(r#""work":null"#), "{line}");
        assert_eq!(line, expected);
        let deny = CloseDeny {
            reason: tok(reason),
            at: ts(T3),
            as_of: None,
        };
        let parsed = parse_close_answer(line.as_bytes());
        assert_eq!(parsed, Ok(CloseAnswer::Deny(deny)), "{line}");
    }
}

pub(super) fn run_grant_ids_count_every_grant_given() {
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

pub(super) fn run_a_repeated_request_is_answered_with_the_same_grant() {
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

pub(super) fn run_a_request_that_differs_for_an_open_work_is_work_open() {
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

pub(super) fn run_a_closed_work_may_ask_again() {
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

pub(super) fn run_no_decision_depends_on_a_grants_age() {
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
