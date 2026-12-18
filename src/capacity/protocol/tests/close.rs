#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

pub(super) fn only_a_limited_close_carries_a_reset() {
    let reset = quoted("2026-12-08T09:00:00Z");
    let close = with_member(&close_members(), "resets_at", &reset);
    for word in ["held", "not-held", "not-started", "unknown"] {
        let line = member_line(&with_member(&close, "outcome", &quoted(word)));
        let read = parse_close(line.as_bytes());
        assert_eq!(read, Err(Refusal::Malformed), "{line}");
    }
    let limited = with_member(&close, "outcome", &quoted("limited"));
    let at = Some(listed_time(1_796_720_400));
    for (raw, resets_at) in [(reset, at), (String::from("null"), None)] {
        let line = member_line(&with_member(&limited, "resets_at", &raw));
        let read = parse_close(line.as_bytes()).expect("a limited close");
        assert_eq!(read.outcome(), Outcome::Limited { resets_at }, "{line}");
    }
}

pub(super) fn token_counts_and_usage_enforce_bounds_and_reasoning_subset() {
    let count = |n: u64| TokenCount::new(n).expect("count within MAX_TOKENS");

    let zero = count(0);
    assert_eq!(zero.get(), 0);
    let max = count(MAX_TOKENS);
    assert_eq!(max.get(), MAX_TOKENS);
    assert_eq!(TokenCount::new(MAX_TOKENS + 1), None);
    assert_eq!(TokenCount::new(u64::MAX), None);
    assert!(zero < count(1));
    assert!(count(1) < max);

    assert_eq!(TokenUsage::new(None, None, None, None, None), None);

    let only_input =
        TokenUsage::new(Some(zero), None, None, None, None).expect("single input field is valid");
    assert_eq!(only_input.input(), Some(zero));
    assert_eq!(only_input.output(), None);
    assert_eq!(only_input.cache_creation_input(), None);
    assert_eq!(only_input.cache_read_input(), None);
    assert_eq!(only_input.reasoning_output(), None);

    let only_output =
        TokenUsage::new(None, Some(zero), None, None, None).expect("single output field is valid");
    assert_eq!(only_output.input(), None);
    assert_eq!(only_output.output(), Some(zero));
    assert_eq!(only_output.cache_creation_input(), None);
    assert_eq!(only_output.cache_read_input(), None);
    assert_eq!(only_output.reasoning_output(), None);

    let only_cache_create = TokenUsage::new(None, None, Some(zero), None, None)
        .expect("single cache_creation_input field is valid");
    assert_eq!(only_cache_create.input(), None);
    assert_eq!(only_cache_create.output(), None);
    assert_eq!(only_cache_create.cache_creation_input(), Some(zero));
    assert_eq!(only_cache_create.cache_read_input(), None);
    assert_eq!(only_cache_create.reasoning_output(), None);

    let only_cache_read = TokenUsage::new(None, None, None, Some(zero), None)
        .expect("single cache_read_input field is valid");
    assert_eq!(only_cache_read.input(), None);
    assert_eq!(only_cache_read.output(), None);
    assert_eq!(only_cache_read.cache_creation_input(), None);
    assert_eq!(only_cache_read.cache_read_input(), Some(zero));
    assert_eq!(only_cache_read.reasoning_output(), None);

    let only_reasoning_zero = TokenUsage::new(None, None, None, None, Some(zero))
        .expect("single reasoning_output field with output None is valid");
    assert_eq!(only_reasoning_zero.input(), None);
    assert_eq!(only_reasoning_zero.output(), None);
    assert_eq!(only_reasoning_zero.cache_creation_input(), None);
    assert_eq!(only_reasoning_zero.cache_read_input(), None);
    assert_eq!(only_reasoning_zero.reasoning_output(), Some(zero));

    let reasoning_without_output = TokenUsage::new(Some(count(100)), None, None, None, Some(max))
        .expect("reasoning_output is accepted when output is None");
    assert_eq!(reasoning_without_output.input(), Some(count(100)));
    assert_eq!(reasoning_without_output.output(), None);
    assert_eq!(reasoning_without_output.reasoning_output(), Some(max));

    let equal = TokenUsage::new(None, Some(count(500)), None, None, Some(count(500)))
        .expect("reasoning_output == output is valid");
    assert_eq!(equal.output(), Some(count(500)));
    assert_eq!(equal.reasoning_output(), Some(count(500)));

    let equal_zero =
        TokenUsage::new(None, Some(zero), None, None, Some(zero)).expect("0 == 0 is valid");
    assert_eq!(equal_zero.output(), Some(zero));
    assert_eq!(equal_zero.reasoning_output(), Some(zero));

    let equal_max = TokenUsage::new(None, Some(max), None, None, Some(max))
        .expect("MAX_TOKENS == MAX_TOKENS is valid");
    assert_eq!(equal_max.output(), Some(max));
    assert_eq!(equal_max.reasoning_output(), Some(max));

    assert_eq!(
        TokenUsage::new(None, Some(zero), None, None, Some(count(1))),
        None
    );
    assert_eq!(
        TokenUsage::new(None, Some(count(500)), None, None, Some(count(501))),
        None
    );
    assert_eq!(
        TokenUsage::new(
            Some(count(1_000)),
            Some(count(500)),
            Some(count(10)),
            Some(count(20)),
            Some(count(501)),
        ),
        None
    );

    let all_five = TokenUsage::new(
        Some(count(10)),
        Some(count(50)),
        Some(count(20)),
        Some(count(30)),
        Some(count(40)),
    )
    .expect("all five fields with reasoning_output <= output are valid");
    assert_eq!(all_five.input(), Some(count(10)));
    assert_eq!(all_five.output(), Some(count(50)));
    assert_eq!(all_five.cache_creation_input(), Some(count(20)));
    assert_eq!(all_five.cache_read_input(), Some(count(30)));
    assert_eq!(all_five.reasoning_output(), Some(count(40)));
}

