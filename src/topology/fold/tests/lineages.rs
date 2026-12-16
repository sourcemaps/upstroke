use super::*;

#[test]
fn regions_overlap_component_wise_and_repo_wide_overlaps_everything() {
    let sensitive = PathPolicy {
        case_fold: false,
        ..path_policy()
    };
    let folding = path_policy();

    for (left, right, overlaps) in [
        ("src/foo", "src/foo", true),
        ("src/foo", "src/foo/bar.rs", true),
        ("src/foo/bar.rs", "src/foo", true),
        ("src/foo", "src/foobar", false),
        ("src/foobar", "src/foo", false),
        ("src/foo", "src/bar", false),
        ("src", "docs", false),
        ("src/foo/", "src/foo", true),
        ("", "src/foo", true),
    ] {
        assert_eq!(
            regions_overlap(&prefixes(&[left]), &prefixes(&[right]), &sensitive),
            overlaps,
            "`{left}` against `{right}`"
        );
    }

    for (left, right) in [("src/Zebra", "src/zebra"), ("src/ÜBER", "src/über")] {
        assert!(
            !regions_overlap(&prefixes(&[left]), &prefixes(&[right]), &sensitive),
            "`{left}` and `{right}` are two files where case is significant"
        );
        assert!(
            regions_overlap(&prefixes(&[left]), &prefixes(&[right]), &folding),
            "`{left}` and `{right}` are one file where it is not"
        );
    }

    for other in [PathSet::RepoWide, prefixes(&[]), prefixes(&["src/foo"])] {
        assert!(regions_overlap(&PathSet::RepoWide, &other, &folding));
        assert!(regions_overlap(&other, &PathSet::RepoWide, &folding));
    }
    assert!(!regions_overlap(
        &prefixes(&[]),
        &prefixes(&["src/foo"]),
        &folding
    ));

    assert!(regions_overlap(
        &prefixes(&["docs", "src/foo"]),
        &prefixes(&["build.rs", "src/foo/bar.rs"]),
        &folding
    ));
}

#[test]
fn an_ordinary_candidate_waits_for_any_lineage_and_a_member_only_for_older_ones() {
    let policy = path_policy();
    let mut leases = LeaseTable::new();
    leases.grant(
        LeaseOwner::Lineage { root: ZETA },
        prefixes(&["src/shared"]),
    );
    leases.grant(LeaseOwner::Lineage { root: MID }, prefixes(&["src/shared"]));
    assert_eq!(leases.lineage(ZETA).expect("older").age, 0);
    assert_eq!(leases.lineage(MID).expect("younger").age, 1);

    let entry = |lineage_root: Option<TaskKey>| QueueEntry {
        candidate: candidate_of(ALPHA, 0),
        paths: prefixes(&["src/shared/thing.rs"]),
        lineage_root,
        verification_deferred: false,
        defers: 0,
        sequence: None,
    };
    let never_parked = |_: TaskKey| false;

    assert_eq!(
        CandidateQueue::ineligible(&entry(None), &never_parked, &leases, &policy),
        Some(Ineligible::InsideLineage { root: ZETA }),
        "an ordinary candidate waits for the oldest lineage it overlaps"
    );
    assert_eq!(
        CandidateQueue::ineligible(&entry(Some(ZETA)), &never_parked, &leases, &policy),
        None,
        "the oldest lineage's own member is not held back by the lineage it belongs to"
    );
    assert_eq!(
        CandidateQueue::ineligible(&entry(Some(MID)), &never_parked, &leases, &policy),
        Some(Ineligible::BehindOlderLineage { root: ZETA }),
        "a younger lineage's member waits for the older one"
    );

    assert_eq!(
        CandidateQueue::ineligible(&entry(Some(ZETA)), &|key| key == ALPHA, &leases, &policy),
        Some(Ineligible::AwaitingInput)
    );
    let deferred = QueueEntry {
        verification_deferred: true,
        ..entry(Some(ZETA))
    };
    assert_eq!(
        CandidateQueue::ineligible(&deferred, &never_parked, &leases, &policy),
        Some(Ineligible::VerificationDeferred)
    );

    let elsewhere = QueueEntry {
        paths: prefixes(&["docs/guide.md"]),
        ..entry(None)
    };
    assert_eq!(
        CandidateQueue::ineligible(&elsewhere, &never_parked, &leases, &policy),
        None
    );
}

