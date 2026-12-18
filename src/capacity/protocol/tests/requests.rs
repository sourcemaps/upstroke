#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::super::parse::{BoundedCandidates, RawRequest};
use super::*;

pub(super) fn candidates_enforce_bounds_and_unique_agents() {
    let candidate = |agent: &str, model: &str| Candidate {
        agent: listed_token(agent),
        model: Name::of(model),
    };

    assert_eq!(Candidates::new(Vec::new()), None);

    let one = candidate("claude", "claude-opus");
    let single = Candidates::new(vec![one.clone()]).expect("one candidate is valid");
    assert_eq!(single.len(), 1);
    assert!(!single.is_empty());
    assert_eq!(single.first(), &one);
    assert!(single.contains_agent(&listed_token("claude")));
    assert!(!single.contains_agent(&listed_token("codex")));

    let sixteen_vec: Vec<Candidate> = (0..16)
        .map(|i| candidate(&format!("agent-{i}"), &format!("model-{i}")))
        .collect();
    let expected_first = candidate("agent-0", "model-0");
    let sixteen = Candidates::new(sixteen_vec).expect("16 distinct candidates are valid");
    assert_eq!(sixteen.len(), 16);
    assert!(!sixteen.is_empty());
    assert_eq!(sixteen.first(), &expected_first);
    for i in 0..16 {
        assert!(sixteen.contains_agent(&listed_token(&format!("agent-{i}"))));
    }
    assert!(!sixteen.contains_agent(&listed_token("agent-16")));

    let seventeen: Vec<Candidate> = (0..17)
        .map(|i| candidate(&format!("agent-{i}"), &format!("model-{i}")))
        .collect();
    assert_eq!(Candidates::new(seventeen), None);

    let adjacent_first = vec![candidate("claude", "m1"), candidate("claude", "m2")];
    assert_eq!(Candidates::new(adjacent_first), None);

    let adjacent_rest = vec![
        candidate("claude", "m1"),
        candidate("codex", "m1"),
        candidate("codex", "m2"),
    ];
    assert_eq!(Candidates::new(adjacent_rest), None);

    let non_adjacent_first = vec![
        candidate("claude", "m1"),
        candidate("codex", "m2"),
        candidate("claude", "m3"),
    ];
    assert_eq!(Candidates::new(non_adjacent_first), None);

    let non_adjacent_rest = vec![
        candidate("claude", "m1"),
        candidate("codex", "m2"),
        candidate("copilot", "m3"),
        candidate("codex", "m4"),
    ];
    assert_eq!(Candidates::new(non_adjacent_rest), None);
}

pub(super) fn candidates_preserve_order_and_reject_duplicate_agents() {
    let a = Candidate {
        agent: listed_token("claude"),
        model: Name::of("claude-opus"),
    };
    let b = Candidate {
        agent: listed_token("codex"),
        model: Name::of("gpt-5.4"),
    };
    let c = Candidate {
        agent: listed_token("copilot"),
        model: Name::of("claude-opus"),
    };

    let ab = Candidates::new(vec![a.clone(), b.clone()]).expect("[a, b] is valid");
    let ba = Candidates::new(vec![b.clone(), a.clone()]).expect("[b, a] is valid");
    assert_ne!(ab, ba);
    assert_eq!(ab.first(), &a);
    assert_eq!(ba.first(), &b);

    let abc = Candidates::new(vec![a.clone(), b.clone(), c.clone()]).expect("[a, b, c]");
    assert_eq!(abc.first(), &a);
    assert_eq!(abc.len(), 3);
    assert!(!abc.is_empty());

    let via_iter: Vec<&Candidate> = abc.iter().collect();
    assert_eq!(via_iter, vec![&a, &b, &c]);

    let mut via_for = Vec::new();
    for item in &abc {
        via_for.push(item);
    }
    assert_eq!(via_for, vec![&a, &b, &c]);

    let duplicate = Candidate {
        agent: listed_token("claude"),
        model: Name::of("claude-sonnet"),
    };
    assert_eq!(Candidates::new(vec![a.clone(), duplicate.clone()]), None);
    assert_eq!(Candidates::new(vec![a, b, duplicate]), None);
}