pub(super) fn token_counts_and_usage_enforce_wire_spelling_and_invariants() {
    assert_eq!(TokenCount::new(0).map(TokenCount::get), Some(0));
    assert_eq!(
        TokenCount::new(1_000_000_000_000).map(TokenCount::get),
        Some(1_000_000_000_000)
    );
    assert_eq!(TokenCount::new(1_000_000_000_001), None);

    let fields = [
        "input",
        "output",
        "cache_creation_input",
        "cache_read_input",
        "reasoning_output",
    ];
    let single_tokens_json = |target: &str, raw: &str| -> String {
        let parts: Vec<String> = fields
            .iter()
            .map(|&field| {
                let value = if field == target { raw } else { "null" };
                format!("\"{field}\":{value}")
            })
            .collect();
        format!("{{{}}}", parts.join(","))
    };
    let bad_spellings = [
        "1.0",
        "1.5",
        "1e3",
        "-1",
        "-0",
        r#""5""#,
        "1000000000001",
        "true",
        "{}",
        "[]",
    ];
    for field in fields {
        for raw in bad_spellings {
            let tokens = single_tokens_json(field, raw);
            let line = member_line(&with_member(&close_members(), "tokens", &tokens));
            assert_eq!(
                parse_close(line.as_bytes()),
                Err(Refusal::Malformed),
                "{field}={raw}: {line}"
            );
        }
        for (raw, expected_val) in [("0", 0_u64), ("1000000000000", 1_000_000_000_000_u64)] {
            let tokens = single_tokens_json(field, raw);
            let line = member_line(&with_member(&close_members(), "tokens", &tokens));
            let parsed = parse_close(line.as_bytes()).expect("valid single token field");
            let usage = parsed.tokens().expect("tokens present");
            let got = [
                usage.input().map(TokenCount::get),
                usage.output().map(TokenCount::get),
                usage.cache_creation_input().map(TokenCount::get),
                usage.cache_read_input().map(TokenCount::get),
                usage.reasoning_output().map(TokenCount::get),
            ];
            let want = fields.map(|f| (f == field).then_some(expected_val));
            assert_eq!(got, want, "{field}={raw}");
            assert_eq!(parsed.render(), line);
        }
    }

    let null_line = member_line(&close_members());
    let parsed_null = parse_close(null_line.as_bytes()).expect("null tokens parses");
    assert_eq!(parsed_null.tokens(), None);

    let all_null_tokens = r#"{"input":null,"output":null,"cache_creation_input":null,"cache_read_input":null,"reasoning_output":null}"#;
    let line = member_line(&with_member(&close_members(), "tokens", all_null_tokens));
    assert_eq!(parse_close(line.as_bytes()), Err(Refusal::Malformed));

    let distinct = TokenUsage::new(
        TokenCount::new(10),
        TokenCount::new(50),
        TokenCount::new(20),
        TokenCount::new(30),
        TokenCount::new(40),
    )
    .expect("five distinct counts");
    let close = Close::new(
        listed_token("g-1"),
        Outcome::Held,
        None,
        Some(distinct),
        None,
    )
    .expect("close with distinct tokens");
    let rendered = one_line(close.render());
    assert!(
        rendered.contains(
            r#""tokens":{"input":10,"output":50,"cache_creation_input":20,"cache_read_input":30,"reasoning_output":40}"#
        ),
        "{rendered}"
    );
    let parsed = parse_close(rendered.as_bytes()).expect("distinct tokens roundtrip");
    assert_eq!(parsed, close);
    assert_eq!(parsed.tokens(), Some(distinct));

    let invalid_reasoning = [
        r#"{"input":null,"output":100,"cache_creation_input":null,"cache_read_input":null,"reasoning_output":101}"#,
        r#"{"input":null,"output":0,"cache_creation_input":null,"cache_read_input":null,"reasoning_output":1}"#,
    ];
    for tokens in invalid_reasoning {
        let line = member_line(&with_member(&close_members(), "tokens", tokens));
        assert_eq!(
            parse_close(line.as_bytes()),
            Err(Refusal::Malformed),
            "{line}"
        );
    }

    let valid_reasoning = [
        (
            r#"{"input":null,"output":100,"cache_creation_input":null,"cache_read_input":null,"reasoning_output":100}"#,
            Some(100),
            Some(100),
        ),
        (
            r#"{"input":null,"output":0,"cache_creation_input":null,"cache_read_input":null,"reasoning_output":0}"#,
            Some(0),
            Some(0),
        ),
        (
            r#"{"input":null,"output":1000000000000,"cache_creation_input":null,"cache_read_input":null,"reasoning_output":1000000000000}"#,
            Some(1_000_000_000_000),
            Some(1_000_000_000_000),
        ),
        (
            r#"{"input":null,"output":null,"cache_creation_input":null,"cache_read_input":null,"reasoning_output":50}"#,
            None,
            Some(50),
        ),
    ];
    for (tokens, want_out, want_reasoning) in valid_reasoning {
        let line = member_line(&with_member(&close_members(), "tokens", tokens));
        let parsed = parse_close(line.as_bytes()).expect("valid reasoning_output");
        let usage = parsed.tokens().expect("tokens present");
        assert_eq!(usage.output().map(TokenCount::get), want_out, "{line}");
        assert_eq!(
            usage.reasoning_output().map(TokenCount::get),
            want_reasoning,
            "{line}"
        );
        assert_eq!(parsed.render(), line);
    }
}

