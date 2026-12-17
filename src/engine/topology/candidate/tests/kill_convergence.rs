use super::*;

#[test]
fn kill_after_commit_tree_before_pin_leaves_gc_owned_object_and_settles_interrupted() {
    let fixture = Fixture::new("kill-before-pin");
    assert!(
        fixture.unreachable_commits().is_empty(),
        "the fixture starts with no unreachable commit, so the one below is the child's"
    );

    let output = spawn_kill_child(&fixture, "before-pin");
    assert_killed(&output, "before-pin");

    let orphans = fixture.unreachable_commits();
    assert_eq!(
        orphans.len(),
        1,
        "the child wrote exactly one candidate commit and nothing referenced it: {orphans:?}"
    );
    let object = &orphans[0];
    assert!(
        fixture.object_present(object),
        "\"left to Git\" is not \"deleted\": the object is still in the store"
    );
    let body = commit_body(&fixture, object);
    assert!(
        body.contains(&format!("tree {}", fixture.tree_sha)),
        "it is the commit of the judged tree: {body}"
    );
    assert!(
        body.contains(&format!("parent {}", fixture.base_sha)),
        "parented on the base the work started from: {body}"
    );
    assert!(
        fixture.run_refs().is_empty(),
        "no pin exists: {:?}",
        fixture.run_refs()
    );

    let journal = fixture.journal(&Hooks::new());
    let recovery = recovery_for(&fixture.manager, RUN_ID, journal.fold(), ALPHA).expect("classify");
    assert!(
        recovery.settles_interrupted,
        "the attempt is unsettled, so the resume settles it interrupted: {recovery:?}"
    );
    assert_eq!(
        recovery.orphan_pin, None,
        "an unpinned object leaves nothing for the resume to reclaim"
    );
    assert_eq!(
        recovery.promotion, None,
        "and nothing durable names a candidate, so nothing is promoted"
    );
}

#[test]
fn kill_at_commit_tree_id_unread_point_leaves_gc_owned_object() {
    assert_eq!(
        SubEffectPoint::IdUnread.modes(),
        &[InjectionMode::Kill],
        "an error-return sibling to this test would need a contract the packet does not give"
    );

    let fixture = Fixture::new("kill-id-unread");
    assert!(fixture.unreachable_commits().is_empty(), "clean start");

    let output = spawn_kill_child(&fixture, "id-unread");
    assert_killed(&output, "id-unread");

    let orphans = fixture.unreachable_commits();
    assert_eq!(
        orphans.len(),
        1,
        "commit-tree writes its object by temp-file-and-rename, so the object is whole \
         even though the id was never read: {orphans:?}"
    );
    let body = commit_body(&fixture, &orphans[0]);
    assert!(
        body.contains(&format!("tree {}", fixture.tree_sha))
            && body.contains(&format!("parent {}", fixture.base_sha)),
        "{body}"
    );
    assert!(
        fixture.run_refs().is_empty(),
        "nothing names it: {:?}",
        fixture.run_refs()
    );
}

#[test]
fn orphan_candidate_pin_removed_after_kill() {
    let fixture = Fixture::new("kill-after-pin");
    let output = spawn_kill_child(&fixture, "after-pin");
    assert_killed(&output, "after-pin");

    let refs = fixture.run_refs();
    assert_eq!(refs.len(), 1, "the pin, and only the pin: {refs:?}");
    let (refname, object) = &refs[0];
    assert_eq!(
        refname,
        candidate_pin_ref(RUN_ID, ALPHA, GENERATION).as_str(),
        "the pin is at the name the sequence derives"
    );
    assert!(
        !fixture.is_unreachable(object),
        "while the pin holds it the commit is R23, not R27"
    );

    let mut hooks = Hooks::new();
    let journal = fixture.journal(&hooks);
    let recovery = recovery_for(&fixture.manager, RUN_ID, journal.fold(), ALPHA).expect("classify");
    assert!(recovery.settles_interrupted && recovery.promotion.is_none());
    let Some(pin) = recovery.orphan_pin else {
        panic!("an unsettled attempt with a pin on disk owes an orphan pin");
    };
    assert_eq!(pin.refname.as_str(), refname);
    assert_eq!(&pin.object.0, object, "the pin's *exact* recorded value");

    prune_orphan_pin(&fixture.manager, &mut hooks, pin).expect("prune the orphan");
    assert!(
        fixture.run_refs().is_empty(),
        "the pin is gone: {:?}",
        fixture.run_refs()
    );
    assert!(
        fixture.is_unreachable(object),
        "\"after which the object is again Git's\""
    );
    assert!(fixture.object_present(object), "again Git's is not deleted");
    assert!(
        hooks.observed(
            EffectSiteId::Ref(RefSite::DeleteCandidatePin),
            HookPhase::Before
        ),
        "the deletion went through its own funnel site"
    );
    journal.replay_twice_equal();
}

