use super::*;

#[test]
fn task_dispatched_is_durable_before_the_intent_and_the_add() {
    let mut run = Run::started("o21");
    let dispatched = run.dispatch(ALPHA, 0);

    let append = run.must_order_of(APPEND, HookPhase::Before);
    let intent = run.must_order_of(INTENT, HookPhase::Before);
    let add = run.must_order_of(ADD, HookPhase::Before);
    assert!(
        append < intent && intent < add,
        "O21: the order was append={append}, intent={intent}, add={add}, and it must be \
         task_dispatched -> Worktree.WriteIntent -> Worktree.Add"
    );

    assert_eq!(
        run.emitter.durable_kinds(),
        vec!["run_started", "task_dispatched"],
        "the dispatch is on disk, not in a buffer"
    );
    let events = run.emitter.durable_events();
    let crate::topology::events::TopologyEventBody::TaskDispatched { data } = &events[1].body
    else {
        panic!(
            "the second durable event is not a dispatch: {:?}",
            events[1]
        );
    };
    assert_eq!(data.key, ALPHA);
    assert_eq!(data.generation, dispatched.generation);
    assert_eq!(data.base_sha, dispatched.base);
    assert_eq!(
        PathBuf::from(&data.worktree_path),
        dispatched.worktree,
        "the recorded worktree path is the one the add returned: the event's string is derived \
         from the slot before the append, because O21 puts the append first, and this field is \
         what `Worktree.Add` answered — two derivations rather than one local compared to \
         itself, so a dispatch that named one directory and created another fails here. What \
         it does not catch is Git creating a third: both sides re-derive from the slot, and \
         nothing reads the checkout's location back"
    );
    assert!(
        data.source_candidate.is_none(),
        "an ordinary dispatch records no source candidate"
    );

    assert!(
        healthy_at(
            &run.fixture.manager,
            &dispatched.worktree,
            &dispatched.base.0
        ),
        "and the worktree the event promised exists, at the recorded base"
    );
    assert_eq!(
        run.emitter.generation_class(ALPHA, dispatched.generation),
        GenerationClass::OpenNoAttempt
    );
}

#[test]
fn a_containment_condition_that_fails_mid_run_refuses_before_the_append() {
    let mut run = Run::started("containment");
    let durable_before = run.emitter.durable_kinds();

    let foreign = run.manager().execution_root().join("foreign");
    let foreign_arg = foreign.to_string_lossy().into_owned();
    let head = run.fixture.head.clone();
    git(
        &run.fixture.base,
        &[
            "worktree",
            "add",
            "--detach",
            "--quiet",
            &foreign_arg,
            &head,
        ],
    );

    let mark = run.mark();
    let error = run
        .try_dispatch(ALPHA, 0)
        .expect_err("a foreign worktree inside the execution root is a containment refusal");
    assert!(
        error.to_string().contains("is inside it"),
        "the refusal must be the containment one, and said: {error}"
    );

    assert_eq!(
        run.count_after(mark, APPEND, HookPhase::Before),
        0,
        "the refusal must arrive before `task_dispatched`, not after it"
    );
    assert_eq!(
        run.emitter.durable_kinds(),
        durable_before,
        "so the log carries no generation whose worktree can never be built"
    );
    assert!(
        !run.observed(INTENT, HookPhase::Before),
        "and nothing on disk was attempted either"
    );

    git(
        &run.fixture.base,
        &["worktree", "remove", "--force", &foreign_arg],
    );
    let dispatched = run.dispatch(ALPHA, 0);
    assert_eq!(
        run.emitter.durable_kinds().len(),
        durable_before.len() + 1,
        "the control dispatch appends exactly one event"
    );
    assert!(healthy_at(
        &run.fixture.manager,
        &dispatched.worktree,
        &dispatched.base.0
    ));
}

