#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

#[test]
fn a_pool_that_serves_again_stops_reading_as_exhausted() {
    use crate::events::{AttemptRecord, Event, EventBody, PoolExhausted};
    use crate::ladder::{FailureKind, FailureOrigin};

    let record = |failure: Option<FailureKind>| {
        Event::now(EventBody::AttemptFinished {
            task: "t1".to_owned(),
            attempt: 1,
            rung: 0,
            profile: "p".to_owned(),
            parking: None,
            transition: None,
            prepared_commit: None,
            data: Box::new(AttemptRecord {
                attempt: 1,
                tier: "small".to_owned(),
                model: "m".to_owned(),
                pool: Some("claude-max".to_owned()),
                resumed: false,
                duration: Duration::ZERO,
                cost_usd: None,
                reviews: Vec::new(),
                session_id: None,
                usage: None,
                failure: failure.map(|kind| crate::events::FailureRecord {
                    kind,
                    origin: FailureOrigin::Worker,
                    reason: "r".to_owned(),
                    detail: None,
                }),
            }),
        })
    };
    let signal = Event::now(EventBody::PoolExhausted {
        task: "t1".to_owned(),
        data: PoolExhausted {
            pool: "claude-max".to_owned(),
            agent: "claude-code".to_owned(),
            reset_at: None,
            detail: "5-hour limit reached".to_owned(),
        },
    });

    let obs = observe(&[signal.clone(), record(None)]);
    assert!(obs.exhausted.is_empty(), "{:?}", obs.exhausted);

    let obs = observe(&[signal.clone(), record(Some(FailureKind::GateFailed))]);
    assert!(obs.exhausted.is_empty(), "{:?}", obs.exhausted);

    for still_down in [FailureKind::RateLimited, FailureKind::Interrupted] {
        let obs = observe(&[signal.clone(), record(Some(still_down))]);
        assert!(
            obs.exhausted.contains_key("claude-max"),
            "{still_down:?} must not retire the signal"
        );
    }

    let obs = observe(&[signal.clone(), record(None), signal]);
    assert!(obs.exhausted.contains_key("claude-max"));

    let reviewer_limited = Event::now(EventBody::AttemptFinished {
        task: "t1".to_owned(),
        attempt: 2,
        rung: 0,
        profile: "p".to_owned(),
        parking: None,
        transition: None,
        prepared_commit: None,
        data: Box::new(AttemptRecord {
            attempt: 2,
            tier: "small".to_owned(),
            model: "worker".to_owned(),
            pool: Some("worker-pool".to_owned()),
            resumed: false,
            duration: Duration::ZERO,
            cost_usd: None,
            reviews: vec![
                crate::events::ReviewRecord {
                    pass: "review".to_owned(),
                    agent: "codex".to_owned(),
                    model: "sol".to_owned(),
                    adapter: None,
                    preflight_cli_version: None,
                    effort: None,
                    pool: Some("recovered-reviewer".to_owned()),
                    cost_usd: None,
                    outcome: crate::events::ReviewPassOutcome::Passed,
                },
                crate::events::ReviewRecord {
                    pass: "second-opinion".to_owned(),
                    agent: "claude-code".to_owned(),
                    model: "opus".to_owned(),
                    adapter: None,
                    preflight_cli_version: None,
                    effort: None,
                    pool: Some("limited-reviewer".to_owned()),
                    cost_usd: None,
                    outcome: crate::events::ReviewPassOutcome::Unavailable,
                },
            ],
            session_id: None,
            usage: None,
            failure: Some(crate::events::FailureRecord {
                kind: FailureKind::RateLimited,
                origin: FailureOrigin::Reviewer,
                reason: "review pool limited".to_owned(),
                detail: None,
            }),
        }),
    });
    let mut prior = Observations::default();
    for pool in ["worker-pool", "recovered-reviewer", "limited-reviewer"] {
        prior.exhausted.insert(pool.to_owned(), None);
    }
    let mut events = Vec::new();
    for pool in prior.exhausted.keys() {
        events.push(Event::now(EventBody::PoolExhausted {
            task: "t1".to_owned(),
            data: PoolExhausted {
                pool: pool.clone(),
                agent: "agent".to_owned(),
                reset_at: None,
                detail: "old signal".to_owned(),
            },
        }));
    }
    events.push(reviewer_limited);
    let obs = observe(&events);
    assert!(!obs.exhausted.contains_key("worker-pool"), "{obs:?}");
    assert!(!obs.exhausted.contains_key("recovered-reviewer"), "{obs:?}");
    assert!(obs.exhausted.contains_key("limited-reviewer"), "{obs:?}");
}

