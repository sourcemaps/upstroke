use std::time::Duration;

use super::*;
use crate::events::{FailureRecord, ReviewPassOutcome};
use crate::ladder::{FailureKind, FailureOrigin};

fn record(pool: &str, cost: Option<f64>, failure: Option<FailureKind>) -> AttemptRecord {
    AttemptRecord {
        attempt: 1,
        tier: "small".to_owned(),
        model: "m".to_owned(),
        pool: Some(pool.to_owned()),
        resumed: false,
        duration: Duration::ZERO,
        cost_usd: cost,
        reviews: Vec::new(),
        session_id: None,
        usage: None,
        failure: failure.map(|kind| FailureRecord {
            kind,
            origin: FailureOrigin::Worker,
            reason: "r".to_owned(),
            detail: None,
        }),
    }
}

fn review(pool: &str, cost: Option<f64>) -> ReviewRecord {
    ReviewRecord {
        pass: "review".to_owned(),
        agent: "codex".to_owned(),
        model: "m".to_owned(),
        adapter: None,
        preflight_cli_version: None,
        effort: None,
        pool: Some(pool.to_owned()),
        cost_usd: cost,
        outcome: ReviewPassOutcome::Passed,
    }
}

fn legacy(ts: &str, body: EventBody) -> Event {
    Event {
        ts: ts.to_owned(),
        body,
    }
}

fn finished(ts: &str, record: AttemptRecord) -> Event {
    legacy(
        ts,
        EventBody::AttemptFinished {
            task: "t1".to_owned(),
            attempt: record.attempt,
            rung: 0,
            profile: "p".to_owned(),
            parking: None,
            transition: None,
            prepared_commit: None,
            data: Box::new(record),
        },
    )
}

fn signalled(ts: &str, pool: &str, reset_at: Option<&str>) -> Event {
    legacy(
        ts,
        EventBody::PoolExhausted {
            task: "t1".to_owned(),
            data: PoolExhausted {
                pool: pool.to_owned(),
                agent: "claude-code".to_owned(),
                reset_at: reset_at.map(str::to_owned),
                detail: "limit".to_owned(),
            },
        },
    )
}

fn started(ts: &str, task: &str, attempt: u32) -> Event {
    legacy(
        ts,
        EventBody::AttemptStarted {
            task: task.to_owned(),
            attempt,
            rung: 0,
            profile: "p".to_owned(),
            data: crate::events::AttemptStarted {
                tier: "small".to_owned(),
                agent: "claude-code".to_owned(),
                model: "m".to_owned(),
                adapter: None,
                preflight_cli_version: None,
                effort: None,
                selection_origin: None,
                pool: None,
                resume_session: None,
            },
        },
    )
}

fn interrupted(ts: &str, record: AttemptRecord) -> Event {
    legacy(
        ts,
        EventBody::AttemptInterrupted {
            task: "t1".to_owned(),
            attempt: record.attempt,
            rung: 0,
            profile: "p".to_owned(),
            data: Box::new(record),
        },
    )
}

const NOON: &str = "2026-11-23T12:00:00Z";
const ONE: &str = "2026-11-23T13:00:00Z";
const TWO: &str = "2026-11-23T14:00:00Z";
const RESET: &str = "2026-11-23T17:00:00Z";

#[test]
fn a_legacy_log_reduces_to_its_signals_and_its_settled_work_and_nothing_else() {
    let mut limited = record("claude-max", None, Some(FailureKind::RateLimited));
    limited.reviews = vec![review("codex-pro", Some(0.25))];
    let events = [
        legacy(
            NOON,
            EventBody::RunFinished {
                data: crate::events::RunFinished {
                    outcome: crate::events::RunOutcome::Complete,
                    halted_at: None,
                    committed: 0,
                    parked: 0,
                },
            },
        ),
        finished(NOON, limited),
        signalled(ONE, "claude-max", Some(RESET)),
    ];
    assert_eq!(
        of_legacy(&events),
        vec![
            Evidence {
                at: Some(1_795_435_200),
                served_at: None,
                run: 0,
                what: What::Work {
                    served: vec!["codex-pro".to_owned()],
                    limited: Some("claude-max".to_owned()),
                    draws: vec![
                        Draw {
                            pool: "claude-max".to_owned(),
                            usd: None,
                            lower_bound: false,
                        },
                        Draw {
                            pool: "codex-pro".to_owned(),
                            usd: Some(0.25),
                            lower_bound: false,
                        },
                    ],
                },
            },
            Evidence {
                at: Some(1_795_438_800),
                served_at: None,
                run: 0,
                what: What::Signal {
                    pool: "claude-max".to_owned(),
                    reset_at: Some(RESET.to_owned()),
                },
            },
        ]
    );
}

