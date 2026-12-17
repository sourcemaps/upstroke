#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

pub(super) fn plant_staging_intent(fixture: &Fixture, sequence: u32) {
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

pub(super) fn plant_staging_worktree(fixture: &Fixture, sequence: u32, head: &str) -> PathBuf {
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

pub(super) fn plant_snapshot(fixture: &Fixture, sequence: u64, commit: &str) -> PathBuf {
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

pub(super) fn plant_stale_verification(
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

pub(super) fn interrupted_sequences(fixture: &Fixture) -> Vec<u32> {
    TopologyFold::parse_log(&fixture.log_bytes())
        .expect("the log parses")
        .into_iter()
        .filter_map(|event| match event.body {
            TopologyEventBody::MergeVerificationInterrupted { data } => Some(data.sequence.0),
            _ => None,
        })
        .collect()
}

pub(super) fn plant_stale_queued_candidate(fixture: &Fixture) -> (PlantedTransaction, CommitSha) {
    let head = plant_published_beta(fixture);
    let planted = plant_queued_candidate_events(fixture);
    (planted, head)
}

pub(super) fn worktree_git_dir(worktree: &Path) -> PathBuf {
    PathBuf::from(crate::workspace_manager::fixture::git(
        worktree,
        &["rev-parse", "--absolute-git-dir"],
    ))
}

pub(super) fn assert_staging_residue_reclaimed(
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

fn plant_a_budget_stopped_run_whose_finalization_pruned_the_root(
    tag: &str,
) -> (Fixture, crate::topology::events::CandidateRef) {
    use crate::workspace_manager::fixture::git;

    let fixture = Fixture::build(
        tag,
        Damage {
            two_tasks: true,
            extra: vec![
                dispatched(),
                attempt_started(1),
                attempt_finished(
                    1,
                    AttemptSettlement::Closed {
                        transition: SettlementTransition::Retry,
                        lease: LeaseDisposition::PredictedReleased,
                    },
                ),
            ],
            ..Damage::default()
        },
    );
    let beta = plant_queued_beta(&fixture);
    git(
        &fixture.repo_root,
        &[
            "update-ref",
            fixture.started.integration_ref.as_str(),
            fixture.base_sha.as_str(),
        ],
    );
    let names = crate::engine::topology::candidate::CandidateNames::of(RUN_ID, BETA, GEN);
    assert!(
        ref_target(&fixture, names.prepared_ref.as_str()).is_some(),
        "{tag}: beta's candidate-prepared pin stands before the budget stop"
    );
    let stopped = drive(
        &fixture,
        &DriveSeams {
            run_ceiling_usd: Some(0.000_001),
            ..DriveSeams::default()
        },
        2,
    );
    let shapes: Vec<String> = stopped.progress.iter().map(progress_shape).collect();
    assert!(
        matches!(
            stopped.progress.get(1),
            Some(Ok(Progress::Finished {
                outcome: RunOutcome::BudgetExceeded,
                execution_root_removed: true,
                ..
            }))
        ),
        "{tag}: the run ends BudgetExceeded and finalization removes the execution root: {shapes:?}"
    );
    assert!(
        !fixture.manager().execution_root().exists(),
        "{tag}: the durable state the next resume starts from has no execution root"
    );
    assert_eq!(
        ref_target(&fixture, names.prepared_ref.as_str()),
        None,
        "{tag}: finalization pruned beta's candidate-prepared pin (R23)"
    );
    assert_eq!(
        ref_target(&fixture, beta.candidate_ref.as_str()).as_deref(),
        Some(beta.commit_sha.as_str()),
        "{tag}: the authoritative candidates ref stands (R11)"
    );
    (fixture, beta)
}

#[track_caller]
fn assert_the_resume_integrates_the_queued_candidate(
    fixture: &Fixture,
    beta: &crate::topology::events::CandidateRef,
    resumed: &Driven,
    tag: &str,
) {
    let shapes: Vec<String> = resumed.progress.iter().map(progress_shape).collect();
    assert!(
        resumed
            .progress
            .iter()
            .any(|step| matches!(step, Ok(Progress::Integrated { key, .. }) if *key == BETA)),
        "{tag}: the resume publishes the queued candidate without its pruned pin: {shapes:?}"
    );
    assert_eq!(
        ref_target(fixture, fixture.started.integration_ref.as_str()).as_deref(),
        Some(beta.commit_sha.as_str()),
        "{tag}: the integration ref is at beta's candidate commit"
    );
    let (once, events) = replayed_with_events(fixture);
    let twice = TopologyFold::replay(fixture.inputs(), &events).expect("replays again");
    assert_eq!(once.state(), twice.state(), "{tag}: replay twice equal");
}

pub(super) fn run_a_resume_after_finalization_pruned_the_execution_root_and_the_pins_recreates_the_root_and_integrates_the_queued_candidate()
 {
    let tag = "pruned-root-and-pins";
    let (fixture, beta) = plant_a_budget_stopped_run_whose_finalization_pruned_the_root(tag);
    let observed = harness();
    let mut hooks = HarnessTopologyHooks::new(Arc::clone(&observed));
    let resumed = drive_hooked(
        &fixture,
        &DriveSeams {
            run_ceiling_usd: Some(10.0),
            ..DriveSeams::default()
        },
        6,
        &mut hooks,
    );
    drop(hooks);
    let create_root = EffectSiteId::Worktree(WorktreeSite::CreateExecutionRoot);
    for phase in [HookPhase::Before, HookPhase::After] {
        assert!(
            observed
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .observed(create_root, phase),
            "{tag}: the resume recreates the pruned root through `{create_root}` ({phase})"
        );
    }
    assert_the_resume_integrates_the_queued_candidate(&fixture, &beta, &resumed, tag);
}

pub(super) fn run_a_fault_after_the_execution_root_is_recreated_leaves_the_root_and_the_next_resume_adopts_it()
 {
    let tag = "root-recreated-then-faulted";
    let (fixture, beta) = plant_a_budget_stopped_run_whose_finalization_pruned_the_root(tag);
    let create_root = EffectSiteId::Worktree(WorktreeSite::CreateExecutionRoot);
    let before = fixture.log_bytes();

    let faulted = harness();
    let mut armed = ArmedFinalization::new(&faulted, (create_root, HookPhase::After));
    let error = message(
        &resume_with_real_refs_hooked(&fixture, &mut armed)
            .expect_err("the fault after the root's creation ends the resume"),
    );
    drop(armed);
    assert!(
        error.contains(&format!("{create_root}")) && error.contains("after"),
        "{tag}: the injected error is the one returned: {error}"
    );
    assert!(
        faulted
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .observed(create_root, HookPhase::After),
        "{tag}: the armed coordinate was reached"
    );
    assert!(
        fixture.manager().execution_root().is_dir(),
        "{tag}: the root the funnel created stands (R18)"
    );
    assert_eq!(
        fixture.log_bytes(),
        before,
        "{tag}: nothing was appended before the fault"
    );

    let observed = harness();
    let mut hooks = HarnessTopologyHooks::new(Arc::clone(&observed));
    let resumed = drive_hooked(
        &fixture,
        &DriveSeams {
            run_ceiling_usd: Some(10.0),
            ..DriveSeams::default()
        },
        6,
        &mut hooks,
    );
    drop(hooks);
    assert_eq!(
        observed
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .count(create_root, HookPhase::Before),
        0,
        "{tag}: the next resume adopts the root the faulted one created and does not create it \
         again"
    );
    assert_the_resume_integrates_the_queued_candidate(&fixture, &beta, &resumed, tag);
}

#[track_caller]
pub(super) fn assert_the_candidate_integrates_under_the_next_sequence_on_the_moved_head(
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

pub(super) fn run_a_resume_over_a_stale_queued_candidate_with_nothing_staged_takes_the_staging_path_and_publishes_the_proposal()
 {
    let tag = "stale-nothing-staged";
    let fixture = Fixture::build(
        tag,
        Damage {
            two_tasks: true,
            ..Damage::default()
        },
    );
    the_runs_first_resume_by_an_incarnation_that_then_dies(&fixture, tag);
    let (_planted, head) = plant_stale_queued_candidate(&fixture);
    prune_the_planted_candidate_pins(&fixture, &[ALPHA, BETA], tag);
    assert_the_creation_prefix_is_complete(&fixture, tag);
    assert!(
        fixture.manager().intents().expect("intents").is_empty(),
        "{tag}: the durable prefix stages nothing: no staging intent, no staging worktree"
    );
    assert_eq!(
        ref_target(
            &fixture,
            crate::engine::topology::integrate::prepared_pin_ref(
                RUN_ID,
                crate::topology::events::SequenceId(1)
            )
            .as_str()
        ),
        None,
        "{tag}: and no prepared pin for the next sequence"
    );
    assert_eq!(merged_sequences(&fixture), vec![0], "{tag}");

    let observed = harness();
    let mut hooks = HarnessTopologyHooks::new(Arc::clone(&observed));
    let driven = drive_hooked(&fixture, &DriveSeams::default(), 1, &mut hooks);
    drop(hooks);
    assert_no_repair_of_the_creation_prefix(&observed, tag);
    for (site, phase) in [
        (
            EffectSiteId::Worktree(WorktreeSite::WriteStagingIntent),
            HookPhase::Before,
        ),
        (
            EffectSiteId::Worktree(WorktreeSite::WriteStagingIntent),
            HookPhase::After,
        ),
        (
            EffectSiteId::Worktree(WorktreeSite::AddStaging),
            HookPhase::After,
        ),
        (
            EffectSiteId::Object(ObjectSite::ProposalCherryPick),
            HookPhase::After,
        ),
        (EffectSiteId::Ref(RefSite::PinPrepared), HookPhase::After),
    ] {
        assert!(
            observed
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .observed(site, phase),
            "{tag}: the resumed step takes the staging path through `{site}` ({phase})"
        );
    }
    assert_the_candidate_integrates_under_the_next_sequence_on_the_moved_head(
        &fixture, &driven, &head, tag,
    );
}

pub(super) fn run_a_clean_staging_worktree_left_at_the_integration_head_is_reclaimed_and_the_candidate_integrates()
 {
    let tag = "clean-staging-left";
    let fixture = Fixture::build(
        tag,
        Damage {
            two_tasks: true,
            ..Damage::default()
        },
    );
    the_runs_first_resume_by_an_incarnation_that_then_dies(&fixture, tag);
    let (_planted, head) = plant_stale_queued_candidate(&fixture);
    prune_the_planted_candidate_pins(&fixture, &[ALPHA, BETA], tag);
    let staging = plant_staging_worktree(&fixture, 1, head.as_str());
    assert_the_creation_prefix_is_complete(&fixture, tag);
    let site = EffectSiteId::Object(ObjectSite::ProposalCherryPick);
    let target = crate::workspace_manager::ResidueTarget::new(&fixture.repo_root)
        .at(&staging)
        .from_base(head.as_str());
    assert_eq!(
        crate::workspace_manager::classify_object_residue(site, &target).expect("classified"),
        crate::topology::effects::ObjectResidue::None,
        "{tag}: the staging worktree stands at the integration head with nothing cherry-picked \
         into it: `Worktree.AddStaging`'s after phase, `{site}`'s before phase"
    );

    let recovery = harness();
    let (_, handle) = resume_with_real_refs(&fixture, &recovery)
        .expect("the resume reclaims the clean staging worktree rather than refusing");
    assert_no_repair_of_the_creation_prefix(&recovery, tag);
    assert_staging_residue_reclaimed(&fixture, &staging, &handle);
    drop(handle);

    let driven = drive(&fixture, &DriveSeams::default(), 1);
    assert_the_candidate_integrates_under_the_next_sequence_on_the_moved_head(
        &fixture, &driven, &head, tag,
    );
}

const CANDIDATE_SEQUENCE_KILL_CHILD: &str =
    "engine::topology::recover::tests::candidate_sequence_kill_child";

struct EffectKilledAt {
    inner: HarnessTopologyHooks,
    effects: KillingEffects,
}

struct KillingEffects {
    inner: crate::workspace_manager::HarnessEffects,
    harness: Arc<Mutex<HookHarness>>,
    at: (EffectSiteId, HookPhase),
}

impl EffectKilledAt {
    pub(super) fn new(harness: &Arc<Mutex<HookHarness>>, at: (EffectSiteId, HookPhase)) -> Self {
        Self {
            inner: HarnessTopologyHooks::new(Arc::clone(harness)),
            effects: KillingEffects {
                inner: crate::workspace_manager::HarnessEffects::new(Arc::clone(harness)),
                harness: Arc::clone(harness),
                at,
            },
        }
    }
}

impl crate::workspace_manager::EffectHooks for KillingEffects {
    fn phase(&mut self, site: EffectSiteId, phase: HookPhase) -> Injection {
        let answered = self.inner.phase(site, phase);
        if (site, phase) == self.at {
            crate::observations::Exported::new(Arc::clone(&self.harness)).carried(Injection::Kill)
        } else {
            answered
        }
    }

    fn refusal_cause(&self) -> Option<String> {
        self.inner.refusal_cause()
    }
}

impl TopologyHooks for EffectKilledAt {
    fn effects(&mut self) -> &mut dyn crate::workspace_manager::EffectHooks {
        &mut self.effects
    }

    fn rundir(&mut self) -> &mut dyn rundir::RunDirHooks {
        self.inner.rundir()
    }

    fn events(&mut self) -> &mut dyn crate::events::log::EventHooks {
        self.inner.events()
    }

    fn container(&mut self) -> &mut dyn crate::runner::container::ContainerHooks {
        self.inner.container()
    }

    fn spawn(&mut self) -> &mut dyn crate::agent::proc::SpawnHooks {
        self.inner.spawn()
    }

    fn folded(&mut self, fold: &TopologyFold, events: &[TopologyEvent]) {
        self.inner.folded(fold, events);
    }
}

pub(super) fn run_candidate_sequence_kill_child() {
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

pub(super) fn kill_the_candidate_sequence(fixture: &Fixture, coordinate: &str, tag: &str) -> usize {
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

pub(super) fn kinds_after(fixture: &Fixture, planted: usize) -> Vec<String> {
    durable_kinds(fixture).into_iter().skip(planted).collect()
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

pub(super) fn prepared_candidates_of(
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
pub(super) fn assert_replays_twice_equal(fixture: &Fixture, tag: &str) {
    let (once, events) = replayed_with_events(fixture);
    let twice = TopologyFold::replay(fixture.inputs(), &events).expect("replays again");
    assert_eq!(once.state(), twice.state(), "{tag}: replay twice equal");
}

/// Whether Git lists `worktree` among the repository's registered worktrees: a
/// settlement that removes only the intent, or the directory by hand, leaves the
/// registration behind.
pub(super) fn registered_with_git(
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

pub(super) fn run_a_kill_before_the_candidate_commit_is_written_is_settled_interrupted_and_the_next_generation_writes_it()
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

pub(super) fn object_present(fixture: &Fixture, object: &str) -> bool {
    crate::workspace_manager::fixture::git_out(&fixture.repo_root, &["cat-file", "-e", object])
        .status
        .success()
}

pub(super) fn a_kill_at_the_candidate_pins_deletion_converges_on_the_next_resume(phase: HookPhase) {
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

pub(super) fn run_staging_path_kill_child() {
    let root = PathBuf::from(
        std::env::var("UPSTROKE_TEST_KILL_ROOT").expect("the parent names the fixture root"),
    );
    let at = match std::env::var("UPSTROKE_TEST_KILL_COORDINATE")
        .expect("the parent names the coordinate")
        .as_str()
    {
        "before-prepared-pin" => (EffectSiteId::Ref(RefSite::PinPrepared), HookPhase::Before),
        "after-staging-intent" => (
            EffectSiteId::Worktree(WorktreeSite::WriteStagingIntent),
            HookPhase::After,
        ),
        "before-staging-add" => (
            EffectSiteId::Worktree(WorktreeSite::AddStaging),
            HookPhase::Before,
        ),
        "after-prepared-pin" => (EffectSiteId::Ref(RefSite::PinPrepared), HookPhase::After),
        other => panic!("`{other}` is not a coordinate of the staging path"),
    };
    let fixture = Fixture::adopted_by_a_kill_child(root, plan_with(true));
    let mut hooks = EffectKilledAt::new(&harness(), at);
    let driven = drive_hooked(&fixture, &DriveSeams::default(), 1, &mut hooks);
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

pub(super) fn staging(sequence: u32) -> crate::workspace_manager::Slot {
    crate::engine::topology::integrate::staging_slot(crate::topology::events::SequenceId(sequence))
}

/// A lineage member's prepared candidate: it widens its lineage by the region
/// its diff touched and takes no lease of its own.
fn lineage_candidate_prepared(
    fixture: &Fixture,
    key: TaskKey,
    root: TaskKey,
    commit: &CommitSha,
    tree: &CommitSha,
    names: &crate::engine::topology::candidate::CandidateNames,
    paths: &[&str],
) -> TopologyEventBody {
    let first = paths.first().expect("a candidate touches a path");
    let TopologyEventBody::CandidatePrepared { mut data } =
        candidate_prepared_for(fixture, key, commit, tree, names, first)
    else {
        panic!("candidate_prepared_for builds a candidate_prepared")
    };
    let region = PathSet::Prefixes {
        paths: paths
            .iter()
            .map(|path| GitPath((*path).to_owned()))
            .collect(),
    };
    data.actual_paths = region.clone();
    data.lease_effect = crate::topology::events::CandidateLeaseEffect::WidensLineage {
        root,
        paths: region,
    };
    TopologyEventBody::CandidatePrepared { data }
}

/// A commit on `parent` editing several files: `commit_on` for more than one.
fn commit_editing(
    fixture: &Fixture,
    parent: &str,
    files: &[(&str, &str)],
    message: &str,
) -> CommitSha {
    use crate::workspace_manager::fixture::{git, write_file};
    let repo = &fixture.repo_root;
    for (file, content) in files {
        write_file(&repo.join(file), content.as_bytes());
        git(repo, &["add", "--", file]);
    }
    let tree = git(repo, &["write-tree"]);
    let commit = git(repo, &["commit-tree", &tree, "-p", parent, "-m", message]);
    for (file, _) in files {
        git(repo, &["rm", "-q", "-f", "--", file]);
    }
    CommitSha(commit)
}

fn remove_packed_refs_lock_residue(git_dir: &Path) -> Option<PathBuf> {
    let packed = git_dir.join("packed-refs.lock");
    packed.exists().then(|| {
        crate::workspace_manager::fixture::remove_file(&packed);
        packed
    })
}

fn child_outran_the_kill(status: &std::process::ExitStatus) -> bool {
    status.success()
}

pub(super) fn run_a_checkouts_deletion_is_made_durable_before_its_intent_is_removed() {
    use crate::topology::effects::{LockSite, SnapshotSite};
    for (outcome, alpha) in [
        (RunOutcome::Complete, AlphaEnd::Published),
        (RunOutcome::Halted, AlphaEnd::Queued),
    ] {
        let planted = plant_finished_run_with(
            &format!("scrub-durable-{}", outcome_short(&outcome)),
            outcome.clone(),
            alpha,
            FinishedResidue {
                snapshot: true,
                staging: true,
                prepared_pin: true,
            },
        );
        let fixture = &planted.fixture;
        let plain = |path: &Path| -> PathBuf {
            let shown = path.to_string_lossy();
            PathBuf::from(shown.strip_prefix(r"\\?\").unwrap_or(&shown))
        };
        let canonical = |path: &Path| {
            plain(&std::fs::canonicalize(path).expect("the checkout exists before the resume"))
        };
        let parent_of =
            |checkout: &Path| canonical(checkout.parent().expect("a slot has a parent directory"));
        let slots = [
            (
                "beta's task worktree",
                EffectSiteId::Worktree(WorktreeSite::Remove),
                EffectSiteId::Worktree(WorktreeSite::RemoveIntent),
                parent_of(&planted.beta_worktree),
                canonical(&planted.beta_worktree),
            ),
            (
                "the snapshot",
                EffectSiteId::Snapshot(SnapshotSite::Remove),
                EffectSiteId::Snapshot(SnapshotSite::RemoveIntent),
                parent_of(planted.snapshot.as_deref().expect("planted")),
                canonical(planted.snapshot.as_deref().expect("planted")),
            ),
            (
                "the staging worktree",
                EffectSiteId::Worktree(WorktreeSite::RemoveStaging),
                EffectSiteId::Worktree(WorktreeSite::RemoveStagingIntent),
                parent_of(planted.staging.as_deref().expect("planted")),
                canonical(planted.staging.as_deref().expect("planted")),
            ),
        ];
        let runtime = runtime_holding_the_record();
        let certifies = AlwaysCertifies;
        let given = Given::healthy(fixture, &runtime, &certifies);
        let harness = harness();
        let mut hooks = BarrierHooks::armed(
            &harness,
            (EffectSiteId::Lock(LockSite::Release), HookPhase::After),
            Injection::Proceed,
        );
        let (result, _) = resume_with(fixture, &mut hooks, &given);
        let text = message(&result.expect_err("the resume finalizes then refuses"));
        assert!(text.contains("already finished as"), "{outcome:?}: {text}");
        let timeline = hooks.timeline();
        let records = hooks.ledger_records();
        let position = |site: EffectSiteId, phase: HookPhase| {
            timeline
                .iter()
                .position(|seen| seen.site == site && seen.phase == phase)
                .unwrap_or_else(|| {
                    panic!("{outcome:?}: `{site}`/{phase} was not reached: {timeline:?}")
                })
        };
        for (label, remove, remove_intent, parent, checkout) in &slots {
            let before = position(*remove, HookPhase::Before);
            let after = position(*remove, HookPhase::After);
            let intent = position(*remove_intent, HookPhase::Before);
            assert!(
                before < after && after < intent,
                "{outcome:?}/{label}: the removal's two phases precede the intent's removal: \
                 {timeline:?}"
            );
            let synced_at = |index: usize| {
                timeline[index]
                    .synced_dirs
                    .iter()
                    .any(|dir| plain(dir) == *parent)
            };
            assert!(
                !synced_at(before),
                "{outcome:?}/{label}: the checkout's directory was not yet synced when its \
                 removal began: {:?}",
                timeline[before].synced_dirs
            );
            assert!(
                synced_at(after),
                "{outcome:?}/{label}: the checkout's directory ({}) was synced inside the \
                 removal's site, before its after phase — the deletion durable before the funnel \
                 returned: {:?}",
                parent.display(),
                timeline[after].synced_dirs
            );
            assert!(
                synced_at(intent),
                "{outcome:?}/{label}: and therefore before the intent that names the checkout \
                 was removed"
            );
            let barrier = records
                .iter()
                .find(|record| {
                    record.step == crate::util::DurableStep::SyncedDirectory
                        && plain(&record.path) == *parent
                        && record
                            .entry
                            .as_ref()
                            .is_some_and(|entry| plain(&entry.path) == *checkout)
                })
                .unwrap_or_else(|| {
                    panic!(
                        "{outcome:?}/{label}: the checkout's directory was synced with the \
                         checkout itself observed in the statement before the barrier: {records:?}"
                    )
                });
            assert_eq!(
                barrier.entry.as_ref().map(|entry| entry.present),
                Some(false),
                "{outcome:?}/{label}: at the instant of the barrier the checkout was already \
                 gone — the sync followed the deletion, not the other way round"
            );
        }
        assert_finalized(&planted, &outcome, "after the resume");
    }
}

pub(super) fn run_a_failed_checkout_barrier_is_retried_before_its_intent_is_removed() {
    for outcome in [RunOutcome::Complete, RunOutcome::Halted] {
        let planted = plant_finished_run(
            &format!("checkout-barrier-retry-{}", outcome_short(&outcome)),
            outcome.clone(),
        );
        let fixture = &planted.fixture;
        let runtime = runtime_holding_the_record();
        let certifies = AlwaysCertifies;
        let given = Given::healthy(fixture, &runtime, &certifies);
        let parent = planted
            .beta_worktree
            .parent()
            .expect("a checkout has a parent directory")
            .to_path_buf();
        let fault = crate::util::fail_barriers_at(&parent);
        for attempt in 1..=2 {
            let (result, _) = resume(fixture, &harness(), &given);
            let error =
                message(&result.expect_err(
                    "the checkout's directory barrier refuses, and the resume ends there",
                ));
            assert!(
                error.contains("injected barrier fault"),
                "{outcome:?}, attempt {attempt}: the resume ends at the barrier's own diagnostic, \
                 the checkout's deletion unproven — absence is not proof: {error}"
            );
            assert!(
                !planted.beta_worktree.exists(),
                "{outcome:?}, attempt {attempt}: the checkout is gone, its deletion unproven"
            );
            assert!(
                fixture
                    .manager()
                    .intents()
                    .expect("intents")
                    .contains(&planted.beta_slot),
                "{outcome:?}, attempt {attempt}: the intent that names the checkout stands until \
                 the barrier holds"
            );
            assert!(
                wait_for_cleanup_hold_release(&fixture.public()),
                "{outcome:?}, attempt {attempt}: the run's cleanup lease is still held"
            );
        }
        drop(fault);
        let (result, _) = resume(fixture, &harness(), &given);
        let text = message(&result.expect_err("with the barrier holding, finalize then refuse"));
        assert!(
            text.contains("already finished as") && text.contains("finalized"),
            "{outcome:?}: {text}"
        );
        assert_finalized(
            &planted,
            &outcome,
            &format!("{outcome:?}: after the barrier holds"),
        );
    }
}

pub(super) fn run_an_absent_checkout_retries_its_parent_barrier() {
    let planted = plant_finished_run("absent-checkout-barrier", RunOutcome::Complete);
    let manager = planted.fixture.manager();
    let parent = planted
        .beta_worktree
        .parent()
        .expect("a checkout has a parent directory")
        .to_path_buf();
    let fault = crate::util::fail_barriers_at(&parent);
    let mut hooks = crate::workspace_manager::NoHooks;
    let first = message(
        &manager
            .remove_worktree_proving(
                &mut hooks,
                &planted.beta_slot,
                crate::workspace_manager::WriterProof::NoWriterAlive,
            )
            .expect_err("the first removal deletes the checkout and its barrier refuses"),
    );
    assert!(first.contains("injected barrier fault"), "{first}");
    assert!(
        !planted.beta_worktree.exists(),
        "the checkout is gone, its deletion unproven"
    );
    let second = message(
        &manager
            .remove_worktree_proving(
                &mut hooks,
                &planted.beta_slot,
                crate::workspace_manager::WriterProof::NoWriterAlive,
            )
            .expect_err(
                "the retry meets an absent checkout and takes the barrier again: absence is not \
                 proof that the first attempt finished",
            ),
    );
    assert!(second.contains("injected barrier fault"), "{second}");
    assert!(
        manager
            .intents()
            .expect("intents")
            .contains(&planted.beta_slot),
        "the intent stands: nothing has removed it"
    );
    drop(fault);
    manager
        .remove_worktree_proving(
            &mut hooks,
            &planted.beta_slot,
            crate::workspace_manager::WriterProof::NoWriterAlive,
        )
        .expect("with the barrier holding, the absent checkout's removal converges");
}

pub(super) fn run_a_failed_execution_root_barrier_is_retried_before_the_intent_is_removed() {
    for outcome in [RunOutcome::Complete, RunOutcome::Halted] {
        let planted = plant_finished_run(
            &format!("root-barrier-retry-{}", outcome_short(&outcome)),
            outcome.clone(),
        );
        let fixture = &planted.fixture;
        let runtime = runtime_holding_the_record();
        let certifies = AlwaysCertifies;
        let given = Given::healthy(fixture, &runtime, &certifies);
        let tasks = planted
            .beta_worktree
            .parent()
            .expect("a checkout has a parent directory")
            .to_path_buf();
        let root = fixture.manager().execution_root().to_path_buf();
        {
            let fault = crate::util::fail_barriers_at(&tasks);
            let (result, _) = resume(fixture, &harness(), &given);
            let error = message(
                &result.expect_err("the first resume removes the checkout and its barrier refuses"),
            );
            assert!(
                error.contains("injected barrier fault"),
                "{outcome:?}: {error}"
            );
            assert!(
                wait_for_cleanup_hold_release(&fixture.public()),
                "{outcome:?}: the run's cleanup lease is still held"
            );
            drop(fault);
        }
        assert!(
            !planted.beta_worktree.exists(),
            "{outcome:?}: the checkout is gone, its deletion unproven"
        );
        crate::workspace_manager::fixture::remove_dir(&tasks);
        let fault = crate::util::fail_barriers_at(&root);
        for attempt in 1..=2 {
            let (result, _) = resume(fixture, &harness(), &given);
            let error = message(
                &result
                    .expect_err("the execution root's barrier refuses, and the resume ends there"),
            );
            assert!(
                fixture
                    .manager()
                    .intents()
                    .expect("intents")
                    .contains(&planted.beta_slot),
                "{outcome:?}, attempt {attempt}: the intent that names the checkout stands until \
                 the root's barrier holds — a barrier whose error was discarded would have let the \
                 intent go: {error}"
            );
            assert!(
                error.contains("injected barrier fault"),
                "{outcome:?}, attempt {attempt}: the resume ends at the barrier's own diagnostic: \
                 {error}"
            );
            assert!(
                !tasks.exists() && !planted.beta_worktree.exists(),
                "{outcome:?}, attempt {attempt}: the slot directory and the checkout are absent \
                 throughout"
            );
            assert!(
                wait_for_cleanup_hold_release(&fixture.public()),
                "{outcome:?}, attempt {attempt}: the run's cleanup lease is still held"
            );
        }
        drop(fault);
        let (result, _) = resume(fixture, &harness(), &given);
        let text = message(&result.expect_err("with the barrier holding, finalize then refuse"));
        assert!(
            text.contains("already finished as") && text.contains("finalized"),
            "{outcome:?}: {text}"
        );
        assert_finalized(
            &planted,
            &outcome,
            &format!("{outcome:?}: after the root's barrier holds"),
        );
    }
}

pub(super) fn run_a_kill_before_the_proposals_pin_leaves_a_picked_staging_worktree_the_next_resume_reclaims_and_the_candidate_integrates()
 {
    use crate::engine::topology::scaffold::KILL_CHILD_BOUND;
    use crate::workspace_manager::fixture::{died_by_abort, git, run_kill_child_within};

    let tag = "kill-before-prepared-pin";
    let fixture = Fixture::build(
        tag,
        Damage {
            two_tasks: true,
            ..Damage::default()
        },
    );
    let (_planted, head) = plant_stale_queued_candidate(&fixture);
    let planted = durable_kinds(&fixture).len();
    let Some(status) = run_kill_child_within(
        STAGING_PATH_KILL_CHILD,
        &[
            ("UPSTROKE_TEST_KILL_ROOT", fixture.root.as_os_str()),
            (
                "UPSTROKE_TEST_KILL_COORDINATE",
                std::ffi::OsStr::new("before-prepared-pin"),
            ),
        ],
        KILL_CHILD_BOUND,
    ) else {
        panic!(
            "{tag}: the kill child armed before the proposal's pin did not end within \
             {KILL_CHILD_BOUND:?}, and was killed and reaped"
        );
    };
    assert!(
        died_by_abort(&status),
        "{tag}: the child did not die by the kill before the proposal's pin: {status:?}"
    );
    assert_eq!(
        kinds_after(&fixture, planted),
        vec!["run_resumed"],
        "{tag}: the staging path records nothing before its pin"
    );
    let manager = fixture.manager();
    let slot =
        crate::engine::topology::integrate::staging_slot(crate::topology::events::SequenceId(1));
    let staging = manager.slot_path(&slot);
    assert!(
        staging.is_dir() && manager.intents().expect("intents").contains(&slot),
        "{tag}: R10: the staging worktree and its intent stand"
    );
    let proposal = git(&staging, &["rev-parse", "HEAD"]);
    assert_eq!(
        git(&fixture.repo_root, &["rev-parse", &format!("{proposal}^")]),
        head.0,
        "{tag}: the pick completed: the staging worktree's head is the proposal on the moved head"
    );
    assert_eq!(
        ref_target(
            &fixture,
            crate::engine::topology::integrate::prepared_pin_ref(
                RUN_ID,
                crate::topology::events::SequenceId(1)
            )
            .as_str()
        ),
        None,
        "{tag}: and no prepared pin names it"
    );
    assert!(
        !rundir::is_running(&fixture.public()),
        "{tag}: the run lock went with the dead process"
    );

    let (_, handle) = resume_with_real_refs(&fixture, &harness())
        .expect("the resume reclaims the picked staging worktree rather than refusing");
    assert_staging_residue_reclaimed(&fixture, &staging, &handle);
    drop(handle);
    assert!(
        crate::workspace_manager::unreachable_objects(&fixture.repo_root)
            .expect("fsck")
            .contains(&proposal),
        "{tag}: the unpinned proposal commit is left to Git"
    );

    let driven = drive(&fixture, &DriveSeams::default(), 1);
    assert_the_candidate_integrates_under_the_next_sequence_on_the_moved_head(
        &fixture, &driven, &head, tag,
    );
}

/// Two lineages at runtime, overlapping on one path: the younger lineage's
/// repair has already queued its candidate when the older lineage's repair has
/// not started. The loop dispatches the older repair first (the younger
/// candidate is queued but ineligible behind the older lineage it overlaps),
/// publishes the older lineage, and only then the younger — lineage order,
/// not queue position.
pub(super) fn run_two_lineages_publish_in_lineage_order_and_the_younger_candidate_waits_behind_the_older()
 {
    use crate::workspace_manager::fixture::git;

    let fixture = Fixture::two_tasks("two-lineages");
    let alpha = plant_queued_candidate(&fixture);
    let beta = plant_queued_beta(&fixture);
    let base = fixture.base_sha.clone();

    let reject =
        |candidate: &crate::topology::events::CandidateRef, sequence: u32, contended: &[&str]| {
            let events = TopologyFold::parse_log(&fixture.log_bytes()).expect("parses");
            let fold = TopologyFold::replay(fixture.inputs(), &events).expect("replays");
            let paths = PathSet::Prefixes {
                paths: contended
                    .iter()
                    .map(|path| GitPath((*path).to_owned()))
                    .collect(),
            };
            let rejection = crate::engine::topology::repair::merge_rejected(
                &fold,
                &FixedIds,
                candidate,
                base.clone(),
                crate::topology::events::SequenceId(sequence),
                crate::topology::events::RejectionDisposition::Conflict {
                    paths: paths.clone(),
                },
                paths,
            )
            .expect("the conflict registers a repair");
            assert!(
                matches!(
                    rejection.repair.admission,
                    crate::topology::events::SpawnAdmission::Runnable
                ),
                "sequence {sequence}: the first repair of a lineage is runnable"
            );
            append_events(
                &fixture,
                &[TopologyEventBody::MergeRejected {
                    data: Box::new(rejection.clone()),
                }],
            );
            rejection
        };
    // Both conflicts contend `shared.txt`, so the two lineage regions overlap
    // and the younger lineage's candidate, which touches it, queues behind the
    // older lineage.
    let rejection_a = reject(&alpha.candidate, 0, &["candidate.txt", "shared.txt"]);
    let repair_a = rejection_a.repair.key;
    let rejection_b = reject(&beta, 1, &["other.txt", "shared.txt"]);
    let repair_b = rejection_b.repair.key;
    assert!(
        repair_a < repair_b,
        "the older lineage's repair registered first"
    );

    // The younger lineage's repair already ran to a candidate.
    let repaired_b = commit_editing(
        &fixture,
        base.as_str(),
        &[
            ("other.txt", "another task, repaired\n"),
            ("shared.txt", "the younger lineage's resolution\n"),
        ],
        "upstroke: task 3 attempt 1",
    );
    let tree_b = CommitSha(git(
        &fixture.repo_root,
        &["rev-parse", &format!("{repaired_b}^{{tree}}")],
    ));
    let names_b = crate::engine::topology::candidate::CandidateNames::of(RUN_ID, repair_b, GEN);
    for refname in [&names_b.prepared_ref, &names_b.candidate_ref] {
        git(
            &fixture.repo_root,
            &["update-ref", refname.as_str(), repaired_b.as_str()],
        );
    }
    let candidate_b = crate::topology::events::CandidateRef {
        key: repair_b,
        generation: GEN,
        commit_sha: repaired_b.clone(),
        candidate_ref: names_b.candidate_ref.clone(),
    };
    append_events(
        &fixture,
        &[
            repair_dispatched_in(&rejection_b, repair_b, GEN, BETA),
            repair_attempt_started(repair_b, 1),
            lineage_candidate_prepared(
                &fixture,
                repair_b,
                BETA,
                &repaired_b,
                &tree_b,
                &names_b,
                &["other.txt", "shared.txt"],
            ),
            TopologyEventBody::TaskCandidateCreated {
                data: crate::topology::events::TaskCandidateCreated {
                    candidate: candidate_b,
                },
            },
        ],
    );
    let before = replayed(&fixture);
    assert!(
        before
            .queue()
            .expect("started")
            .get(repair_b, GEN)
            .is_some(),
        "the younger lineage's candidate is queued"
    );
    assert!(
        before.eligible_integration_candidate().is_none(),
        "and ineligible: it overlaps the older lineage's region, and that lineage has no \
         candidate yet"
    );

    let driven = drive(&fixture, &DriveSeams::default(), 3);
    assert!(
        matches!(
            driven.progress.first(),
            Some(Ok(Progress::Settled {
                key,
                accepted: true,
                ..
            })) if *key == repair_a
        ),
        "step 1 dispatches the older lineage's repair rather than integrating the younger's \
         queued candidate: {:?}",
        driven.progress
    );
    assert!(
        matches!(
            driven.progress.get(1),
            Some(Ok(Progress::Integrated {
                key,
                sequence: crate::topology::events::SequenceId(2),
                ..
            })) if *key == repair_a
        ),
        "step 2 publishes the older lineage: {:?}",
        driven.progress
    );
    assert!(
        matches!(
            driven.progress.get(2),
            Some(Ok(Progress::Integrated {
                key,
                sequence: crate::topology::events::SequenceId(3),
                ..
            })) if *key == repair_b
        ),
        "step 3 publishes the younger, re-verified onto the head the older left: {:?}",
        driven.progress
    );
    let merged: Vec<(
        u32,
        Vec<TaskKey>,
        crate::topology::events::MergeLeaseRelease,
    )> = driven
        .log
        .iter()
        .filter_map(|event| match &event.body {
            TopologyEventBody::TaskMerged { data } => Some((
                data.sequence.0,
                data.satisfies.clone(),
                data.lease_release.clone(),
            )),
            _ => None,
        })
        .collect();
    assert_eq!(
        merged,
        vec![
            (
                2,
                vec![ALPHA, repair_a],
                crate::topology::events::MergeLeaseRelease::Lineage { root: ALPHA },
            ),
            (
                3,
                vec![BETA, repair_b],
                crate::topology::events::MergeLeaseRelease::Lineage { root: BETA },
            ),
        ],
        "each publication satisfies its lineage's closure and releases its lineage lease, \
         in lineage order"
    );
    let fold = replayed(&fixture);
    for key in [ALPHA, BETA, repair_a, repair_b] {
        assert_eq!(fold.task_state(key), Some(TaskState::Merged), "task {key}");
    }
    assert!(!fold.leases().expect("started").any_candidate_or_lineage());
    assert!(fold.queue().expect("started").is_empty());
    assert!(driven.invocations_balance);
    assert_eq!(driven.entitlements_held, 0);
}

pub(super) fn run_sampled_cherry_pick_child_kills_every_residue_classified_and_recovered() {
    use crate::workspace_manager::fixture::{KillBudget, KillableGitChild, died_by_kill, time_git};

    const SAMPLING_N: u32 = 8;
    /// One bounded retry: when the first `SAMPLING_N` all completed before
    /// their kill, the ladder has been re-aimed inside what they took, and
    /// `SAMPLING_N` more are sampled on it before the refusal below fires.
    const MAX_SPAWNS: u32 = 2 * SAMPLING_N;
    /// A warm-up the budget discards, then the three it takes the median of.
    const PROBE_PICKS: usize = 4;
    let site = EffectSiteId::Object(ObjectSite::ProposalCherryPick);

    let two_tasks = || Damage {
        two_tasks: true,
        ..Damage::default()
    };
    let mut budget = {
        let probe = Fixture::build("sample-probe", two_tasks());
        let (planted, head) = plant_stale_queued_candidate(&probe);
        let staging = plant_staging_worktree(&probe, 1, head.as_str());
        let argv = vec!["cherry-pick".to_owned(), planted.commit.0.clone()];
        let mut picks = Vec::with_capacity(PROBE_PICKS);
        for _ in 0..PROBE_PICKS {
            picks.push(time_git(&staging, &argv));
            crate::workspace_manager::fixture::git(
                &staging,
                &["reset", "-q", "--hard", head.as_str()],
            );
        }
        KillBudget::probed(&picks)
    };

    let mut observed = Vec::new();
    let mut refusals = Vec::new();
    let mut timeline = Vec::new();
    let mut killed_while_running = 0_u32;
    // Kills that found the pick's own state — its index lock, its sequencer
    // state, an object written and not yet published (`Internal`): a kill
    // after the pick's first write and before its publish, inside a pick
    // under way, which is what a sample is advertised as evidence of. A
    // kill that found nothing written (`None`) interrupted a child that had
    // not begun, and one that found the commit published (`After`) a pick
    // that had finished; both are kills, and the ultra reviews of
    // `2d3fa9d1` and `8441c5fe` each passed this test on seven of the
    // first kind alone.
    let mut killed_while_writing = 0_u32;
    let mut spawns = 0_u32;
    let mut planned = SAMPLING_N;
    while spawns < planned {
        let run = spawns;
        spawns += 1;
        let fixture = Fixture::build(&format!("sample-{run}"), two_tasks());
        let (planted, head) = plant_stale_queued_candidate(&fixture);
        let staging = plant_staging_worktree(&fixture, 1, head.as_str());

        let aim = budget.aim(run % SAMPLING_N, SAMPLING_N);
        let mut child = KillableGitChild::spawn(
            &staging,
            &["cherry-pick".to_owned(), planted.commit.0.clone()],
        );
        let ran = child.run_until(aim);
        let running_at_kill = ran.is_none();
        let status = child.wait();
        let died_by_kill = died_by_kill(&status);
        assert!(
            died_by_kill || status.success(),
            "run {run}: the child ended {status:?}, which is neither the kill's signature nor \
             a completed pick; the sample says nothing about a kill"
        );
        if died_by_kill {
            killed_while_running += 1;
        } else {
            assert!(
                !running_at_kill || child_outran_the_kill(&status),
                "run {run}: the child was running when the kill fired and yet exited \
                 {status:?}"
            );
            // A completed pick measured the pick, and what is fed back is the
            // clock at which the parent established its exit: `ran`, the poll
            // that found it gone, or, when the kill attempt did not stop it —
            // it exited between the poll that found it running and the system
            // call, or the attempt failed and sent nothing — the clock once
            // `wait` had returned its status. The kill's own clock is neither
            // (the ultra reviews of `2d3fa9d1` and `8441c5fe`, finding 1 of
            // each).
            if let Some(clock) = ran.or(child.reaped()) {
                budget.completed(clock);
            }
        }
        let fired = child
            .fired()
            .map_or_else(|| "never".to_owned(), |fired| format!("{fired:?}"));
        let reaped = child
            .reaped()
            .map_or_else(|| "never".to_owned(), |reaped| format!("{reaped:?}"));
        timeline.push(format!(
            "run {run}: aimed at {aim:?}, {}",
            match (ran, child.kill_error()) {
                (Some(ran), _) => format!("completed in {ran:?}"),
                (None, _) if died_by_kill => format!("killed, the kill returned at {fired}"),
                (None, None) => {
                    format!("outran the kill, which returned at {fired}; exited by {reaped}")
                }
                (None, Some(error)) => format!(
                    "outlived the kill, which failed at {fired} ({error}); exited by {reaped}"
                ),
            }
        ));
        let _ = remove_packed_refs_lock_residue(&fixture.git_dir);

        let target = crate::workspace_manager::ResidueTarget::new(&fixture.repo_root)
            .at(&staging)
            .from_base(head.as_str());
        match crate::workspace_manager::classify_object_residue(site, &target) {
            Ok(class) => {
                if died_by_kill && class == crate::topology::effects::ObjectResidue::Internal {
                    killed_while_writing += 1;
                }
                observed.push((class, status));
            }
            Err(error) => refusals.push(format!("run {run}: {error}")),
        }

        let (_, handle) = resume_with_real_refs(&fixture, &harness())
            .unwrap_or_else(|error| panic!("run {run}: the resume did not converge: {error}"));
        assert_staging_residue_reclaimed(&fixture, &staging, &handle);
        drop(handle);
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
            "run {run}: the candidate integrates after the reclaim under sequence 1: {:?}",
            driven.progress
        );

        // The first batch is in. When no kill in it landed inside a writing
        // pick — every child completed before its kill, or every kill found
        // a child that had not begun or one that had finished — the ladder
        // has by then been re-aimed inside every pick that completed, and a
        // whole second batch is sampled on it, as the T-ATTEMPT sibling's is
        // — not a second batch cut short at its first kill, which made one
        // earliest-rung kill the evidence of eight.
        if spawns == SAMPLING_N && killed_while_writing == 0 {
            planned = MAX_SPAWNS;
        }
    }

    assert!(
        refusals.is_empty(),
        "the classifier refused {} of {spawns} samples: {refusals:?}",
        refusals.len()
    );
    assert_eq!(
        observed.len(),
        spawns as usize,
        "every sample was classified into one of the site's classes and recovered"
    );
    assert!(
        killed_while_running >= 1,
        "no sample died by the kill: the ladder is aimed at fractions of the probe's median pick \
         and re-aimed inside every pick that completed before its kill, and when the first \
         {SAMPLING_N} samples all completed, {SAMPLING_N} more were sampled on the re-aimed \
         ladder, so a kill that reaches a running child cannot leave it exit 0, and a run in \
         which every child exited cleanly is a run in which nothing was killed — the evidence of \
         {spawns} samples was of completed picks, not of kills: {observed:?}; the probe measured \
         {:?}, and the ladder followed {} completion(s): {timeline:?}",
        budget.probe(),
        budget.completions()
    );
    assert!(
        killed_while_writing >= 1,
        "none of the {killed_while_running} kills in {spawns} spawns landed while the pick was \
         writing — each found a child that had not begun (`None`, nothing written) or one \
         that had published its commit (`After`) — so the sample interrupted no pick under \
         way: {observed:?}; the probe measured {:?}, and the ladder followed {} \
         completion(s): {timeline:?}",
        budget.probe(),
        budget.completions()
    );
}
