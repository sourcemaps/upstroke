use super::*;

fn lineage_with_a_dispatched_repair_log() -> Vec<TopologyEvent> {
    let base = sha("base");
    let head = sha("head");
    let proposal = sha("proposal");
    let fold = started();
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
    vec![
        dispatch(ALPHA, 0, &base),
        start,
        candidate_prepared(ALPHA, 0, &base),
        candidate_created(ALPHA, 0),
        verification_started(ALPHA, 0, 0, &head, &proposal),
        ev(TopologyEventBody::MergeRejected {
            data: Box::new(rejected),
        }),
        ev(TopologyEventBody::TaskDispatched {
            data: TaskDispatched {
                key: TaskKey(3),
                generation: GenerationId(0),
                base_sha: base,
                worktree_path: "/private/workspaces/tasks/k3-g0".to_owned(),
                lease: LeaseGrant::InheritedLineage { root: ALPHA },
                source_candidate: Some(candidate_of(ALPHA, 0)),
            },
        }),
    ]
}

pub(super) fn run_a_repair_members_terminal_failure_folds_its_lineage_live_and_on_replay() {
    for halts_run in [false, true] {
        let (mut fold, mut log) = folded(&lineage_with_a_dispatched_repair_log());
        let start = repair_attempt_started(&fold, TaskKey(3));
        apply(&mut fold, &start);
        log.push(start);
        assert!(
            fold.leases()
                .expect("started")
                .holds(LeaseOwner::Lineage { root: ALPHA }),
            "the lineage lease is live while its repair runs"
        );

        let failed = settle_failing(
            TaskKey(3),
            0,
            1,
            crate::ladder::FailureKind::NoChain,
            AttemptSettlement::Closed {
                transition: SettlementTransition::Failed {
                    halts_run,
                    reason: "  the repair's ladder is spent  ".to_owned(),
                },
                lease: LeaseDisposition::LineageHeld,
            },
        );
        accepts(&fold, &failed);
        apply(&mut fold, &failed);
        log.push(failed);

        assert_eq!(
            fold.task_state(TaskKey(3)),
            Some(TaskState::Failed),
            "halts_run={halts_run}: the member that settled is failed"
        );
        assert_eq!(
            fold.task_state(ALPHA),
            Some(TaskState::Failed),
            "halts_run={halts_run}: `terminal_failure` folds every AwaitingRepair member — the \
             root included — to Failed"
        );
        assert!(
            !fold
                .leases()
                .expect("started")
                .holds(LeaseOwner::Lineage { root: ALPHA }),
            "halts_run={halts_run}: and releases the lineage lease"
        );
        assert!(
            !fold.leases().expect("started").any_candidate_or_lineage(),
            "halts_run={halts_run}: nothing of the lineage is still held"
        );
        assert!(
            !fold.queue().expect("started").holds_task(ALPHA)
                && !fold.queue().expect("started").holds_task(TaskKey(3)),
            "halts_run={halts_run}: no queue position of the lineage survives"
        );
        assert!(!fold.questions_open());
        assert_eq!(
            fold.halted_at(),
            halts_run.then_some(TaskKey(3)),
            "the halt is attributed to the carrying settlement, and only when its policy says so"
        );
        assert_ne!(
            fold.derived_outcome(),
            DerivedOutcome::FoldError,
            "halts_run={halts_run}: a folded lineage leaves a state the outcome function is \
             total over"
        );
        if halts_run {
            assert_eq!(
                fold.derived_outcome(),
                DerivedOutcome::Ending(RunOutcome::Halted)
            );
        }

        let replayed = TopologyFold::replay(inputs(), &log).expect("the log replays");
        assert_eq!(fold.state(), replayed.state(), "halts_run={halts_run}");
        assert_eq!(fold.derived_outcome(), replayed.derived_outcome());
    }
}