#[test]
fn one_runs_signal_is_retired_by_another_runs_later_success_on_the_same_pool() {
    let refused = of_legacy(&[
        finished(
            NOON,
            record("claude-max", None, Some(FailureKind::RateLimited)),
        ),
        signalled(NOON, "claude-max", Some(RESET)),
    ]);
    let served_later = of_legacy(&[
        started(ONE, "t1", 1),
        finished(TWO, record("claude-max", Some(1.0), None)),
    ]);
    let served_earlier = of_legacy(&[finished(
        "2026-11-23T11:00:00Z",
        record("claude-max", Some(1.0), None),
    )]);

    let merged = merge(vec![
        ("refusing", refused.clone()),
        ("serving", served_later),
    ]);
    assert!(
        exhausted(&merged).is_empty(),
        "a later attempt the pool served, in any repository, proves it is serving again"
    );

    let merged = merge(vec![("serving", served_earlier), ("refusing", refused)]);
    assert_eq!(
        exhausted(&merged).get("claude-max"),
        Some(&Some(RESET.to_owned())),
        "an earlier success proves nothing about a refusal after it, whichever run is \
             listed first"
    );
}

#[test]
fn merging_keeps_each_runs_own_order_whatever_its_timestamps_say() {
    let stepped_back = vec![
        Evidence {
            at: Some(200),
            served_at: None,
            run: 0,
            what: What::Signal {
                pool: "p".to_owned(),
                reset_at: None,
            },
        },
        Evidence {
            at: Some(100),
            served_at: None,
            run: 0,
            what: What::Work {
                served: vec!["p".to_owned()],
                limited: None,
                draws: Vec::new(),
            },
        },
        Evidence {
            at: None,
            served_at: None,
            run: 0,
            what: What::Signal {
                pool: "q".to_owned(),
                reset_at: None,
            },
        },
    ];
    let other = vec![Evidence {
        at: Some(150),
        served_at: None,
        run: 0,
        what: What::Signal {
            pool: "r".to_owned(),
            reset_at: None,
        },
    }];
    let merged = merge(vec![
        ("stepped-back", stepped_back.clone()),
        ("other", other.clone()),
    ]);
    let own: Vec<&Evidence> = merged
        .iter()
        .filter(|item| stepped_back.contains(item))
        .collect();
    assert_eq!(own, stepped_back.iter().collect::<Vec<_>>());
    assert_eq!(merged.first(), other.first(), "150 sorts before 200");
    assert_eq!(
        exhausted(&merged).keys().collect::<Vec<_>>(),
        vec!["q", "r"],
        "the settlement written after the signal still retires it"
    );
}

#[test]
fn a_success_in_the_second_of_another_runs_refusal_does_not_clear_it() {
    let refused = of_legacy(&[
        finished(
            NOON,
            record("claude-max", None, Some(FailureKind::RateLimited)),
        ),
        signalled(NOON, "claude-max", Some(RESET)),
    ]);
    let served = of_legacy(&[finished(NOON, record("claude-max", Some(1.0), None))]);

    for (refusing, serving) in [("01A", "01B"), ("01B", "01A")] {
        for runs in [
            vec![(refusing, refused.clone()), (serving, served.clone())],
            vec![(serving, served.clone()), (refusing, refused.clone())],
        ] {
            let merged = merge(runs);
            assert_eq!(merged.len(), refused.len() + served.len());
            assert_eq!(
                exhausted(&merged),
                BTreeMap::from([("claude-max".to_owned(), Some(RESET.to_owned()))]),
                "refused in run {refusing} and served in run {serving} in the same second: \
                     neither which run is given first nor whose id sorts first decides it"
            );
        }
    }
}

#[test]
fn a_runs_own_success_in_the_second_of_its_refusal_still_clears_it() {
    let recovered = of_legacy(&[
        signalled(NOON, "claude-max", Some(RESET)),
        finished(NOON, record("claude-max", Some(1.0), None)),
    ]);
    assert!(
        exhausted(&merge(vec![("01A", recovered.clone())])).is_empty(),
        "within one run the log's order stands, and the success was written after the refusal"
    );

    let served = of_legacy(&[finished(NOON, record("claude-max", Some(1.0), None))]);
    for (own, other) in [("01A", "01B"), ("01B", "01A")] {
        for runs in [
            vec![(own, recovered.clone()), (other, served.clone())],
            vec![(other, served.clone()), (own, recovered.clone())],
        ] {
            assert!(
                exhausted(&merge(runs)).is_empty(),
                "run {own}'s success after its own refusal still clears it beside run \
                     {other}'s success of the same second"
            );
        }
    }
}

