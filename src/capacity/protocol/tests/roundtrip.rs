#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::super::types::LAST_SECOND;
use super::*;

fn listed_close_deny() -> CloseDeny {
    CloseDeny {
        reason: listed_token("unknown-grant"),
        at: listed_time(1_796_706_600),
        as_of: None,
    }
}

pub(super) fn text_is_written_in_printable_ascii_one_way() {
    let text = "\"\\\u{7f}\n\u{1b}\u{202e}\u{1f600}\u{e9}";
    let base = listed_request();
    let request = Request::new(
        base.work().clone(),
        base.class().clone(),
        base.candidates().clone(),
        base.expected(),
        Some(Name::of(text)),
    )
    .expect("single-candidate request with session");
    let written = concat!(
        r#"{"protocol":1,"type":"request","work":"w-1","class":"build","#,
        r#""candidates":[{"agent":"claude","model":"claude-opus","model_sha256":null}],"#,
        r#""expected_usd_micros":null,"#,
        r#""session":"\"\\\u007f\u000a\u001b\u202e\ud83d\ude00\u00e9","#,
        r#""session_sha256":null}"#,
    );
    let line = request.render();
    assert_eq!(line, written);
    let printable = line.bytes().all(|byte| (0x20..=0x7e).contains(&byte));
    assert!(printable, "{line}");
    assert_eq!(parse_request(line.as_bytes()), Ok(request));
}

