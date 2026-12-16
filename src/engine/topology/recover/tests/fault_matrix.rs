use super::*;

fn candidate_commits_left_to_git(fixture: &Fixture) -> Vec<String> {
    use crate::workspace_manager::fixture::git;

    crate::workspace_manager::unreachable_objects(&fixture.repo_root)
        .expect("fsck")
        .into_iter()
        .filter(|object| {
            git(&fixture.repo_root, &["cat-file", "-t", object]) == "commit"
                && git(&fixture.repo_root, &["show", "-s", "--format=%s", object])
                    != "upstroke: ephemeral snapshot input"
        })
        .collect()
}

fn a_kill_after_the_candidate_commit_is_written_is_settled_interrupted_and_the_commit_left_to_git(
    coordinate: &str,
    tag: &str,
) {
    use crate::engine::topology::candidate::{CandidateRecovery, recovery_for};

    let fixture = Fixture::healthy(tag);
    let planted = kill_the_candidate_sequence(&fixture, coordinate, tag);
    assert_eq!(
        kinds_after(&fixture, planted),
        vec!["run_resumed", "task_dispatched", "attempt_started"],
        "{tag}: the attempt is in flight and nothing durable names a candidate"
    );
    let manager = fixture.manager();
    let slot = crate::engine::topology::dispatch::task_slot(ALPHA, GEN);
    let worktree = manager.slot_path(&slot);
    assert!(
        worktree.is_dir() && manager.intents().expect("intents").contains(&slot),
        "{tag}: R9: the attempt's worktree and intent stand"
    );
    assert!(
        registered_with_git(&manager, &worktree),
        "{tag}: and Git lists the worktree"
    );
    let left = candidate_commits_left_to_git(&fixture);
    assert_eq!(
        left.len(),
        1,
        "{tag}: the candidate commit the killed capture wrote is in the object store, and \
         nothing references it: {left:?}"
    );
    assert!(
        pins_of(&fixture).is_empty() && candidates_refs_of(&fixture).is_empty(),
        "{tag}: no ref names it"
    );
    assert_eq!(
        recovery_for(&manager, RUN_ID, &replayed(&fixture), ALPHA).expect("classify"),
        CandidateRecovery {
            promotion: None,
            orphan_pin: None,
            settles_interrupted: true,
        },
        "{tag}: the unsettled attempt is owed an interrupted settlement, and its object nothing"
    );

    let observed = harness();
    let mut hooks = HarnessTopologyHooks::new(Arc::clone(&observed));
    let (recovered, handle) = resume_as(
        &fixture,
        "01KZTCCCCCCCCCCCCCCCCCCCCC",
        &runtime_holding_the_record(),
        &mut hooks,
    )
    .expect("the next incarnation resumes");
    assert_eq!(
        recovered.interrupted, 1,
        "{tag}: step (d) settles the attempt the dead incarnation left in flight"
    );
    assert!(
        recovered.finished.is_empty(),
        "{tag}: there is no promotion to finish"
    );
    assert!(
        !worktree.exists() && !manager.intents().expect("intents").contains(&slot),
        "{tag}: the closed generation's worktree and intent are reclaimed"
    );
    assert!(
        !registered_with_git(&manager, &worktree),
        "{tag}: and its Git registration is gone"
    );
    assert_eq!(
        candidate_commits_left_to_git(&fixture),
        left,
        "{tag}: the settlement leaves the dead capture's commit to Git, neither adopted nor \
         deleted"
    );
    {
        let seen = observed.lock().unwrap_or_else(PoisonError::into_inner);
        for (site, phase) in [
            (
                EffectSiteId::Object(ObjectSite::CandidateCommitTree),
                HookPhase::Before,
            ),
            (
                EffectSiteId::Ref(RefSite::PinCandidatePrepared),
                HookPhase::Before,
            ),
        ] {
            assert!(
                !seen.observed(site, phase),
                "{tag}: the recovery performs no `{site}` ({phase}) of its own"
            );
        }
    }
    let runner = RecordingRunner::editing();
    let driven = drive_handle(
        &fixture,
        handle,
        &DriveSeams::default(),
        1,
        &runner,
        &mut hooks,
    );
    drop(hooks);
    assert!(
        matches!(
            driven.progress.first(),
            Some(Ok(Progress::Settled {
                key: ALPHA,
                accepted: true,
                ..
            }))
        ),
        "{tag}: the next generation's attempt is accepted: {:?}",
        driven
            .progress
            .iter()
            .map(progress_shape)
            .collect::<Vec<_>>()
    );
    assert_eq!(
        kinds_after(&fixture, planted),
        vec![
            "run_resumed",
            "task_dispatched",
            "attempt_started",
            "attempt_interrupted",
            "run_resumed",
            "task_dispatched",
            "attempt_started",
            "candidate_prepared",
            "task_candidate_created",
        ],
        "{tag}: the settlement, then the next generation's whole candidate sequence"
    );
    let prepared = prepared_candidates_of(&fixture);
    let [candidate] = prepared.as_slice() else {
        panic!("{tag}: one candidate across the kill: {prepared:?}");
    };
    assert_eq!(candidate.generation, GenerationId(1), "{tag}");
    assert_eq!(
        candidates_refs_of(&fixture),
        vec![(
            candidate.candidate_ref.0.clone(),
            candidate.commit_sha.0.clone()
        )],
        "{tag}: R11 at the commit the next generation wrote"
    );
    for phase in [HookPhase::Before, HookPhase::After] {
        assert!(
            observed
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .observed(EffectSiteId::Object(ObjectSite::CandidateCommitTree), phase),
            "{tag}: the next generation's capture performs its own commit-tree ({phase})"
        );
    }
    let still_left = candidate_commits_left_to_git(&fixture);
    assert!(
        left.iter()
            .all(|commit| still_left.contains(commit) || *commit == candidate.commit_sha.0),
        "{tag}: the dead capture's commit is still Git's unless the next generation's own \
         commit-tree wrote the same object: {left:?} then {still_left:?}"
    );
    assert!(
        recovery_for(&manager, RUN_ID, &replayed(&fixture), ALPHA)
            .expect("classify again")
            .is_empty(),
        "{tag}: nothing is owed after the recovery"
    );
    assert_replays_twice_equal(&fixture, tag);
}