#[test]
fn where_two_runs_refusals_and_successes_cross_the_order_given_still_decides_nothing() {
    let refused_then_served = |refused: &str, served: &str| {
        of_legacy(&[
            signalled(NOON, refused, Some(RESET)),
            finished(NOON, record(served, Some(1.0), None)),
        ])
    };
    let one = refused_then_served("claude-max", "codex-pro");
    let other = refused_then_served("codex-pro", "claude-max");
    assert_eq!(
        exhausted(&merge(vec![("01A", one.clone()), ("01B", other.clone())])),
        exhausted(&merge(vec![("01B", other), ("01A", one)])),
    );
}

#[test]
fn a_draw_before_the_period_is_not_counted_and_an_undated_one_is() {
    let evidence = [
        Evidence {
            at: Some(99),
            served_at: None,
            run: 0,
            what: What::Work {
                served: Vec::new(),
                limited: None,
                draws: vec![Draw {
                    pool: "p".to_owned(),
                    usd: Some(5.0),
                    lower_bound: false,
                }],
            },
        },
        Evidence {
            at: Some(100),
            served_at: None,
            run: 0,
            what: What::Work {
                served: Vec::new(),
                limited: None,
                draws: vec![Draw {
                    pool: "p".to_owned(),
                    usd: Some(2.0),
                    lower_bound: false,
                }],
            },
        },
        Evidence {
            at: None,
            served_at: None,
            run: 0,
            what: What::Work {
                served: Vec::new(),
                limited: None,
                draws: vec![Draw {
                    pool: "p".to_owned(),
                    usd: None,
                    lower_bound: false,
                }],
            },
        },
    ];
    let spend = fold(&evidence, 100).self_spend;
    let drawn = spend.get("p").expect("the pool drew");
    assert_eq!(drawn.usd, Some(2.0));
    assert_eq!(drawn.attempts, 2);
    assert_eq!(drawn.unpriced, 1);
    assert_eq!(
        fold(&evidence, 0).self_spend.get("p").map(|s| s.attempts),
        Some(3)
    );
}

#[test]
fn a_period_filter_never_hides_a_signal_or_the_work_that_retires_one() {
    let evidence = of_legacy(&[
        signalled(NOON, "claude-max", Some(RESET)),
        finished(
            ONE,
            record("codex-pro", None, Some(FailureKind::RateLimited)),
        ),
    ]);
    let later = fold(&evidence, u64::MAX);
    assert!(later.self_spend.is_empty());
    assert_eq!(
        later.exhausted,
        BTreeMap::from([
            ("claude-max".to_owned(), Some(RESET.to_owned())),
            ("codex-pro".to_owned(), None),
        ])
    );
}

const SIXTEEN: &str = "2026-11-23T16:00:00Z";

fn topology(ts: &str, body: TopologyEventBody) -> TopologyEvent {
    TopologyEvent {
        ts: ts.to_owned(),
        body,
    }
}

fn started4(ts: &str, key: u32, pool: &str) -> TopologyEvent {
    use crate::topology::events::{AttemptStarted4, GenerationId, RungBinding};
    topology(
        ts,
        TopologyEventBody::AttemptStarted {
            data: AttemptStarted4 {
                key: crate::topology::registry::TaskKey(key),
                generation: GenerationId(0),
                attempt: AttemptNumber(1),
                rung: 0,
                binding: RungBinding {
                    tier: crate::ir::Tier::Mid,
                    agent: "claude-code".to_owned(),
                    model: "m".to_owned(),
                    pinned: false,
                    effort: crate::ir::Effort::High,
                },
                pool: Some(pool.to_owned()),
                resume_session: None,
                materialization_observed: None,
            },
        },
    )
}

fn settled4(ts: &str, key: u32, record: AttemptRecord) -> TopologyEvent {
    use crate::topology::events::{
        AttemptFinished4, AttemptSettlement, GenerationId, LeaseDisposition, SettlementTransition,
    };
    topology(
        ts,
        TopologyEventBody::AttemptFinished {
            data: Box::new(AttemptFinished4 {
                key: crate::topology::registry::TaskKey(key),
                generation: GenerationId(0),
                attempt: AttemptNumber(record.attempt),
                record: Box::new(record),
                settlement: AttemptSettlement::Closed {
                    transition: SettlementTransition::Succeeded,
                    lease: LeaseDisposition::PredictedReleased,
                },
            }),
        },
    )
}