#[test]
fn a_later_rate_limit_keeps_the_reset_its_pool_exhausted_recorded() {
    use crate::events::{AttemptRecord, Event, EventBody, PoolExhausted};
    use crate::ladder::{FailureKind, FailureOrigin};

    let record = |attempt: u32, failure: Option<FailureKind>| {
        Event::now(EventBody::AttemptFinished {
            task: "t1".to_owned(),
            attempt,
            rung: 0,
            profile: "p".to_owned(),
            parking: None,
            transition: None,
            prepared_commit: None,
            data: Box::new(AttemptRecord {
                attempt,
                tier: "small".to_owned(),
                model: "m".to_owned(),
                pool: Some("claude-max".to_owned()),
                resumed: false,
                duration: Duration::ZERO,
                cost_usd: None,
                reviews: Vec::new(),
                session_id: None,
                usage: None,
                failure: failure.map(|kind| crate::events::FailureRecord {
                    kind,
                    origin: FailureOrigin::Worker,
                    reason: "You've hit your 5-hour limit · resets 5:30am (UTC)".to_owned(),
                    detail: None,
                }),
            }),
        })
    };
    let signal = Event::now(EventBody::PoolExhausted {
        task: "t1".to_owned(),
        data: PoolExhausted {
            pool: "claude-max".to_owned(),
            agent: "claude-code".to_owned(),
            reset_at: Some("2026-08-09T05:30:00Z".to_owned()),
            detail: "You've hit your 5-hour limit · resets 5:30am (UTC)".to_owned(),
        },
    });
    let obs = observe(&[record(1, Some(FailureKind::RateLimited))]);
    assert_eq!(obs.exhausted.get("claude-max"), Some(&None), "{obs:?}");

    let mut events = vec![
        record(1, Some(FailureKind::RateLimited)),
        signal,
        record(2, Some(FailureKind::RateLimited)),
    ];

    let obs = observe(&events);
    assert_eq!(
        obs.exhausted.get("claude-max"),
        Some(&Some("2026-08-09T05:30:00Z".to_owned())),
        "a deferral's rate limit must not erase the reset the outage recorded: {:?}",
        obs.exhausted
    );

    events.push(record(3, None));
    let obs = observe(&events);
    assert!(obs.exhausted.is_empty(), "{:?}", obs.exhausted);
}

#[test]
fn a_later_pool_exhausted_with_a_different_reset_replaces_the_earlier_one() {
    use crate::events::{AttemptRecord, Event, EventBody, PoolExhausted};
    use crate::ladder::{FailureKind, FailureOrigin};

    let signal = |reset_at: &str, detail: &str| {
        Event::now(EventBody::PoolExhausted {
            task: "t1".to_owned(),
            data: PoolExhausted {
                pool: "claude-max".to_owned(),
                agent: "claude-code".to_owned(),
                reset_at: Some(reset_at.to_owned()),
                detail: detail.to_owned(),
            },
        })
    };
    let rate_limited = Event::now(EventBody::AttemptFinished {
        task: "t1".to_owned(),
        attempt: 2,
        rung: 0,
        profile: "p".to_owned(),
        parking: None,
        transition: None,
        prepared_commit: None,
        data: Box::new(AttemptRecord {
            attempt: 2,
            tier: "small".to_owned(),
            model: "m".to_owned(),
            pool: Some("claude-max".to_owned()),
            resumed: false,
            duration: Duration::ZERO,
            cost_usd: None,
            reviews: Vec::new(),
            session_id: None,
            usage: None,
            failure: Some(crate::events::FailureRecord {
                kind: FailureKind::RateLimited,
                origin: FailureOrigin::Worker,
                reason: "You've hit your weekly limit · resets Nov 14, 5pm (UTC)".to_owned(),
                detail: None,
            }),
        }),
    });
    let five_hour = signal(
        "2026-11-14T05:30:00Z",
        "You've hit your 5-hour limit · resets 5:30am (UTC)",
    );
    let weekly = signal(
        "2026-11-14T17:00:00Z",
        "You've hit your weekly limit · resets Nov 14, 5pm (UTC)",
    );

    let obs = observe(&[five_hour.clone(), rate_limited.clone(), weekly.clone()]);
    assert_eq!(
        obs.exhausted.get("claude-max"),
        Some(&Some("2026-11-14T17:00:00Z".to_owned())),
        "the latest signal's reset wins over the one it replaced: {:?}",
        obs.exhausted
    );

    let obs = observe(&[
        five_hour.clone(),
        rate_limited.clone(),
        weekly,
        rate_limited.clone(),
    ]);
    assert_eq!(
        obs.exhausted.get("claude-max"),
        Some(&Some("2026-11-14T17:00:00Z".to_owned())),
        "a rate limit after the second signal keeps that signal's reset: {:?}",
        obs.exhausted
    );

    let obs = observe(&[five_hour, rate_limited]);
    assert_eq!(
        obs.exhausted.get("claude-max"),
        Some(&Some("2026-11-14T05:30:00Z".to_owned())),
        "before the second signal, the first one's reset stands: {:?}",
        obs.exhausted
    );
}