#[test]
fn a_lineage_lease_only_ever_grows_and_a_released_one_is_gone() {
    let policy = path_policy();
    let mut leases = LeaseTable::new();
    leases.widen_lineage(ZETA, &prefixes(&["src/a"]));
    leases.widen_lineage(ZETA, &prefixes(&["src/b", "src/a"]));
    let held = leases.lineage(ZETA).expect("the lineage");
    let mut paths: Vec<&str> = held
        .paths
        .prefixes()
        .expect("bounded")
        .iter()
        .map(GitPath::as_str)
        .collect();
    paths.sort_unstable();
    assert_eq!(
        paths,
        vec!["src/a", "src/b"],
        "widening is a union, not an append"
    );

    leases.widen_lineage(ZETA, &PathSet::RepoWide);
    assert!(
        leases
            .lineage(ZETA)
            .expect("the lineage")
            .paths
            .is_repo_wide()
    );
    leases.widen_lineage(ZETA, &prefixes(&["src/a"]));
    assert!(
        leases
            .lineage(ZETA)
            .expect("the lineage")
            .paths
            .is_repo_wide()
    );

    let mut table = LeaseTable::new();
    let owner = LeaseOwner::Generation {
        key: ZETA,
        generation: GenerationId(0),
    };
    table.grant(owner, prefixes(&["src/foo"]));
    assert!(!table.overlaps_another(owner, &prefixes(&["src/foo/bar.rs"]), &policy));
    assert!(table.overlaps_another(
        LeaseOwner::Generation {
            key: ALPHA,
            generation: GenerationId(0)
        },
        &prefixes(&["src/foo/bar.rs"]),
        &policy
    ));
    assert!(!table.any_candidate_or_lineage());
    table.grant(
        LeaseOwner::Candidate {
            key: ZETA,
            generation: GenerationId(0),
        },
        prefixes(&["src/foo"]),
    );
    assert!(table.any_candidate_or_lineage());
    table.release(LeaseOwner::Candidate {
        key: ZETA,
        generation: GenerationId(0),
    });
    assert!(!table.any_candidate_or_lineage());
    table.release(LeaseOwner::Lineage { root: MID });
    assert!(!table.holds(LeaseOwner::Lineage { root: MID }));
}

#[test]
fn a_generations_holding_decides_the_disposition_its_settlements_record() {
    for (lease, survives, expected) in [
        (
            GenerationLease::Own,
            true,
            LeaseDisposition::PredictedRetained,
        ),
        (
            GenerationLease::Own,
            false,
            LeaseDisposition::PredictedReleased,
        ),
        (
            GenerationLease::InheritedLineage { root: ZETA },
            true,
            LeaseDisposition::LineageHeld,
        ),
        (
            GenerationLease::InheritedLineage { root: ZETA },
            false,
            LeaseDisposition::LineageHeld,
        ),
    ] {
        assert_eq!(lease.expected(survives), expected, "{lease:?} / {survives}");
    }
}

#[test]
fn a_predicted_region_is_the_literal_prefix_of_every_hint() {
    let registry = started().registry().expect("started").clone();
    let zeta = registry.get(ZETA).expect("zeta");
    assert_eq!(
        predicted_region(zeta),
        prefixes(&["src/Zebra"]),
        "a trailing separator is not part of the prefix"
    );
    let alpha = registry.get(ALPHA).expect("alpha");
    assert_eq!(
        predicted_region(alpha),
        prefixes(&["src/alpha"]),
        "the literal prefix stops at the first metacharacter"
    );
    let mid = registry.get(MID).expect("mid");
    assert_eq!(predicted_region(mid), prefixes(&["src/mid", "build.rs"]));

    let mut hintless = zeta.clone();
    hintless.spec.path_hints.clear();
    assert!(predicted_region(&hintless).is_repo_wide());
    for unsafe_hint in ["*.rs", "**/mod.rs", "/", "{a,b}/c"] {
        let mut entry = zeta.clone();
        entry.spec.path_hints = vec![unsafe_hint.to_owned()];
        assert!(
            predicted_region(&entry).is_repo_wide(),
            "`{unsafe_hint}` bounds nothing and must classify repo-wide"
        );
    }
    let mut windows = zeta.clone();
    windows.spec.path_hints = vec!["src\\Zebra\\mod.rs".to_owned()];
    assert!(
        predicted_region(&windows).is_repo_wide(),
        "a backslash is an escape under the frozen grammar on one platform and a separator on \
         the other, so a hint carrying one bounds nothing either way"
    );
}

#[test]
fn the_pipeline_entitlement_is_what_the_fold_derives_it_to_be() {
    let base = sha("base");
    let mut fold = started();
    let run = |fold: &TopologyFold| fold.state().expect("started").pipeline_held();
    assert_eq!(run(&fold), 0);

    apply(&mut fold, &dispatch(ZETA, 0, &base));
    assert_eq!(run(&fold), 1, "open with no attempt holds one");
    let start = attempt_started(&fold, ZETA, 0, 1, 0);
    apply(&mut fold, &start);
    assert_eq!(run(&fold), 1, "in flight holds the same one");

    let mut retained = fold.clone();
    apply(
        &mut retained,
        &settle(
            ZETA,
            0,
            1,
            AttemptSettlement::Retained {
                retained_session: SessionId("sess-ÜNI-0042".to_owned()),
                retained_incarnation: Epoch(0),
            },
        ),
    );
    assert_eq!(run(&retained), 0, "a retained generation holds none");

    assert_eq!(run(&fold), 1, "promoting still holds it");
    apply(&mut fold, &candidate_prepared(ZETA, 0, &base));
    assert_eq!(run(&fold), 1);
    apply(&mut fold, &candidate_created(ZETA, 0));
    assert_eq!(
        run(&fold),
        0,
        "promotion releases it and a queued candidate holds none"
    );

    apply(&mut fold, &fast_publication(ZETA, 0, 0, &base, vec![ZETA]));
    assert_eq!(run(&fold), 1, "an unresolved transaction holds one");
    apply(&mut fold, &merged(ZETA, 0, 0, vec![ZETA]));
    assert_eq!(run(&fold), 0, "and the terminal releases it");
}

