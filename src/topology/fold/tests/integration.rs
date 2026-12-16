use super::*;

#[test]
fn an_integration_starts_only_for_the_first_eligible_candidate() {
    let head = sha("head");
    let proposal = sha("proposal");
    let fold = two_queued();
    let queued: Vec<u32> = fold
        .queue()
        .expect("started")
        .entries()
        .iter()
        .map(|entry| entry.key().0)
        .collect();
    assert_eq!(queued, vec![MID.0, ZETA.0], "the queue is promotion order");

    accepts(&fold, &verification_started(MID, 0, 0, &head, &proposal));
    assert!(matches!(
        refuse(&fold, &verification_started(ZETA, 0, 0, &head, &proposal)),
        FoldError::NotFirstEligible { key: 0, .. }
    ));

    assert!(matches!(
        refuse(&fold, &verification_started(ALPHA, 0, 0, &head, &proposal)),
        FoldError::NotFirstEligible { key: 1, .. }
    ));

    let mut parked = fold.clone();
    apply(
        &mut parked,
        &ev(TopologyEventBody::QuestionRaised {
            data: QuestionRaised4 {
                question: question("q-park-Ünicode", MID),
            },
        }),
    );
    assert!(matches!(
        refuse(&parked, &verification_started(MID, 0, 0, &head, &proposal)),
        FoldError::NotFirstEligible { key: 2, .. }
    ));
    accepts(&parked, &verification_started(ZETA, 0, 0, &head, &proposal));
}

#[test]
fn sequences_are_dense_and_one_transaction_runs_at_a_time() {
    let head = sha("head");
    let proposal = sha("proposal");
    let mut fold = two_queued();

    for sequence in [1, 2, 9] {
        assert_eq!(
            refuse(
                &fold,
                &verification_started(MID, 0, sequence, &head, &proposal)
            ),
            FoldError::NonDenseSequence {
                kind: "merge_verification_started",
                sequence,
                next: 0,
            }
        );
    }
    apply(
        &mut fold,
        &verification_started(MID, 0, 0, &head, &proposal),
    );

    assert_eq!(
        refuse(&fold, &verification_started(ZETA, 0, 1, &head, &proposal)),
        FoldError::TransactionAlreadyOpen {
            kind: "merge_verification_started",
            sequence: 1,
            open: 0,
        }
    );

    let unavailable = |sequence: u32| {
        ev(TopologyEventBody::MergeVerificationUnavailable {
            data: MergeVerificationUnavailable {
                sequence: SequenceId(sequence),
                cause: UnavailableCause::Infrastructure {
                    kind: InfrastructureKind::RateLimited,
                },
                outcome: UnavailableOutcome::Deferred { defers: 1 },
                reviews: Vec::new(),
            },
        })
    };
    assert_eq!(
        refuse(&fold, &unavailable(1)),
        FoldError::WrongSequence {
            kind: "merge_verification_unavailable",
            sequence: 1,
            open: "0".to_owned(),
        }
    );
    accepts(&fold, &unavailable(0));

    apply(&mut fold, &unavailable(0));
    assert!(matches!(
        refuse(&fold, &verification_started(ZETA, 0, 0, &head, &proposal)),
        FoldError::NonDenseSequence { next: 1, .. }
    ));
    accepts(&fold, &verification_started(ZETA, 0, 1, &head, &proposal));

    assert_eq!(
        refuse(&two_queued(), &unavailable(0)),
        FoldError::WrongSequence {
            kind: "merge_verification_unavailable",
            sequence: 0,
            open: "none".to_owned(),
        }
    );
}

#[test]
fn a_stale_verification_runs_only_on_a_candidate_that_is_actually_stale() {
    let base = sha("base");
    let head = sha("head");
    let proposal = sha("proposal");
    let fold = two_queued();
    assert!(matches!(
        refuse(&fold, &verification_started(MID, 0, 0, &base, &proposal)),
        FoldError::InconsistentRecord { .. }
    ));
    accepts(&fold, &verification_started(MID, 0, 0, &head, &proposal));

    let mut stale_at_head = verification_started(MID, 0, 0, &head, &head);
    assert!(matches!(
        refuse(&fold, &stale_at_head),
        FoldError::InconsistentRecord { .. }
    ));
    if let TopologyEventBody::MergeVerificationStarted { data } = &mut stale_at_head.body {
        data.basis = VerificationBasis::AlreadyPresent;
    }
    accepts(&fold, &stale_at_head);

    let mut already_present_elsewhere = stale_at_head;
    if let TopologyEventBody::MergeVerificationStarted { data } =
        &mut already_present_elsewhere.body
    {
        data.proposed_sha = proposal;
    }
    assert!(matches!(
        refuse(&fold, &already_present_elsewhere),
        FoldError::InconsistentRecord { .. }
    ));
}

