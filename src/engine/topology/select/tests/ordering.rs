use super::*;

#[test]
fn selection_and_admissibility_reach_the_last_registered_task() {
    let unstarted = TopologyFold::new(inputs());
    assert_eq!(first_ready(&unstarted), None);
    assert_eq!(first_ready_retry(&unstarted), None);
    assert!(!unstarted.structurally_admissible());
    assert_eq!(
        select(&unstarted, &Ceiling::unlimited(), &no_spend()),
        Step::NotStarted
    );

    let mut fold = started();
    for key in [ALEPH, BET] {
        in_flight(&mut fold, key, 0);
        settle_into(&mut fold, &finished(key, 0, 1, Next::Fail));
    }
    assert!(fold.structurally_admissible());
    assert_eq!(
        select(&fold, &Ceiling::unlimited(), &no_spend()),
        Step::Dispatch {
            key: GIMEL,
            generation: GenerationId(0),
            continuing: false,
        }
    );
    retained_generation(&mut fold, GIMEL, 0);
    assert!(fold.structurally_admissible());
    assert_eq!(
        select(&fold, &Ceiling::unlimited(), &no_spend()),
        Step::Retry {
            key: GIMEL,
            generation: GenerationId(0),
            attempt: AttemptNumber(2),
        }
    );
}

#[test]
fn an_eligible_integration_precedes_a_retry_precedes_a_dispatch() {
    let mut fold = started();
    let candidate = queue_candidate(&mut fold, GIMEL, 0);
    retained_generation(&mut fold, BET, 0);

    assert!(fold.ready_retry(BET), "the retry alternative is not live");
    assert!(fold.ready(ALEPH), "the dispatch alternative is not live");
    assert!(fold.integration_admissible());
    assert_eq!(
        select(&fold, &Ceiling::unlimited(), &no_spend()),
        Step::Integrate {
            candidate: Box::new(candidate)
        }
    );

    let mut fold = started();
    retained_generation(&mut fold, BET, 0);
    assert!(fold.ready(ALEPH), "the dispatch alternative is not live");
    assert_eq!(
        select(&fold, &Ceiling::unlimited(), &no_spend()),
        Step::Retry {
            key: BET,
            generation: GenerationId(0),
            attempt: AttemptNumber(2),
        }
    );

    let fold = started();
    assert_eq!(
        select(&fold, &Ceiling::unlimited(), &no_spend()),
        Step::Dispatch {
            key: ALEPH,
            generation: GenerationId(0),
            continuing: false,
        }
    );
}

#[test]
fn nothing_is_selected_at_width_one_while_the_single_entitlement_is_held() {
    let mut narrow = started_at_width(1);
    let candidate = queue_candidate(&mut narrow, GIMEL, 0);
    assert_eq!(
        select(&narrow, &Ceiling::unlimited(), &no_spend()),
        Step::Integrate {
            candidate: Box::new(candidate.clone())
        },
        "an eligible candidate with the slot free is selected"
    );

    apply(&mut narrow, &dispatch(ALEPH, 0));
    assert_eq!(narrow.pipeline_held(), 1);
    assert!(!narrow.pipeline_reservable(), "one of one");

    assert_eq!(
        select(&narrow, &Ceiling::unlimited(), &no_spend()),
        Step::Dispatch {
            key: ALEPH,
            generation: GenerationId(0),
            continuing: true,
        },
        "selection spent the entitlement a second time, or lost the \
         generation it already opened"
    );

    let mut wider = started_at_width(2);
    let candidate = queue_candidate(&mut wider, GIMEL, 0);
    apply(&mut wider, &dispatch(ALEPH, 0));
    assert_eq!(wider.pipeline_held(), 1);
    assert_eq!(
        select(&wider, &Ceiling::unlimited(), &no_spend()),
        Step::Integrate {
            candidate: Box::new(candidate)
        }
    );
}

#[test]
fn a_dispatch_opens_the_next_dense_generation() {
    let mut fold = started();
    in_flight(&mut fold, ALEPH, 0);
    settle_into(
        &mut fold,
        &finished(ALEPH, 0, 1, Next::RetrySameRung { resume: false }),
    );
    assert_eq!(
        select(&fold, &Ceiling::unlimited(), &no_spend()),
        Step::Dispatch {
            key: ALEPH,
            generation: GenerationId(1),
            continuing: false,
        }
    );
}

