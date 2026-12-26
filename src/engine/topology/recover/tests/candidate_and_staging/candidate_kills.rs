#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::super::*;
use super::EffectKilledAt;

const CANDIDATE_SEQUENCE_KILL_CHILD: &str =
    "engine::topology::recover::tests::candidate_sequence_kill_child";

pub(in super::super) fn run_candidate_sequence_kill_child() {
    let root = PathBuf::from(
        crate::util::test_ambient::env_var("UPSTROKE_TEST_KILL_ROOT")
            .expect("the parent names the fixture root"),
    );
    let at = match crate::util::test_ambient::env_var("UPSTROKE_TEST_KILL_COORDINATE")
        .expect("the parent names the coordinate")
        .as_str()
    {
        "before-commit-tree" => (
            EffectSiteId::Object(ObjectSite::CandidateCommitTree),
            HookPhase::Before,
        ),
        "commit-tree-id-unread" => (
            EffectSiteId::Object(ObjectSite::CandidateCommitTree),
            HookPhase::Point {
                point: SubEffectPoint::IdUnread,
                mode: InjectionMode::Kill,
            },
        ),
        "before-candidate-pin" => (
            EffectSiteId::Ref(RefSite::PinCandidatePrepared),
            HookPhase::Before,
        ),
        "after-candidates-ref" => (
            EffectSiteId::Ref(RefSite::CreateCandidates),
            HookPhase::After,
        ),
        "before-candidates-ref" => (
            EffectSiteId::Ref(RefSite::CreateCandidates),
            HookPhase::Before,
        ),
        "after-candidate-pin" => (
            EffectSiteId::Ref(RefSite::PinCandidatePrepared),
            HookPhase::After,
        ),
        "before-candidate-pin-delete" => (
            EffectSiteId::Ref(RefSite::DeleteCandidatePin),
            HookPhase::Before,
        ),
        "after-candidate-pin-delete" => (
            EffectSiteId::Ref(RefSite::DeleteCandidatePin),
            HookPhase::After,
        ),
        "after-candidate-stage" => (
            EffectSiteId::Object(ObjectSite::CandidateStage),
            HookPhase::After,
        ),
        "before-candidate-write-tree" => (
            EffectSiteId::Object(ObjectSite::CandidateWriteTree),
            HookPhase::Before,
        ),
        "after-candidate-write-tree" => (
            EffectSiteId::Object(ObjectSite::CandidateWriteTree),
            HookPhase::After,
        ),
        "after-snapshot-commit-tree" => (
            EffectSiteId::Object(ObjectSite::SnapshotCommitTree),
            HookPhase::After,
        ),
        "snapshot-commit-tree-id-unread" => (
            EffectSiteId::Object(ObjectSite::SnapshotCommitTree),
            HookPhase::Point {
                point: SubEffectPoint::IdUnread,
                mode: InjectionMode::Kill,
            },
        ),
        "after-snapshot-intent" => (
            EffectSiteId::Snapshot(SnapshotSite::WriteIntent),
            HookPhase::After,
        ),
        "before-snapshot-add" => (EffectSiteId::Snapshot(SnapshotSite::Add), HookPhase::Before),
        "after-snapshot-add" => (EffectSiteId::Snapshot(SnapshotSite::Add), HookPhase::After),
        other => panic!("`{other}` is not a coordinate of the candidate sequence"),
    };
    let fixture = Fixture::adopted_by_a_kill_child(root, plan());
    let armed = harness();
    if let HookPhase::Point { point, mode } = at.1 {
        armed
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .arm(at.0, point, mode)
            .expect("the point supports a kill");
    }
    let mut hooks = EffectKilledAt::new(&armed, at);
    let driven = drive_as(
        &fixture,
        RESUMER,
        &runtime_holding_the_record(),
        &DriveSeams::default(),
        1,
        &RecordingRunner::editing(),
        &mut hooks,
    );
    panic!(
        "the kill at `{}` ({}) did not take this process: {:?}",
        at.0,
        at.1,
        driven
            .progress
            .iter()
            .map(progress_shape)
            .collect::<Vec<_>>()
    );
}