fn promoted4(ts: &str, key: u32, record: AttemptRecord) -> TopologyEvent {
    use crate::topology::events::{
        CandidateLeaseEffect, CandidatePrepared, CommitSha, GenerationId, GitRef,
    };
    use crate::topology::paths::PathSet;
    let sha = |digit: &str| CommitSha(digit.repeat(40));
    topology(
        ts,
        TopologyEventBody::CandidatePrepared {
            data: Box::new(CandidatePrepared {
                key: crate::topology::registry::TaskKey(key),
                generation: GenerationId(0),
                attempt: Box::new(record),
                base_sha: sha("a"),
                parent_sha: sha("a"),
                tree_sha: sha("b"),
                commit_sha: sha("c"),
                message: "upstroke: t1 attempt 1".to_owned(),
                prepared_ref: GitRef("refs/upstroke/prepared/t1".to_owned()),
                candidate_ref: GitRef("refs/upstroke/candidates/t1".to_owned()),
                actual_paths: PathSet::RepoWide,
                lease_effect: CandidateLeaseEffect::ReplacesPredicted {
                    paths: PathSet::RepoWide,
                },
            }),
        },
    )
}

fn signalled4(ts: &str, pool: &str, reset_at: &str) -> TopologyEvent {
    topology(
        ts,
        TopologyEventBody::PoolExhausted {
            data: PoolExhausted {
                pool: pool.to_owned(),
                agent: "claude-code".to_owned(),
                reset_at: Some(reset_at.to_owned()),
                detail: "limit".to_owned(),
            },
        },
    )
}

fn worked(pool: &str, seconds: u64) -> AttemptRecord {
    AttemptRecord {
        duration: Duration::from_secs(seconds),
        ..record(pool, Some(1.0), None)
    }
}

fn refused4(ts: &str, key: u32, pool: &str, reset_at: &str) -> Vec<TopologyEvent> {
    vec![
        started4(ts, key, pool),
        signalled4(ts, pool, reset_at),
        settled4(ts, key, record(pool, None, Some(FailureKind::RateLimited))),
    ]
}

fn refused_legacy(ts: &str, pool: &str, reset_at: &str) -> Vec<Evidence> {
    of_legacy(&[
        finished(ts, record(pool, None, Some(FailureKind::RateLimited))),
        signalled(ts, pool, Some(reset_at)),
    ])
}

fn held(pool: &str, reset_at: &str) -> BTreeMap<String, Option<String>> {
    BTreeMap::from([(pool.to_owned(), Some(reset_at.to_owned()))])
}

fn both_ways(one: &[Evidence], other: &[Evidence]) -> [Vec<Evidence>; 2] {
    [
        merge(vec![("01A", one.to_vec()), ("01B", other.to_vec())]),
        merge(vec![("01B", other.to_vec()), ("01A", one.to_vec())]),
    ]
}

#[test]
fn a_record_is_dated_by_its_start_and_duration_and_never_after_its_settlement() {
    let served_at = |events: &[TopologyEvent]| -> Vec<Option<u64>> {
        of_topology(events)
            .iter()
            .map(|item| item.served_at)
            .collect()
    };
    let eleven = 1_795_431_600;
    assert_eq!(
        served_at(&[
            started4("2026-11-23T11:00:00Z", 1, "shared"),
            promoted4("2026-11-23T11:20:00Z", 1, worked("shared", 60)),
        ]),
        vec![Some(eleven + 60)]
    );
    assert_eq!(
        served_at(&[
            started4("2026-11-23T10:00:00Z", 1, "shared"),
            started4("2026-11-23T11:00:00Z", 1, "shared"),
            settled4("2026-11-23T11:20:00Z", 1, worked("shared", 90)),
        ]),
        vec![Some(eleven + 90)],
        "the latest start of the attempt dates it"
    );
    assert_eq!(
        served_at(&[
            started4("2026-11-23T11:00:00Z", 1, "shared"),
            settled4("2026-11-23T11:20:00Z", 1, worked("shared", 7200)),
        ]),
        vec![Some(eleven + 1200)],
        "never later than the settlement"
    );
    assert_eq!(
        served_at(&[
            started4("2026-11-23T11:00:00Z", 2, "shared"),
            settled4("2026-11-23T11:20:00Z", 1, worked("shared", 60)),
        ]),
        vec![None],
        "another attempt's start does not date this one"
    );
    assert!(
        of_legacy(&[finished(NOON, worked("shared", 60))])
            .iter()
            .all(|item| item.served_at.is_none())
    );
}

