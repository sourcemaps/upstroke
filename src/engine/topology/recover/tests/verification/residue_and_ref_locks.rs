#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

pub(super) fn run_synthetic_cherry_pick_residue_unreferenced_objects_and_cherry_pick_head_then_forced_reclaim_converges()
 {
    let fixture = Fixture::build(
        "synthetic-residue",
        Damage {
            two_tasks: true,
            ..Damage::default()
        },
    );
    let (planted, head) = plant_stale_queued_candidate(&fixture);
    let staging = plant_staging_worktree(&fixture, 1, head.as_str());
    let git_dir = worktree_git_dir(&staging);

    let orphan_file = fixture.root.join("orphan-bytes");
    crate::workspace_manager::fixture::write_file(&orphan_file, b"orphaned by a killed pick\n");
    let blob = crate::workspace_manager::fixture::git(
        &staging,
        &[
            "hash-object",
            "-w",
            orphan_file.to_str().expect("utf-8 scratch path"),
        ],
    );
    let tree = crate::workspace_manager::fixture::git(&staging, &["rev-parse", "HEAD^{tree}"]);
    let dangling = crate::workspace_manager::fixture::git(
        &staging,
        &[
            "commit-tree",
            &tree,
            "-p",
            head.as_str(),
            "-m",
            "upstroke: a proposal the pick never published",
        ],
    );
    for (name, content) in [
        ("CHERRY_PICK_HEAD", format!("{}\n", planted.commit)),
        ("MERGE_MSG", "upstroke: alpha attempt 1\n".to_owned()),
        ("index.lock", String::new()),
        ("sequencer/todo", format!("pick {} alpha\n", planted.commit)),
    ] {
        crate::workspace_manager::fixture::write_file(&git_dir.join(name), content.as_bytes());
    }

    let site = EffectSiteId::Object(ObjectSite::ProposalCherryPick);
    let target = crate::workspace_manager::ResidueTarget::new(&fixture.repo_root)
        .at(&staging)
        .from_base(head.as_str());
    assert_eq!(
        crate::workspace_manager::classify_object_residue(site, &target).expect("classified"),
        crate::topology::effects::ObjectResidue::Internal
    );
    let elements = crate::workspace_manager::observed_residue_elements(site, &target)
        .expect("the elements are observable");
    for element in [
        crate::topology::effects::ResidueElement::CherryPickHead,
        crate::topology::effects::ResidueElement::MergeMsg,
        crate::topology::effects::ResidueElement::IndexLock,
        crate::topology::effects::ResidueElement::SequencerState,
    ] {
        assert!(
            elements.contains(&element),
            "{element:?} was planted and not observed: {elements:?}"
        );
    }

    let (_, handle) = resume_with_real_refs(&fixture, &harness())
        .expect("the resume reclaims the residue rather than refusing");
    assert_staging_residue_reclaimed(&fixture, &staging, &handle);
    drop(handle);
    for object in [&blob, &dangling] {
        assert!(
            crate::workspace_manager::fixture::git_out(
                &fixture.repo_root,
                &["cat-file", "-e", object]
            )
            .status
            .success(),
            "an object the pick wrote is Git's once unreferenced, never deleted by recovery"
        );
    }

    let driven = drive(&fixture, &DriveSeams::default(), 1);
    assert!(
        matches!(
            driven.progress.first(),
            Some(Ok(Progress::Integrated {
                key: ALPHA,
                sequence: crate::topology::events::SequenceId(1),
                ..
            }))
        ),
        "the candidate integrates under the sequence the residue held: {:?}",
        driven.progress
    );
    let published =
        ref_target(&fixture, fixture.started.integration_ref.as_str()).expect("the ref moved");
    assert_eq!(
        crate::workspace_manager::fixture::git(
            &fixture.repo_root,
            &["rev-parse", &format!("{published}^")]
        ),
        head.0,
        "the fresh pick's proposal sits on the moved head, not on the residue"
    );
}

fn plant_integration_lock(fixture: &Fixture, content: &[u8]) -> PathBuf {
    let lock = fixture
        .git_dir
        .join(format!("{}.lock", fixture.started.integration_ref.as_str()));
    crate::workspace_manager::fixture::write_file(&lock, content);
    lock
}

fn assert_publication_completed(fixture: &Fixture, planted: &PlantedTransaction, lock: &Path) {
    assert!(
        !lock.exists(),
        "the reclaimed lock is gone: {}",
        lock.display()
    );
    assert_eq!(
        ref_target(fixture, fixture.started.integration_ref.as_str()).as_deref(),
        Some(planted.commit.as_str()),
        "the compare-and-swap moved the integration ref to the proposal"
    );
    assert_eq!(
        merged_sequences(fixture),
        vec![0],
        "and task_merged was appended once"
    );
}

pub(super) fn run_an_empty_ref_lock_left_by_a_killed_compare_and_swap_is_reclaimed_and_the_publication_completes()
 {
    let fixture = Fixture::healthy("cas-lock-empty");
    let planted = plant_prepared_fast(&fixture);
    let lock = plant_integration_lock(&fixture, b"");

    let harness = harness();
    resume_with_real_refs(&fixture, &harness).expect(
        "the resume reclaims the lock its own killed write left and completes the publication",
    );
    assert_eq!(
        cas_integration_entries(&harness),
        1,
        "one compare-and-swap, at its site"
    );
    assert_publication_completed(&fixture, &planted, &lock);
}