#[test]
fn a_fresh_dispatch_never_verifies_a_worktree_it_is_about_to_create() {
    let mut run = Run::started("o22-fresh");
    let dispatched = run.dispatch(ALPHA, 0);
    assert!(
        !run.observed(VERIFY, HookPhase::Before),
        "a fresh dispatch verified a worktree that did not exist when it started"
    );

    verify_or_recreate(
        &run.fixture.manager,
        &mut run.hooks,
        &dispatched.open_generation(),
        &dispatched.quiescence(),
    )
    .expect("reuse");
    assert!(
        run.observed(VERIFY, HookPhase::Before),
        "and a reuse must verify, or the assertion above is about a site nothing drives"
    );
}

#[test]
fn residue_carrying_worktree_fails_verify_and_is_recreated() {
    let mut run = Run::started("residue");
    let dispatched = run.dispatch(ALPHA, 0);
    let worktree = dispatched.worktree.clone();

    for element in ADMINISTRATIVE {
        plant(&worktree, element);
        assert!(
            !&run
                .fixture
                .manager
                .quiescence(&worktree, &dispatched.quiescence())
                .expect("observe")
                .is_ok(),
            "{element:?}: the worktree must not be quiescent once it is planted"
        );

        let reuse = verify_or_recreate(
            &run.fixture.manager,
            &mut run.hooks,
            &dispatched.open_generation(),
            &dispatched.quiescence(),
        )
        .expect("recreate converges");
        assert_eq!(
            reuse,
            Reuse::Recreated {
                failure: crate::workspace_manager::VerifyFailure::Residue(element)
            },
            "{element:?}: it must be recreated, and for this reason"
        );
        assert!(
            healthy_at(&run.fixture.manager, &worktree, &dispatched.base.0),
            "{element:?}: the recreated worktree is registered and at the recorded base"
        );
        assert!(
            &run.fixture
                .manager
                .quiescence(&worktree, &dispatched.quiescence())
                .expect("observe")
                .is_ok(),
            "{element:?}: and the residue left with the worktree that carried it"
        );
    }

    git(
        &worktree,
        &["checkout", "-q", "--detach", &run.fixture.seed],
    );
    let reuse = verify_or_recreate(
        &run.fixture.manager,
        &mut run.hooks,
        &dispatched.open_generation(),
        &dispatched.quiescence(),
    )
    .expect("recreate converges");
    assert!(
        matches!(
            reuse,
            Reuse::Recreated {
                failure: crate::workspace_manager::VerifyFailure::HeadMismatch { .. }
            }
        ),
        "a worktree at another commit is not the one the generation recorded: {reuse:?}"
    );
    assert!(healthy_at(
        &run.fixture.manager,
        &worktree,
        &dispatched.base.0
    ));

    run.fixture
        .manager
        .remove_worktree(run.hooks.effects(), &dispatched.slot)
        .expect("scrub");
    let reuse = verify_or_recreate(
        &run.fixture.manager,
        &mut run.hooks,
        &dispatched.open_generation(),
        &dispatched.quiescence(),
    )
    .expect("recreate converges");
    assert_eq!(
        reuse,
        Reuse::Recreated {
            failure: crate::workspace_manager::VerifyFailure::NotRegistered
        }
    );
    assert!(healthy_at(
        &run.fixture.manager,
        &worktree,
        &dispatched.base.0
    ));

    for site in [REMOVE, INTENT, ADD] {
        assert!(
            run.observed(site, HookPhase::After),
            "`{site}` never executed, so nothing was actually recreated"
        );
    }
}

