use super::*;

pub(super) fn run_a_rejection_creates_or_widens_exactly_one_lineage_and_registers_its_repair() {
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

pub(super) fn run_a_conflict_opens_and_closes_its_own_transaction() {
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
