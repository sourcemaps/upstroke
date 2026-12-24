#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

#[test]
fn holds_and_sessions_follow_the_granted_agent_not_the_first_candidate() {
    let claude_a = listed("claude", "pool-a", Some("/home/u/.claude-a"));
    let codex_x = listed("codex", "pool-x", Some("/home/u/.codex-x"));
    let claude_x = listed("claude", "pool-x", Some("/home/u/.claude-x"));
    let codex_y = listed("codex", "pool-y", Some("/home/u/.codex-y"));
    let pools = [claude_a.clone(), codex_x.clone()];
    let claude_reset = T1 + 3_600;
    let codex_reset = T1 + 7_200;

    let mut ledger = Ledger::new();
    let g1_line = request_line("w-1", "claude");
    let granted = decide_and_apply(&mut ledger, &g1_line, T1, &pools);
    let expected_g1 = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0001","agent":"claude","#,
        r#""pool":"pool-a","pool_sha256":null,"profile":"/home/u/.claude-a","#,
        r#""at":"2026-12-08T05:00:00Z","as_of":null}"#,
    );
    assert_eq!(granted, expected_g1);
    let _ = decide_and_apply(
        &mut ledger,
        &close_line("g-0001", limited(Some(claude_reset))),
        T2,
        &pools,
    );

    let multi = request_candidates(
        "w-2",
        &[("claude", "claude-opus"), ("codex", "gpt-5")],
        None,
    );
    let granted = decide_and_apply(&mut ledger, &multi.render(), T2, &pools);
    let expected_g2 = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-2","grant":"g-0002","agent":"codex","#,
        r#""pool":"pool-x","pool_sha256":null,"profile":"/home/u/.codex-x","#,
        r#""at":"2026-12-08T05:10:00Z","as_of":null}"#,
    );
    assert_eq!(granted, expected_g2);

    let close_g2 = close_full(
        "g-0002",
        limited(Some(codex_reset)),
        None,
        None,
        Some(Name::of("s-codex")),
    );
    let _ = decide_and_apply(&mut ledger, &close_g2.render(), T2 + 60, &pools);

    let codex_wait = ledger.decide(
        request_line("w-3", "codex").as_bytes(),
        ts(claude_reset),
        std::slice::from_ref(&codex_x),
    );
    let expected_codex_wait = concat!(
        r#"{"protocol":1,"type":"wait","work":"w-3","until":"2026-12-08T07:00:00Z","#,
        r#""reason":"pools-busy","at":"2026-12-08T06:00:00Z","as_of":null}"#,
    );
    assert_eq!(codex_wait.line(), expected_codex_wait);

    let claude_same_pool_name = ledger.decide(
        request_line("w-3", "claude").as_bytes(),
        ts(claude_reset),
        std::slice::from_ref(&claude_x),
    );
    let expected_claude_x = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-3","grant":"g-0003","agent":"claude","#,
        r#""pool":"pool-x","pool_sha256":null,"profile":"/home/u/.claude-x","#,
        r#""at":"2026-12-08T06:00:00Z","as_of":null}"#,
    );
    assert_eq!(claude_same_pool_name.line(), expected_claude_x);

    let claude_free = ledger.decide(
        request_line("w-3", "claude").as_bytes(),
        ts(claude_reset),
        std::slice::from_ref(&claude_a),
    );
    let expected_claude_a = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-3","grant":"g-0003","agent":"claude","#,
        r#""pool":"pool-a","pool_sha256":null,"profile":"/home/u/.claude-a","#,
        r#""at":"2026-12-08T06:00:00Z","as_of":null}"#,
    );
    assert_eq!(claude_free.line(), expected_claude_a);

    let multi_w3 = request_candidates(
        "w-3",
        &[("claude", "claude-opus"), ("codex", "gpt-5")],
        None,
    );
    let held_codex_grant = grant_of(
        "w-3",
        "g-0003",
        "codex",
        Some(codex_x.binding.clone()),
        claude_reset,
    );
    let before = ledger.clone();
    assert_eq!(
        ledger.apply(&grant_record(&multi_w3, held_codex_grant)),
        Err(Unfollowed)
    );
    assert_eq!(ledger, before);

    let wrong_agent = request_for_session("w-4", "claude", Name::of("s-codex"));
    let denied = ledger.decide(
        wrong_agent.render().as_bytes(),
        ts(codex_reset),
        &[claude_a, claude_x.clone()],
    );
    let expected_mismatch = concat!(
        r#"{"protocol":1,"type":"deny","work":"w-4","reason":"session-agent-mismatch","#,
        r#""at":"2026-12-08T07:00:00Z","as_of":null}"#,
    );
    assert_eq!(denied.line(), expected_mismatch);

    let right_agent = request_for_session("w-4", "codex", Name::of("s-codex"));
    let y_first = [codex_y, codex_x.clone()];
    let busy = ledger.decide(right_agent.render().as_bytes(), ts(claude_reset), &y_first);
    let expected_session_busy = concat!(
        r#"{"protocol":1,"type":"wait","work":"w-4","until":"2026-12-08T07:00:00Z","#,
        r#""reason":"session-pool-busy","at":"2026-12-08T06:00:00Z","as_of":null}"#,
    );
    assert_eq!(busy.line(), expected_session_busy);

    let resumed = ledger.decide(right_agent.render().as_bytes(), ts(codex_reset), &y_first);
    let expected_resumed = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-4","grant":"g-0003","agent":"codex","#,
        r#""pool":"pool-x","pool_sha256":null,"profile":"/home/u/.codex-x","#,
        r#""at":"2026-12-08T07:00:00Z","as_of":null}"#,
    );
    assert_eq!(resumed.line(), expected_resumed);
    assert_eq!(ledger.apply(&resumed), Ok(()));

    let shared_name_pools = [claude_x, codex_x];
    let mut control = Ledger::new();
    let _ = decide_and_apply(
        &mut control,
        &request_line("w-1", "claude"),
        T1,
        &shared_name_pools,
    );
    let _ = decide_and_apply(
        &mut control,
        &close_line("g-0001", limited(Some(T3))),
        T2,
        &shared_name_pools,
    );
    let failover_req = request_candidates(
        "w-2",
        &[("claude", "claude-opus"), ("codex", "gpt-5")],
        None,
    );
    let decided = control.decide(failover_req.render().as_bytes(), ts(T2), &shared_name_pools);
    let expected_control = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-2","grant":"g-0002","agent":"codex","#,
        r#""pool":"pool-x","pool_sha256":null,"profile":"/home/u/.codex-x","#,
        r#""at":"2026-12-08T05:10:00Z","as_of":null}"#,
    );
    assert_eq!(decided.line(), expected_control);
    assert_eq!(control.apply(&decided), Ok(()));
}

