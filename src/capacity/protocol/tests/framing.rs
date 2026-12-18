#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::str::from_utf8;

use super::*;

fn gapped_line(members: &[(&str, String)], gap: &str) -> String {
    let joined: Vec<String> = members
        .iter()
        .enumerate()
        .map(|(place, (name, value))| match place {
            1 => format!("{gap}\"{name}\":{value}"),
            _ => format!("\"{name}\":{value}"),
        })
        .collect();
    format!("{{{}}}", joined.join(","))
}

fn line_of_length(members: &[(&str, String)], length: usize) -> String {
    let spaces = " ".repeat(length - member_line(members).len());
    let line = gapped_line(members, &spaces);
    assert_eq!(line.len(), length);
    line
}

fn refusals_of(line: &[u8]) -> [Option<Refusal>; 4] {
    [
        parse_request(line).err(),
        parse_answer(line).err(),
        parse_close(line).err(),
        parse_close_answer(line).err(),
    ]
}

fn members_of_each_type() -> [Vec<(&'static str, String)>; 7] {
    [
        request_members(),
        grant_members(),
        wait_members(),
        deny_members(),
        close_deny_members(),
        close_members(),
        closed_members(),
    ]
}

fn type_refusals(members: &[(&str, String)], own: Option<Refusal>) -> [Option<Refusal>; 4] {
    let raw_of = |wanted: &str| {
        let member = members.iter().find(|(name, _)| *name == wanted);
        member.map(|(_, raw)| raw.as_str())
    };
    let unknown = Some(Refusal::UnknownType);
    let closing = match raw_of("work") {
        Some("null") => own,
        _ => Some(Refusal::Malformed),
    };
    match raw_of("type") {
        Some("\"request\"") => [own, unknown, unknown, unknown],
        Some("\"grant\"" | "\"wait\"") => [unknown, own, unknown, unknown],
        Some("\"deny\"") => [unknown, own, unknown, closing],
        Some("\"close\"") => [unknown, unknown, own, unknown],
        Some("\"closed\"") => [unknown, unknown, unknown, own],
        other => panic!("no reader reads the type {other:?}"),
    }
}

fn with_markers(members: &[(&'static str, String)]) -> Vec<(&'static str, String)> {
    let mut marked = members.to_vec();
    marked.push(("zq-marker-71", quoted("zq-value-93")));
    marked
}

pub(super) fn a_line_over_the_limit_is_line_too_long_whatever_it_holds() {
    let request = line_of_length(&request_members(), PUBLISHED_LINE_BYTES + 1);
    let lines = [
        ("0xff bytes", vec![0xff; PUBLISHED_LINE_BYTES + 1]),
        ("spaces", vec![b' '; PUBLISHED_LINE_BYTES + 1]),
        ("a padded request", request.into_bytes()),
    ];
    for (what, line) in lines {
        assert_eq!(line.len(), PUBLISHED_LINE_BYTES + 1, "{what}");
        let refused = refusals_of(&line);
        assert_eq!(refused, [Some(Refusal::LineTooLong); 4], "{what}");
    }
}

pub(super) fn a_line_of_exactly_the_limit_is_read() {
    let request = request_members();
    let line = line_of_length(&request, PUBLISHED_LINE_BYTES);
    let read = parse_request(line.as_bytes());
    assert_eq!(read, Ok(listed_request()));
    let line = line_of_length(&request, PUBLISHED_LINE_BYTES + 1);
    let read = parse_request(line.as_bytes());
    assert_eq!(read, Err(Refusal::LineTooLong));
}

pub(super) fn bytes_that_are_not_utf8_are_unreadable() {
    let members = owned_members(&[("protocol", "2"), ("ignored", "\"?\"")]);
    let mut line = member_line(&members).into_bytes();
    for byte in &mut line {
        if *byte == b'?' {
            *byte = 0xff;
        }
    }
    assert!(from_utf8(&line).is_err());
    assert_eq!(refusals_of(&line), [Some(Refusal::Unreadable); 4]);
}

pub(super) fn a_line_break_anywhere_is_unreadable() {
    let request = request_members();
    let line = member_line(&request);
    assert_eq!(parse_request(line.as_bytes()), Ok(listed_request()));
    let broken = [
        format!("\r{line}"),
        format!("{line}\r"),
        format!("{line}\n"),
        format!("{line}\r\n"),
        gapped_line(&request, "\n"),
    ];
    for line in broken {
        assert_eq!(line.replace(['\r', '\n'], ""), member_line(&request));
        let refused = refusals_of(line.as_bytes());
        assert_eq!(refused, [Some(Refusal::Unreadable); 4], "{line:?}");
    }
}

pub(super) fn text_that_is_not_one_json_object_is_unreadable() {
    let request = member_line(&request_members());
    let unclosed = request.strip_suffix('}').expect("a closed line");
    let version_one = member_line(&owned_members(&[("protocol", "1")]));
    let lines = [
        String::from("[2]"),
        format!("[{version_one}]"),
        format!("{request}{request}"),
        quoted("request"),
        String::new(),
        String::from("   "),
        unclosed.to_owned(),
    ];
    for line in lines {
        let refused = refusals_of(line.as_bytes());
        assert_eq!(refused, [Some(Refusal::Unreadable); 4], "{line:?}");
    }
}

pub(super) fn a_version_that_cannot_be_read_is_unreadable() {
    let request = request_members();
    let unread = [
        "1.0",
        "1e0",
        "-0",
        "-1",
        "\"1\"",
        "null",
        "4294967296",
        "18446744073709551616",
    ];
    let mut lists: Vec<_> = unread
        .iter()
        .map(|raw| with_member(&request, "protocol", raw))
        .collect();
    lists.push(without_member(&request, "protocol"));
    let mut twice = request.clone();
    twice.push(("protocol", String::from("1")));
    lists.push(twice);
    for members in lists {
        let line = member_line(&members);
        let refused = refusals_of(line.as_bytes());
        assert_eq!(refused, [Some(Refusal::Unreadable); 4], "{line}");
    }
}

pub(super) fn another_version_is_refused_as_that_before_type_or_members_are_judged() {
    let newer = owned_members(&[("protocol", "2"), ("type", "7"), ("new", "true")]);
    let zero = owned_members(&[("protocol", "0")]);
    let last = owned_members(&[("protocol", "4294967295"), ("type", "\"request\"")]);
    for (members, found) in [(newer, 2), (zero, 0), (last, u32::MAX)] {
        let line = member_line(&members);
        let refused = Some(Refusal::UnsupportedVersion { found });
        assert_eq!(refusals_of(line.as_bytes()), [refused; 4], "{line}");
    }
}

pub(super) fn a_type_that_is_missing_repeated_or_not_text_is_malformed() {
    let request = request_members();
    let line = member_line(&request);
    assert_eq!(parse_request(line.as_bytes()), Ok(listed_request()));
    let mut twice = request.clone();
    twice.push(("type", quoted("request")));
    let lists = [
        without_member(&request, "type"),
        twice,
        with_member(&request, "type", "7"),
        with_member(&request, "type", "null"),
    ];
    for members in lists {
        let line = member_line(&members);
        let refused = refusals_of(line.as_bytes());
        assert_eq!(refused, [Some(Refusal::Malformed); 4], "{line}");
    }
}

pub(super) fn a_type_the_exchange_does_not_have_is_unknown_type() {
    let maybe = with_member(&deny_members(), "type", &quoted("maybe"));
    let line = member_line(&maybe);
    let refused = refusals_of(line.as_bytes());
    assert_eq!(refused, [Some(Refusal::UnknownType); 4], "{line}");
    for members in members_of_each_type() {
        let line = member_line(&members);
        let read = refusals_of(line.as_bytes());
        assert_eq!(read, type_refusals(&members, None), "{line}");
    }
    let close = member_line(&close_members());
    let request = member_line(&request_members());
    let grant = member_line(&grant_members());
    let closed = member_line(&closed_members());
    let refused = [
        parse_request(close.as_bytes()).err(),
        parse_close(request.as_bytes()).err(),
        parse_close_answer(grant.as_bytes()).err(),
        parse_answer(closed.as_bytes()).err(),
    ];
    assert_eq!(refused, [Some(Refusal::UnknownType); 4]);
}

pub(super) fn an_unknown_member_is_malformed() {
    for mut members in members_of_each_type() {
        let line = member_line(&members);
        let read = refusals_of(line.as_bytes());
        assert_eq!(read, type_refusals(&members, None), "{line}");
        members.push(("extra", String::from("null")));
        let line = member_line(&members);
        let read = refusals_of(line.as_bytes());
        let refused = type_refusals(&members, Some(Refusal::Malformed));
        assert_eq!(read, refused, "{line}");
    }
}

pub(super) fn a_missing_member_is_malformed_even_where_null_is_allowed() {
    let left_out = [
        (request_members(), "candidates"),
        (request_members(), "expected_usd_micros"),
        (request_members(), "session"),
        (request_members(), "session_sha256"),
        (request_members(), "work"),
        (grant_members(), "agent"),
        (grant_members(), "pool"),
        (grant_members(), "pool_sha256"),
        (grant_members(), "profile"),
        (grant_members(), "as_of"),
        (wait_members(), "as_of"),
        (deny_members(), "work"),
        (deny_members(), "as_of"),
        (close_deny_members(), "work"),
        (close_deny_members(), "as_of"),
        (close_members(), "cost_usd_micros"),
        (close_members(), "tokens"),
        (close_members(), "session"),
        (close_members(), "session_sha256"),
        (close_members(), "resets_at"),
    ];
    for (members, name) in left_out {
        let whole = refusals_of(member_line(&members).as_bytes());
        assert_eq!(whole, type_refusals(&members, None), "{name}");
        let line = member_line(&without_member(&members, name));
        let read = refusals_of(line.as_bytes());
        let refused = type_refusals(&members, Some(Refusal::Malformed));
        assert_eq!(read, refused, "{name}: {line}");
    }
    let missing_candidate_fields = [
        r#"[{"model":"claude-opus","model_sha256":null}]"#,
        r#"[{"agent":"claude","model_sha256":null}]"#,
        r#"[{"agent":"claude","model":"claude-opus"}]"#,
    ];
    for candidates in missing_candidate_fields {
        let line = member_line(&with_member(&request_members(), "candidates", candidates));
        assert_eq!(
            parse_request(line.as_bytes()),
            Err(Refusal::Malformed),
            "{line}"
        );
    }
    let missing_token_fields = [
        r#"{"output":1,"cache_creation_input":null,"cache_read_input":null,"reasoning_output":null}"#,
        r#"{"input":1,"cache_creation_input":null,"cache_read_input":null,"reasoning_output":null}"#,
        r#"{"input":1,"output":null,"cache_read_input":null,"reasoning_output":null}"#,
        r#"{"input":1,"output":null,"cache_creation_input":null,"reasoning_output":null}"#,
        r#"{"input":1,"output":null,"cache_creation_input":null,"cache_read_input":null}"#,
    ];
    for tokens in missing_token_fields {
        let line = member_line(&with_member(&close_members(), "tokens", tokens));
        assert_eq!(
            parse_close(line.as_bytes()),
            Err(Refusal::Malformed),
            "{line}"
        );
    }
}

pub(super) fn a_repeated_member_is_malformed() {
    let request = with_member(&request_members(), "session", &quoted("sess-1"));
    let line = member_line(&request);
    let read = parse_request(line.as_bytes()).expect("each member once");
    assert_eq!(read.session(), Some(&Name::of("sess-1")));
    for name in ["work", "session"] {
        let once = request.iter().find(|(member, _)| *member == name);
        let raw = once.map(|(_, raw)| raw.clone()).expect("listed");
        let mut twice = request.clone();
        twice.push((name, raw));
        let line = member_line(&twice);
        let read = parse_request(line.as_bytes());
        assert_eq!(read, Err(Refusal::Malformed), "{line}");
    }
}

pub(super) fn a_refusal_holds_no_text_from_the_line() {
    let markers = ["zq-marker-71", "zq-value-93"];
    let request = request_members();
    let close = close_members();
    let versioned = with_member(&request, "protocol", &quoted("zq-value-93"));
    let numbered = with_member(&request, "type", "7");
    let typed = with_member(&request, "type", &quoted("zq-value-93"));
    let priced = with_member(&request, "expected_usd_micros", &quoted("zq-value-93"));
    let misnamed = with_member(&request, "work", &quoted("zq-marker-71!"));
    let misnamed = with_member(&misnamed, "session", &quoted("zq-value-93"));
    let bad_candidates = with_member(
        &request,
        "candidates",
        r#"[{"agent":"zq-marker-71!","model":"zq-value-93","model_sha256":null}]"#,
    );
    let extra_in_candidate = with_member(
        &request,
        "candidates",
        r#"[{"agent":"claude","model":"zq-value-93","model_sha256":null,"zq-marker-71":1}]"#,
    );
    let bad_tokens = with_member(
        &close,
        "tokens",
        r#"{"input":"zq-value-93","output":null,"cache_creation_input":null,"cache_read_input":null,"reasoning_output":null,"zq-marker-71":null}"#,
    );
    let bad_close_session = with_member(&close, "outcome", &quoted("not-started"));
    let bad_close_session = with_member(&bad_close_session, "grant", &quoted("zq-marker-71"));
    let bad_close_session = with_member(&bad_close_session, "session", &quoted("zq-value-93"));
    let both_close_session = with_member(&close, "session", &quoted("zq-marker-71"));
    let both_close_session = with_member(
        &both_close_session,
        "session_sha256",
        &quoted("zq-value-93"),
    );
    let req_malformed = type_refusals(&request, Some(Refusal::Malformed));
    let close_malformed = type_refusals(&close, Some(Refusal::Malformed));
    let lines = [
        (with_markers(&versioned), [Some(Refusal::Unreadable); 4]),
        (with_markers(&numbered), [Some(Refusal::Malformed); 4]),
        (with_markers(&typed), [Some(Refusal::UnknownType); 4]),
        (with_markers(&request), req_malformed),
        (with_markers(&priced), req_malformed),
        (misnamed, req_malformed),
        (bad_candidates, req_malformed),
        (extra_in_candidate, req_malformed),
        (bad_tokens, close_malformed),
        (bad_close_session, close_malformed),
        (both_close_session, close_malformed),
    ];
    for (members, refusals) in lines {
        let line = member_line(&members);
        for marker in markers {
            assert!(line.contains(marker), "{marker} in {line}");
        }
        let read = refusals_of(line.as_bytes());
        for refusal in read.into_iter().flatten() {
            let shown = format!("{refusal} {refusal:?}");
            for marker in markers {
                assert!(!shown.contains(marker), "{marker} in {shown}");
            }
        }
        assert_eq!(read, refusals, "{line}");
    }
}

pub(super) fn every_refusal_has_its_own_reason() {
    let version = Refusal::UnsupportedVersion { found: 2 };
    let refusals = [
        (Refusal::LineTooLong, "line-too-long"),
        (Refusal::Unreadable, "unreadable"),
        (version, "unsupported-version"),
        (Refusal::UnknownType, "unknown-type"),
        (Refusal::Malformed, "malformed"),
    ];
    for (refusal, reason) in refusals {
        assert_eq!(Some(refusal.reason()), Token::new(reason), "{refusal:?}");
    }
    for found in [0, 1, 2, u32::MAX] {
        let reason = Refusal::UnsupportedVersion { found }.reason();
        assert_eq!(reason.as_str(), "unsupported-version", "{found}");
    }
    let mut given: Vec<String> = refusals
        .iter()
        .map(|(refusal, _)| refusal.reason().as_str().to_owned())
        .collect();
    given.sort();
    given.dedup();
    assert_eq!(given.len(), 5);
}