#[test]
fn a_kill_before_the_candidate_pin_is_settled_interrupted_and_leaves_the_written_commit_to_git() {
    a_kill_after_the_candidate_commit_is_written_is_settled_interrupted_and_the_commit_left_to_git(
        "before-candidate-pin",
        "kill-before-candidate-pin",
    );
}

#[test]
fn a_kill_before_the_candidate_commits_id_is_read_is_settled_interrupted_and_leaves_the_commit_to_git()
 {
    a_kill_after_the_candidate_commit_is_written_is_settled_interrupted_and_the_commit_left_to_git(
        "commit-tree-id-unread",
        "kill-candidate-commit-id-unread",
    );
}

#[test]
fn a_kill_after_the_candidates_ref_is_created_is_adopted_by_the_next_resume_which_appends_the_queue_position_once()
 {
    use crate::engine::topology::candidate::recovery_for;
    use crate::topology::effects::{EntryPhase, ResourceRow, ResumeAction};
    use crate::topology::fold::GenerationClass;

    let tag = "kill-after-candidates-ref";
    let fixture = Fixture::healthy(tag);
    let planted = kill_the_candidate_sequence(&fixture, "after-candidates-ref", tag);

    let site = EffectSiteId::Ref(RefSite::CreateCandidates);
    let semantics = site.semantics(EntryPhase::After);
    assert_eq!(semantics.rows, vec![ResourceRow::R11], "{tag}");
    assert_eq!(semantics.action, ResumeAction::AdoptPerformed, "{tag}");
    assert_eq!(
        kinds_after(&fixture, planted),
        vec![
            "run_resumed",
            "task_dispatched",
            "attempt_started",
            "candidate_prepared"
        ],
        "{tag}: the candidate is prepared and its queue position is not appended"
    );
    let prepared = prepared_candidates_of(&fixture);
    let candidate = prepared.first().expect("the prepared candidate").clone();
    let commit = candidate.commit_sha.0.clone();
    assert_eq!(
        candidates_refs_of(&fixture),
        vec![(candidate.candidate_ref.0.clone(), commit.clone())],
        "{tag}: R11: the candidates ref stands at the recorded commit"
    );
    assert_eq!(
        ref_target(&fixture, candidate.prepared_ref.as_str()),
        Some(commit.clone()),
        "{tag}: and the pin is not yet pruned"
    );
    let manager = fixture.manager();
    let slot = crate::engine::topology::dispatch::task_slot(ALPHA, GEN);
    let worktree = manager.slot_path(&slot);
    assert!(
        worktree.is_dir() && manager.intents().expect("intents").contains(&slot),
        "{tag}: nor the worktree reclaimed"
    );
    let fold = replayed(&fixture);
    assert_eq!(
        fold.task(ALPHA)
            .and_then(|task| task.generations.last())
            .map(|generation| generation.class.clone()),
        Some(GenerationClass::Promoting),
        "{tag}"
    );
    let recovery = recovery_for(&manager, RUN_ID, &fold, ALPHA).expect("classify");
    assert!(
        !recovery.settles_interrupted && recovery.orphan_pin.is_none(),
        "{tag}: {recovery:?}"
    );
    let Some(promoting) = recovery.promotion else {
        panic!("{tag}: a durable `candidate_prepared` is an unfinished promotion");
    };
    assert_eq!(
        promoting.candidate().commit_sha,
        candidate.commit_sha,
        "{tag}"
    );

    let observed = harness();
    let mut hooks = HarnessTopologyHooks::new(Arc::clone(&observed));
    let (recovered, handle) = resume_as(
        &fixture,
        "01KZTCCCCCCCCCCCCCCCCCCCCC",
        &runtime_holding_the_record(),
        &mut hooks,
    )
    .expect("the next incarnation resumes");
    assert_eq!(
        recovered.finished,
        vec![ALPHA],
        "{tag}: step (f) finishes the promotion"
    );
    assert_eq!(recovered.interrupted, 0, "{tag}: nothing is in flight");
    assert_eq!(
        observed
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .count(site, HookPhase::Before),
        0,
        "{tag}: the resume adopts the ref the dead incarnation created and enters no create \
         funnel"
    );
    assert_eq!(
        kinds_after(&fixture, planted),
        vec![
            "run_resumed",
            "task_dispatched",
            "attempt_started",
            "candidate_prepared",
            "task_candidate_created",
            "run_resumed",
        ],
        "{tag}: the queue position is appended by the recovery, before its `run_resumed`"
    );
    assert_eq!(
        candidates_refs_of(&fixture),
        vec![(candidate.candidate_ref.0.clone(), commit.clone())],
        "{tag}: R11 is not moved"
    );
    assert!(pins_of(&fixture).is_empty(), "{tag}: the pin is pruned");
    assert!(
        !worktree.exists() && !manager.intents().expect("intents").contains(&slot),
        "{tag}: the promoted generation's worktree and intent are reclaimed"
    );
    assert!(
        recovery_for(&manager, RUN_ID, &replayed(&fixture), ALPHA)
            .expect("classify again")
            .is_empty(),
        "{tag}: a finished promotion owes nothing"
    );

    let runner = RecordingRunner::editing();
    let driven = drive_handle(
        &fixture,
        handle,
        &DriveSeams::default(),
        1,
        &runner,
        &mut hooks,
    );
    drop(hooks);
    assert!(
        matches!(
            driven.progress.first(),
            Some(Ok(Progress::Integrated { key: ALPHA, .. }))
        ),
        "{tag}: the adopted candidate integrates: {:?}",
        driven
            .progress
            .iter()
            .map(progress_shape)
            .collect::<Vec<_>>()
    );
    assert_eq!(
        ref_target(&fixture, fixture.started.integration_ref.as_str()),
        Some(commit),
        "{tag}: the integration ref is at the candidate the dead incarnation prepared"
    );
    assert_eq!(
        durable_kinds(&fixture)
            .iter()
            .filter(|kind| *kind == "task_candidate_created")
            .count(),
        1,
        "{tag}: one queue position across the kill and the recovery"
    );
    assert_replays_twice_equal(&fixture, tag);
}

