#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

#[test]
fn close_session_pins_cross_work_resume_and_refuses_other_agents() {
    let pool_a = listed("claude", "pool-a", Some("/home/u/.claude-a"));
    let pool_b = listed("claude", "pool-b", Some("/home/u/.claude-b"));
    let codex_x = listed("codex", "pool-x", Some("/home/u/.codex-x"));
    let a_first = [pool_a.clone(), pool_b.clone()];
    let b_first = [pool_b, pool_a];
    let codex_pools = [codex_x.clone()];

    let text_session = Name::of("s-created");
    let digest_session = Name::from_sha256(&text_session.sha256()).expect("a session digest");

    let expected_mismatch = concat!(
        r#"{"protocol":1,"type":"deny","work":"w-2","reason":"session-agent-mismatch","#,
        r#""at":"2026-12-08T05:20:00Z","as_of":null}"#,
    );
    let expected_bound_pin = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-2","grant":"g-0002","agent":"claude","#,
        r#""pool":"pool-a","pool_sha256":null,"profile":"/home/u/.claude-a","#,
        r#""at":"2026-12-08T05:20:00Z","as_of":null}"#,
    );

    for outcome in [
        Outcome::Held,
        Outcome::NotHeld,
        Outcome::Limited { resets_at: None },
        Outcome::Unknown,
    ] {
        for closed_session in [&text_session, &digest_session] {
            let mut ledger = Ledger::new();
            let _ = decide_and_apply(&mut ledger, &request_line("w-1", "claude"), T1, &a_first);
            let close = close_full("g-0001", outcome, None, None, Some(closed_session.clone()));
            let _ = decide_and_apply(&mut ledger, &close.render(), T2, &a_first);

            for resumed_session in [&text_session, &digest_session] {
                let claude_resume = request_for_session("w-2", "claude", resumed_session.clone());
                let asked = ledger.decide(claude_resume.render().as_bytes(), ts(T3), &b_first);
                assert_eq!(asked.line(), expected_bound_pin, "{outcome:?}");
                let mut check = ledger.clone();
                assert_eq!(check.apply(&asked), Ok(()), "{outcome:?}");

                let codex_resume = request_for_session("w-2", "codex", resumed_session.clone());
                for pools in [codex_pools.as_slice(), &[]] {
                    let denied = ledger.decide(codex_resume.render().as_bytes(), ts(T3), pools);
                    assert_eq!(denied.line(), expected_mismatch, "{outcome:?}");
                }
            }
        }
    }

    let expected_unbound_pin = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-2","grant":"g-0002","agent":"claude","#,
        r#""pool":null,"pool_sha256":null,"profile":null,"#,
        r#""at":"2026-12-08T05:20:00Z","as_of":null}"#,
    );
    let mut unbound_ledger = Ledger::new();
    let granted = decide_and_apply(&mut unbound_ledger, &request_line("w-1", "claude"), T1, &[]);
    let expected_unbound_g1 = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0001","agent":"claude","#,
        r#""pool":null,"pool_sha256":null,"profile":null,"#,
        r#""at":"2026-12-08T05:00:00Z","as_of":null}"#,
    );
    assert_eq!(granted, expected_unbound_g1);
    let close = close_full(
        "g-0001",
        Outcome::Held,
        None,
        None,
        Some(text_session.clone()),
    );
    let _ = decide_and_apply(&mut unbound_ledger, &close.render(), T2, &[]);

    for resumed_session in [&text_session, &digest_session] {
        let claude_resume = request_for_session("w-2", "claude", resumed_session.clone());
        let asked = unbound_ledger.decide(claude_resume.render().as_bytes(), ts(T3), &a_first);
        assert_eq!(asked.line(), expected_unbound_pin);
        let mut check = unbound_ledger.clone();
        assert_eq!(check.apply(&asked), Ok(()));

        let codex_resume = request_for_session("w-2", "codex", resumed_session.clone());
        for pools in [codex_pools.as_slice(), &[]] {
            let denied = unbound_ledger.decide(codex_resume.render().as_bytes(), ts(T3), pools);
            assert_eq!(denied.line(), expected_mismatch);
        }

        for binding in [None, Some(codex_x.binding.clone())] {
            let forged = grant_of("w-2", "g-0002", "codex", binding, T3);
            let before = unbound_ledger.clone();
            assert_eq!(
                unbound_ledger.apply(&grant_record(&codex_resume, forged)),
                Err(Unfollowed)
            );
            assert_eq!(unbound_ledger, before);
        }
    }
}

