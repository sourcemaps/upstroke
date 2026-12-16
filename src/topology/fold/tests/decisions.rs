use super::*;

#[test]
fn a_rejection_creates_or_widens_exactly_one_lineage_and_registers_its_repair() {
    let base = sha("base");
    let head = sha("head");
    let proposal = sha("proposal");
    let mut fold = two_queued();
    apply(
        &mut fold,
        &verification_started(MID, 0, 0, &head, &proposal),
    );

    let rejection = |sequence: u32, mutate: Option<BreakRejection>| {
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
        if let Some(mutate) = mutate {
            mutate(&mut rejected);
        }
        ev(TopologyEventBody::MergeRejected {
            data: Box::new(rejected),
        })
    };
    assert!(matches!(
        refuse(&fold, &rejection(0, None)),
        FoldError::MalformedEntry { key: 3, .. }
    ));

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
    accepts(&ready, &rejection(1, None));

    let cases: [(&str, BreakRejection); 6] = [
        ("a head the verification did not read", |rejected| {
            rejected.rejecting_head = sha("moved-head");
        }),
        ("a verification that passed", |rejected| {
            rejected.disposition = RejectionDisposition::CodeRejected {
                verification: VerificationRecord {
                    verdict: Verdict::Passed,
                    gates_passed: true,
                    reviews: Vec::new(),
                    detail: "  passed  ".to_owned(),
                },
            };
        }),
        ("a lineage rooted elsewhere", |rejected| {
            rejected.lease_effect = RejectionLeaseEffect::CreatesLineage {
                root: ZETA,
                paths: region(MID),
            };
        }),
        ("a widening of a lineage that does not exist", |rejected| {
            rejected.lease_effect = RejectionLeaseEffect::WidensLineage {
                root: MID,
                paths: region(MID),
            };
        }),
        ("a repair parented on another task", |rejected| {
            rejected.repair.entry.lineage = Some(Lineage {
                root: MID,
                parent: ALPHA,
                index: 0,
            });
        }),
        ("a repair numbered as another member", |rejected| {
            rejected.repair.entry.lineage = Some(Lineage {
                root: MID,
                parent: MID,
                index: 3,
            });
        }),
    ];
    for (label, break_it) in cases {
        assert!(
            ready
                .plan_transition(&rejection(1, Some(break_it)))
                .is_err(),
            "a rejection with {label} was folded"
        );
    }

    apply(&mut ready, &rejection(1, None));
    assert_eq!(ready.task_state(MID), Some(TaskState::AwaitingRepair));
    assert_eq!(ready.task_state(TaskKey(3)), Some(TaskState::Pending));
    assert!(
        ready
            .queue()
            .expect("started")
            .get(MID, GenerationId(0))
            .is_none()
    );
    assert!(
        ready
            .leases()
            .expect("started")
            .holds(LeaseOwner::Lineage { root: MID })
    );
    assert!(
        !ready
            .leases()
            .expect("started")
            .holds(LeaseOwner::Candidate {
                key: MID,
                generation: GenerationId(0)
            })
    );
    assert!(ready.transaction().is_none());
}

#[test]
fn a_conflict_opens_and_closes_its_own_transaction() {
    let base = sha("base");
    let mut fold = started();
    merge_task(&mut fold, ALPHA, 0, 0);
    apply(&mut fold, &dispatch(MID, 0, &base));
    let start = attempt_started(&fold, MID, 0, 1, 0);
    apply(&mut fold, &start);
    apply(&mut fold, &candidate_prepared(MID, 0, &base));
    apply(&mut fold, &candidate_created(MID, 0));

    let conflict = |sequence: u32| {
        let mut repair = repair_spawn(TaskKey(3), MID, MID);
        repair.entry.deps = vec![ALPHA];
        repair.entry.display_deps = vec![TaskId::from("alpha")];
        ev(TopologyEventBody::MergeRejected {
            data: Box::new(MergeRejected {
                sequence: SequenceId(sequence),
                candidate: candidate_of(MID, 0),
                rejecting_head: sha("head"),
                disposition: RejectionDisposition::Conflict {
                    paths: region(ZETA),
                },
                repair,
                lease_effect: RejectionLeaseEffect::CreatesLineage {
                    root: MID,
                    paths: region(ZETA),
                },
            }),
        })
    };
    assert!(matches!(
        refuse(&fold, &conflict(3)),
        FoldError::NonDenseSequence { .. }
    ));
    apply(&mut fold, &conflict(1));
    assert!(fold.transaction().is_none());

    let leases = fold.leases().expect("started");
    let lineage = leases.lineage(MID).expect("the lineage exists");
    let mut held: Vec<&str> = lineage
        .paths
        .prefixes()
        .expect("a bounded region")
        .iter()
        .map(GitPath::as_str)
        .collect();
    held.sort_unstable();
    assert_eq!(held, vec!["build.rs", "src/Zebra", "src/mid"]);
}

