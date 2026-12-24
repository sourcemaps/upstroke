#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::fixtures::{legacy_line, legacy_run_started};
use super::*;

#[test]
fn the_gatherer_holds_a_schema_4_logs_signalled_pool_at_its_reset() {
    let tree = crate::workspace_manager::fixture::scratch("capacity-schema4-signal");
    let repo = tree.path();
    let _run = schema_4_run_signalling(repo, SCHEMA_4_RUN, "claude-max", FIVE_THIRTY);

    let (gathered, warnings) = folded(repo);

    assert_eq!(warnings, Vec::<String>::new());
    assert_eq!(
        gathered.observations.exhausted,
        exhausted(&[("claude-max", Some(FIVE_THIRTY))]),
        "the legacy read refuses a schema-4 log at its second line and held no pool"
    );
    assert_eq!((gathered.runs, gathered.unread), (1, 0));
    assert_eq!(gathered.basis, Basis::Repository);

    let rendered = capacity_report(repo).render();
    assert!(
        rendered.contains(&format!(
            "claude-max: exhausted [signal] resets {FIVE_THIRTY}"
        )),
        "{rendered}"
    );
    assert!(
        rendered.contains(
            "scope: machine — signals and self-metered draw are folded from 1 run across 1 \
             repository on this machine"
        ),
        "{rendered}"
    );
    assert!(!rendered.contains("warning:"), "{rendered}");
}

#[test]
fn a_schema_4_logs_spend_counts_every_settled_attempt_once_worker_and_reviews_alike() {
    let tree = crate::workspace_manager::fixture::scratch("capacity-schema4-spend");
    let repo = tree.path();
    let mut run = Schema4Run::started(repo, SCHEMA_4_RUN);

    run.begin_attempt(ALPHA, "claude-max");
    let refused_in_review = failed(
        priced(
            settled(
                Some("claude-max"),
                vec![priced_review(
                    "review",
                    "copilot-pro",
                    0.25,
                    ReviewPassOutcome::Unavailable,
                )],
            ),
            0.5,
        ),
        FailureKind::RateLimited,
        FailureOrigin::Reviewer,
    );
    run.push(finished(refused_in_review));

    run.begin_attempt(BETA, "claude-max");
    let passes = run.obliged_passes(BETA);
    assert_eq!(passes, ["review"], "the fixture's run obliges one pass");
    let accepted = priced(
        settled(
            Some("claude-max"),
            vec![priced_review(
                "review",
                "copilot-pro",
                0.75,
                ReviewPassOutcome::Passed,
            )],
        ),
        1.25,
    );
    run.push(prepared(accepted));

    let (gathered, warnings) = folded(repo);

    assert_eq!(warnings, Vec::<String>::new());
    assert_eq!((gathered.runs, gathered.unread), (1, 0));
    let spent = |usd: f64| Spend {
        usd: Some(usd),
        attempts: 2,
        unpriced: 0,
    };
    assert_eq!(
        gathered.observations.self_spend,
        BTreeMap::from([
            ("claude-max".to_owned(), spent(1.75)),
            ("copilot-pro".to_owned(), spent(1.0)),
        ]),
        "one `attempt_finished` and one `candidate_prepared`, each counted once"
    );
    assert_eq!(
        gathered.observations.exhausted,
        BTreeMap::new(),
        "the accepted attempt's review passed on the pool the earlier one was refused on"
    );
}

#[test]
fn a_schema_4_logs_interrupted_attempt_counts_once_unpriced_on_the_pool_it_started_on() {
    let tree = crate::workspace_manager::fixture::scratch("capacity-schema4-interrupted");
    let repo = tree.path();
    let mut run = Schema4Run::started(repo, SCHEMA_4_RUN);

    run.begin_attempt(ALPHA, "claude-max");
    run.push(finished(failed(
        priced(settled(Some("claude-max"), Vec::new()), 1.0),
        FailureKind::RateLimited,
        FailureOrigin::Worker,
    )));

    run.begin_attempt(BETA, "claude-max");
    run.push(interrupted(BETA));

    let (gathered, warnings) = folded(repo);

    assert_eq!(warnings, Vec::<String>::new());
    assert_eq!((gathered.runs, gathered.unread), (1, 0));
    assert_eq!(
        gathered.observations.self_spend,
        BTreeMap::from([(
            "claude-max".to_owned(),
            Spend {
                usd: Some(1.0),
                attempts: 2,
                unpriced: 1,
            },
        )]),
        "the interrupted attempt drew on the pool it started on, at a cost nothing recorded"
    );

    let rendered = capacity_report(repo).render();
    assert!(
        rendered.contains(
            "claude-max: exhausted [signal] — upstroke on this machine drew, this month, \
             $1.0000? over 2 attempt(s)"
        ),
        "{rendered}"
    );
}

