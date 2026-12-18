#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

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
    for seq in 2..=4_097 {
        open_unbound(&mut ledger, seq, at);
    }
    let line = request_line("run-01m9:next", "claude");
    let full = decide_and_apply(&mut ledger, &line, at, &pools);
    in_section("grants-full deny", &full);
    let read = parse_answer(full.as_bytes());
    assert!(read.is_ok(), "grants-full deny: {read:?}");
}