#[test]
fn a_lineage_past_its_repair_limit_registers_only_a_human_required_repair() {
    let base = sha("base");
    let head = sha("head");
    let proposal = sha("proposal");

    let verifying = |limit: u32| -> (TopologyFold, Vec<TopologyEvent>) {
        let mut fold = TopologyFold::new(inputs());
        let mut log = Vec::new();
        let mut step = |fold: &mut TopologyFold, event: TopologyEvent| {
            apply(fold, &event);
            log.push(event);
        };
        step(
            &mut fold,
            ev(TopologyEventBody::RunStarted {
                data: Box::new(RunStarted4 {
                    limits: TopologyLimits {
                        max_merge_repairs: limit,
                        ..run_started().limits
                    },
                    ..run_started()
                }),
            }),
        );
        step(&mut fold, dispatch(ALPHA, 0, &base));
        let start = attempt_started(&fold, ALPHA, 0, 1, 0);
        step(&mut fold, start);
        step(&mut fold, candidate_prepared(ALPHA, 0, &base));
        step(&mut fold, candidate_created(ALPHA, 0));
        step(&mut fold, fast_publication(ALPHA, 0, 0, &base, vec![ALPHA]));
        step(&mut fold, merged(ALPHA, 0, 0, vec![ALPHA]));
        step(&mut fold, dispatch(MID, 0, &base));
        let start = attempt_started(&fold, MID, 0, 1, 0);
        step(&mut fold, start);
        step(&mut fold, candidate_prepared(MID, 0, &base));
        step(&mut fold, candidate_created(MID, 0));
        step(&mut fold, verification_started(MID, 0, 1, &head, &proposal));
        (fold, log)
    };

    let rejection = |admission: SpawnAdmission| {
        let mut repair = repair_spawn(TaskKey(3), MID, MID);
        repair.entry.deps = vec![ALPHA];
        repair.entry.display_deps = vec![TaskId::from("alpha")];
        if let SpawnAdmission::HumanBinding { options, .. } = &admission {
            clip_to_human_binding(&mut repair, options.clone());
        } else {
            repair.admission = admission;
        }
        ev(TopologyEventBody::MergeRejected {
            data: Box::new(MergeRejected {
                sequence: SequenceId(1),
                candidate: candidate_of(MID, 0),
                rejecting_head: head.clone(),
                disposition: RejectionDisposition::CodeRejected {
                    verification: verification_record(Verdict::Rejected),
                },
                repair,
                lease_effect: RejectionLeaseEffect::CreatesLineage {
                    root: MID,
                    paths: region(MID),
                },
            }),
        })
    };
    let human_required = |limit: u32| SpawnAdmission::HumanRequired {
        limit,
        question: question("q-limit-Ünicode", TaskKey(3)),
    };
    let human_binding = || SpawnAdmission::HumanBinding {
        options: vec!["  Codex-CLI  ".to_owned()],
        question: question("q-binding-Ünicode", TaskKey(3)),
    };

    let (under, log) = verifying(1);
    accepts(&under, &rejection(SpawnAdmission::Runnable));
    accepts(&under, &rejection(human_binding()));
    let refused = refused_live_and_on_replay(&under, &log, &rejection(human_required(1)));
    let FoldError::InconsistentRecord { detail, .. } = &refused else {
        panic!("a premature human-required repair was refused as {refused}");
    };
    assert!(
        detail.contains("consumed 0 of 1 automatic repair(s)"),
        "the refusal counts the lineage against the frozen limit: {detail}"
    );

    let (at_limit, log) = verifying(0);
    let refused = refused_live_and_on_replay(&at_limit, &log, &rejection(SpawnAdmission::Runnable));
    let FoldError::InconsistentRecord { detail, .. } = &refused else {
        panic!("an over-limit runnable repair was refused as {refused}");
    };
    assert!(
        detail.contains("consumed its 0 automatic repair(s)"),
        "the refusal names the exhausted limit: {detail}"
    );
    accepts(&at_limit, &rejection(human_binding()));

    let mut parked = at_limit.clone();
    apply(&mut parked, &rejection(human_required(0)));
    assert_eq!(
        parked.task_state(TaskKey(3)),
        Some(TaskState::AwaitingInput)
    );
    assert_eq!(parked.task_state(MID), Some(TaskState::AwaitingRepair));
    assert_eq!(
        parked.open_questions().expect("started").len(),
        1,
        "the over-limit repair parks on the question the rejection embedded"
    );
    assert_eq!(parked.lineage_members(MID), Some(1));
    assert_eq!(parked.next_sequence(), Some(SequenceId(2)));
    assert_eq!(
        parked.satisfies_closure(TaskKey(3)),
        Some(vec![MID, TaskKey(3)])
    );
}