fn index_blobs_of(worktree: &Path) -> Vec<String> {
    crate::workspace_manager::fixture::git(worktree, &["ls-files", "-s"])
        .lines()
        .filter_map(|line| line.split_whitespace().nth(1).map(str::to_owned))
        .collect()
}

/// The unreferenced commits in the object store that are the judge's snapshot inputs: what a
/// snapshot's ephemeral commit is once nothing checks it out (R27).
fn ephemeral_snapshot_commits_left_to_git(fixture: &Fixture) -> Vec<String> {
    use crate::workspace_manager::fixture::git;

    crate::workspace_manager::unreachable_objects(&fixture.repo_root)
        .expect("fsck")
        .into_iter()
        .filter(|object| {
            git(&fixture.repo_root, &["cat-file", "-t", object]) == "commit"
                && git(&fixture.repo_root, &["show", "-s", "--format=%s", object])
                    == "upstroke: ephemeral snapshot input"
        })
        .collect()
}

fn snapshot_slots_of(
    manager: &crate::workspace_manager::WorkspaceManager,
) -> Vec<crate::workspace_manager::Slot> {
    manager
        .intents()
        .expect("intents")
        .into_iter()
        .filter(|slot| matches!(slot, crate::workspace_manager::Slot::Snapshot { .. }))
        .collect()
}

/// What a kill inside the attempt's capture or the judge's gates snapshot leaves for the next
/// resume to read, beside the attempt in flight and its worktree with the worker's edit staged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AttemptResidue {
    /// Only the staged edit (R9): no snapshot commit, intent or worktree.
    Staged,
    /// One ephemeral snapshot commit written and unreferenced (R27); no snapshot intent.
    EphemeralCommit,
    /// The snapshot intent durable with no snapshot worktree; the ephemeral commit unreferenced.
    SnapshotIntent,
    /// The snapshot worktree checked out at the ephemeral commit, which its HEAD keeps
    /// reachable (R24), and its intent.
    SnapshotWorktree,
}