#[test]
fn the_publication_relations_hold_over_the_crossed_disposition_grid() {
    let base = sha("base");
    let head = sha("head");
    let proposal = sha("proposal");

    let fold = two_queued();
    let fast = fast_publication(MID, 0, 0, &base, vec![MID]);
    accepts(&fold, &fast);

    let fast_cases: [(&str, BreakPublication); 5] = [
        ("a head that is not the candidate's base", |prepared| {
            prepared.expected_head = sha("moved-head");
        }),
        (
            "a proposal that is not the candidate's commit",
            |prepared| {
                prepared.proposed_sha = sha("smuggled");
                prepared.candidate_sha = sha("smuggled");
            },
        ),
        ("a proposal pin", |prepared| {
            prepared.prepared_ref = Some(git_ref("prepared/0"));
        }),
        ("a verification as its source", |prepared| {
            prepared.verification_source = VerificationSource::Verification {
                sequence: SequenceId(0),
            };
        }),
        ("another candidate's record as its source", |prepared| {
            prepared.verification_source = VerificationSource::CandidatePrepared {
                key: ZETA,
                generation: GenerationId(0),
            };
        }),
    ];
    for (label, break_it) in fast_cases {
        let mut event = fast.clone();
        if let TopologyEventBody::MergePrepared { data } = &mut event.body {
            break_it(data);
        }
        assert!(
            fold.plan_transition(&event).is_err(),
            "a fast publication with {label} was authorized"
        );
    }

    let mut stale = two_queued();
    apply(
        &mut stale,
        &verification_started(MID, 0, 0, &head, &proposal),
    );
    let stale_publication = |mutate: Option<BreakPublication>| {
        let mut prepared = MergePrepared {
            sequence: SequenceId(0),
            disposition: PreparedDisposition::StaleClean,
            expected_head: head.clone(),
            proposed_sha: proposal.clone(),
            key: MID,
            generation: GenerationId(0),
            candidate_sha: candidate_of(MID, 0).commit_sha,
            candidate_ref: candidate_of(MID, 0).candidate_ref,
            prepared_ref: Some(git_ref("prepared/0")),
            verification_source: VerificationSource::Verification {
                sequence: SequenceId(0),
            },
            verification: Some(verification_record(Verdict::Passed)),
            satisfies: vec![MID],
        };
        if let Some(mutate) = mutate {
            mutate(&mut prepared);
        }
        ev(TopologyEventBody::MergePrepared {
            data: Box::new(prepared),
        })
    };
    accepts(&stale, &stale_publication(None));

    let stale_cases: [(&str, BreakPublication); 7] = [
        ("a head the verification did not read", |prepared| {
            prepared.expected_head = sha("moved-head");
        }),
        ("a proposal the verification did not judge", |prepared| {
            prepared.proposed_sha = sha("another-proposal");
        }),
        ("no proposal pin", |prepared| prepared.prepared_ref = None),
        ("another pin than the one it verified", |prepared| {
            prepared.prepared_ref = Some(git_ref("prepared/9"));
        }),
        ("no verification record", |prepared| {
            prepared.verification = None;
        }),
        ("a verification that did not pass", |prepared| {
            prepared.verification = Some(VerificationRecord {
                verdict: Verdict::Rejected,
                gates_passed: true,
                reviews: Vec::new(),
                detail: "  rejected  ".to_owned(),
            });
        }),
        ("the candidate's own record as its source", |prepared| {
            prepared.verification_source = VerificationSource::CandidatePrepared {
                key: MID,
                generation: GenerationId(0),
            };
        }),
    ];
    for (label, break_it) in stale_cases {
        assert!(
            stale
                .plan_transition(&stale_publication(Some(break_it)))
                .is_err(),
            "a stale-clean publication with {label} was authorized"
        );
    }

    let mut present = two_queued();
    let mut basis = verification_started(MID, 0, 0, &head, &head);
    if let TopologyEventBody::MergeVerificationStarted { data } = &mut basis.body {
        data.basis = VerificationBasis::AlreadyPresent;
    }
    apply(&mut present, &basis);
    let present_publication = |mutate: Option<BreakPublication>| {
        let mut prepared = MergePrepared {
            sequence: SequenceId(0),
            disposition: PreparedDisposition::AlreadyPresent,
            expected_head: head.clone(),
            proposed_sha: head.clone(),
            key: MID,
            generation: GenerationId(0),
            candidate_sha: candidate_of(MID, 0).commit_sha,
            candidate_ref: candidate_of(MID, 0).candidate_ref,
            prepared_ref: None,
            verification_source: VerificationSource::Verification {
                sequence: SequenceId(0),
            },
            verification: Some(verification_record(Verdict::Passed)),
            satisfies: vec![MID],
        };
        if let Some(mutate) = mutate {
            mutate(&mut prepared);
        }
        ev(TopologyEventBody::MergePrepared {
            data: Box::new(prepared),
        })
    };
    accepts(&present, &present_publication(None));
    let present_cases: [(&str, BreakPublication); 3] = [
        ("a proposal that is not the head", |prepared| {
            prepared.proposed_sha = sha("another-proposal");
        }),
        ("a head the verification did not read", |prepared| {
            prepared.expected_head = sha("moved-head");
            prepared.proposed_sha = sha("moved-head");
        }),
        ("a verification that did not pass", |prepared| {
            prepared.verification = Some(verification_record(Verdict::GatesFailed));
        }),
    ];
    for (label, break_it) in present_cases {
        assert!(
            present
                .plan_transition(&present_publication(Some(break_it)))
                .is_err(),
            "an already-present publication with {label} was authorized"
        );
    }

    assert!(
        stale
            .plan_transition(&stale_publication(Some(|prepared| {
                prepared.disposition = PreparedDisposition::AlreadyPresent;
            })))
            .is_err(),
        "a stale-clean verification published as already-present"
    );
    assert!(
        present
            .plan_transition(&present_publication(Some(|prepared| {
                prepared.disposition = PreparedDisposition::StaleClean;
                prepared.prepared_ref = Some(git_ref("prepared/0"));
            })))
            .is_err(),
        "an already-present verification published as stale-clean"
    );
    assert!(
        two_queued()
            .plan_transition(&stale_publication(None))
            .is_err()
    );
    assert!(
        stale
            .plan_transition(&fast_publication(MID, 0, 0, &base, vec![MID]))
            .is_err()
    );
}