#[test]
fn a_legacy_record_is_dated_by_its_start_and_duration_as_a_schema_4_one_is() {
    let served_at = |events: &[Event]| -> Vec<Option<u64>> {
        of_legacy(events)
            .iter()
            .map(|item| item.served_at)
            .collect()
    };
    let eleven = 1_795_431_600;
    assert_eq!(
        served_at(&[
            started("2026-11-23T10:00:00Z", "t1", 1),
            started("2026-11-23T11:00:00Z", "t1", 1),
            finished("2026-11-23T11:20:00Z", worked("shared", 90)),
        ]),
        vec![Some(eleven + 90)],
        "the latest start of the attempt dates it"
    );
    assert_eq!(
        served_at(&[
            started("2026-11-23T11:00:00Z", "t1", 1),
            finished("2026-11-23T11:20:00Z", worked("shared", 7200)),
        ]),
        vec![Some(eleven + 1200)],
        "never later than the settlement"
    );
    assert_eq!(
        served_at(&[
            started("2026-11-23T11:00:00Z", "t1", 2),
            started("2026-11-23T11:00:00Z", "t2", 1),
            finished("2026-11-23T11:20:00Z", worked("shared", 60)),
            started("2026-11-23T11:30:00Z", "t1", 1),
        ]),
        vec![None],
        "another attempt's start, another task's, or one after the settlement does not date it"
    );
    assert_eq!(
        served_at(&[
            started("2026-11-23T11:00:00Z", "t1", 1),
            signalled("2026-11-23T11:10:00Z", "shared", Some(RESET)),
            interrupted(
                "2026-11-23T11:20:00Z",
                record("shared", None, Some(FailureKind::Interrupted)),
            ),
        ]),
        vec![None, None],
        "an interrupted attempt's record has a failure, so it is not dated, and a signal is no \
             attempt's record"
    );
}

#[test]
fn a_success_settled_after_another_runs_refusal_from_service_before_it_leaves_it_standing() {
    let served = of_topology(&[
        started4("2026-11-23T11:00:00Z", 1, "shared"),
        promoted4("2026-11-23T11:20:00Z", 1, worked("shared", 60)),
    ]);
    let refused = of_topology(&refused4("2026-11-23T11:05:00Z", 2, "shared", SIXTEEN));
    assert_eq!(exhausted(&refused), held("shared", SIXTEEN));

    let mut pool = crate::capacity::Pool::discovered(
        "shared",
        crate::capacity::PoolKind::SubscriptionWindow,
        "claude-code",
        vec![
            crate::capacity::Source::Signals,
            crate::capacity::Source::SelfMetered,
        ],
    );
    pool.safety_margin = 0.0;
    pool.reserve = 0.0;
    pool.monthly_allowance = crate::capacity::Allowance::Units(100.0);
    for merged in both_ways(&served, &refused) {
        let observations = fold(&merged, 0);
        assert_eq!(
            observations.exhausted,
            held("shared", SIXTEEN),
            "the worker served `shared` from 11:00:00 to 11:01:00 and settled at 11:20; the \
                 other run's refusal at 11:05 came after that service and stands"
        );
        let estimates = crate::capacity::estimate(std::slice::from_ref(&pool), &observations);
        assert_eq!(
            estimates[0].remaining,
            crate::capacity::Remaining::Exhausted
        );
    }

    let refused = refused_legacy("2026-11-23T11:05:00Z", "shared", SIXTEEN);
    for merged in both_ways(&served, &refused) {
        assert_eq!(
            exhausted(&merged),
            held("shared", SIXTEEN),
            "a refusal in a log of schemas 1-3 stands by the same rule"
        );
    }
}

#[test]
fn the_serving_runs_own_later_evidence_does_not_carry_its_success_past_the_refusal() {
    let served = of_topology(&[
        started4("2026-11-23T11:00:00Z", 1, "shared"),
        started4("2026-11-23T11:08:00Z", 3, "other"),
        settled4("2026-11-23T11:10:00Z", 3, worked("other", 60)),
        promoted4("2026-11-23T11:20:00Z", 1, worked("shared", 60)),
    ]);
    let refused = of_topology(&refused4("2026-11-23T11:05:00Z", 2, "shared", SIXTEEN));
    for merged in both_ways(&served, &refused) {
        assert_eq!(
            exhausted(&merged),
            held("shared", SIXTEEN),
            "the serving run's attempt on `other` at 11:10 is between the refusal and the \
                 settlement, and changes nothing"
        );
    }
}

#[test]
fn the_later_refusers_stale_success_leaves_the_other_runs_refusal_standing() {
    let earlier = of_topology(&refused4("2026-11-23T11:05:00Z", 1, "shared", SIXTEEN));
    let mut later_events = vec![started4("2026-11-23T11:00:00Z", 2, "shared")];
    later_events.extend(refused4("2026-11-23T11:10:00Z", 3, "shared", RESET));
    later_events.push(settled4("2026-11-23T11:15:00Z", 2, worked("shared", 120)));
    let later = of_topology(&later_events);
    for merged in both_ways(&earlier, &later) {
        assert_eq!(
            exhausted(&merged),
            held("shared", SIXTEEN),
            "served from 11:00 to 11:02 and settled at 11:15: the success retires its own \
                 run's refusal, as one log does, and the other run's refusal at 11:05 stands"
        );
    }

    let earlier = refused_legacy("2026-11-23T11:05:00Z", "shared", SIXTEEN);
    for merged in both_ways(&earlier, &later) {
        assert_eq!(exhausted(&merged), held("shared", SIXTEEN));
    }
}