fn a_kill_inside_the_attempt_is_settled_interrupted_by_the_next_resume_which_reclaims_what_it_left(
    coordinate: &str,
    site: EffectSiteId,
    residue: AttemptResidue,
    tag: &str,
) {
    use crate::engine::topology::candidate::{CandidateRecovery, recovery_for};
    use crate::workspace_manager::fixture::git;

    let fixture = Fixture::healthy(tag);
    let planted = kill_the_candidate_sequence(&fixture, coordinate, tag);
    assert_eq!(
        kinds_after(&fixture, planted),
        vec!["run_resumed", "task_dispatched", "attempt_started"],
        "{tag}: the attempt is in flight and nothing durable names a capture or a snapshot"
    );
    let manager = fixture.manager();
    let slot = crate::engine::topology::dispatch::task_slot(ALPHA, GEN);
    let worktree = manager.slot_path(&slot);
    assert!(
        worktree.is_dir() && manager.intents().expect("intents").contains(&slot),
        "{tag}: R9: the attempt's worktree and intent stand"
    );
    assert!(
        registered_with_git(&manager, &worktree),
        "{tag}: and Git lists the worktree"
    );
    let edit = git(&worktree, &["hash-object", "worker.txt"]);
    assert!(
        index_blobs_of(&worktree).contains(&edit),
        "{tag}: the capture staged the worker's edit before the kill"
    );
    assert!(
        !crate::workspace_manager::unreachable_objects(&fixture.repo_root)
            .expect("fsck")
            .contains(&edit),
        "{tag}: R9: the task index keeps the staged blob reachable"
    );
    assert!(
        pins_of(&fixture).is_empty() && candidates_refs_of(&fixture).is_empty(),
        "{tag}: no ref names a candidate"
    );
    let snapshots = snapshot_slots_of(&manager);
    let unreferenced = ephemeral_snapshot_commits_left_to_git(&fixture);
    let snapshot_path = snapshots.first().map(|slot| manager.slot_path(slot));
    let snapshot_head = match residue {
        AttemptResidue::Staged => {
            assert!(
                snapshots.is_empty() && unreferenced.is_empty(),
                "{tag}: no snapshot was begun: {snapshots:?} {unreferenced:?}"
            );
            None
        }
        AttemptResidue::EphemeralCommit => {
            assert!(
                snapshots.is_empty(),
                "{tag}: no snapshot intent names the commit: {snapshots:?}"
            );
            assert_eq!(
                unreferenced.len(),
                1,
                "{tag}: R27: exactly one ephemeral commit, unreferenced: {unreferenced:?}"
            );
            None
        }
        AttemptResidue::SnapshotIntent => {
            assert_eq!(
                snapshots.len(),
                1,
                "{tag}: the synced snapshot intent survives: {snapshots:?}"
            );
            let path = snapshot_path.as_deref().expect("the snapshot slot");
            assert!(
                !path.exists() && !registered_with_git(&manager, path),
                "{tag}: and no snapshot worktree was added for it, nor registered"
            );
            assert_eq!(
                unreferenced.len(),
                1,
                "{tag}: the ephemeral commit written before the intent is unreferenced: \
                 {unreferenced:?}"
            );
            None
        }
        AttemptResidue::SnapshotWorktree => {
            assert_eq!(
                snapshots.len(),
                1,
                "{tag}: one snapshot intent survives: {snapshots:?}"
            );
            let path = snapshot_path.as_deref().expect("the snapshot slot");
            assert!(
                path.is_dir() && registered_with_git(&manager, path),
                "{tag}: and its worktree was added and registered"
            );
            let head = git(path, &["rev-parse", "HEAD"]);
            assert_eq!(
                git(&fixture.repo_root, &["show", "-s", "--format=%s", &head]),
                "upstroke: ephemeral snapshot input",
                "{tag}"
            );
            assert!(
                !crate::workspace_manager::unreachable_objects(&fixture.repo_root)
                    .expect("fsck")
                    .contains(&head),
                "{tag}: R24: the snapshot's HEAD keeps its ephemeral commit reachable"
            );
            assert!(
                unreferenced.is_empty(),
                "{tag}: and no other ephemeral commit is loose: {unreferenced:?}"
            );
            Some(head)
        }
    };
    assert_eq!(
        recovery_for(&manager, RUN_ID, &replayed(&fixture), ALPHA).expect("classify"),
        CandidateRecovery {
            promotion: None,
            orphan_pin: None,
            settles_interrupted: true,
        },
        "{tag}: the unsettled attempt is owed an interrupted settlement and nothing of a candidate"
    );

    let observed = harness();
    let mut hooks = HarnessTopologyHooks::new(Arc::clone(&observed));
    let (recovered, handle) = resume_as(
        &fixture,
        "01KZTCCCCCCCCCCCCCCCCCCCCC",
        &runtime_holding_the_record(),
        &mut hooks,
    )
    .expect("the next incarnation resumes");
    assert_eq!(
        recovered.interrupted, 1,
        "{tag}: step (d) settles the attempt the dead incarnation left in flight"
    );
    assert!(
        recovered.finished.is_empty(),
        "{tag}: there is no promotion to finish"
    );
    assert_eq!(
        kinds_after(&fixture, planted),
        vec![
            "run_resumed",
            "task_dispatched",
            "attempt_started",
            "attempt_interrupted",
            "run_resumed",
        ],
        "{tag}: the settlement is appended by the recovery, before its `run_resumed`"
    );
    assert!(
        !worktree.exists()
            && !registered_with_git(&manager, &worktree)
            && !manager.intents().expect("intents").contains(&slot),
        "{tag}: the closed generation's worktree is scrubbed, its Git registration and intent gone"
    );
    assert!(
        crate::workspace_manager::unreachable_objects(&fixture.repo_root)
            .expect("fsck")
            .contains(&edit)
            && object_present(&fixture, &edit),
        "{tag}: R27: the scrub released the staged edit to Git, neither adopted nor deleted"
    );
    assert!(
        manager.intents().expect("intents").is_empty(),
        "{tag}: the snapshot intent, where one stood, is reclaimed with the attempt's"
    );
    if let Some(path) = snapshot_path.as_deref() {
        assert!(
            !path.exists() && !registered_with_git(&manager, path),
            "{tag}: the snapshot worktree is gone and no longer registered"
        );
    }
    let left = ephemeral_snapshot_commits_left_to_git(&fixture);
    match residue {
        AttemptResidue::Staged => assert!(
            left.is_empty(),
            "{tag}: the recovery writes no snapshot: {left:?}"
        ),
        AttemptResidue::EphemeralCommit | AttemptResidue::SnapshotIntent => assert_eq!(
            left, unreferenced,
            "{tag}: the ephemeral commit is left to Git, neither adopted nor deleted"
        ),
        AttemptResidue::SnapshotWorktree => {
            let head = snapshot_head.as_deref().expect("the snapshot's HEAD");
            assert_eq!(
                left,
                vec![head.to_owned()],
                "{tag}: R27: the ephemeral commit went back to Git once its snapshot was removed"
            );
        }
    }
    for commit in &left {
        assert!(
            object_present(&fixture, commit),
            "{tag}: released, not deleted: {commit}"
        );
    }
    {
        let seen = observed.lock().unwrap_or_else(PoisonError::into_inner);
        for phase in [HookPhase::Before, HookPhase::After] {
            assert!(
                seen.observed(EffectSiteId::Worktree(WorktreeSite::Remove), phase)
                    && seen.observed(EffectSiteId::Worktree(WorktreeSite::RemoveIntent), phase),
                "{tag}: the scrub went through the worktree's own funnels ({phase})"
            );
            let snapshot_reclaimed = seen
                .observed(EffectSiteId::Snapshot(SnapshotSite::Remove), phase)
                && seen.observed(EffectSiteId::Snapshot(SnapshotSite::RemoveIntent), phase);
            assert_eq!(
                snapshot_reclaimed,
                matches!(
                    residue,
                    AttemptResidue::SnapshotIntent | AttemptResidue::SnapshotWorktree
                ),
                "{tag}: the snapshot residue is reclaimed through its own funnels exactly when an \
                 intent named it ({phase})"
            );
        }
        for own in [
            EffectSiteId::Object(ObjectSite::CandidateStage),
            EffectSiteId::Object(ObjectSite::CandidateWriteTree),
            EffectSiteId::Object(ObjectSite::SnapshotCommitTree),
            EffectSiteId::Snapshot(SnapshotSite::WriteIntent),
            EffectSiteId::Snapshot(SnapshotSite::Add),
        ] {
            assert!(
                !seen.observed(own, HookPhase::Before),
                "{tag}: the recovery performs no `{own}` of its own"
            );
        }
    }
    assert!(
        recovery_for(&manager, RUN_ID, &replayed(&fixture), ALPHA)
            .expect("classify again")
            .is_empty(),
        "{tag}: nothing is owed after the recovery"
    );
    assert_replays_twice_equal(&fixture, tag);

    let runner = RecordingRunner::editing();
    let driven = drive_handle(
        &fixture,
        handle,
        &DriveSeams::default(),
        1,
        &runner,
        &mut hooks,
    );
    drop(hooks);
    assert!(
        matches!(
            driven.progress.first(),
            Some(Ok(Progress::Settled {
                key: ALPHA,
                accepted: true,
                ..
            }))
        ),
        "{tag}: the next generation's attempt is accepted: {:?}",
        driven
            .progress
            .iter()
            .map(progress_shape)
            .collect::<Vec<_>>()
    );
    assert_eq!(
        kinds_after(&fixture, planted),
        vec![
            "run_resumed",
            "task_dispatched",
            "attempt_started",
            "attempt_interrupted",
            "run_resumed",
            "task_dispatched",
            "attempt_started",
            "candidate_prepared",
            "task_candidate_created",
        ],
        "{tag}: the settlement, then the next generation's whole attempt"
    );
    for phase in [HookPhase::Before, HookPhase::After] {
        assert!(
            observed
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .observed(site, phase),
            "{tag}: the next generation performs `{site}` ({phase}) from the prefix in which \
             nothing was performed"
        );
    }
    assert!(
        manager.intents().expect("intents").is_empty(),
        "{tag}: the next generation's snapshots are removed as each role finishes, and its \
         worktree with its promotion"
    );
    assert_replays_twice_equal(&fixture, &format!("{tag}: after the next step"));
}