#[test]
fn a_run_reaches_complete_only_when_every_task_has_settled() {
    let mut fold = started();
    assert_eq!(fold.derived_outcome(), DerivedOutcome::NotEnding);
    merge_task(&mut fold, ALPHA, 0, 0);
    assert_eq!(fold.derived_outcome(), DerivedOutcome::NotEnding);
    merge_task(&mut fold, ZETA, 0, 1);
    assert_eq!(fold.derived_outcome(), DerivedOutcome::NotEnding);
    merge_task(&mut fold, MID, 0, 2);
    assert_eq!(
        fold.derived_outcome(),
        DerivedOutcome::Ending(RunOutcome::Complete)
    );
    assert!(fold.queue().expect("started").is_empty());
    assert!(!fold.leases().expect("started").any_candidate_or_lineage());
    apply(&mut fold, &run_finished(RunOutcome::Complete, None));
    assert_eq!(fold.finished(), Some(&RunOutcome::Complete));
}

#[test]
fn halt_and_budget_outrank_every_structural_source_that_can_coexist_with_them() {
    let base = sha("base");

    let ready_state = || started();
    assert_eq!(ready_state().derived_outcome(), DerivedOutcome::NotEnding);

    let integration_state = || {
        let mut fold = two_queued();
        let mut run = fold.run.take().expect("started");
        run.tasks[ALPHA.index()].state = TaskState::Failed;
        fold.run = Some(run);
        fold
    };
    let staged = integration_state();
    assert_eq!(staged.derived_outcome(), DerivedOutcome::NotEnding);
    assert!(
        !staged.queue().expect("started").is_empty(),
        "the integration source has to be a queued candidate"
    );

    for (label, build) in [
        (
            "a dispatchable task",
            &ready_state as &dyn Fn() -> TopologyFold,
        ),
        ("an eligible integration", &integration_state),
    ] {
        let mut halted = build();
        let mut run = halted.run.take().expect("started");
        let epoch = run.epoch;
        run.halted_at = Some(ALPHA);
        run.halted_epoch = Some(epoch);
        halted.run = Some(run);
        assert_eq!(
            halted.derived_outcome(),
            DerivedOutcome::Ending(RunOutcome::Halted),
            "{label} outranked a halting settlement"
        );

        let mut stopped = build();
        let mut run = stopped.run.take().expect("started");
        let epoch = run.epoch;
        run.budget_stop = Some(BudgetStop {
            epoch,
            budget: BudgetKind::Run,
        });
        stopped.run = Some(run);
        assert_eq!(
            stopped.derived_outcome(),
            DerivedOutcome::Ending(RunOutcome::BudgetExceeded),
            "{label} outranked the epoch's budget stop"
        );
    }

    let mut retained = started();
    apply(&mut retained, &dispatch(ZETA, 0, &base));
    let start = attempt_started(&retained, ZETA, 0, 1, 0);
    apply(&mut retained, &start);
    apply(
        &mut retained,
        &settle(
            ZETA,
            0,
            1,
            AttemptSettlement::Retained {
                retained_session: SessionId("sess-ÜNI-0042".to_owned()),
                retained_incarnation: Epoch(0),
            },
        ),
    );
    assert_eq!(retained.task_state(ZETA), Some(TaskState::Pending));
    assert!(matches!(
        retained
            .task(ZETA)
            .expect("zeta")
            .open()
            .map(|generation| &generation.class),
        Some(GenerationClass::RetainedIdle { .. })
    ));
    let mut run = retained.run.take().expect("started");
    let epoch = run.epoch;
    run.halted_at = Some(ALPHA);
    run.halted_epoch = Some(epoch);
    retained.run = Some(run);
    assert_eq!(
        retained.derived_outcome(),
        DerivedOutcome::NotEnding,
        "an open generation is not common, and not-common outranks the halt"
    );
}