pub(in super::super) fn kill_the_candidate_sequence(
    fixture: &Fixture,
    coordinate: &str,
    tag: &str,
) -> usize {
    use crate::engine::topology::scaffold::KILL_CHILD_BOUND;
    use crate::workspace_manager::fixture::{died_by_abort, run_kill_child_within};

    let planted = durable_kinds(fixture).len();
    let Some(status) = run_kill_child_within(
        CANDIDATE_SEQUENCE_KILL_CHILD,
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
    assert!(
        !rundir::is_running(&fixture.public()),
        "{tag}: the run lock went with the dead process"
    );
    planted
}

fn unreachable_commit_subjects_of(fixture: &Fixture) -> Vec<String> {
    use crate::workspace_manager::fixture::git;

    crate::workspace_manager::unreachable_objects(&fixture.repo_root)
        .expect("fsck")
        .into_iter()
        .filter(|object| git(&fixture.repo_root, &["cat-file", "-t", object]) == "commit")
        .map(|commit| git(&fixture.repo_root, &["show", "-s", "--format=%s", &commit]))
        .collect()
}

#[track_caller]
fn assert_no_unreachable_commit_but_snapshot_inputs(fixture: &Fixture, tag: &str) {
    let subjects = unreachable_commit_subjects_of(fixture);
    assert!(
        subjects
            .iter()
            .all(|subject| subject == "upstroke: ephemeral snapshot input"),
        "{tag}: the only unreferenced commits are the judge's snapshot inputs: {subjects:?}"
    );
}

pub(in super::super) fn run_a_kill_before_the_candidate_commit_is_written_is_settled_interrupted_and_the_next_generation_writes_it()
 {
    use crate::engine::topology::candidate::{CandidateRecovery, recovery_for};
    use crate::topology::effects::{EntryPhase, ResumeAction};

    let tag = "kill-before-candidate-commit";
    let fixture = Fixture::healthy(tag);
    let planted = kill_the_candidate_sequence(&fixture, "before-commit-tree", tag);

    let site = EffectSiteId::Object(ObjectSite::CandidateCommitTree);
    let semantics = site.semantics(EntryPhase::Before);
    assert!(
        semantics.rows.is_empty(),
        "{tag}: nothing of `{site}` was performed, so no row holds anything ({:?})",
        semantics.rows
    );
    assert_eq!(semantics.action, ResumeAction::ResumeUnperformed, "{tag}");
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
    assert_no_unreachable_commit_but_snapshot_inputs(&fixture, tag);
    assert!(
        pins_of(&fixture).is_empty() && candidates_refs_of(&fixture).is_empty(),
        "{tag}: and no ref names one"
    );
    assert_eq!(
        recovery_for(&manager, RUN_ID, &replayed(&fixture), ALPHA).expect("classify"),
        CandidateRecovery {
            promotion: None,
            orphan_pin: None,
            settles_interrupted: true,
        },
        "{tag}: the unsettled attempt is owed an interrupted settlement and no object"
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
    assert!(
        !observed
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .observed(site, HookPhase::Before),
        "{tag}: the recovery writes no candidate commit of its own"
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
            "{tag}: the resumed incarnation performs `{site}` ({phase}) from the prefix in which \
             nothing was performed"
        );
    }
    let prepared = prepared_candidates_of(&fixture);
    assert_eq!(prepared.len(), 1, "{tag}: one candidate across the kill");
    let candidate = prepared.first().expect("the next generation's candidate");
    assert_eq!(candidate.generation, GenerationId(1), "{tag}");
    assert_eq!(
        candidates_refs_of(&fixture),
        vec![(
            candidate.candidate_ref.0.clone(),
            candidate.commit_sha.0.clone()
        )],
        "{tag}: R11 at the commit the next generation wrote"
    );
    assert!(pins_of(&fixture).is_empty(), "{tag}: its pin is pruned");
    assert_no_unreachable_commit_but_snapshot_inputs(&fixture, tag);
    assert!(
        recovery_for(&manager, RUN_ID, &replayed(&fixture), ALPHA)
            .expect("classify again")
            .is_empty(),
        "{tag}: nothing is owed after the recovery"
    );
    assert_replays_twice_equal(&fixture, tag);
}

pub(in super::super) fn a_kill_at_the_candidate_pins_deletion_converges_on_the_next_resume(
    phase: HookPhase,
) {
    use crate::engine::topology::candidate::recovery_for;
    use crate::topology::effects::{EntryPhase, ResourceRow, ResumeAction};
    use crate::topology::fold::GenerationClass;

    let pin_stands = phase == HookPhase::Before;
    let (tag, coordinate) = if pin_stands {
        (
            "kill-before-candidate-pin-delete",
            "before-candidate-pin-delete",
        )
    } else {
        (
            "kill-after-candidate-pin-delete",
            "after-candidate-pin-delete",
        )
    };
    let fixture = Fixture::healthy(tag);
    let planted = kill_the_candidate_sequence(&fixture, coordinate, tag);

    let site = EffectSiteId::Ref(RefSite::DeleteCandidatePin);
    let semantics = site.semantics(if pin_stands {
        EntryPhase::Before
    } else {
        EntryPhase::After
    });
    assert_eq!(
        (semantics.rows, semantics.action),
        if pin_stands {
            (vec![ResourceRow::R23], ResumeAction::ResumeUnperformed)
        } else {
            (vec![ResourceRow::R27], ResumeAction::ReclaimReleased)
        },
        "{tag}"
    );
    assert_eq!(
        kinds_after(&fixture, planted),
        vec![
            "run_resumed",
            "task_dispatched",
            "attempt_started",
            "candidate_prepared",
            "task_candidate_created",
        ],
        "{tag}: the candidate is created and queued, and nothing follows its queue position"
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
        pin_stands.then(|| commit.clone()),
        "{tag}: R23: the pin stands at the recorded commit before its deletion and is gone after"
    );
    assert_eq!(
        candidate_pins_on_disk(&fixture).len(),
        usize::from(pin_stands),
        "{tag}: and Git lists no other candidate-prepared pin"
    );
    assert!(
        !crate::workspace_manager::unreachable_objects(&fixture.repo_root)
            .expect("fsck")
            .contains(&commit),
        "{tag}: the candidates ref keeps the commit reachable with or without the pin"
    );
    let manager = fixture.manager();
    let slot = crate::engine::topology::dispatch::task_slot(ALPHA, GEN);
    let worktree = manager.slot_path(&slot);
    assert!(
        worktree.is_dir() && manager.intents().expect("intents").contains(&slot),
        "{tag}: the deletion comes before the reclaim: the generation's worktree and intent stand"
    );
    let fold = replayed(&fixture);
    assert_eq!(
        fold.task(ALPHA)
            .and_then(|task| task.generations.last())
            .map(|generation| generation.class.clone()),
        Some(GenerationClass::Closed),
        "{tag}: `task_candidate_created` closed the generation"
    );
    let recovery = recovery_for(&manager, RUN_ID, &fold, ALPHA).expect("classify");
    assert!(
        !recovery.settles_interrupted && recovery.orphan_pin.is_none(),
        "{tag}: {recovery:?}"
    );
    assert_eq!(
        recovery.promotion.is_some(),
        pin_stands,
        "{tag}: a standing pin is an unfinished promotion, and a deleted one owes nothing: \
         {recovery:?}"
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
        if pin_stands { vec![ALPHA] } else { Vec::new() },
        "{tag}: step (f) finishes the promotion a standing pin leaves unfinished"
    );
    assert_eq!(recovered.interrupted, 0, "{tag}: nothing is in flight");
    {
        let seen = observed.lock().unwrap_or_else(PoisonError::into_inner);
        for entered in [HookPhase::Before, HookPhase::After] {
            assert_eq!(
                seen.count(site, entered),
                u32::from(pin_stands),
                "{tag}: the resume deletes the pin once from the prefix in which it stands, and \
                 adopts the deletion the dead incarnation completed ({entered})"
            );
        }
        assert_eq!(
            seen.count(
                EffectSiteId::Ref(RefSite::CreateCandidates),
                HookPhase::Before
            ),
            0,
            "{tag}: and creates no candidates ref: the one that stands is adopted"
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
        "{tag}: the recovery appends its `run_resumed` and no second queue position"
    );
    assert_eq!(
        candidates_refs_of(&fixture),
        vec![(candidate.candidate_ref.0.clone(), commit.clone())],
        "{tag}: R11 is not moved"
    );
    assert!(pins_of(&fixture).is_empty(), "{tag}: no pin stands");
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
        "{tag}: the queued candidate integrates: {:?}",
        driven
            .progress
            .iter()
            .map(progress_shape)
            .collect::<Vec<_>>()
    );
    assert_eq!(
        ref_target(&fixture, fixture.started.integration_ref.as_str()),
        Some(commit),
        "{tag}: the integration ref is at the candidate the dead incarnation created"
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
pub(in super::super) enum AttemptResidue {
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

pub(in super::super) fn a_kill_inside_the_attempt_is_settled_interrupted_by_the_next_resume_which_reclaims_what_it_left(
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
