#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

#[test]
fn run_resumed_clears_the_prior_terminal_marker() {
    let mut state = RunState::new(vec!["t1".to_owned()]);
    state.apply(&Event::now(EventBody::RunFinished {
        data: RunFinished {
            outcome: RunOutcome::Parked,
            halted_at: None,
            committed: 0,
            parked: 1,
        },
    }));
    assert!(state.finished.is_some());

    state.apply(&Event::now(EventBody::RunResumed {
        data: RunResumed {
            head_sha: "abc".to_owned(),
            interrupted_attempts: 0,
            discarded: Vec::new(),
            gates: None,
            effort_policy: None,
            reviews: None,
            chains: None,
            normalized_plan_digest: None,
        },
    }));
    assert_eq!(state.finished, None);
}
#[test]
fn a_log_without_a_beginning_cannot_be_verified() {
    let events = vec![Event::now(attempt_started("t1", 1, 0, "small"))];
    let err = replay(events, vec!["t1".to_owned()], Path::new("events.jsonl"))
        .expect_err("no run_started");
    assert!(err.to_string().contains("run_started"), "got: {err}");
}
#[test]
fn an_interrupted_attempt_is_recorded_but_does_not_spend_the_rung() {
    let events = vec![
        Event::now(started()),
        Event::now(attempt_started("t1", 1, 0, "small")),
    ];
    let mut replayed =
        replay(events, vec!["t1".to_owned()], Path::new("events.jsonl")).expect("replay");
    assert_eq!(replayed.state.settle_interrupted(), 1);

    let progress = &replayed.state.progress[0];
    assert_eq!(progress.attempts, 1, "the attempt happened");
    assert_eq!(
        progress.attempts_on_rung, 0,
        "but nothing judged it, so the rung's allowance is intact"
    );
    assert_eq!(progress.rung, 0, "and it did not escalate");
    assert!(
        progress.session.is_none(),
        "§14: the session is not trusted"
    );
    assert!(!progress.resume_next);
    assert!(progress.in_flight.is_none(), "settled");

    let record = progress.records.last().expect("a ledger line");
    assert_eq!(
        record.failure.as_ref().map(|f| f.kind),
        Some(FailureKind::Interrupted)
    );
    assert_eq!(record.cost_usd, None, "unknown spend stays unknown");
    assert_eq!(
        replayed.state.states[0],
        TaskState::Pending,
        "the scheduler picks it straight back up"
    );
}
#[test]
fn a_finished_attempt_leaves_nothing_in_flight() {
    let events = vec![
        Event::now(started()),
        Event::now(attempt_started("t1", 1, 0, "small")),
        Event::now(attempt_finished("t1", 1, 0, "small")),
    ];
    let mut replayed =
        replay(events, vec!["t1".to_owned()], Path::new("events.jsonl")).expect("replay");
    assert_eq!(replayed.state.settle_interrupted(), 0);
    assert_eq!(replayed.state.progress[0].records.len(), 1);
    assert_eq!(replayed.state.progress[0].attempts_on_rung, 1);
    assert_eq!(
        replayed.state.progress[0].session.as_deref(),
        Some("s0"),
        "a live session survives within one process"
    );
}
#[test]
fn resume_repairs_each_attempt_settlement_transition_prefix() {
    let cases = [
        AttemptTransition::Retry(LadderRetry {
            resume: true,
            tier: "small".to_owned(),
            summary: "retry".to_owned(),
            detail: Some("fix it".to_owned()),
        }),
        AttemptTransition::Escalate(LadderEscalated {
            to_rung: 1,
            tier: "small".to_owned(),
            summary: "escalate".to_owned(),
            detail: None,
        }),
        AttemptTransition::Defer(TaskDeferred {
            reason: "outage".to_owned(),
            defers: 1,
        }),
        AttemptTransition::Fail(TaskFailed {
            kind: FailureKind::NoChain,
            reason: "no chain".to_owned(),
            halts_run: true,
        }),
    ];

    for transition in cases {
        let mut finished = attempt_finished("t1", 1, 0, "small");
        let EventBody::AttemptFinished {
            data,
            transition: recorded,
            prepared_commit,
            ..
        } = &mut finished
        else {
            panic!("unexpected variant in test fixture");
        };
        data.failure = Some(FailureRecord {
            kind: match &transition {
                AttemptTransition::Defer(_) => FailureKind::RateLimited,
                AttemptTransition::Fail(data) => data.kind,
                _ => FailureKind::GateFailed,
            },
            origin: FailureOrigin::Worker,
            reason: "settled".to_owned(),
            detail: None,
        });
        *prepared_commit = None;
        *recorded = Some(Box::new(transition.clone()));
        let replayed = replay(
            vec![
                Event::now(started()),
                Event::now(attempt_started("t1", 1, 0, "small")),
                Event::now(finished),
            ],
            vec!["t1".to_owned()],
            Path::new("events.jsonl"),
        )
        .expect("the settlement prefix is complete on its own");
        let progress = &replayed.state.progress[0];
        match transition {
            AttemptTransition::Retry(_) => {
                assert_eq!(replayed.state.states[0], TaskState::Pending);
                assert!(progress.resume_next);
                assert_eq!(progress.feedback.len(), 1);
            }
            AttemptTransition::Escalate(_) => {
                assert_eq!(progress.rung, 1);
                assert_eq!(progress.attempts_on_rung, 0);
                assert!(progress.session.is_none());
            }
            AttemptTransition::Defer(_) => {
                assert_eq!(replayed.state.states[0], TaskState::Deferred);
                assert_eq!(progress.attempts_on_rung, 0);
                assert_eq!(progress.defers, 1);
            }
            AttemptTransition::Fail(_) => {
                assert!(matches!(replayed.state.states[0], TaskState::Failed { .. }));
                assert_eq!(replayed.state.halted_at.as_deref(), Some("t1"));
            }
        }
    }
}
#[test]
fn defer_then_sessionless_fresh_attempt_never_resumes_stale_session() {
    let mut first = attempt_finished("t1", 1, 0, "small");
    let EventBody::AttemptFinished { data, .. } = &mut first else {
        panic!("unexpected variant in test fixture");
    };
    data.session_id = Some("stale-session".to_owned());

    let mut second = attempt_finished("t1", 2, 0, "small");
    let EventBody::AttemptFinished {
        data,
        transition,
        prepared_commit,
        ..
    } = &mut second
    else {
        panic!("unexpected variant in test fixture");
    };
    data.session_id = None;
    data.failure = Some(FailureRecord {
        kind: FailureKind::GateFailed,
        origin: FailureOrigin::Worker,
        reason: "failed without a session".to_owned(),
        detail: None,
    });
    *prepared_commit = None;
    *transition = Some(Box::new(AttemptTransition::Retry(LadderRetry {
        resume: false,
        tier: "small".to_owned(),
        summary: "retry fresh".to_owned(),
        detail: None,
    })));

    let replayed = replay(
        vec![
            Event::now(legacy_started()),
            Event::now(attempt_started("t1", 1, 0, "small")),
            Event::now(first),
            Event::now(EventBody::TaskDeferred {
                task: "t1".to_owned(),
                data: TaskDeferred {
                    reason: "review outage".to_owned(),
                    defers: 1,
                },
            }),
            Event::now(attempt_started("t1", 2, 0, "small")),
            Event::now(second),
        ],
        vec!["t1".to_owned()],
        Path::new("events.jsonl"),
    )
    .expect("replay");
    assert!(replayed.state.progress[0].session.is_none());
    assert!(!replayed.state.progress[0].resume_next);
}
#[test]
fn atomic_attempt_parking_discards_the_finished_sessions_tree_identity() {
    let mut finished = attempt_finished("t1", 1, 0, "small");
    let EventBody::AttemptFinished {
        data,
        parking,
        prepared_commit,
        ..
    } = &mut finished
    else {
        panic!("the helper always returns an attempt settlement");
    };
    data.failure = Some(FailureRecord {
        kind: FailureKind::ReviewInputTooLarge,
        origin: FailureOrigin::Reviewer,
        reason: "too large".to_owned(),
        detail: None,
    });
    *prepared_commit = None;
    *parking = Some(Box::new(AttemptParking {
        question: question("q-parked", "t1"),
        refund_attempt: false,
    }));
    let events = vec![
        Event::now(started()),
        Event::now(attempt_started("t1", 1, 0, "small")),
        Event::now(finished),
    ];
    let replayed =
        replay(events, vec!["t1".to_owned()], Path::new("events.jsonl")).expect("replay");

    let progress = &replayed.state.progress[0];
    assert!(
        progress.session.is_none(),
        "parking discarded the tree, so its session cannot be resumed"
    );
    assert!(!progress.resume_next);
    assert_eq!(
        replayed.state.states[0],
        TaskState::AwaitingInput(QuestionId::from("q-parked"))
    );
    assert_eq!(replayed.state.open_questions().len(), 1);
}
#[test]
fn resuming_drops_the_session_and_wakes_deferred_work() {
    let events = vec![
        Event::now(legacy_started()),
        Event::now(attempt_started("t1", 1, 0, "small")),
        Event::now(attempt_finished("t1", 1, 0, "small")),
        Event::now(EventBody::TaskDeferred {
            task: "t1".to_owned(),
            data: TaskDeferred {
                reason: "rate limited".to_owned(),
                defers: 1,
            },
        }),
        Event::now(EventBody::RunResumed {
            data: RunResumed {
                head_sha: "abc".to_owned(),
                interrupted_attempts: 0,
                discarded: Vec::new(),
                gates: None,
                effort_policy: None,
                reviews: None,
                chains: None,
                normalized_plan_digest: None,
            },
        }),
    ];
    let replayed =
        replay(events, vec!["t1".to_owned()], Path::new("events.jsonl")).expect("replay");
    assert!(replayed.state.progress[0].session.is_none());
    assert!(!replayed.state.progress[0].resume_next);
    assert_eq!(
        replayed.state.states[0],
        TaskState::Pending,
        "the wait already happened; do not wait again"
    );
    assert_eq!(replayed.resumes, 1);
}
#[test]
fn answering_unparks_the_task_and_carries_the_operators_words() {
    let events = vec![
        Event::now(legacy_started()),
        Event::now(attempt_started("t1", 1, 0, "small")),
        Event::now(attempt_finished("t1", 1, 0, "small")),
        Event::now(EventBody::QuestionRaised {
            task: "t1".to_owned(),
            data: Box::new(QuestionRaised {
                question: question("q-1", "t1"),
            }),
        }),
        Event::now(EventBody::TaskParked {
            task: "t1".to_owned(),
            data: TaskParked {
                question: "q-1".to_owned(),
                refund_attempt: false,
            },
        }),
        Event::now(EventBody::QuestionAnswered {
            data: QuestionAnswered {
                question: QuestionId::from("q-1"),
                answer: Answer::Answered {
                    text: "write it in src/widget.rs".to_owned(),
                },
                decline_halts_run: None,
                via: "answer-file".to_owned(),
            },
        }),
    ];
    let replayed =
        replay(events, vec!["t1".to_owned()], Path::new("events.jsonl")).expect("replay");
    assert_eq!(replayed.state.states[0], TaskState::Pending, "un-parked");

    let progress = &replayed.state.progress[0];
    assert_eq!(
        progress.attempts_on_rung, 0,
        "an Unblock answer buys a fresh allowance on the same rung"
    );
    assert!(
        progress.session.is_none(),
        "a parked tree has no live session"
    );
    assert!(!progress.resume_next, "never resume out of a park (§14)");
    let last = progress.feedback.last().expect("the answer is feedback");
    assert!(last.human, "labelled as an instruction, not quoted data");
    assert_eq!(last.detail.as_deref(), Some("write it in src/widget.rs"));
    assert!(replayed.state.open_questions().is_empty());
}
#[test]
fn an_answer_that_arrives_twice_is_applied_once() {
    let mut state = RunState::new(vec!["t1".to_owned()]);
    state.apply(&Event::now(EventBody::QuestionRaised {
        task: "t1".to_owned(),
        data: Box::new(QuestionRaised {
            question: question("q-1", "t1"),
        }),
    }));
    state.apply(&Event::now(EventBody::TaskParked {
        task: "t1".to_owned(),
        data: TaskParked {
            question: "q-1".to_owned(),
            refund_attempt: false,
        },
    }));
    let answered = Event::now(EventBody::QuestionAnswered {
        data: QuestionAnswered {
            question: QuestionId::from("q-1"),
            answer: Answer::Answered {
                text: "once".to_owned(),
            },
            decline_halts_run: None,
            via: "terminal".to_owned(),
        },
    });
    state.apply(&answered);
    state.apply(&answered);
    assert_eq!(state.progress[0].feedback.len(), 1);
}
#[test]
fn a_decline_leaves_the_task_to_the_failure_event() {
    let mut state = RunState::new(vec!["t1".to_owned()]);
    state.apply(&Event::now(EventBody::QuestionRaised {
        task: "t1".to_owned(),
        data: Box::new(QuestionRaised {
            question: question("q-1", "t1"),
        }),
    }));
    state.apply(&Event::now(EventBody::TaskParked {
        task: "t1".to_owned(),
        data: TaskParked {
            question: "q-1".to_owned(),
            refund_attempt: false,
        },
    }));
    state.apply(&Event::now(EventBody::QuestionAnswered {
        data: QuestionAnswered {
            question: QuestionId::from("q-1"),
            answer: Answer::Declined,
            decline_halts_run: Some(true),
            via: "terminal".to_owned(),
        },
    }));
    assert!(state.questions[0].answer.is_some(), "recorded");
    assert!(
        matches!(state.states[0], TaskState::AwaitingInput(_)),
        "still parked until task_failed says otherwise"
    );

    state.apply(&Event::now(EventBody::TaskFailed {
        task: "t1".to_owned(),
        data: TaskFailed {
            kind: FailureKind::Declined,
            reason: "declined at the human rung".to_owned(),
            halts_run: true,
        },
    }));
    assert!(matches!(state.states[0], TaskState::Failed { .. }));
    assert_eq!(state.halted_at.as_deref(), Some("t1"));
}
#[test]
fn the_first_failure_keeps_the_halt_label() {
    let mut state = RunState::new(vec!["t1".to_owned(), "t2".to_owned()]);
    for task in ["t1", "t2"] {
        state.apply(&Event::now(EventBody::TaskFailed {
            task: task.to_owned(),
            data: TaskFailed {
                kind: FailureKind::GateFailed,
                reason: "no".to_owned(),
                halts_run: true,
            },
        }));
    }

    assert_eq!(
        state.halted_at.as_deref(),
        Some("t1"),
        "a later failure must not relabel the cause"
    );
}
#[test]
fn escalation_moves_to_the_recorded_rung_and_starts_cold() {
    let mut state = RunState::new(vec!["t1".to_owned()]);
    state.apply(&Event::now(attempt_started("t1", 1, 0, "small")));
    state.apply(&Event::now(attempt_finished("t1", 1, 0, "small")));
    state.apply(&Event::now(EventBody::LadderEscalated {
        task: "t1".to_owned(),
        attempt: 1,
        rung: 0,
        data: LadderEscalated {
            to_rung: 1,
            tier: "small".to_owned(),
            summary: "empty diff".to_owned(),
            detail: None,
        },
    }));
    let progress = &state.progress[0];
    assert_eq!(progress.rung, 1);
    assert_eq!(progress.attempts_on_rung, 0);
    assert!(progress.session.is_none(), "a new rung is a new session");
    assert!(!progress.resume_next);
    assert_eq!(progress.feedback.len(), 1, "the history travels with it");
}