pub(super) fn a_not_started_close_refuses_a_session() {
    let text_session = Name::of("sess-1");
    let digest_hex = text_session.sha256();
    let digest_session = Name::from_sha256(&digest_hex).expect("valid digest");

    for session in [&text_session, &digest_session] {
        assert_eq!(
            Close::new(
                listed_token("g-1"),
                Outcome::NotStarted,
                None,
                None,
                Some(session.clone()),
            ),
            None
        );
    }

    let not_started_none = Close::new(listed_token("g-1"), Outcome::NotStarted, None, None, None)
        .expect("not-started with no session succeeds");
    let line = one_line(not_started_none.render());
    assert_eq!(parse_close(line.as_bytes()), Ok(not_started_none));

    let base = with_member(&close_members(), "outcome", &quoted("not-started"));
    let with_text = member_line(&with_member(&base, "session", &quoted("sess-1")));
    let with_digest = member_line(&with_member(&base, "session_sha256", &quoted(&digest_hex)));
    for line in [with_text, with_digest] {
        assert_eq!(
            parse_close(line.as_bytes()),
            Err(Refusal::Malformed),
            "{line}"
        );
    }

    let allowed_outcomes = [
        Outcome::Held,
        Outcome::NotHeld,
        Outcome::Limited { resets_at: None },
        Outcome::Limited {
            resets_at: Some(listed_time(1_796_720_400)),
        },
        Outcome::Unknown,
    ];
    for outcome in allowed_outcomes {
        for session in [&text_session, &digest_session] {
            let close = Close::new(
                listed_token("g-1"),
                outcome,
                None,
                None,
                Some(session.clone()),
            )
            .expect("non-not-started outcome accepts session");
            assert_eq!(close.session(), Some(session));
            let line = one_line(close.render());
            assert_eq!(parse_close(line.as_bytes()), Ok(close), "{line}");
        }
    }
}