#[test]
fn complete_refuses_each_residue_it_leaves_behind_one_at_a_time() {
    let terminal = || {
        let mut fold = started();
        let mut run = fold.run.take().expect("started");
        for task in &mut run.tasks {
            task.state = TaskState::Merged;
        }
        fold.run = Some(run);
        fold
    };
    assert_eq!(
        terminal().derived_outcome(),
        DerivedOutcome::Ending(RunOutcome::Complete),
        "the fixture has to be Complete before a residue is added, or nothing is isolated"
    );

    let residues: [(&str, AddResidue); 3] = [
        ("a queue position", |run| {
            run.queue.push(QueueEntry {
                candidate: candidate_of(MID, 0),
                paths: region(MID),
                lineage_root: None,
                verification_deferred: false,
                defers: 0,
                sequence: None,
            });
        }),
        ("a candidate lease", |run| {
            run.leases.grant(
                LeaseOwner::Candidate {
                    key: MID,
                    generation: GenerationId(0),
                },
                region(MID),
            );
        }),
        ("a lineage lease", |run| {
            run.leases
                .grant(LeaseOwner::Lineage { root: ALPHA }, region(ALPHA));
        }),
    ];
    for (label, add) in residues {
        let mut fold = terminal();
        let mut run = fold.run.take().expect("started");
        add(&mut run);
        fold.run = Some(run);
        assert_ne!(
            fold.derived_outcome(),
            DerivedOutcome::Ending(RunOutcome::Complete),
            "a run that still holds {label} was Complete"
        );
        assert!(
            matches!(
                refuse(&fold, &run_finished(RunOutcome::Complete, None)),
                FoldError::OutcomeMismatch { .. }
            ),
            "a run that still holds {label} said it was Complete"
        );
    }

    let mut generation_only = terminal();
    let mut run = generation_only.run.take().expect("started");
    run.leases.grant(
        LeaseOwner::Generation {
            key: MID,
            generation: GenerationId(0),
        },
        region(MID),
    );
    generation_only.run = Some(run);
    assert_eq!(
        generation_only.derived_outcome(),
        DerivedOutcome::Ending(RunOutcome::Complete)
    );
}

#[test]
fn backoff_is_what_is_waiting_now_and_not_what_once_waited() {
    let head = sha("head");
    let proposal = sha("proposal");
    let mut fold = two_queued();
    apply(
        &mut fold,
        &verification_started(MID, 0, 0, &head, &proposal),
    );
    apply(
        &mut fold,
        &unavailable_event(0, outage(), UnavailableOutcome::Deferred { defers: 1 }),
    );
    assert_eq!(fold.derived_outcome(), DerivedOutcome::NotEnding);
    apply(
        &mut fold,
        &ev(TopologyEventBody::DeferWaitElapsed {
            data: DeferWaitElapsed4 {
                waited_ms: 30_000,
                round: 1,
            },
        }),
    );

    let entry = &fold.queue().expect("started").entries()[0];
    assert!(!entry.verification_deferred, "the wake cleared the flag");
    assert_eq!(entry.defers, 1, "and kept the count it is measured against");

    let woken = fold.clone();
    let mut run = fold.run.take().expect("started");
    run.queue = CandidateQueue::new();
    run.leases = LeaseTable::new();
    for task in &mut run.tasks {
        task.state = TaskState::Merged;
    }
    let carried = QueueEntry {
        candidate: candidate_of(MID, 0),
        paths: region(MID),
        lineage_root: None,
        verification_deferred: false,
        defers: 1,
        sequence: None,
    };
    fold.run = Some(run);
    assert_eq!(
        fold.derived_outcome(),
        DerivedOutcome::Ending(RunOutcome::Complete)
    );
    let mut with_entry = fold.clone();
    let mut run = with_entry.run.take().expect("started");
    run.queue.push(carried);
    with_entry.run = Some(run);
    assert_eq!(with_entry.derived_outcome(), DerivedOutcome::NotEnding);
    assert!(
        !with_entry.queue().expect("started").entries()[0].verification_deferred,
        "the entry that blocks Complete is queued, not backing off"
    );

    let mut parked = woken;
    apply(
        &mut parked,
        &verification_started(MID, 0, 1, &head, &proposal),
    );
    apply(
        &mut parked,
        &unavailable_event(
            1,
            outage(),
            UnavailableOutcome::Parked {
                question: question("q-outage-Ünicode", MID),
            },
        ),
    );
    let mut run = parked.run.take().expect("started");
    run.tasks[ALPHA.index()].state = TaskState::Failed;
    run.queue.remove(ZETA, GenerationId(0));
    run.leases.release(LeaseOwner::Candidate {
        key: ZETA,
        generation: GenerationId(0),
    });
    parked.run = Some(run);

    let entry = &parked.queue().expect("started").entries()[0];
    assert_eq!(entry.candidate.key, MID);
    assert_eq!(entry.defers, 1, "the history the mutation would read");
    assert!(
        !entry.verification_deferred,
        "and the flag, which is what backoff_pending is about"
    );
    assert_eq!(parked.task_state(MID), Some(TaskState::AwaitingInput));
    assert_eq!(
        parked.derived_outcome(),
        DerivedOutcome::Ending(RunOutcome::Parked),
        "a candidate that has deferred before and is now parked is parked, not backing off"
    );
    accepts(&parked, &run_finished(RunOutcome::Parked, None));
}