pub(super) fn text_reads_back_exactly_whatever_escapes_spell_it() {
    let request = request_members();
    let spellings = [
        (r#""\n""#, "\n"),
        (r#""\u000a""#, "\n"),
        ("\"\u{e9}\"", "\u{e9}"),
        (r#""\u00e9""#, "\u{e9}"),
    ];
    for (raw, text) in spellings {
        let line = member_line(&with_member(&request, "session", raw));
        let read = parse_request(line.as_bytes()).expect("the session reads");
        assert_eq!(read.session(), Some(&Name::of(text)), "{line}");
    }
}

pub(super) fn the_longest_message_of_each_type_fits_one_line() {
    let token = listed_token(&"t".repeat(MAX_TOKEN_BYTES));
    let name = Name::of(&"\u{1}".repeat(MAX_NAME_TEXT_BYTES));
    assert_eq!(name.text().map(str::len), Some(MAX_NAME_TEXT_BYTES));
    let profile = Profile::new(&"\u{1}".repeat(MAX_PROFILE_BYTES));
    assert!(profile.is_some(), "the longest profile is built");
    let most = UsdMicros::new(MAX_USD_MICROS);
    assert!(most.is_some(), "the most dollars are built");
    let max_count = TokenCount::new(1_000_000_000_000);
    let max_usage = TokenUsage::new(max_count, max_count, max_count, max_count, max_count);
    assert!(max_usage.is_some(), "the largest token usage is built");
    let last = listed_time(LAST_SECOND);
    let single_candidate = Candidates::new(vec![Candidate {
        agent: token.clone(),
        model: name.clone(),
    }])
    .expect("one candidate");
    let resumed_request = Request::new(
        token.clone(),
        token.clone(),
        single_candidate,
        most,
        Some(name.clone()),
    )
    .expect("resumed request");
    let line = one_line(resumed_request.render());
    assert!(line.bytes().all(|byte| (0x20..=0x7e).contains(&byte)));
    assert!(line.len() <= PUBLISHED_LINE_BYTES);
    assert_eq!(parse_request(line.as_bytes()), Ok(resumed_request));
    let sixteen_candidates = Candidates::new(
        (0..16)
            .map(|i| Candidate {
                agent: listed_token(&format!("{i:02}{}", "a".repeat(MAX_TOKEN_BYTES - 2))),
                model: name.clone(),
            })
            .collect(),
    )
    .expect("16 distinct candidates");
    assert_eq!(sixteen_candidates.len(), 16);
    let wide_request = Request::new(token.clone(), token.clone(), sixteen_candidates, most, None)
        .expect("16-candidate request");
    let line = one_line(wide_request.render());
    assert!(line.bytes().all(|byte| (0x20..=0x7e).contains(&byte)));
    assert!(line.len() <= PUBLISHED_LINE_BYTES);
    assert_eq!(parse_request(line.as_bytes()), Ok(wide_request));
    let deny = Deny {
        work: Some(token.clone()),
        reason: token.clone(),
        at: last,
        as_of: Some(last),
    };
    let workless = CloseDeny {
        reason: token.clone(),
        at: last,
        as_of: Some(last),
    };
    let pool = name.clone();
    let answers = [
        Answer::Grant(Grant {
            work: token.clone(),
            grant: token.clone(),
            agent: token.clone(),
            binding: Some(Binding { pool, profile }),
            at: last,
            as_of: Some(last),
        }),
        Answer::Wait(Wait {
            work: token.clone(),
            until: last,
            reason: token.clone(),
            at: last,
            as_of: Some(last),
        }),
        Answer::Deny(deny),
    ];
    for answer in answers {
        let line = one_line(answer.render());
        assert!(line.bytes().all(|byte| (0x20..=0x7e).contains(&byte)));
        assert!(line.len() <= PUBLISHED_LINE_BYTES);
        assert_eq!(parse_answer(line.as_bytes()), Ok(answer));
    }
    let resets_at = Some(last);
    let close = Close::new(
        token.clone(),
        Outcome::Limited { resets_at },
        most,
        max_usage,
        Some(name),
    )
    .expect("longest close");
    let line = one_line(close.render());
    assert!(line.bytes().all(|byte| (0x20..=0x7e).contains(&byte)));
    assert!(line.len() <= PUBLISHED_LINE_BYTES);
    assert!(line.contains(r#""tokens":{"input":1000000000000,"output":1000000000000,"cache_creation_input":1000000000000,"cache_read_input":1000000000000,"reasoning_output":1000000000000}"#));
    assert_eq!(parse_close(line.as_bytes()), Ok(close));
    let closed = Closed {
        grant: token,
        at: last,
    };
    for answer in [CloseAnswer::Closed(closed), CloseAnswer::Deny(workless)] {
        let line = one_line(answer.render());
        assert!(line.bytes().all(|byte| (0x20..=0x7e).contains(&byte)));
        assert!(line.len() <= PUBLISHED_LINE_BYTES);
        assert_eq!(parse_close_answer(line.as_bytes()), Ok(answer));
    }
}

pub(super) fn every_type_renders_to_one_line_that_reads_back_equal() {
    let by_digest = |letter: &str| Name::of(&letter.repeat(1_025));
    let sessions = [None, Some(Name::of("sess-1")), Some(by_digest("s"))];
    for model in [Name::of("claude-opus"), by_digest("m")] {
        for session in &sessions {
            for expected in [None, UsdMicros::new(2_193_900)] {
                let candidates = Candidates::new(vec![Candidate {
                    agent: listed_token("claude"),
                    model: model.clone(),
                }])
                .expect("one candidate");
                let request = Request::new(
                    listed_token("w-1"),
                    listed_token("build"),
                    candidates,
                    expected,
                    session.clone(),
                )
                .expect("single-candidate request");
                let line = one_line(request.render());
                assert_eq!(parse_request(line.as_bytes()), Ok(request), "{line}");
            }
        }
    }
    let multi = Candidates::new(vec![
        Candidate {
            agent: listed_token("claude"),
            model: Name::of("claude-opus"),
        },
        Candidate {
            agent: listed_token("codex"),
            model: by_digest("m"),
        },
    ])
    .expect("two candidates");
    let multi_request = Request::new(
        listed_token("w-1"),
        listed_token("build"),
        multi,
        UsdMicros::new(2_193_900),
        None,
    )
    .expect("multi-candidate request");
    let line = one_line(multi_request.render());
    assert_eq!(parse_request(line.as_bytes()), Ok(multi_request), "{line}");
    let bound = |pool, profile| Some(Binding { pool, profile });
    let profile = Profile::new("/home/u/.claude-b");
    let bindings = [
        None,
        bound(Name::of("claude-max-b"), None),
        bound(Name::of("claude-max-b"), profile.clone()),
        bound(by_digest("p"), profile),
    ];
    let mut answers = vec![Answer::Wait(listed_wait())];
    for binding in bindings {
        let grant = Grant {
            binding,
            ..listed_grant()
        };
        answers.push(Answer::Grant(grant));
    }
    let workless = Deny {
        work: None,
        ..listed_deny()
    };
    answers.push(Answer::Deny(listed_deny()));
    answers.push(Answer::Deny(workless));
    let reading = Some(listed_time(1_796_704_200));
    let mut close_answers = Vec::new();
    for as_of in [None, reading] {
        let deny = CloseDeny {
            as_of,
            ..listed_close_deny()
        };
        close_answers.push(CloseAnswer::Deny(deny));
    }
    for answer in answers {
        for as_of in [None, reading] {
            let answer = answer_as_of(answer.clone(), as_of);
            let line = one_line(answer.render());
            assert_eq!(parse_answer(line.as_bytes()), Ok(answer), "{line}");
        }
    }
    let reset = Some(listed_time(1_796_720_400));
    let outcomes = [
        Outcome::Held,
        Outcome::NotHeld,
        Outcome::Limited { resets_at: None },
        Outcome::Limited { resets_at: reset },
        Outcome::NotStarted,
        Outcome::Unknown,
    ];
    let token_variants = [
        None,
        TokenUsage::new(
            TokenCount::new(42_000),
            TokenCount::new(8_500),
            TokenCount::new(12_000),
            TokenCount::new(310_000),
            None,
        ),
        TokenUsage::new(
            TokenCount::new(10),
            TokenCount::new(20),
            TokenCount::new(30),
            TokenCount::new(40),
            TokenCount::new(15),
        ),
    ];
    for outcome in outcomes {
        for cost in [None, UsdMicros::new(0), UsdMicros::new(2_193_900)] {
            for &tokens in &token_variants {
                for session in &sessions {
                    if outcome == Outcome::NotStarted && session.is_some() {
                        continue;
                    }
                    let close =
                        Close::new(listed_token("g-1"), outcome, cost, tokens, session.clone())
                            .expect("valid close");
                    let line = one_line(close.render());
                    assert_eq!(parse_close(line.as_bytes()), Ok(close), "{line}");
                }
            }
        }
    }
    let closed = Closed {
        grant: listed_token("g-1"),
        at: listed_time(1_796_706_600),
    };
    close_answers.push(CloseAnswer::Closed(closed));
    for answer in close_answers {
        let line = one_line(answer.render());
        assert_eq!(parse_close_answer(line.as_bytes()), Ok(answer), "{line}");
    }
}

pub(super) fn the_rendered_lines_are_the_ones_section_27_gives() {
    let section = include_str!("../../../../design/27_design_capacity_protocol.md");
    let in_section = |what: &str, rendered: &str| {
        let found = section.lines().any(|line| line == rendered);
        assert!(found, "no line of section 27 is the {what}: {rendered}");
    };
    let work = listed_token("run-01m9:build");
    let resumed_candidates = Candidates::new(vec![Candidate {
        agent: listed_token("claude-code"),
        model: Name::of("claude-opus-5-5"),
    }])
    .expect("one candidate");
    let request = Request::new(
        work.clone(),
        listed_token("implement"),
        resumed_candidates,
        UsdMicros::new(2_500_000),
        Some(Name::of("sess-\u{dc}NI-0042")),
    )
    .expect("resumed request");
    let fresh_candidates = Candidates::new(vec![
        Candidate {
            agent: listed_token("claude-code"),
            model: Name::of("claude-opus-5-5"),
        },
        Candidate {
            agent: listed_token("antigravity"),
            model: Name::of("claude-opus-5-5"),
        },
    ])
    .expect("two candidates");
    let fresh_request = Request::new(
        listed_token("run-01m9:implement"),
        listed_token("implement"),
        fresh_candidates,
        UsdMicros::new(2_500_000),
        None,
    )
    .expect("fresh multi-candidate request");
    let pool = Name::of("claude-max-b");
    let profile = Profile::new(r"C:\Users\ci\.claude-b");
    let grant = Answer::Grant(Grant {
        work: work.clone(),
        grant: listed_token("g-0001"),
        agent: listed_token("claude-code"),
        binding: Some(Binding { pool, profile }),
        at: listed_time(1_796_704_200),
        as_of: Some(listed_time(1_796_703_912)),
    });
    let wait = Answer::Wait(Wait {
        work: work.clone(),
        until: listed_time(1_796_720_400),
        reason: listed_token("pools-busy"),
        at: listed_time(1_796_704_200),
        as_of: None,
    });
    let deny = Answer::Deny(Deny {
        work: Some(work),
        reason: listed_token("work-open"),
        at: listed_time(1_796_704_260),
        as_of: None,
    });
    let resets_at = Some(listed_time(1_796_720_400));
    let tokens = TokenUsage::new(
        TokenCount::new(42_000),
        TokenCount::new(8_500),
        TokenCount::new(12_000),
        TokenCount::new(310_000),
        None,
    );
    let close = Close::new(
        listed_token("g-0001"),
        Outcome::Limited { resets_at },
        UsdMicros::new(2_193_900),
        tokens,
        Some(Name::of("sess-\u{dc}NI-0042")),
    )
    .expect("close");
    let closed = CloseAnswer::Closed(Closed {
        grant: listed_token("g-0001"),
        at: listed_time(1_796_706_600),
    });
    let line = request.render();
    in_section("request", &line);
    assert_eq!(parse_request(line.as_bytes()), Ok(request), "request");
    let line = fresh_request.render();
    in_section("multi-candidate request", &line);
    assert_eq!(
        parse_request(line.as_bytes()),
        Ok(fresh_request),
        "multi-candidate request"
    );
    for (what, answer) in [("grant", grant), ("wait", wait), ("deny", deny)] {
        let line = answer.render();
        in_section(what, &line);
        assert_eq!(parse_answer(line.as_bytes()), Ok(answer), "{what}");
    }
    let line = close.render();
    in_section("close", &line);
    assert_eq!(parse_close(line.as_bytes()), Ok(close), "close");
    let line = closed.render();
    in_section("closed answer", &line);
    assert_eq!(parse_close_answer(line.as_bytes()), Ok(closed), "closed");
}