pub(super) fn a_resumed_request_requires_exactly_one_candidate() {
    let one = Candidates::new(vec![Candidate {
        agent: listed_token("claude"),
        model: Name::of("claude-opus"),
    }])
    .expect("one candidate");
    let two = Candidates::new(vec![
        Candidate {
            agent: listed_token("claude"),
            model: Name::of("claude-opus"),
        },
        Candidate {
            agent: listed_token("codex"),
            model: Name::of("gpt-5"),
        },
    ])
    .expect("two candidates");
    let three = Candidates::new(vec![
        Candidate {
            agent: listed_token("claude"),
            model: Name::of("claude-opus"),
        },
        Candidate {
            agent: listed_token("codex"),
            model: Name::of("gpt-5"),
        },
        Candidate {
            agent: listed_token("copilot"),
            model: Name::of("claude-opus"),
        },
    ])
    .expect("three candidates");
    let text_session = Name::of("sess-1");
    let digest_hex = text_session.sha256();
    let digest_session = Name::from_sha256(&digest_hex).expect("valid digest");

    for candidates in [&two, &three] {
        for session in [&text_session, &digest_session] {
            assert_eq!(
                Request::new(
                    listed_token("w-1"),
                    listed_token("build"),
                    candidates.clone(),
                    None,
                    Some(session.clone()),
                ),
                None
            );
        }
    }

    for session in [&text_session, &digest_session] {
        let resumed = Request::new(
            listed_token("w-1"),
            listed_token("build"),
            one.clone(),
            None,
            Some(session.clone()),
        )
        .expect("single candidate with session succeeds");
        let line = one_line(resumed.render());
        assert_eq!(parse_request(line.as_bytes()), Ok(resumed), "{line}");
    }

    let fresh_two = Request::new(listed_token("w-1"), listed_token("build"), two, None, None)
        .expect("two candidates with no session succeeds");
    let line = one_line(fresh_two.render());
    let parsed = parse_request(line.as_bytes()).expect("fresh multi-candidate parses");
    assert_eq!(parsed, fresh_two);
    assert_eq!(parsed.candidates().len(), 2);
    assert_eq!(parsed.session(), None);

    let two_raw = concat!(
        r#"[{"agent":"claude","model":"claude-opus","model_sha256":null},"#,
        r#"{"agent":"codex","model":"gpt-5","model_sha256":null}]"#,
    );
    let three_raw = concat!(
        r#"[{"agent":"claude","model":"claude-opus","model_sha256":null},"#,
        r#"{"agent":"codex","model":"gpt-5","model_sha256":null},"#,
        r#"{"agent":"copilot","model":"claude-opus","model_sha256":null}]"#,
    );
    for candidates_raw in [two_raw, three_raw] {
        let base = with_member(&request_members(), "candidates", candidates_raw);
        let with_text = with_member(&base, "session", &quoted("sess-1"));
        let with_digest = with_member(&base, "session_sha256", &quoted(&digest_hex));
        for members in [with_text, with_digest] {
            let line = member_line(&members);
            assert_eq!(
                parse_request(line.as_bytes()),
                Err(Refusal::Malformed),
                "{line}"
            );
        }
    }
}