#[test]
fn a_failure_blocks_the_whole_dependency_closure_and_not_only_its_neighbours() {
    let base = sha("base");
    let started_event = chain_run_started_event();
    let mut live = TopologyFold::new(chain_inputs());
    apply(&mut live, &started_event);
    let mut trace = vec![started_event];
    let push = |live: &mut TopologyFold, trace: &mut Vec<TopologyEvent>, event: TopologyEvent| {
        apply(live, &event);
        trace.push(event);
    };

    let registry = live.registry().expect("started");
    assert_eq!(registry.get(AAY).expect("aay").deps, vec![BEE]);
    assert_eq!(registry.get(BEE).expect("bee").deps, vec![CEE]);
    assert!(registry.get(CEE).expect("cee").deps.is_empty());
    assert!(
        !registry.get(AAY).expect("aay").deps.contains(&CEE),
        "the first task must not depend on the failure directly, or this proves nothing"
    );

    let cee_dispatch = dispatch_in(&live, CEE, 0, &base);
    push(&mut live, &mut trace, cee_dispatch);
    let start = attempt_started(&live, CEE, 0, 1, 0);
    push(&mut live, &mut trace, start);
    assert_eq!(live.derived_outcome(), DerivedOutcome::NotEnding);
    push(
        &mut live,
        &mut trace,
        settle(
            CEE,
            0,
            1,
            AttemptSettlement::Closed {
                transition: SettlementTransition::Failed {
                    halts_run: false,
                    reason: "  the ladder ran out  ".to_owned(),
                },
                lease: LeaseDisposition::PredictedReleased,
            },
        ),
    );

    assert_eq!(live.task_state(CEE), Some(TaskState::Failed));
    assert_eq!(live.task_state(BEE), Some(TaskState::Pending));
    assert_eq!(live.task_state(AAY), Some(TaskState::Pending));
    assert!(live.queue().expect("started").is_empty());
    assert!(!live.leases().expect("started").any_candidate_or_lineage());
    assert!(live.open_questions().expect("started").is_empty());
    assert_eq!(live.halted_at(), None);
    assert_eq!(
        live.derived_outcome(),
        DerivedOutcome::Ending(RunOutcome::Complete),
        "a transitively blocked task is Blocked, and a run of Merged, Failed and Blocked \
             tasks is Complete"
    );

    push(
        &mut live,
        &mut trace,
        run_finished(RunOutcome::Complete, None),
    );
    assert_eq!(live.finished(), Some(&RunOutcome::Complete));

    let mut log = Vec::new();
    for event in &trace {
        log.extend_from_slice(serde_json::to_string(event).expect("serialize").as_bytes());
        log.push(b'\n');
    }
    let parsed = TopologyFold::parse_log(&log).expect("the log parses");
    assert_eq!(parsed, trace);
    let replayed =
        TopologyFold::replay(chain_inputs(), &parsed).expect("a blocked-closure log replays");
    assert_eq!(live.state(), replayed.state());
    assert_eq!(
        replayed.derived_outcome(),
        DerivedOutcome::Ending(RunOutcome::Complete)
    );

    let prefix = TopologyFold::replay(chain_inputs(), &trace[..1]).expect("the prefix replays");
    assert_eq!(prefix.task_state(CEE), Some(TaskState::Pending));
    assert_eq!(prefix.derived_outcome(), DerivedOutcome::NotEnding);
}

#[test]
fn a_quiet_lineage_member_accepts_questions_and_decline_settles_the_lineage() {
    let base = sha("base");
    let head = sha("head");
    let proposal = sha("proposal");
    let mut events = Vec::new();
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
            events.push(event);
        }
    }
    let (fold, log) = folded(&events);
    assert_eq!(fold.task_state(TaskKey(3)), Some(TaskState::Pending));
    assert_eq!(fold.task_state(ALPHA), Some(TaskState::AwaitingRepair));
    for answer in [
        Answer4::Answered {
            option_index: 0,
            binding_override: None,
        },
        Answer4::Declined {
            decline_halts_run: false,
        },
    ] {
        let mut after = fold.clone();
        let mut replay_log = log.clone();
        let declined = matches!(answer, Answer4::Declined { .. });
        for event in [
            raised("q-park-Ünicode", TaskKey(3)),
            answered(TaskKey(3), "q-park-Ünicode", answer),
        ] {
            apply(&mut after, &event);
            replay_log.push(event);
        }
        if declined {
            assert_eq!(after.task_state(ALPHA), Some(TaskState::Failed));
            assert_eq!(after.task_state(TaskKey(3)), Some(TaskState::Failed));
            assert_ne!(after.derived_outcome(), DerivedOutcome::FoldError);
        } else {
            assert_eq!(after.task_state(ALPHA), Some(TaskState::AwaitingRepair));
            assert!(after.ready(TaskKey(3)));
        }
        let replayed = TopologyFold::replay(inputs(), &replay_log).expect("lineage answers replay");
        assert_eq!(after.state(), replayed.state());
    }
}