#[test]
fn a_kill_after_the_candidate_stage_is_settled_interrupted_and_the_scrub_releases_the_staged_edit()
{
    a_kill_inside_the_attempt_is_settled_interrupted_by_the_next_resume_which_reclaims_what_it_left(
        "after-candidate-stage",
        EffectSiteId::Object(ObjectSite::CandidateStage),
        AttemptResidue::Staged,
        "kill-after-candidate-stage",
    );
}

#[test]
fn a_kill_before_the_candidate_write_tree_is_settled_interrupted_and_the_scrub_releases_the_staged_edit()
 {
    a_kill_inside_the_attempt_is_settled_interrupted_by_the_next_resume_which_reclaims_what_it_left(
        "before-candidate-write-tree",
        EffectSiteId::Object(ObjectSite::CandidateWriteTree),
        AttemptResidue::Staged,
        "kill-before-candidate-write-tree",
    );
}

#[test]
fn a_kill_after_the_candidate_write_tree_is_settled_interrupted_and_the_scrub_releases_the_staged_edit()
 {
    a_kill_inside_the_attempt_is_settled_interrupted_by_the_next_resume_which_reclaims_what_it_left(
        "after-candidate-write-tree",
        EffectSiteId::Object(ObjectSite::CandidateWriteTree),
        AttemptResidue::Staged,
        "kill-after-candidate-write-tree",
    );
}

#[test]
fn a_kill_after_the_snapshot_commit_tree_is_settled_interrupted_and_leaves_the_ephemeral_commit_to_git()
 {
    a_kill_inside_the_attempt_is_settled_interrupted_by_the_next_resume_which_reclaims_what_it_left(
        "after-snapshot-commit-tree",
        EffectSiteId::Object(ObjectSite::SnapshotCommitTree),
        AttemptResidue::EphemeralCommit,
        "kill-after-snapshot-commit-tree",
    );
}

#[test]
fn a_kill_before_the_snapshot_commits_id_is_read_is_settled_interrupted_and_leaves_the_ephemeral_commit_to_git()
 {
    a_kill_inside_the_attempt_is_settled_interrupted_by_the_next_resume_which_reclaims_what_it_left(
        "snapshot-commit-tree-id-unread",
        EffectSiteId::Object(ObjectSite::SnapshotCommitTree),
        AttemptResidue::EphemeralCommit,
        "kill-snapshot-commit-tree-id-unread",
    );
}

#[test]
fn a_kill_after_the_snapshot_intent_is_settled_interrupted_and_the_intent_reclaimed() {
    a_kill_inside_the_attempt_is_settled_interrupted_by_the_next_resume_which_reclaims_what_it_left(
        "after-snapshot-intent",
        EffectSiteId::Snapshot(SnapshotSite::WriteIntent),
        AttemptResidue::SnapshotIntent,
        "kill-after-snapshot-intent",
    );
}

#[test]
fn a_kill_before_the_snapshot_add_is_settled_interrupted_and_the_intent_reclaimed() {
    a_kill_inside_the_attempt_is_settled_interrupted_by_the_next_resume_which_reclaims_what_it_left(
        "before-snapshot-add",
        EffectSiteId::Snapshot(SnapshotSite::Add),
        AttemptResidue::SnapshotIntent,
        "kill-before-snapshot-add",
    );
}

#[test]
fn a_kill_after_the_snapshot_add_is_settled_interrupted_and_the_snapshot_reclaimed() {
    a_kill_inside_the_attempt_is_settled_interrupted_by_the_next_resume_which_reclaims_what_it_left(
        "after-snapshot-add",
        EffectSiteId::Snapshot(SnapshotSite::Add),
        AttemptResidue::SnapshotWorktree,
        "kill-after-snapshot-add",
    );
}