fn charge(cost_usd: Option<f64>, reviews: Vec<crate::events::ReviewRecord>) -> TopologyEvent {
    use crate::topology::events::{AttemptCharged, AttemptNumber, GenerationId};
    topology(TopologyEventBody::AttemptCharged {
        data: AttemptCharged {
            key: BETA,
            generation: GenerationId(0),
            attempt: AttemptNumber(1),
            cost_usd,
            reviews,
        },
    })
}

fn passed(pool: &str, usd: f64) -> crate::events::ReviewRecord {
    priced_review("review", pool, usd, ReviewPassOutcome::Passed)
}

fn spent(usd: Option<f64>, attempts: u32, unpriced: u32) -> Spend {
    Spend {
        usd,
        attempts,
        unpriced,
    }
}

#[test]
fn a_schema_4_charge_replaces_the_unpriced_draw_of_its_interruption() {
    let tree = crate::workspace_manager::fixture::scratch("capacity-schema4-charged");
    let repo = tree.path();
    let mut run = schema_4_run_signalling(repo, SCHEMA_4_RUN, "claude-max", FIVE_THIRTY);
    run.begin_attempt(BETA, "claude-max");
    run.push(charge(
        Some(0.5),
        vec![passed("claude-max", 0.25), passed("copilot-pro", 0.125)],
    ));

    let expected = BTreeMap::from([
        ("claude-max".to_owned(), spent(Some(0.75), 3, 1)),
        ("copilot-pro".to_owned(), spent(Some(0.125), 1, 0)),
    ]);
    for settled in [false, true] {
        if settled {
            run.push(interrupted(BETA));
        }
        let (gathered, warnings) = folded(repo);
        assert_eq!(warnings, Vec::<String>::new());
        assert_eq!((gathered.runs, gathered.unread), (1, 0));
        assert_eq!(
            gathered.observations.self_spend, expected,
            "the refused attempt draws once unpriced, and the charged one once for its worker \
             and once for each pass; interruption in the log: {settled}"
        );
        assert_eq!(
            gathered.observations.exhausted,
            exhausted(&[("claude-max", Some(FIVE_THIRTY))]),
            "a charge says nothing about success, so the pool stays held; interruption in the \
             log: {settled}"
        );
    }

    let ended = |pool: Option<&str>, cost_usd: Option<f64>| {
        observe_topology(&[
            started(ALPHA, Some("claude-max")),
            interrupted(ALPHA),
            started(BETA, pool),
            charge(cost_usd, vec![passed("copilot-pro", 0.125)]),
            interrupted(BETA),
        ])
        .self_spend
    };
    let copilot = || ("copilot-pro".to_owned(), spent(Some(0.125), 1, 0));
    assert_eq!(
        ended(Some("claude-max"), None),
        BTreeMap::from([("claude-max".to_owned(), spent(None, 2, 2)), copilot()]),
        "a charge without a worker's price is one unpriced draw, and so is the interruption of \
         the attempt that has no charge"
    );
    assert_eq!(
        ended(None, Some(0.5)),
        BTreeMap::from([("claude-max".to_owned(), spent(None, 1, 1)), copilot()]),
        "a start that names no pool leaves the worker's price on none"
    );
}