#[test]
fn a_decline_clears_the_execution_backoff_of_the_lineage_member_holding_it() {
    let base = sha("base");
    let mut fold = started();
    merge_task(&mut fold, ALPHA, 0, 0);
    merge_task(&mut fold, ZETA, 0, 1);
    merge_task(&mut fold, MID, 0, 2);

    apply(
        &mut fold,
        &spawn_event(repair_spawn(TaskKey(3), ALPHA, ALPHA)),
    );
    apply(
        &mut fold,
        &ev(TopologyEventBody::TaskDispatched {
            data: TaskDispatched {
                key: TaskKey(3),
                generation: GenerationId(0),
                base_sha: base,
                worktree_path: "/private/workspaces/tasks/k3-g0".to_owned(),
                lease: LeaseGrant::InheritedLineage { root: ALPHA },
                source_candidate: Some(candidate_of(ALPHA, 0)),
            },
        }),
    );
    let repair_start = ev(TopologyEventBody::AttemptStarted {
        data: AttemptStarted4 {
            key: TaskKey(3),
            generation: GenerationId(0),
            attempt: AttemptNumber(1),
            rung: 0,
            binding: frozen_binding(&fold, TaskKey(3), 0),
            pool: None,
            resume_session: None,
            materialization_observed: Some(Materialization::Clean),
        },
    });
    apply(&mut fold, &repair_start);
    apply(
        &mut fold,
        &settle(
            TaskKey(3),
            0,
            1,
            AttemptSettlement::Closed {
                transition: SettlementTransition::Deferred {
                    defers: 1,
                    reason: "  the pool is down  ".to_owned(),
                },
                lease: LeaseDisposition::LineageHeld,
            },
        ),
    );
    assert_eq!(fold.task_state(TaskKey(3)), Some(TaskState::Deferred));
    assert!(
        fold.backoff_pending(),
        "a lineage member settled Deferred is what backoff_pending reports"
    );
    assert_eq!(fold.derived_outcome(), DerivedOutcome::NotEnding);

    apply(&mut fold, &raised("q-backoff-decline-Ünicode", TaskKey(3)));
    apply(
        &mut fold,
        &answered(
            TaskKey(3),
            "q-backoff-decline-Ünicode",
            Answer4::Declined {
                decline_halts_run: false,
            },
        ),
    );

    assert_eq!(fold.task_state(TaskKey(3)), Some(TaskState::Failed));
    assert!(
        !fold.backoff_pending(),
        "the decline that fails this lineage did not clear its member's execution backoff"
    );
    assert_eq!(
        fold.derived_outcome(),
        DerivedOutcome::Ending(RunOutcome::Complete),
        "a cleared backoff is what lets the run reach its ending outcome instead of `NotEnding`"
    );
    accepts(&fold, &run_finished(RunOutcome::Complete, None));
}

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

fn repair_attempt_started(fold: &TopologyFold, key: TaskKey) -> TopologyEvent {
    let mut start = attempt_started(fold, key, 0, 1, 0);
    if let TopologyEventBody::AttemptStarted { data } = &mut start.body {
        data.materialization_observed = Some(Materialization::Conflict);
    }
    start
}