#[test]
fn a_lineage_that_has_consumed_its_allowance_registers_only_a_human_required_repair() {
    let base = sha("base");
    let head = sha("head");
    let proposal = sha("proposal");
    let repaired_proposal = sha("repaired-proposal");
    let first_repair = TaskKey(3);
    let second_repair = TaskKey(4);

    let mut fold = TopologyFold::new(inputs());
    let mut log = Vec::new();
    let mut step = |fold: &mut TopologyFold, event: TopologyEvent| {
        apply(fold, &event);
        log.push(event);
    };
    step(
        &mut fold,
        ev(TopologyEventBody::RunStarted {
            data: Box::new(RunStarted4 {
                limits: TopologyLimits {
                    max_merge_repairs: 1,
                    ..run_started().limits
                },
                ..run_started()
            }),
        }),
    );
    step(&mut fold, dispatch(ALPHA, 0, &base));
    let start = attempt_started(&fold, ALPHA, 0, 1, 0);
    step(&mut fold, start);
    step(&mut fold, candidate_prepared(ALPHA, 0, &base));
    step(&mut fold, candidate_created(ALPHA, 0));
    step(&mut fold, fast_publication(ALPHA, 0, 0, &base, vec![ALPHA]));
    step(&mut fold, merged(ALPHA, 0, 0, vec![ALPHA]));
    step(&mut fold, dispatch(MID, 0, &base));
    let start = attempt_started(&fold, MID, 0, 1, 0);
    step(&mut fold, start);
    step(&mut fold, candidate_prepared(MID, 0, &base));
    step(&mut fold, candidate_created(MID, 0));
    step(&mut fold, verification_started(MID, 0, 1, &head, &proposal));

    let mut first = repair_spawn(first_repair, MID, MID);
    first.entry.deps = vec![ALPHA];
    first.entry.display_deps = vec![TaskId::from("alpha")];
    step(
        &mut fold,
        ev(TopologyEventBody::MergeRejected {
            data: Box::new(MergeRejected {
                sequence: SequenceId(1),
                candidate: candidate_of(MID, 0),
                rejecting_head: head.clone(),
                disposition: RejectionDisposition::CodeRejected {
                    verification: verification_record(Verdict::Rejected),
                },
                repair: first,
                lease_effect: RejectionLeaseEffect::CreatesLineage {
                    root: MID,
                    paths: region(MID),
                },
            }),
        }),
    );
    assert_eq!(fold.lineage_members(MID), Some(1));

    let mut dispatched = dispatch(first_repair, 0, &base);
    if let TopologyEventBody::TaskDispatched { data } = &mut dispatched.body {
        data.lease = LeaseGrant::InheritedLineage { root: MID };
        data.source_candidate = Some(candidate_of(MID, 0));
    }
    step(&mut fold, dispatched);
    let mut start = attempt_started(&fold, first_repair, 0, 1, 0);
    if let TopologyEventBody::AttemptStarted { data } = &mut start.body {
        data.materialization_observed = Some(Materialization::Conflict);
    }
    step(&mut fold, start);
    let mut prepared = candidate_prepared(first_repair, 0, &base);
    if let TopologyEventBody::CandidatePrepared { data } = &mut prepared.body {
        data.lease_effect = CandidateLeaseEffect::WidensLineage {
            root: MID,
            paths: region(first_repair),
        };
    }
    step(&mut fold, prepared);
    step(&mut fold, candidate_created(first_repair, 0));
    step(
        &mut fold,
        verification_started(first_repair, 0, 2, &head, &repaired_proposal),
    );

    let rejection = |admission: SpawnAdmission| {
        let mut repair = repair_spawn(second_repair, MID, first_repair);
        repair.entry.display_id = TaskId::from(
            crate::topology::registry::repair_display_id(1, &TaskId::from("alpha")).as_str(),
        );
        repair.entry.deps = vec![ALPHA];
        repair.entry.display_deps = vec![TaskId::from("alpha")];
        repair.entry.lineage = Some(crate::topology::registry::Lineage {
            root: MID,
            parent: first_repair,
            index: 1,
        });
        if let SpawnAdmission::HumanBinding { options, .. } = &admission {
            clip_to_human_binding(&mut repair, options.clone());
        } else {
            repair.admission = admission;
        }
        ev(TopologyEventBody::MergeRejected {
            data: Box::new(MergeRejected {
                sequence: SequenceId(2),
                candidate: candidate_of(first_repair, 0),
                rejecting_head: head.clone(),
                disposition: RejectionDisposition::CodeRejected {
                    verification: verification_record(Verdict::Rejected),
                },
                repair,
                lease_effect: RejectionLeaseEffect::WidensLineage {
                    root: MID,
                    paths: region(first_repair),
                },
            }),
        })
    };

    let refused = refused_live_and_on_replay(&fold, &log, &rejection(SpawnAdmission::Runnable));
    let FoldError::InconsistentRecord { detail, .. } = &refused else {
        panic!("a runnable repair past a consumed allowance was refused as {refused}");
    };
    assert!(
        detail.contains("consumed its 1 automatic repair(s)") && detail.contains("#1 member"),
        "the refusal names the consumed limit and the member: {detail}"
    );
    accepts(
        &fold,
        &rejection(SpawnAdmission::HumanBinding {
            options: vec!["codex-cli".to_owned()],
            question: question("q-binding-second", second_repair),
        }),
    );

    let mut parked = fold.clone();
    apply(
        &mut parked,
        &rejection(SpawnAdmission::HumanRequired {
            limit: 1,
            question: question("q-limit-second", second_repair),
        }),
    );
    assert_eq!(
        parked.task_state(second_repair),
        Some(TaskState::AwaitingInput)
    );
    assert_eq!(
        parked.task_state(first_repair),
        Some(TaskState::AwaitingRepair)
    );
    assert_eq!(parked.lineage_members(MID), Some(2));
    assert_eq!(parked.next_sequence(), Some(SequenceId(3)));
}

#[test]
fn an_empty_intersection_ladder_records_no_tier_no_ceiling_and_the_raised_floor() {
    let waiting = FrozenLadder {
        tiers: Vec::new(),
        attempts_per: 2,
        rungs: Vec::new(),
        floor: Some(Tier::Mid),
        ceiling: None,
        effort: effort_policy(),
        admission: Admission::HumanBinding {
            options: vec!["codex-cli".to_owned()],
        },
    };
    assert_eq!(super::start::check_ladder(TaskKey(3), &waiting), Ok(()));
    let mut with_ceiling = waiting.clone();
    with_ceiling.ceiling = Some(Tier::Mid);
    assert!(
        super::start::check_ladder(TaskKey(3), &with_ceiling).is_err(),
        "a ceiling over no tier is malformed"
    );
}