pub(super) fn run_an_ordinary_tasks_terminal_failure_leaves_a_live_lineage_exactly_as_it_was() {
    let (mut fold, mut log) = folded(&lineage_with_a_dispatched_repair_log());
    let before_leases = fold.leases().expect("started").clone();

    let base = sha("base");
    for event in [
        dispatch(ZETA, 0, &base),
        attempt_started(&fold, ZETA, 0, 1, 0),
    ] {
        apply(&mut fold, &event);
        log.push(event);
    }
    let failed = settle_failing(
        ZETA,
        0,
        1,
        crate::ladder::FailureKind::NoChain,
        AttemptSettlement::Closed {
            transition: SettlementTransition::Failed {
                halts_run: false,
                reason: "  zeta is spent  ".to_owned(),
            },
            lease: LeaseDisposition::PredictedReleased,
        },
    );
    apply(&mut fold, &failed);
    log.push(failed);

    assert_eq!(fold.task_state(ZETA), Some(TaskState::Failed));
    assert_eq!(
        fold.task_state(ALPHA),
        Some(TaskState::AwaitingRepair),
        "an ordinary task's failure is its own; the lineage it does not belong to is untouched"
    );
    assert_eq!(fold.task_state(TaskKey(3)), Some(TaskState::Pending));
    assert_eq!(
        fold.leases().expect("started").lineages(),
        before_leases.lineages(),
        "the lineage lease is exactly what it was"
    );
    assert!(
        fold.leases()
            .expect("started")
            .holds(LeaseOwner::Lineage { root: ALPHA })
    );
    let replayed = TopologyFold::replay(inputs(), &log).expect("the log replays");
    assert_eq!(fold.state(), replayed.state());
}

pub(super) fn run_a_lineage_lease_is_released_exactly_once_and_a_second_release_is_refused() {
    let base = sha("base");
    let (mut fold, mut log) = folded(&lineage_with_a_dispatched_repair_log());
    let start = repair_attempt_started(&fold, TaskKey(3));
    apply(&mut fold, &start);
    log.push(start);

    let mut prepared = candidate_prepared(TaskKey(3), 0, &base);
    candidate_prepared_mut(&mut prepared).lease_effect = CandidateLeaseEffect::WidensLineage {
        root: ALPHA,
        paths: region(TaskKey(3)),
    };
    for event in [
        prepared,
        candidate_created(TaskKey(3), 0),
        fast_publication(TaskKey(3), 0, 1, &base, vec![ALPHA, TaskKey(3)]),
    ] {
        accepts(&fold, &event);
        apply(&mut fold, &event);
        log.push(event);
    }
    assert!(
        fold.leases()
            .expect("started")
            .holds(LeaseOwner::Lineage { root: ALPHA }),
        "the lineage lease is held until the publication that satisfies its root"
    );

    let merged = ev(TopologyEventBody::TaskMerged {
        data: TaskMerged {
            sequence: SequenceId(1),
            merged_sha: sha("commit-3-0"),
            satisfies: vec![ALPHA, TaskKey(3)],
            lease_release: MergeLeaseRelease::Lineage { root: ALPHA },
        },
    });
    accepts(&fold, &merged);
    apply(&mut fold, &merged);
    log.push(merged.clone());
    assert_eq!(fold.task_state(ALPHA), Some(TaskState::Merged));
    assert_eq!(fold.task_state(TaskKey(3)), Some(TaskState::Merged));
    assert!(
        !fold.leases().expect("started").any_candidate_or_lineage(),
        "released exactly once, at the publication whose `satisfies` names the root"
    );
    let after_release = fold.leases().expect("started").clone();

    assert!(
        matches!(
            refused_live_and_on_replay(&fold, &log, &merged),
            FoldError::WrongSequence { .. }
        ),
        "a duplicate `task_merged` finds no open transaction to release from"
    );
    assert_eq!(
        fold.leases().expect("started"),
        &after_release,
        "a refused release changes nothing: the ledger cannot go negative"
    );
    assert_eq!(
        fold.derived_outcome(),
        DerivedOutcome::NotEnding,
        "the other plan tasks are still admissible; only the lineage is settled"
    );
    let replayed = TopologyFold::replay(inputs(), &log).expect("the log replays");
    assert_eq!(fold.state(), replayed.state());
}