#[test]
fn multi_candidate_failover_does_not_block_resuming_earlier_agent_session() {
    let claude_a = listed("claude", "pool-a", Some("/home/u/.claude-a"));
    let claude_b = listed("claude", "pool-b", Some("/home/u/.claude-b"));
    let codex_x = listed("codex", "pool-x", Some("/home/u/.codex-x"));
    let codex_y = listed("codex", "pool-y", Some("/home/u/.codex-y"));
    let failover_pools = [claude_a.clone(), codex_x.clone()];
    let resume_pools = [claude_b, claude_a, codex_y, codex_x];

    for close_session in [None, Some(Name::of("s-1"))] {
        let mut ledger = Ledger::new();
        let multi = request_candidates(
            "w-1",
            &[("claude", "claude-opus"), ("codex", "gpt-5")],
            None,
        );
        let multi_line = multi.render();
        let g1 = decide_and_apply(&mut ledger, &multi_line, T1, &failover_pools[..1]);
        let expected_g1 = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0001","agent":"claude","#,
            r#""pool":"pool-a","pool_sha256":null,"profile":"/home/u/.claude-a","#,
            r#""at":"2026-12-08T05:00:00Z","as_of":null}"#,
        );
        assert_eq!(g1, expected_g1);

        let close_g1 = close_full(
            "g-0001",
            limited(Some(T3)),
            None,
            None,
            close_session.clone(),
        );
        let _ = decide_and_apply(&mut ledger, &close_g1.render(), T2, &failover_pools);

        let g2 = decide_and_apply(&mut ledger, &multi_line, T2 + 60, &failover_pools);
        let expected_g2 = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0002","agent":"codex","#,
            r#""pool":"pool-x","pool_sha256":null,"profile":"/home/u/.codex-x","#,
            r#""at":"2026-12-08T05:11:00Z","as_of":null}"#,
        );
        assert_eq!(g2, expected_g2);
        let _ = decide_and_apply(
            &mut ledger,
            &close_line("g-0002", Outcome::NotHeld),
            T2 + 120,
            &failover_pools,
        );

        let resume_claude = request_for_session("w-1", "claude", Name::of("s-1"));
        let busy = ledger.decide(
            resume_claude.render().as_bytes(),
            ts(T2 + 180),
            &resume_pools,
        );
        let expected_busy = concat!(
            r#"{"protocol":1,"type":"wait","work":"w-1","until":"2026-12-08T05:20:00Z","#,
            r#""reason":"session-pool-busy","at":"2026-12-08T05:13:00Z","as_of":null}"#,
        );
        assert_eq!(busy.line(), expected_busy);

        let resumed = ledger.decide(resume_claude.render().as_bytes(), ts(T3), &resume_pools);
        let expected_resumed = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0003","agent":"claude","#,
            r#""pool":"pool-a","pool_sha256":null,"profile":"/home/u/.claude-a","#,
            r#""at":"2026-12-08T05:20:00Z","as_of":null}"#,
        );
        assert_eq!(resumed.line(), expected_resumed);
        let mut applied = ledger.clone();
        assert_eq!(applied.apply(&resumed), Ok(()));

        if close_session.is_none() {
            let resume_codex = request_for_session("w-1", "codex", Name::of("s-codex-1"));
            let codex_placed =
                ledger.decide(resume_codex.render().as_bytes(), ts(T3), &resume_pools);
            let expected_codex = concat!(
                r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0003","agent":"codex","#,
                r#""pool":"pool-x","pool_sha256":null,"profile":"/home/u/.codex-x","#,
                r#""at":"2026-12-08T05:20:00Z","as_of":null}"#,
            );
            assert_eq!(codex_placed.line(), expected_codex);
        }
    }
}