#[test]
fn a_quiescent_worktree_is_reused_rather_than_rebuilt() {
    let mut run = Run::started("reuse");
    let dispatched = run.dispatch(ALPHA, 0);
    let sentinel = dispatched.worktree.join("sentinel.txt");
    write_file(&sentinel, b"an untracked file the reuse must not destroy\n");

    let reuse = verify_or_recreate(
        &run.fixture.manager,
        &mut run.hooks,
        &dispatched.open_generation(),
        &dispatched.quiescence(),
    )
    .expect("verify succeeds");
    assert_eq!(reuse, Reuse::Verified);
    assert!(reuse.reused());
    assert!(
        sentinel.is_file(),
        "a reuse that rebuilt the worktree would have taken this file with it"
    );
    assert!(
        !run.observed(REMOVE, HookPhase::Before),
        "a verified worktree must not be removed"
    );
}

#[test]
fn repair_materialization_reproduced_after_kill() {
    for site in ["before_materialize", "after_materialize"] {
        let tree = kill_dir("killrepair");
        let dir = tree.path();
        let mut run = kill_child_and_adopt(
            "engine::topology::dispatch::tests::repair_kill_child",
            dir,
            site,
        );
        let repair = crate::topology::registry::TaskKey(2);
        let generation = crate::topology::events::GenerationId(0);

        assert_eq!(
            run.emitter.durable_kinds(),
            vec!["run_started", "task_spawned", "task_dispatched"],
            "`{site}`: the repair's dispatch is durable"
        );
        let events = run.emitter.durable_events();
        let crate::topology::events::TopologyEventBody::TaskDispatched { data } = &events[2].body
        else {
            panic!("`{site}`: the third durable event is not a dispatch");
        };
        let source = data
            .source_candidate
            .clone()
            .unwrap_or_else(|| panic!("`{site}`: a repair records its source candidate"));
        assert_eq!(
            source.commit_sha.0, run.fixture.side,
            "`{site}`: and it is the protected candidate"
        );

        let dispatched = Dispatched {
            key: repair,
            generation,
            base: run.base(),
            slot: task_slot(repair, generation),
            worktree: run
                .fixture
                .manager
                .slot_path(&task_slot(repair, generation)),
            kind: DispatchKind::Repair {
                root: ALPHA,
                source: source.clone(),
            },
            materialized: None,
        };

        resume_open_no_attempt(
            &run.fixture.manager,
            &mut run.hooks,
            &dispatched.open_generation(),
        )
        .expect("`{site}`: the repair's resume converges");

        let control = Dispatched {
            key: BETA,
            generation: crate::topology::events::GenerationId(0),
            base: run.base(),
            slot: task_slot(BETA, crate::topology::events::GenerationId(0)),
            worktree: run
                .manager()
                .slot_path(&task_slot(BETA, crate::topology::events::GenerationId(0))),
            kind: DispatchKind::Repair {
                root: ALPHA,
                source,
            },
            materialized: None,
        };
        run.fixture
            .manager
            .write_intent(run.hooks.effects(), &control.slot)
            .expect("control intent");
        run.fixture
            .manager
            .add_worktree(run.hooks.effects(), &control.slot, &control.base.0)
            .expect("control worktree");
        materialize_repair(
            &run.fixture.manager,
            &mut run.hooks,
            &control.open_generation(),
        )
        .expect("control materialize");

        assert_eq!(
            git(&dispatched.worktree, &["write-tree"]),
            git(&control.worktree, &["write-tree"]),
            "`{site}`: the reproduced materialization must be the tree an uninterrupted one \
             produces"
        );
        let expected = expected_checkout(&run, &run.base().0, &run.fixture.side, &["c.txt"]);
        assert_checkout_is(&control.worktree, &expected, &format!("`{site}`: control"));
        assert_checkout_is(
            &dispatched.worktree,
            &expected,
            &format!("`{site}`: reproduced"),
        );
        assert!(
            run.observed(MATERIALIZE, HookPhase::After),
            "`{site}`: the recovery re-ran the recorded materialization"
        );
        run.replay_twice_equal();
    }
}