#[test]
fn selection_takes_the_first_eligible_candidate_and_not_the_head() {
    let mut fold = started();
    let blocked = queue_candidate(&mut fold, ALEPH, 0);
    let free = queue_candidate(&mut fold, BET, 0);
    assert_eq!(
        select(&fold, &Ceiling::unlimited(), &no_spend()),
        Step::Integrate {
            candidate: Box::new(blocked)
        },
        "the queue is FIFO while every entry is eligible"
    );

    apply(
        &mut fold,
        &ev(TopologyEventBody::QuestionRaised {
            data: crate::topology::events::QuestionRaised4 {
                question: question_for(ALEPH),
            },
        }),
    );
    assert_eq!(
        select(&fold, &Ceiling::unlimited(), &no_spend()),
        Step::Integrate {
            candidate: Box::new(free)
        }
    );
}

#[test]
fn reported_spend_replays_integration_verification_records() {
    let verification = |cost: f64| crate::topology::events::VerificationRecord {
        verdict: crate::topology::events::VerificationVerdict::Passed,
        gates_passed: true,
        reviews: vec![review_costing(Some(cost)), review_costing(None)],
        detail: "judged".to_owned(),
    };
    let prepared = ev(TopologyEventBody::MergePrepared {
        data: Box::new(crate::topology::events::MergePrepared {
            sequence: crate::topology::events::SequenceId(1),
            disposition: crate::topology::events::PreparedDisposition::StaleClean,
            expected_head: sha("head"),
            proposed_sha: sha("proposal"),
            key: ALEPH,
            generation: GenerationId(0),
            candidate_sha: candidate_of(ALEPH, 0).commit_sha,
            candidate_ref: candidate_of(ALEPH, 0).candidate_ref,
            prepared_ref: Some(GitRef("refs/upstroke/select/prepared/1".to_owned())),
            verification_source: crate::topology::events::VerificationSource::Verification {
                sequence: crate::topology::events::SequenceId(1),
            },
            verification: Some(verification(2.5)),
            satisfies: vec![ALEPH],
        }),
    });
    let mut rejected = verification(1.0);
    rejected.verdict = crate::topology::events::VerificationVerdict::Rejected;
    let repair_entry = {
        let fold = started();
        let mut entry = fold
            .registry()
            .expect("started")
            .get(ALEPH)
            .expect("aleph is registered")
            .clone();
        entry.key = GIMEL;
        entry
    };
    let rejection = ev(TopologyEventBody::MergeRejected {
        data: Box::new(crate::topology::events::MergeRejected {
            sequence: crate::topology::events::SequenceId(2),
            candidate: candidate_of(BET, 0),
            rejecting_head: sha("head"),
            disposition: crate::topology::events::RejectionDisposition::CodeRejected {
                verification: rejected,
            },
            repair: crate::topology::events::FrozenSpawn {
                key: GIMEL,
                entry: repair_entry,
                admission: crate::topology::events::SpawnAdmission::Runnable,
            },
            lease_effect: crate::topology::events::RejectionLeaseEffect::CreatesLineage {
                root: BET,
                paths: region(BET),
            },
        }),
    });
    let spend = Spend::replay(&[prepared, rejection]);
    assert!(
        (spend.run_usd() - 3.5).abs() < f64::EPSILON,
        "the prepared and the rejected verification's reviews: {}",
        spend.run_usd()
    );
    assert!((spend.task_usd(ALEPH) - 2.5).abs() < f64::EPSILON);
    assert!((spend.task_usd(BET) - 1.0).abs() < f64::EPSILON);
    assert!(spend.task_usd(GIMEL).abs() < f64::EPSILON);

    let mut live = Spend::new();
    live.record_reviews(ALEPH, &[review_costing(Some(2.5)), review_costing(None)]);
    assert!(
        (live.run_usd() - 2.5).abs() < f64::EPSILON,
        "the live charge is the same sum"
    );
}

