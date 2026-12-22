#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use sha2::{Digest, Sha256};

use super::*;

fn closed_line_at(at: &str) -> String {
    member_line(&with_member(&closed_members(), "at", &quoted(at)))
}

pub(super) fn a_token_is_one_to_128_listed_characters() {
    let longest = "t".repeat(128);
    for text in ["a", longest.as_str(), "a._:/@+-"] {
        let token = Token::new(text).expect("a listed token is built");
        assert_eq!(token.as_str(), text);
    }
    let too_long = "t".repeat(129);
    for text in ["", too_long.as_str(), "a b", "a\u{dc}", "-a", "a!b"] {
        assert_eq!(Token::new(text), None, "{text:?}");
    }
}

pub(super) fn a_name_is_text_when_it_fits_and_its_digest_past_that() {
    let fits = "n".repeat(1_024);
    assert_eq!(Name::of(&fits).text(), Some(fits.as_str()));
    let past = "n".repeat(1_025);
    let name = Name::of(&past);
    assert_eq!(name.text(), None);
    let mut expected = String::new();
    for byte in Sha256::digest(past.as_bytes()).iter() {
        expected.push_str(&format!("{byte:02x}"));
    }
    assert_eq!(name.sha256(), expected);
    for text in ["sess-\u{dc}NI-0042", ""] {
        assert_eq!(Name::of(text).text(), Some(text));
    }
}

