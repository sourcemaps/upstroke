use super::*;

#[test]
fn kill_during_attempt_settles_interrupted_and_redispatches_new_generation() {
    let tree = kill_dir("killattempt");
    let dir = tree.path();
    let mut run = kill_child_and_adopt(CHILD, dir, "in_attempt");
    let dispatched = adopted_generation(&run);
    let mut process = Process::new();

    assert_eq!(
        run.emitter.durable_kinds(),
        vec!["run_started", "task_dispatched", "attempt_started"],
        "the child died in flight"
    );
    assert_eq!(
        run.emitter.generation_class(ALPHA, GENERATION),
        GenerationClass::InFlight {
            attempt: crate::topology::events::AttemptNumber(1)
        }
    );

    context!(run, process)
        .settle_interrupted(
            &dispatched,
            crate::topology::events::AttemptNumber(1),
            AttemptOutcome::Interrupted,
        )
        .expect("settle");

    let events = run.emitter.durable_events();
    let crate::topology::events::TopologyEventBody::AttemptInterrupted { data } =
        &events.last().expect("a terminal").body
    else {
        panic!("the last durable event is not an interruption");
    };
    assert_eq!(
        data.lease,
        crate::topology::events::LeaseDisposition::PredictedReleased,
        "an ordinary generation releases its predicted region when it closes"
    );
    assert!(data.detail.contains("unknown"), "{}", data.detail);
    assert_eq!(
        run.emitter.generation_class(ALPHA, GENERATION),
        GenerationClass::Closed
    );
    assert_eq!(run.task_state(ALPHA), TaskState::Pending);
    assert!(
        !dispatched.worktree.exists(),
        "the task worktree is scrubbed with force"
    );
    assert!(
        run.fixture.manager.intents().expect("intents").is_empty(),
        "and its intent left with it"
    );

    let next = run.dispatch(ALPHA, 1);
    assert_eq!(next.generation, GenerationId(1));
    assert_eq!(
        run.emitter.generation_class(ALPHA, GenerationId(1)),
        GenerationClass::OpenNoAttempt
    );
    assert!(next.worktree.is_dir());
    assert_ne!(
        next.worktree, dispatched.worktree,
        "a new generation, a new worktree"
    );
    run.replay_twice_equal();
}

#[test]
fn kill_after_capture_leaves_index_referenced_objects_then_scrub_releases_them() {
    let tree = kill_dir("killcapture");
    let dir = tree.path();
    let mut run = kill_child_and_adopt(CHILD, dir, "after_capture");
    let dispatched = adopted_generation(&run);
    let mut process = Process::new();

    let staged = index_blobs(&dispatched.worktree);
    assert!(
        !staged.is_empty(),
        "the child's capture left an index with staged blobs"
    );
    let worked = git(&dispatched.worktree, &["hash-object", WORKED_PATH]);
    assert!(
        staged.contains(&worked),
        "the agent's file is staged: {staged:?} does not hold {worked}"
    );

    let before = unreachable_objects(&run.fixture.base).expect("fsck");
    assert!(
        !before.contains(&worked),
        "R9: an object the task index holds is reachable, and fsck reported it unreachable"
    );

    context!(run, process)
        .settle_interrupted(
            &dispatched,
            crate::topology::events::AttemptNumber(1),
            AttemptOutcome::Interrupted,
        )
        .expect("settle");

    assert!(!dispatched.worktree.exists());
    let after = unreachable_objects(&run.fixture.base).expect("fsck");
    assert!(
        after.contains(&worked),
        "R27: the scrub released the staged object to Git, and it is still referenced"
    );
    assert!(
        run.observed(SCRUB, HookPhase::After),
        "the release is the forced scrub's, not something else's"
    );
    run.replay_twice_equal();
}