#[test]
fn a_schema_4_charge_marks_a_review_that_was_cut_off_as_a_lower_bound() {
    use crate::topology::events::{
        InfrastructureKind, MergeVerificationCharged, MergeVerificationInterrupted,
        MergeVerificationUnavailable, SequenceId, UnavailableCause, UnavailableOutcome,
    };

    let cut_off = || {
        priced_review(
            "review",
            "copilot-pro",
            0.25,
            ReviewPassOutcome::Unavailable,
        )
    };

    let tree = crate::workspace_manager::fixture::scratch("capacity-schema4-cut-off-review");
    let repo = tree.path();
    let mut run = schema_4_run_signalling(repo, SCHEMA_4_RUN, "claude-max", FIVE_THIRTY);
    run.begin_attempt(BETA, "claude-max");
    run.push(charge(
        Some(0.5),
        vec![passed("claude-max", 0.125), cut_off()],
    ));
    for settled in [false, true] {
        if settled {
            run.push(interrupted(BETA));
        }
        let (gathered, warnings) = folded(repo);
        assert_eq!(warnings, Vec::<String>::new());
        assert_eq!((gathered.runs, gathered.unread), (1, 0));
        assert_eq!(
            gathered.observations.self_spend,
            BTreeMap::from([
                ("claude-max".to_owned(), spent(Some(0.625), 3, 1)),
                ("copilot-pro".to_owned(), spent(Some(0.25), 1, 1)),
            ]),
            "the cut-off pass is one draw at a price that is a lower bound, and only the refused \
             attempt is unpriced on the worker's pool; interruption in the log: {settled}"
        );
    }

    let spend = |events: &[TopologyEvent]| observe_topology(events).self_spend;
    let on_copilot = |unpriced: u32| {
        BTreeMap::from([("copilot-pro".to_owned(), spent(Some(0.25), 1, unpriced))])
    };

    let mut verification = vec![topology(TopologyEventBody::MergeVerificationCharged {
        data: MergeVerificationCharged {
            sequence: SequenceId(1),
            reviews: vec![cut_off()],
        },
    })];
    assert_eq!(
        spend(&verification),
        on_copilot(1),
        "the charge of a merge verification marks its cut-off pass the same way"
    );
    verification.push(topology(TopologyEventBody::MergeVerificationInterrupted {
        data: MergeVerificationInterrupted {
            sequence: SequenceId(1),
            detail: "the coordinator that held this verification did not survive it".to_owned(),
        },
    }));
    assert_eq!(
        spend(&verification),
        on_copilot(1),
        "the interruption of a charged verification adds nothing"
    );

    assert_eq!(
        spend(&[finished(failed(
            settled(None, vec![cut_off()]),
            FailureKind::ReviewUnavailable,
            FailureOrigin::Reviewer,
        ))]),
        on_copilot(0),
        "the same pass in a settled attempt's record is no lower bound"
    );
    assert_eq!(
        spend(&[topology(TopologyEventBody::MergeVerificationUnavailable {
            data: MergeVerificationUnavailable {
                sequence: SequenceId(1),
                cause: UnavailableCause::Infrastructure {
                    kind: InfrastructureKind::ReviewerTimeout,
                },
                outcome: UnavailableOutcome::Deferred { defers: 1 },
                reviews: vec![cut_off()],
            },
        })]),
        on_copilot(0),
        "nor is it in a verification's terminal"
    );

    let on_no_pool = crate::events::ReviewRecord {
        pool: None,
        ..cut_off()
    };
    assert_eq!(
        spend(&[charge(None, vec![passed("copilot-pro", 0.25), on_no_pool])]),
        on_copilot(0),
        "a cut-off pass that names no pool marks no other pass's price"
    );
}

