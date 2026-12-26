#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

#[test]
fn a_newer_schema_is_refused_rather_than_guessed_at() {
    let EventBody::RunStarted { mut data } = started() else {
        panic!("started() builds a run_started");
    };
    data.schema = SCHEMA_VERSION + 1;
    let events = vec![Event::now(EventBody::RunStarted { data })];
    let err = replay(events, vec!["t1".to_owned()], Path::new("events.jsonl"))
        .expect_err("must refuse a newer log");
    assert!(err.to_string().contains("Upgrade"), "got: {err}");
}
#[test]
fn a_schema_upgrade_event_is_a_real_downgrade_barrier() {
    #[derive(Debug, serde::Deserialize)]
    struct SchemaOneEvent {
        #[allow(dead_code)]
        ts: String,
        #[serde(flatten)]
        #[allow(dead_code)]
        body: SchemaOneBody,
    }
    #[derive(Debug, serde::Deserialize)]
    #[serde(tag = "event", rename_all = "snake_case")]
    #[allow(dead_code)]
    enum SchemaOneBody {
        RunStarted { data: serde_json::Value },
        RunResumed { data: serde_json::Value },
    }

    let marker = Event::now(EventBody::RunSchemaUpgraded {
        data: RunSchemaUpgraded { from: 1, to: 2 },
    });
    let line = serde_json::to_string(&marker).expect("serialize marker");
    let error = serde_json::from_str::<SchemaOneEvent>(&line)
        .expect_err("a schema-1 reader must refuse the new event");
    assert!(error.to_string().contains("run_schema_upgraded"), "{error}");

    let EventBody::RunStarted { mut data } = started() else {
        panic!("started() builds a run_started");
    };
    data.schema = 1;
    for chain in &mut data.chains {
        chain.bindings = None;
    }
    let events = vec![Event::now(EventBody::RunStarted { data }), marker];
    let replayed = replay(events, vec!["t1".to_owned()], Path::new("events.jsonl"))
        .expect("the current binary follows the valid 1 -> 2 transition");
    assert_eq!(replayed.started.schema, 1);
}
#[test]
fn a_future_appended_schema_transition_is_refused() {
    let events = vec![
        Event::now(started()),
        Event::now(EventBody::RunSchemaUpgraded {
            data: RunSchemaUpgraded {
                from: SCHEMA_VERSION,
                to: SCHEMA_VERSION + 1,
            },
        }),
    ];
    let error = replay(events, vec!["t1".to_owned()], Path::new("events.jsonl"))
        .expect_err("the opening schema is not the only compatibility boundary");
    assert!(error.to_string().contains("Upgrade"), "{error}");
}
#[test]
fn schema_three_rejects_incomplete_review_identity_without_legacy_defaults() {
    let EventBody::RunStarted { mut data } = started() else {
        panic!("started() builds a run_started");
    };
    data.reviews = None;
    let error = replay(
        vec![Event::now(EventBody::RunStarted { data })],
        vec!["t1".to_owned()],
        Path::new("events.jsonl"),
    )
    .expect_err("schema 3 cannot re-derive a missing reviewer identity");
    assert!(error.to_string().contains("run_started.reviews"), "{error}");

    let EventBody::RunStarted { mut data } = started() else {
        panic!("started() builds a run_started");
    };
    data.reviews
        .as_mut()
        .expect("current start records reviews")
        .pass_timeout_secs = None;
    let error = replay(
        vec![Event::now(EventBody::RunStarted { data })],
        vec!["t1".to_owned()],
        Path::new("events.jsonl"),
    )
    .expect_err("schema 3 cannot inherit a timeout from this binary");
    assert!(error.to_string().contains("pass_timeout_secs"), "{error}");

    let complete = || {
        let EventBody::RunStarted { mut data } = started() else {
            panic!("unexpected variant in test fixture");
        };
        let plan = data.reviews.as_mut().expect("review plan");
        plan.enabled = Some(true);
        plan.alternative_available = Some(false);
        plan.primary = Some(crate::review::PassBinding::new("codex", "gpt-5.6-sol"));
        plan.second_opinion = vec![None];
        Event::now(EventBody::RunStarted { data })
    };

    for missing in ["enabled", "alternative_available", "primary"] {
        let mut json = serde_json::to_value(complete()).expect("serialize");
        json["data"]["reviews"]
            .as_object_mut()
            .expect("review object")
            .remove(missing);
        let event: Event = serde_json::from_value(json).expect("additive field parses");
        let error = replay(
            vec![event],
            vec!["t1".to_owned()],
            Path::new("events.jsonl"),
        )
        .expect_err("schema 3 cannot default away a reviewer identity field");
        assert!(error.to_string().contains("review"), "{missing}: {error}");
    }

    let mut json = serde_json::to_value(complete()).expect("serialize");
    json["data"]["reviews"]["second_opinion"] = serde_json::json!([]);
    let event: Event = serde_json::from_value(json).expect("short vector parses");
    let error = replay(
        vec![event],
        vec!["t1".to_owned()],
        Path::new("events.jsonl"),
    )
    .expect_err("a short pass vector silently removes required task reviews");
    assert!(error.to_string().contains("misaligned"), "{error}");

    let mut undecided = attempt_finished("t1", 1, 0, "small");
    let EventBody::AttemptFinished { data, .. } = &mut undecided else {
        panic!("unexpected variant in test fixture");
    };
    data.failure = Some(FailureRecord {
        kind: FailureKind::GateFailed,
        origin: FailureOrigin::Worker,
        reason: "failed".to_owned(),
        detail: None,
    });
    let error = replay(
        vec![
            Event::now(started()),
            Event::now(attempt_started("t1", 1, 0, "small")),
            Event::now(undecided),
        ],
        vec!["t1".to_owned()],
        Path::new("events.jsonl"),
    )
    .expect_err("schema 3 cannot replay a failed attempt without its decision");
    assert!(
        error.to_string().contains("ladder/parking decision"),
        "{error}"
    );
}
#[test]
fn schema_three_rejects_human_outage_and_review_input_decision_contradictions() {
    let retry = || {
        Some(Box::new(AttemptTransition::Retry(LadderRetry {
            resume: false,
            tier: "small".to_owned(),
            summary: "retry".to_owned(),
            detail: None,
        })))
    };
    let escalate = || {
        Some(Box::new(AttemptTransition::Escalate(LadderEscalated {
            to_rung: 1,
            tier: "small".to_owned(),
            summary: "escalate".to_owned(),
            detail: None,
        })))
    };
    let park = |kind, refund_attempt| {
        let mut question = question("q-special", "t1");
        question.kind = kind;
        Some(Box::new(AttemptParking {
            question,
            refund_attempt,
        }))
    };
    let cases = vec![
        (
            FailureKind::NeedsHuman,
            FailureOrigin::Worker,
            retry(),
            None,
        ),
        (
            FailureKind::NeedsHuman,
            FailureOrigin::Reviewer,
            None,
            park(QuestionKind::Unblock, true),
        ),
        (
            FailureKind::RateLimited,
            FailureOrigin::Worker,
            retry(),
            None,
        ),
        (
            FailureKind::Timeout,
            FailureOrigin::Reviewer,
            escalate(),
            None,
        ),
        (
            FailureKind::ReviewUnavailable,
            FailureOrigin::Reviewer,
            None,
            park(QuestionKind::Unblock, false),
        ),
        (
            FailureKind::ReviewInputTooLarge,
            FailureOrigin::Reviewer,
            retry(),
            None,
        ),
        (
            FailureKind::ReviewInputOpaque,
            FailureOrigin::Worker,
            None,
            park(QuestionKind::Unblock, false),
        ),
    ];

    for (kind, origin, transition, parking) in cases {
        let mut finished = attempt_finished("t1", 1, 0, "small");
        let EventBody::AttemptFinished {
            data,
            transition: recorded_transition,
            parking: recorded_parking,
            prepared_commit,
            ..
        } = &mut finished
        else {
            panic!("unexpected variant in test fixture");
        };
        data.failure = Some(FailureRecord {
            kind,
            origin,
            reason: "special failure".to_owned(),
            detail: None,
        });
        *recorded_transition = transition;
        *recorded_parking = parking;
        *prepared_commit = None;
        let error = replay(
            vec![
                Event::now(started()),
                Event::now(attempt_started("t1", 1, 0, "small")),
                Event::now(finished),
            ],
            vec!["t1".to_owned()],
            Path::new("events.jsonl"),
        )
        .expect_err("schema 3 must reject a policy-contradictory settlement");
        assert!(
            error.to_string().contains("inconsistent with its failure"),
            "{kind:?}/{origin:?}: {error}"
        );
    }
}
#[test]
fn legacy_schema_two_spend_question_without_task_parked_is_unsettled() {
    let mut failed = attempt_finished("t1", 1, 0, "small");
    let EventBody::AttemptFinished {
        data,
        prepared_commit,
        ..
    } = &mut failed
    else {
        panic!("unexpected variant in test fixture");
    };
    data.failure = Some(FailureRecord {
        kind: FailureKind::GateFailed,
        origin: FailureOrigin::Worker,
        reason: "failed".to_owned(),
        detail: None,
    });
    *prepared_commit = None;
    let mut approval = question("q-spend", "t1");
    approval.kind = QuestionKind::ApproveSpend;
    let mut log = vec![
        Event::now(legacy_started()),
        Event::now(attempt_started("t1", 1, 0, "small")),
        Event::now(failed),
        Event::now(EventBody::LadderEscalated {
            task: "t1".to_owned(),
            attempt: 1,
            rung: 0,
            data: LadderEscalated {
                to_rung: 1,
                tier: "small".to_owned(),
                summary: "escalate".to_owned(),
                detail: None,
            },
        }),
        Event::now(EventBody::QuestionRaised {
            task: "t1".to_owned(),
            data: Box::new(QuestionRaised { question: approval }),
        }),
    ];
    let unsettled = legacy_unsettled_failure(2, &log).expect("parking append is missing");
    assert_eq!(
        unsettled.kind,
        LegacyUnsettledFailureKind::MissingSpendParking
    );

    log.push(Event::now(EventBody::TaskParked {
        task: "t1".to_owned(),
        data: TaskParked {
            question: "q-spend".to_owned(),
            refund_attempt: false,
        },
    }));
    assert_eq!(legacy_unsettled_failure(2, &log), None);
}
#[test]
fn schema_three_cannot_commit_a_nonpassing_review_without_a_failure_record() {
    for outcome in [
        ReviewPassOutcome::Passed,
        ReviewPassOutcome::Failed,
        ReviewPassOutcome::Unavailable,
    ] {
        let mut finished = attempt_finished("t1", 1, 0, "small");
        let EventBody::AttemptFinished {
            data,
            prepared_commit: Some(prepared),
            ..
        } = &mut finished
        else {
            panic!("the fixture is a prepared successful settlement");
        };
        data.reviews.push(ReviewRecord {
            pass: "review".to_owned(),
            agent: "codex".to_owned(),
            model: "reviewer".to_owned(),
            adapter: None,
            preflight_cli_version: None,
            effort: None,
            pool: None,
            cost_usd: None,
            outcome,
        });
        let committed = EventBody::TaskCommitted {
            task: "t1".to_owned(),
            data: TaskCommitted {
                sha: prepared.commit_sha.clone(),
                message: prepared.message.clone(),
            },
        };
        let events = [
            started(),
            attempt_started("t1", 1, 0, "small"),
            finished,
            committed,
        ]
        .into_iter()
        .map(|body| Event {
            ts: "2026-09-05T12:00:00Z".to_owned(),
            body,
        })
        .collect();
        let result = replay(events, vec!["t1".to_owned()], Path::new("events.jsonl"));
        match outcome {
            ReviewPassOutcome::Passed => {
                let replayed = result.expect("an otherwise valid approved settlement can commit");
                assert!(matches!(replayed.state.states[0], TaskState::Done(_)));
            }
            ReviewPassOutcome::Failed | ReviewPassOutcome::Unavailable => {
                let error = result.expect_err("a forged approval must not replay to Done");
                assert!(error.to_string().contains("non-passing review"), "{error}");
                assert!(error.to_string().contains("review"), "{error}");
            }
        }
    }
}
#[test]
fn schema_three_accepts_production_review_failures_with_their_recorded_decisions() {
    for (outcome, kind, transition) in [
        (
            ReviewPassOutcome::Failed,
            FailureKind::ReviewFailed,
            AttemptTransition::Retry(LadderRetry {
                resume: false,
                tier: "small".to_owned(),
                summary: "review failed".to_owned(),
                detail: None,
            }),
        ),
        (
            ReviewPassOutcome::Unavailable,
            FailureKind::ReviewUnavailable,
            AttemptTransition::Defer(TaskDeferred {
                reason: "reviewer unavailable".to_owned(),
                defers: 1,
            }),
        ),
    ] {
        let mut finished = attempt_finished("t1", 1, 0, "small");
        let EventBody::AttemptFinished {
            data,
            prepared_commit,
            transition: recorded,
            ..
        } = &mut finished
        else {
            panic!("the fixture is an attempt settlement");
        };
        data.reviews.push(ReviewRecord {
            pass: "review".to_owned(),
            agent: "codex".to_owned(),
            model: "reviewer".to_owned(),
            adapter: None,
            preflight_cli_version: None,
            effort: None,
            pool: None,
            cost_usd: None,
            outcome,
        });
        data.failure = Some(FailureRecord {
            kind,
            origin: FailureOrigin::Reviewer,
            reason: "review did not pass".to_owned(),
            detail: None,
        });
        *prepared_commit = None;
        *recorded = Some(Box::new(transition));
        let events = [started(), attempt_started("t1", 1, 0, "small"), finished]
            .into_iter()
            .map(|body| Event {
                ts: "2026-09-05T12:00:00Z".to_owned(),
                body,
            })
            .collect();
        let replayed = replay(events, vec!["t1".to_owned()], Path::new("events.jsonl"))
            .expect("production review failures remain replayable");
        assert!(!matches!(replayed.state.states[0], TaskState::Done(_)));
        assert_eq!(replayed.state.progress[0].records.len(), 1);
        assert_eq!(
            replayed.state.progress[0].records[0].reviews[0].outcome,
            outcome
        );
    }
}
#[test]
fn schema_three_binds_task_committed_to_the_immediately_prepared_object() {
    let success = attempt_finished("t1", 1, 0, "small");
    let EventBody::AttemptFinished {
        prepared_commit: Some(prepared),
        ..
    } = &success
    else {
        panic!("unexpected variant in test fixture");
    };
    let prepared = (**prepared).clone();
    let committed = EventBody::TaskCommitted {
        task: "t1".to_owned(),
        data: TaskCommitted {
            sha: prepared.commit_sha.clone(),
            message: prepared.message.clone(),
        },
    };
    replay(
        vec![
            Event::now(started()),
            Event::now(attempt_started("t1", 1, 0, "small")),
            Event::now(success.clone()),
            Event::now(committed),
        ],
        vec!["t1".to_owned()],
        Path::new("events.jsonl"),
    )
    .expect("the exact prepared identity closes the settlement");

    let mut wrong_branch = success.clone();
    let EventBody::AttemptFinished {
        prepared_commit: Some(wrong_prepared),
        ..
    } = &mut wrong_branch
    else {
        panic!("unexpected variant in test fixture");
    };
    wrong_prepared.branch_ref = "refs/heads/unrelated".to_owned();
    let branch_error = replay(
        vec![
            Event::now(started()),
            Event::now(attempt_started("t1", 1, 0, "small")),
            Event::now(wrong_branch),
        ],
        vec!["t1".to_owned()],
        Path::new("events.jsonl"),
    )
    .expect_err("the prepared identity cannot substitute another branch");
    assert!(
        branch_error.to_string().contains("branch"),
        "{branch_error}"
    );

    let error = replay(
        vec![
            Event::now(started()),
            Event::now(attempt_started("t1", 1, 0, "small")),
            Event::now(success),
            Event::now(EventBody::TaskCommitted {
                task: "t1".to_owned(),
                data: TaskCommitted {
                    sha: "4".repeat(40),
                    message: prepared.message.clone(),
                },
            }),
        ],
        vec!["t1".to_owned()],
        Path::new("events.jsonl"),
    )
    .expect_err("same subject cannot substitute another commit tree");
    assert!(
        error.to_string().contains("exact prepared commit"),
        "{error}"
    );
}