#[test]
fn unpinned_object_never_adopted_on_resume() {
    let fixture = Fixture::new("never-adopted");
    let mut hooks = Hooks::new();
    let journal = fixture.journal(&hooks);

    let unpinned = write_candidate_commit(&fixture.manager, &mut hooks, RUN_ID, fixture.judged())
        .expect("commit-tree");
    let object = unpinned.commit_sha().0.clone();
    drop(unpinned);

    assert!(fixture.object_present(&object));
    assert!(fixture.is_unreachable(&object));

    let recovery = recovery_for(&fixture.manager, RUN_ID, journal.fold(), ALPHA).expect("classify");
    assert_eq!(
        recovery,
        CandidateRecovery {
            promotion: None,
            orphan_pin: None,
            settles_interrupted: true,
        },
        "the recovery names no object, so no later step has one to adopt"
    );

    assert_eq!(
        expected_refs(RUN_ID, journal.fold()),
        vec![candidate_pin_ref(RUN_ID, ALPHA, GENERATION).0],
        "the pin alone, because a pin is written before anything records it"
    );
    fixture
        .manager
        .refuse_unexpected_refs(
            &run_namespace(RUN_ID),
            &expected_refs(RUN_ID, journal.fold()),
        )
        .expect("the namespace is empty, which is what it should be");

    assert!(
        fixture.object_present(&object),
        "still present after the recovery"
    );
    assert!(
        fixture.is_unreachable(&object),
        "still unreachable after the recovery: never adopted"
    );
}

#[test]
fn a_substituted_prepared_pin_refuses_and_leaves_the_evidence() {
    let fixture = Fixture::new("pin-substituted");
    let mut hooks = Hooks::new();
    let mut journal = fixture.journal(&hooks);

    let unpinned = write_candidate_commit(&fixture.manager, &mut hooks, RUN_ID, fixture.judged())
        .expect("commit-tree");
    let recorded = unpinned.commit_sha().clone();
    let pinned = pin_candidate(&fixture.manager, &mut hooks, unpinned).expect("pin");
    let promoting = append_candidate_prepared(&mut journal, pinned).expect("candidate_prepared");
    assert_eq!(journal.count("candidate_prepared"), 1);
    assert_eq!(journal.count("task_candidate_created"), 0);

    let impostor = fixture.sibling_commit(&mut hooks);
    assert_ne!(impostor, recorded);
    let names = CandidateNames::of(RUN_ID, ALPHA, GENERATION);
    git_fixtures::git_ok(
        &fixture.base,
        &["update-ref", names.prepared_ref.as_str(), impostor.as_str()],
    );

    let refused = recovery_for(&fixture.manager, RUN_ID, journal.fold(), ALPHA)
        .expect_err("a pin that is not the recorded commit is a substitution");

    let text = refused.to_string();
    assert!(
        text.contains(impostor.as_str()) && text.contains(recorded.as_str()),
        "the refusal must name what the pin points at and what the record says: {text}"
    );

    assert_eq!(
        fixture
            .manager
            .direct_ref_target(names.prepared_ref.as_str())
            .expect("read the pin")
            .as_deref(),
        Some(impostor.as_str()),
        "the refusal removed or moved the pin, which is the evidence"
    );
    assert!(
        fixture
            .manager
            .direct_ref_target(names.candidate_ref.as_str())
            .expect("read the candidates ref")
            .is_none(),
        "a refused promotion created the authoritative candidate ref"
    );
    assert_eq!(journal.count("task_candidate_created"), 0);

    let referenced = create_candidates_ref(&fixture.manager, &mut hooks, promoting)
        .expect("the recorded commit still verifies");
    let created =
        append_candidate_created(&mut journal, referenced).expect("task_candidate_created");
    let refused = reclaim_after_creation(&fixture.manager, &mut hooks, &fixture.task, created)
        .expect_err("the prune compares against the recorded commit");
    assert!(
        refused.to_string().contains(impostor.as_str()),
        "the prune's refusal must name the substituted target: {refused}"
    );
    assert_eq!(
        fixture
            .manager
            .direct_ref_target(names.prepared_ref.as_str())
            .expect("read the pin")
            .as_deref(),
        Some(impostor.as_str()),
        "the prune deleted the substituted pin, which is the evidence"
    );
}