#[test]
fn an_answer_names_an_open_question_of_that_task_and_an_option_it_offered() {
    let mut fold = started();
    apply(&mut fold, &raised("q-park-Ünicode", ZETA));

    assert!(matches!(
        refuse(
            &fold,
            &answered(
                ZETA,
                "q-invented",
                Answer4::Answered {
                    option_index: 0,
                    binding_override: None
                }
            )
        ),
        FoldError::WrongQuestion { .. }
    ));
    assert!(matches!(
        refuse(
            &fold,
            &answered(
                ALPHA,
                "q-park-Ünicode",
                Answer4::Answered {
                    option_index: 0,
                    binding_override: None
                }
            )
        ),
        FoldError::WrongQuestion { .. }
    ));
    for option_index in [3, 4, 99] {
        assert!(matches!(
            refuse(
                &fold,
                &answered(
                    ZETA,
                    "q-park-Ünicode",
                    Answer4::Answered {
                        option_index,
                        binding_override: None
                    }
                )
            ),
            FoldError::WrongQuestion { .. }
        ));
    }
    for option_index in 0..3 {
        accepts(
            &fold,
            &answered(
                ZETA,
                "q-park-Ünicode",
                Answer4::Answered {
                    option_index,
                    binding_override: None,
                },
            ),
        );
    }

    let mismatched = answered(
        ZETA,
        "q-park-Ünicode",
        Answer4::Answered {
            option_index: 1,
            binding_override: Some(BindingOverride {
                key: ZETA,
                question: QuestionId::from("q-park-Ünicode"),
                option_index: 2,
                agent: "copilot".to_owned(),
                model: "gpt-5.6".to_owned(),
                effort: Effort::Low,
            }),
        },
    );
    assert!(matches!(
        refuse(&fold, &mismatched),
        FoldError::InconsistentRecord { .. }
    ));

    apply(
        &mut fold,
        &answered(
            ZETA,
            "q-park-Ünicode",
            Answer4::Answered {
                option_index: 1,
                binding_override: None,
            },
        ),
    );
    let error = refuse(
        &fold,
        &answered(
            ZETA,
            "q-park-Ünicode",
            Answer4::Answered {
                option_index: 0,
                binding_override: None,
            },
        ),
    );
    let FoldError::WrongQuestion { detail, .. } = error else {
        panic!("an already-answered question must be refused as one");
    };
    assert!(
        detail.contains("already been answered"),
        "the refusal has to distinguish an answered question from an invented one: {detail}"
    );
    assert!(matches!(
        refuse(&fold, &raised("q-park-Ünicode", ALPHA)),
        FoldError::WrongQuestion { .. }
    ));
}

#[test]
fn a_decline_fails_its_task_and_halts_only_when_its_recorded_policy_says_so() {
    let mut lenient = started();
    apply(&mut lenient, &raised("q-park-Ünicode", ZETA));
    apply(
        &mut lenient,
        &answered(
            ZETA,
            "q-park-Ünicode",
            Answer4::Declined {
                decline_halts_run: false,
            },
        ),
    );
    assert_eq!(lenient.task_state(ZETA), Some(TaskState::Failed));
    assert_eq!(lenient.halted_at(), None);

    let mut halting = started();
    apply(&mut halting, &raised("q-park-Ünicode", ZETA));
    apply(
        &mut halting,
        &answered(
            ZETA,
            "q-park-Ünicode",
            Answer4::Declined {
                decline_halts_run: true,
            },
        ),
    );
    assert_eq!(halting.task_state(ZETA), Some(TaskState::Failed));
    assert_eq!(halting.halted_at(), Some(ZETA));
}

#[test]
fn a_continuation_is_offered_only_for_an_open_generation_no_attempt_has_used() {
    let base = sha("base");
    assert_eq!(
        TopologyFold::new(inputs()).eligible_continuation(ZETA),
        None,
        "an unstarted run holds no generation to continue"
    );

    let mut fold = started();
    assert_eq!(
        fold.eligible_continuation(ZETA),
        None,
        "a task that has never been dispatched offers nothing"
    );
    assert_eq!(
        fold.eligible_continuation(TaskKey(9)),
        None,
        "and neither does a key this run has no entry for"
    );

    apply(&mut fold, &dispatch(ZETA, 0, &base));
    apply(
        &mut fold,
        &ev(TopologyEventBody::GenerationClosed {
            data: GenerationClosed {
                key: ZETA,
                generation: GenerationId(0),
                reason: GenerationCloseReason::WorktreeMissing,
                lease: LeaseDisposition::PredictedReleased,
            },
        }),
    );
    apply(&mut fold, &dispatch(ZETA, 1, &base));
    assert_eq!(
        fold.task(ZETA).expect("zeta").generations.len(),
        2,
        "the task holds a closed generation before the open one, or the identity below is \
         satisfied by reading the first"
    );
    assert_eq!(
        fold.eligible_continuation(ZETA),
        Some(GenerationId(1)),
        "the offer is the open generation, not the first one"
    );

    let start = attempt_started(&fold, ZETA, 1, 1, 0);
    let mut in_flight = fold.clone();
    apply(&mut in_flight, &start);
    assert_eq!(
        in_flight.eligible_continuation(ZETA),
        None,
        "an attempt is already running in it"
    );

    let mut retained = in_flight.clone();
    apply(
        &mut retained,
        &settle(
            ZETA,
            1,
            1,
            AttemptSettlement::Retained {
                retained_session: SessionId("sess-ÜNI-continuation".to_owned()),
                retained_incarnation: Epoch(0),
            },
        ),
    );
    assert_eq!(
        retained.eligible_continuation(ZETA),
        None,
        "a retained generation is retried in place, and that is `ready_retry`'s business"
    );
    assert!(retained.ready_retry(ZETA), "which it does offer");

    let mut promoting = in_flight;
    apply(&mut promoting, &candidate_prepared(ZETA, 1, &base));
    assert_eq!(
        promoting.eligible_continuation(ZETA),
        None,
        "a promoting generation has produced its candidate"
    );

    let mut ending = fold.clone();
    apply(&mut ending, &budget_exceeded(0, None));
    assert_eq!(
        ending.eligible_continuation(ZETA),
        None,
        "a run that is ending starts nothing in an open generation"
    );

    let mut poisoned = fold;
    poisoned.poison();
    assert_eq!(
        poisoned.eligible_continuation(ZETA),
        None,
        "a poisoned fold authorises nothing"
    );

    let quiet = lineage_with_a_dispatched_repair(None);
    assert_eq!(
        quiet.eligible_continuation(TaskKey(3)),
        Some(GenerationId(0)),
        "the repair's own generation is open with no attempt"
    );
    let asked = lineage_with_a_dispatched_repair(Some(ALPHA));
    assert!(
        asked.questions_open(),
        "the question is open on the lineage root, not on the member"
    );
    assert_eq!(
        asked
            .task(TaskKey(3))
            .and_then(TaskFold::open)
            .map(|g| &g.class),
        Some(&GenerationClass::OpenNoAttempt),
        "and the member's generation is still open with no attempt"
    );
    assert_eq!(
        asked.eligible_continuation(TaskKey(3)),
        None,
        "a lineage with an open question continues none of its members"
    );
}

