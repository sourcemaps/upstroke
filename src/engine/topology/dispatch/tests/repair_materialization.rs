use super::*;

#[test]
fn a_repair_dispatch_records_what_its_materialization_observed() {
    use crate::topology::events::Materialization;

    let mut run = Run::started("materialization-kinds");
    let source = protected_candidate(&mut run);
    let repair = run.spawn_repair(ALPHA);
    let head = run.fixture.head.clone();
    let side = run.fixture.side.clone();
    let conflicting = run.commit_with(&head, "c.txt", "not the side's content\n", "c-other");

    let clean = dispatch_repair(&mut run, repair, 0, &head, &source);
    assert_eq!(
        clean.materialized,
        Some(Materialization::Clean),
        "the candidate's change applies onto a head that lacks it"
    );
    assert_eq!(unmerged_entries(&clean.worktree), 0);
    assert!(
        !index_is_clean(&clean.worktree),
        "and the repair index carries the applied change"
    );
    assert_checkout_is(
        &clean.worktree,
        &expected_checkout(&run, &head, &side, &["c.txt"]),
        "Clean",
    );
    close_at_run_end(
        &run.fixture.manager,
        &mut run.hooks,
        &mut run.emitter,
        &clean,
        OUTCOME,
    )
    .expect("close the clean generation");

    let empty = dispatch_repair(&mut run, repair, 1, &side, &source);
    assert_eq!(
        empty.materialized,
        Some(Materialization::Empty),
        "the candidate's change is already present on its own commit"
    );
    assert_eq!(unmerged_entries(&empty.worktree), 0);
    assert!(
        index_is_clean(&empty.worktree),
        "an already-present change stages nothing: `repairs.empty_source` proceeds as an \
         ordinary attempt whose empty diff then fails under the existing rule"
    );
    close_at_run_end(
        &run.fixture.manager,
        &mut run.hooks,
        &mut run.emitter,
        &empty,
        OUTCOME,
    )
    .expect("close the empty generation");

    let conflict = dispatch_repair(&mut run, repair, 2, &conflicting, &source);
    assert_eq!(
        conflict.materialized,
        Some(Materialization::Conflict),
        "a head that already carries another `c.txt` conflicts with the candidate's"
    );
    assert!(
        unmerged_entries(&conflict.worktree) >= 2,
        "the conflict is left in the index for the worker to resolve"
    );
    assert!(
        std::fs::read_to_string(conflict.worktree.join("c.txt"))
            .expect("the conflicted file")
            .contains("<<<<<<< "),
        "and in the working tree, with its markers"
    );

    let started: Vec<Option<Materialization>> = run
        .emitter
        .durable_events()
        .iter()
        .filter_map(|event| match &event.body {
            crate::topology::events::TopologyEventBody::TaskDispatched { data }
                if data.key == repair =>
            {
                Some(
                    data.source_candidate
                        .as_ref()
                        .map(|_| Materialization::Retained),
                )
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        started.len(),
        3,
        "three dispatches, each recording its source candidate"
    );
    assert_eq!(
        run.emitter
            .durable_events()
            .iter()
            .filter(|event| matches!(
                &event.body,
                crate::topology::events::TopologyEventBody::GenerationClosed { data }
                    if data.lease == crate::topology::events::LeaseDisposition::LineageHeld
            ))
            .count(),
        2,
        "each closed repair generation recorded `LineageHeld`"
    );
    run.replay_twice_equal();
}

#[test]
fn repair_materialization_synthetic_residue_recreated_after_forced_removal() {
    let elements = MATERIALIZE.residue_elements();
    assert_eq!(
        elements.len(),
        4,
        "Object.RepairMaterialize registers four elements and this test constructs each: \
         {elements:?}"
    );
    for element in elements {
        synthetic_materialization_residue_element(*element);
    }
}

/// One registered element of `Object.RepairMaterialize`'s residue class,
/// constructed **alone** in a repository of its own, classified, and recovered
/// by the tabled action.
///
/// **A repository per element**, which is the shape
/// `synthetic_git_add_residue_unreferenced_objects_and_index_lock_then_forced_scrub_converges`
/// arrived at for `Object.CandidateStage`, for the same reason and with the
/// same measurement behind it. Two of these four live in the **shared** object
/// store and are permanent until Git prunes them — that is R27, and it is
/// asserted below — so constructing them in sequence in one repository leaves
/// each later element's slot carrying the earlier one's. This site records no
/// published object, so [`ResidueElement::UnreferencedObject`] is observed
/// whenever the store holds *any* unreachable object at all; measured on the
/// shared-store form of this test, the orphan planted for the first element
/// was still there supplying the `Internal` that the second element's
/// assertion read.
///
/// So the reading is made **twice**: once before the element is constructed,
/// where nothing the site registers may be observed and the class must be
/// `None`, and once after, where this element and nothing else must be
/// observed. The pair is what makes the `Internal` between them this
/// element's own.
fn synthetic_materialization_residue_element(element: ResidueElement) {
    use crate::topology::effects::ObjectResidue;
    use crate::workspace_manager::{
        ResidueTarget, classify_object_residue, element_breaks_quiescence, object_directory,
        observed_residue_elements, temporary_object_files, unreachable_objects,
    };

    let mut run = Run::started("synthetic-materialization");
    let source = protected_candidate(&mut run);
    let repair = run.spawn_repair(ALPHA);
    let head = run.fixture.head.clone();
    let dispatched = dispatch_repair(&mut run, repair, 0, &head, &source);
    let open = dispatched.open_generation();
    let worktree = dispatched.worktree.clone();

    let control_slot = task_slot(BETA, crate::topology::events::GenerationId(0));
    run.fixture
        .manager
        .write_intent(run.hooks.effects(), &control_slot)
        .expect("control intent");
    let control = run
        .fixture
        .manager
        .add_worktree(run.hooks.effects(), &control_slot, &head)
        .expect("control worktree");
    materialize_repair(
        &run.fixture.manager,
        &mut run.hooks,
        &OpenGeneration {
            key: BETA,
            generation: crate::topology::events::GenerationId(0),
            base: dispatched.base.clone(),
            slot: control_slot,
            source: Some(source.clone()),
        },
    )
    .expect("control materialize");
    let expected_tree = git(&control, &["write-tree"]);
    let expected_files = expected_checkout(&run, &head, &source.commit_sha.0, &["c.txt"]);
    assert_checkout_is(&control, &expected_files, "control");

    // A fresh worktree at the base to plant into: the forced removal and the
    // add, which is what the tabled recovery does after a failed verification
    // (the intent the dispatch wrote is still there).
    run.fixture
        .manager
        .remove_worktree(run.hooks.effects(), &open.slot)
        .expect("forced removal");
    run.fixture
        .manager
        .add_worktree(run.hooks.effects(), &open.slot, &open.base.0)
        .expect("a fresh worktree at the base");

    let target = ResidueTarget::new(&run.fixture.base).at(&worktree);
    assert_eq!(
        observed_residue_elements(MATERIALIZE, &target).expect("observed"),
        Vec::new(),
        "{element:?}: the worktree is quiescent and the store holds nothing this site \
         registers before the element is constructed, so what the assertions below read is \
         this element alone"
    );
    assert_eq!(
        classify_object_residue(MATERIALIZE, &target).expect("classified"),
        ObjectResidue::None,
        "{element:?}: and the class before the element is constructed is `None`"
    );

    let dir = git_dir(&worktree);
    let mut planted_object = None;
    let mut planted_temporary = None;
    match element {
        ResidueElement::UnreferencedObject => {
            let orphan = run.fixture.root.join(format!("orphan-{element:?}"));
            write_file(
                &orphan,
                b"an object a killed pick wrote and never published\n",
            );
            let id = git(
                &worktree,
                &["hash-object", "-w", orphan.to_str().expect("utf-8")],
            );
            assert!(
                unreachable_objects(&run.fixture.base)
                    .expect("fsck")
                    .contains(&id),
                "the planted object must really be unreachable"
            );
            planted_object = Some(id);
        }
        ResidueElement::TemporaryObjectFile => {
            // **Where the materialization's own write leaves it.** A loose
            // object's temporary file is created in the fan-out directory the
            // object's final name will live in: measured with
            // `strace -f -e trace=openat,link`, `hash-object -w` opens
            // `objects/01/tmp_obj_z86GbB` and links it to
            // `objects/01/74d67c…`, and `write-tree` opens
            // `objects/bf/tmp_obj_GgXRvX`; a real `SIGKILL` requested at half
            // of a separately measured 3.878 s loose-object write left
            // `objects/b7/tmp_obj_ybqfZf`. Git does write at the object root
            // as well — a streamed object above `core.bigFileThreshold`, its
            // fan-out unknown until the stream ends — which is why the scan
            // keeps its root arm; `temporary_object_files` carries that trace.
            //
            // This test used to construct its stand-in at the object root
            // instead — the one place the scan looked, and not where a
            // cherry-pick's writes go — so it exercised the arm the scan
            // already had rather than the element, and stayed green while
            // `temporary_object_files` could not see the file the killed
            // materialization leaves (`G4-TEMP-OBJECT-FANOUT-UNSCANNED`). It
            // is planted in a fan-out directory the store already holds,
            // beside real objects, as the trace shows.
            let objects = object_directory(&worktree).expect("the object directory");
            let planted = fan_out_directory(&objects).join("tmp_obj_repair");
            write_file(&planted, b"half an object\n");
            assert!(
                temporary_object_files(&worktree).expect("temp files"),
                "Git's temporary object file, where Git leaves it: {}",
                planted.display()
            );
            planted_temporary = Some(planted);
        }
        ResidueElement::IndexLock => write_file(&dir.join("index.lock"), b""),
        ResidueElement::CherryPickHead => {
            write_file(
                &dir.join("CHERRY_PICK_HEAD"),
                format!("{}\n", source.commit_sha).as_bytes(),
            );
        }
        other => panic!("`{other:?}` is not registered for Object.RepairMaterialize"),
    }

    assert_eq!(
        observed_residue_elements(MATERIALIZE, &target).expect("observed"),
        vec![element],
        "{element:?}: constructing it makes it, and nothing else the site registers, observed"
    );
    assert_eq!(
        classify_object_residue(MATERIALIZE, &target).expect("classified"),
        ObjectResidue::Internal,
        "{element:?}: objects written with the reference unpublished is the Internal class"
    );

    let mark = run.mark();
    let resumed = resume_open_no_attempt(&run.fixture.manager, &mut run.hooks, &open)
        .expect("the tabled recovery converges");
    assert_eq!(
        matches!(resumed.reuse, Reuse::Recreated { .. }),
        element_breaks_quiescence(element),
        "{element:?}: administrative residue is recreated with force, and residue that lives \
         only in the shared object store is not what `Worktree.Verify` refuses on"
    );
    assert_eq!(
        resumed.materialized,
        Some(crate::topology::events::Materialization::Clean),
        "{element:?}: the materialization is reproduced deterministically"
    );
    assert_eq!(
        run.count_after(mark, MATERIALIZE, HookPhase::After),
        1,
        "{element:?}: exactly one cherry-pick reproduces it"
    );
    assert_eq!(
        git(&worktree, &["write-tree"]),
        expected_tree,
        "{element:?}: and it is the tree an uninterrupted materialization produces"
    );
    assert_checkout_is(&worktree, &expected_files, &format!("{element:?}"));
    assert!(
        classify_object_residue(MATERIALIZE, &target).expect("classified") == ObjectResidue::After,
        "{element:?}: after the recovery the index references the merge objects"
    );

    // R27: what the interrupted materialization left in the shared object
    // store is Git's, and neither recovery — reuse or forced recreation —
    // deletes it. Git prunes both of these itself; the engine may not.
    if let Some(id) = &planted_object {
        assert!(
            crate::workspace_manager::fixture::git_out(&run.fixture.base, &["cat-file", "-e", id])
                .status
                .success(),
            "R27: an object an interrupted materialization wrote is Git's, never deleted"
        );
    }
    if let Some(planted) = &planted_temporary {
        assert!(
            planted.exists(),
            "R27: Git prunes its own temporary object files; the recovery does not"
        );
    }
}

/// R27 across a **forced recreation**: what an interrupted materialization
/// left in the shared object store is Git's, and removing and re-adding the
/// worktree does not delete it.
///
/// **Why this is its own test.** [`synthetic_materialization_residue_element`]
/// constructs each element alone, which is what `command_internal_sub_effects`
/// requires — and that isolation puts the two object-store elements in exactly
/// the runs whose recovery *reuses* the worktree, so none of them exercises
/// preservation across a recreation. The shared-store form of that test used
/// to cover this by accident: the orphan it planted for `UnreferencedObject`
/// survived into the `IndexLock` and `CherryPickHead` iterations, which do
/// recreate, and its closing assertion read it there. Isolating the elements
/// removed that cover along with the contamination.
///
/// Found by #258's regression review, which injected `git prune --expire=now`
/// into the forced-recreation branch and watched the shared-store test die at
/// its R27 assertion while the isolated one accepted the mutation.
///
/// So this constructs the object-store residue **and** the administrative
/// residue that makes `Worktree.Verify` fail, asserts the recovery really did
/// recreate, and asserts both object-store elements are still there
/// afterwards. It asserts nothing about which element classified the worktree
/// — that is the isolated test's job, and mixing the two is what made the
/// per-element evidence vacuous in the first place.
#[test]
fn a_forced_recreation_preserves_the_object_store_residue_it_recovers_over() {
    use crate::workspace_manager::{object_directory, temporary_object_files, unreachable_objects};

    let mut run = Run::started("recreation-preserves-r27");
    let source = protected_candidate(&mut run);
    let repair = run.spawn_repair(ALPHA);
    let head = run.fixture.head.clone();
    let dispatched = dispatch_repair(&mut run, repair, 0, &head, &source);
    let open = dispatched.open_generation();
    let worktree = dispatched.worktree.clone();

    run.fixture
        .manager
        .remove_worktree(run.hooks.effects(), &open.slot)
        .expect("forced removal");
    run.fixture
        .manager
        .add_worktree(run.hooks.effects(), &open.slot, &open.base.0)
        .expect("a fresh worktree at the base");

    // R27's two, both in the shared object store.
    let orphan = run.fixture.root.join("orphan-across-recreation");
    write_file(
        &orphan,
        b"an object a killed pick wrote and never published\n",
    );
    let planted_object = git(
        &worktree,
        &["hash-object", "-w", orphan.to_str().expect("utf-8")],
    );
    assert!(
        unreachable_objects(&run.fixture.base)
            .expect("fsck")
            .contains(&planted_object),
        "the planted object must really be unreachable"
    );
    let objects = object_directory(&worktree).expect("the object directory");
    let planted_temporary = fan_out_directory(&objects).join("tmp_obj_repair");
    write_file(&planted_temporary, b"half an object\n");
    assert!(
        temporary_object_files(&worktree).expect("temp files"),
        "Git's temporary object file, where Git leaves it"
    );

    // And the administrative residue that makes `Worktree.Verify` fail, so the
    // tabled recovery is a forced removal and re-add rather than a reuse.
    write_file(&git_dir(&worktree).join("index.lock"), b"");

    let resumed = resume_open_no_attempt(&run.fixture.manager, &mut run.hooks, &open)
        .expect("the tabled recovery converges");
    assert!(
        matches!(resumed.reuse, Reuse::Recreated { .. }),
        "the administrative residue must have forced a recreation, or this test proves nothing \
         about one: {:?}",
        resumed.reuse
    );
    assert_eq!(
        resumed.materialized,
        Some(crate::topology::events::Materialization::Clean),
        "the materialization is reproduced deterministically"
    );

    assert!(
        crate::workspace_manager::fixture::git_out(
            &run.fixture.base,
            &["cat-file", "-e", &planted_object]
        )
        .status
        .success(),
        "R27: an object an interrupted materialization wrote is Git's; a forced recreation of \
         the worktree does not delete it"
    );
    assert!(
        planted_temporary.exists(),
        "R27: Git prunes its own temporary object files; a forced recreation does not"
    );
}

/// PR #249's crash review, finding 1: a coordinator dies after the pick
/// completed and its state files were cleared, before `attempt_started`.
/// Recovery (g) reuses the worktree (HEAD at the base, quiescent) and the
/// continuation materializes again. The second pick must land on the base's
/// tree, not on the index the first pick already changed: a cherry-pick is a
/// three-way merge, and onto an index that already holds its result it can
/// apply its hunks a second time. Each token below is one line of the file;
/// the reviewer's witness duplicated the `c` on every resume.
#[test]
fn a_continuation_after_a_completed_pick_hands_the_worker_the_tree_one_pick_produces() {
    use crate::topology::events::Materialization;

    let mut run = Run::started("continuation-preserves-tree");
    let seed = run.fixture.seed.clone();
    let parent = run.commit_with(&seed, "a.txt", "a\na\nd\nd\nc\nb\nc\na\n", "witness-parent");
    let source_commit = run.commit_with(
        &parent,
        "a.txt",
        "a\na\nd\nd\nc\nc\nb\nx\nc\na\n",
        "witness-source",
    );
    let base = run.commit_with(&parent, "a.txt", "a\na\ny\nc\nb\nc\na\n", "witness-base");
    let source = run.protect_candidate(&source_commit);
    let repair = run.spawn_repair(ALPHA);
    let dispatched = dispatch_repair(&mut run, repair, 0, &base, &source);
    assert_eq!(dispatched.materialized, Some(Materialization::Clean));
    // The merge of the source's change onto the base, worked out by hand:
    // the hunk `c b` -> `c c b x` applied at the base's `y c b c a`.
    const ONE_PICK: &str = "a\na\ny\nc\nc\nb\nx\nc\na\n";
    assert_eq!(
        git(&dispatched.worktree, &["show", ":a.txt"]),
        ONE_PICK.trim_end(),
        "one pick produces the merged file in the index"
    );
    assert_eq!(
        std::fs::read_to_string(dispatched.worktree.join("a.txt")).expect("a.txt"),
        ONE_PICK,
        "and in the working tree the worker reads"
    );

    let open = dispatched.open_generation();
    for resume in 1..=2 {
        let recovered = verify_or_recreate(
            &run.fixture.manager,
            &mut run.hooks,
            &open,
            &open.quiescence(),
        )
        .expect("(g) verifies the completed pick's worktree at its base");
        assert_eq!(
            recovered,
            Reuse::Verified,
            "resume {resume}: a completed pick is quiescent at its base and is reused"
        );
        let continued = resume_open_no_attempt(&run.fixture.manager, &mut run.hooks, &open)
            .expect("the continuation materializes again");
        assert_eq!(continued.reuse, Reuse::Verified, "resume {resume}");
        assert_eq!(
            continued.materialized,
            Some(Materialization::Clean),
            "resume {resume}"
        );
        assert_eq!(
            git(&dispatched.worktree, &["show", ":a.txt"]),
            ONE_PICK.trim_end(),
            "resume {resume}: a crash after the pick, before attempt_started, must not change \
             the repair's input — the index"
        );
        assert_eq!(
            std::fs::read_to_string(dispatched.worktree.join("a.txt")).expect("a.txt"),
            ONE_PICK,
            "resume {resume}: nor the working tree"
        );
        assert!(
            crate::workspace_manager::fixture::git_out(
                &dispatched.worktree,
                &["diff-files", "--quiet"]
            )
            .status
            .success(),
            "resume {resume}: the working tree matches the index"
        );
    }
    run.replay_twice_equal();
}

#[test]
fn repair_materialization_objects_released_to_git_on_scrub() {
    use crate::workspace_manager::unreachable_objects;

    let mut run = Run::started("materialization-objects");
    let seed = run.fixture.seed.clone();
    let candidate_commit = run.commit_with(
        &seed,
        "a.txt",
        "one\ntwo, from the candidate\n",
        "candidate-appends",
    );
    let repair_base = run.commit_with(&seed, "a.txt", "zero, merged first\none\n", "base-prepends");
    let source = run.protect_candidate(&candidate_commit);
    let repair = run.spawn_repair(ALPHA);

    let dispatched = dispatch_repair(&mut run, repair, 0, &repair_base, &source);
    assert_eq!(
        dispatched.materialized,
        Some(crate::topology::events::Materialization::Clean),
        "two edits to different lines merge cleanly"
    );
    let merged_blob = git(&dispatched.worktree, &["rev-parse", ":a.txt"]);
    assert_eq!(
        git(&dispatched.worktree, &["cat-file", "-p", &merged_blob]),
        "zero, merged first\none\ntwo, from the candidate",
        "the merge produced a blob neither side had"
    );
    let candidate_blob = git(
        &run.fixture.base,
        &["rev-parse", &format!("{candidate_commit}:a.txt")],
    );
    let base_blob = git(
        &run.fixture.base,
        &["rev-parse", &format!("{repair_base}:a.txt")],
    );
    assert!(
        merged_blob != candidate_blob && merged_blob != base_blob,
        "and it is a new object: {merged_blob} vs {candidate_blob} and {base_blob}"
    );
    assert!(
        !unreachable_objects(&run.fixture.base)
            .expect("fsck")
            .contains(&merged_blob),
        "R9: while the repair worktree exists its index references the merge object"
    );

    scrub(&run.fixture.manager, &mut run.hooks, &dispatched.slot).expect("scrub");
    assert!(
        unreachable_objects(&run.fixture.base)
            .expect("fsck")
            .contains(&merged_blob),
        "R27: once the worktree is gone nothing references the merge object"
    );
    assert!(
        crate::workspace_manager::fixture::git_out(
            &run.fixture.base,
            &["cat-file", "-e", &merged_blob]
        )
        .status
        .success(),
        "and it is Git's: released, never deleted by the run"
    );
    assert!(
        crate::workspace_manager::fixture::git_out(
            &run.fixture.base,
            &["cat-file", "-e", &candidate_commit]
        )
        .status
        .success(),
        "R11: the source candidate stays reachable through its ref"
    );
}