#[test]
fn a_worker_that_served_after_another_runs_refusal_retires_it() {
    let served = of_topology(&[
        started4("2026-11-23T11:04:00Z", 1, "shared"),
        promoted4("2026-11-23T11:20:00Z", 1, worked("shared", 120)),
    ]);
    let refused = of_topology(&refused4("2026-11-23T11:05:00Z", 2, "shared", SIXTEEN));
    for merged in both_ways(&served, &refused) {
        assert!(
            exhausted(&merged).is_empty(),
            "the worker served `shared` until 11:06, after the refusal at 11:05"
        );
    }
    let legacy = refused_legacy("2026-11-23T11:05:00Z", "shared", SIXTEEN);
    for merged in both_ways(&served, &legacy) {
        assert!(exhausted(&merged).is_empty());
    }

    let undated = of_topology(&refused4("not a time", 2, "shared", SIXTEEN));
    for merged in both_ways(&served, &undated) {
        assert_eq!(
            exhausted(&merged),
            held("shared", SIXTEEN),
            "an undated refusal yields to its own run alone"
        );
    }
}

#[test]
fn a_reviewers_pool_is_dated_by_the_end_of_the_worker_it_reviewed() {
    let reviewed = |seconds| {
        let mut record = worked("worker", seconds);
        record.reviews = vec![review("shared", Some(0.25))];
        record
    };
    let refused = of_topology(&refused4("2026-11-23T11:05:00Z", 2, "shared", SIXTEEN));

    let before = of_topology(&[
        started4("2026-11-23T11:00:00Z", 1, "worker"),
        settled4("2026-11-23T11:20:00Z", 1, reviewed(60)),
    ]);
    for merged in both_ways(&before, &refused) {
        assert_eq!(
            exhausted(&merged),
            held("shared", SIXTEEN),
            "the worker ended at 11:01, the earliest its review can have run, before the \
                 refusal"
        );
    }

    let after = of_topology(&[
        started4("2026-11-23T11:04:00Z", 1, "worker"),
        settled4("2026-11-23T11:20:00Z", 1, reviewed(120)),
    ]);
    for merged in both_ways(&after, &refused) {
        assert!(
            exhausted(&merged).is_empty(),
            "the worker ended at 11:06, so its review ran after the refusal"
        );
    }
}

#[test]
fn a_success_with_no_attempt_started_retires_only_its_own_runs_refusal() {
    let mut serving_events = refused4("2026-11-23T11:02:00Z", 3, "shared", RESET);
    serving_events.push(promoted4("2026-11-23T11:20:00Z", 1, worked("shared", 60)));
    let serving = of_topology(&serving_events);
    let refused = of_topology(&refused4("2026-11-23T11:05:00Z", 2, "shared", SIXTEEN));
    for merged in both_ways(&serving, &refused) {
        assert_eq!(
            exhausted(&merged),
            held("shared", SIXTEEN),
            "with no dated start the success retires its own run's refusal at 11:02 and not \
                 the other run's at 11:05"
        );
    }

    let refused = refused_legacy("2026-11-23T11:05:00Z", "shared", SIXTEEN);
    for merged in both_ways(&serving, &refused) {
        assert_eq!(exhausted(&merged), held("shared", SIXTEEN));
    }
}

fn refused_at_eleven_five() -> [Vec<Evidence>; 2] {
    [
        of_topology(&refused4("2026-11-23T11:05:00Z", 2, "shared", SIXTEEN)),
        refused_legacy("2026-11-23T11:05:00Z", "shared", SIXTEEN),
    ]
}

#[test]
fn a_legacy_success_served_before_another_runs_refusal_and_settled_after_leaves_it_standing() {
    let served = of_legacy(&[
        started("2026-11-23T11:00:00Z", "t1", 1),
        finished("2026-11-23T11:20:00Z", worked("shared", 60)),
    ]);
    for refused in refused_at_eleven_five() {
        for merged in both_ways(&served, &refused) {
            assert_eq!(
                exhausted(&merged),
                held("shared", SIXTEEN),
                "the legacy worker served `shared` from 11:00:00 to 11:01:00 and settled at \
                     11:20; the other run's refusal at 11:05, of either schema, came after that \
                     service and stands"
            );
        }
    }
}