#[test]
fn an_unresumed_runs_in_flight_attempt_counts_once_unpriced_on_the_pool_it_started_on() {
    let tree = crate::workspace_manager::fixture::scratch("capacity-schema4-in-flight");
    let repo = tree.path();
    let mut run = Schema4Run::started(repo, SCHEMA_4_RUN);

    run.begin_attempt(ALPHA, "claude-max");
    run.push(finished(failed(
        priced(settled(Some("claude-max"), Vec::new()), 1.0),
        FailureKind::RateLimited,
        FailureOrigin::Worker,
    )));

    run.begin_attempt(BETA, "claude-max");

    let (gathered, warnings) = folded(repo);

    assert_eq!(warnings, Vec::<String>::new());
    assert_eq!((gathered.runs, gathered.unread), (1, 0));
    assert_eq!(
        gathered.observations.self_spend,
        BTreeMap::from([(
            "claude-max".to_owned(),
            Spend {
                usd: Some(1.0),
                attempts: 2,
                unpriced: 1,
            },
        )]),
        "nothing holds the run, so the attempt its log leaves in flight was cut off on the \
         pool it started on, at a cost nothing recorded"
    );

    let status = crate::status::render(
        &crate::status::load(repo, Some(SCHEMA_4_RUN)).expect("the run's status"),
    );
    assert!(
        status.contains("claude-max: 2 attempt(s), $1.0000?"),
        "`status` counts the in-flight attempt the same way: {status}"
    );

    let rendered = capacity_report(repo).render();
    assert!(
        rendered.contains(
            "claude-max: exhausted [signal] — upstroke on this machine drew, this month, \
             $1.0000? over 2 attempt(s)"
        ),
        "{rendered}"
    );

    let _held = crate::rundir::RunLock::acquire(&crate::rundir::public_dir(repo, SCHEMA_4_RUN))
        .expect("hold the run as its coordinator would");
    let (gathered, warnings) = folded(repo);

    assert_eq!(warnings, Vec::<String>::new());
    assert_eq!(
        gathered.observations.self_spend,
        BTreeMap::from([(
            "claude-max".to_owned(),
            Spend {
                usd: Some(1.0),
                attempts: 1,
                unpriced: 0,
            },
        )]),
        "a live coordinator still owns the attempt in flight, so it is not counted yet"
    );
}

#[test]
fn an_interrupted_attempt_whose_start_names_no_pool_adds_to_no_pools_spend() {
    let settled_on_the_pool = [
        started(ALPHA, Some("claude-max")),
        finished(failed(
            priced(settled(Some("claude-max"), Vec::new()), 1.0),
            FailureKind::RateLimited,
            FailureOrigin::Worker,
        )),
    ];
    let before = observe_topology(&settled_on_the_pool).self_spend;
    assert_eq!(
        before,
        BTreeMap::from([(
            "claude-max".to_owned(),
            Spend {
                usd: Some(1.0),
                attempts: 1,
                unpriced: 0,
            },
        )]),
        "the premise: one settled attempt, priced, on the pool"
    );

    let mut no_start = settled_on_the_pool.to_vec();
    no_start.push(interrupted(BETA));
    assert_eq!(
        observe_topology(&no_start).self_spend,
        before,
        "no `attempt_started` names this attempt, and another attempt's start is not its own"
    );

    let mut no_pool = settled_on_the_pool.to_vec();
    no_pool.extend([started(BETA, None), interrupted(BETA)]);
    assert_eq!(
        observe_topology(&no_pool).self_spend,
        before,
        "its `attempt_started` names no pool"
    );
}

