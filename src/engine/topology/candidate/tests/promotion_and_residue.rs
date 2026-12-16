use super::*;

#[test]
fn pin_pruned_after_promotion() {
    let fixture = Fixture::new("pin-pruned");
    let mut hooks = Hooks::new();
    let mut journal = fixture.journal(&hooks);
    let commit = run_to_queued(&fixture, &mut hooks, &mut journal);

    assert_eq!(
        hooks.trace.order(&[
            EffectSiteId::Object(ObjectSite::CandidateCommitTree),
            EffectSiteId::Ref(RefSite::PinCandidatePrepared),
            EffectSiteId::Event(EventSite::Append),
            EffectSiteId::Ref(RefSite::CreateCandidates),
            EffectSiteId::Ref(RefSite::DeleteCandidatePin),
            EffectSiteId::Worktree(WorktreeSite::Remove),
        ]),
        vec![
            "Object.CandidateCommitTree".to_owned(),
            "Ref.PinCandidatePrepared".to_owned(),
            "Event.Append".to_owned(),
            "Ref.CreateCandidates".to_owned(),
            "Event.Append".to_owned(),
            "Ref.DeleteCandidatePin".to_owned(),
            "Worktree.Remove".to_owned(),
        ],
        "O28 to O31, as one observed order — three appends, because \
         `candidate_prepared` is the sole successful settlement"
    );

    assert_eq!(
        fixture.run_refs(),
        vec![(
            candidates_ref(RUN_ID, ALPHA, GENERATION).0,
            commit.0.clone()
        )],
        "the pin is pruned and the candidates ref is not"
    );
    assert!(
        !fixture.is_unreachable(&commit.0),
        "the candidates ref (R11) is what accounts for the commit now"
    );

    assert!(
        !hooks.observed(
            EffectSiteId::Ref(RefSite::DeleteCandidatesRef),
            HookPhase::Before
        ),
        "promotion pruned the authoritative ref"
    );
    assert_eq!(
        expected_refs(RUN_ID, journal.fold()),
        vec![
            candidates_ref(RUN_ID, ALPHA, GENERATION).0,
            candidate_pin_ref(RUN_ID, ALPHA, GENERATION).0,
        ],
        "a prepared candidate accounts for both names, whether or not either is on disk"
    );
    fixture
        .manager
        .refuse_unexpected_refs(
            &run_namespace(RUN_ID),
            &expected_refs(RUN_ID, journal.fold()),
        )
        .expect("the namespace carries exactly what the fold accounts for");
}

#[test]
fn promoting_completed_at_run_end() {
    let fixture = Fixture::new("promoting-at-run-end");
    let mut hooks = Hooks::new();
    let mut journal = fixture.journal(&hooks);

    let unpinned = write_candidate_commit(&fixture.manager, &mut hooks, RUN_ID, fixture.judged())
        .expect("commit-tree");
    let pinned = pin_candidate(&fixture.manager, &mut hooks, unpinned).expect("pin");
    let promoting = append_candidate_prepared(&mut journal, pinned).expect("candidate_prepared");

    assert_eq!(journal.generation_class(), Some(GenerationClass::Promoting));
    assert_eq!(
        journal.fold().derived_outcome(),
        crate::topology::events::DerivedOutcome::NotEnding,
        "a Promoting generation blocks the run from ending"
    );
    let refused = journal
        .emit(TopologyEventBody::RunFinished {
            data: crate::topology::events::RunFinished4 {
                outcome: crate::events::RunOutcome::Complete,
                halted_at: None,
                merged: 0,
                parked: 0,
            },
        })
        .expect_err("run_finished before the promotion");
    assert!(
        refused.to_string().contains("not ending"),
        "the fold refuses it for the reason ST-17 gives: {refused}"
    );

    let Some(promoting_again) = recovery_for(&fixture.manager, RUN_ID, journal.fold(), ALPHA)
        .expect("classify")
        .promotion
    else {
        panic!("a Promoting generation owes a promotion");
    };
    assert_eq!(
        promoting_again.candidate(),
        promoting.candidate(),
        "the closure procedure recovers the same candidate the live path holds"
    );
    complete_promotion(
        &fixture.manager,
        &mut hooks,
        &mut journal,
        &fixture.task,
        promoting,
    )
    .expect("promote at run end");

    assert_eq!(
        journal.generation_class(),
        Some(GenerationClass::Closed),
        "Promoting ends with `task_candidate_created`"
    );
    assert!(
        journal
            .fold()
            .task(ALPHA)
            .expect("alpha")
            .generations
            .iter()
            .all(|generation| generation.class != GenerationClass::Promoting),
        "no generation is left promoting"
    );
    assert_eq!(
        journal
            .fold()
            .queue()
            .expect("started")
            .entries()
            .iter()
            .map(|entry| entry.candidate.commit_sha.clone())
            .collect::<Vec<_>>(),
        vec![promoting_again.candidate().commit_sha.clone()],
        "and it holds its queue position"
    );
}