#[test]
fn a_publication_names_the_candidate_durable_history_recorded_and_no_decoy() {
    let base = sha("base");
    let head = sha("head");
    let proposal = sha("proposal");
    let recorded = candidate_of(MID, 0);

    let fold = two_queued();
    let mut decoy_ref = fast_publication(MID, 0, 0, &base, vec![MID]);
    if let TopologyEventBody::MergePrepared { data } = &mut decoy_ref.body {
        data.candidate_ref = git_ref("candidates/2/0-decoy");
        assert_ne!(data.candidate_ref, recorded.candidate_ref);
        assert_eq!(
            data.candidate_sha, recorded.commit_sha,
            "only the ref moved"
        );
        assert_eq!(data.proposed_sha, recorded.commit_sha, "only the ref moved");
    }
    assert!(
        matches!(
            refuse(&fold, &decoy_ref),
            FoldError::InconsistentRecord {
                kind: "merge_prepared",
                ..
            }
        ),
        "a fast publication naming a candidate ref no `candidate_prepared` recorded was \
             authorized"
    );

    let verified = |basis_stale: bool| {
        let mut fold = two_queued();
        let event = if basis_stale {
            verification_started(MID, 0, 0, &head, &proposal)
        } else {
            ev(TopologyEventBody::MergeVerificationStarted {
                data: MergeVerificationStarted {
                    sequence: SequenceId(0),
                    candidate: candidate_of(MID, 0),
                    basis: VerificationBasis::AlreadyPresent,
                    expected_head: head.clone(),
                    proposed_sha: head.clone(),
                },
            })
        };
        apply(&mut fold, &event);
        fold
    };
    let publication = |basis_stale: bool| MergePrepared {
        sequence: SequenceId(0),
        disposition: if basis_stale {
            PreparedDisposition::StaleClean
        } else {
            PreparedDisposition::AlreadyPresent
        },
        expected_head: head.clone(),
        proposed_sha: if basis_stale {
            proposal.clone()
        } else {
            head.clone()
        },
        key: MID,
        generation: GenerationId(0),
        candidate_sha: recorded.commit_sha.clone(),
        candidate_ref: recorded.candidate_ref.clone(),
        prepared_ref: basis_stale.then(|| git_ref("prepared/0")),
        verification_source: VerificationSource::Verification {
            sequence: SequenceId(0),
        },
        verification: Some(verification_record(Verdict::Passed)),
        satisfies: vec![MID],
    };

    let forgeries: [(&str, ForgeCandidate); 2] = [
        ("commit_sha", |prepared| {
            prepared.candidate_sha = sha("a-commit-nobody-prepared");
        }),
        ("candidate_ref", |prepared| {
            prepared.candidate_ref = git_ref("candidates/2/0-decoy");
        }),
    ];
    for basis_stale in [true, false] {
        let fold = verified(basis_stale);
        let disposition = if basis_stale {
            "stale_clean"
        } else {
            "already_present"
        };
        accepts(
            &fold,
            &ev(TopologyEventBody::MergePrepared {
                data: Box::new(publication(basis_stale)),
            }),
        );
        for (label, forge) in forgeries {
            let mut prepared = publication(basis_stale);
            forge(&mut prepared);
            let event = ev(TopologyEventBody::MergePrepared {
                data: Box::new(prepared),
            });
            if let TopologyEventBody::MergePrepared { data } = &event.body {
                data.self_consistency()
                    .expect("the forgery agrees with itself, which is what makes it one");
            }
            assert!(
                matches!(
                    refuse(&fold, &event),
                    FoldError::InconsistentRecord {
                        kind: "merge_prepared",
                        ..
                    }
                ),
                "a {disposition} publication whose {label} names nothing in durable history \
                     was authorized"
            );
        }
    }

    let mut trace = vec![run_started_event()];
    let mut live = started();
    for (key, generation) in [(MID, 0), (ZETA, 0)] {
        push(&mut live, &mut trace, dispatch(key, generation, &base));
        let start = attempt_started(&live, key, generation, 1, 0);
        push(&mut live, &mut trace, start);
        push(
            &mut live,
            &mut trace,
            candidate_prepared(key, generation, &base),
        );
        push(&mut live, &mut trace, candidate_created(key, generation));
    }
    let mut forged = trace.clone();
    forged.push(decoy_ref);
    forged.push(merged(MID, 0, 0, vec![MID]));
    let parsed = TopologyFold::parse_log(&wire(&forged)).expect("the log parses");
    assert!(
        matches!(
            TopologyFold::replay(inputs(), &parsed)
                .expect_err("a forged publication is refused on replay"),
            FoldError::InconsistentRecord {
                kind: "merge_prepared",
                ..
            }
        ),
        "a forged publication was applied on replay and its `task_merged` followed it"
    );
}

fn nudge_last(value: &CommitSha) -> CommitSha {
    let mut moved = value.0.clone();
    let last = moved.pop().expect("a SHA has characters");
    moved.push(if last == 'f' { 'e' } else { 'f' });
    assert_eq!(moved.len(), value.0.len());
    assert_ne!(moved, value.0);
    CommitSha(moved)
}