pub(super) fn a_close_session_follows_name_exclusivity_and_bounds() {
    let digest_hex = Name::of("sess-1").sha256();
    let both = with_member(&close_members(), "session", &quoted("sess-1"));
    let both = with_member(&both, "session_sha256", &quoted(&digest_hex));
    let line = member_line(&both);
    assert_eq!(parse_close(line.as_bytes()), Err(Refusal::Malformed));

    let too_long = quoted(&"s".repeat(1_025));
    let line = member_line(&with_member(&close_members(), "session", &too_long));
    assert_eq!(parse_close(line.as_bytes()), Err(Refusal::Malformed));

    let fits_text = "s".repeat(1_024);
    let line = member_line(&with_member(
        &close_members(),
        "session",
        &quoted(&fits_text),
    ));
    let parsed = parse_close(line.as_bytes()).expect("1024-byte close session succeeds");
    assert_eq!(parsed.session(), Some(&Name::of(&fits_text)));
    assert_eq!(parsed.render(), line);

    let short_digest = digest_hex.chars().take(63).collect::<String>();
    let long_digest = format!("{digest_hex}0");
    let upper_digest = digest_hex.to_uppercase();
    let bad_hex_digest = format!("g{}", "0".repeat(63));
    for bad in [short_digest, long_digest, upper_digest, bad_hex_digest] {
        let line = member_line(&with_member(
            &close_members(),
            "session_sha256",
            &quoted(&bad),
        ));
        assert_eq!(
            parse_close(line.as_bytes()),
            Err(Refusal::Malformed),
            "{bad}"
        );
    }

    let tricky = "\"\\\u{7f}\n\u{1b}\u{202e}\u{1f600}\u{e9}";
    let escaped = r#"\"\\\u007f\u000a\u001b\u202e\ud83d\ude00\u00e9"#;

    let multi_candidates = Candidates::new(vec![
        Candidate {
            agent: listed_token("claude"),
            model: Name::of("claude-opus"),
        },
        Candidate {
            agent: listed_token("codex"),
            model: Name::of(tricky),
        },
    ])
    .expect("two candidates with escaped model");
    let req = Request::new(
        listed_token("w-1"),
        listed_token("build"),
        multi_candidates,
        None,
        None,
    )
    .expect("request with escaped candidate model");
    let req_line = one_line(req.render());
    assert!(
        req_line.contains(&format!(r#""model":"{escaped}""#)),
        "{req_line}"
    );
    assert!(
        req_line.bytes().all(|byte| (0x20..=0x7e).contains(&byte)),
        "{req_line}"
    );
    assert_eq!(parse_request(req_line.as_bytes()), Ok(req));

    let alt_model_line = member_line(&with_member(
        &request_members(),
        "candidates",
        "[{\"agent\":\"claude\",\"model\":\"m-\u{e9}\\n\",\"model_sha256\":null}]",
    ));
    let parsed_alt_model =
        parse_request(alt_model_line.as_bytes()).expect("alternate model escapes read");
    assert_eq!(
        parsed_alt_model.candidates().first().model,
        Name::of("m-\u{e9}\n")
    );

    let close = Close::new(
        listed_token("g-1"),
        Outcome::Held,
        None,
        None,
        Some(Name::of(tricky)),
    )
    .expect("close with escaped session");
    let close_line = one_line(close.render());
    assert!(
        close_line.contains(&format!(r#""session":"{escaped}""#)),
        "{close_line}"
    );
    assert!(
        close_line.bytes().all(|byte| (0x20..=0x7e).contains(&byte)),
        "{close_line}"
    );
    assert_eq!(parse_close(close_line.as_bytes()), Ok(close));

    let alt_session_line =
        member_line(&with_member(&close_members(), "session", "\"s-\u{e9}\\n\""));
    let parsed_alt_session =
        parse_close(alt_session_line.as_bytes()).expect("alternate session escapes read");
    assert_eq!(parsed_alt_session.session(), Some(&Name::of("s-\u{e9}\n")));
}