#[test]
fn worktree_removal_idempotent_after_candidate_created() {
    let fixture = Fixture::new("scrub-idempotent");
    let mut hooks = Hooks::new();
    let mut journal = fixture.journal(&hooks);
    let path = fixture.manager.slot_path(&fixture.task);
    assert!(
        path.is_dir(),
        "the task worktree exists before the promotion"
    );

    run_to_queued(&fixture, &mut hooks, &mut journal);

    assert_eq!(journal.count("task_candidate_created"), 1);
    assert!(!path.exists(), "the worktree is scrubbed");
    assert!(
        !fixture.manager.intent_path(&fixture.task).exists(),
        "and its intent leaves with it"
    );
    assert!(
        !fixture.task_admin_dir().exists(),
        "and the row Git registered for it"
    );

    let order = hooks.trace.order(&[
        EffectSiteId::Event(EventSite::Append),
        EffectSiteId::Worktree(WorktreeSite::Remove),
    ]);
    assert_eq!(
        order.last().map(String::as_str),
        Some("Worktree.Remove"),
        "the scrub is after every append of the sequence: {order:?}"
    );

    for round in 1..=2 {
        fixture
            .manager
            .remove_worktree(hooks.effects(), &fixture.task)
            .unwrap_or_else(|error| panic!("round {round}: {error}"));
        fixture
            .manager
            .remove_intent(hooks.effects(), &fixture.task)
            .unwrap_or_else(|error| panic!("round {round}: {error}"));
        assert!(!path.exists(), "round {round}");
    }

    let escaping = Slot::Task {
        key: "../../escape".to_owned(),
        generation: GENERATION.0,
    };
    let refused = fixture
        .manager
        .remove_worktree(hooks.effects(), &escaping)
        .expect_err("a slot whose name leaves the execution root refuses");
    assert!(
        refused.to_string().contains("escape"),
        "the refusal names what it refused: {refused}"
    );
}

#[test]
fn worktree_removal_succeeds_with_index_lock_present() {
    let fixture = Fixture::new("scrub-index-lock");
    let admin = fixture.task_admin_dir();
    let lock = admin.join("index.lock");
    assert!(admin.is_dir(), "the worktree's row: {}", admin.display());

    git_fixtures::git_ok(
        &fixture.base,
        &[
            "config",
            "--file",
            &lock.to_string_lossy(),
            "upstroke.residue",
            "interrupted",
        ],
    );
    assert!(lock.is_file(), "the lock is planted");

    let worktree = fixture.manager.slot_path(&fixture.task);
    let blocked = git_fixtures::git(&worktree, &["add", "-A"]);
    assert_ne!(
        blocked.code,
        Some(0),
        "an index.lock that blocks nothing would make this test vacuous"
    );
    assert!(
        blocked.stderr.contains("index.lock"),
        "and it is the lock that blocked it: {}",
        blocked.stderr
    );

    let mut hooks = Hooks::new();
    fixture
        .manager
        .remove_worktree(hooks.effects(), &fixture.task)
        .expect("forced removal reclaims through administrative residue");

    assert!(!worktree.exists(), "the checkout is gone");
    assert!(
        !admin.exists(),
        "the row is gone, and the residue left with it: {}",
        admin.display()
    );
    assert!(!lock.exists(), "including the lock itself");
    assert!(
        !git_fixtures::git_ok(&fixture.base, &["worktree", "list", "--porcelain"])
            .contains("kalpha-g0"),
        "and Git no longer lists it"
    );
}

#[test]
fn snapshot_residue_reclaimed() {
    let fixture = Fixture::new("snapshot-residue");
    let mut hooks = Hooks::new();
    let input = SnapshotInput::Tree {
        tree: ObjectId::new(fixture.tree_sha.0.clone()).expect("the judged tree is an object id"),
        parent: ObjectId::new(fixture.base_sha.0.clone()).expect("the base is an object id"),
    };

    let gates = fixture
        .manager
        .add_snapshot(hooks.effects(), &SnapshotName::gates(0, 0, 1), &input)
        .expect("the gate snapshot");
    let review = fixture
        .manager
        .add_snapshot(hooks.effects(), &SnapshotName::review(0, 0, 1, 0), &input)
        .expect("the reviewer's snapshot");
    let ephemeral = gates.ephemeral().expect("a tree input commits");
    assert_eq!(
        ephemeral,
        review.ephemeral().expect("and so does the other"),
        "the same tree on the same parent is the same commit"
    );
    assert!(
        !fixture.is_unreachable(ephemeral.as_str()),
        "while a snapshot has it checked out it is R24, not R27"
    );

    fixture
        .manager
        .remove_snapshot(hooks.effects(), &gates)
        .expect("prune the gate snapshot");
    assert!(!gates.path().exists());
    assert!(!fixture.manager.intent_path(gates.slot()).exists());

    let reclaimed = fixture
        .manager
        .reclaim_intents(hooks.effects())
        .expect("reclaim");
    assert!(
        reclaimed.slots.contains(review.slot()),
        "the reviewer's snapshot is reclaimed as residue: {reclaimed:?}"
    );
    assert!(!review.path().exists(), "its worktree is gone");
    assert!(
        !fixture.manager.intent_path(review.slot()).exists(),
        "and so is its intent"
    );

    assert!(
        fixture.is_unreachable(ephemeral.as_str()),
        "the ephemeral snapshot commit returns to R27"
    );
    assert!(
        fixture.object_present(ephemeral.as_str()),
        "returned to R27, not deleted"
    );
    assert!(
        hooks.observed(
            EffectSiteId::Snapshot(SnapshotSite::Remove),
            HookPhase::Before
        ) && hooks.observed(
            EffectSiteId::Snapshot(SnapshotSite::RemoveIntent),
            HookPhase::Before
        ),
        "both snapshot removal sites ran through their funnels"
    );
}