#[test]
fn a_repair_whose_source_candidate_is_missing_is_refused_before_any_append() {
    let mut run = Run::started("repairrefusal");
    let source = protected_candidate(&mut run);
    let repair = run.spawn_repair(ALPHA);
    let before = run.emitter.durable_kinds().len();

    let absent_object = CandidateRef {
        commit_sha: crate::topology::events::CommitSha(
            "0123456789abcdef0123456789abcdef01234567".to_owned(),
        ),
        ..source.clone()
    };
    let absent_ref = CandidateRef {
        candidate_ref: GitRef("refs/upstroke/runs/run-1/candidates/k9/9".to_owned()),
        ..source.clone()
    };
    let wrong_target = CandidateRef {
        commit_sha: crate::topology::events::CommitSha(run.fixture.seed.clone()),
        ..source.clone()
    };

    for (what, candidate, expected) in [
        ("an absent object", absent_object, "is not an object"),
        ("an absent ref", absent_ref, "does not exist"),
        ("a ref that names another commit", wrong_target, "names"),
    ] {
        let request = DispatchRequest {
            key: repair,
            generation: crate::topology::events::GenerationId(0),
            base: run.base(),
            kind: DispatchKind::Repair {
                root: ALPHA,
                source: candidate,
            },
        };
        let error = dispatch(
            &run.fixture.manager,
            &mut run.hooks,
            &mut run.emitter,
            &request,
        )
        .expect_err(what);
        let message = error.to_string();
        assert!(
            message.contains(expected),
            "{what}: the refusal must name the reason, and said: {message}"
        );
        assert_eq!(
            run.emitter.durable_kinds().len(),
            before,
            "{what}: the refusal appended something"
        );
        assert!(
            !run.observed(INTENT, HookPhase::Before),
            "{what}: the refusal wrote an intent"
        );
    }

    let request = DispatchRequest {
        key: repair,
        generation: crate::topology::events::GenerationId(0),
        base: run.base(),
        kind: DispatchKind::Repair {
            root: ALPHA,
            source,
        },
    };
    dispatch(
        &run.fixture.manager,
        &mut run.hooks,
        &mut run.emitter,
        &request,
    )
    .expect("the real candidate dispatches");
    assert_eq!(run.emitter.durable_kinds().len(), before + 1);
}

#[test]
fn reproducing_a_materialization_an_ordinary_dispatch_never_had_is_refused() {
    let mut run = Run::started("nomaterialize");
    let dispatched = run.dispatch(ALPHA, 0);
    let error = materialize_repair(
        &run.fixture.manager,
        &mut run.hooks,
        &dispatched.open_generation(),
    )
    .expect_err("an ordinary dispatch materializes nothing");
    assert!(
        error.to_string().contains("no recorded materialization"),
        "{error}"
    );
    assert!(!run.observed(MATERIALIZE, HookPhase::Before));
}

#[test]
fn open_no_attempt_closed_at_run_end() {
    let mut run = Run::started("runend");
    let dispatched = run.dispatch(ALPHA, 0);
    let intent = &run.fixture.manager.intent_path(&dispatched.slot);
    assert!(intent.is_file() && dispatched.worktree.is_dir());

    let mark = run.mark();
    close_at_run_end(
        &run.fixture.manager,
        &mut run.hooks,
        &mut run.emitter,
        &dispatched,
        OUTCOME,
    )
    .expect("close at run end");

    assert_eq!(
        run.emitter.durable_kinds(),
        vec!["run_started", "task_dispatched", "generation_closed"]
    );
    let events = run.emitter.durable_events();
    let crate::topology::events::TopologyEventBody::GenerationClosed { data } = &events[2].body
    else {
        panic!("the third durable event is not a closure");
    };
    assert_eq!(
        data.reason,
        crate::topology::events::GenerationCloseReason::RunEnding { outcome: OUTCOME }
    );
    assert_eq!(
        data.lease,
        crate::topology::events::LeaseDisposition::PredictedReleased,
        "an ordinary generation that closes releases the region it held"
    );
    assert_eq!(
        run.emitter.generation_class(ALPHA, dispatched.generation),
        GenerationClass::Closed
    );

    assert!(
        !dispatched.worktree.exists() && !intent.exists(),
        "the worktree and its intent left with the generation"
    );
    let close = run.order_after(mark, APPEND, HookPhase::After);
    let remove = run.order_after(mark, REMOVE, HookPhase::Before);
    assert!(
        close < remove,
        "the closure must be durable before the scrub: append={close}, remove={remove}"
    );
}