#[test]
fn reported_spend_replays_an_unavailable_terminals_reviews_against_the_candidate_it_verified() {
    let unavailable = |sequence: u32, reviews: Vec<crate::events::ReviewRecord>| {
        ev(TopologyEventBody::MergeVerificationUnavailable {
            data: crate::topology::events::MergeVerificationUnavailable {
                sequence: crate::topology::events::SequenceId(sequence),
                cause: crate::topology::events::UnavailableCause::Infrastructure {
                    kind: crate::topology::events::InfrastructureKind::ReviewerTimeout,
                },
                outcome: crate::topology::events::UnavailableOutcome::Deferred { defers: 1 },
                reviews,
            },
        })
    };
    let started_at = |sequence: u32, key: TaskKey| {
        ev(TopologyEventBody::MergeVerificationStarted {
            data: crate::topology::events::MergeVerificationStarted {
                sequence: crate::topology::events::SequenceId(sequence),
                candidate: candidate_of(key, 0),
                basis: crate::topology::events::VerificationBasis::StaleClean {
                    prepared_ref: GitRef(format!("refs/upstroke/select/prepared/{sequence}")),
                },
                expected_head: sha("head"),
                proposed_sha: sha("proposal"),
            },
        })
    };

    let paired = Spend::replay(&[
        started_at(1, ALEPH),
        unavailable(1, vec![review_costing(Some(2.5)), review_costing(None)]),
    ]);
    assert!(
        (paired.run_usd() - 2.5).abs() < f64::EPSILON,
        "the terminal's reviews reach the run total: {}",
        paired.run_usd()
    );
    assert!(
        (paired.task_usd(ALEPH) - 2.5).abs() < f64::EPSILON,
        "and the task the started event named: {}",
        paired.task_usd(ALEPH)
    );
    assert!(paired.task_usd(BET).abs() < f64::EPSILON);

    let unpaired = Spend::replay(&[unavailable(1, vec![review_costing(Some(2.5))])]);
    assert!(
        (unpaired.run_usd() - 2.5).abs() < f64::EPSILON,
        "a terminal the slice gives no start for still charges the run, because losing the cost \
         is the overspend this replay exists to prevent: {}",
        unpaired.run_usd()
    );
    for key in [ALEPH, BET, GIMEL] {
        assert!(
            unpaired.task_usd(key).abs() < f64::EPSILON,
            "and it is attributed to no task, because nothing in the slice names one"
        );
    }

    let crossed = Spend::replay(&[
        started_at(1, ALEPH),
        unavailable(2, vec![review_costing(Some(2.5))]),
    ]);
    assert!(
        (crossed.run_usd() - 2.5).abs() < f64::EPSILON,
        "a terminal whose sequence is not the open one is not attributed to that candidate: {}",
        crossed.run_usd()
    );
    assert!(crossed.task_usd(ALEPH).abs() < f64::EPSILON);
}

#[test]
fn reported_spend_replays_both_record_carrying_events() {
    let mut fold = started();
    let mut log = Vec::new();
    let started_event = ev(TopologyEventBody::RunStarted {
        data: Box::new(super::super::super::settle::tests::run_started()),
    });
    log.push(started_event);

    in_flight(&mut fold, ALEPH, 0);
    let mut failing = finished(ALEPH, 0, 1, Next::Fail);
    failing.record = record_failing(
        1,
        Some(0.75),
        Some((
            crate::ladder::FailureKind::GateFailed,
            crate::ladder::FailureOrigin::Worker,
        )),
    );
    let event = settle_into(&mut fold, &failing);
    log.push(ev(TopologyEventBody::AttemptFinished {
        data: Box::new(event),
    }));

    let spend = Spend::replay(&log);
    assert!((spend.run_usd() - 0.75).abs() < f64::EPSILON);
    assert!((spend.task_usd(ALEPH) - 0.75).abs() < f64::EPSILON);
    assert!(
        (spend.task_usd(BET)).abs() < f64::EPSILON,
        "spend leaked onto a task that never ran"
    );

    let mut fold = started();
    queue_candidate(&mut fold, BET, 0);
    let queued: Vec<TopologyEvent> = vec![ev(TopologyEventBody::CandidatePrepared {
        data: Box::new(CandidatePrepared {
            key: BET,
            generation: GenerationId(0),
            attempt: Box::new(record(1, Some(0.25))),
            base_sha: sha("base"),
            parent_sha: sha("base"),
            tree_sha: sha("tree-bet"),
            commit_sha: candidate_of(BET, 0).commit_sha,
            message: "bet".to_owned(),
            prepared_ref: GitRef("refs/upstroke/select/prepared/bet".to_owned()),
            candidate_ref: candidate_of(BET, 0).candidate_ref,
            actual_paths: region(BET),
            lease_effect: CandidateLeaseEffect::ReplacesPredicted { paths: region(BET) },
        }),
    })];
    let spend = Spend::replay(&queued);
    assert!((spend.run_usd() - 0.25).abs() < f64::EPSILON);

    let mut floored = Spend::new();
    floored.record(GIMEL, &record(1, None));
    assert!(floored.run_usd().abs() < f64::EPSILON);

    let mut reviewed = record(1, Some(0.125));
    reviewed.reviews = vec![
        review_costing(Some(0.25)),
        review_costing(Some(0.5)),
        review_costing(None),
    ];
    let mut with_reviews = Spend::new();
    with_reviews.record(ALEPH, &reviewed);
    assert!(
        (with_reviews.run_usd() - 0.875).abs() < f64::EPSILON,
        "review spend was dropped or double counted: {}",
        with_reviews.run_usd()
    );
    assert!((with_reviews.task_usd(ALEPH) - 0.875).abs() < f64::EPSILON);
}