#[test]
fn the_eligible_integration_candidate_is_the_first_the_queue_still_offers() {
    let base = sha("base");
    let head = sha("head");
    let proposal = sha("proposal");
    assert_eq!(
        TopologyFold::new(inputs()).eligible_integration_candidate(),
        None,
        "an unstarted run queues nothing"
    );
    assert_ne!(
        candidate_of(MID, 0),
        candidate_of(ZETA, 0),
        "the two queued candidates have to be distinguishable, or the identity below is \
         satisfied by either"
    );

    let mut fold = two_queued();
    assert_eq!(
        fold.eligible_integration_candidate(),
        Some(&candidate_of(MID, 0)),
        "the queue is [mid, zeta] in creation order and the offer is its head"
    );
    assert!(fold.integration_admissible());

    let mut parked = fold.clone();
    apply(&mut parked, &raised("q-park-Ünicode", MID));
    assert_eq!(
        parked.eligible_integration_candidate(),
        Some(&candidate_of(ZETA, 0)),
        "the head is awaiting input, so the offer is the next candidate that is not"
    );

    let mut open = fold.clone();
    apply(
        &mut open,
        &verification_started(MID, 0, 0, &head, &proposal),
    );
    assert_eq!(
        open.eligible_integration_candidate(),
        None,
        "one integration transaction runs at a time"
    );
    assert!(!open.integration_admissible());

    let mut ending = fold.clone();
    apply(&mut ending, &budget_exceeded(0, None));
    assert_eq!(
        ending.eligible_integration_candidate(),
        None,
        "a run that is ending starts no integration"
    );

    let mut narrow = wide_started(1);
    queue_candidate(&mut narrow, MID, 0);
    assert_eq!(
        narrow.eligible_integration_candidate(),
        Some(&candidate_of(MID, 0)),
        "with the one entitlement free the candidate is offered"
    );
    apply(&mut narrow, &dispatch(ZETA, 0, &base));
    assert_eq!(
        narrow.eligible_integration_candidate(),
        None,
        "and not while that entitlement is held elsewhere"
    );

    fold.poison();
    assert_eq!(
        fold.eligible_integration_candidate(),
        None,
        "a poisoned fold authorises nothing"
    );
}

#[test]
fn a_bare_question_is_refused_while_its_task_holds_an_open_generation() {
    for (class, events) in alpha_open_in_every_class() {
        let (fold, log) = folded(&events);
        let error = refused_live_and_on_replay(&fold, &log, &raised("q-park-Ünicode", ALPHA));
        assert_eq!(
            error,
            FoldError::InconsistentRecord {
                kind: "question_raised",
                detail: format!(
                    "lineage 1 has task 1 generation 0 still {class}; settle it before parking its tasks"
                ),
            },
            "a generation that is {class} is an open generation"
        );

        let mut parked = fold.clone();
        apply(&mut parked, &raised("q-park-Ünicode", MID));
        assert_eq!(parked.task_state(MID), Some(TaskState::AwaitingInput));
    }
}

#[test]
fn the_question_an_attempt_raises_rides_on_its_settlement_and_a_decline_then_ends_the_run() {
    let base = sha("base");
    let mut fold = started();
    apply(&mut fold, &dispatch(ALPHA, 0, &base));
    let start = attempt_started(&fold, ALPHA, 0, 1, 0);
    apply(&mut fold, &start);
    let lease = LeaseOwner::Generation {
        key: ALPHA,
        generation: GenerationId(0),
    };
    assert!(fold.leases().is_some_and(|leases| leases.holds(lease)));
    assert!(matches!(
        refuse(&fold, &raised("q-park-Ünicode", ALPHA)),
        FoldError::InconsistentRecord {
            kind: "question_raised",
            ..
        }
    ));

    apply(
        &mut fold,
        &settle(
            ALPHA,
            0,
            1,
            AttemptSettlement::Closed {
                transition: SettlementTransition::Parked {
                    question: question("q-park-Ünicode", ALPHA),
                },
                lease: LeaseDisposition::PredictedReleased,
            },
        ),
    );
    assert_eq!(fold.task_state(ALPHA), Some(TaskState::AwaitingInput));
    assert!(fold.task(ALPHA).is_some_and(|task| task.open().is_none()));
    assert!(fold.leases().is_some_and(|leases| !leases.holds(lease)));

    apply(
        &mut fold,
        &answered(
            ALPHA,
            "q-park-Ünicode",
            Answer4::Declined {
                decline_halts_run: true,
            },
        ),
    );

    assert_eq!(fold.task_state(ALPHA), Some(TaskState::Failed));
    assert_eq!(fold.halted_at(), Some(ALPHA));
    assert!(fold.task(ALPHA).is_some_and(|task| task.open().is_none()));
    assert!(fold.leases().is_some_and(|leases| !leases.holds(lease)));

    assert_eq!(
        fold.derived_outcome(),
        DerivedOutcome::Ending(RunOutcome::Halted)
    );
    accepts(&fold, &run_finished(RunOutcome::Halted, Some(ALPHA)));
}