#[test]
fn a_publication_compares_whole_shas_and_not_prefixes() {
    let base = sha("base");
    let head = sha("head");
    let proposal = sha("proposal");
    let recorded = candidate_of(MID, 0);

    let fold = two_queued();
    let mut moved_head = fast_publication(MID, 0, 0, &base, vec![MID]);
    if let TopologyEventBody::MergePrepared { data } = &mut moved_head.body {
        data.expected_head = nudge_last(&base);
    }
    assert!(
        fold.plan_transition(&moved_head).is_err(),
        "a fast publication expecting a head one character from the candidate's base was \
             authorized"
    );
    let mut moved_commit = fast_publication(MID, 0, 0, &base, vec![MID]);
    if let TopologyEventBody::MergePrepared { data } = &mut moved_commit.body {
        data.proposed_sha = nudge_last(&recorded.commit_sha);
        data.candidate_sha = nudge_last(&recorded.commit_sha);
    }
    assert!(
        fold.plan_transition(&moved_commit).is_err(),
        "a fast publication proposing a commit one character from the candidate's was \
             authorized"
    );

    let mut stale = two_queued();
    apply(
        &mut stale,
        &verification_started(MID, 0, 0, &head, &proposal),
    );
    let publication = |expected_head: CommitSha, proposed_sha: CommitSha| {
        ev(TopologyEventBody::MergePrepared {
            data: Box::new(MergePrepared {
                sequence: SequenceId(0),
                disposition: PreparedDisposition::StaleClean,
                expected_head,
                proposed_sha,
                key: MID,
                generation: GenerationId(0),
                candidate_sha: recorded.commit_sha.clone(),
                candidate_ref: recorded.candidate_ref.clone(),
                prepared_ref: Some(git_ref("prepared/0")),
                verification_source: VerificationSource::Verification {
                    sequence: SequenceId(0),
                },
                verification: Some(verification_record(Verdict::Passed)),
                satisfies: vec![MID],
            }),
        })
    };
    accepts(&stale, &publication(head.clone(), proposal.clone()));
    assert!(
        stale
            .plan_transition(&publication(nudge_last(&head), proposal.clone()))
            .is_err(),
        "a stale publication expecting a head one character from the verification's was \
             authorized"
    );
    assert!(
        stale
            .plan_transition(&publication(head.clone(), nudge_last(&proposal)))
            .is_err(),
        "a stale publication proposing a commit one character from the judged one was \
             authorized"
    );
}

#[test]
fn a_verified_publication_belongs_to_its_own_sequence_and_its_own_candidate() {
    let head = sha("head");
    let proposal = sha("proposal");
    let recorded = candidate_of(MID, 0);
    let publication = |mutate: &dyn Fn(&mut MergePrepared)| {
        let mut prepared = MergePrepared {
            sequence: SequenceId(1),
            disposition: PreparedDisposition::StaleClean,
            expected_head: head.clone(),
            proposed_sha: proposal.clone(),
            key: MID,
            generation: GenerationId(0),
            candidate_sha: recorded.commit_sha.clone(),
            candidate_ref: recorded.candidate_ref.clone(),
            prepared_ref: Some(git_ref("prepared/1")),
            verification_source: VerificationSource::Verification {
                sequence: SequenceId(1),
            },
            verification: Some(verification_record(Verdict::Passed)),
            satisfies: vec![MID],
        };
        mutate(&mut prepared);
        ev(TopologyEventBody::MergePrepared {
            data: Box::new(prepared),
        })
    };

    let mut fold = two_queued();
    apply(
        &mut fold,
        &verification_started(MID, 0, 0, &head, &proposal),
    );
    apply(
        &mut fold,
        &ev(TopologyEventBody::MergeVerificationInterrupted {
            data: MergeVerificationInterrupted {
                sequence: SequenceId(0),
                detail: "  the coordinator died  ".to_owned(),
            },
        }),
    );
    apply(
        &mut fold,
        &verification_started(MID, 0, 1, &head, &proposal),
    );
    accepts(&fold, &publication(&|_| {}));
    assert!(
        matches!(
            refuse(
                &fold,
                &publication(&|prepared| {
                    prepared.verification_source = VerificationSource::Verification {
                        sequence: SequenceId(0),
                    };
                })
            ),
            FoldError::InconsistentRecord { .. }
        ),
        "a publication citing a verification that is not the one that authorized it was \
             accepted"
    );

    let zeta = candidate_of(ZETA, 0);
    assert!(
        matches!(
            refuse(
                &fold,
                &publication(&|prepared| {
                    prepared.key = ZETA;
                    prepared.candidate_sha = zeta.commit_sha.clone();
                    prepared.candidate_ref = zeta.candidate_ref.clone();
                    prepared.satisfies = vec![ZETA];
                })
            ),
            FoldError::InconsistentRecord { .. }
        ),
        "a publication of a candidate the open transaction never verified was authorized"
    );
}