#[test]
fn conflicting_close_sessions_across_agents_fail_closed() {
    let claude_a = listed("claude", "pool-a", Some("/home/u/.claude-a"));
    let codex_x = listed("codex", "pool-x", Some("/home/u/.codex-x"));
    let pools = [claude_a.clone(), codex_x.clone()];
    let conflict_text = Name::of("s-conflict");
    let conflict_digest = Name::from_sha256(&conflict_text.sha256()).expect("a conflict digest");
    let expected_mismatch = concat!(
        r#"{"protocol":1,"type":"deny","work":"w-3","reason":"session-agent-mismatch","#,
        r#""at":"2026-12-08T05:20:00Z","as_of":null}"#,
    );

    for (setup_pools, claude_binding, codex_binding) in [
        (
            pools.as_slice(),
            Some(claude_a.binding.clone()),
            Some(codex_x.binding.clone()),
        ),
        (&[], None, None),
    ] {
        let mut ledger = Ledger::new();
        let _ = decide_and_apply(&mut ledger, &request_line("w-1", "claude"), T1, setup_pools);
        let close_1 = close_full(
            "g-0001",
            Outcome::Held,
            None,
            None,
            Some(conflict_text.clone()),
        );
        let _ = decide_and_apply(&mut ledger, &close_1.render(), T2, setup_pools);

        let _ = decide_and_apply(&mut ledger, &request_line("w-2", "codex"), T1, setup_pools);
        let close_2 = close_full(
            "g-0002",
            Outcome::Held,
            None,
            None,
            Some(conflict_text.clone()),
        );
        let _ = decide_and_apply(&mut ledger, &close_2.render(), T2 + 60, setup_pools);

        for session in [&conflict_text, &conflict_digest] {
            for agent in ["claude", "codex", "copilot"] {
                let req = request_for_session("w-3", agent, session.clone());
                let denied = ledger.decide(req.render().as_bytes(), ts(T3), &pools);
                assert_eq!(denied.line(), expected_mismatch, "{agent}");
            }
        }

        let claude_req = request_for_session("w-3", "claude", conflict_text.clone());
        let codex_req = request_for_session("w-3", "codex", conflict_text.clone());
        for (req, agent, binding) in [
            (&claude_req, "claude", claude_binding),
            (&claude_req, "claude", None),
            (&codex_req, "codex", codex_binding),
            (&codex_req, "codex", None),
        ] {
            let forged = grant_of("w-3", "g-0003", agent, binding, T3);
            let before = ledger.clone();
            assert_eq!(
                ledger.apply(&grant_record(req, forged)),
                Err(Unfollowed),
                "{agent}"
            );
            assert_eq!(ledger, before);
        }
    }
}