#[test]
fn a_rate_limited_claude_code_worker_failure_naming_a_reset_answers_that_pool_and_reset() {
    let answer = pool_exhausted_to_record(
        &rate_limited(FIVE_HOUR_LIMIT),
        &settled(Some("claude-max"), Vec::new()),
        crate::agent::claude::ADAPTER_ID,
        &BTreeMap::new(),
        NOV_11_2026_AT_3AM,
    );
    assert_eq!(
        answer,
        Some(PoolExhausted {
            pool: "claude-max".to_owned(),
            agent: "claude-code".to_owned(),
            reset_at: Some("2026-11-11T05:30:00Z".to_owned()),
            detail: FIVE_HOUR_LIMIT.to_owned(),
        })
    );
}

#[test]
fn a_pool_already_recorded_with_the_same_reset_answers_no_pool_exhausted() {
    let recorded = BTreeMap::from([(
        "claude-max".to_owned(),
        Some("2026-11-11T05:30:00Z".to_owned()),
    )]);
    let answer = pool_exhausted_to_record(
        &rate_limited(FIVE_HOUR_LIMIT),
        &settled(Some("claude-max"), Vec::new()),
        crate::agent::claude::ADAPTER_ID,
        &recorded,
        NOV_11_2026_AT_3AM,
    );
    assert_eq!(answer, None);
}

#[test]
fn a_pool_already_recorded_with_a_different_reset_answers_one_with_the_new_reset() {
    let recorded = BTreeMap::from([(
        "claude-max".to_owned(),
        Some("2026-11-11T05:30:00Z".to_owned()),
    )]);
    let answer = pool_exhausted_to_record(
        &rate_limited(FABLE_LIMIT),
        &settled(Some("claude-max"), Vec::new()),
        crate::agent::claude::ADAPTER_ID,
        &recorded,
        NOV_11_2026_AT_3AM,
    );
    assert_eq!(
        answer,
        Some(PoolExhausted {
            pool: "claude-max".to_owned(),
            agent: "claude-code".to_owned(),
            reset_at: Some("2026-11-14T09:00:00Z".to_owned()),
            detail: FABLE_LIMIT.to_owned(),
        })
    );
}

#[test]
fn a_rate_limited_reviewer_failure_takes_the_last_reviews_pool_and_agent() {
    let record = settled(
        Some("worker-pool"),
        vec![
            review_on("codex", Some("recovered-reviewer")),
            review_on("claude-code", Some("limited-reviewer")),
        ],
    );
    let answer = pool_exhausted_to_record(
        &rate_limited(FIVE_HOUR_LIMIT).from_reviewer(),
        &record,
        "codex",
        &BTreeMap::new(),
        NOV_11_2026_AT_3AM,
    );
    assert_eq!(
        answer,
        Some(PoolExhausted {
            pool: "limited-reviewer".to_owned(),
            agent: "claude-code".to_owned(),
            reset_at: Some("2026-11-11T05:30:00Z".to_owned()),
            detail: FIVE_HOUR_LIMIT.to_owned(),
        })
    );
}

#[test]
fn a_rate_limited_failure_naming_no_pool_answers_no_pool_exhausted() {
    let worker = rate_limited(FIVE_HOUR_LIMIT);
    let reviewer = rate_limited(FIVE_HOUR_LIMIT).from_reviewer();
    for (failure, record) in [
        (&worker, settled(None, Vec::new())),
        (&reviewer, settled(Some("worker-pool"), Vec::new())),
        (
            &reviewer,
            settled(
                Some("worker-pool"),
                vec![
                    review_on("claude-code", Some("earlier-reviewer")),
                    review_on("claude-code", None),
                ],
            ),
        ),
    ] {
        let answer = pool_exhausted_to_record(
            failure,
            &record,
            crate::agent::claude::ADAPTER_ID,
            &BTreeMap::new(),
            NOV_11_2026_AT_3AM,
        );
        assert_eq!(answer, None, "{failure:?} on {record:?}");
    }
}