#[test]
fn an_already_present_publication_expects_the_head_its_verification_read() {
    let head = sha("head");
    let mut fold = two_queued();
    apply(
        &mut fold,
        &ev(TopologyEventBody::MergeVerificationStarted {
            data: MergeVerificationStarted {
                sequence: SequenceId(0),
                candidate: candidate_of(MID, 0),
                basis: VerificationBasis::AlreadyPresent,
                expected_head: head.clone(),
                proposed_sha: head.clone(),
            },
        }),
    );
    let recorded = candidate_of(MID, 0);
    let publication = |value: &CommitSha| {
        ev(TopologyEventBody::MergePrepared {
            data: Box::new(MergePrepared {
                sequence: SequenceId(0),
                disposition: PreparedDisposition::AlreadyPresent,
                expected_head: value.clone(),
                proposed_sha: value.clone(),
                key: MID,
                generation: GenerationId(0),
                candidate_sha: recorded.commit_sha.clone(),
                candidate_ref: recorded.candidate_ref.clone(),
                prepared_ref: None,
                verification_source: VerificationSource::Verification {
                    sequence: SequenceId(0),
                },
                verification: Some(verification_record(Verdict::Passed)),
                satisfies: vec![MID],
            }),
        })
    };
    accepts(&fold, &publication(&head));
    let elsewhere = sha("a-head-nobody-verified");
    assert_ne!(elsewhere, head);
    let event = publication(&elsewhere);
    if let TopologyEventBody::MergePrepared { data } = &event.body {
        data.self_consistency()
            .expect("H2/H2 agrees with itself, which is what makes this the missing case");
    }
    assert!(
        matches!(refuse(&fold, &event), FoldError::InconsistentRecord { .. }),
        "an already-present publication at a head the verification never read was authorized"
    );
}

#[test]
fn one_integration_transaction_at_a_time_including_an_authorized_one() {
    let base = sha("base");
    let head = sha("head");
    let proposal = sha("proposal");
    let mut fold = two_queued();
    apply(&mut fold, &fast_publication(MID, 0, 0, &base, vec![MID]));
    assert!(fold.transaction().is_some());

    assert!(
        matches!(
            refuse(&fold, &verification_started(ZETA, 0, 1, &head, &proposal)),
            FoldError::TransactionAlreadyOpen { .. }
        ),
        "an integration started while a fast publication was still owed"
    );
    assert!(
        matches!(
            refuse(&fold, &fast_publication(ZETA, 0, 1, &base, vec![ZETA])),
            FoldError::TransactionAlreadyOpen { .. }
        ),
        "a second fast publication opened while the first was still owed"
    );

    apply(&mut fold, &merged(MID, 0, 0, vec![MID]));
    assert!(fold.transaction().is_none());
    accepts(&fold, &verification_started(ZETA, 0, 1, &head, &proposal));
}

#[test]
fn the_queue_is_ordered_by_creation_and_not_by_preparation() {
    let base = sha("base");
    let mut fold = started();
    for (key, generation) in [(MID, 0), (ZETA, 0)] {
        apply(&mut fold, &dispatch(key, generation, &base));
        let start = attempt_started(&fold, key, generation, 1, 0);
        apply(&mut fold, &start);
        apply(&mut fold, &candidate_prepared(key, generation, &base));
    }
    apply(&mut fold, &candidate_created(ZETA, 0));
    apply(&mut fold, &candidate_created(MID, 0));

    let entries = fold.queue().expect("started").entries();
    assert_eq!(
        entries
            .iter()
            .map(|entry| entry.candidate.key)
            .collect::<Vec<_>>(),
        vec![ZETA, MID],
        "the queue is in preparation order rather than creation order"
    );
    let head = sha("head");
    let proposal = sha("proposal");
    assert!(matches!(
        refuse(&fold, &verification_started(MID, 0, 0, &head, &proposal)),
        FoldError::NotFirstEligible { .. }
    ));
    accepts(&fold, &verification_started(ZETA, 0, 0, &head, &proposal));
}

#[test]
fn keys_and_generations_are_dense_in_both_directions() {
    let base = sha("base");
    let mut fold = started();
    merge_task(&mut fold, ALPHA, 0, 0);
    let registry_len = fold.registry().expect("started").len();
    assert_eq!(registry_len, 3);

    for key in [0_u32, 1, 2, 4, 9] {
        let mut spawn = repair_spawn(TaskKey(key), ALPHA, ALPHA);
        spawn.entry.key = TaskKey(key);
        assert!(
            matches!(
                refuse(&fold, &spawn_event(spawn)),
                FoldError::NonDenseKey { len: 3, .. }
            ),
            "a spawn at key {key} was registered where the registry holds 3"
        );
    }
    accepts(&fold, &spawn_event(repair_spawn(TaskKey(3), ALPHA, ALPHA)));

    let mut reopened = started();
    merge_task(&mut reopened, ALPHA, 0, 0);
    let mut run = reopened.run.take().expect("started");
    run.tasks[ALPHA.index()].state = TaskState::Pending;
    reopened.run = Some(run);
    assert_eq!(reopened.task(ALPHA).expect("alpha").generations.len(), 1);
    for generation in [0_u32, 2, 9] {
        assert!(
            matches!(
                refuse(&reopened, &dispatch(ALPHA, generation, &base)),
                FoldError::NonDenseKey { len: 1, .. }
            ),
            "generation {generation} was dispatched where the task holds 1"
        );
    }
    accepts(&reopened, &dispatch(ALPHA, 1, &base));
}