pub(super) fn nested_candidates_and_tokens_reject_arrays_missing_unknown_and_duplicate_keys() {
    let candidate_array_lines = [
        r#"[["claude","opus",null]]"#,
        r#"[{"agent":"claude","model":"claude-opus","model_sha256":null},["codex","gpt-5",null]]"#,
    ];
    for raw in candidate_array_lines {
        assert!(
            serde_json::from_str::<BoundedCandidates>(raw).is_err(),
            "{raw}"
        );
        let line = member_line(&with_member(&request_members(), "candidates", raw));
        assert_eq!(
            parse_request(line.as_bytes()),
            Err(Refusal::Malformed),
            "{line}"
        );
    }

    let token_non_objects = [
        r#"[100,200,null,null,null]"#,
        "100",
        r#""tokens""#,
        "true",
        "[]",
    ];
    for raw in token_non_objects {
        let line = member_line(&with_member(&close_members(), "tokens", raw));
        assert_eq!(
            parse_close(line.as_bytes()),
            Err(Refusal::Malformed),
            "{line}"
        );
    }

    let bad_candidates_shapes = ["null", "{}", r#""claude""#, "1", "true", "[]"];
    for raw in bad_candidates_shapes {
        let line = member_line(&with_member(&request_members(), "candidates", raw));
        assert_eq!(
            parse_request(line.as_bytes()),
            Err(Refusal::Malformed),
            "{line}"
        );
    }

    let make_candidates_raw = |count: usize| -> String {
        let entries: Vec<String> = (0..count)
            .map(|i| format!(r#"{{"agent":"agent-{i}","model":"model-{i}","model_sha256":null}}"#))
            .collect();
        format!("[{}]", entries.join(","))
    };
    let sixteen_raw = make_candidates_raw(16);
    let seventeen_raw = make_candidates_raw(17);

    let bounded_sixteen =
        serde_json::from_str::<BoundedCandidates>(&sixteen_raw).expect("16 candidates read");
    assert_eq!(bounded_sixteen.0.len(), 16);
    assert!(serde_json::from_str::<BoundedCandidates>(&seventeen_raw).is_err());

    let sixteen_line = member_line(&with_member(&request_members(), "candidates", &sixteen_raw));
    let seventeen_line = member_line(&with_member(
        &request_members(),
        "candidates",
        &seventeen_raw,
    ));
    let raw_sixteen =
        serde_json::from_str::<RawRequest>(&sixteen_line).expect("16-candidate RawRequest");
    assert_eq!(raw_sixteen.candidates.0.len(), 16);
    assert!(serde_json::from_str::<RawRequest>(&seventeen_line).is_err());

    let parsed_sixteen =
        parse_request(sixteen_line.as_bytes()).expect("16 candidates parse cleanly");
    assert_eq!(parsed_sixteen.candidates().len(), 16);
    assert_eq!(
        parse_request(seventeen_line.as_bytes()),
        Err(Refusal::Malformed)
    );

    let same_model_distinct_agents = concat!(
        r#"[{"agent":"claude","model":"shared-model","model_sha256":null},"#,
        r#"{"agent":"codex","model":"shared-model","model_sha256":null}]"#,
    );
    let line = member_line(&with_member(
        &request_members(),
        "candidates",
        same_model_distinct_agents,
    ));
    let parsed = parse_request(line.as_bytes()).expect("distinct agents may share a model");
    assert_eq!(parsed.candidates().len(), 2);

    let duplicate_agents = [
        concat!(
            r#"[{"agent":"claude","model":"m1","model_sha256":null},"#,
            r#"{"agent":"claude","model":"m2","model_sha256":null}]"#,
        ),
        concat!(
            r#"[{"agent":"claude","model":"m1","model_sha256":null},"#,
            r#"{"agent":"codex","model":"m2","model_sha256":null},"#,
            r#"{"agent":"codex","model":"m3","model_sha256":null}]"#,
        ),
        concat!(
            r#"[{"agent":"claude","model":"m1","model_sha256":null},"#,
            r#"{"agent":"codex","model":"m2","model_sha256":null},"#,
            r#"{"agent":"claude","model":"m3","model_sha256":null}]"#,
        ),
    ];
    for raw in duplicate_agents {
        let line = member_line(&with_member(&request_members(), "candidates", raw));
        assert_eq!(
            parse_request(line.as_bytes()),
            Err(Refusal::Malformed),
            "{line}"
        );
    }

    let valid_first = r#"{"agent":"claude","model":"claude-opus","model_sha256":null}"#;
    let bad_candidate_objects = [
        r#"{"model":"gpt-5","model_sha256":null}"#,
        r#"{"agent":"codex","model_sha256":null}"#,
        r#"{"agent":"codex","model":"gpt-5"}"#,
        r#"{"agent":"codex","model":"gpt-5","model_sha256":null,"extra":null}"#,
        r#"{"agent":"codex","agent":"codex","model":"gpt-5","model_sha256":null}"#,
        r#"{"agent":"codex","model":"gpt-5","model":"gpt-5","model_sha256":null}"#,
        r#"{"agent":"codex","model":"gpt-5","model_sha256":null,"model_sha256":null}"#,
        r#"{"agent":null,"model":"gpt-5","model_sha256":null}"#,
        r#"{"agent":"-codex","model":"gpt-5","model_sha256":null}"#,
    ];
    for bad in bad_candidate_objects {
        let as_first = format!("[{bad}]");
        let as_second = format!("[{valid_first},{bad}]");
        for raw in [as_first, as_second] {
            let line = member_line(&with_member(&request_members(), "candidates", &raw));
            assert_eq!(
                parse_request(line.as_bytes()),
                Err(Refusal::Malformed),
                "{line}"
            );
        }
    }

    let bad_token_objects = [
        r#"{"output":1,"cache_creation_input":null,"cache_read_input":null,"reasoning_output":null}"#,
        r#"{"input":1,"cache_creation_input":null,"cache_read_input":null,"reasoning_output":null}"#,
        r#"{"input":1,"output":null,"cache_read_input":null,"reasoning_output":null}"#,
        r#"{"input":1,"output":null,"cache_creation_input":null,"reasoning_output":null}"#,
        r#"{"input":1,"output":null,"cache_creation_input":null,"cache_read_input":null}"#,
        r#"{"input":1,"output":null,"cache_creation_input":null,"cache_read_input":null,"reasoning_output":null,"extra":null}"#,
        r#"{"input":1,"input":1,"output":null,"cache_creation_input":null,"cache_read_input":null,"reasoning_output":null}"#,
        r#"{"input":1,"output":2,"output":2,"cache_creation_input":null,"cache_read_input":null,"reasoning_output":null}"#,
        r#"{"input":1,"output":null,"cache_creation_input":3,"cache_creation_input":3,"cache_read_input":null,"reasoning_output":null}"#,
        r#"{"input":1,"output":null,"cache_creation_input":null,"cache_read_input":4,"cache_read_input":4,"reasoning_output":null}"#,
        r#"{"input":1,"output":5,"cache_creation_input":null,"cache_read_input":null,"reasoning_output":5,"reasoning_output":5}"#,
    ];
    for raw in bad_token_objects {
        let line = member_line(&with_member(&close_members(), "tokens", raw));
        assert_eq!(
            parse_close(line.as_bytes()),
            Err(Refusal::Malformed),
            "{line}"
        );
    }
}
