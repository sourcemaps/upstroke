#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::super::*;

pub(in super::super) fn plant_staging_intent(fixture: &Fixture, sequence: u32) {
    let manager = fixture.manager();
    let mut hooks = HarnessTopologyHooks::new(harness()).recording_durability();
    manager
        .write_intent(
            hooks.effects(),
            &crate::engine::topology::integrate::staging_slot(crate::topology::events::SequenceId(
                sequence,
            )),
        )
        .expect("plant a staging intent");
}

pub(in super::super) fn plant_staging_worktree(
    fixture: &Fixture,
    sequence: u32,
    head: &str,
) -> PathBuf {
    plant_staging_intent(fixture, sequence);
    let manager = fixture.manager();
    let mut hooks = HarnessTopologyHooks::new(harness()).recording_durability();
    manager
        .add_worktree(
            hooks.effects(),
            &crate::engine::topology::integrate::staging_slot(crate::topology::events::SequenceId(
                sequence,
            )),
            head,
        )
        .expect("plant a staging worktree")
}

pub(in super::super) fn plant_snapshot(fixture: &Fixture, sequence: u64, commit: &str) -> PathBuf {
    let snapshot = fixture
        .manager()
        .add_snapshot(
            &mut crate::workspace_manager::NoHooks,
            &crate::workspace_manager::SnapshotName::integration(sequence),
            &crate::workspace_manager::SnapshotInput::Commit(
                crate::workspace_manager::ObjectId::new(commit.to_owned()).expect("an object id"),
            ),
        )
        .expect("plant a snapshot");
    snapshot.path().to_path_buf()
}

pub(in super::super) fn plant_stale_verification(
    fixture: &Fixture,
) -> (crate::topology::events::CandidateRef, CommitSha, GitRef) {
    use crate::workspace_manager::fixture::git;
    let head = plant_published_beta(fixture);
    let planted = plant_queued_candidate_events(fixture);

    let proposal = commit_on(
        fixture,
        head.as_str(),
        "candidate.txt",
        "the candidate edit\n",
        "upstroke: proposal s1",
    );
    let pin = crate::engine::topology::integrate::prepared_pin_ref(
        RUN_ID,
        crate::topology::events::SequenceId(1),
    );
    git(
        &fixture.repo_root,
        &["update-ref", pin.as_str(), proposal.as_str()],
    );
    plant_staging_worktree(fixture, 1, proposal.as_str());

    append_events(
        fixture,
        &[TopologyEventBody::MergeVerificationStarted {
            data: crate::topology::events::MergeVerificationStarted {
                sequence: crate::topology::events::SequenceId(1),
                candidate: planted.candidate.clone(),
                basis: crate::topology::events::VerificationBasis::StaleClean {
                    prepared_ref: pin.clone(),
                },
                expected_head: head.clone(),
                proposed_sha: proposal.clone(),
            },
        }],
    );
    (planted.candidate, head, pin)
}

pub(in super::super) fn interrupted_sequences(fixture: &Fixture) -> Vec<u32> {
    TopologyFold::parse_log(&fixture.log_bytes())
        .expect("the log parses")
        .into_iter()
        .filter_map(|event| match event.body {
            TopologyEventBody::MergeVerificationInterrupted { data } => Some(data.sequence.0),
            _ => None,
        })
        .collect()
}

pub(in super::super) fn plant_stale_queued_candidate(
    fixture: &Fixture,
) -> (PlantedTransaction, CommitSha) {
    let head = plant_published_beta(fixture);
    let planted = plant_queued_candidate_events(fixture);
    (planted, head)
}

pub(in super::super) fn worktree_git_dir(worktree: &Path) -> PathBuf {
    PathBuf::from(crate::workspace_manager::fixture::git(
        worktree,
        &["rev-parse", "--absolute-git-dir"],
    ))
}