#[test]
fn a_legacy_worker_that_served_after_another_runs_refusal_retires_it() {
    let served = of_legacy(&[
        started("2026-11-23T11:04:00Z", "t1", 1),
        finished("2026-11-23T11:20:00Z", worked("shared", 120)),
    ]);
    for refused in refused_at_eleven_five() {
        for merged in both_ways(&served, &refused) {
            assert!(
                exhausted(&merged).is_empty(),
                "the legacy worker served `shared` until 11:06, after the refusal at 11:05"
            );
        }
    }

    let undated = of_topology(&refused4("not a time", 2, "shared", SIXTEEN));
    for merged in both_ways(&served, &undated) {
        assert_eq!(
            exhausted(&merged),
            held("shared", SIXTEEN),
            "an undated refusal yields to its own run alone"
        );
    }
}

#[test]
fn a_legacy_success_with_no_attempt_started_retires_only_its_own_runs_refusal() {
    let serving = of_legacy(&[
        finished(
            "2026-11-23T11:02:00Z",
            record("shared", None, Some(FailureKind::RateLimited)),
        ),
        signalled("2026-11-23T11:02:00Z", "shared", Some(RESET)),
        finished(
            "2026-11-23T11:20:00Z",
            AttemptRecord {
                attempt: 2,
                ..worked("shared", 60)
            },
        ),
    ]);
    assert!(
        exhausted(&serving).is_empty(),
        "alone, the log folds as it always did: its success retires its own refusal"
    );
    for refused in refused_at_eleven_five() {
        for merged in both_ways(&serving, &refused) {
            assert_eq!(
                exhausted(&merged),
                held("shared", SIXTEEN),
                "with no dated start the legacy success retires its own run's refusal at \
                     11:02 and not the other run's at 11:05"
            );
        }
    }
}

fn used() -> crate::ir::Usage {
    crate::ir::Usage {
        input_tokens: Some(1_200),
        output_tokens: Some(300),
        ..crate::ir::Usage::default()
    }
}

fn failing(
    kind: FailureKind,
    origin: FailureOrigin,
    usage: Option<crate::ir::Usage>,
    record: AttemptRecord,
) -> AttemptRecord {
    AttemptRecord {
        duration: Duration::from_secs(1),
        usage,
        failure: Some(FailureRecord {
            kind,
            origin,
            reason: "r".to_owned(),
            detail: None,
        }),
        ..record
    }
}

#[test]
fn a_record_with_a_failure_is_not_dated_whatever_its_kind_origin_usage_or_cost() {
    let kinds = [
        FailureKind::NoChain,
        FailureKind::EmptyDiff,
        FailureKind::AgentError,
        FailureKind::Timeout,
        FailureKind::RateLimited,
        FailureKind::GateFailed,
        FailureKind::TestProvenance,
        FailureKind::ReviewInputTooLarge,
        FailureKind::ReviewInputOpaque,
        FailureKind::ReviewFailed,
        FailureKind::ReviewUnavailable,
        FailureKind::NeedsHuman,
        FailureKind::Declined,
        FailureKind::Interrupted,
    ];
    let served_at = |evidence: Vec<Evidence>| -> Vec<Option<u64>> {
        evidence.iter().map(|item| item.served_at).collect()
    };
    let schema_4 = |record: &AttemptRecord| {
        served_at(of_topology(&[
            started4("2026-11-23T11:00:00Z", 1, "shared"),
            settled4("2026-11-23T11:20:00Z", 1, record.clone()),
        ]))
    };
    let legacy = |record: &AttemptRecord| {
        served_at(of_legacy(&[
            started("2026-11-23T11:00:00Z", "t1", 1),
            finished("2026-11-23T11:20:00Z", record.clone()),
        ]))
    };
    let eleven = 1_795_431_600;
    for kind in kinds {
        for origin in [FailureOrigin::Worker, FailureOrigin::Reviewer] {
            for (usage, cost) in [(None, None), (Some(used()), Some(0.04))] {
                let failed = failing(kind, origin, usage, record("shared", cost, None));
                assert_eq!(schema_4(&failed), vec![None], "{failed:?}");
                assert_eq!(legacy(&failed), vec![None], "{failed:?}");

                let passed = AttemptRecord {
                    failure: None,
                    ..failed
                };
                assert_eq!(
                    schema_4(&passed),
                    vec![Some(eleven + 1)],
                    "the same record with no failure is dated: {passed:?}"
                );
                assert_eq!(
                    legacy(&passed),
                    vec![Some(eleven + 1)],
                    "the same record with no failure is dated: {passed:?}"
                );
            }
        }
    }
}