#[test]
fn latest_same_agent_grant_wins_a_shared_session() {
    let pool_a = listed("claude", "pool-a", Some("/home/u/.claude-a"));
    let pool_b = listed("claude", "pool-b", Some("/home/u/.claude-b"));
    let a_first = [pool_a.clone(), pool_b.clone()];
    let b_only = [pool_b];

    for close_first_then_second in [true, false] {
        let mut ledger = Ledger::new();
        let _ = decide_and_apply(&mut ledger, &request_line("w-1", "claude"), T1, &a_first);
        let _ = decide_and_apply(&mut ledger, &request_line("w-2", "claude"), T1, &b_only);
        let close_1 = close_full(
            "g-0001",
            Outcome::Held,
            None,
            None,
            Some(Name::of("s-shared")),
        );
        let close_2 = close_full(
            "g-0002",
            Outcome::Held,
            None,
            None,
            Some(Name::of("s-shared")),
        );
        if close_first_then_second {
            let _ = decide_and_apply(&mut ledger, &close_1.render(), T2, &a_first);
            let _ = decide_and_apply(&mut ledger, &close_2.render(), T2 + 60, &a_first);
        } else {
            let _ = decide_and_apply(&mut ledger, &close_2.render(), T2, &a_first);
            let _ = decide_and_apply(&mut ledger, &close_1.render(), T2 + 60, &a_first);
        }

        let resume = request_for_session("w-3", "claude", Name::of("s-shared"));
        let decided = ledger.decide(resume.render().as_bytes(), ts(T3), &a_first);
        let expected_b = concat!(
            r#"{"protocol":1,"type":"grant","work":"w-3","grant":"g-0003","agent":"claude","#,
            r#""pool":"pool-b","pool_sha256":null,"profile":"/home/u/.claude-b","#,
            r#""at":"2026-12-08T05:20:00Z","as_of":null}"#,
        );
        assert_eq!(decided.line(), expected_b, "{close_first_then_second}");

        let wrong_pool = grant_of("w-3", "g-0003", "claude", Some(pool_a.binding.clone()), T3);
        let before = ledger.clone();
        assert_eq!(
            ledger.apply(&grant_record(&resume, wrong_pool)),
            Err(Unfollowed),
            "{close_first_then_second}"
        );
        assert_eq!(ledger, before);
        assert_eq!(ledger.apply(&decided), Ok(()));
    }

    let mut open_wins = Ledger::new();
    let _ = decide_and_apply(&mut open_wins, &request_line("w-1", "claude"), T1, &a_first);
    let open_req = request_for_session("w-2", "claude", Name::of("s-open"));
    let _ = decide_and_apply(&mut open_wins, &open_req.render(), T1, &b_only);
    let close_1 = close_full(
        "g-0001",
        Outcome::Held,
        None,
        None,
        Some(Name::of("s-open")),
    );
    let _ = decide_and_apply(&mut open_wins, &close_1.render(), T2, &a_first);

    let resume_open = request_for_session("w-3", "claude", Name::of("s-open"));
    let decided = open_wins.decide(resume_open.render().as_bytes(), ts(T3), &a_first);
    let expected_open_b = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-3","grant":"g-0003","agent":"claude","#,
        r#""pool":"pool-b","pool_sha256":null,"profile":"/home/u/.claude-b","#,
        r#""at":"2026-12-08T05:20:00Z","as_of":null}"#,
    );
    assert_eq!(decided.line(), expected_open_b);

    let only_open = request_for_session("w-4", "claude", Name::of("s-only-open"));
    let _ = decide_and_apply(&mut open_wins, &only_open.render(), T2, &a_first);
    let codex_on_open = request_for_session("w-5", "codex", Name::of("s-only-open"));
    let denied = open_wins.decide(codex_on_open.render().as_bytes(), ts(T3), &[]);
    let expected_mismatch = concat!(
        r#"{"protocol":1,"type":"deny","work":"w-5","reason":"session-agent-mismatch","#,
        r#""at":"2026-12-08T05:20:00Z","as_of":null}"#,
    );
    assert_eq!(denied.line(), expected_mismatch);
    let before = open_wins.clone();
    assert_eq!(
        open_wins.apply(&grant_record(
            &codex_on_open,
            grant_of("w-5", "g-0004", "codex", None, T3),
        )),
        Err(Unfollowed)
    );
    assert_eq!(open_wins, before);
}

#[test]
fn close_reported_session_outranks_work_fallback_for_same_agent() {
    let pool_a = listed("claude", "pool-a", Some("/home/u/.claude-a"));
    let pool_b = listed("claude", "pool-b", Some("/home/u/.claude-b"));
    let a_first = [pool_a.clone(), pool_b.clone()];
    let b_first = [pool_b.clone(), pool_a.clone()];
    let b_only = &b_first[..1];

    let mut ledger_a = Ledger::new();
    let _ = decide_and_apply(&mut ledger_a, &request_line("w-1", "claude"), T1, &a_first);
    let close_1 = close_full("g-0001", Outcome::Held, None, None, Some(Name::of("s-1")));
    let _ = decide_and_apply(&mut ledger_a, &close_1.render(), T2, &a_first);
    let _ = decide_and_apply(&mut ledger_a, &request_line("w-1", "claude"), T2, b_only);
    let _ = decide_and_apply(
        &mut ledger_a,
        &close_line("g-0002", Outcome::Held),
        T2 + 60,
        &b_first,
    );
    let resume_s1 = request_for_session("w-1", "claude", Name::of("s-1"));
    let decided_a = ledger_a.decide(resume_s1.render().as_bytes(), ts(T3), &b_first);
    let expected_a = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0003","agent":"claude","#,
        r#""pool":"pool-a","pool_sha256":null,"profile":"/home/u/.claude-a","#,
        r#""at":"2026-12-08T05:20:00Z","as_of":null}"#,
    );
    assert_eq!(decided_a.line(), expected_a);
    let before_a = ledger_a.clone();
    assert_eq!(
        ledger_a.apply(&grant_record(
            &resume_s1,
            grant_of("w-1", "g-0003", "claude", Some(pool_b.binding), T3),
        )),
        Err(Unfollowed)
    );
    assert_eq!(ledger_a, before_a);

    let mut ledger_b = Ledger::new();
    let _ = decide_and_apply(&mut ledger_b, &request_line("w-1", "claude"), T1, &a_first);
    let _ = decide_and_apply(
        &mut ledger_b,
        &close_line("g-0001", Outcome::Held),
        T2,
        &a_first,
    );
    let _ = decide_and_apply(&mut ledger_b, &request_line("w-2", "claude"), T2, b_only);
    let close_2 = close_full("g-0002", Outcome::Held, None, None, Some(Name::of("s-2")));
    let _ = decide_and_apply(&mut ledger_b, &close_2.render(), T2 + 60, &b_first);
    let resume_s2 = request_for_session("w-1", "claude", Name::of("s-2"));
    let decided_b = ledger_b.decide(resume_s2.render().as_bytes(), ts(T3), &a_first);
    let expected_b = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-1","grant":"g-0003","agent":"claude","#,
        r#""pool":"pool-b","pool_sha256":null,"profile":"/home/u/.claude-b","#,
        r#""at":"2026-12-08T05:20:00Z","as_of":null}"#,
    );
    assert_eq!(decided_b.line(), expected_b);
    let before_b = ledger_b.clone();
    assert_eq!(
        ledger_b.apply(&grant_record(
            &resume_s2,
            grant_of("w-1", "g-0003", "claude", Some(pool_a.binding), T3),
        )),
        Err(Unfollowed)
    );
    assert_eq!(ledger_b, before_b);
}