#[test]
fn a_wake_clears_every_waiter_in_one_delta() {
    let base = sha("base");
    let head = sha("head");
    let proposal = sha("proposal");
    let mut fold = started();

    for key in [ALPHA, MID] {
        apply(&mut fold, &dispatch(key, 0, &base));
        let start = attempt_started(&fold, key, 0, 1, 0);
        apply(&mut fold, &start);
        apply(
            &mut fold,
            &settle(
                key,
                0,
                1,
                AttemptSettlement::Closed {
                    transition: SettlementTransition::Deferred {
                        defers: 1,
                        reason: "  the pool is down  ".to_owned(),
                    },
                    lease: LeaseDisposition::PredictedReleased,
                },
            ),
        );
    }
    assert_eq!(fold.task_state(ALPHA), Some(TaskState::Deferred));
    assert_eq!(fold.task_state(MID), Some(TaskState::Deferred));

    apply(&mut fold, &dispatch(ZETA, 0, &base));
    let start = attempt_started(&fold, ZETA, 0, 1, 0);
    apply(&mut fold, &start);
    apply(&mut fold, &candidate_prepared(ZETA, 0, &base));
    apply(&mut fold, &candidate_created(ZETA, 0));
    apply(
        &mut fold,
        &verification_started(ZETA, 0, 0, &head, &proposal),
    );
    apply(
        &mut fold,
        &unavailable_event(0, outage(), UnavailableOutcome::Deferred { defers: 1 }),
    );
    assert!(fold.queue().expect("started").entries()[0].verification_deferred);

    apply(
        &mut fold,
        &ev(TopologyEventBody::DeferWaitElapsed {
            data: DeferWaitElapsed4 {
                waited_ms: 30_000,
                round: 1,
            },
        }),
    );
    assert_eq!(
        fold.task_state(ALPHA),
        Some(TaskState::Pending),
        "the first deferred task did not wake"
    );
    assert_eq!(
        fold.task_state(MID),
        Some(TaskState::Pending),
        "the second deferred task did not wake"
    );
    assert!(
        !fold.queue().expect("started").entries()[0].verification_deferred,
        "the deferred candidate did not wake"
    );
    assert_eq!(fold.derived_outcome(), DerivedOutcome::NotEnding);

    assert_eq!(fold.queue().expect("started").entries()[0].defers, 1);
    apply(
        &mut fold,
        &verification_started(ZETA, 0, 1, &head, &proposal),
    );
    assert!(matches!(
        refuse(
            &fold,
            &unavailable_event(1, outage(), UnavailableOutcome::Deferred { defers: 1 })
        ),
        FoldError::InvalidDefers { .. }
    ));
}

#[test]
fn a_publication_settles_the_closure_the_fold_derives() {
    let base = sha("base");
    let fold = two_queued();
    for satisfies in [vec![], vec![ZETA], vec![MID, ZETA], vec![MID, MID]] {
        let event = fast_publication(MID, 0, 0, &base, satisfies.clone());
        assert!(
            matches!(
                fold.plan_transition(&event),
                Err(FoldError::InvalidSatisfies { .. })
            ),
            "a publication settling {satisfies:?} was authorized"
        );
    }
    accepts(&fold, &fast_publication(MID, 0, 0, &base, vec![MID]));

    let mut lineage = started();
    merge_task(&mut lineage, ALPHA, 0, 0);
    apply(
        &mut lineage,
        &spawn_event(repair_spawn(TaskKey(3), ALPHA, ALPHA)),
    );
    let mut second = repair_spawn(TaskKey(4), ALPHA, TaskKey(3));
    second.entry.display_id = TaskId::from(
        crate::topology::registry::repair_display_id(1, &TaskId::from("alpha")).as_str(),
    );
    second.entry.lineage = Some(Lineage {
        root: ALPHA,
        parent: TaskKey(3),
        index: 1,
    });
    second.entry.deps = vec![ALPHA];
    second.entry.display_deps = vec![TaskId::from("alpha")];
    apply(&mut lineage, &spawn_event(second));
    assert_eq!(
        lineage
            .state()
            .expect("started")
            .satisfies_closure(TaskKey(4)),
        vec![ALPHA, TaskKey(3), TaskKey(4)],
        "a repair settles itself, its parent and its root"
    );
    assert_eq!(
        lineage.state().expect("started").satisfies_closure(ZETA),
        vec![ZETA],
        "an ordinary candidate settles itself alone"
    );
}

#[test]
fn a_merge_copies_the_authorization_exactly() {
    let base = sha("base");
    let mut fold = two_queued();
    assert!(matches!(
        refuse(&fold, &merged(MID, 0, 0, vec![MID])),
        FoldError::WrongSequence { .. }
    ));
    apply(
        &mut fold,
        &verification_started(MID, 0, 0, &sha("head"), &sha("proposal")),
    );
    assert!(matches!(
        refuse(&fold, &merged(MID, 0, 0, vec![MID])),
        FoldError::InconsistentRecord { .. }
    ));

    let mut fast = two_queued();
    apply(&mut fast, &fast_publication(MID, 0, 0, &base, vec![MID]));
    accepts(&fast, &merged(MID, 0, 0, vec![MID]));

    let mut elsewhere = merged(MID, 0, 0, vec![MID]);
    if let TopologyEventBody::TaskMerged { data } = &mut elsewhere.body {
        data.merged_sha = sha("smuggled");
    }
    assert!(matches!(
        refuse(&fast, &elsewhere),
        FoldError::InconsistentRecord { .. }
    ));
    for wrong in [vec![MID, ZETA], vec![MID, MID], Vec::new(), vec![ZETA]] {
        assert!(
            matches!(
                refuse(&fast, &merged(MID, 0, 0, wrong.clone())),
                FoldError::InvalidSatisfies { .. }
            ),
            "a merge settling {wrong:?} was copied from an authorization of [MID]"
        );
    }
    let mut lineage_release = merged(MID, 0, 0, vec![MID]);
    if let TopologyEventBody::TaskMerged { data } = &mut lineage_release.body {
        data.lease_release = MergeLeaseRelease::Lineage { root: MID };
    }
    assert!(matches!(
        refuse(&fast, &lineage_release),
        FoldError::InconsistentRecord { .. }
    ));
    let mut other_candidate = merged(MID, 0, 0, vec![MID]);
    if let TopologyEventBody::TaskMerged { data } = &mut other_candidate.body {
        data.lease_release = MergeLeaseRelease::Candidate {
            key: ZETA,
            generation: GenerationId(0),
        };
    }
    assert!(matches!(
        refuse(&fast, &other_candidate),
        FoldError::InconsistentRecord { .. }
    ));

    apply(&mut fast, &merged(MID, 0, 0, vec![MID]));
    assert_eq!(fast.task_state(MID), Some(TaskState::Merged));
    assert_eq!(fast.queue().expect("started").len(), 1);
    assert!(
        !fast
            .leases()
            .expect("started")
            .holds(LeaseOwner::Candidate {
                key: MID,
                generation: GenerationId(0)
            })
    );
    assert!(fast.transaction().is_none());
}