#[test]
fn bare_questions_refuse_terminal_tasks_and_allow_quiet_parked_lineages() {
    let base = sha("base");
    let mut merged_log = Vec::new();
    {
        let mut fold = started();
        let start = attempt_started(&fold, ALPHA, 0, 1, 0);
        for event in [
            dispatch(ALPHA, 0, &base),
            start,
            candidate_prepared(ALPHA, 0, &base),
            candidate_created(ALPHA, 0),
            fast_publication(ALPHA, 0, 0, &base, vec![ALPHA]),
            merged(ALPHA, 0, 0, vec![ALPHA]),
        ] {
            apply(&mut fold, &event);
            merged_log.push(event);
        }
    }
    let mut failed_log = Vec::new();
    {
        let mut fold = started();
        let start = attempt_started(&fold, ALPHA, 0, 1, 0);
        for event in [
            dispatch(ALPHA, 0, &base),
            start,
            settle(
                ALPHA,
                0,
                1,
                AttemptSettlement::Closed {
                    transition: SettlementTransition::Failed {
                        halts_run: false,
                        reason: "  the fixture's terminal failure  ".to_owned(),
                    },
                    lease: LeaseDisposition::PredictedReleased,
                },
            ),
        ] {
            apply(&mut fold, &event);
            failed_log.push(event);
        }
    }

    let parked_log = vec![raised("q-first-Ünicode", ALPHA)];

    let head = sha("head");
    let proposal = sha("proposal");
    let mut repair_log = Vec::new();
    {
        let mut fold = started();
        let start = attempt_started(&fold, ALPHA, 0, 1, 0);
        let mut rejected = MergeRejected {
            sequence: SequenceId(0),
            candidate: candidate_of(ALPHA, 0),
            rejecting_head: head.clone(),
            disposition: RejectionDisposition::CodeRejected {
                verification: verification_record(Verdict::Rejected),
            },
            repair: repair_spawn(TaskKey(3), ALPHA, ALPHA),
            lease_effect: RejectionLeaseEffect::CreatesLineage {
                root: ALPHA,
                paths: region(ALPHA),
            },
        };
        rejected.repair.entry.deps = Vec::new();
        rejected.repair.entry.display_deps = Vec::new();
        for event in [
            dispatch(ALPHA, 0, &base),
            start,
            candidate_prepared(ALPHA, 0, &base),
            candidate_created(ALPHA, 0),
            verification_started(ALPHA, 0, 0, &head, &proposal),
            ev(TopologyEventBody::MergeRejected {
                data: Box::new(rejected),
            }),
        ] {
            apply(&mut fold, &event);
            repair_log.push(event);
        }
    }
    for (state, events) in [("merged", merged_log), ("failed", failed_log)] {
        let (fold, log) = folded(&events);
        assert_eq!(fold.task_state(ALPHA).map(TaskState::name), Some(state));
        let error = refused_live_and_on_replay(&fold, &log, &raised("q-second-Ünicode", ALPHA));
        assert_eq!(
            error,
            FoldError::WrongTaskState {
                kind: "question_raised",
                key: 1,
                state,
                expected: "nonterminal",
            }
        );
    }
    for (state, events) in [
        (TaskState::AwaitingInput, parked_log),
        (TaskState::AwaitingRepair, repair_log),
    ] {
        let (mut fold, mut log) = folded(&events);
        for event in [
            raised("q-second-Ünicode", ALPHA),
            answered(
                ALPHA,
                "q-second-Ünicode",
                Answer4::Answered {
                    option_index: 0,
                    binding_override: None,
                },
            ),
        ] {
            apply(&mut fold, &event);
            log.push(event);
        }
        assert_eq!(fold.task_state(ALPHA), Some(state));
        let replayed = TopologyFold::replay(inputs(), &log).expect("accepted questions replay");
        assert_eq!(fold.state(), replayed.state());
    }
}

#[test]
fn a_bare_question_is_refused_on_the_candidate_under_integration() {
    let base = sha("base");
    let head = sha("head");
    let proposal = sha("proposal");
    let mut events = Vec::new();
    {
        let mut fold = started();
        let start = attempt_started(&fold, ALPHA, 0, 1, 0);
        for event in [
            dispatch(ALPHA, 0, &base),
            start,
            candidate_prepared(ALPHA, 0, &base),
            candidate_created(ALPHA, 0),
            verification_started(ALPHA, 0, 0, &head, &proposal),
        ] {
            apply(&mut fold, &event);
            events.push(event);
        }
    }
    let (fold, log) = folded(&events);
    assert_eq!(fold.task_state(ALPHA), Some(TaskState::AwaitingMerge));
    let error = refused_live_and_on_replay(&fold, &log, &raised("q-park-Ünicode", ALPHA));
    let FoldError::InconsistentRecord { kind, detail } = error else {
        panic!("a question on the candidate under integration is refused as one: {error}");
    };
    assert_eq!(kind, "question_raised");
    assert!(detail.contains("sequence 0"), "{detail}");

    let mut released = fold.clone();
    apply(
        &mut released,
        &ev(TopologyEventBody::MergeVerificationInterrupted {
            data: MergeVerificationInterrupted {
                sequence: SequenceId(0),
                detail: "  the coordinator died  ".to_owned(),
            },
        }),
    );
    apply(&mut released, &raised("q-park-Ünicode", ALPHA));
    assert_eq!(released.task_state(ALPHA), Some(TaskState::AwaitingInput));
}