#[test]
fn a_kill_before_the_candidates_ref_is_created_is_finished_by_the_next_resume_which_creates_it_and_appends_the_queue_position_once()
 {
    use crate::engine::topology::candidate::recovery_for;
    use crate::topology::effects::{EntryPhase, ResumeAction};
    use crate::topology::fold::GenerationClass;

    let tag = "kill-before-candidates-ref";
    let fixture = Fixture::healthy(tag);
    let planted = kill_the_candidate_sequence(&fixture, "before-candidates-ref", tag);

    let site = EffectSiteId::Ref(RefSite::CreateCandidates);
    let semantics = site.semantics(EntryPhase::Before);
    assert!(
        semantics.rows.is_empty(),
        "{tag}: nothing of `{site}` was performed, so no row holds anything ({:?})",
        semantics.rows
    );
    assert_eq!(semantics.action, ResumeAction::ResumeUnperformed, "{tag}");
    assert_eq!(
        kinds_after(&fixture, planted),
        vec![
            "run_resumed",
            "task_dispatched",
            "attempt_started",
            "candidate_prepared"
        ],
        "{tag}: the candidate is prepared, and neither its ref nor its queue position exists"
    );
    let prepared = prepared_candidates_of(&fixture);
    let candidate = prepared.first().expect("the prepared candidate").clone();
    let commit = candidate.commit_sha.0.clone();
    assert!(
        candidates_refs_of(&fixture).is_empty(),
        "{tag}: no candidates ref was created"
    );
    assert_eq!(
        ref_target(&fixture, candidate.prepared_ref.as_str()),
        Some(commit.clone()),
        "{tag}: R23: the pin holds the prepared commit"
    );
    assert!(
        !crate::workspace_manager::unreachable_objects(&fixture.repo_root)
            .expect("fsck")
            .contains(&commit),
        "{tag}: and keeps it reachable"
    );
    let manager = fixture.manager();
    let slot = crate::engine::topology::dispatch::task_slot(ALPHA, GEN);
    let worktree = manager.slot_path(&slot);
    assert!(
        worktree.is_dir() && manager.intents().expect("intents").contains(&slot),
        "{tag}: the promoting generation's worktree and intent stand"
    );
    let fold = replayed(&fixture);
    assert_eq!(
        fold.task(ALPHA)
            .and_then(|task| task.generations.last())
            .map(|generation| generation.class.clone()),
        Some(GenerationClass::Promoting),
        "{tag}"
    );
    let recovery = recovery_for(&manager, RUN_ID, &fold, ALPHA).expect("classify");
    assert!(
        !recovery.settles_interrupted && recovery.orphan_pin.is_none(),
        "{tag}: {recovery:?}"
    );
    let Some(promoting) = recovery.promotion else {
        panic!("{tag}: a durable `candidate_prepared` is an unfinished promotion");
    };
    assert_eq!(
        promoting.candidate().commit_sha,
        candidate.commit_sha,
        "{tag}"
    );

    let observed = harness();
    let mut hooks = HarnessTopologyHooks::new(Arc::clone(&observed));
    let (recovered, handle) = resume_as(
        &fixture,
        "01KZTCCCCCCCCCCCCCCCCCCCCC",
        &runtime_holding_the_record(),
        &mut hooks,
    )
    .expect("the next incarnation resumes");
    assert_eq!(
        recovered.finished,
        vec![ALPHA],
        "{tag}: step (f) finishes the promotion"
    );
    assert_eq!(recovered.interrupted, 0, "{tag}: nothing is in flight");
    for phase in [HookPhase::Before, HookPhase::After] {
        assert!(
            observed
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .observed(site, phase),
            "{tag}: the recovery performs `{site}` ({phase}) from the prefix in which nothing \
             was performed"
        );
    }
    assert_eq!(
        kinds_after(&fixture, planted),
        vec![
            "run_resumed",
            "task_dispatched",
            "attempt_started",
            "candidate_prepared",
            "task_candidate_created",
            "run_resumed",
        ],
        "{tag}: the queue position is appended by the recovery, before its `run_resumed`"
    );
    assert_eq!(
        candidates_refs_of(&fixture),
        vec![(candidate.candidate_ref.0.clone(), commit.clone())],
        "{tag}: R11: the candidates ref, at the recorded commit"
    );
    assert!(pins_of(&fixture).is_empty(), "{tag}: the pin is pruned");
    assert!(
        !worktree.exists() && !manager.intents().expect("intents").contains(&slot),
        "{tag}: the promoted generation's worktree and intent are reclaimed"
    );
    assert!(
        recovery_for(&manager, RUN_ID, &replayed(&fixture), ALPHA)
            .expect("classify again")
            .is_empty(),
        "{tag}: a finished promotion owes nothing"
    );
    assert_replays_twice_equal(&fixture, tag);

    let runner = RecordingRunner::editing();
    let driven = drive_handle(
        &fixture,
        handle,
        &DriveSeams::default(),
        1,
        &runner,
        &mut hooks,
    );
    drop(hooks);
    assert!(
        matches!(
            driven.progress.first(),
            Some(Ok(Progress::Integrated { key: ALPHA, .. }))
        ),
        "{tag}: the finished candidate integrates: {:?}",
        driven
            .progress
            .iter()
            .map(progress_shape)
            .collect::<Vec<_>>()
    );
    assert_eq!(
        ref_target(&fixture, fixture.started.integration_ref.as_str()),
        Some(commit),
        "{tag}: the integration ref is at the candidate the dead incarnation prepared"
    );
    assert_eq!(
        durable_kinds(&fixture)
            .iter()
            .filter(|kind| *kind == "task_candidate_created")
            .count(),
        1,
        "{tag}: one queue position across the kill and the recovery"
    );
    assert_replays_twice_equal(&fixture, &format!("{tag}: after the next step"));
}

#[test]
fn a_kill_before_the_candidate_pin_is_deleted_is_finished_by_the_next_resume_which_deletes_it_once()
{
    a_kill_at_the_candidate_pins_deletion_converges_on_the_next_resume(HookPhase::Before);
}

#[test]
fn a_kill_after_the_candidate_pin_is_deleted_is_adopted_by_the_next_resume_which_deletes_nothing() {
    a_kill_at_the_candidate_pins_deletion_converges_on_the_next_resume(HookPhase::After);
}

