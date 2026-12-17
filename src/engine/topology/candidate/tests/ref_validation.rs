use super::*;

#[test]
fn the_candidate_refs_are_the_names_the_packet_gives() {
    let names = CandidateNames::of("01RUN", TaskKey(7), GenerationId(3));
    assert_eq!(
        names.prepared_ref.as_str(),
        "refs/upstroke/runs/01RUN/candidate-prepared/7/3"
    );
    assert_eq!(
        names.candidate_ref.as_str(),
        "refs/upstroke/runs/01RUN/candidates/7/3"
    );
    assert_eq!(
        names.prepared_ref,
        candidate_pin_ref("01RUN", TaskKey(7), GenerationId(3))
    );
    assert_eq!(
        names.candidate_ref,
        candidates_ref("01RUN", TaskKey(7), GenerationId(3))
    );

    assert_eq!(run_namespace("01RUN"), "refs/upstroke/runs/01RUN/");
    assert!(
        names
            .prepared_ref
            .as_str()
            .starts_with(&run_namespace("01RUN"))
    );
    assert!(
        !candidate_pin_ref("01RUNNER", TaskKey(7), GenerationId(3))
            .as_str()
            .starts_with(&run_namespace("01RUN")),
        "a sibling run's namespace is not a prefix of this one's"
    );
}