#[test]
fn a_schema_4_logs_integration_review_passes_count_once_on_the_pools_they_drew_on() {
    use crate::events::ReviewRecord;
    use crate::topology::events::{
        CandidateRef, CommitSha, FrozenSpawn, GenerationId, GitRef, InfrastructureKind,
        MergePrepared, MergeRejected, MergeVerificationCharged, MergeVerificationInterrupted,
        MergeVerificationStarted, MergeVerificationUnavailable, PreparedDisposition,
        RejectionDisposition, RejectionLeaseEffect, SequenceId, SpawnAdmission, UnavailableCause,
        UnavailableOutcome, VerificationBasis, VerificationRecord, VerificationSource,
        VerificationVerdict,
    };
    use crate::topology::paths::PathSet;
    use crate::topology::registry::TaskKey;

    const REPAIR: TaskKey = TaskKey(2);
    let tree = crate::workspace_manager::fixture::scratch("capacity-schema4-integration");
    let run = Schema4Run::started(tree.path(), SCHEMA_4_RUN);

    let sha = |digit: &str| CommitSha(digit.repeat(40));
    let candidate = |key: TaskKey| CandidateRef {
        key,
        generation: GenerationId(0),
        commit_sha: sha("c"),
        candidate_ref: GitRef(format!("refs/upstroke/candidates/k{}", key.0)),
    };
    let pooled = |cost_usd: Option<f64>| ReviewRecord {
        cost_usd,
        outcome: ReviewPassOutcome::Passed,
        ..review_on("copilot", Some("reviewer-pool"))
    };
    let verification =
        |verdict: VerificationVerdict, reviews: Vec<ReviewRecord>| VerificationRecord {
            verdict,
            gates_passed: true,
            reviews,
            detail: "judged".to_owned(),
        };
    let verification_started = |sequence: u32, key: TaskKey| {
        topology(TopologyEventBody::MergeVerificationStarted {
            data: MergeVerificationStarted {
                sequence: SequenceId(sequence),
                candidate: candidate(key),
                basis: VerificationBasis::StaleClean {
                    prepared_ref: GitRef(format!("refs/upstroke/select/prepared/{sequence}")),
                },
                expected_head: sha("d"),
                proposed_sha: sha("e"),
            },
        })
    };
    let unavailable = |sequence: u32, reviews: Vec<ReviewRecord>| {
        topology(TopologyEventBody::MergeVerificationUnavailable {
            data: MergeVerificationUnavailable {
                sequence: SequenceId(sequence),
                cause: UnavailableCause::Infrastructure {
                    kind: InfrastructureKind::ReviewerTimeout,
                },
                outcome: UnavailableOutcome::Deferred { defers: 1 },
                reviews,
            },
        })
    };
    let prepared = topology(TopologyEventBody::MergePrepared {
        data: Box::new(MergePrepared {
            sequence: SequenceId(1),
            disposition: PreparedDisposition::StaleClean,
            expected_head: sha("d"),
            proposed_sha: sha("e"),
            key: ALPHA,
            generation: GenerationId(0),
            candidate_sha: candidate(ALPHA).commit_sha,
            candidate_ref: candidate(ALPHA).candidate_ref,
            prepared_ref: Some(GitRef("refs/upstroke/select/prepared/1".to_owned())),
            verification_source: VerificationSource::Verification {
                sequence: SequenceId(1),
            },
            verification: Some(verification(
                VerificationVerdict::Passed,
                vec![pooled(Some(2.0)), pooled(None)],
            )),
            satisfies: vec![ALPHA],
        }),
    });
    let repair_entry = {
        let mut entry = run
            .fold
            .registry()
            .and_then(|registry| registry.get(BETA))
            .expect("the run has started and registers beta")
            .clone();
        entry.key = REPAIR;
        entry
    };
    let rejected = topology(TopologyEventBody::MergeRejected {
        data: Box::new(MergeRejected {
            sequence: SequenceId(2),
            candidate: candidate(BETA),
            rejecting_head: sha("d"),
            disposition: RejectionDisposition::CodeRejected {
                verification: verification(VerificationVerdict::Rejected, vec![pooled(Some(1.0))]),
            },
            repair: FrozenSpawn {
                key: REPAIR,
                entry: repair_entry,
                admission: SpawnAdmission::Runnable,
            },
            lease_effect: RejectionLeaseEffect::CreatesLineage {
                root: BETA,
                paths: PathSet::RepoWide,
            },
        }),
    });
    let events = vec![
        started(ALPHA, Some("claude-max")),
        finished(failed(
            priced(settled(Some("claude-max"), Vec::new()), 1.0),
            FailureKind::RateLimited,
            FailureOrigin::Worker,
        )),
        prepared,
        rejected,
        verification_started(3, REPAIR),
        unavailable(3, vec![pooled(Some(0.5))]),
        verification_started(4, ALPHA),
        topology(TopologyEventBody::MergeVerificationCharged {
            data: MergeVerificationCharged {
                sequence: SequenceId(4),
                reviews: vec![pooled(Some(0.25))],
            },
        }),
        topology(TopologyEventBody::MergeVerificationInterrupted {
            data: MergeVerificationInterrupted {
                sequence: SequenceId(4),
                detail: "the coordinator that held this verification did not survive it".to_owned(),
            },
        }),
        unavailable(9, vec![pooled(Some(0.125))]),
    ];

    let observed = observe_topology(&events).self_spend;
    assert_eq!(
        observed,
        BTreeMap::from([
            (
                "claude-max".to_owned(),
                Spend {
                    usd: Some(1.0),
                    attempts: 1,
                    unpriced: 0,
                },
            ),
            (
                "reviewer-pool".to_owned(),
                Spend {
                    usd: Some(3.875),
                    attempts: 6,
                    unpriced: 1,
                },
            ),
        ]),
        "every pass of the four carriers once on the pool it drew on, and the attempt's pool \
         as its settlement alone left it"
    );

    let report = crate::engine::RunReport::from_topology(&run.fold, &events, Vec::new());
    let as_rows: Vec<crate::engine::PoolDrainRow> = observed
        .iter()
        .map(|(pool, spend)| crate::engine::PoolDrainRow {
            pool: pool.clone(),
            attempts: spend.attempts,
            cost_usd: spend.usd,
            unpriced: spend.unpriced,
        })
        .collect();
    assert_eq!(
        as_rows, report.pool_drain,
        "the capacity fold and the run report's pool rows read the same log alike"
    );
}