#[test]
fn a_task_whose_candidate_is_queued_is_not_dispatched_again() {
    let base = sha("base");
    let mut events = Vec::new();
    {
        let mut fold = started();
        let start = attempt_started(&fold, ALPHA, 0, 1, 0);
        for event in [
            dispatch(ALPHA, 0, &base),
            start,
            candidate_prepared(ALPHA, 0, &base),
            candidate_created(ALPHA, 0),
            raised("q-park-Ünicode", ALPHA),
            answered(
                ALPHA,
                "q-park-Ünicode",
                Answer4::Answered {
                    option_index: 0,
                    binding_override: None,
                },
            ),
        ] {
            apply(&mut fold, &event);
            events.push(event);
        }
    }
    let (fold, log) = folded(&events);

    assert_eq!(fold.task_state(ALPHA), Some(TaskState::AwaitingMerge));
    assert!(fold.queue().is_some_and(|queue| queue.holds_task(ALPHA)));
    assert!(
        !fold.ready(ALPHA),
        "`ready` has always refused a queued task"
    );
    let error = refused_live_and_on_replay(&fold, &log, &dispatch(ALPHA, 1, &base));
    assert!(matches!(
        error,
        FoldError::WrongTaskState {
            kind: "task_dispatched",
            state: "awaiting merge",
            expected: "pending",
            ..
        }
    ));

    let mut integrated = fold.clone();
    apply(
        &mut integrated,
        &fast_publication(ALPHA, 0, 0, &base, vec![ALPHA]),
    );
    apply(&mut integrated, &merged(ALPHA, 0, 0, vec![ALPHA]));
    assert_eq!(integrated.task_state(ALPHA), Some(TaskState::Merged));
    assert!(matches!(
        refuse(&integrated, &dispatch(ALPHA, 1, &base)),
        FoldError::WrongTaskState {
            state: "merged",
            ..
        }
    ));
}

#[test]
fn an_answer_is_refused_after_a_halt_or_a_budget_stop_in_the_same_epoch() {
    let base = sha("base");
    let mut budget = started();
    apply(&mut budget, &raised("q-park-Ünicode", ZETA));
    apply(&mut budget, &budget_exceeded(0, Some(ZETA)));
    let answer = answered(
        ZETA,
        "q-park-Ünicode",
        Answer4::Answered {
            option_index: 0,
            binding_override: None,
        },
    );
    assert_eq!(
        refuse(&budget, &answer),
        FoldError::RunEnding {
            kind: "question_answered",
            what: "the budget stop",
        }
    );
    apply(&mut budget, &resume(container_runner()));
    accepts(&budget, &answer);

    let mut halted = started();
    apply(&mut halted, &dispatch(ALPHA, 0, &base));
    let start = attempt_started(&halted, ALPHA, 0, 1, 0);
    apply(&mut halted, &start);
    apply(&mut halted, &raised("q-park-Ünicode", ZETA));
    apply(
        &mut halted,
        &settle(
            ALPHA,
            0,
            1,
            AttemptSettlement::Closed {
                transition: SettlementTransition::Failed {
                    halts_run: true,
                    reason: "  the ladder ran out  ".to_owned(),
                },
                lease: LeaseDisposition::PredictedReleased,
            },
        ),
    );
    assert_eq!(
        refuse(&halted, &answer),
        FoldError::RunEnding {
            kind: "question_answered",
            what: "a halting settlement",
        }
    );
    apply(&mut halted, &resume(container_runner()));
    assert_eq!(halted.halted_at(), Some(ALPHA));
    assert_eq!(halted.epoch(), Some(Epoch(1)));
    accepts(&halted, &answer);
    assert_eq!(
        refuse(
            &halted,
            &ev(TopologyEventBody::DeferWaitElapsed {
                data: DeferWaitElapsed4 {
                    waited_ms: 30_000,
                    round: 1,
                },
            })
        ),
        FoldError::RunEnding {
            kind: "defer_wait_elapsed",
            what: "a halting settlement",
        },
        "the resume that reopened the answer door also reopened the wait's"
    );
}

#[test]
fn a_budget_stop_belongs_to_the_epoch_that_hit_the_ceiling() {
    let mut fold = started();
    assert!(matches!(
        refuse(&fold, &budget_exceeded(3, None)),
        FoldError::InconsistentRecord { .. }
    ));
    assert!(matches!(
        refuse(&fold, &budget_exceeded(0, Some(TaskKey(9)))),
        FoldError::UnknownKey { key: 9, .. }
    ));
    apply(&mut fold, &budget_exceeded(0, Some(ZETA)));
    assert_eq!(
        fold.budget_stop(),
        Some(BudgetStop {
            epoch: Epoch(0),
            budget: BudgetKind::Run,
        })
    );
    apply(&mut fold, &resume(container_runner()));
    assert_eq!(fold.budget_stop(), None);
    assert!(matches!(
        refuse(&fold, &budget_exceeded(0, None)),
        FoldError::InconsistentRecord { .. }
    ));
    accepts(&fold, &budget_exceeded(1, None));
}

#[test]
fn a_budget_stop_records_a_ceiling_its_own_recorded_spend_reached() {
    let fold = started();
    let breach = |limit_usd: f64, spent_usd: f64| {
        ev(TopologyEventBody::BudgetExceeded {
            data: BudgetExceeded4 {
                epoch: Epoch(0),
                budget: BudgetKind::Run,
                limit_usd,
                spent_usd,
                key: Some(ZETA),
            },
        })
    };

    accepts(&fold, &breach(12.5, 13.75));
    accepts(&fold, &breach(12.5, 12.5));

    let FoldError::InconsistentRecord { kind, detail } = refuse(&fold, &breach(12.5, 12.49)) else {
        panic!("a stop for a ceiling its own spend has not reached is refused as one");
    };
    assert_eq!(kind, "budget_exceeded");
    assert_eq!(
        detail,
        "it stops the run for a `run_usd` ceiling of 12.5 that its own recorded spend of 12.49 \
         has not reached"
    );

    for (label, limit_usd, spent_usd) in [
        ("an unordered spend", 12.5_f64, f64::NAN),
        ("an unordered ceiling", f64::NAN, 13.75),
        ("an unbounded ceiling", f64::INFINITY, 13.75),
        ("an unbounded spend", 12.5, f64::INFINITY),
    ] {
        let FoldError::InconsistentRecord { kind, detail } =
            refuse(&fold, &breach(limit_usd, spent_usd))
        else {
            panic!("{label} is refused as an inconsistent record");
        };
        assert_eq!(kind, "budget_exceeded");
        assert!(
            detail.contains("a budget is a finite number of dollars"),
            "{label}: {detail}"
        );
    }
}

