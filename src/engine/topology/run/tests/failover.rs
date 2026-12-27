use super::*;

#[test]
fn the_serving_pool_is_the_first_in_file_order_no_signal_holds_exhausted() {
    const AHEAD: Option<&str> = Some("2026-11-11T05:30:00Z");
    const PASSED_BY_THE_MARGIN: Option<&str> = Some("2026-11-11T02:58:00Z");
    const PASSED_SHORT_OF_THE_MARGIN: Option<&str> = Some("2026-11-11T02:58:01Z");
    const ON_NO_SUCH_DAY: Option<&str> = Some("2026-02-31T01:00:00Z");
    type Held = [(&'static str, Option<&'static str>)];

    let candidates = ["a".to_owned(), "b".to_owned(), "c".to_owned()];
    let now = unix_seconds_of(&RunClock.now_rfc3339()).expect("`RunClock` reads as UTC");
    assert_eq!(
        PASSED_BY_THE_MARGIN
            .and_then(unix_seconds_of)
            .map(|reset| reset + crate::interaction::RESET_WAIT_MARGIN.as_secs()),
        Some(now),
        "the passed reset is `RESET_WAIT_MARGIN` behind the clock to the second, so it is the \
         boundary the rule's `at or before` is about"
    );

    let cases: [(&str, &Held, &str); 9] = [
        ("nothing is held", &[], "a"),
        ("`a` is held", &[("a", AHEAD)], "b"),
        ("`a` and `b` are held", &[("a", AHEAD), ("b", None)], "c"),
        (
            "a pool that is not a candidate is held",
            &[("claude-max", AHEAD)],
            "a",
        ),
        (
            "all three are held, and `b`'s reset passed by the margin",
            &[("a", AHEAD), ("b", PASSED_BY_THE_MARGIN), ("c", AHEAD)],
            "b",
        ),
        (
            "all three are held, and `b`'s reset passed one second short of the margin",
            &[
                ("a", AHEAD),
                ("b", PASSED_SHORT_OF_THE_MARGIN),
                ("c", AHEAD),
            ],
            "a",
        ),
        (
            "all three are held, and no reset has passed",
            &[("a", AHEAD), ("b", AHEAD), ("c", AHEAD)],
            "a",
        ),
        (
            "all three are held, and no reset is known",
            &[("a", None), ("b", None), ("c", None)],
            "a",
        ),
        (
            "all three are held, and `b`'s reset is on a day its month lacks",
            &[("a", AHEAD), ("b", ON_NO_SUCH_DAY), ("c", AHEAD)],
            "a",
        ),
    ];
    for (case, held, expected) in cases {
        let held: BTreeMap<String, Option<String>> = held
            .iter()
            .map(|(pool, reset)| ((*pool).to_owned(), reset.map(str::to_owned)))
            .collect();
        assert_eq!(
            serving_pool(&candidates, &held, now).map(String::as_str),
            Some(expected),
            "{case}: {held:?}"
        );
    }

    assert_eq!(
        serving_pool(&[], &BTreeMap::new(), now),
        None,
        "an agent with no pool binds none"
    );
}