fn failed_on_shared() -> Vec<AttemptRecord> {
    let mut records = Vec::new();
    for (usage, cost) in [(None, None), (Some(used()), Some(0.04))] {
        for kind in [
            FailureKind::AgentError,
            FailureKind::Timeout,
            FailureKind::GateFailed,
        ] {
            records.push(failing(
                kind,
                FailureOrigin::Worker,
                usage.clone(),
                record("shared", cost, None),
            ));
        }
        let reviewed = AttemptRecord {
            reviews: vec![ReviewRecord {
                outcome: ReviewPassOutcome::Failed,
                ..review("shared", cost)
            }],
            ..record("worker", cost, None)
        };
        records.push(failing(
            FailureKind::ReviewFailed,
            FailureOrigin::Reviewer,
            usage,
            reviewed,
        ));
    }
    records
}

#[test]
fn a_failed_attempt_retires_its_own_runs_refusal_and_not_another_runs_older_one() {
    for failed in failed_on_shared() {
        let pool = failed
            .pool
            .clone()
            .expect("the record names its worker's pool");
        let schema_4 = |mut events: Vec<TopologyEvent>| {
            events.extend([
                started4("2026-11-23T11:06:00Z", 1, &pool),
                settled4("2026-11-23T11:06:02Z", 1, failed.clone()),
            ]);
            of_topology(&events)
        };
        let legacy = |mut events: Vec<Event>| {
            events.extend([
                started("2026-11-23T11:06:00Z", "t1", 2),
                finished(
                    "2026-11-23T11:06:02Z",
                    AttemptRecord {
                        attempt: 2,
                        ..failed.clone()
                    },
                ),
            ]);
            of_legacy(&events)
        };

        for erring in [schema_4(Vec::new()), legacy(Vec::new())] {
            for refused in refused_at_eleven_five() {
                for merged in both_ways(&erring, &refused) {
                    assert_eq!(
                        exhausted(&merged),
                        held("shared", SIXTEEN),
                        "{failed:?} served `shared` from 11:06:00 to 11:06:01 and failed: its \
                             record does not date its usage, so the other run's refusal at 11:05 \
                             stands"
                    );
                }
            }
        }

        for own in [
            schema_4(refused4("2026-11-23T11:05:30Z", 3, "shared", RESET)),
            legacy(vec![
                finished(
                    "2026-11-23T11:05:30Z",
                    record("shared", None, Some(FailureKind::RateLimited)),
                ),
                signalled("2026-11-23T11:05:30Z", "shared", Some(RESET)),
            ]),
        ] {
            assert!(
                exhausted(&own).is_empty(),
                "{failed:?}: alone, the log folds as it always did, and the failed attempt \
                     retires its own run's refusal of the pool it served"
            );
            for refused in refused_at_eleven_five() {
                for merged in both_ways(&own, &refused) {
                    assert_eq!(
                        exhausted(&merged),
                        held("shared", SIXTEEN),
                        "{failed:?} retires its own run's refusal at 11:05:30 and not the \
                             other run's at 11:05, whose reset the pool shows"
                    );
                }
            }
        }
    }
}

#[test]
fn a_later_attempt_that_passed_retires_the_refusal_a_failed_one_left_standing() {
    let failed = failing(
        FailureKind::AgentError,
        FailureOrigin::Worker,
        None,
        record("shared", None, None),
    );
    let mut schema_4 = vec![
        started4("2026-11-23T11:06:00Z", 1, "shared"),
        settled4("2026-11-23T11:06:02Z", 1, failed.clone()),
    ];
    let mut legacy = vec![
        started("2026-11-23T11:06:00Z", "t1", 1),
        finished("2026-11-23T11:06:02Z", failed),
    ];
    for refused in refused_at_eleven_five() {
        for erring in [of_topology(&schema_4), of_legacy(&legacy)] {
            for merged in both_ways(&erring, &refused) {
                assert_eq!(
                    exhausted(&merged),
                    held("shared", SIXTEEN),
                    "the failed attempt alone leaves the refusal at 11:05 standing"
                );
            }
        }
    }

    schema_4.extend([
        started4("2026-11-23T11:07:00Z", 2, "shared"),
        promoted4("2026-11-23T11:20:00Z", 2, worked("shared", 60)),
    ]);
    legacy.extend([
        started("2026-11-23T11:07:00Z", "t1", 2),
        finished(
            "2026-11-23T11:20:00Z",
            AttemptRecord {
                attempt: 2,
                ..worked("shared", 60)
            },
        ),
    ]);
    for refused in refused_at_eleven_five() {
        for serving in [of_topology(&schema_4), of_legacy(&legacy)] {
            for merged in both_ways(&serving, &refused) {
                assert!(
                    exhausted(&merged).is_empty(),
                    "the attempt that passed served `shared` from 11:07 to 11:08, after the \
                         refusal at 11:05"
                );
            }
        }
    }
}