#[test]
fn kill_after_candidate_prepared_appends_candidate_created_once() {
    let fixture = Fixture::new("kill-after-prepared");
    let output = spawn_kill_child(&fixture, "after-prepared");
    assert_killed(&output, "after-prepared");

    let mut hooks = Hooks::new();
    let mut journal = Journal::resume(&fixture.private, &hooks);
    assert_eq!(journal.count("candidate_prepared"), 1);
    assert_eq!(journal.count("task_candidate_created"), 0);
    assert_eq!(journal.generation_class(), Some(GenerationClass::Promoting));
    let refs = fixture.run_refs();
    assert_eq!(
        refs.iter()
            .map(|(name, _)| name.clone())
            .collect::<Vec<_>>(),
        vec![candidate_pin_ref(RUN_ID, ALPHA, GENERATION).0],
        "the pin, and no candidates ref"
    );

    let recovery = recovery_for(&fixture.manager, RUN_ID, journal.fold(), ALPHA).expect("classify");
    assert!(!recovery.settles_interrupted && recovery.orphan_pin.is_none());
    let Some(promoting) = recovery.promotion else {
        panic!("a durable candidate_prepared is an unfinished promotion");
    };
    assert_eq!(
        promoting.tree, fixture.tree_sha,
        "the recovered promotion carries {} where `candidate_prepared` recorded \
         {}, so adoption would verify against the wrong number and a divergent \
         tree would pass",
        promoting.tree.0, fixture.tree_sha.0
    );
    let commit = promoting.candidate().commit_sha.clone();
    complete_promotion(
        &fixture.manager,
        &mut hooks,
        &mut journal,
        &fixture.task,
        promoting,
    )
    .expect("the closure procedure finishes it");
    assert_eq!(journal.count("task_candidate_created"), 1);

    assert!(
        recovery_for(&fixture.manager, RUN_ID, journal.fold(), ALPHA)
            .expect("classify again")
            .is_empty(),
        "a completed promotion — queue position appended, pin pruned — owes nothing"
    );
    let again = PromotingCandidate {
        candidate: CandidateRef {
            key: ALPHA,
            generation: GENERATION,
            commit_sha: commit.clone(),
            candidate_ref: candidates_ref(RUN_ID, ALPHA, GENERATION),
        },
        prepared_ref: candidate_pin_ref(RUN_ID, ALPHA, GENERATION),
        base: fixture.base_sha.clone(),
        tree: fixture.tree_sha.clone(),
    };
    complete_promotion(
        &fixture.manager,
        &mut hooks,
        &mut journal,
        &fixture.task,
        again,
    )
    .expect("idempotent");
    assert_eq!(
        journal.count("task_candidate_created"),
        1,
        "twice through the closure procedure is still one queue position"
    );
    assert_eq!(
        fixture.run_refs(),
        vec![(
            candidates_ref(RUN_ID, ALPHA, GENERATION).0,
            commit.0.clone()
        )],
        "the candidates ref alone, at the recorded commit"
    );

    let sibling = fixture.sibling_commit(&mut hooks);
    assert_ne!(sibling, commit, "a different commit on the same base");
    let forged = PromotingCandidate {
        candidate: CandidateRef {
            key: ALPHA,
            generation: GENERATION,
            commit_sha: sibling,
            candidate_ref: candidates_ref(RUN_ID, ALPHA, GENERATION),
        },
        prepared_ref: candidate_pin_ref(RUN_ID, ALPHA, GENERATION),
        base: fixture.base_sha.clone(),
        tree: fixture.tree_sha.clone(),
    };
    let refused = complete_promotion(
        &fixture.manager,
        &mut hooks,
        &mut journal,
        &fixture.task,
        forged,
    )
    .expect_err("a candidates ref at another SHA refuses");
    assert!(
        refused.to_string().contains("is present at") && refused.to_string().contains(&commit.0),
        "the refusal names the ref's actual value: {refused}"
    );
    journal.replay_twice_equal();
}