#[test]
fn a_kill_after_the_candidate_pin_is_settled_interrupted_by_the_next_resume_which_prunes_the_orphan_pin()
 {
    use crate::engine::topology::candidate::{CandidateNames, recovery_for};
    use crate::topology::effects::{EntryPhase, ResourceRow};

    let tag = "kill-after-candidate-pin";
    let fixture = Fixture::healthy(tag);
    let planted = kill_the_candidate_sequence(&fixture, "after-candidate-pin", tag);

    let site = EffectSiteId::Ref(RefSite::PinCandidatePrepared);
    assert_eq!(
        site.semantics(EntryPhase::After).rows,
        vec![ResourceRow::R23],
        "{tag}"
    );
    assert_eq!(
        kinds_after(&fixture, planted),
        vec!["run_resumed", "task_dispatched", "attempt_started"],
        "{tag}: the attempt is in flight and nothing durable names the pinned commit"
    );
    let pin = CandidateNames::of(RUN_ID, ALPHA, GEN).prepared_ref;
    let object = ref_target(&fixture, pin.as_str()).expect("the pin the dead incarnation created");
    assert_eq!(
        pins_of(&fixture),
        vec![pin.0.clone()],
        "{tag}: the pin, and only the pin"
    );
    assert!(
        candidates_refs_of(&fixture).is_empty(),
        "{tag}: no candidates ref"
    );
    assert!(
        !crate::workspace_manager::unreachable_objects(&fixture.repo_root)
            .expect("fsck")
            .contains(&object),
        "{tag}: R23: while the pin holds it the commit is reachable"
    );
    assert!(
        candidate_commits_left_to_git(&fixture).is_empty(),
        "{tag}: and no candidate commit is loose"
    );
    let manager = fixture.manager();
    let slot = crate::engine::topology::dispatch::task_slot(ALPHA, GEN);
    let worktree = manager.slot_path(&slot);
    assert!(
        worktree.is_dir()
            && registered_with_git(&manager, &worktree)
            && manager.intents().expect("intents").contains(&slot),
        "{tag}: R9: the attempt's worktree stands, registered with Git, with its intent"
    );
    let recovery = recovery_for(&manager, RUN_ID, &replayed(&fixture), ALPHA).expect("classify");
    assert!(
        recovery.settles_interrupted && recovery.promotion.is_none(),
        "{tag}: {recovery:?}"
    );
    let Some(orphan) = recovery.orphan_pin else {
        panic!("{tag}: an unsettled attempt with a pin on disk owes an orphan pin");
    };
    assert_eq!(
        (orphan.refname.as_str(), orphan.object.0.as_str()),
        (pin.as_str(), object.as_str()),
        "{tag}: the orphan pin at its exact recorded value"
    );

    let observed = harness();
    let mut hooks = HarnessTopologyHooks::new(Arc::clone(&observed));
    let (recovered, handle) = resume_as(
        &fixture,
        "01KZTCCCCCCCCCCCCCCCCCCCCC",
        &runtime_holding_the_record(),
        &mut hooks,
    )
    .expect("the next incarnation resumes");
    assert_eq!(
        recovered.interrupted, 1,
        "{tag}: step (d) settles the attempt the dead incarnation left in flight"
    );
    assert!(
        recovered.finished.is_empty(),
        "{tag}: an unprepared commit is no promotion to finish"
    );
    assert_eq!(
        kinds_after(&fixture, planted),
        vec![
            "run_resumed",
            "task_dispatched",
            "attempt_started",
            "attempt_interrupted",
            "run_resumed",
        ],
        "{tag}: the settlement is appended by the recovery, before its `run_resumed`"
    );
    assert!(
        pins_of(&fixture).is_empty(),
        "{tag}: step (f) prunes the orphan pin"
    );
    assert_eq!(
        ref_target(&fixture, pin.as_str()),
        None,
        "{tag}: the pin is gone"
    );
    assert!(
        crate::workspace_manager::unreachable_objects(&fixture.repo_root)
            .expect("fsck")
            .contains(&object)
            && object_present(&fixture, &object),
        "{tag}: R27: the commit is again Git's, and not deleted"
    );
    assert_eq!(
        candidate_commits_left_to_git(&fixture),
        vec![object.clone()],
        "{tag}: it is the one candidate commit left to Git"
    );
    {
        let seen = observed.lock().unwrap_or_else(PoisonError::into_inner);
        for phase in [HookPhase::Before, HookPhase::After] {
            assert!(
                seen.observed(EffectSiteId::Ref(RefSite::DeleteCandidatePin), phase),
                "{tag}: the prune went through its own funnel ({phase})"
            );
        }
        for own in [site, EffectSiteId::Ref(RefSite::CreateCandidates)] {
            assert!(
                !seen.observed(own, HookPhase::Before),
                "{tag}: the recovery performs no `{own}` of its own"
            );
        }
    }
    assert!(
        !worktree.exists()
            && !registered_with_git(&manager, &worktree)
            && !manager.intents().expect("intents").contains(&slot),
        "{tag}: the closed generation's worktree is reclaimed, its Git registration and intent \
         gone"
    );
    assert!(
        recovery_for(&manager, RUN_ID, &replayed(&fixture), ALPHA)
            .expect("classify again")
            .is_empty(),
        "{tag}: nothing is owed after the recovery"
    );
    assert_replays_twice_equal(&fixture, tag);

    let runner = RecordingRunner::editing();
    let driven = drive_handle(
        &fixture,
        handle,
        &DriveSeams::default(),
        1,
        &runner,
        &mut hooks,
    );
    drop(hooks);
    assert!(
        matches!(
            driven.progress.first(),
            Some(Ok(Progress::Settled {
                key: ALPHA,
                accepted: true,
                ..
            }))
        ),
        "{tag}: the next generation's attempt is accepted: {:?}",
        driven
            .progress
            .iter()
            .map(progress_shape)
            .collect::<Vec<_>>()
    );
    assert_eq!(
        kinds_after(&fixture, planted),
        vec![
            "run_resumed",
            "task_dispatched",
            "attempt_started",
            "attempt_interrupted",
            "run_resumed",
            "task_dispatched",
            "attempt_started",
            "candidate_prepared",
            "task_candidate_created",
        ],
        "{tag}: the settlement, then the next generation's whole candidate sequence"
    );
    for phase in [HookPhase::Before, HookPhase::After] {
        assert!(
            observed
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .observed(site, phase),
            "{tag}: the next generation pins its own candidate ({phase})"
        );
    }
    let prepared = prepared_candidates_of(&fixture);
    let [candidate] = prepared.as_slice() else {
        panic!("{tag}: one candidate across the kill: {prepared:?}");
    };
    assert_eq!(candidate.generation, GenerationId(1), "{tag}");
    assert!(
        pins_of(&fixture).is_empty(),
        "{tag}: its pin is pruned with its promotion"
    );
    assert_replays_twice_equal(&fixture, &format!("{tag}: after the next step"));
}

const PROCESS_SPAWN_KILL_CHILD: &str = "engine::topology::recover::tests::process_spawn_kill_child";