fn on_two_claude_max_pools(
    tag: &str,
    tasks: &[crate::engine::topology::scaffold::WideTask],
    limited: &[(TaskKey, GenerationId, &'static str)],
    failing_gates: &[(u32, u32)],
) -> crate::engine::topology::scaffold::Wide {
    use crate::engine::topology::scaffold::{AGENT, Wide, WidePlans};

    Wide::started_with(
        tag,
        tasks,
        1,
        WidePlans {
            pools: vec![
                (AGENT, Some("claude-max".to_owned())),
                (AGENT, Some("claude-max-2".to_owned())),
            ],
            ..WidePlans::default()
        },
        limited_runner(tasks, limited, failing_gates),
    )
}

fn served_steps_until_settled(
    wide: &mut crate::engine::topology::scaffold::Wide,
    key: TaskKey,
    hooks: &mut dyn TopologyHooks,
) -> Vec<Progress> {
    use crate::engine::topology::scaffold::ScaffoldAdapters;

    let mut steps = Vec::new();
    while steps.len() < 64 {
        let progress = step_answered_by(wide, ScaffoldAdapters::new(), hooks);
        let settled = matches!(&progress, Progress::Settled { key: of, .. } if *of == key);
        steps.push(progress);
        if settled {
            return steps;
        }
    }
    panic!("task {key} settled no attempt in 64 steps: {steps:?}");
}

fn limited_once_on_two_pools(
    tag: &str,
    failing_gates: &[(u32, u32)],
) -> crate::engine::topology::scaffold::Wide {
    use crate::engine::topology::scaffold::{ScaffoldAdapters, WideTask};

    let mut wide = on_two_claude_max_pools(
        tag,
        &[WideTask::independent("alpha")],
        &[(TaskKey(0), GenerationId(0), FIVE_HOUR_LIMIT)],
        failing_gates,
    );
    let mut hooks = wide.env.hooks();
    let limited = step_answered_by(&mut wide, ScaffoldAdapters::rate_limiting(), &mut hooks);
    assert!(
        matches!(
            limited,
            Progress::Settled {
                key: TaskKey(0),
                accepted: false,
                ..
            }
        ),
        "{tag}: generation 0 is rate limited: {limited:?}"
    );
    assert_eq!(
        pools_exhausted(&wide),
        [signal("2026-11-11T05:30:00Z")],
        "{tag}: the limit is signalled on `claude-max`, the first pool of the agent"
    );
    wide
}

fn last_settlement(
    wide: &crate::engine::topology::scaffold::Wide,
    key: TaskKey,
) -> Option<AttemptSettlement> {
    wide.env
        .durable_events()
        .into_iter()
        .rev()
        .find_map(|event| match event.body {
            TopologyEventBody::AttemptFinished { data } if data.key == key => Some(data.settlement),
            _ => None,
        })
}

const LIMIT_RESET_A_MINUTE_AGO: &str = "You've hit your 5-hour limit · resets 2:59am (UTC)";

const SEVEN_AM_LIMIT: &str = "You've hit your 5-hour limit · resets 7am (UTC)";

#[test]
fn a_task_dispatched_again_after_a_rate_limit_binds_the_next_pool_of_its_agent_in_a_fresh_session()
{
    let mut wide = limited_once_on_two_pools("serving-pool-next-of-agent", &[]);
    let mut hooks = wide.env.hooks();
    let steps = served_steps_until_settled(&mut wide, TaskKey(0), &mut hooks);
    assert!(
        matches!(
            steps.last(),
            Some(Progress::Settled {
                key: TaskKey(0),
                accepted: true,
                ..
            })
        ),
        "the task's next generation is served and accepted, after any wait: {steps:?}"
    );

    let started = attempts_started(&wide, TaskKey(0));
    assert_eq!(
        started
            .iter()
            .map(|attempt| (
                attempt.generation,
                attempt.attempt,
                attempt.pool.as_deref(),
                attempt.resume_session.as_ref(),
            ))
            .collect::<Vec<_>>(),
        [
            (GenerationId(0), AttemptNumber(1), Some("claude-max"), None),
            (
                GenerationId(1),
                AttemptNumber(1),
                Some("claude-max-2"),
                None
            ),
        ],
        "generation 0 on the agent's first pool, and generation 1 on its next one while a signal \
         holds the first exhausted, each in a fresh session: {steps:?}"
    );
    let [first, second] = started.as_slice() else {
        panic!("exactly two attempts started: {started:?}");
    };
    assert_eq!(
        first.binding, second.binding,
        "the pool moved and the binding did not: the same agent, model and effort on both"
    );
}

#[test]
fn a_retained_retry_resumes_on_the_pool_its_session_ran_on() {
    let mut wide = limited_once_on_two_pools("serving-pool-retained-retry", &[(0, 1)]);
    let mut hooks = wide.env.hooks();
    let steps = served_steps_until_settled(&mut wide, TaskKey(0), &mut hooks);
    assert!(
        matches!(
            steps.last(),
            Some(Progress::Settled {
                key: TaskKey(0),
                accepted: false,
                ..
            })
        ),
        "generation 1's first attempt fails its gate: {steps:?}"
    );
    assert_eq!(
        failures_of(&wide, TaskKey(0)),
        [
            Some(crate::ladder::FailureKind::RateLimited),
            Some(crate::ladder::FailureKind::GateFailed)
        ],
        "{steps:?}"
    );

    wide.run.exhausted_pools.remove("claude-max");
    let retried = served_steps_until_settled(&mut wide, TaskKey(0), &mut hooks);
    assert!(
        matches!(
            retried.as_slice(),
            [Progress::Settled {
                key: TaskKey(0),
                accepted: true,
                ..
            }]
        ),
        "the retained attempt is retried at once, and its second attempt is accepted: {retried:?}"
    );

    let started = attempts_started(&wide, TaskKey(0));
    let retry = started.last().expect("the retry started");
    assert_eq!(
        (retry.generation, retry.attempt),
        (GenerationId(1), AttemptNumber(2)),
        "the last attempt started is the retry in the retained generation: {started:?}"
    );
    assert!(
        retry.resume_session.is_some(),
        "the retry resumes the retained attempt's session: {retry:?}"
    );
    assert_eq!(
        retry.pool.as_deref(),
        Some("claude-max-2"),
        "the retry resumes on the pool its session ran on, though `claude-max` is first in file \
         order and no signal holds it exhausted any longer: {started:?}"
    );
    assert_eq!(
        started
            .iter()
            .map(|attempt| attempt.pool.as_deref())
            .collect::<Vec<_>>(),
        [
            Some("claude-max"),
            Some("claude-max-2"),
            Some("claude-max-2")
        ],
        "generation 0 on the first pool, then both attempts of generation 1 on the next"
    );
}

#[test]
fn a_rate_limit_fails_over_to_the_next_pool_of_the_same_agent_in_a_fresh_session() {
    use crate::engine::topology::scaffold::{ScaffoldAdapters, WideTask};

    let mut wide = on_two_claude_max_pools(
        "failover-next-pool",
        &[WideTask::independent("alpha")],
        &[(TaskKey(0), GenerationId(0), FIVE_HOUR_LIMIT)],
        &[],
    );
    let mut hooks = wide.env.hooks();
    let limited = step_answered_by(&mut wide, ScaffoldAdapters::rate_limiting(), &mut hooks);
    assert_eq!(
        limited,
        Progress::Settled {
            key: TaskKey(0),
            accepted: false,
            spent_attempt: false,
        },
        "generation 0 is rate limited, and an outage spends none of the rung's allowance"
    );
    let (state, defers) = deferral_of(&wide, TaskKey(0));
    assert_ne!(
        state,
        TaskState::Deferred,
        "`claude-max-2` is not held exhausted, so the limit on `claude-max` defers nothing"
    );
    assert_eq!(
        defers, 0,
        "a failover spends none of the task's `max_defers`"
    );
    let settlement = last_settlement(&wide, TaskKey(0));
    assert!(
        matches!(
            settlement,
            Some(AttemptSettlement::Closed {
                transition: SettlementTransition::Retry,
                ..
            })
        ),
        "the generation closes for a retry in a fresh one: {settlement:?}"
    );
    assert_eq!(
        pools_exhausted(&wide),
        [signal("2026-11-11T05:30:00Z")],
        "the pool that refused is still signalled exhausted, with its reset"
    );

    wide.env.adapters = std::sync::Arc::new(ScaffoldAdapters::new());
    let sleeper = RecordingSleeper::default();
    let served = {
        let seams = RunSeams {
            clock: &RunClock,
            sleeper: &sleeper,
            ..wide.env.seams()
        };
        wide.run.step(&seams, &mut hooks).expect("a step")
    };
    assert!(
        matches!(
            served,
            Progress::Settled {
                key: TaskKey(0),
                accepted: true,
                ..
            }
        ),
        "the very next step runs generation 1, which is served and accepted: {served:?}"
    );
    assert_eq!(sleeper.slept(), [], "nothing was slept between the two");
    assert_eq!(defer_waits(&wide), [], "and no wait was recorded");

    let started = attempts_started(&wide, TaskKey(0));
    let [first, second] = started.as_slice() else {
        panic!("exactly two attempts started: {started:?}");
    };
    assert_eq!(
        (
            second.generation,
            second.attempt,
            second.pool.as_deref(),
            second.resume_session.as_ref(),
        ),
        (
            GenerationId(1),
            AttemptNumber(1),
            Some("claude-max-2"),
            None
        ),
        "generation 1 starts on the agent's next pool, in a fresh session: {started:?}"
    );
    assert_eq!(
        first.binding, second.binding,
        "the pool moved and the binding did not: the same agent, model and effort on both"
    );
}

#[test]
fn a_failover_never_returns_to_the_pool_that_refused_even_when_its_reset_reads_as_past() {
    use crate::engine::topology::scaffold::{ScaffoldAdapters, WideTask};

    let mut wide = on_two_claude_max_pools(
        "failover-reset-reads-as-past",
        &[WideTask::independent("alpha")],
        &[(TaskKey(0), GenerationId(0), LIMIT_RESET_A_MINUTE_AGO)],
        &[],
    );
    let mut hooks = wide.env.hooks();
    let limited = step_answered_by(&mut wide, ScaffoldAdapters::rate_limiting(), &mut hooks);
    assert!(
        matches!(
            limited,
            Progress::Settled {
                key: TaskKey(0),
                accepted: false,
                ..
            }
        ),
        "generation 0 is rate limited: {limited:?}"
    );
    assert_eq!(
        pools_exhausted(&wide),
        [signal("2026-11-11T02:59:00Z")],
        "this test needs the limit read as the 02:59 a minute behind the 03:00 clock, and it was \
         read as another instant, so nothing below it says anything"
    );
    assert_ne!(
        deferral_of(&wide, TaskKey(0)).0,
        TaskState::Deferred,
        "the limit fails over: `claude-max-2` is not held exhausted"
    );

    let served = step_answered_by(&mut wide, ScaffoldAdapters::new(), &mut hooks);
    let started = attempts_started(&wide, TaskKey(0));
    assert_eq!(
        started
            .iter()
            .map(|attempt| (attempt.generation, attempt.pool.as_deref()))
            .collect::<Vec<_>>(),
        [
            (GenerationId(0), Some("claude-max")),
            (GenerationId(1), Some("claude-max-2")),
        ],
        "generation 1 binds `claude-max-2`, and not the `claude-max` that had just refused \
         generation 0, though that pool's recorded reset is behind the clock: {served:?}"
    );
}

#[test]
fn with_every_pool_of_the_agent_exhausted_the_run_waits_for_the_earliest_reset_among_them() {
    use crate::engine::topology::scaffold::{ScaffoldAdapters, WideTask};

    let mut wide = on_two_claude_max_pools(
        "failover-every-pool-exhausted",
        &[WideTask::independent("alpha")],
        &[
            (TaskKey(0), GenerationId(0), FIVE_HOUR_LIMIT),
            (TaskKey(0), GenerationId(1), SEVEN_AM_LIMIT),
        ],
        &[],
    );
    let mut hooks = wide.env.hooks();
    let limited: Vec<Progress> = (0..2)
        .map(|_| step_answered_by(&mut wide, ScaffoldAdapters::rate_limiting(), &mut hooks))
        .collect();
    assert!(
        matches!(
            limited.as_slice(),
            [
                Progress::Settled {
                    key: TaskKey(0),
                    accepted: false,
                    ..
                },
                Progress::Settled {
                    key: TaskKey(0),
                    accepted: false,
                    ..
                },
            ]
        ),
        "generation 0 is limited on `claude-max` and fails over, and generation 1 is limited on \
         `claude-max-2` in the very next step: {limited:?}"
    );
    assert_eq!(
        pools_exhausted(&wide),
        [
            signal("2026-11-11T05:30:00Z"),
            (
                "claude-max-2".to_owned(),
                Some("2026-11-11T07:00:00Z".to_owned())
            ),
        ],
        "each pool is signalled exhausted with the reset its own limit named"
    );
    assert_eq!(
        deferral_of(&wide, TaskKey(0)),
        (TaskState::Deferred, 1),
        "with both of the agent's pools held exhausted, the second limit defers the task, once"
    );

    let lines: &'static WaitingLines =
        Box::leak(Box::new(WaitingLines(std::sync::Mutex::new(Vec::new()))));
    wide.run.notifiers = vec![lines];
    let sleeper = RecordingSleeper::default();
    let steps = stepped_until_waited(&mut wide, &RunClock, &sleeper, None, &mut hooks);

    let slept = sleeper.slept();
    assert!(
        slept
            .iter()
            .all(|slice| *slice <= std::time::Duration::from_secs(600)),
        "every slice is at most ten minutes: {slept:?}"
    );
    assert_eq!(
        slept.iter().sum::<std::time::Duration>(),
        std::time::Duration::from_secs(9_120),
        "the run sleeps from 03:00:00 to 05:32:00, two minutes past `claude-max`'s 05:30 reset, \
         and not to 07:02:00, two minutes past the reset of the `claude-max-2` that refused \
         last: {slept:?}"
    );
    assert_eq!(
        steps.last().map(|step| step.defer_waits.clone()),
        Some(vec![(9_120_000, 1)]),
        "exactly one `defer_wait_elapsed`, for the whole wait, in the first round: {steps:?}"
    );
    assert_eq!(
        lines.lines(),
        [crate::interaction::reset_wait_line(
            "claude-max",
            "2026-11-11T05:30:00Z",
            std::time::Duration::from_secs(9_120),
        )],
        "the wait is announced for the pool whose reset it runs to"
    );
}

#[test]
fn a_held_pool_whose_reset_and_margin_have_passed_takes_the_ordinary_back_off() {
    use crate::engine::topology::scaffold::{AGENT, ScaffoldAdapters, Wide, WidePlans, WideTask};
    struct AtThreeOhFive;
    impl TimeSource for AtThreeOhFive {
        fn now_rfc3339(&self) -> String {
            "2026-11-11T03:05:00Z".to_owned()
        }
    }
    let tasks = [WideTask::independent("alpha")];
    let mut wide = Wide::started_with(
        "pr395-reset-passed-regression",
        &tasks,
        1,
        WidePlans {
            pools: vec![
                (AGENT, Some("claude-max".to_owned())),
                (AGENT, Some("claude-max-2".to_owned())),
            ],
            ..WidePlans::default()
        },
        limited_runner(
            &tasks,
            &[
                (
                    TaskKey(0),
                    GenerationId(0),
                    "You've hit your 5-hour limit · resets 3:01am (UTC)",
                ),
                (
                    TaskKey(0),
                    GenerationId(1),
                    "You've hit your 5-hour limit · resets 7am (UTC)",
                ),
            ],
            &[],
        ),
    );
    let mut hooks = wide.env.hooks();
    let first = step_answered_by(&mut wide, ScaffoldAdapters::rate_limiting(), &mut hooks);
    assert!(matches!(
        first,
        Progress::Settled {
            accepted: false,
            ..
        }
    ));
    assert_eq!(pools_exhausted(&wide), [signal("2026-11-11T03:01:00Z")]);

    let sleeper = RecordingSleeper::default();
    let _steps = stepped_until_waited(&mut wide, &AtThreeOhFive, &sleeper, None, &mut hooks);
    let total = sleeper.slept().iter().sum::<std::time::Duration>();
    assert_eq!(
        total,
        std::time::Duration::from_secs(60),
        "pool claude-max reset at 03:01 and is eligible again by 03:03; at 03:05 do not wait \
         until the spare's 07:02"
    );
}

#[test]
fn a_held_pool_whose_reset_passed_inside_the_margin_is_waited_for_only_to_two_minutes_past_it() {
    use crate::engine::topology::scaffold::{AGENT, ScaffoldAdapters, Wide, WidePlans, WideTask};

    let tasks = [WideTask::independent("alpha")];
    let mut wide = Wide::started_with(
        "reset-passed-inside-the-margin",
        &tasks,
        1,
        WidePlans {
            pools: vec![
                (AGENT, Some("primary".to_owned())),
                (AGENT, Some("spare".to_owned())),
            ],
            ..WidePlans::default()
        },
        limited_runner(
            &tasks,
            &[
                (TaskKey(0), GenerationId(0), LIMIT_RESET_A_MINUTE_AGO),
                (TaskKey(0), GenerationId(1), FIVE_HOUR_LIMIT),
            ],
            &[],
        ),
    );
    let mut hooks = wide.env.hooks();
    let limited: Vec<Progress> = (0..2)
        .map(|_| step_answered_by(&mut wide, ScaffoldAdapters::rate_limiting(), &mut hooks))
        .collect();
    assert!(
        matches!(
            limited.as_slice(),
            [
                Progress::Settled {
                    key: TaskKey(0),
                    accepted: false,
                    ..
                },
                Progress::Settled {
                    key: TaskKey(0),
                    accepted: false,
                    ..
                },
            ]
        ),
        "generation 0 is limited on `primary` and fails over, and generation 1 is limited on \
         `spare` in the very next step: {limited:?}"
    );
    assert_eq!(
        pools_exhausted(&wide),
        [
            (
                "primary".to_owned(),
                Some("2026-11-11T02:59:00Z".to_owned())
            ),
            ("spare".to_owned(), Some("2026-11-11T05:30:00Z".to_owned())),
        ],
        "`primary`'s reset is a minute behind the 03:00 clock and `spare`'s is ahead of it"
    );
    assert_eq!(
        deferral_of(&wide, TaskKey(0)),
        (TaskState::Deferred, 1),
        "with both of the agent's pools held exhausted, the second limit defers the task, once"
    );

    let now = unix_seconds_of(&RunClock.now_rfc3339()).expect("`RunClock` reads as UTC");
    assert_eq!(
        wide.run.awaited_reset(now, wide.env.seams().plans),
        Some(AwaitedReset {
            pool: "primary".to_owned(),
            reset_at: "2026-11-11T02:59:00Z".to_owned(),
            until_unix: unix_seconds_of("2026-11-11T03:01:00Z").expect("a UTC reading"),
        }),
        "the wait runs to 03:01, two minutes past `primary`'s 02:59 reset, when `primary` serves \
         again, and not to 05:32, two minutes past `spare`'s"
    );

    let lines: &'static WaitingLines =
        Box::leak(Box::new(WaitingLines(std::sync::Mutex::new(Vec::new()))));
    wide.run.notifiers = vec![lines];
    let sleeper = RecordingSleeper::default();
    let steps = stepped_until_waited(&mut wide, &RunClock, &sleeper, None, &mut hooks);

    assert_eq!(
        sleeper.slept().iter().sum::<std::time::Duration>(),
        std::time::Duration::from_secs(60),
        "the run sleeps from 03:00:00 to 03:01:00 and not to 05:32:00: {steps:?}"
    );
    assert_eq!(
        steps.last().map(|step| step.defer_waits.clone()),
        Some(vec![(60_000, 1)]),
        "exactly one `defer_wait_elapsed`, for the whole wait, in the first round: {steps:?}"
    );
    assert_eq!(
        lines.lines(),
        [crate::interaction::reset_wait_line(
            "primary",
            "2026-11-11T02:59:00Z",
            std::time::Duration::from_secs(60),
        )],
        "the wait is announced for `primary`, the pool whose margin it runs out"
    );
}

#[test]
fn a_reset_its_pool_has_refused_past_is_spent_and_the_wait_runs_to_the_other_pools_reset() {
    let mut wide = on_primary_and_spare(
        "spent-reset-past-initially",
        &[
            (TaskKey(0), GenerationId(0), FIVE_HOUR_LIMIT),
            (TaskKey(0), GenerationId(1), LIMIT_RESET_A_MINUTE_AGO),
            (TaskKey(0), GenerationId(2), LIMIT_RESET_A_MINUTE_AGO),
        ],
        false,
    );
    let mut hooks = wide.env.hooks();
    let sleeper = RecordingSleeper::default();
    let steps = stepped_on_a_clock_that_sleeps(&mut wide, 3, &sleeper, &mut hooks, accepted);

    assert_eq!(
        pools_exhausted(&wide),
        [
            (
                "primary".to_owned(),
                Some("2026-11-11T05:30:00Z".to_owned())
            ),
            ("spare".to_owned(), Some("2026-11-11T02:59:00Z".to_owned())),
        ],
        "{steps:?}"
    );
    assert_eq!(
        sleeper.slept().iter().sum::<std::time::Duration>(),
        std::time::Duration::from_secs(9_120),
        "a minute to 03:01, then to 05:32, two minutes past `primary`'s reset: {steps:?}"
    );
    assert_eq!(
        pools_of_attempts(&wide),
        [
            Some("primary".to_owned()),
            Some("spare".to_owned()),
            Some("spare".to_owned()),
            Some("primary".to_owned()),
        ],
        "{steps:?}"
    );
}

#[test]
fn a_pool_that_refuses_again_past_its_reset_with_none_readable_is_not_served_from_that_reset() {
    let mut wide = on_primary_and_spare("spent-reset-mirrored", &MIRRORED, false);
    let mut hooks = wide.env.hooks();
    let sleeper = RecordingSleeper::default();
    let steps = stepped_on_a_clock_that_sleeps(&mut wide, 3, &sleeper, &mut hooks, accepted);

    assert_eq!(
        pools_exhausted(&wide),
        [
            (
                "primary".to_owned(),
                Some("2026-11-11T03:01:00Z".to_owned())
            ),
            ("spare".to_owned(), Some("2026-11-11T05:30:00Z".to_owned())),
        ],
        "{steps:?}"
    );
    assert_eq!(
        sleeper.slept().iter().sum::<std::time::Duration>(),
        std::time::Duration::from_secs(9_120),
        "accepted at 05:32, two minutes past `spare`'s reset: {steps:?}"
    );
    assert_eq!(
        pools_of_attempts(&wide),
        [
            Some("primary".to_owned()),
            Some("spare".to_owned()),
            Some("primary".to_owned()),
            Some("spare".to_owned()),
        ],
        "{steps:?}"
    );
}

#[test]
fn a_resumed_run_reads_a_reset_its_pool_refused_past_as_spent() {
    let mut wide = on_primary_and_spare("spent-reset-resumed", &MIRRORED, true);
    let mut hooks = wide.env.hooks();
    let sleeper = RecordingSleeper::default();
    let steps =
        stepped_on_a_clock_that_sleeps(&mut wide, 3, &sleeper, &mut hooks, |wide, progress| {
            matches!(progress, Progress::Settled { .. })
                && attempts_started(wide, TaskKey(0)).len() == 3
        });
    assert_eq!(
        (
            pools_of_attempts(&wide).last().cloned(),
            SleptClock(&sleeper).now_rfc3339()
        ),
        (
            Some(Some("primary".to_owned())),
            "2026-11-11T03:03:00Z".to_owned()
        ),
        "`primary` refused again at 03:03, past its 03:01 reset: {steps:?}"
    );

    struct AtFiveThirtyTwo;
    impl TimeSource for AtFiveThirtyTwo {
        fn now_rfc3339(&self) -> String {
            "2026-11-11T05:32:00Z".to_owned()
        }
    }
    let (_, mut resumed) = wide
        .resume(
            "inc-2",
            limited_runner(
                &[crate::engine::topology::scaffold::WideTask::independent(
                    "alpha",
                )],
                &MIRRORED,
                &[],
            ),
            Ceiling::unlimited(),
        )
        .expect("the next process resumes the run");
    resumed.env.adapters =
        std::sync::Arc::new(crate::engine::topology::scaffold::ScaffoldAdapters::new());
    let mut hooks = resumed.env.hooks();
    let served = {
        let seams = RunSeams {
            clock: &AtFiveThirtyTwo,
            ..resumed.env.seams()
        };
        resumed.run.step(&seams, &mut hooks).expect("a step")
    };
    assert!(
        matches!(served, Progress::Settled { accepted: true, .. }),
        "the resume wakes the task, and generation 3 is served: {served:?}"
    );
    assert_eq!(
        pools_of_attempts(&resumed).last().cloned(),
        Some(Some("spare".to_owned())),
        "at 05:32 both resets and their margins have passed, and `primary`'s 03:01 is spent, so \
         generation 3 binds `spare`"
    );
}

#[test]
fn a_refusal_a_minute_past_a_reset_leaves_it_unspent_and_the_wait_runs_to_its_margin() {
    let resumed = refused_again_on_resume("spent-reset-inside-the-margin", "2026-11-11T03:02:00Z");
    assert_eq!(
        resumed.run.held_unspent().get("primary"),
        Some(&Some("2026-11-11T03:01:00Z".to_owned())),
        "`primary` refused again at 03:02, past its 03:01 reset but short of its margin, so the \
         reset is not spent"
    );
    let now = unix_seconds_of("2026-11-11T03:02:00Z").expect("a UTC reading");
    assert_eq!(
        resumed.run.awaited_reset(now, resumed.env.seams().plans),
        Some(AwaitedReset {
            pool: "primary".to_owned(),
            reset_at: "2026-11-11T03:01:00Z".to_owned(),
            until_unix: unix_seconds_of("2026-11-11T03:03:00Z").expect("a UTC reading"),
        }),
        "the wait runs to 03:03, two minutes past `primary`'s reset, and not to 05:32 for \
         `spare`. It is asked of `awaited_reset`, since the 60 seconds to 03:03 are also the \
         plain backoff's minute"
    );
}

#[test]
fn a_reset_is_spent_only_by_a_refusal_two_minutes_or_more_past_it() {
    const SPENT: Option<&str> = None;
    const KEPT: Option<&str> = Some("2026-11-11T03:01:00Z");
    for (tag, stamp, kept, (pool, reset_at, until)) in [
        (
            "spent-reset-stamped-at-the-reset",
            "2026-11-11T03:01:00Z",
            KEPT,
            ("primary", "2026-11-11T03:01:00Z", "2026-11-11T03:03:00Z"),
        ),
        (
            "spent-reset-stamped-a-second-short",
            "2026-11-11T03:02:59Z",
            KEPT,
            ("primary", "2026-11-11T03:01:00Z", "2026-11-11T03:03:00Z"),
        ),
        (
            "spent-reset-stamped-a-minute-past",
            "2026-11-11T03:02:00Z",
            KEPT,
            ("primary", "2026-11-11T03:01:00Z", "2026-11-11T03:03:00Z"),
        ),
        (
            "spent-reset-stamped-at-the-margin",
            "2026-11-11T03:03:00Z",
            SPENT,
            ("spare", "2026-11-11T05:30:00Z", "2026-11-11T05:32:00Z"),
        ),
    ] {
        let resumed = refused_again_on_resume(tag, stamp);
        assert_eq!(
            resumed.run.held_unspent().get("primary"),
            Some(&kept.map(str::to_owned)),
            "{tag}: `primary` refused again at {stamp}, naming its 03:01 reset again"
        );
        let now = unix_seconds_of(stamp).expect("a UTC reading");
        assert_eq!(
            resumed.run.awaited_reset(now, resumed.env.seams().plans),
            Some(AwaitedReset {
                pool: pool.to_owned(),
                reset_at: reset_at.to_owned(),
                until_unix: unix_seconds_of(until).expect("a UTC reading"),
            }),
            "{tag}: refused at {stamp}, the wait runs to {until} for `{pool}`"
        );
    }
}

#[test]
fn with_one_pool_a_reset_at_the_clock_backs_off_as_before() {
    use crate::engine::topology::scaffold::WideTask;

    let mut wide = deferred_on_claude_max(
        "one-pool-reset-at-the-clock",
        &[WideTask::independent("alpha")],
        "You've hit your 5-hour limit · resets 3am (UTC)",
    );
    assert_eq!(pools_exhausted(&wide), [signal("2026-11-11T03:00:00Z")]);
    let now = unix_seconds_of(&RunClock.now_rfc3339()).expect("`RunClock` reads as UTC");
    assert_eq!(wide.run.awaited_reset(now, wide.env.seams().plans), None);
    let mut hooks = wide.env.hooks();
    let sleeper = RecordingSleeper::default();
    let steps = stepped_until_waited(&mut wide, &RunClock, &sleeper, None, &mut hooks);
    assert_backs_off_as_before("one pool", &steps, &sleeper);
}

#[test]
fn a_reviewers_limit_whose_pool_resets_at_the_clock_backs_off_as_before() {
    use crate::engine::topology::scaffold::{
        AGENT, REVIEW_AGENT, RecordingRunner, ScaffoldAdapters, Wide, WidePlans, WideTask,
        wide_responder,
    };

    let tasks = [WideTask::independent("alpha")];
    let mut wide = Wide::started_with(
        "reviewer-limit-reset-at-the-clock",
        &tasks,
        1,
        WidePlans {
            reviewers: 2,
            pools: vec![
                (AGENT, Some("claude-max".to_owned())),
                (AGENT, Some("claude-max-2".to_owned())),
                (REVIEW_AGENT, Some("copilot-pool".to_owned())),
                (REVIEW_AGENT, Some("copilot-pool-2".to_owned())),
            ],
            ..WidePlans::default()
        },
        RecordingRunner::new().answering(wide_responder(&tasks, &[])),
    );
    let mut hooks = wide.env.hooks();
    step_answered_by(
        &mut wide,
        ScaffoldAdapters::rate_limiting_the_second_reviewer(),
        &mut hooks,
    );
    assert_eq!(deferral_of(&wide, TaskKey(0)), (TaskState::Deferred, 1));
    wide.run.exhausted_pools.insert(
        "copilot-pool".to_owned(),
        Some("2026-11-11T03:00:00Z".to_owned()),
    );
    let now = unix_seconds_of(&RunClock.now_rfc3339()).expect("`RunClock` reads as UTC");
    assert_eq!(wide.run.awaited_reset(now, wide.env.seams().plans), None);
    let sleeper = RecordingSleeper::default();
    let steps = stepped_until_waited(&mut wide, &RunClock, &sleeper, None, &mut hooks);
    assert_backs_off_as_before("reviewer", &steps, &sleeper);
}

#[test]
fn a_rate_limit_with_no_other_pool_for_the_agent_still_defers() {
    use crate::engine::topology::scaffold::{
        AGENT, REVIEW_AGENT, ScaffoldAdapters, Wide, WidePlans, WideTask,
    };

    let tasks = [WideTask::independent("alpha")];
    let mut wide = Wide::started_with(
        "failover-no-other-pool",
        &tasks,
        1,
        WidePlans {
            pools: vec![
                (AGENT, Some("claude-max".to_owned())),
                (REVIEW_AGENT, Some("copilot-pool".to_owned())),
            ],
            ..WidePlans::default()
        },
        limited_runner(
            &tasks,
            &[(TaskKey(0), GenerationId(0), FIVE_HOUR_LIMIT)],
            &[],
        ),
    );
    let mut hooks = wide.env.hooks();
    let limited = step_answered_by(&mut wide, ScaffoldAdapters::rate_limiting(), &mut hooks);
    assert_eq!(
        limited,
        Progress::Settled {
            key: TaskKey(0),
            accepted: false,
            spent_attempt: false,
        }
    );
    assert_eq!(
        deferral_of(&wide, TaskKey(0)),
        (TaskState::Deferred, 1),
        "`copilot-pool` is another agent's, so there is no pool to fail over to and the limit \
         defers the task"
    );
    let settlement = last_settlement(&wide, TaskKey(0));
    assert!(
        matches!(
            settlement,
            Some(AttemptSettlement::Closed {
                transition: SettlementTransition::Deferred { defers: 1, .. },
                ..
            })
        ),
        "{settlement:?}"
    );
    assert_eq!(pools_exhausted(&wide), [signal("2026-11-11T05:30:00Z")]);

    let sleeper = RecordingSleeper::default();
    let steps = stepped_until_waited(&mut wide, &RunClock, &sleeper, None, &mut hooks);
    assert_eq!(
        sleeper.slept().iter().sum::<std::time::Duration>(),
        std::time::Duration::from_secs(9_120),
        "the deferral waits to 05:32:00, two minutes past the reset of the agent's one pool"
    );
    assert_eq!(
        steps.last().map(|step| step.defer_waits.clone()),
        Some(vec![(9_120_000, 1)]),
        "{steps:?}"
    );
    assert_eq!(
        attempts_started(&wide, TaskKey(0))
            .iter()
            .map(|attempt| attempt.pool.as_deref())
            .collect::<Vec<_>>(),
        [Some("claude-max")],
        "nothing ran on another agent's pool"
    );
}

#[test]
fn a_reviewers_rate_limit_still_defers() {
    use crate::engine::topology::scaffold::{
        AGENT, REVIEW_AGENT, RecordingRunner, ScaffoldAdapters, Wide, WidePlans, WideTask,
        wide_responder,
    };

    let tasks = [WideTask::independent("alpha")];
    let mut wide = Wide::started_with(
        "failover-reviewer-limit",
        &tasks,
        1,
        WidePlans {
            reviewers: 2,
            pools: vec![
                (AGENT, Some("claude-max".to_owned())),
                (AGENT, Some("claude-max-2".to_owned())),
                (REVIEW_AGENT, Some("copilot-pool".to_owned())),
                (REVIEW_AGENT, Some("copilot-pool-2".to_owned())),
            ],
            ..WidePlans::default()
        },
        RecordingRunner::new().answering(wide_responder(&tasks, &[])),
    );
    let mut hooks = wide.env.hooks();
    let limited = step_answered_by(
        &mut wide,
        ScaffoldAdapters::rate_limiting_the_second_reviewer(),
        &mut hooks,
    );
    assert_eq!(
        limited,
        Progress::Settled {
            key: TaskKey(0),
            accepted: false,
            spent_attempt: false,
        }
    );
    let failure = wide
        .env
        .durable_events()
        .into_iter()
        .find_map(|event| match event.body {
            TopologyEventBody::AttemptFinished { data } => data.record.failure,
            _ => None,
        })
        .expect("the attempt settled with a failure");
    assert_eq!(
        (failure.kind, failure.origin),
        (
            crate::ladder::FailureKind::RateLimited,
            crate::ladder::FailureOrigin::Reviewer
        ),
        "the worker was served, and its second reviewer was rate limited"
    );
    assert_eq!(
        pools_exhausted(&wide),
        [("copilot-pool".to_owned(), None)],
        "the reviewer's pool is signalled, with no reset: only Claude Code's is read"
    );
    assert_eq!(
        deferral_of(&wide, TaskKey(0)),
        (TaskState::Deferred, 1),
        "a reviewer's limit defers the task, though neither `claude-max-2` nor `copilot-pool-2` \
         is held exhausted: only a worker's limit fails over"
    );

    let sleeper = RecordingSleeper::default();
    let steps = stepped_until_waited(&mut wide, &RunClock, &sleeper, None, &mut hooks);
    assert_backs_off_as_before("reviewer", &steps, &sleeper);
}

fn escalated_log(interrupted_first: bool) -> (TopologyFold, Vec<TopologyEvent>) {
    use crate::engine::topology::settle::tests::{
        ALEPH, apply, attempt_started, dispatch, ev, finished, settle_into, started,
    };
    use crate::topology::events::{AttemptInterrupted4, LeaseDisposition};

    let mut fold = started();
    let mut events = Vec::new();
    let mut generation = 0;
    if interrupted_first {
        for event in [
            dispatch(ALEPH, 0),
            attempt_started(&fold, ALEPH, 0, 1),
            ev(TopologyEventBody::AttemptInterrupted {
                data: AttemptInterrupted4 {
                    key: ALEPH,
                    generation: GenerationId(0),
                    attempt: AttemptNumber(1),
                    lease: LeaseDisposition::PredictedReleased,
                    detail: "the coordinator that started this attempt did not survive it"
                        .to_owned(),
                },
            }),
        ] {
            apply(&mut fold, &event);
            events.push(event);
        }
        generation = 1;
    }
    let dispatched = dispatch(ALEPH, generation);
    apply(&mut fold, &dispatched);
    events.push(dispatched);
    let start = attempt_started(&fold, ALEPH, generation, 1);
    apply(&mut fold, &start);
    events.push(start);
    let settled = settle_into(
        &mut fold,
        &finished(ALEPH, generation, 1, crate::ladder::Next::Escalate),
    );
    events.push(ev(TopologyEventBody::AttemptFinished {
        data: Box::new(settled),
    }));
    (fold, events)
}

#[test]
fn a_spend_approval_after_an_interrupted_attempt_calls_its_reported_spend_a_floor_as_the_report_does()
 {
    use crate::engine::topology::settle::tests::ALEPH;

    for (interrupted_first, floor) in [(true, true), (false, false)] {
        let (fold, events) = escalated_log(interrupted_first);
        let spent = Spend::replay(&events).run_usd();
        let context = spend_approval_context(&fold, &events, ALEPH, spent, 0.005)
            .expect("the approval question's context");
        assert!(
            context.contains("Reported spend so far: $0.5000"),
            "{interrupted_first}: the priced escalation's spend is reported: {context}"
        );
        assert_eq!(
            context.contains("a floor, not a total")
                && context.contains("This is at least what the run has already cost"),
            floor,
            "interrupted first: {interrupted_first}: {context}"
        );
        assert_eq!(
            context.contains("This is what the run has already cost"),
            !floor,
            "interrupted first: {interrupted_first}: {context}"
        );
        assert_eq!(
            crate::engine::RunReport::from_topology(&fold, &events, Vec::new()).total_is_floor(),
            floor,
            "interrupted first: {interrupted_first}: the report and the approval treat the \
             run's unknown spend alike"
        );
    }
}

#[test]
fn a_paid_pool_is_a_candidate_only_while_its_agent_lists_no_included_pool() {
    use crate::capacity::{Allowance, Pool, PoolKind};
    use crate::engine::topology::attempt::AttemptPlans;
    use crate::engine::topology::scaffold::{AGENT, REVIEW_AGENT, ScaffoldAdapters};

    type Order = ([&'static str; 4], [&'static str; 2]);
    const ORDERS: [Order; 5] = [
        (
            ["paid-1", "paid-2", "included-1", "included-2"],
            ["included-1", "included-2"],
        ),
        (
            ["included-1", "included-2", "paid-1", "paid-2"],
            ["included-1", "included-2"],
        ),
        (
            ["paid-1", "included-1", "paid-2", "included-2"],
            ["included-1", "included-2"],
        ),
        (
            ["included-2", "paid-1", "included-1", "paid-2"],
            ["included-2", "included-1"],
        ),
        (
            ["paid-2", "included-2", "paid-1", "included-1"],
            ["included-2", "included-1"],
        ),
    ];

    let pool = |name: &str, kind: PoolKind, agent: &str, allowance: Allowance| {
        let mut pool = Pool::discovered(name, kind, agent, Vec::new());
        pool.monthly_allowance = allowance;
        pool
    };
    let adapters = ScaffoldAdapters::new();
    let paths = crate::rundir::RunPaths::from_parts(
        std::path::PathBuf::from("public"),
        std::path::PathBuf::from("private"),
    );
    let answered = |pools: &[Pool]| {
        let plans = crate::engine::assembly::FrozenPlans {
            adapters: &adapters,
            paths: &paths,
            gates: &[],
            pools,
            caps: &[],
            worker_timeout: std::time::Duration::from_secs(300),
            decisions: &[],
        };
        (plans.pools_for(AGENT), plans.pool_for(AGENT))
    };
    let expected = |names: &[&str]| {
        (
            names
                .iter()
                .map(|name| (*name).to_owned())
                .collect::<Vec<_>>(),
            names.first().map(|name| (*name).to_owned()),
        )
    };

    for paid_kind in [PoolKind::Credits, PoolKind::ApiKey] {
        for allowance in [Allowance::Auto, Allowance::Units(40.0)] {
            let paid = |name: &str| pool(name, paid_kind, AGENT, allowance);
            for included_kind in [
                PoolKind::SubscriptionWindow,
                PoolKind::RequestPool,
                PoolKind::Unmetered,
            ] {
                for (order, included) in ORDERS {
                    let pools: Vec<Pool> = order
                        .iter()
                        .map(|name| {
                            if name.starts_with("paid") {
                                paid(name)
                            } else {
                                pool(name, included_kind, AGENT, Allowance::Auto)
                            }
                        })
                        .collect();
                    assert_eq!(
                        answered(&pools),
                        expected(&included),
                        "{paid_kind:?} pools with allowance {allowance}, listed as {order:?} \
                         beside {included_kind:?} ones: the agent's candidates are its included \
                         pools in file order, and it is bound to the first of them"
                    );
                }

                let beside_theirs = [
                    pool("theirs", included_kind, REVIEW_AGENT, Allowance::Auto),
                    paid("paid-1"),
                    paid("paid-2"),
                ];
                assert_eq!(
                    answered(&beside_theirs),
                    expected(&["paid-1", "paid-2"]),
                    "{paid_kind:?} pools with allowance {allowance} beside another agent's \
                     {included_kind:?} pool: that pool is not this agent's, so its paid pools \
                     stay its candidates"
                );
            }

            for order in [["paid-1", "paid-2"], ["paid-2", "paid-1"]] {
                let pools: Vec<Pool> = order.iter().map(|name| paid(name)).collect();
                assert_eq!(
                    answered(&pools),
                    expected(&order),
                    "{paid_kind:?} pools with allowance {allowance} alone, listed as {order:?}: \
                     an agent with no included pool is served by its paid ones, as listed"
                );
            }
        }
    }

    assert_eq!(
        answered(&[]),
        expected(&[]),
        "an empty table gives no candidate and binds no pool"
    );
}

const PAID_POOL: &str = "paid";

fn profiled_pool(name: &str, kind: crate::capacity::PoolKind) -> crate::capacity::Pool {
    let mut pool = crate::capacity::Pool::discovered(
        name,
        kind,
        crate::engine::topology::scaffold::AGENT,
        Vec::new(),
    );
    pool.profile = Some(format!("/profiles/{name}"));
    pool
}

fn profile_of(pool: &str) -> Option<std::path::PathBuf> {
    Some(std::path::PathBuf::from(format!("/profiles/{pool}")))
}

/// One step of `wide` planned by a real `FrozenPlans` over `pools`, the wide scaffold's
/// adapters and paths, one gate and an `AGENT` that resumes sessions, on a clock that has
/// moved on by what `sleeper` slept.
fn stepped_on_frozen_plans(
    wide: &mut crate::engine::topology::scaffold::Wide,
    pools: &[crate::capacity::Pool],
    limits: bool,
    sleeper: &RecordingSleeper,
    hooks: &mut dyn TopologyHooks,
) -> Progress {
    use crate::engine::topology::scaffold::{AGENT, ScaffoldAdapters};

    let adapters = if limits {
        ScaffoldAdapters::rate_limiting()
    } else {
        ScaffoldAdapters::new()
    };
    let gates = [crate::gates::ShellGate {
        name: "gate".to_owned(),
        cmd: "gate --check".to_owned(),
        timeout: std::time::Duration::from_secs(60),
        shell: crate::gates::ShellKind::native(),
    }];
    let caps = [(
        AGENT.to_owned(),
        crate::agent::Caps {
            version: "9.9.9".to_owned(),
            json_output: true,
            session_resume: true,
            cost_reporting: true,
            read_only_mode: false,
            acp: false,
            model_list: false,
            models: None,
        },
    )];
    let plans = crate::engine::assembly::FrozenPlans {
        adapters: &adapters,
        paths: &wide.env.paths,
        gates: &gates,
        pools,
        caps: &caps,
        worker_timeout: std::time::Duration::from_secs(300),
        decisions: &[],
    };
    let clock = SleptClock(sleeper);
    let seams = RunSeams {
        clock: &clock,
        sleeper,
        adapters: &adapters,
        plans: &plans,
        ..wide.env.seams()
    };
    wide.run.step(&seams, hooks).expect("a step")
}

fn worker_profiles(
    wide: &crate::engine::topology::scaffold::Wide,
) -> Vec<Option<std::path::PathBuf>> {
    wide.env
        .runner
        .ran()
        .into_iter()
        .filter(|ran| {
            matches!(
                ran.invocation,
                crate::runner::InvocationId::Attempt {
                    role: crate::runner::invocation::AttemptRole::Worker,
                    ..
                }
            )
        })
        .map(|ran| ran.request.credential_profile)
        .collect()
}

fn settlements_of(
    wide: &crate::engine::topology::scaffold::Wide,
    key: TaskKey,
) -> Vec<AttemptSettlement> {
    wide.env
        .durable_events()
        .into_iter()
        .filter_map(|event| match event.body {
            TopologyEventBody::AttemptFinished { data } if data.key == key => Some(data.settlement),
            _ => None,
        })
        .collect()
}

#[test]
fn with_every_included_pool_held_the_run_waits_past_an_earlier_paid_reset() {
    use crate::capacity::PoolKind;
    use crate::engine::topology::scaffold::{Wide, WidePlans, WideTask};

    let tasks = [WideTask::independent("alpha")];
    let mut wide = Wide::started_with(
        "paid-pool-wait-past-an-earlier-paid-reset",
        &tasks,
        1,
        WidePlans::default(),
        limited_runner(
            &tasks,
            &[
                (TaskKey(0), GenerationId(0), LIMIT_RESET_AT_THREE_OH_ONE),
                (TaskKey(0), GenerationId(1), SEVEN_AM_LIMIT),
                (TaskKey(0), GenerationId(2), FIVE_HOUR_LIMIT),
            ],
            &[],
        ),
    );
    let paid_only = [profiled_pool(PAID_POOL, PoolKind::ApiKey)];
    let listed = [
        profiled_pool(PAID_POOL, PoolKind::ApiKey),
        profiled_pool("claude-max", PoolKind::SubscriptionWindow),
        profiled_pool("claude-max-2", PoolKind::SubscriptionWindow),
    ];
    let mut hooks = wide.env.hooks();
    let sleeper = RecordingSleeper::default();
    let mut steps = Vec::new();
    loop {
        assert!(
            steps.len() < 64,
            "the task settled no accepted attempt in 64 steps: {steps:?}"
        );
        let pools: &[crate::capacity::Pool] = if steps.is_empty() {
            &paid_only
        } else {
            &listed
        };
        let limits = attempts_started(&wide, TaskKey(0)).len() < 3;
        let progress = stepped_on_frozen_plans(&mut wide, pools, limits, &sleeper, &mut hooks);
        let done = matches!(progress, Progress::Settled { accepted: true, .. });
        steps.push(progress);
        if done {
            break;
        }
    }

    assert_eq!(
        pools_of_attempts(&wide),
        [
            Some(PAID_POOL.to_owned()),
            Some("claude-max".to_owned()),
            Some("claude-max-2".to_owned()),
            Some("claude-max-2".to_owned()),
        ],
        "generation 0 on the paid pool, the only one listed; then `claude-max`, a move to \
         `claude-max-2`, and after the wait `claude-max-2` again. The paid pool, whose reset is \
         the earliest and passes during the wait, is never bound again: {steps:?}"
    );
    assert!(
        matches!(
            steps.last(),
            Some(Progress::Settled {
                key: TaskKey(0),
                accepted: true,
                ..
            })
        ),
        "the last step settles the attempt as accepted: {steps:?}"
    );
    assert_eq!(
        pools_exhausted(&wide),
        [
            (
                PAID_POOL.to_owned(),
                Some("2026-11-11T03:01:00Z".to_owned())
            ),
            (
                "claude-max".to_owned(),
                Some("2026-11-11T07:00:00Z".to_owned())
            ),
            (
                "claude-max-2".to_owned(),
                Some("2026-11-11T05:30:00Z".to_owned())
            ),
        ],
        "each refusing pool is recorded exhausted with the reset its own limit named"
    );
    let settlements = settlements_of(&wide, TaskKey(0));
    assert!(
        matches!(
            settlements.as_slice(),
            [
                AttemptSettlement::Closed {
                    transition: SettlementTransition::Deferred { defers: 1, .. },
                    ..
                },
                AttemptSettlement::Closed {
                    transition: SettlementTransition::Retry,
                    ..
                },
                AttemptSettlement::Closed {
                    transition: SettlementTransition::Deferred { defers: 2, .. },
                    ..
                },
            ]
        ),
        "the paid pool's refusal defers, the move between the two included pools is a retry that \
         spends no deferral, and `claude-max-2`'s refusal defers a second time: {settlements:?}"
    );
    for step in &steps {
        if let Progress::Settled {
            accepted: false,
            spent_attempt,
            ..
        } = step
        {
            assert!(
                !spent_attempt,
                "a refusal spends no attempt of its rung: {steps:?}"
            );
        }
    }
    assert_eq!(
        defer_waits(&wide)
            .into_iter()
            .map(|(waited_ms, _)| waited_ms)
            .collect::<Vec<_>>(),
        [60_000, 9_060_000],
        "the ordinary minute's back-off after the paid pool's refusal, then from 03:01 to 05:32, \
         two minutes past `claude-max-2`'s reset; the paid pool's 03:01 and its margin to 03:03 \
         neither end nor shorten the second wait: {steps:?}"
    );
    assert_eq!(
        SleptClock(&sleeper).now_rfc3339(),
        "2026-11-11T05:32:00Z",
        "the waits take the clock from 03:00 to 05:32: {:?}",
        sleeper.slept()
    );
    assert_eq!(
        worker_profiles(&wide),
        [
            profile_of(PAID_POOL),
            profile_of("claude-max"),
            profile_of("claude-max-2"),
            profile_of("claude-max-2"),
        ],
        "each worker ran under its own pool's profile"
    );
}

#[test]
fn a_resumed_run_moves_to_its_next_included_pool_past_a_free_paid_one_listed_first() {
    use crate::capacity::PoolKind;
    use crate::engine::topology::scaffold::{Wide, WidePlans, WideTask};

    for (paid_kind, tag) in [
        (PoolKind::Credits, "paid-pool-resumed-credits"),
        (PoolKind::ApiKey, "paid-pool-resumed-api-key"),
    ] {
        let tasks = [WideTask::independent("alpha")];
        let limited = [(TaskKey(0), GenerationId(0), FIVE_HOUR_LIMIT)];
        let pools = [
            profiled_pool(PAID_POOL, paid_kind),
            profiled_pool("claude-max", PoolKind::SubscriptionWindow),
            profiled_pool("claude-max-2", PoolKind::SubscriptionWindow),
        ];
        let sleeper = RecordingSleeper::default();
        let mut wide = Wide::durable(
            tag,
            &tasks,
            1,
            WidePlans::default(),
            limited_runner(&tasks, &limited, &[]),
        );
        let mut hooks = wide.env.hooks();
        let refused = stepped_on_frozen_plans(&mut wide, &pools, true, &sleeper, &mut hooks);
        assert!(
            matches!(
                refused,
                Progress::Settled {
                    key: TaskKey(0),
                    accepted: false,
                    ..
                }
            ),
            "{tag}: generation 0 is refused: {refused:?}"
        );

        let (_, mut resumed) = wide
            .resume(
                "inc-2",
                limited_runner(&tasks, &limited, &[]),
                Ceiling::unlimited(),
            )
            .expect("the next process resumes the run");
        let mut hooks = resumed.env.hooks();
        let served = stepped_on_frozen_plans(&mut resumed, &pools, false, &sleeper, &mut hooks);
        assert!(
            matches!(
                served,
                Progress::Settled {
                    key: TaskKey(0),
                    accepted: true,
                    ..
                }
            ),
            "{tag}: the resumed run's first step starts generation 1 and it is accepted: \
             {served:?}"
        );

        assert_eq!(
            attempts_started(&resumed, TaskKey(0))
                .iter()
                .map(|attempt| (attempt.generation, attempt.pool.as_deref()))
                .collect::<Vec<_>>(),
            [
                (GenerationId(0), Some("claude-max")),
                (GenerationId(1), Some("claude-max-2")),
            ],
            "{tag}: generation 0 on `claude-max`, the first included pool; the resumed run knows \
             only from the replayed log that `claude-max` is held, and moves to `claude-max-2` \
             though the {paid_kind:?} pool is free and listed first"
        );
        assert_eq!(
            worker_profiles(&resumed),
            [profile_of("claude-max-2")],
            "{tag}: the resumed worker ran under `claude-max-2`'s profile"
        );
        assert_eq!(sleeper.slept(), [], "{tag}: nothing was slept");
    }
}

#[test]
fn a_retained_retry_keeps_the_paid_pool_its_session_ran_on() {
    use crate::capacity::PoolKind;
    use crate::engine::topology::scaffold::{Wide, WidePlans, WideTask};

    let tasks = [WideTask::independent("alpha")];
    let mut wide = Wide::started_with(
        "paid-pool-retained-retry",
        &tasks,
        1,
        WidePlans::default(),
        limited_runner(&tasks, &[], &[(0, 1)]),
    );
    let paid_only = [profiled_pool(PAID_POOL, PoolKind::Credits)];
    let listed = [
        profiled_pool("claude-max", PoolKind::SubscriptionWindow),
        profiled_pool(PAID_POOL, PoolKind::Credits),
    ];
    let mut hooks = wide.env.hooks();
    let sleeper = RecordingSleeper::default();
    let mut steps = Vec::new();
    loop {
        assert!(
            steps.len() < 64,
            "the task settled no accepted attempt in 64 steps: {steps:?}"
        );
        let pools: &[crate::capacity::Pool] = if steps.is_empty() {
            &paid_only
        } else {
            &listed
        };
        let progress = stepped_on_frozen_plans(&mut wide, pools, false, &sleeper, &mut hooks);
        let done = matches!(progress, Progress::Settled { accepted: true, .. });
        steps.push(progress);
        if done {
            break;
        }
    }

    let settlements = settlements_of(&wide, TaskKey(0));
    let [
        AttemptSettlement::Retained {
            retained_session, ..
        },
    ] = settlements.as_slice()
    else {
        panic!("the first attempt fails its gate and its session is retained: {settlements:?}");
    };
    let started = attempts_started(&wide, TaskKey(0));
    assert_eq!(
        started
            .iter()
            .map(|attempt| (
                attempt.generation,
                attempt.attempt,
                attempt.pool.as_deref(),
                attempt.resume_session.as_ref(),
            ))
            .collect::<Vec<_>>(),
        [
            (GenerationId(0), AttemptNumber(1), Some(PAID_POOL), None),
            (
                GenerationId(0),
                AttemptNumber(2),
                Some(PAID_POOL),
                Some(retained_session)
            ),
        ],
        "the retry resumes the first attempt's session on the paid pool it ran on, though \
         `claude-max` is now listed before it: a session is never moved between accounts: \
         {steps:?}"
    );
    assert_eq!(
        worker_profiles(&wide),
        [profile_of(PAID_POOL), profile_of(PAID_POOL)],
        "both workers ran under the paid pool's profile"
    );
}