#[test]
fn kill_after_the_stage_before_the_tree_leaves_index_referenced_objects_then_scrub_releases_them() {
    for site in ["after_stage", "before_write_tree"] {
        let (_handoff, mut run) = kill_child_and_adopt_in_a_scratch_tree(CHILD, site);
        let dispatched = adopted_generation(&run);
        let mut process = Process::new();

        assert_eq!(
            run.emitter.durable_kinds(),
            vec!["run_started", "task_dispatched", "attempt_started"],
            "{site}: the child died inside the capture, before any capture event"
        );
        assert!(
            dispatched.worktree.is_dir() && registered_with_git(&run, &dispatched.worktree),
            "{site}: the task worktree stands, registered with Git"
        );
        let staged = index_blobs(&dispatched.worktree);
        let worked = git(&dispatched.worktree, &["hash-object", WORKED_PATH]);
        assert!(
            staged.contains(&worked),
            "{site}: the stage completed: the agent's file is in the index: {staged:?} does not \
             hold {worked}"
        );
        assert!(
            !unreachable_objects(&run.fixture.base)
                .expect("fsck")
                .contains(&worked),
            "{site}: R9: the object the task index holds is reachable"
        );

        context!(run, process)
            .settle_interrupted(
                &dispatched,
                crate::topology::events::AttemptNumber(1),
                AttemptOutcome::Interrupted,
            )
            .expect("settle");

        assert_eq!(
            run.emitter.durable_kinds().last().copied(),
            Some("attempt_interrupted"),
            "{site}: the settlement appends the interruption"
        );
        assert_eq!(run.task_state(ALPHA), TaskState::Pending, "{site}");
        assert!(
            !dispatched.worktree.exists(),
            "{site}: the task worktree is scrubbed with force"
        );
        assert!(
            !registered_with_git(&run, &dispatched.worktree),
            "{site}: and its Git registration is gone"
        );
        assert!(
            unreachable_objects(&run.fixture.base)
                .expect("fsck")
                .contains(&worked),
            "{site}: R27: the scrub released the staged object to Git"
        );
        assert!(
            run.observed(SCRUB, HookPhase::After),
            "{site}: the release is the forced scrub's"
        );
        run.replay_twice_equal();
    }
}

#[test]
fn kill_after_ephemeral_snapshot_commit_before_worktree_leaves_gc_owned_object() {
    let tree = kill_dir("killephemeral");
    let dir = tree.path();
    let mut run = kill_child_and_adopt(CHILD, dir, "after_snapshot_commit");
    let dispatched = adopted_generation(&run);
    let mut process = Process::new();

    let orphans = unreachable_ephemeral_commits(&run.fixture.base);
    assert_eq!(
        orphans.len(),
        1,
        "exactly one ephemeral commit, unreferenced: {orphans:?}"
    );
    assert!(
        run.fixture
            .manager
            .intents()
            .expect("intents")
            .iter()
            .all(|slot| !matches!(slot, crate::workspace_manager::Slot::Snapshot { .. })),
        "nothing durable claims it"
    );
    assert!(
        !run.fixture
            .manager
            .worktree_records()
            .expect("worktree records")
            .iter()
            .any(|record| record
                .path()
                .starts_with(run.fixture.manager.execution_root().join("snapshots"))),
        "and no snapshot worktree was ever registered"
    );

    context!(run, process)
        .settle_interrupted(
            &dispatched,
            crate::topology::events::AttemptNumber(1),
            AttemptOutcome::Interrupted,
        )
        .expect("settle");

    assert_eq!(
        unreachable_ephemeral_commits(&run.fixture.base),
        orphans,
        "the recovery leaves an unreferenced object to Git rather than pruning it"
    );
    run.replay_twice_equal();
}

#[test]
fn kill_at_snapshot_commit_id_unread_point_leaves_gc_owned_object() {
    let tree = kill_dir("killidunread");
    let dir = tree.path();
    let run = kill_child_and_adopt(CHILD, dir, "id_unread");

    let orphans = unreachable_ephemeral_commits(&run.fixture.base);
    assert_eq!(
        orphans.len(),
        1,
        "the object was written before the coordinator could record its id: {orphans:?}"
    );
    assert!(
        run.fixture
            .manager
            .intents()
            .expect("intents")
            .iter()
            .all(|slot| !matches!(slot, crate::workspace_manager::Slot::Snapshot { .. })),
        "and nothing durable names it"
    );
    let refusal = run
        .harness
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .arm(
            SNAPSHOT_COMMIT,
            SubEffectPoint::IdUnread,
            InjectionMode::ErrorReturn,
        )
        .expect_err("IdUnread supports Kill only");
    assert!(
        refusal.to_string().contains("ErrorReturn"),
        "the refusal must name the mode it will not arm: {refusal}"
    );
}