#[test]
fn the_gatherer_folds_a_legacy_log_as_observe_over_read_all_does() {
    let tree = crate::workspace_manager::fixture::scratch("capacity-legacy-latest");
    let repo = tree.path();
    let limited = Event::now(EventBody::AttemptFinished {
        task: "t1".to_owned(),
        attempt: 1,
        rung: 0,
        profile: "p".to_owned(),
        parking: None,
        transition: None,
        prepared_commit: None,
        data: Box::new(failed(
            priced(settled(Some("claude-max"), Vec::new()), 0.5),
            FailureKind::RateLimited,
            FailureOrigin::Worker,
        )),
    });
    let signal = Event::now(EventBody::PoolExhausted {
        task: "t1".to_owned(),
        data: PoolExhausted {
            pool: "claude-max".to_owned(),
            agent: crate::agent::claude::ADAPTER_ID.to_owned(),
            reset_at: Some(FIVE_THIRTY.to_owned()),
            detail: FIVE_HOUR_LIMIT.to_owned(),
        },
    });
    let path = crate::rundir::public_dir(repo, LEGACY_RUN).join(crate::rundir::EVENT_LOG);
    let bytes: Vec<u8> = [legacy_run_started(LEGACY_RUN), limited, signal]
        .iter()
        .flat_map(legacy_line)
        .collect();
    crate::workspace_manager::fixture::write_file(&path, &bytes);

    let as_before =
        observe(&crate::events::read_all(&path, &mut Vec::new()).expect("the legacy log reads"));
    assert_eq!(
        as_before,
        Observations {
            exhausted: exhausted(&[("claude-max", Some(FIVE_THIRTY))]),
            self_spend: BTreeMap::from([(
                "claude-max".to_owned(),
                Spend {
                    usd: Some(0.5),
                    attempts: 1,
                    unpriced: 0,
                },
            )]),
        },
        "the premise: the legacy fold has something to report"
    );

    let (gathered, warnings) = folded(repo);

    assert_eq!(warnings, Vec::<String>::new());
    assert_eq!(gathered.observations, as_before);
    assert_eq!(
        (gathered.runs, gathered.repositories, gathered.unread),
        (1, 1, 0)
    );
}