#[test]
fn a_rate_limited_non_claude_agent_answers_a_pool_exhausted_with_no_reset() {
    let answer = pool_exhausted_to_record(
        &rate_limited(FIVE_HOUR_LIMIT),
        &settled(Some("codex-pro"), Vec::new()),
        "codex",
        &BTreeMap::new(),
        NOV_11_2026_AT_3AM,
    );
    assert_eq!(
        answer,
        Some(PoolExhausted {
            pool: "codex-pro".to_owned(),
            agent: "codex".to_owned(),
            reset_at: None,
            detail: FIVE_HOUR_LIMIT.to_owned(),
        })
    );
}

#[test]
fn a_failure_that_is_not_rate_limited_answers_no_pool_exhausted() {
    for kind in [
        FailureKind::AgentError,
        FailureKind::GateFailed,
        FailureKind::ReviewUnavailable,
        FailureKind::Interrupted,
    ] {
        let answer = pool_exhausted_to_record(
            &AttemptFailure::new(kind, FIVE_HOUR_LIMIT),
            &settled(Some("claude-max"), Vec::new()),
            crate::agent::claude::ADAPTER_ID,
            &BTreeMap::new(),
            NOV_11_2026_AT_3AM,
        );
        assert_eq!(answer, None, "{kind:?}");
    }
}

#[test]
fn a_topology_log_holds_each_pool_at_the_reset_its_pool_exhausted_recorded() {
    let limited = || {
        finished(failed(
            settled(Some("claude-max"), Vec::new()),
            FailureKind::RateLimited,
            FailureOrigin::Worker,
        ))
    };
    let events = [
        signalled("claude-max", Some(FIVE_THIRTY)),
        limited(),
        limited(),
    ];
    assert_eq!(
        exhausted_pools_of(&events),
        exhausted(&[("claude-max", Some(FIVE_THIRTY))]),
        "a later rate-limited settlement with no signal of its own keeps the reset"
    );
    let events = [
        signalled("claude-max", Some(FIVE_THIRTY)),
        limited(),
        signalled("claude-max", Some(NOV_14_AT_9AM)),
        limited(),
    ];
    assert_eq!(
        exhausted_pools_of(&events),
        exhausted(&[("claude-max", Some(NOV_14_AT_9AM))]),
        "a later signal naming a different reset replaces the earlier one"
    );
}

#[test]
fn a_topology_log_ending_in_pool_exhausted_holds_that_pool_at_that_reset() {
    for events in [
        vec![signalled("claude-max", Some(FIVE_THIRTY))],
        vec![
            signalled("claude-max", Some(FIVE_THIRTY)),
            interrupted(ALPHA),
        ],
    ] {
        assert_eq!(
            exhausted_pools_of(&events),
            exhausted(&[("claude-max", Some(FIVE_THIRTY))]),
            "{events:?}"
        );
    }
}

#[test]
fn a_pool_exhausted_is_recorded_after_its_own_attempt_retires_the_pools_it_served() {
    let record = failed(
        settled(
            Some("claude-max"),
            vec![review_on(
                crate::agent::claude::ADAPTER_ID,
                Some("claude-max"),
            )],
        ),
        FailureKind::RateLimited,
        FailureOrigin::Reviewer,
    );
    let events = [signalled("claude-max", Some(FIVE_THIRTY)), finished(record)];
    assert_eq!(
        exhausted_pools_of(&events),
        exhausted(&[("claude-max", Some(FIVE_THIRTY))]),
        "the worker served on the pool its reviewer was then refused on; the live run retires \
         the worker's pool before it writes the reviewer's signal, so the signal stands"
    );
}

#[test]
fn a_rate_limited_settlement_with_no_pool_exhausted_marks_its_pool_with_no_reset() {
    let events = [finished(failed(
        settled(Some("codex-pro"), Vec::new()),
        FailureKind::RateLimited,
        FailureOrigin::Worker,
    ))];
    assert_eq!(
        exhausted_pools_of(&events),
        exhausted(&[("codex-pro", None)])
    );
}

#[test]
fn a_later_attempt_the_pool_served_retires_its_signal_settled_or_promoted() {
    let signal = || signalled("claude-max", Some(FIVE_THIRTY));
    let limited = || {
        finished(failed(
            settled(Some("claude-max"), Vec::new()),
            FailureKind::RateLimited,
            FailureOrigin::Worker,
        ))
    };
    let gate_failed = finished(failed(
        settled(Some("claude-max"), Vec::new()),
        FailureKind::GateFailed,
        FailureOrigin::Worker,
    ));
    let promoted = prepared(settled(Some("claude-max"), Vec::new()));
    for served in [gate_failed, promoted] {
        let events = [signal(), limited(), served.clone()];
        assert_eq!(
            exhausted_pools_of(&events),
            BTreeMap::new(),
            "{}",
            served.body.kind()
        );
    }
}