pub(super) fn run_a_ref_lock_naming_the_authorized_proposal_is_reclaimed_with_or_without_its_newline()
 {
    for (tag, newline) in [("cas-lock-named", "\n"), ("cas-lock-named-cut", "")] {
        let fixture = Fixture::healthy(tag);
        let planted = plant_prepared_fast(&fixture);
        let lock = plant_integration_lock(
            &fixture,
            format!("{}{newline}", planted.commit.as_str()).as_bytes(),
        );
        resume_with_real_refs(&fixture, &harness())
            .unwrap_or_else(|error| panic!("{tag}: the resume did not complete: {error}"));
        assert_publication_completed(&fixture, &planted, &lock);
    }
}

pub(super) fn run_a_ref_lock_naming_another_object_is_left_and_refuses_resumably_until_removed() {
    let fixture = Fixture::healthy("cas-lock-foreign");
    let planted = plant_prepared_fast(&fixture);
    let lock = plant_integration_lock(
        &fixture,
        format!("{}\n", fixture.base_sha.as_str()).as_bytes(),
    );
    let before = fixture.log_bytes();

    let locked = harness();
    let text = message(
        &resume_with_real_refs(&fixture, &locked)
            .expect_err("a lock naming a value this swap would not write is not the engine's"),
    );
    assert!(
        text.contains("names a value this write would not produce"),
        "the refusal says why the lock was left: {text}"
    );
    assert!(
        text.contains("integration.lock"),
        "and names the lock: {text}"
    );
    assert_eq!(
        cas_integration_entries(&locked),
        1,
        "the swap was attempted once, as T-FAST's resume action asks"
    );
    assert_eq!(
        ref_target(&fixture, fixture.started.integration_ref.as_str()).as_deref(),
        Some(fixture.base_sha.as_str()),
        "the ref is unchanged"
    );
    assert_eq!(
        fixture.log_bytes(),
        before,
        "nothing was appended: resumable"
    );
    assert!(lock.exists(), "the lock was left in place for an operator");

    crate::workspace_manager::fixture::remove_file(&lock);
    resume_with_real_refs(&fixture, &harness())
        .expect("with the lock gone the authorized publication completes");
    assert_publication_completed(&fixture, &planted, &lock);
}

pub(super) fn run_a_ref_lock_on_a_packed_integration_ref_is_left_and_refuses_resumably_until_removed()
 {
    let fixture = Fixture::healthy("cas-lock-packed");
    let planted = plant_prepared_fast(&fixture);
    crate::workspace_manager::fixture::git(&fixture.repo_root, &["pack-refs", "--all"]);
    assert!(
        !fixture
            .git_dir
            .join(fixture.started.integration_ref.as_str())
            .exists(),
        "pack-refs packed the integration ref and pruned its loose file"
    );
    let lock = plant_integration_lock(&fixture, b"");
    let before = fixture.log_bytes();

    let text = message(
        &resume_with_real_refs(&fixture, &harness())
            .expect_err("a lock on a packed ref may be a prune's, and the repository cannot say"),
    );
    assert!(
        text.contains("the ref is in packed-refs"),
        "the refusal says why the lock was left: {text}"
    );
    assert_eq!(
        ref_target(&fixture, fixture.started.integration_ref.as_str()).as_deref(),
        Some(fixture.base_sha.as_str()),
        "the ref is unchanged, read from the packed file"
    );
    assert_eq!(
        fixture.log_bytes(),
        before,
        "nothing was appended: resumable"
    );
    assert!(lock.exists(), "the lock was left in place");

    crate::workspace_manager::fixture::remove_file(&lock);
    resume_with_real_refs(&fixture, &harness())
        .expect("with the lock gone the swap writes the loose ref over the packed copy");
    assert_publication_completed(&fixture, &planted, &lock);
}

#[cfg(unix)]
pub(super) fn run_a_surviving_ref_writer_of_the_dead_coordinator_refuses_the_resume_until_it_exits()
{
    let fixture = Fixture::healthy("cas-lock-live-writer");
    let planted = plant_prepared_fast(&fixture);
    let lock = plant_integration_lock(&fixture, b"");
    let mut writer = crate::workspace_manager::fixture::spawn_ready_helper(
        "rundir::tests::cleanup_hold_child",
        &[("UPSTROKE_TEST_CLEANUP_DIR", fixture.public().as_os_str())],
    );
    writer
        .await_line("held", Duration::from_secs(30))
        .or_fail("the writer never took its hold");
    let before = fixture.log_bytes();

    let text = message(
        &resume_with_real_refs(&fixture, &harness())
            .expect_err("the resume is refused while a writer of the run is alive"),
    );
    assert!(
        text.contains("still has a process of its own alive"),
        "the refusal is the worktree lease's observation of the run's cleanup lease: {text}"
    );
    assert!(
        lock.exists(),
        "nothing reclaimed a lock its writer may still be about to rename"
    );
    assert_eq!(
        fixture.log_bytes(),
        before,
        "nothing was appended: resumable"
    );

    drop(writer);
    let (_, handle) = resume_with_real_refs(&fixture, &harness())
        .expect("once the writer is gone the lock is stale and the publication completes");
    assert_publication_completed(&fixture, &planted, &lock);
    assert_log_replays_twice_equal(&fixture, Some(&handle.fold), "after the resume");
}
