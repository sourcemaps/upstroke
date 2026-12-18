#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::super::*;

pub(super) const PUBLISHED_LINE_BYTES: usize = 1_048_576;

pub(super) fn member_line(members: &[(&str, String)]) -> String {
    let joined: Vec<String> = members
        .iter()
        .map(|(name, value)| format!("\"{name}\":{value}"))
        .collect();
    format!("{{{}}}", joined.join(","))
}

pub(super) fn owned_members(members: &[(&'static str, &str)]) -> Vec<(&'static str, String)> {
    members
        .iter()
        .map(|&(name, raw)| (name, raw.to_owned()))
        .collect()
}

pub(super) fn with_member(
    members: &[(&'static str, String)],
    name: &str,
    raw: &str,
) -> Vec<(&'static str, String)> {
    let mut changed = members.to_vec();
    let mut found = false;
    for (member, value) in &mut changed {
        if *member == name {
            *value = raw.to_owned();
            found = true;
        }
    }
    assert!(found, "no member {name}");
    changed
}

pub(super) fn quoted(text: &str) -> String {
    format!("\"{text}\"")
}

pub(super) fn request_members() -> Vec<(&'static str, String)> {
    owned_members(&[
        ("protocol", "1"),
        ("type", "\"request\""),
        ("work", "\"w-1\""),
        ("class", "\"build\""),
        (
            "candidates",
            r#"[{"agent":"claude","model":"claude-opus","model_sha256":null}]"#,
        ),
        ("expected_usd_micros", "null"),
        ("session", "null"),
        ("session_sha256", "null"),
    ])
}

pub(super) fn grant_members() -> Vec<(&'static str, String)> {
    owned_members(&[
        ("protocol", "1"),
        ("type", "\"grant\""),
        ("work", "\"w-1\""),
        ("grant", "\"g-1\""),
        ("agent", "\"claude\""),
        ("pool", "\"claude-max-b\""),
        ("pool_sha256", "null"),
        ("profile", "null"),
        ("at", "\"2026-12-08T05:00:00Z\""),
        ("as_of", "null"),
    ])
}

pub(super) fn wait_members() -> Vec<(&'static str, String)> {
    owned_members(&[
        ("protocol", "1"),
        ("type", "\"wait\""),
        ("work", "\"w-1\""),
        ("until", "\"2026-12-08T09:00:00Z\""),
        ("reason", "\"pools-busy\""),
        ("at", "\"2026-12-08T05:00:00Z\""),
        ("as_of", "null"),
    ])
}

pub(super) fn deny_members() -> Vec<(&'static str, String)> {
    owned_members(&[
        ("protocol", "1"),
        ("type", "\"deny\""),
        ("work", "\"w-1\""),
        ("reason", "\"work-open\""),
        ("at", "\"2026-12-08T05:00:00Z\""),
        ("as_of", "null"),
    ])
}

pub(super) fn close_deny_members() -> Vec<(&'static str, String)> {
    owned_members(&[
        ("protocol", "1"),
        ("type", "\"deny\""),
        ("work", "null"),
        ("reason", "\"unknown-grant\""),
        ("at", "\"2026-12-08T05:10:00Z\""),
        ("as_of", "null"),
    ])
}

pub(super) fn close_members() -> Vec<(&'static str, String)> {
    owned_members(&[
        ("protocol", "1"),
        ("type", "\"close\""),
        ("grant", "\"g-1\""),
        ("outcome", "\"held\""),
        ("cost_usd_micros", "null"),
        ("tokens", "null"),
        ("session", "null"),
        ("session_sha256", "null"),
        ("resets_at", "null"),
    ])
}

pub(super) fn closed_members() -> Vec<(&'static str, String)> {
    owned_members(&[
        ("protocol", "1"),
        ("type", "\"closed\""),
        ("grant", "\"g-1\""),
        ("at", "\"2026-12-08T05:10:00Z\""),
    ])
}

pub(super) fn without_member(
    members: &[(&'static str, String)],
    name: &str,
) -> Vec<(&'static str, String)> {
    let mut kept = members.to_vec();
    kept.retain(|(member, _)| *member != name);
    assert_eq!(kept.len() + 1, members.len(), "no single member {name}");
    kept
}

pub(super) fn listed_request() -> Request {
    let candidates = Candidates::new(vec![Candidate {
        agent: listed_token("claude"),
        model: Name::of("claude-opus"),
    }])
    .expect("one listed candidate");
    Request::new(
        listed_token("w-1"),
        listed_token("build"),
        candidates,
        None,
        None,
    )
    .expect("a listed request")
}

pub(super) fn listed_token(text: &str) -> Token {
    Token::new(text).expect("a listed token")
}

pub(super) fn listed_time(unix_seconds: u64) -> Time {
    Time::from_unix(unix_seconds).expect("a listed time")
}

pub(super) fn listed_grant() -> Grant {
    let pool = Name::of("claude-max-b");
    let profile = None;
    Grant {
        work: listed_token("w-1"),
        grant: listed_token("g-1"),
        agent: listed_token("claude"),
        binding: Some(Binding { pool, profile }),
        at: listed_time(1_796_706_000),
        as_of: None,
    }
}

pub(super) fn listed_wait() -> Wait {
    Wait {
        work: listed_token("w-1"),
        until: listed_time(1_796_720_400),
        reason: listed_token("pools-busy"),
        at: listed_time(1_796_706_000),
        as_of: None,
    }
}

pub(super) fn listed_deny() -> Deny {
    Deny {
        work: Some(listed_token("w-1")),
        reason: listed_token("work-open"),
        at: listed_time(1_796_706_000),
        as_of: None,
    }
}

pub(super) fn answer_as_of(answer: Answer, as_of: Option<Time>) -> Answer {
    match answer {
        Answer::Grant(grant) => Answer::Grant(Grant { as_of, ..grant }),
        Answer::Wait(wait) => Answer::Wait(Wait { as_of, ..wait }),
        Answer::Deny(deny) => Answer::Deny(Deny { as_of, ..deny }),
    }
}

pub(super) fn one_line(line: String) -> String {
    let broken = line.contains('\r') || line.contains('\n');
    assert!(!broken, "a line break");
    assert!(line.len() <= MAX_LINE_BYTES, "{} bytes", line.len());
    line
}