#[test]
fn a_kill_before_the_snapshot_commits_id_is_read_is_settled_interrupted_and_leaves_the_commit_to_git()
 {
    let (_handoff, mut run) = kill_child_and_adopt_in_a_scratch_tree(CHILD, "id_unread");
    let dispatched = adopted_generation(&run);
    let mut process = Process::new();

    let orphans = unreachable_ephemeral_commits(&run.fixture.base);
    assert_eq!(
        orphans.len(),
        1,
        "the object was written before the coordinator could read its id: {orphans:?}"
    );
    assert!(
        run.fixture
            .manager
            .intents()
            .expect("intents")
            .iter()
            .all(|slot| !matches!(slot, crate::workspace_manager::Slot::Snapshot { .. })),
        "and no snapshot intent names it"
    );
    assert_eq!(
        run.emitter.durable_kinds().last().copied(),
        Some("attempt_started"),
        "the attempt is in flight"
    );
    assert!(
        dispatched.worktree.is_dir() && registered_with_git(&run, &dispatched.worktree),
        "its task worktree stands, registered with Git"
    );

    context!(run, process)
        .settle_interrupted(
            &dispatched,
            crate::topology::events::AttemptNumber(1),
            AttemptOutcome::Interrupted,
        )
        .expect("settle");

    assert!(
        run.fixture.manager.intents().expect("intents").is_empty(),
        "the settlement reclaims the attempt's intents"
    );
    assert!(
        !dispatched.worktree.exists(),
        "and scrubs the task worktree with force: the directory is gone"
    );
    assert!(
        !registered_with_git(&run, &dispatched.worktree),
        "and its Git registration is gone"
    );
    assert_eq!(
        unreachable_ephemeral_commits(&run.fixture.base),
        orphans,
        "and leaves the unreferenced commit to Git"
    );
    assert_eq!(
        run.emitter.durable_kinds().last().copied(),
        Some("attempt_interrupted"),
        "the settlement appends the interruption"
    );
    assert_eq!(run.task_state(ALPHA), TaskState::Pending);
    run.replay_twice_equal();
}

#[test]
fn kill_after_snapshot_add_reclaims_snapshot_and_releases_its_commit() {
    let tree = kill_dir("killsnapshotadd");
    let dir = tree.path();
    let mut run = kill_child_and_adopt(CHILD, dir, "after_snapshot_add");
    let dispatched = adopted_generation(&run);
    let mut process = Process::new();

    let snapshots: Vec<crate::workspace_manager::Slot> = run
        .fixture
        .manager
        .intents()
        .expect("intents")
        .into_iter()
        .filter(|slot| matches!(slot, crate::workspace_manager::Slot::Snapshot { .. }))
        .collect();
    assert_eq!(
        snapshots.len(),
        1,
        "one snapshot intent survives: {snapshots:?}"
    );
    let path = run.fixture.manager.slot_path(&snapshots[0]);
    assert!(path.is_dir(), "and its worktree was added");

    let head = git(&path, &["rev-parse", "HEAD"]);
    assert!(
        !unreachable_objects(&run.fixture.base)
            .expect("fsck")
            .contains(&head),
        "R24: the snapshot's HEAD keeps its ephemeral commit reachable"
    );
    assert_eq!(
        git(&run.fixture.base, &["log", "-1", "--format=%s", &head]),
        "upstroke: ephemeral snapshot input"
    );

    context!(run, process)
        .settle_interrupted(
            &dispatched,
            crate::topology::events::AttemptNumber(1),
            AttemptOutcome::Interrupted,
        )
        .expect("settle");

    assert!(!path.exists(), "the snapshot worktree was reclaimed");
    assert!(
        run.fixture.manager.intents().expect("intents").is_empty(),
        "with its intent"
    );
    assert!(
        unreachable_objects(&run.fixture.base)
            .expect("fsck")
            .contains(&head),
        "R27: and the ephemeral commit went back to Git"
    );
    run.replay_twice_equal();
}