#[test]
fn a_repairs_run_end_closure_holds_the_lineage_lease() {
    let mut run = Run::started("runend-repair");
    let source = protected_candidate(&mut run);
    let repair = run.spawn_repair(ALPHA);
    let request = DispatchRequest {
        key: repair,
        generation: crate::topology::events::GenerationId(0),
        base: run.base(),
        kind: DispatchKind::Repair {
            root: ALPHA,
            source,
        },
    };
    let dispatched = dispatch(
        &run.fixture.manager,
        &mut run.hooks,
        &mut run.emitter,
        &request,
    )
    .expect("the repair dispatches");
    assert!(
        run.observed(MATERIALIZE, HookPhase::After),
        "a repair materializes its source as part of the dispatch"
    );

    close_at_run_end(
        &run.fixture.manager,
        &mut run.hooks,
        &mut run.emitter,
        &dispatched,
        OUTCOME,
    )
    .expect("close at run end");
    let events = run.emitter.durable_events();
    let crate::topology::events::TopologyEventBody::GenerationClosed { data } =
        &events.last().expect("a closure").body
    else {
        panic!("the last durable event is not a closure");
    };
    assert_eq!(
        data.lease,
        crate::topology::events::LeaseDisposition::LineageHeld,
        "a repair never changes a lineage lease"
    );
}

/// `add_worktree` accepts `-`, so a recorded base of that spelling is refused before the intent.
#[test]
fn a_recorded_base_that_is_gits_previous_checkout_is_refused_before_the_intent() {
    let mut run = Run::started("recorded-previous");
    let dispatched = run.dispatch(ALPHA, 0);
    run.fixture
        .manager
        .remove_worktree(run.hooks.effects(), &dispatched.slot)
        .expect("scrub");
    let mut open = dispatched.open_generation();
    open.base = CommitSha("-".to_owned());
    let mark = run.mark();

    let refused = verify_or_recreate(
        &run.fixture.manager,
        &mut run.hooks,
        &open,
        &dispatched.quiescence(),
    )
    .expect_err("the recorded base is refused");
    assert!(
        matches!(&refused, UpstrokeError::Refused { .. })
            && refused.to_string().contains(
                " records `-` as its base. Worktree creation refuses Git's previous-checkout \
                 shorthand as a recorded base"
            ),
        "{refused}"
    );
    assert_eq!(
        run.count_after(mark, INTENT, HookPhase::Before),
        0,
        "no intent write was begun"
    );
    assert!(
        !run.fixture.manager.intent_path(&dispatched.slot).exists(),
        "the refusal comes before a new intent"
    );
    assert!(!dispatched.worktree.exists(), "no worktree was made");
}

#[test]
fn an_add_whose_intent_is_gone_is_refused_rather_than_leaking_a_worktree() {
    let mut run = Run::started("addwithoutintent");
    let dispatched = run.dispatch(ALPHA, 0);
    run.fixture
        .manager
        .remove_worktree(run.hooks.effects(), &dispatched.slot)
        .expect("scrub");
    remove_file(&run.fixture.manager.intent_path(&dispatched.slot));

    let error = run
        .fixture
        .manager
        .add_worktree(run.hooks.effects(), &dispatched.slot, &dispatched.base.0)
        .expect_err("an add without an intent is refused");
    assert!(error.to_string().contains("durable intent"), "{error}");
    assert!(!dispatched.worktree.exists());
}