#[test]
fn a_grant_with_both_request_and_close_sessions_pins_both() {
    let pool_a = listed("claude", "pool-a", Some("/home/u/.claude-a"));
    let pool_b = listed("claude", "pool-b", Some("/home/u/.claude-b"));
    let codex_x = listed("codex", "pool-x", Some("/home/u/.codex-x"));
    let a_first = [pool_a.clone(), pool_b.clone()];
    let b_first = [pool_b.clone(), pool_a];
    let codex_pools = [codex_x.clone()];

    let mut ledger = Ledger::new();
    let req = request_for_session("w-1", "claude", Name::of("s-1"));
    let _ = decide_and_apply(&mut ledger, &req.render(), T1, &a_first);
    let close = close_full("g-0001", Outcome::Held, None, None, Some(Name::of("s-2")));
    let _ = decide_and_apply(&mut ledger, &close.render(), T2, &a_first);

    let expected_pin = concat!(
        r#"{"protocol":1,"type":"grant","work":"w-2","grant":"g-0002","agent":"claude","#,
        r#""pool":"pool-a","pool_sha256":null,"profile":"/home/u/.claude-a","#,
        r#""at":"2026-12-08T05:20:00Z","as_of":null}"#,
    );
    let expected_mismatch = concat!(
        r#"{"protocol":1,"type":"deny","work":"w-2","reason":"session-agent-mismatch","#,
        r#""at":"2026-12-08T05:20:00Z","as_of":null}"#,
    );

    for session_name in ["s-1", "s-2"] {
        let claude_resume = request_for_session("w-2", "claude", Name::of(session_name));
        let decided = ledger.decide(claude_resume.render().as_bytes(), ts(T3), &b_first);
        assert_eq!(decided.line(), expected_pin, "{session_name}");
        let mut applied = ledger.clone();
        assert_eq!(applied.apply(&decided), Ok(()), "{session_name}");

        let before = ledger.clone();
        assert_eq!(
            ledger.apply(&grant_record(
                &claude_resume,
                grant_of("w-2", "g-0002", "claude", Some(pool_b.binding.clone()), T3),
            )),
            Err(Unfollowed),
            "{session_name}"
        );
        assert_eq!(ledger, before);

        let codex_resume = request_for_session("w-2", "codex", Name::of(session_name));
        let denied = ledger.decide(codex_resume.render().as_bytes(), ts(T3), &codex_pools);
        assert_eq!(denied.line(), expected_mismatch, "{session_name}");
        assert_eq!(
            ledger.apply(&grant_record(
                &codex_resume,
                grant_of("w-2", "g-0002", "codex", Some(codex_x.binding.clone()), T3),
            )),
            Err(Unfollowed),
            "{session_name}"
        );
        assert_eq!(ledger, before);
    }
}