#[test]
fn codex_and_copilot_tie_on_breadth_so_warmth_then_candidate_order_decide() {
    let pools = [
        listed("codex", "pool-x", None),
        listed("copilot", "pool-c", None),
    ];
    let codex = ("codex", "gpt-6.3-astra");
    let copilot = ("copilot", "gpt-5-mini");
    for [first, second] in [[codex, copilot], [copilot, codex]] {
        let ask = request_candidates("ask", &[first, second], None).render();
        let assert_winner = |ledger: &Ledger, now, (agent, _): (&str, &str)| {
            let line = ledger.decide(ask.as_bytes(), ts(now), &pools).line();
            assert!(line.contains(r#""type":"grant""#), "{line}");
            assert!(line.contains(&format!(r#""agent":"{agent}""#)), "{line}");
        };
        let mut ledger = Ledger::new();
        assert_winner(&ledger, T1, first);
        let seed = request_candidates("seed", &[second], None).render();
        let _ = decide_and_apply(&mut ledger, &seed, T1, &pools);
        assert_winner(&ledger, T1 + 1, second);
        assert_winner(&ledger, T2, first);
    }
}

#[test]
fn multi_candidate_placement_uses_caller_order_and_fails_over_when_held() {
    // Both synthetic agents have the same capability breadth.
    let claude_a = listed("claude", "pool-a", Some("/home/u/.claude-a"));
    let claude_b = listed("claude", "pool-b", Some("/home/u/.claude-b"));
    let other_x = listed("other", "pool-x", Some("/home/u/.other-x"));
    let claude_first_pools = [claude_a.clone(), other_x.clone()];
    let other_first_pools = [other_x.clone(), claude_a.clone()];

    let claude_other = request_candidates(
        "w-1",
        &[("claude", "claude-opus"), ("other", "model-x")],
        None,
    );
    let other_claude = request_candidates(
        "w-1",
        &[("other", "model-x"), ("claude", "claude-opus")],
        None,
    );
    let expected_claude = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0001","agent":"claude","#,
        r#""pool":"pool-a","pool_sha256":null,"profile":"/home/u/.claude-a","#,
        r#""at":"2026-12-08T05:00:00Z","as_of":null}"#,
    );
    let expected_other = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0001","agent":"other","#,
        r#""pool":"pool-x","pool_sha256":null,"profile":"/home/u/.other-x","#,
        r#""at":"2026-12-08T05:00:00Z","as_of":null}"#,
    );
    let empty = Ledger::new();
    for pools in [&claude_first_pools, &other_first_pools] {
        assert_eq!(
            empty
                .decide(claude_other.render().as_bytes(), ts(T1), pools)
                .line(),
            expected_claude,
            "{pools:?}"
        );
        assert_eq!(
            empty
                .decide(other_claude.render().as_bytes(), ts(T1), pools)
                .line(),
            expected_other,
            "{pools:?}"
        );
    }

    let all_pools = [claude_a.clone(), claude_b, other_x.clone()];
    let earlier = T1 + 3_600;
    let mid = T1 + 5_400;
    let later = T1 + 7_200;
    let mut ledger = Ledger::new();
    let _ = decide_and_apply(&mut ledger, &claude_other.render(), T1, &all_pools);
    let _ = decide_and_apply(
        &mut ledger,
        &close_line("g-0001", limited(Some(later))),
        T2,
        &all_pools,
    );

    let w2 = request_candidates(
        "w-2",
        &[("claude", "claude-opus"), ("other", "model-x")],
        None,
    );
    let g2 = decide_and_apply(&mut ledger, &w2.render(), T2, &all_pools);
    let expected_g2 = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-2","grant":"g-0002","agent":"claude","#,
        r#""pool":"pool-b","pool_sha256":null,"profile":"/home/u/.claude-b","#,
        r#""at":"2026-12-08T05:10:00Z","as_of":null}"#,
    );
    assert_eq!(g2, expected_g2);
    let _ = decide_and_apply(
        &mut ledger,
        &close_line("g-0002", limited(Some(mid))),
        T2 + 60,
        &all_pools,
    );

    let w3 = request_candidates(
        "w-3",
        &[("claude", "claude-opus"), ("other", "model-x")],
        None,
    );
    let g3 = decide_and_apply(&mut ledger, &w3.render(), T2 + 60, &all_pools);
    let expected_g3 = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-3","grant":"g-0003","agent":"other","#,
        r#""pool":"pool-x","pool_sha256":null,"profile":"/home/u/.other-x","#,
        r#""at":"2026-12-08T05:11:00Z","as_of":null}"#,
    );
    assert_eq!(g3, expected_g3);
    let _ = decide_and_apply(
        &mut ledger,
        &close_line("g-0003", limited(Some(earlier))),
        T2 + 120,
        &all_pools,
    );

    let expected_wait = concat!(
        r#"{"protocol":1,"type":"wait","work":"w-4","until":"2026-12-08T06:00:00Z","#,
        r#""reason":"pools-busy","at":"2026-12-08T05:20:00Z","as_of":null}"#,
    );
    let w4_ab = request_candidates(
        "w-4",
        &[("claude", "claude-opus"), ("other", "model-x")],
        None,
    );
    let w4_ba = request_candidates(
        "w-4",
        &[("other", "model-x"), ("claude", "claude-opus")],
        None,
    );
    for req in [&w4_ab, &w4_ba] {
        let waited = ledger.decide(req.render().as_bytes(), ts(T3), &all_pools);
        assert_eq!(waited.line(), expected_wait);
    }

    let two_pools = [claude_a, other_x];
    let mut reverse = Ledger::new();
    let _ = decide_and_apply(&mut reverse, &request_line("w-1", "claude"), T1, &two_pools);
    let _ = decide_and_apply(
        &mut reverse,
        &close_line("g-0001", limited(Some(earlier))),
        T2,
        &two_pools,
    );
    let _ = decide_and_apply(&mut reverse, &request_line("w-2", "other"), T1, &two_pools);
    let _ = decide_and_apply(
        &mut reverse,
        &close_line("g-0002", limited(Some(later))),
        T2,
        &two_pools,
    );
    for req in [&w4_ab, &w4_ba] {
        let waited = reverse.decide(req.render().as_bytes(), ts(T3), &two_pools);
        assert_eq!(waited.line(), expected_wait);
    }
}

#[test]
fn an_antigravity_digest_of_an_unlisted_model_does_not_outrank_codex() {
    let pools = [
        listed("codex", "pool-x", None),
        listed("antigravity", "pool-g", None),
    ];
    let digest = Name::from_sha256(&Name::of("claude-opus-5-6").sha256()).expect("a digest");
    let candidates = Candidates::new(vec![
        Candidate {
            agent: tok("codex"),
            model: Name::of("gpt-6-astra"),
        },
        Candidate {
            agent: tok("antigravity"),
            model: digest,
        },
    ])
    .expect("two candidates");
    let asked =
        Request::new(tok("w-1"), tok("build"), candidates, None, None).expect("a listed request");

    let granted = Ledger::new().decide(asked.render().as_bytes(), ts(T1), &pools);
    let expected_codex = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0001","agent":"codex","#,
        r#""pool":"pool-x","pool_sha256":null,"profile":null,"#,
        r#""at":"2026-12-08T05:00:00Z","as_of":null}"#,
    );
    assert_eq!(granted.line(), expected_codex);
}