pub(super) fn a_name_given_both_ways_or_as_text_past_the_bound_is_malformed() {
    let request = request_members();
    let model_digest = quoted(&Name::of("claude-opus").sha256());
    let past = quoted(&"s".repeat(1_025));
    let model_both =
        format!(r#"[{{"agent":"claude","model":"claude-opus","model_sha256":{model_digest}}}]"#);
    let model_neither = r#"[{"agent":"claude","model":null,"model_sha256":null}]"#;
    let model_past = format!(r#"[{{"agent":"claude","model":{past},"model_sha256":null}}]"#);
    let refused = [
        with_member(&request, "candidates", &model_both),
        with_member(&request, "candidates", model_neither),
        with_member(&request, "candidates", &model_past),
        with_member(&request, "session", &past),
    ];
    for members in refused {
        let read = parse_request(member_line(&members).as_bytes());
        assert_eq!(read, Err(Refusal::Malformed), "{members:?}");
    }
    let pool_digest = quoted(&Name::of("claude-max-b").sha256());
    let pool_both = with_member(&grant_members(), "pool_sha256", &pool_digest);
    let read = parse_answer(member_line(&pool_both).as_bytes());
    assert_eq!(read, Err(Refusal::Malformed));

    let line = member_line(&request);
    let read = parse_request(line.as_bytes()).expect("model alone");
    assert_eq!(read.candidates().first().model, Name::of("claude-opus"));
    let fits = quoted(&"s".repeat(1_024));
    let line = member_line(&with_member(&request, "session", &fits));
    let read = parse_request(line.as_bytes()).expect("session fits");
    assert_eq!(read.session(), Some(&Name::of(&"s".repeat(1_024))));
    let line = member_line(&grant_members());
    let Ok(Answer::Grant(grant)) = parse_answer(line.as_bytes()) else {
        panic!("the grant with its pool alone reads");
    };
    let pool = grant.binding.map(|binding| binding.pool);
    assert_eq!(pool, Some(Name::of("claude-max-b")));
}

pub(super) fn a_digest_names_the_text_it_was_made_from() {
    let made_from = |last: char| format!("{}{last}", "d".repeat(1_999));
    let text = made_from('a');
    let other = made_from('b');
    assert_eq!((text.len(), other.len()), (2_000, 2_000));
    let name = Name::of(&text);
    assert_eq!(name.text(), None);
    assert!(name.names(&text));
    assert!(!name.names(&other));
    let sha256 = name.sha256();
    let digest = Name::from_sha256(&sha256).expect("a digest");
    assert!(digest.names(&text));
    assert!(!digest.names(&other));
    let short = Name::of("claude-max-b");
    assert!(short.names("claude-max-b"));
    assert!(!short.names("claude-max-c"));
}

pub(super) fn a_digest_is_sixty_four_lowercase_hex_digits() {
    let sixteen = "0123456789abcdef";
    let digits = sixteen.repeat(4);
    let read = Name::from_sha256(&digits).map(|name| name.sha256());
    assert_eq!(read.as_deref(), Some(digits.as_str()));
    let short = format!("{}0123456789abcde", sixteen.repeat(3));
    let long = format!("{digits}0");
    let upper = digits.to_uppercase();
    let with_g = format!("0123456789abcdeg{}", sixteen.repeat(3));
    let lengths = [short.len(), long.len(), upper.len(), with_g.len()];
    assert_eq!(lengths, [63, 65, 64, 64]);
    for digest in [short, long, upper, with_g] {
        assert_eq!(Name::from_sha256(&digest), None, "{digest}");
    }
    let empty = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
    assert_eq!(Name::of("").sha256(), empty);
}

pub(super) fn a_profile_is_one_to_98301_bytes() {
    let longest = "p".repeat(98_301);
    let euros = "\u{20ac}".repeat(32_767);
    assert_eq!(euros.len(), 98_301);
    for text in ["p", longest.as_str(), euros.as_str()] {
        let profile = Profile::new(text).expect("in the bound");
        assert_eq!(profile.as_str(), text);
    }
    let too_long = "p".repeat(98_302);
    let accents = "\u{e9}".repeat(49_151);
    assert_eq!(accents.len(), 98_302);
    for text in ["", too_long.as_str(), accents.as_str()] {
        assert!(Profile::new(text).is_none(), "{} bytes", text.len());
    }
}

pub(super) fn dollars_are_whole_millionths_on_the_wire() {
    let request = request_members();
    for raw in ["1.5", "1e3", "-1", "\"5\"", "1000000000001"] {
        let line = member_line(&with_member(&request, "expected_usd_micros", raw));
        let read = parse_request(line.as_bytes());
        assert_eq!(read, Err(Refusal::Malformed), "{raw}");
    }
    for (raw, micros) in [("1000000000000", MAX_USD_MICROS), ("0", 0)] {
        let line = member_line(&with_member(&request, "expected_usd_micros", raw));
        let read = parse_request(line.as_bytes()).expect("whole millionths");
        assert_eq!(read.expected().map(UsdMicros::get), Some(micros), "{raw}");
    }
}

pub(super) fn a_known_zero_cost_is_zero_and_an_unknown_one_is_null() {
    let cases = [(UsdMicros::new(0), "0", Some(0)), (None, "null", None)];
    for (cost, raw, micros) in cases {
        let close = Close::new(
            Token::new("g-1").expect("a token"),
            Outcome::Held,
            cost,
            None,
            None,
        )
        .expect("a close");
        let line = member_line(&with_member(&close_members(), "cost_usd_micros", raw));
        assert_eq!(close.render(), line);
        let read = parse_close(line.as_bytes()).expect("a close");
        assert_eq!(read.cost().map(UsdMicros::get), micros, "{raw}");
        assert_eq!(read, close);
    }
}

pub(super) fn a_recorded_dollar_figure_becomes_whole_millionths_by_one_rule() {
    let rounded = [
        (0.0, 0),
        (2.1939, 2_193_900),
        (0.0000006, 1),
        (0.0000004, 0),
        (0.0000015, 2),
        (1_000_000.0, MAX_USD_MICROS),
    ];
    for (usd, micros) in rounded {
        let read = UsdMicros::from_usd(usd).map(UsdMicros::get);
        assert_eq!(read, Some(micros), "{usd}");
    }
    for usd in [f64::NAN, f64::INFINITY, -0.01, 1_000_000.01] {
        assert_eq!(UsdMicros::from_usd(usd), None, "{usd}");
    }
}

pub(super) fn a_time_reads_only_in_the_one_spelling_it_is_written_in() {
    let line = closed_line_at("2026-12-08T05:10:00Z");
    let Ok(CloseAnswer::Closed(closed)) = parse_close_answer(line.as_bytes()) else {
        panic!("the closed answer reads");
    };
    assert_eq!(closed.at.unix_seconds(), 1_796_706_600);
    let refused = [
        "2026-12-08T05:10:00+00:00",
        "2026-12-08T05:10:00.000Z",
        "2026-12-08t05:10:00Z",
        "2026-12-08T05:10:00z",
        "2026-02-30T00:00:00Z",
    ];
    for at in refused {
        let read = parse_close_answer(closed_line_at(at).as_bytes());
        assert_eq!(read, Err(Refusal::Malformed), "{at}");
    }
}

pub(super) fn a_time_past_9999_cannot_be_built() {
    let last = Time::from_unix(253_402_300_799).expect("the last second");
    let closed = CloseAnswer::Closed(Closed {
        grant: Token::new("g-1").expect("a token"),
        at: last,
    });
    assert_eq!(closed.render(), closed_line_at("9999-12-31T23:59:59Z"));
    assert_eq!(Time::from_unix(253_402_300_800), None);
    let read = parse_close_answer(closed_line_at("10000-01-01T00:00:00Z").as_bytes());
    assert_eq!(read, Err(Refusal::Malformed));
}

pub(super) fn an_outcome_is_one_of_the_five_written_here() {
    let outcomes = [
        ("held", Outcome::Held),
        ("not-held", Outcome::NotHeld),
        ("limited", Outcome::Limited { resets_at: None }),
        ("not-started", Outcome::NotStarted),
        ("unknown", Outcome::Unknown),
    ];
    for (word, outcome) in outcomes {
        let line = member_line(&with_member(&close_members(), "outcome", &quoted(word)));
        let read = parse_close(line.as_bytes()).expect("one of the five");
        assert_eq!(read.outcome(), outcome, "{word}");
    }
    for word in ["Held", "HELD", "not_held", "notheld", "limited "] {
        let line = member_line(&with_member(&close_members(), "outcome", &quoted(word)));
        let read = parse_close(line.as_bytes());
        assert_eq!(read, Err(Refusal::Malformed), "{word:?}");
    }
}

pub(super) fn an_unknown_reason_code_is_kept_as_given() {
    let reason = quoted("budget-spent:night");
    let deny = member_line(&with_member(&deny_members(), "reason", &reason));
    let Ok(Answer::Deny(read)) = parse_answer(deny.as_bytes()) else {
        panic!("the deny answer reads");
    };
    assert_eq!(read.reason.as_str(), "budget-spent:night");
    assert_eq!(Answer::Deny(read).render(), deny);
    let close_deny = member_line(&with_member(&close_deny_members(), "reason", &reason));
    let Ok(CloseAnswer::Deny(read)) = parse_close_answer(close_deny.as_bytes()) else {
        panic!("the deny close answer reads");
    };
    assert_eq!(read.reason.as_str(), "budget-spent:night");
    assert_eq!(CloseAnswer::Deny(read).render(), close_deny);
    let wait = member_line(&with_member(&wait_members(), "reason", &reason));
    let Ok(Answer::Wait(read)) = parse_answer(wait.as_bytes()) else {
        panic!("the wait answer reads");
    };
    assert_eq!(read.reason.as_str(), "budget-spent:night");
    assert_eq!(Answer::Wait(read).render(), wait);
}

pub(super) fn a_close_deny_refuses_non_null_work() {
    let with_work = concat!(
        r#"{"protocol":1,"type":"deny","work":"w-1","reason":"unknown-grant","#,
        r#""at":"1970-01-01T00:00:00Z","as_of":null}"#,
    );
    let refused = parse_close_answer(with_work.as_bytes());
    assert_eq!(refused, Err(Refusal::Malformed));
    let deny = Deny {
        work: Some(listed_token("w-1")),
        reason: listed_token("unknown-grant"),
        at: listed_time(0),
        as_of: None,
    };
    let read = parse_answer(with_work.as_bytes()).expect("a deny");
    assert_eq!(read, Answer::Deny(deny));
    assert_eq!(read.render(), with_work);
    let workless = concat!(
        r#"{"protocol":1,"type":"deny","work":null,"reason":"unknown-grant","#,
        r#""at":"1970-01-01T00:00:00Z","as_of":null}"#,
    );
    let close_deny = CloseDeny {
        reason: listed_token("unknown-grant"),
        at: listed_time(0),
        as_of: None,
    };
    let answer = CloseAnswer::Deny(close_deny);
    assert_eq!(answer.render(), workless);
    assert_eq!(parse_close_answer(workless.as_bytes()), Ok(answer));
    let deny = Deny {
        work: None,
        reason: listed_token("unknown-grant"),
        at: listed_time(0),
        as_of: None,
    };
    let read = parse_answer(workless.as_bytes()).expect("a deny");
    assert_eq!(read, Answer::Deny(deny));
    assert_eq!(read.render(), workless);
}

pub(super) fn a_grant_binds_a_pool_or_nothing_and_never_a_profile_alone() {
    let grant = grant_members();
    let path = quoted("/home/u/.claude-b");
    let no_pool = with_member(&grant, "pool", "null");
    let line = member_line(&with_member(&no_pool, "profile", &path));
    let read = parse_answer(line.as_bytes());
    assert_eq!(read, Err(Refusal::Malformed), "{line}");
    let line = member_line(&grant);
    let Ok(Answer::Grant(pooled)) = parse_answer(line.as_bytes()) else {
        panic!("a grant with a pool and no profile reads: {line}");
    };
    let pool = Name::of("claude-max-b");
    let profile = None;
    assert_eq!(pooled.binding, Some(Binding { pool, profile }));
    let line = member_line(&with_member(&grant, "profile", &path));
    let Ok(Answer::Grant(profiled)) = parse_answer(line.as_bytes()) else {
        panic!("a grant with a pool and a profile reads: {line}");
    };
    let pool = Name::of("claude-max-b");
    let profile = Profile::new("/home/u/.claude-b");
    assert_eq!(profiled.binding, Some(Binding { pool, profile }));
    let line = member_line(&no_pool);
    let Ok(Answer::Grant(unbound)) = parse_answer(line.as_bytes()) else {
        panic!("a grant with neither reads: {line}");
    };
    assert_eq!(unbound.binding, None);
}

pub(super) fn a_wait_names_its_time() {
    let wait = wait_members();
    let line = member_line(&wait);
    let Ok(Answer::Wait(read)) = parse_answer(line.as_bytes()) else {
        panic!("a wait with its time reads: {line}");
    };
    assert_eq!(read.until, listed_time(1_796_720_400));
    assert_eq!(read, listed_wait());
    let lines = [
        member_line(&with_member(&wait, "until", "null")),
        member_line(&without_member(&wait, "until")),
    ];
    for line in lines {
        let read = parse_answer(line.as_bytes());
        assert_eq!(read, Err(Refusal::Malformed), "{line}");
    }
}

pub(super) fn an_answer_may_rest_on_no_dated_reading() {
    let reading = Some(listed_time(1_796_704_200));
    let dated = quoted("2026-12-08T04:30:00Z");
    let answers = [
        (Answer::Grant(listed_grant()), grant_members()),
        (Answer::Wait(listed_wait()), wait_members()),
        (Answer::Deny(listed_deny()), deny_members()),
    ];
    for (undated, members) in answers {
        let line = undated.render();
        assert!(line.contains("\"as_of\":null"), "{line}");
        assert_eq!(line, member_line(&members));
        assert_eq!(parse_answer(line.as_bytes()), Ok(undated.clone()));
        let answer = answer_as_of(undated, reading);
        let line = answer.render();
        let expected = member_line(&with_member(&members, "as_of", &dated));
        assert_eq!(line, expected);
        assert_eq!(parse_answer(line.as_bytes()), Ok(answer));
    }
}

pub(super) fn a_grant_requires_agent_even_when_unbound() {
    let bound_profile = Answer::Grant(Grant {
        work: listed_token("w-1"),
        grant: listed_token("g-1"),
        agent: listed_token("codex"),
        binding: Some(Binding {
            pool: Name::of("pool-x"),
            profile: Profile::new("/home/u/.codex-x"),
        }),
        at: listed_time(1_796_706_000),
        as_of: None,
    });
    let bound_digest = Answer::Grant(Grant {
        work: listed_token("w-1"),
        grant: listed_token("g-1"),
        agent: listed_token("codex"),
        binding: Some(Binding {
            pool: Name::of(&"p".repeat(1_025)),
            profile: None,
        }),
        at: listed_time(1_796_706_000),
        as_of: None,
    });
    let unbound = Answer::Grant(Grant {
        work: listed_token("w-1"),
        grant: listed_token("g-1"),
        agent: listed_token("codex"),
        binding: None,
        at: listed_time(1_796_706_000),
        as_of: None,
    });
    for answer in [bound_profile, bound_digest, unbound] {
        let line = one_line(answer.render());
        assert!(line.contains(r#""agent":"codex""#), "{line}");
        assert_eq!(parse_answer(line.as_bytes()), Ok(answer), "{line}");
    }

    let bound_members = grant_members();
    let unbound_members = with_member(&grant_members(), "pool", "null");
    let too_long_agent = quoted(&"a".repeat(129));
    for base in [&bound_members, &unbound_members] {
        let missing = member_line(&without_member(base, "agent"));
        assert_eq!(
            parse_answer(missing.as_bytes()),
            Err(Refusal::Malformed),
            "{missing}"
        );
        for bad_agent in [
            "null",
            "1",
            r#""""#,
            r#""-claude""#,
            r#""claude!""#,
            r#""claude code""#,
            too_long_agent.as_str(),
        ] {
            let line = member_line(&with_member(base, "agent", bad_agent));
            assert_eq!(
                parse_answer(line.as_bytes()),
                Err(Refusal::Malformed),
                "{line}"
            );
        }
    }
}