#[test]
fn kill_during_retry_attempt_closes_generation() {
    let tree = kill_dir("killretry");
    let dir = tree.path();
    let mut run = kill_child_and_adopt(CHILD, dir, "retry");
    let dispatched = adopted_generation(&run);
    let mut process = Process::new();

    assert_eq!(
        run.emitter.durable_kinds(),
        vec![
            "run_started",
            "task_dispatched",
            "attempt_started",
            "attempt_finished",
            "attempt_started"
        ],
        "the child retained and then started a retry"
    );
    assert_eq!(
        run.emitter.generation_class(ALPHA, GENERATION),
        GenerationClass::InFlight {
            attempt: crate::topology::events::AttemptNumber(2)
        },
        "the retry re-entered the same generation"
    );

    context!(run, process)
        .settle_interrupted(
            &dispatched,
            crate::topology::events::AttemptNumber(2),
            AttemptOutcome::Interrupted,
        )
        .expect("settle");

    let events = run.emitter.durable_events();
    let crate::topology::events::TopologyEventBody::AttemptInterrupted { data } =
        &events.last().expect("a terminal").body
    else {
        panic!("the last durable event is not an interruption");
    };
    assert_eq!(
        data.attempt,
        crate::topology::events::AttemptNumber(2),
        "the terminal names the retry, not the attempt that retained"
    );
    assert_eq!(
        run.emitter.generation_class(ALPHA, GENERATION),
        GenerationClass::Closed,
        "a generation does not survive an interruption"
    );
    assert_eq!(run.task_state(ALPHA), TaskState::Pending);
    assert!(!dispatched.worktree.exists());
    run.replay_twice_equal();
}

#[test]
fn an_interrupted_attempt_discards_its_own_snapshots_and_leaves_every_other() {
    let mut run = Run::started("scoped-residue");
    let dispatched = run.dispatch(ALPHA, 0);
    let plan = run.attempt_plan(ALPHA, 1);
    let mut process = Process::new();
    context!(run, process)
        .start(dispatched.site(), &plan)
        .expect("start");

    let head = ObjectId::new(run.fixture.head.clone()).expect("the fixture's head is an object id");
    let own = [
        SnapshotName::gates(ALPHA.0, 0, 1),
        SnapshotName::review(ALPHA.0, 0, 1, 0),
        SnapshotName::review(ALPHA.0, 0, 1, 1),
    ];
    let others = [
        SnapshotName::gates(crate::engine::topology::scaffold::BETA.0, 0, 1),
        SnapshotName::review(crate::engine::topology::scaffold::BETA.0, 0, 1, 0),
        SnapshotName::gates(ALPHA.0, 0, 2),
        SnapshotName::integration(0),
    ];
    for name in own.iter().chain(others.iter()) {
        run.fixture
            .manager
            .add_snapshot(&mut NoHooks, name, &SnapshotInput::Commit(head.clone()))
            .unwrap_or_else(|error| panic!("the snapshot `{name}`: {error}"));
    }

    context!(run, process)
        .settle_interrupted(
            &dispatched,
            crate::topology::events::AttemptNumber(1),
            AttemptOutcome::Interrupted,
        )
        .expect("settle");

    let mut expected: Vec<Slot> = others
        .iter()
        .map(|name| Slot::Snapshot { name: name.clone() })
        .collect();
    expected.sort();
    assert_eq!(
        run.fixture.manager.intents().expect("intents"),
        expected,
        "only the interrupted attempt's own snapshots were reclaimed: another task's, a later \
         attempt's and an integration's are not this attempt's to remove"
    );
}

#[test]
fn an_interrupted_attempts_residue_discard_reads_the_registry_through_the_hooks_it_is_handed() {
    const PRODUCTION_REGISTRY_DEADLINE: std::time::Duration = std::time::Duration::from_secs(10);
    let mut run = Run::started("discard-pausing");
    let _deadline = crate::workspace_manager::RegistryDeadline::hold(
        run.fixture.manager.common_git_dir(),
        PRODUCTION_REGISTRY_DEADLINE,
    );
    let dispatched = run.dispatch(ALPHA, 0);
    let plan = run.attempt_plan(ALPHA, 1);
    let mut process = Process::new();
    context!(run, process)
        .start(dispatched.site(), &plan)
        .expect("start");
    let head = ObjectId::new(run.fixture.head.clone()).expect("the fixture's head is an object id");
    let snapshot = run
        .fixture
        .manager
        .add_snapshot(
            &mut NoHooks,
            &SnapshotName::gates(ALPHA.0, 0, 1),
            &SnapshotInput::Commit(head),
        )
        .expect("the attempt's own snapshot");
    let admin = run
        .fixture
        .manager
        .common_git_dir()
        .join("worktrees")
        .join("unreadable");
    crate::workspace_manager::fixture::create_dir(&admin.join("gitdir"));
    write_file(&admin.join("commondir"), b"../..\n");
    let slept = crate::workspace_manager::fixture::slept_pauses();

    let mut hooks = HealsTheStoreAtAWait::over(&mut run.hooks, admin.clone());
    let settled = AttemptContext {
        manager: &run.fixture.manager,
        hooks: &mut hooks,
        emitter: &mut run.emitter,
        runner: &run.runner,
        ledger: &mut process.ledger,
        adapters: &crate::engine::topology::scaffold::ScaffoldAdapters::new(),
        paths: &run.paths,
        reviews: &crate::engine::attempt::LegacyReviewPasses,
        input_policy: &crate::engine::attempt::LegacyReviewInputPolicy,
    }
    .settle_interrupted(
        &dispatched,
        crate::topology::events::AttemptNumber(1),
        AttemptOutcome::Interrupted,
    );

    assert_eq!(
        crate::workspace_manager::fixture::slept_pauses(),
        slept,
        "no wait of the residue discard's registry read slept on the calling thread"
    );
    assert_eq!(
        hooks.healed_at,
        Some(1),
        "the discard's registry read failed on the store and waited through the hooks it was \
         handed"
    );
    settled.expect("the settlement is passed once the store is healed");
    assert!(
        !admin.exists(),
        "the planted registration was met and healed"
    );
    assert!(
        !snapshot.path().exists(),
        "the discard removed the attempt's own snapshot"
    );
    assert!(
        run.fixture.manager.intents().expect("intents").is_empty(),
        "with its intent, and the scrub the task's"
    );
    assert!(
        !dispatched.worktree.exists(),
        "the task worktree is scrubbed"
    );
}