fn a_kill_in_the_workers_spawn_converges_on_the_next_resume(coordinate: &str, tag: &str) {
    use crate::engine::topology::scaffold::KILL_CHILD_BOUND;
    use crate::workspace_manager::fixture::{died_by_abort, run_kill_child_within};

    let fixture = Fixture::healthy(tag);
    let planted = durable_kinds(&fixture).len();
    let Some(status) = run_kill_child_within(
        PROCESS_SPAWN_KILL_CHILD,
        &[
            ("UPSTROKE_TEST_KILL_ROOT", fixture.root.as_os_str()),
            (
                "UPSTROKE_TEST_KILL_COORDINATE",
                std::ffi::OsStr::new(coordinate),
            ),
        ],
        KILL_CHILD_BOUND,
    ) else {
        panic!(
            "{tag}: the kill child armed at `{coordinate}` did not end within \
             {KILL_CHILD_BOUND:?}, and was killed and reaped"
        );
    };
    assert!(
        died_by_abort(&status),
        "{tag}: the child did not die by the kill at `{coordinate}`: {status:?}"
    );
    let contained_only = coordinate == "AmbientJobJoined";
    assert_eq!(
        kinds_after(&fixture, planted),
        if contained_only {
            Vec::new()
        } else {
            vec!["run_resumed", "task_dispatched", "attempt_started"]
        },
        "{tag}: the durable prefix the kill left"
    );
    assert!(
        wait_for_cleanup_hold_release(&fixture.public()),
        "{tag}: the run's cleanup hold is still observed: nothing settled what the spawn left"
    );
    #[cfg(windows)]
    if let Ok(record) = std::fs::read_to_string(fixture.root.join(SPAWNED_WORKER_PID)) {
        let mut fields = record.split_whitespace();
        let pid: u32 = fields
            .next()
            .and_then(|field| field.parse().ok())
            .expect("the recorded pid");
        let created: u64 = fields
            .next()
            .and_then(|field| field.parse().ok())
            .expect("the recorded creation time");
        let deadline = std::time::Instant::now() + Duration::from_secs(20);
        while crate::agent::proc::process_alive(pid, created) {
            assert!(
                std::time::Instant::now() < deadline,
                "{tag}: the worker the dead coordinator spawned is still alive (pid {pid})"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    assert!(
        !rundir::is_running(&fixture.public()),
        "{tag}: the run lock went with the dead process"
    );

    let observed = harness();
    let mut hooks = HarnessTopologyHooks::new(Arc::clone(&observed));
    let (recovered, handle) = resume_as(
        &fixture,
        "01KZTCCCCCCCCCCCCCCCCCCCCC",
        &runtime_holding_the_record(),
        &mut hooks,
    )
    .expect("the next resume converges");
    assert_eq!(
        recovered.interrupted,
        usize::from(!contained_only),
        "{tag}: step (d) settles the attempt whose worker's spawn the kill took"
    );
    let runner = RecordingRunner::editing();
    let driven = drive_handle(
        &fixture,
        handle,
        &DriveSeams::default(),
        1,
        &runner,
        &mut hooks,
    );
    drop(hooks);
    assert!(
        matches!(
            driven.progress.first(),
            Some(Ok(Progress::Settled {
                key: ALPHA,
                accepted: true,
                ..
            }))
        ),
        "{tag}: the next attempt is accepted: {:?}",
        driven
            .progress
            .iter()
            .map(progress_shape)
            .collect::<Vec<_>>()
    );
    assert_replays_twice_equal(&fixture, tag);
}

#[test]
fn a_kill_after_the_workers_process_is_spawned_is_settled_and_the_next_resume_converges() {
    a_kill_in_the_workers_spawn_converges_on_the_next_resume("After", "spawn-kill-after");
}

#[cfg(unix)]
#[test]
fn a_kill_at_each_unix_point_of_the_workers_spawn_is_settled_by_the_reaper_and_the_next_resume_converges()
 {
    for point in [
        "ReaperStarted",
        "PreExecPgidAndRegister",
        "Exec",
        "Registered",
    ] {
        a_kill_in_the_workers_spawn_converges_on_the_next_resume(
            point,
            &format!("spawn-kill-{point}"),
        );
    }
}

#[cfg(windows)]
#[test]
fn a_kill_at_each_windows_point_of_the_workers_spawn_leaves_no_process_and_the_next_resume_converges()
 {
    for point in [
        "AmbientJobJoined",
        "CreatedSuspended",
        "PrivateJobAssigned",
        "Resumed",
    ] {
        a_kill_in_the_workers_spawn_converges_on_the_next_resume(
            point,
            &format!("spawn-kill-{point}"),
        );
    }
}

#[cfg(windows)]
#[test]
fn an_error_at_the_ambient_job_join_refuses_the_write_command_and_the_next_resume_converges() {
    let tag = "ambient-job-join-error";
    let fixture = Fixture::healthy(tag);
    let planted = durable_kinds(&fixture).len();
    let site = crate::runner::SPAWN_SITE;
    let point = SubEffectPoint::AmbientJobJoined;
    let mode = InjectionMode::ErrorReturn;
    let faulted = harness();
    faulted
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .arm(site, point, mode)
        .expect("the ambient join supports an error return");
    let mut hooks = crate::runner::HarnessHooks::new(Arc::clone(&faulted));
    let refused = crate::runner::host::contain_write_command(&mut hooks);
    drop(hooks);
    assert!(
        refused.is_err(),
        "{tag}: the write command refuses before the ambient join"
    );
    assert!(
        faulted
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .observed(site, HookPhase::Point { point, mode }),
        "{tag}: the armed point fired"
    );
    assert!(
        kinds_after(&fixture, planted).is_empty(),
        "{tag}: the refused command appended nothing"
    );

    let (_, handle) = resume_as(
        &fixture,
        "01KZTCCCCCCCCCCCCCCCCCCCCC",
        &runtime_holding_the_record(),
        &mut HarnessTopologyHooks::new(harness()),
    )
    .expect("the next resume converges");
    drop(handle);
    assert_eq!(kinds_after(&fixture, planted), vec!["run_resumed"], "{tag}");
    assert_replays_twice_equal(&fixture, tag);
}