pub(in super::super) fn assert_staging_residue_reclaimed(
    fixture: &Fixture,
    staging: &Path,
    handle: &RunHandle,
) {
    assert!(
        !staging.exists(),
        "the staging worktree was removed with force"
    );
    assert!(
        fixture.manager().intents().expect("intents").is_empty(),
        "the staging intent was reclaimed"
    );
    assert!(
        fixture
            .manager()
            .refs_under(&format!(
                "{}/{RUN_ID}/prepared/",
                crate::engine::topology::candidate::RUN_REF_ROOT
            ))
            .expect("refs")
            .is_empty(),
        "no pin was created for a sequence that never started"
    );
    assert!(handle.fold.transaction().is_none());
    assert_eq!(
        handle.fold.task_state(ALPHA),
        Some(TaskState::AwaitingMerge),
        "the candidate is still queued: nothing was recorded for the interrupted pick"
    );
    assert!(
        merged_sequences(fixture) == vec![0] && interrupted_sequences(fixture).is_empty(),
        "only BETA's publication is recorded"
    );
}

#[track_caller]
pub(in super::super) fn assert_the_candidate_integrates_under_the_next_sequence_on_the_moved_head(
    fixture: &Fixture,
    driven: &Driven,
    head: &CommitSha,
    tag: &str,
) {
    assert!(
        matches!(
            driven.progress.first(),
            Some(Ok(Progress::Integrated {
                key: ALPHA,
                sequence: crate::topology::events::SequenceId(1),
                ..
            }))
        ),
        "{tag}: the stale candidate integrates under sequence 1: {:?}",
        driven.progress
    );
    let published =
        ref_target(fixture, fixture.started.integration_ref.as_str()).expect("the ref moved");
    assert_eq!(
        crate::workspace_manager::fixture::git(
            &fixture.repo_root,
            &["rev-parse", &format!("{published}^")]
        ),
        head.0,
        "{tag}: the proposal sits on the moved head"
    );
    assert!(
        fixture.manager().intents().expect("intents").is_empty(),
        "{tag}: nothing of the staging path is left after the publication"
    );
    assert_eq!(merged_sequences(fixture), vec![0, 1], "{tag}");
    let (once, events) = replayed_with_events(fixture);
    let twice = TopologyFold::replay(fixture.inputs(), &events).expect("replays again");
    assert_eq!(once.state(), twice.state(), "{tag}: replay twice equal");
}

pub(in super::super) fn kinds_after(fixture: &Fixture, planted: usize) -> Vec<String> {
    durable_kinds(fixture).into_iter().skip(planted).collect()
}

pub(in super::super) fn prepared_candidates_of(
    fixture: &Fixture,
) -> Vec<crate::topology::events::CandidatePrepared> {
    TopologyFold::parse_log(&fixture.log_bytes())
        .expect("the log parses")
        .into_iter()
        .filter_map(|event| match event.body {
            TopologyEventBody::CandidatePrepared { data } => Some(*data),
            _ => None,
        })
        .collect()
}

#[track_caller]
pub(in super::super) fn assert_replays_twice_equal(fixture: &Fixture, tag: &str) {
    let (once, events) = replayed_with_events(fixture);
    let twice = TopologyFold::replay(fixture.inputs(), &events).expect("replays again");
    assert_eq!(once.state(), twice.state(), "{tag}: replay twice equal");
}

/// Whether Git lists `worktree` among the repository's registered worktrees: a
/// settlement that removes only the intent, or the directory by hand, leaves the
/// registration behind.
pub(in super::super) fn registered_with_git(
    manager: &crate::workspace_manager::WorkspaceManager,
    worktree: &Path,
) -> bool {
    manager
        .worktree_records()
        .expect("worktree records")
        .iter()
        .any(|record| {
            record.path().file_name() == worktree.file_name()
                && match (record.path().parent(), worktree.parent()) {
                    (Some(listed), Some(wanted)) => crate::util::same_path(listed, wanted),
                    _ => false,
                }
        })
}

pub(in super::super) fn object_present(fixture: &Fixture, object: &str) -> bool {
    crate::workspace_manager::fixture::git_out(&fixture.repo_root, &["cat-file", "-e", object])
        .status
        .success()
}

pub(in super::super) fn staging(sequence: u32) -> crate::workspace_manager::Slot {
    crate::engine::topology::integrate::staging_slot(crate::topology::events::SequenceId(sequence))
}