#[test]
fn a_deferred_verification_is_consecutive_and_within_the_frozen_allowance() {
    let head = sha("head");
    let proposal = sha("proposal");
    let mut fold = two_queued();
    let max = fold.started().expect("started").limits.max_defers;
    assert_eq!(max, 2, "the fixture's allowance is what this test is about");

    apply(
        &mut fold,
        &verification_started(MID, 0, 0, &head, &proposal),
    );
    for count in [0, 2, 3, 9] {
        assert!(
            matches!(
                fold.plan_transition(&unavailable_event(
                    0,
                    outage(),
                    UnavailableOutcome::Deferred { defers: count }
                )),
                Err(FoldError::InvalidDefers { .. })
            ),
            "a deferral counted {count} where the candidate has 0 was folded"
        );
    }
    assert!(
        matches!(
            refuse(
                &fold,
                &unavailable_event(
                    0,
                    outage(),
                    UnavailableOutcome::Parked {
                        question: question("q-outage-early-Ünicode", MID),
                    },
                )
            ),
            FoldError::InvalidDefers { .. }
        ),
        "an infrastructure outage parked one deferral early, spending an allowance the run \
             still had"
    );
    accepts(
        &fold,
        &unavailable_event(0, outage(), UnavailableOutcome::Deferred { defers: 1 }),
    );
    apply(
        &mut fold,
        &unavailable_event(0, outage(), UnavailableOutcome::Deferred { defers: 1 }),
    );
    assert!(
        fold.queue().expect("started").entries()[0].verification_deferred,
        "a deferred candidate is ineligible until the backoff elapses"
    );
    assert_eq!(fold.task_state(MID), Some(TaskState::AwaitingMerge));
    apply(
        &mut fold,
        &ev(TopologyEventBody::DeferWaitElapsed {
            data: DeferWaitElapsed4 {
                waited_ms: 30_000,
                round: 1,
            },
        }),
    );

    apply(
        &mut fold,
        &verification_started(MID, 0, 1, &head, &proposal),
    );
    for count in [0, 1, 2, 3, 9] {
        assert!(
            matches!(
                fold.plan_transition(&unavailable_event(
                    1,
                    outage(),
                    UnavailableOutcome::Deferred { defers: count }
                )),
                Err(FoldError::InvalidDefers { .. })
            ),
            "the allowance was spent and a deferral counted {count} was folded"
        );
    }
    accepts(
        &fold,
        &unavailable_event(
            1,
            outage(),
            UnavailableOutcome::Parked {
                question: question("q-outage-Ünicode", MID),
            },
        ),
    );

    apply(
        &mut fold,
        &unavailable_event(
            1,
            outage(),
            UnavailableOutcome::Parked {
                question: question("q-outage-Ünicode", MID),
            },
        ),
    );
    let other = fold.queue().expect("started").entries()[1]
        .candidate
        .clone();
    assert_ne!(other.key, MID, "the fixture queues two distinct candidates");
    assert_eq!(
        fold.queue().expect("started").entries()[1].defers,
        0,
        "the second candidate has deferred nothing"
    );
    apply(
        &mut fold,
        &verification_started(other.key, other.generation.0, 2, &head, &proposal),
    );
    assert!(
        matches!(
            fold.plan_transition(&unavailable_event(
                2,
                outage(),
                UnavailableOutcome::Deferred { defers: 2 }
            )),
            Err(FoldError::InvalidDefers { .. })
        ),
        "a defer count summed across the queue was accepted for a candidate with none"
    );
    accepts(
        &fold,
        &unavailable_event(2, outage(), UnavailableOutcome::Deferred { defers: 1 }),
    );
}