#[test]
fn promotion_refuses_a_commit_that_is_not_in_the_repository() {
    let fixture = Fixture::new("object-missing");
    let mut hooks = Hooks::new();
    let mut journal = fixture.journal(&hooks);

    let absent = CommitSha("0123456789abcdef0123456789abcdef01234567".to_owned());
    assert!(
        !fixture.object_present(absent.as_str()),
        "and it really is absent"
    );
    let forged = PromotingCandidate {
        candidate: CandidateRef {
            key: ALPHA,
            generation: GENERATION,
            commit_sha: absent.clone(),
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
    .expect_err("an absent object refuses");
    assert!(
        refused.to_string().contains(absent.as_str())
            && refused
                .to_string()
                .contains("not an object in this repository"),
        "{refused}"
    );
    assert!(
        fixture.run_refs().is_empty(),
        "and it refuses before creating anything: {:?}",
        fixture.run_refs()
    );
    assert_eq!(journal.count("task_candidate_created"), 0);
}

#[test]
fn promotion_refuses_a_commit_on_the_base_whose_tree_was_never_judged() {
    let fixture = Fixture::new("tree-never-judged");
    let mut hooks = Hooks::new();
    let mut journal = fixture.journal(&hooks);

    let (impostor, impostor_tree) = fixture.divergent_tree_commit(&mut hooks);
    assert_ne!(
        impostor_tree, fixture.tree_sha,
        "the fixture built the judged tree again, so there is nothing to refuse"
    );

    assert!(
        fixture
            .manager
            .object_exists(impostor.as_str())
            .expect("cat-file"),
        "the impostor is not present, so the existence check refuses it first"
    );
    assert_eq!(
        fixture
            .manager
            .commit_parent(impostor.as_str())
            .expect("rev-parse")
            .as_deref(),
        Some(fixture.base_sha.as_str()),
        "the impostor is not on the recorded base, so the parent check refuses \
         it first and the tree is never reached"
    );

    let forged = PromotingCandidate {
        candidate: CandidateRef {
            key: ALPHA,
            generation: GENERATION,
            commit_sha: impostor.clone(),
            candidate_ref: candidates_ref(RUN_ID, ALPHA, GENERATION),
        },
        prepared_ref: candidate_pin_ref(RUN_ID, ALPHA, GENERATION),
        base: fixture.base_sha.clone(),
        tree: fixture.tree_sha.clone(),
    };
    let Err(refused) = complete_promotion(
        &fixture.manager,
        &mut hooks,
        &mut journal,
        &fixture.task,
        forged,
    ) else {
        panic!(
            "recovery adopted a commit whose tree is {} where the record says {}: the \
             authoritative candidate ref would name an object nothing judged",
            impostor_tree.0, fixture.tree_sha.0
        )
    };
    assert!(
        refused.to_string().contains(impostor.as_str()),
        "the refusal must name the object it refused: {refused}"
    );

    assert_eq!(
        journal.count("task_candidate_created"),
        0,
        "a refused adoption still took a queue position"
    );
    assert!(
        fixture
            .manager
            .direct_ref_target(candidates_ref(RUN_ID, ALPHA, GENERATION).as_str())
            .expect("read the ref")
            .is_none(),
        "a refused adoption still created the authoritative candidate ref"
    );
}

#[test]
fn promotion_refuses_an_object_that_is_not_the_judged_candidate() {
    for (label, present) in [
        ("a tree, not a commit", true),
        ("a commit that is not on the base", false),
    ] {
        let fixture = Fixture::new("object-not-the-candidate");
        let mut hooks = Hooks::new();
        let mut journal = fixture.journal(&hooks);

        let impostor = if present {
            CommitSha(fixture.tree_sha.0.clone())
        } else {
            fixture.base_sha.clone()
        };
        assert!(
            fixture
                .manager
                .object_exists(impostor.as_str())
                .expect("cat-file"),
            "{label}: the impostor is present to the residue classifier, so existence alone \
             would pass"
        );

        let forged = PromotingCandidate {
            candidate: CandidateRef {
                key: ALPHA,
                generation: GENERATION,
                commit_sha: impostor.clone(),
                candidate_ref: candidates_ref(RUN_ID, ALPHA, GENERATION),
            },
            prepared_ref: candidate_pin_ref(RUN_ID, ALPHA, GENERATION),
            base: fixture.base_sha.clone(),
            tree: fixture.tree_sha.clone(),
        };
        let Err(refused) = complete_promotion(
            &fixture.manager,
            &mut hooks,
            &mut journal,
            &fixture.task,
            forged,
        ) else {
            panic!("{label}: an impostor object must refuse");
        };
        assert!(
            refused.to_string().contains(impostor.as_str()),
            "{label}: {refused}"
        );
        assert!(
            fixture.run_refs().is_empty(),
            "{label}: and it refuses before creating anything: {:?}",
            fixture.run_refs()
        );
        assert_eq!(journal.count("task_candidate_created"), 0, "{label}");
    }
}

#[test]
fn a_commit_id_that_is_not_a_full_object_id_refuses() {
    for value in ["", "abc", "HEAD", "0123456789abcdef0123456789abcdef0123456"] {
        let refusal = refuse_malformed_commit(ALPHA, GENERATION, &CommitSha(value.to_owned()))
            .expect_err("not a full hexadecimal object id");
        assert!(
            refusal.to_string().contains("full hexadecimal object id"),
            "{value:?}: {refusal}"
        );
    }
    refuse_malformed_commit(
        ALPHA,
        GENERATION,
        &CommitSha("0123456789abcdef0123456789abcdef01234567".to_owned()),
    )
    .expect("forty hexadecimal characters is an object id");
}

#[test]
fn a_pin_left_by_an_interrupted_promotion_is_pruned_by_the_closure_procedure() {
    let fixture = Fixture::new("pin-left-behind");
    let mut hooks = Hooks::new();
    let mut journal = fixture.journal(&hooks);

    let unpinned = write_candidate_commit(&fixture.manager, &mut hooks, RUN_ID, fixture.judged())
        .expect("commit-tree");
    let commit = unpinned.commit_sha().clone();
    let pinned = pin_candidate(&fixture.manager, &mut hooks, unpinned).expect("pin");
    hooks.arm_phase(
        EffectSiteId::Ref(RefSite::DeleteCandidatePin),
        HookPhase::Before,
        Injection::Error,
    );
    promote(
        &fixture.manager,
        &mut hooks,
        &mut journal,
        &fixture.task,
        pinned,
    )
    .expect_err("the prune was made to fail");

    assert_eq!(journal.count("task_candidate_created"), 1);
    assert_eq!(journal.generation_class(), Some(GenerationClass::Closed));
    let mut names: Vec<String> = fixture
        .run_refs()
        .into_iter()
        .map(|(name, _)| name)
        .collect();
    names.sort();
    assert_eq!(
        names,
        vec![
            candidate_pin_ref(RUN_ID, ALPHA, GENERATION).0,
            candidates_ref(RUN_ID, ALPHA, GENERATION).0,
        ],
        "the pin outlived the promotion"
    );
    fixture
        .manager
        .refuse_unexpected_refs(
            &run_namespace(RUN_ID),
            &expected_refs(RUN_ID, journal.fold()),
        )
        .expect("a pin the promotion has not pruned yet is not an unexpected ref");

    let recovery = recovery_for(&fixture.manager, RUN_ID, journal.fold(), ALPHA).expect("classify");
    assert!(
        !recovery.settles_interrupted && recovery.orphan_pin.is_none(),
        "a durable candidate is not an orphan and its attempt is settled: {recovery:?}"
    );
    let promoting = recovery.promotion.expect("the promotion is unfinished");
    assert_eq!(
        promoting.prepared_ref(),
        &candidate_pin_ref(RUN_ID, ALPHA, GENERATION)
    );

    let mut clean = Hooks::new();
    let queued = complete_promotion(
        &fixture.manager,
        &mut clean,
        &mut journal,
        &fixture.task,
        promoting,
    )
    .expect("the closure procedure finishes it");
    assert_eq!(queued.candidate().commit_sha, commit);
    assert_eq!(
        journal.count("task_candidate_created"),
        1,
        "and appends nothing: the generation is no longer Promoting"
    );
    assert_eq!(
        fixture.run_refs(),
        vec![(candidates_ref(RUN_ID, ALPHA, GENERATION).0, commit.0)],
        "the pin is pruned and the authoritative ref is untouched"
    );
    assert!(
        recovery_for(&fixture.manager, RUN_ID, journal.fold(), ALPHA)
            .expect("classify again")
            .is_empty()
    );
}

#[test]
fn a_symbolic_pin_refuses_on_both_the_write_and_the_read() {
    let fixture = Fixture::new("symbolic-pin");
    let mut hooks = Hooks::new();
    let journal = fixture.journal(&hooks);
    let pin = candidate_pin_ref(RUN_ID, ALPHA, GENERATION);
    git_fixtures::git_ok(
        &fixture.base,
        &["symbolic-ref", pin.as_str(), "refs/heads/main"],
    );

    let unpinned = write_candidate_commit(&fixture.manager, &mut hooks, RUN_ID, fixture.judged())
        .expect("commit-tree");
    let refused =
        pin_candidate(&fixture.manager, &mut hooks, unpinned).expect_err("a symbolic pin refuses");
    assert!(
        refused.to_string().contains("symbolic ref")
            && refused.to_string().contains("refs/heads/main"),
        "the refusal names what it found: {refused}"
    );

    let read = recovery_for(&fixture.manager, RUN_ID, journal.fold(), ALPHA)
        .expect_err("and the resume refuses to read it too");
    assert!(read.to_string().contains("symbolic ref"), "{read}");
}

#[test]
fn an_unexpected_ref_under_the_run_namespace_refuses() {
    let fixture = Fixture::new("unexpected-ref");
    let mut hooks = Hooks::new();
    let mut journal = fixture.journal(&hooks);
    let namespace = run_namespace(RUN_ID);
    let candidates = candidates_ref(RUN_ID, ALPHA, GENERATION);

    assert_eq!(
        expected_refs(RUN_ID, journal.fold()),
        vec![candidate_pin_ref(RUN_ID, ALPHA, GENERATION).0],
    );
    git_fixtures::git_ok(
        &fixture.base,
        &["update-ref", candidates.as_str(), fixture.base_sha.as_str()],
    );
    let refused = fixture
        .manager
        .refuse_unexpected_refs(&namespace, &expected_refs(RUN_ID, journal.fold()))
        .expect_err("no candidate is prepared, so no candidates ref is accounted for");
    assert!(
        refused.to_string().contains("unexpected ref")
            && refused.to_string().contains(candidates.as_str()),
        "{refused}"
    );
    git_fixtures::git_ok(&fixture.base, &["update-ref", "-d", candidates.as_str()]);

    run_to_queued(&fixture, &mut hooks, &mut journal);
    let expected = expected_refs(RUN_ID, journal.fold());
    assert!(expected.contains(&candidates.0));
    fixture
        .manager
        .refuse_unexpected_refs(&namespace, &expected)
        .expect("what promotion left is what the fold accounts for");

    let stowaway = candidates_ref(RUN_ID, ALPHA, GenerationId(9));
    git_fixtures::git_ok(
        &fixture.base,
        &["update-ref", stowaway.as_str(), fixture.base_sha.as_str()],
    );
    let refused = fixture
        .manager
        .refuse_unexpected_refs(&namespace, &expected)
        .expect_err("generation 9 does not exist");
    assert!(refused.to_string().contains(stowaway.as_str()), "{refused}");
}