#[test]
fn any_listed_pool_blocks_unbound_fallback_on_unlisted_candidates() {
    let claude_a = listed("claude", "pool-a", Some("/home/u/.claude-a"));
    let codex_x = listed("codex", "pool-x", Some("/home/u/.codex-x"));
    let claude_only = [claude_a.clone()];
    let claude_and_codex = [claude_a, codex_x];

    let mut ledger = Ledger::new();
    let _ = decide_and_apply(
        &mut ledger,
        &request_line("w-1", "claude"),
        T1,
        &claude_only,
    );
    let _ = decide_and_apply(
        &mut ledger,
        &close_line("g-0001", limited(Some(T3))),
        T2,
        &claude_only,
    );

    let expected_wait = concat!(
        r#"{"protocol":1,"type":"wait","work":"w-2","until":"2026-12-08T05:20:00Z","#,
        r#""reason":"pools-busy","at":"2026-12-08T05:10:00Z","as_of":null}"#,
    );
    let claude_unlisted = request_candidates(
        "w-2",
        &[("claude", "claude-opus"), ("unlisted", "model-u")],
        None,
    );
    let unlisted_claude = request_candidates(
        "w-2",
        &[("unlisted", "model-u"), ("claude", "claude-opus")],
        None,
    );
    for req in [&claude_unlisted, &unlisted_claude] {
        let waited = ledger.decide(req.render().as_bytes(), ts(T2), &claude_only);
        assert_eq!(waited.line(), expected_wait);
    }

    let unlisted_claude_codex = request_candidates(
        "w-2",
        &[
            ("unlisted", "model-u"),
            ("claude", "claude-opus"),
            ("codex", "gpt-5"),
        ],
        None,
    );
    let granted_codex = ledger.decide(
        unlisted_claude_codex.render().as_bytes(),
        ts(T2),
        &claude_and_codex,
    );
    let expected_codex = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-2","grant":"g-0002","agent":"codex","#,
        r#""pool":"pool-x","pool_sha256":null,"profile":"/home/u/.codex-x","#,
        r#""at":"2026-12-08T05:10:00Z","as_of":null}"#,
    );
    assert_eq!(granted_codex.line(), expected_codex);

    let granted_claude = ledger.decide(unlisted_claude.render().as_bytes(), ts(T3), &claude_only);
    let expected_claude = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-2","grant":"g-0002","agent":"claude","#,
        r#""pool":"pool-a","pool_sha256":null,"profile":"/home/u/.claude-a","#,
        r#""at":"2026-12-08T05:20:00Z","as_of":null}"#,
    );
    assert_eq!(granted_claude.line(), expected_claude);

    let two_unlisted = request_candidates(
        "w-2",
        &[("unlisted-a", "model-a"), ("unlisted-b", "model-b")],
        None,
    );
    let unbound = ledger.decide(two_unlisted.render().as_bytes(), ts(T3), &claude_only);
    let expected_unbound = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-2","grant":"g-0002","agent":"unlisted-a","#,
        r#""pool":null,"pool_sha256":null,"profile":null,"#,
        r#""at":"2026-12-08T05:20:00Z","as_of":null}"#,
    );
    assert_eq!(unbound.line(), expected_unbound);
}