#[test]
fn an_outage_that_needs_a_person_parks_with_a_question_that_can_be_answered() {
    let head = sha("head");
    let proposal = sha("proposal");
    let mut fold = two_queued();
    apply(
        &mut fold,
        &verification_started(MID, 0, 0, &head, &proposal),
    );

    assert!(matches!(
        refuse(
            &fold,
            &unavailable_event(
                0,
                UnavailableCause::HumanRequired {
                    verdict: "  a licence question  ".to_owned(),
                },
                UnavailableOutcome::Deferred { defers: 1 },
            )
        ),
        FoldError::InconsistentRecord { .. }
    ));
    assert!(matches!(
        refuse(
            &fold,
            &unavailable_event(
                0,
                outage(),
                UnavailableOutcome::Parked {
                    question: FrozenQuestion {
                        options: Vec::new(),
                        ..question("q-outage-Ünicode", MID)
                    },
                },
            )
        ),
        FoldError::InconsistentRecord { .. }
    ));
    assert!(matches!(
        refuse(
            &fold,
            &unavailable_event(
                0,
                outage(),
                UnavailableOutcome::Parked {
                    question: question("q-outage-Ünicode", ZETA),
                },
            )
        ),
        FoldError::UnanswerableQuestion { .. }
    ));

    apply(
        &mut fold,
        &unavailable_event(
            0,
            UnavailableCause::HumanRequired {
                verdict: "  a licence question  ".to_owned(),
            },
            UnavailableOutcome::Parked {
                question: question("q-outage-Ünicode", MID),
            },
        ),
    );
    assert_eq!(fold.task_state(MID), Some(TaskState::AwaitingInput));
    apply(
        &mut fold,
        &answered(
            MID,
            "q-outage-Ünicode",
            Answer4::Answered {
                option_index: 2,
                binding_override: None,
            },
        ),
    );
    assert_eq!(
        fold.task_state(MID),
        Some(TaskState::AwaitingMerge),
        "an answered verification park returns to the queue, not to dispatch"
    );
    accepts(&fold, &verification_started(MID, 0, 1, &head, &proposal));
}

#[test]
fn declined_parked_verification_fails_task_consumes_queue_position_releases_lease_and_halts_per_policy()
 {
    let head = sha("head");
    let proposal = sha("proposal");
    for halts in [false, true] {
        let mut fold = two_queued();
        apply(
            &mut fold,
            &verification_started(MID, 0, 0, &head, &proposal),
        );
        apply(
            &mut fold,
            &unavailable_event(
                0,
                UnavailableCause::HumanRequired {
                    verdict: "  a licence finding  ".to_owned(),
                },
                UnavailableOutcome::Parked {
                    question: question("q-park-Ünicode", MID),
                },
            ),
        );
        assert_eq!(fold.task_state(MID), Some(TaskState::AwaitingInput));
        assert!(
            fold.queue().expect("started").holds_task(MID),
            "the candidate is still queued"
        );
        assert!(
            fold.leases()
                .expect("started")
                .holds(LeaseOwner::Candidate {
                    key: MID,
                    generation: GenerationId(0)
                }),
            "the candidate lease is held while parked"
        );

        apply(
            &mut fold,
            &answered(
                MID,
                "q-park-Ünicode",
                Answer4::Declined {
                    decline_halts_run: halts,
                },
            ),
        );

        assert_eq!(
            fold.task_state(MID),
            Some(TaskState::Failed),
            "a declined verification park fails the task"
        );
        assert!(
            !fold.queue().expect("started").holds_task(MID),
            "the queue position is consumed"
        );
        assert!(
            !fold
                .leases()
                .expect("started")
                .holds(LeaseOwner::Candidate {
                    key: MID,
                    generation: GenerationId(0)
                }),
            "the candidate lease is released"
        );
        assert_eq!(
            fold.halted_at(),
            halts.then_some(MID),
            "the run halts exactly per decline_halts_run"
        );
    }
}

/// A rejection is folded once. Replayed a second time — the same sequence, or
/// the same candidate at the next sequence — it finds no open transaction and
/// no queued candidate to reject, and is refused with the fold unchanged.
#[test]
fn a_rejection_already_folded_is_refused_when_it_arrives_again() {
    let base = sha("base");
    let head = sha("head");
    let proposal = sha("proposal");
    let mut ready = started();
    merge_task(&mut ready, ALPHA, 0, 0);
    apply(&mut ready, &dispatch(MID, 0, &base));
    let start = attempt_started(&ready, MID, 0, 1, 0);
    apply(&mut ready, &start);
    apply(&mut ready, &candidate_prepared(MID, 0, &base));
    apply(&mut ready, &candidate_created(MID, 0));
    apply(
        &mut ready,
        &verification_started(MID, 0, 1, &head, &proposal),
    );
    let rejection = |sequence: u32| {
        let mut rejected = MergeRejected {
            sequence: SequenceId(sequence),
            candidate: candidate_of(MID, 0),
            rejecting_head: head.clone(),
            disposition: RejectionDisposition::CodeRejected {
                verification: verification_record(Verdict::Rejected),
            },
            repair: repair_spawn(TaskKey(3), MID, MID),
            lease_effect: RejectionLeaseEffect::CreatesLineage {
                root: MID,
                paths: region(MID),
            },
        };
        rejected.repair.entry.deps = vec![ALPHA];
        rejected.repair.entry.display_deps = vec![TaskId::from("alpha")];
        ev(TopologyEventBody::MergeRejected {
            data: Box::new(rejected),
        })
    };
    accepts(&ready, &rejection(1));
    apply(&mut ready, &rejection(1));
    let registered = ready.registry().expect("started").len();
    assert_eq!(ready.task_state(TaskKey(3)), Some(TaskState::Pending));

    for sequence in [1, 2] {
        let refusal = refuse(&ready, &rejection(sequence));
        assert!(
            refusal.to_string().contains("merge_rejected"),
            "sequence {sequence}: the refusal names the event: {refusal}"
        );
    }
    assert_eq!(
        ready.registry().expect("started").len(),
        registered,
        "a refused rejection registers nothing"
    );
    assert_eq!(ready.task_state(TaskKey(3)), Some(TaskState::Pending));
    assert_eq!(ready.task_state(MID), Some(TaskState::AwaitingRepair));
    assert_eq!(
        ready.lineage_members(MID),
        Some(1),
        "and the lineage still has exactly the one member the first rejection registered"
    );
}