#[test]
fn a_budget_exceeded_with_a_zero_or_negative_ceiling_is_refused() {
    let fold = started();
    let breach = |budget: BudgetKind, limit_usd: f64, spent_usd: f64| {
        ev(TopologyEventBody::BudgetExceeded {
            data: BudgetExceeded4 {
                epoch: Epoch(0),
                budget,
                limit_usd,
                spent_usd,
                key: Some(ZETA),
            },
        })
    };

    for (budget, label, limit_usd, spent_usd) in [
        (BudgetKind::Run, "zero run ceiling", 0.0, 0.0),
        (
            BudgetKind::Run,
            "zero run ceiling with positive spend",
            0.0,
            0.75,
        ),
        (BudgetKind::Run, "negative zero run ceiling", -0.0, 0.0),
        (
            BudgetKind::Run,
            "negative run ceiling with zero spend",
            -1.0,
            0.0,
        ),
        (
            BudgetKind::Run,
            "negative run ceiling with equal spend",
            -1.0,
            -1.0,
        ),
        (
            BudgetKind::Run,
            "negative run ceiling with lower spend",
            -1.0,
            -2.0,
        ),
        (BudgetKind::Task, "zero task ceiling", 0.0, 0.0),
        (
            BudgetKind::Task,
            "zero task ceiling with positive spend",
            0.0,
            1.25,
        ),
        (BudgetKind::Task, "negative task ceiling", -0.5, 0.0),
        (
            BudgetKind::Task,
            "negative task ceiling with positive spend",
            -0.5,
            2.0,
        ),
        (
            BudgetKind::Task,
            "negative task ceiling with lower spend",
            -0.5,
            -1.0,
        ),
    ] {
        let FoldError::InconsistentRecord { kind, detail } =
            refuse(&fold, &breach(budget, limit_usd, spent_usd))
        else {
            panic!("{label} is refused as an inconsistent record");
        };
        assert_eq!(kind, "budget_exceeded");
        assert_eq!(
            detail,
            format!(
                "it records a `{budget}` ceiling of {limit_usd}, and a budget ceiling is a \
                 positive finite number of dollars"
            ),
            "{label}"
        );
    }

    accepts(
        &fold,
        &breach(BudgetKind::Run, f64::MIN_POSITIVE, f64::MIN_POSITIVE),
    );
    accepts(&fold, &breach(BudgetKind::Run, 1.0, 1.0));
    accepts(&fold, &breach(BudgetKind::Task, 1.0, 1.0));
}

#[test]
fn a_wait_never_elapses_under_a_halt_or_a_budget_stop() {
    let base = sha("base");
    let elapsed = ev(TopologyEventBody::DeferWaitElapsed {
        data: DeferWaitElapsed4 {
            waited_ms: 30_000,
            round: 1,
        },
    });

    let mut deferred = started();
    apply(&mut deferred, &dispatch(ZETA, 0, &base));
    let start = attempt_started(&deferred, ZETA, 0, 1, 0);
    apply(&mut deferred, &start);
    apply(
        &mut deferred,
        &settle(
            ZETA,
            0,
            1,
            AttemptSettlement::Closed {
                transition: SettlementTransition::Deferred {
                    defers: 1,
                    reason: "  the pool was down  ".to_owned(),
                },
                lease: LeaseDisposition::PredictedReleased,
            },
        ),
    );
    assert_eq!(deferred.task_state(ZETA), Some(TaskState::Deferred));
    accepts(&deferred, &elapsed);

    let mut budget = deferred.clone();
    apply(&mut budget, &budget_exceeded(0, None));
    assert_eq!(
        refuse(&budget, &elapsed),
        FoldError::RunEnding {
            kind: "defer_wait_elapsed",
            what: "the budget stop",
        }
    );
    apply(&mut budget, &resume(container_runner()));
    assert_eq!(
        budget.task_state(ZETA),
        Some(TaskState::Pending),
        "a resume wakes what the wait would have"
    );

    let mut halted = deferred.clone();
    apply(&mut halted, &dispatch(ALPHA, 0, &base));
    let start = attempt_started(&halted, ALPHA, 0, 1, 0);
    apply(&mut halted, &start);
    apply(
        &mut halted,
        &settle(
            ALPHA,
            0,
            1,
            AttemptSettlement::Closed {
                transition: SettlementTransition::Failed {
                    halts_run: true,
                    reason: "  the ladder ran out  ".to_owned(),
                },
                lease: LeaseDisposition::PredictedReleased,
            },
        ),
    );
    assert_eq!(
        refuse(&halted, &elapsed),
        FoldError::RunEnding {
            kind: "defer_wait_elapsed",
            what: "a halting settlement",
        }
    );
    apply(&mut halted, &resume(container_runner()));
    assert_eq!(halted.epoch(), Some(Epoch(1)));
    assert_eq!(
        refuse(&halted, &elapsed),
        FoldError::RunEnding {
            kind: "defer_wait_elapsed",
            what: "a halting settlement",
        },
        "a resume raised the ceiling a budget stop was against and it did the same to a halt"
    );

    let head = sha("head");
    let proposal = sha("proposal");
    let mut both = two_queued();
    apply(
        &mut both,
        &verification_started(MID, 0, 0, &head, &proposal),
    );
    apply(
        &mut both,
        &unavailable_event(0, outage(), UnavailableOutcome::Deferred { defers: 1 }),
    );
    assert!(both.queue().expect("started").entries()[0].verification_deferred);
    apply(&mut both, &elapsed);
    assert!(
        both.queue()
            .expect("started")
            .entries()
            .iter()
            .all(|entry| !entry.verification_deferred),
        "one wait wakes every waiter, so the order they deferred in cannot become an order \
             they retry in"
    );
}
