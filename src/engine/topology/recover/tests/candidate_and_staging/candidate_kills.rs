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
        std::env::var("UPSTROKE_TEST_KILL_ROOT").expect("the parent names the fixture root"),
    );
    let at = match std::env::var("UPSTROKE_TEST_KILL_COORDINATE")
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