#[test]
fn a_failing_gate_rejects_the_judgement_and_its_snapshot_is_still_cleaned() {
    let mut run = Run::started("rejected");
    run.runner = crate::engine::topology::scaffold::RecordingRunner::failing_with(vec![0, 2]);
    let dispatched = run.dispatch(ALPHA, 0);
    let plan = run.attempt_plan(ALPHA, 1);
    let mut process = Process::new();

    let started = context!(run, process)
        .start(dispatched.site(), &plan)
        .expect("start");
    agent_edits(&dispatched.worktree);
    let capture = context!(run, process)
        .capture(dispatched.site())
        .expect("capture");
    let review_inputs = run.review_inputs();
    let assessed = context!(run, process)
        .assess(
            dispatched.site(),
            &plan,
            &started,
            &capture,
            &review_inputs.diff,
            crate::ir::TaskKind::Implement,
        )
        .expect("the scaffold's adapter parses its own worker output");
    let judgement = context!(run, process)
        .judge(
            dispatched.site(),
            &plan,
            Judging {
                run: &started,
                capture: &capture,
                assessed: &assessed,
            },
            &review_inputs,
            &|pass| crate::review::ReviewInvocations {
                pass: started.identities.review_pass(pass, 0),
                reask: started.identities.review_reask(pass, 0),
            },
        )
        .expect("judge");

    assert!(!judgement.gates[0].passed(), "the gate exited 2");
    assert_eq!(judgement.gates[0].code, Some(2));
    assert!(!judgement.accepted(), "a failed gate rejects the attempt");

    assert!(
        judgement.reviews.is_empty(),
        "no reviewer runs after a gate has already rejected the work"
    );
    assert!(
        run.runner
            .ran()
            .iter()
            .all(|ran| !matches!(ran.role, crate::runner::ExecutionRole::Review)),
        "and none was spawned — asserted on the runner's record, because an \
         empty `reviews` list could also mean a pass that ran and recorded \
         nothing, which is the one thing `AttemptRecord.reviews` must never be \
         ambiguous about"
    );
    assert!(
        run.fixture
            .manager
            .intents()
            .expect("intents")
            .iter()
            .all(|slot| !matches!(slot, crate::workspace_manager::Slot::Snapshot { .. })),
        "every snapshot was cleaned on completion, pass or fail"
    );
    assert!(process.balances());
}

#[test]
fn a_malformed_captured_id_is_a_git_error_naming_where_the_value_came_from() {
    let malformed = "not-an-object-id".to_owned();
    let error = captured_object_id("`git write-tree`", malformed.clone())
        .expect_err("a value that is not an object id");
    let UpstrokeError::Git { message } = &error else {
        panic!("the engine's own malformed value is a Git error, not a refusal: {error}");
    };
    assert!(
        message.contains("`git write-tree` did not yield an object id")
            && message.contains(&malformed),
        "the message names the source and the value: {message}"
    );

    let good = "0123456789abcdef0123456789abcdef01234567".to_owned();
    assert_eq!(
        captured_object_id("the recorded base commit", good.clone())
            .expect("a full hexadecimal id")
            .as_str(),
        good,
        "and a well-formed id passes through unchanged"
    );
}
