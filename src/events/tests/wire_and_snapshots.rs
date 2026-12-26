#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

#[test]
fn the_envelope_matches_the_shape_the_spec_documents() {
    let event = Event::now(attempt_started("t1", 2, 1, "mid"));
    let json: serde_json::Value =
        serde_json::from_str(&serde_json::to_string(&event).expect("serialize"))
            .expect("valid json");
    assert_eq!(json["event"], "attempt_started");
    assert_eq!(json["task"], "t1");
    assert_eq!(json["attempt"], 2);
    assert_eq!(json["rung"], 1);
    assert_eq!(json["profile"], "mid-model");
    assert_eq!(json["data"]["tier"], "mid");
    assert!(
        json["ts"].as_str().is_some_and(|ts| ts.ends_with('Z')),
        "{json}"
    );
    let plain = Event::now(EventBody::DeferWaitElapsed {
        data: DeferWaitElapsed {
            waited: Duration::from_secs(60),
            round: 0,
        },
    });
    let json: serde_json::Value =
        serde_json::from_str(&serde_json::to_string(&plain).expect("serialize"))
            .expect("valid json");
    assert!(json.get("task").is_none(), "{json}");
    assert_eq!(json["data"]["waited_ms"], 60_000);
}
#[test]
fn every_event_kind_round_trips() {
    let bodies = vec![
        started(),
        EventBody::RunResumed {
            data: RunResumed {
                head_sha: "abc".to_owned(),
                interrupted_attempts: 1,
                discarded: Vec::new(),
                gates: None,
                effort_policy: None,
                reviews: None,
                chains: None,
                normalized_plan_digest: None,
            },
        },
        EventBody::RunSchemaUpgraded {
            data: RunSchemaUpgraded { from: 1, to: 2 },
        },
        attempt_started("t1", 1, 0, "small"),
        attempt_finished("t1", 1, 0, "small"),
        EventBody::LadderRetry {
            task: "t1".to_owned(),
            attempt: 1,
            rung: 0,
            data: LadderRetry {
                resume: true,
                tier: "small".to_owned(),
                summary: "gate failed".to_owned(),
                detail: Some("error[E0308]".to_owned()),
            },
        },
        EventBody::LadderEscalated {
            task: "t1".to_owned(),
            attempt: 2,
            rung: 0,
            data: LadderEscalated {
                to_rung: 1,
                tier: "small".to_owned(),
                summary: "still failing".to_owned(),
                detail: None,
            },
        },
        EventBody::TaskDeferred {
            task: "t1".to_owned(),
            data: TaskDeferred {
                reason: "rate limited".to_owned(),
                defers: 1,
            },
        },
        EventBody::DeferWaitElapsed {
            data: DeferWaitElapsed {
                waited: Duration::from_secs(60),
                round: 0,
            },
        },
        EventBody::TaskParked {
            task: "t1".to_owned(),
            data: TaskParked {
                question: "q-1".to_owned(),
                refund_attempt: true,
            },
        },
        EventBody::TaskCommitted {
            task: "t1".to_owned(),
            data: TaskCommitted {
                sha: "abc123".to_owned(),
                message: "[upstroke] t1: do it".to_owned(),
            },
        },
        EventBody::TaskFailed {
            task: "t1".to_owned(),
            data: TaskFailed {
                kind: FailureKind::Declined,
                reason: "declined".to_owned(),
                halts_run: true,
            },
        },
        EventBody::QuestionRaised {
            task: "t1".to_owned(),
            data: Box::new(QuestionRaised {
                question: question("q-1", "t1"),
            }),
        },
        EventBody::QuestionAnswered {
            data: QuestionAnswered {
                question: QuestionId::from("q-1"),
                answer: Answer::Answered {
                    text: "use base64".to_owned(),
                },
                decline_halts_run: None,
                via: "terminal".to_owned(),
            },
        },
        EventBody::DesignDefect {
            data: DesignDefect {
                question: QuestionId::from("q-1"),
                context: "cursor format was never decided".to_owned(),
                answer: "use base64".to_owned(),
                attribution: None,
                citation: None,
            },
        },
        EventBody::DesignDefect {
            data: DesignDefect::discovered(
                QuestionId::from("q-2"),
                "the plan says nothing about cursors".to_owned(),
                "opaque cursors".to_owned(),
            ),
        },
        EventBody::DesignDefect {
            data: DesignDefect::convicted(
                QuestionId::from("q-3"),
                "the plan contradicts itself about cursors".to_owned(),
                "rescope".to_owned(),
                "design checklist item 2".to_owned(),
            )
            .expect("a cited conviction"),
        },
        EventBody::RunFinished {
            data: RunFinished {
                outcome: RunOutcome::Parked,
                halted_at: None,
                committed: 2,
                parked: 1,
            },
        },
    ];
    let pre_taxonomy = bodies
        .iter()
        .find(|body| {
            matches!(body, EventBody::DesignDefect { data } if data.question.as_str() == "q-1")
        })
        .expect("the corpus keeps its pre-taxonomy design_defect");
    assert_eq!(
        serde_json::to_value(pre_taxonomy).expect("fixture")["data"],
        serde_json::json!({
            "question": "q-1",
            "context": "cursor format was never decided",
            "answer": "use base64"
        }),
        "the existing fixture keeps its pre-taxonomy three-field payload"
    );
    for body in bodies {
        let event = Event::now(body);
        let line = serde_json::to_string(&event).expect("serialize");
        let back: Event = serde_json::from_str(&line).expect(&line);
        assert_eq!(back, event, "{line}");
    }
}
#[test]
fn durations_are_milliseconds_not_a_struct() {
    let event = Event::now(attempt_finished("t1", 1, 0, "small"));
    let line = serde_json::to_string(&event).expect("serialize");
    assert!(line.contains("\"duration_ms\":1500"), "{line}");
    assert!(!line.contains("nanos"), "{line}");
    let back: Event = serde_json::from_str(&line).expect("round-trip");
    assert_eq!(back, event);
}
#[test]
fn pre_upgrade_digest_fields_cannot_bless_a_legacy_snapshot() {
    let spoofed = format!("sha256:{}", "1".repeat(64));
    let authoritative = format!("sha256:{}", "2".repeat(64));
    let resumed = |digest| {
        Event::now(EventBody::RunResumed {
            data: RunResumed {
                head_sha: "abc".to_owned(),
                interrupted_attempts: 0,
                discarded: Vec::new(),
                gates: None,
                effort_policy: None,
                reviews: None,
                chains: None,
                normalized_plan_digest: Some(digest),
            },
        })
    };
    let mut start = legacy_started();
    let EventBody::RunStarted { data } = &mut start else {
        panic!("unexpected variant in test fixture");
    };
    data.normalized_plan_digest = Some(spoofed.clone());

    let before_upgrade = vec![Event::now(start.clone()), resumed(spoofed.clone())];
    assert_eq!(
        recorded_normalized_plan_digest(&before_upgrade),
        None,
        "schema-1/2 additive fields are not an authority"
    );

    let after_upgrade = vec![
        Event::now(start),
        resumed(spoofed),
        Event::now(EventBody::RunSchemaUpgraded {
            data: RunSchemaUpgraded { from: 2, to: 3 },
        }),
        resumed(authoritative.clone()),
    ];
    assert_eq!(
        recorded_normalized_plan_digest(&after_upgrade),
        Some(authoritative.as_str()),
        "only the first schema-3 resume can establish a legacy digest"
    );
}
#[test]
fn a_run_started_without_gate_commands_reads_as_unrecorded() {
    let EventBody::RunStarted { mut data } = started() else {
        panic!("started() builds a run_started");
    };
    data.schema = 1;
    for chain in &mut data.chains {
        chain.bindings = None;
    }
    let mut json =
        serde_json::to_value(Event::now(EventBody::RunStarted { data })).expect("serialize");
    assert!(
        json["data"]
            .as_object_mut()
            .expect("data")
            .remove("gate_cmds")
            .is_some(),
        "a fresh run records its gates"
    );
    let event: Event = serde_json::from_value(json).expect("an old log still parses");
    let EventBody::RunStarted { data } = event.body else {
        panic!("still a run_started");
    };
    assert_eq!(data.gate_cmds, None);
}
#[test]
fn a_run_started_without_an_effort_policy_reads_as_unrecorded() {
    let EventBody::RunStarted { mut data } = started() else {
        panic!("started() builds a run_started");
    };
    data.schema = 1;
    for chain in &mut data.chains {
        chain.bindings = None;
    }
    let mut json =
        serde_json::to_value(Event::now(EventBody::RunStarted { data })).expect("serialize");
    assert!(
        json["data"]
            .as_object_mut()
            .expect("data")
            .remove("effort_policy")
            .is_some(),
        "a fresh run records its effort policy"
    );
    let event: Event = serde_json::from_value(json).expect("a legacy log still parses");
    let EventBody::RunStarted { data } = &event.body else {
        panic!("still a run_started");
    };
    assert_eq!(data.schema, 1, "the legacy opening remains schema 1");
    assert_eq!(data.effort_policy, None);
    assert_eq!(recorded_effort_policy(&[event]), None);
}
#[test]
fn a_recorded_effort_policy_round_trips_every_role_and_tier_exactly() {
    let EventBody::RunStarted { data } = started() else {
        panic!("started() builds a run_started");
    };
    let event = Event::now(EventBody::RunStarted { data });
    let line = serde_json::to_string(&event).expect("serialize");
    let json: serde_json::Value = serde_json::from_str(&line).expect("valid json");
    assert_eq!(json["data"]["effort_policy"]["small"], "low");
    assert_eq!(json["data"]["effort_policy"]["mid"], "medium");
    assert_eq!(json["data"]["effort_policy"]["frontier"], "xhigh");
    assert_eq!(json["data"]["effort_policy"]["review"], "max");

    let read_back: Event = serde_json::from_str(&line).expect("round trip");
    assert_eq!(recorded_effort_policy(&[read_back]), Some(effort_policy()));
}
#[test]
fn the_first_recorded_effort_policy_is_the_run_authority() {
    let original = effort_policy();
    let later = ResolvedEffortPolicy {
        small: Effort::High,
        mid: Effort::High,
        frontier: Effort::High,
        review: Effort::High,
    };
    let resumed = |policy| {
        Event::now(EventBody::RunResumed {
            data: RunResumed {
                head_sha: "abc".to_owned(),
                interrupted_attempts: 0,
                discarded: Vec::new(),
                gates: None,
                effort_policy: Some(policy),
                reviews: None,
                chains: None,
                normalized_plan_digest: None,
            },
        })
    };

    let EventBody::RunStarted { data } = started() else {
        panic!("started() builds a run_started");
    };
    let current = vec![Event::now(EventBody::RunStarted { data }), resumed(later)];
    assert_eq!(recorded_effort_policy(&current), Some(original));

    let EventBody::RunStarted { mut data } = started() else {
        panic!("started() builds a run_started");
    };
    data.effort_policy = None;
    let legacy = vec![
        Event::now(EventBody::RunStarted { data }),
        resumed(original),
        resumed(later),
    ];
    assert_eq!(
        recorded_effort_policy(&legacy),
        Some(original),
        "the first establishing resume wins"
    );
}
#[test]
fn the_first_complete_binding_snapshot_is_the_run_authority() {
    let EventBody::RunStarted { data } = started() else {
        panic!("started() builds a run_started");
    };
    let original = data.chains.clone();
    let current = vec![Event::now(EventBody::RunStarted { data })];
    assert_eq!(recorded_chains(&current), Some(&original));

    let EventBody::RunStarted { mut data } = started() else {
        panic!("started() builds a run_started");
    };
    for chain in &mut data.chains {
        chain.bindings = None;
    }
    let later = original
        .iter()
        .cloned()
        .map(|mut chain| {
            for binding in chain.bindings.iter_mut().flatten() {
                binding.model = "later-model-must-not-win".to_owned();
            }
            chain
        })
        .collect();
    let legacy = vec![
        Event::now(EventBody::RunStarted { data }),
        Event::now(EventBody::RunResumed {
            data: RunResumed {
                head_sha: "abc".to_owned(),
                interrupted_attempts: 0,
                discarded: Vec::new(),
                gates: None,
                effort_policy: None,
                reviews: None,
                chains: Some(original.clone()),
                normalized_plan_digest: None,
            },
        }),
        Event::now(EventBody::RunResumed {
            data: RunResumed {
                head_sha: "def".to_owned(),
                interrupted_attempts: 0,
                discarded: Vec::new(),
                gates: None,
                effort_policy: None,
                reviews: None,
                chains: Some(later),
                normalized_plan_digest: None,
            },
        }),
    ];
    assert_eq!(recorded_chains(&legacy), Some(&original));
}
#[test]
fn a_recorded_gate_survives_the_wire_intact_enough_to_run_again() {
    let EventBody::RunStarted { data } = started() else {
        panic!("started() builds a run_started");
    };
    let recorded_gates = data.gate_cmds.clone();
    let line =
        serde_json::to_string(&Event::now(EventBody::RunStarted { data })).expect("serialize");
    let json: serde_json::Value = serde_json::from_str(&line).expect("valid json");
    assert_eq!(json["data"]["gate_cmds"][0]["timeout_ms"], 600_000);
    assert_eq!(json["data"]["gate_cmds"][0]["shell"], "sh");

    let event: Event = serde_json::from_str(&line).expect("round trip");
    let EventBody::RunStarted { data: read_back } = event.body else {
        panic!("still a run_started");
    };
    assert_eq!(read_back.gate_cmds, recorded_gates);
    let recorded = read_back.gate_cmds.expect("gates");
    assert_eq!(
        crate::gates::ShellKind::parse("sh"),
        Some(recorded[0].shell)
    );
}
#[test]
fn selection_origins_round_trip_and_old_starts_stay_absent() {
    for origin in [
        SelectionOrigin::Auto,
        SelectionOrigin::Pin,
        SelectionOrigin::UserOverride,
        SelectionOrigin::Exploration,
    ] {
        let json = serde_json::to_string(&origin).expect("serialize origin");
        assert_eq!(
            serde_json::from_str::<SelectionOrigin>(&json).expect("read origin"),
            origin
        );
    }

    let mut json = serde_json::to_value(Event::now(attempt_started("t1", 1, 0, "small")))
        .expect("serialize start");
    let data = json["data"].as_object_mut().expect("start data");
    data.remove("adapter");
    data.remove("preflight_cli_version");
    data.remove("effort");
    data.remove("selection_origin");
    let event: Event = serde_json::from_value(json).expect("old start still parses");
    let EventBody::AttemptStarted { data, .. } = event.body else {
        panic!("still an attempt start");
    };
    assert_eq!(data.adapter, None);
    assert_eq!(data.preflight_cli_version, None);
    assert_eq!(data.effort, None);
    assert_eq!(data.selection_origin, None);
    assert!(
        serde_json::from_str::<SelectionOrigin>("\"unknown\"").is_err(),
        "unknown is an export-only sentinel"
    );

    let review = ReviewRecord {
        pass: "review".to_owned(),
        agent: "claude-code".to_owned(),
        model: "claude-opus-5".to_owned(),
        adapter: Some("claude-code".to_owned()),
        preflight_cli_version: Some("1.2.3".to_owned()),
        effort: Some(Effort::High),
        pool: Some("claude-max".to_owned()),
        cost_usd: Some(0.05),
        outcome: ReviewPassOutcome::Passed,
    };
    let mut json = serde_json::to_value(review).expect("serialize review");
    let data = json.as_object_mut().expect("review data");
    data.remove("adapter");
    data.remove("preflight_cli_version");
    data.remove("effort");
    let review: ReviewRecord = serde_json::from_value(json).expect("old review still parses");
    assert_eq!(review.adapter, None);
    assert_eq!(review.preflight_cli_version, None);
    assert_eq!(review.effort, None);
    assert_eq!(
        SCHEMA_VERSION, 3,
        "the complete-review contract must remain behind a schema boundary"
    );
}