#[test]
fn a_run_neither_reader_accepts_is_reported_unread_and_shows_nothing_of_it() {
    let unread = |repo: &std::path::Path, run_id: &str| {
        let (gathered, warnings) = folded(repo);
        assert_eq!(
            gathered.observations,
            Observations::default(),
            "{warnings:?}"
        );
        assert_eq!(
            (gathered.runs, gathered.repositories, gathered.unread),
            (0, 0, 1),
            "{warnings:?}"
        );
        let [warning] = warnings.as_slice() else {
            panic!("one warning names the run and the error: {warnings:?}");
        };
        assert!(
            warning.contains(&format!("run {run_id}"))
                && warning.contains("could not be read")
                && warning.contains("nothing from it is shown"),
            "{warning}"
        );
        assert!(!warning.contains("signals only"), "{warning}");

        let rendered = capacity_report(repo).render();
        assert!(
            rendered.contains(
                "scope: machine — the 1 run found on this machine could not be read, so no \
                 rate-limit signal and no self-metered draw is shown; a warning names it"
            ),
            "{rendered}"
        );
        assert!(
            !rendered.contains("no run on this machine yet"),
            "{rendered}"
        );
        assert!(
            rendered.contains(&format!("warning: {warning}")),
            "{rendered}"
        );
        assert!(
            rendered.contains("claude-max: unknown [unknown]"),
            "{rendered}"
        );
        warning.clone()
    };

    let tree = crate::workspace_manager::fixture::scratch("capacity-unread-legacy");
    legacy_run_with_a_line_that_is_not_json(tree.path(), LEGACY_RUN);
    let warning = unread(tree.path(), LEGACY_RUN);
    assert!(warning.contains("line 2 is not a valid event"), "{warning}");

    let tree = crate::workspace_manager::fixture::scratch("capacity-unread-schema4");
    schema_4_run_signalling(tree.path(), SCHEMA_4_RUN, "claude-max", FIVE_THIRTY)
        .rewritten_with(NOT_AN_EVENT);
    let warning = unread(tree.path(), SCHEMA_4_RUN);
    assert!(warning.contains("line 6"), "{warning}");
}

#[test]
fn a_repository_with_no_run_reports_no_run_and_warns_of_nothing() {
    let tree = crate::workspace_manager::fixture::scratch("capacity-no-run");
    let repo = tree.path();

    let (gathered, warnings) = folded(repo);
    assert_eq!(
        gathered,
        Gathered {
            basis: Basis::Repository,
            ..Gathered::default()
        }
    );
    assert_eq!(warnings, Vec::<String>::new());
    assert!(
        gathered
            .describe()
            .starts_with("no run in this repository yet"),
        "{}",
        gathered.describe()
    );

    let rendered = capacity_report(repo).render();
    assert!(
        rendered.contains("scope: machine — no run on this machine yet"),
        "{rendered}"
    );
    assert!(!rendered.contains("could not be read"), "{rendered}");
}

#[test]
fn one_runs_fold_is_the_same_through_the_evidence_as_it_was_before_it() {
    use crate::events::{Event, EventBody};

    let finished = |record: AttemptRecord| {
        Event::now(EventBody::AttemptFinished {
            task: "t1".to_owned(),
            attempt: record.attempt,
            rung: 0,
            profile: "p".to_owned(),
            parking: None,
            transition: None,
            prepared_commit: None,
            data: Box::new(record),
        })
    };
    let interrupted = |record: AttemptRecord| {
        Event::now(EventBody::AttemptInterrupted {
            task: "t1".to_owned(),
            attempt: record.attempt,
            rung: 0,
            profile: "p".to_owned(),
            data: Box::new(record),
        })
    };
    let mut priced = settled(
        Some("claude-max"),
        vec![review_on("codex", Some("codex-pro"))],
    );
    priced.cost_usd = Some(1.5);
    priced.reviews[0].cost_usd = Some(0.25);
    let cut_short = failed(
        settled(Some("claude-max"), Vec::new()),
        FailureKind::Interrupted,
        FailureOrigin::Worker,
    );
    let events = [finished(priced.clone()), interrupted(cut_short.clone())];

    let obs = observe(&events);
    assert_eq!(
        obs.self_spend,
        drain_of([&priced, &cut_short]),
        "the estimator's self-metered source and the ledger's per-pool column are one \
         number, whichever of the two folds produced it"
    );
    assert_eq!(
        obs.self_spend.get("claude-max"),
        Some(&Spend {
            usd: Some(1.5),
            attempts: 2,
            unpriced: 1,
        })
    );
    assert_eq!(
        obs.self_spend.get("codex-pro"),
        Some(&Spend {
            usd: Some(0.25),
            attempts: 1,
            unpriced: 0,
        })
    );
}