#[test]
fn a_repair_members_terminal_failure_folds_its_lineage_live_and_on_replay() {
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

#[test]
fn an_ordinary_tasks_terminal_failure_leaves_a_live_lineage_exactly_as_it_was() {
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

#[test]
fn a_lineage_lease_is_released_exactly_once_and_a_second_release_is_refused() {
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

fn fold_step(fold: &mut TopologyFold, log: &mut Vec<TopologyEvent>, event: TopologyEvent) {
    apply(fold, &event);
    log.push(event);
}

fn queue_logged(
    fold: &mut TopologyFold,
    log: &mut Vec<TopologyEvent>,
    key: TaskKey,
    base: &CommitSha,
) {
    fold_step(fold, log, dispatch(key, 0, base));
    let start = attempt_started(fold, key, 0, 1, 0);
    fold_step(fold, log, start);
    fold_step(fold, log, candidate_prepared(key, 0, base));
    fold_step(fold, log, candidate_created(key, 0));
}

fn repair_spawn_of(key: TaskKey, root: TaskKey, root_id: &str) -> FrozenSpawn {
    let mut spawn = repair_spawn(key, root, root);
    spawn.entry.display_id = TaskId::from(
        crate::topology::registry::repair_display_id(0, &TaskId::from(root_id)).as_str(),
    );
    spawn.entry.deps = Vec::new();
    spawn.entry.display_deps = Vec::new();
    spawn
}

fn conflict_creating_lineage(
    root: TaskKey,
    root_id: &str,
    repair: TaskKey,
    sequence: u32,
) -> TopologyEvent {
    ev(TopologyEventBody::MergeRejected {
        data: Box::new(MergeRejected {
            sequence: SequenceId(sequence),
            candidate: candidate_of(root, 0),
            rejecting_head: sha("head"),
            disposition: RejectionDisposition::Conflict {
                paths: region(root),
            },
            repair: repair_spawn_of(repair, root, root_id),
            lease_effect: RejectionLeaseEffect::CreatesLineage {
                root,
                paths: region(root),
            },
        }),
    })
}

fn repair_dispatched(repair: TaskKey, root: TaskKey, base: &CommitSha) -> TopologyEvent {
    ev(TopologyEventBody::TaskDispatched {
        data: TaskDispatched {
            key: repair,
            generation: GenerationId(0),
            base_sha: base.clone(),
            worktree_path: format!("/private/workspaces/tasks/k{}-g0", repair.0),
            lease: LeaseGrant::InheritedLineage { root },
            source_candidate: Some(candidate_of(root, 0)),
        },
    })
}

fn repair_candidate_prepared(
    repair: TaskKey,
    root: TaskKey,
    base: &CommitSha,
    paths: PathSet,
) -> TopologyEvent {
    let mut prepared = candidate_prepared(repair, 0, base);
    let data = candidate_prepared_mut(&mut prepared);
    data.actual_paths = paths.clone();
    data.lease_effect = CandidateLeaseEffect::WidensLineage { root, paths };
    prepared
}

fn repair_queued(
    fold: &mut TopologyFold,
    log: &mut Vec<TopologyEvent>,
    repair: TaskKey,
    root: TaskKey,
    base: &CommitSha,
    paths: PathSet,
) {
    fold_step(fold, log, repair_dispatched(repair, root, base));
    let start = repair_attempt_started(fold, repair);
    fold_step(fold, log, start);
    fold_step(
        fold,
        log,
        repair_candidate_prepared(repair, root, base, paths),
    );
    fold_step(fold, log, candidate_created(repair, 0));
}

fn lineage_published(
    repair: TaskKey,
    root: TaskKey,
    sequence: u32,
    base: &CommitSha,
) -> [TopologyEvent; 2] {
    [
        fast_publication(repair, 0, sequence, base, vec![root, repair]),
        ev(TopologyEventBody::TaskMerged {
            data: TaskMerged {
                sequence: SequenceId(sequence),
                merged_sha: sha(&format!("commit-{}-0", repair.0)),
                satisfies: vec![root, repair],
                lease_release: MergeLeaseRelease::Lineage { root },
            },
        }),
    ]
}

fn lineage_age(fold: &TopologyFold, root: TaskKey) -> u32 {
    fold.leases()
        .expect("the run has started")
        .lineage(root)
        .unwrap_or_else(|| panic!("lineage {root} is held"))
        .age
}

fn refused_live_and_on_wide_replay(
    fold: &TopologyFold,
    log: &[TopologyEvent],
    event: &TopologyEvent,
) -> FoldError {
    let live = refuse(fold, event);
    let mut replayed = log.to_vec();
    replayed.push(event.clone());
    let on_replay = TopologyFold::replay(wide_inputs(), &replayed)
        .err()
        .unwrap_or_else(|| {
            panic!(
                "a replay of the log plus `{}` must refuse",
                event.body.kind()
            )
        });
    assert_eq!(
        live, on_replay,
        "the live path and the replay refuse differently"
    );
    live
}

#[test]
fn an_age_once_granted_is_never_reused_and_a_lineage_created_after_a_release_waits_behind_every_survivor()
 {
    let policy = path_policy();
    let mut leases = LeaseTable::new();
    let age = |leases: &LeaseTable, root: TaskKey| {
        leases
            .lineage(root)
            .unwrap_or_else(|| panic!("lineage {root} is held"))
            .age
    };
    leases.grant(LeaseOwner::Lineage { root: ZETA }, prefixes(&["src/Zebra"]));
    leases.grant(
        LeaseOwner::Lineage { root: ALPHA },
        prefixes(&["src/alpha"]),
    );
    let mut granted = vec![age(&leases, ZETA), age(&leases, ALPHA)];

    leases.release(LeaseOwner::Lineage { root: ZETA });
    assert_eq!(leases.lineages().len(), 1, "one survivor");
    leases.widen_lineage(MID, &prefixes(&["src/mid"]));
    leases.widen_lineage(MID, &prefixes(&["src/alpha/lib.rs"]));
    let younger = age(&leases, MID);
    granted.push(younger);
    assert!(
        younger > age(&leases, ALPHA),
        "a lineage created after a release is younger than every survivor: {younger} against {}",
        age(&leases, ALPHA)
    );

    let member = |root: TaskKey| QueueEntry {
        candidate: candidate_of(BETA, 0),
        paths: prefixes(&["src/alpha/lib.rs"]),
        lineage_root: Some(root),
        verification_deferred: false,
        defers: 0,
        sequence: None,
    };
    let never_parked = |_: TaskKey| false;
    assert_eq!(
        CandidateQueue::ineligible(&member(MID), &never_parked, &leases, &policy),
        Some(Ineligible::BehindOlderLineage { root: ALPHA }),
        "the lineage created after the release waits behind the survivor it overlaps"
    );
    assert_eq!(
        CandidateQueue::ineligible(&member(ALPHA), &never_parked, &leases, &policy),
        None,
        "and the survivor's own member is not held back by the lineage created after it"
    );

    leases.release(LeaseOwner::Lineage { root: ALPHA });
    leases.grant(LeaseOwner::Lineage { root: MID }, prefixes(&["src/mid"]));
    assert_eq!(
        age(&leases, MID),
        younger,
        "a holding replaced in place keeps the age it was created with"
    );
    leases.grant(
        LeaseOwner::Lineage { root: BETA },
        prefixes(&["src/repairs"]),
    );
    granted.push(age(&leases, BETA));
    assert_eq!(
        granted,
        vec![0, 1, 2, 3],
        "ages are granted in creation order and never reused, whatever was released in between"
    );
}

#[test]
fn a_lineage_created_after_a_release_waits_behind_the_older_survivor_it_widens_onto_live_and_on_replay()
 {
    const OLDER_REPAIR: TaskKey = TaskKey(4);
    const SURVIVOR_REPAIR: TaskKey = TaskKey(5);
    const YOUNGER_REPAIR: TaskKey = TaskKey(6);
    let base = sha("base");
    let head = sha("head");
    let proposal = sha("proposal");
    let policy = path_policy();
    let started_event = wide_run_started_event(3);
    let mut fold = TopologyFold::new(wide_inputs());
    apply(&mut fold, &started_event);
    let mut log = vec![started_event];

    for key in [ZETA, ALPHA] {
        queue_logged(&mut fold, &mut log, key, &base);
    }
    fold_step(
        &mut fold,
        &mut log,
        conflict_creating_lineage(ZETA, "zeta", OLDER_REPAIR, 0),
    );
    fold_step(
        &mut fold,
        &mut log,
        conflict_creating_lineage(ALPHA, "alpha", SURVIVOR_REPAIR, 1),
    );
    assert_eq!(lineage_age(&fold, ZETA), 0);
    assert_eq!(lineage_age(&fold, ALPHA), 1);

    repair_queued(&mut fold, &mut log, OLDER_REPAIR, ZETA, &base, region(ZETA));
    for event in lineage_published(OLDER_REPAIR, ZETA, 2, &base) {
        fold_step(&mut fold, &mut log, event);
    }
    let leases = fold.leases().expect("started");
    assert!(!leases.holds(LeaseOwner::Lineage { root: ZETA }));
    assert!(leases.holds(LeaseOwner::Lineage { root: ALPHA }));
    assert_eq!(
        leases.lineages().len(),
        1,
        "one live lineage, the survivor, which has no candidate"
    );

    queue_logged(&mut fold, &mut log, MID, &base);
    fold_step(
        &mut fold,
        &mut log,
        conflict_creating_lineage(MID, "mid", YOUNGER_REPAIR, 3),
    );
    assert!(
        lineage_age(&fold, MID) > lineage_age(&fold, ALPHA),
        "a lineage created after a release is younger than every survivor: {} against {}",
        lineage_age(&fold, MID),
        lineage_age(&fold, ALPHA)
    );

    let contended = prefixes(&["src/alpha/lib.rs", "src/mid"]);
    repair_queued(&mut fold, &mut log, YOUNGER_REPAIR, MID, &base, contended);
    let leases = fold.leases().expect("started");
    let younger = leases.lineage(MID).expect("the younger lineage");
    let survivor = leases.lineage(ALPHA).expect("the surviving lineage");
    assert!(
        regions_overlap(&younger.paths, &survivor.paths, &policy),
        "the candidate's creation widened the younger lineage onto the survivor's region"
    );
    let entry = fold
        .queue()
        .expect("started")
        .get(YOUNGER_REPAIR, GenerationId(0))
        .expect("the younger lineage's candidate is queued");
    assert_eq!(
        CandidateQueue::ineligible(entry, &|_: TaskKey| false, leases, &policy),
        Some(Ineligible::BehindOlderLineage { root: ALPHA }),
        "the queue recognises the survivor as the older lineage"
    );
    assert_eq!(
        fold.eligible_integration_candidate(),
        None,
        "nothing is integrable while the older overlapping lineage has no candidate"
    );
    let overtake = verification_started(YOUNGER_REPAIR, 0, 4, &head, &proposal);
    assert!(
        matches!(
            refused_live_and_on_wide_replay(&fold, &log, &overtake),
            FoldError::NotFirstEligible { key, .. } if key == YOUNGER_REPAIR.0
        ),
        "an integration of the younger lineage's candidate is refused live and on replay"
    );

    repair_queued(
        &mut fold,
        &mut log,
        SURVIVOR_REPAIR,
        ALPHA,
        &base,
        region(ALPHA),
    );
    let queued: Vec<TaskKey> = fold
        .queue()
        .expect("started")
        .entries()
        .iter()
        .map(QueueEntry::key)
        .collect();
    assert_eq!(
        queued,
        vec![YOUNGER_REPAIR, SURVIVOR_REPAIR],
        "queue position is creation order"
    );
    assert_eq!(
        fold.eligible_integration_candidate(),
        Some(&candidate_of(SURVIVOR_REPAIR, 0)),
        "eligibility is lineage order: the older lineage's candidate goes first"
    );
    for event in lineage_published(SURVIVOR_REPAIR, ALPHA, 4, &base) {
        fold_step(&mut fold, &mut log, event);
    }
    assert!(
        !fold
            .leases()
            .expect("started")
            .holds(LeaseOwner::Lineage { root: ALPHA })
    );
    assert_eq!(
        fold.eligible_integration_candidate(),
        Some(&candidate_of(YOUNGER_REPAIR, 0)),
        "with the older lineage settled, the younger lineage's candidate is next"
    );
    accepts(
        &fold,
        &verification_started(YOUNGER_REPAIR, 0, 5, &head, &proposal),
    );

    let replayed = TopologyFold::replay(wide_inputs(), &log).expect("the log replays");
    assert_eq!(
        fold.state(),
        replayed.state(),
        "the ages are derived from the log alone"
    );
    assert_eq!(lineage_age(&replayed, MID), 2);
}
