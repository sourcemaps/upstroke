use super::*;

const CONTAINER_MOUNT_KILL_CHILD: &str =
    "engine::topology::recover::tests::container_mount_kill_child";

fn a_kill_at_the_gate_containers_git_view_mount_is_reclaimed_by_the_next_resume(
    phase: HookPhase,
    tag: &str,
) {
    use crate::engine::topology::scaffold::KILL_CHILD_BOUND;
    use crate::topology::effects::{ContainerSite, EntryPhase, ResourceRow, ResumeAction};
    use crate::workspace_manager::fixture::{died_by_abort, run_kill_child_within};

    let fixture = Fixture::two_tasks(tag);
    plant_stale_verification(&fixture);
    let planted = durable_kinds(&fixture).len();
    let site = EffectSiteId::Container(ContainerSite::MountGitView);
    let semantics = site.semantics(match phase {
        HookPhase::Before => EntryPhase::Before,
        HookPhase::After => EntryPhase::After,
        HookPhase::Point { .. } => panic!("the mount's coordinates are its two phases"),
    });
    let Some(status) = run_kill_child_within(
        CONTAINER_MOUNT_KILL_CHILD,
        &[
            ("UPSTROKE_TEST_KILL_ROOT", fixture.root.as_os_str()),
            (
                "UPSTROKE_TEST_KILL_COORDINATE",
                std::ffi::OsStr::new(&format!("{phase:?}")),
            ),
        ],
        KILL_CHILD_BOUND,
    ) else {
        panic!(
            "{tag}: the kill child armed at the mount ({phase}) did not end within \
             {KILL_CHILD_BOUND:?}, and was killed and reaped"
        );
    };
    assert!(
        died_by_abort(&status),
        "{tag}: the child did not die by the kill at the mount ({phase}): {status:?}"
    );
    assert_eq!(
        kinds_after(&fixture, planted),
        vec![
            "merge_verification_interrupted",
            "run_resumed",
            "merge_verification_started"
        ],
        "{tag}: the kill came inside the re-verification's gate launch"
    );
    let intents = crate::runner::container::list_intents(&fixture.private_root)
        .expect("the container namespace lists");
    let [intent] = intents.as_slice() else {
        panic!("{tag}: the launch left exactly its own intent: {intents:?}");
    };
    assert_eq!(
        intent.record.incarnation, RESUMER,
        "{tag}: the intent is the dead incarnation's"
    );
    let view = crate::runner::container::census::view_path(&fixture.private_root, &intent.name);
    assert_eq!(
        view.exists(),
        semantics.rows.contains(&ResourceRow::R19),
        "{tag}: the view is left exactly where the authority's rows say R19 holds it ({:?})",
        semantics.rows
    );
    assert_eq!(
        semantics.action,
        match phase {
            HookPhase::Before => ResumeAction::ResumeUnperformed,
            _ => ResumeAction::AdoptPerformed,
        },
        "{tag}: the action the authority tables for `{site}` ({phase})"
    );
    assert!(
        !rundir::is_running(&fixture.public()),
        "{tag}: the run lock went with the dead process"
    );

    let recovery = harness();
    let (_, handle) = resume_as(
        &fixture,
        "resumer-2",
        &runtime_holding_the_record(),
        &mut HarnessTopologyHooks::new(Arc::clone(&recovery)),
    )
    .expect("the next resume converges");
    drop(handle);
    assert!(
        crate::runner::container::list_intents(&fixture.private_root)
            .expect("the container namespace lists")
            .is_empty()
            && !view.exists(),
        "{tag}: neither the intent nor the view survives the census"
    );
    {
        let seen = recovery.lock().unwrap_or_else(PoisonError::into_inner);
        for (reclaim, reclaim_phase) in [
            (ContainerSite::UnmountGitView, HookPhase::After),
            (ContainerSite::RemoveIntent, HookPhase::After),
        ] {
            assert_eq!(
                seen.count(EffectSiteId::Container(reclaim), reclaim_phase),
                1,
                "{tag}: the census reclaimed through `Container.{}` ({reclaim_phase}) once",
                reclaim.name()
            );
        }
    }
    let reclaimed_at = first_observation(
        &recovery,
        EffectSiteId::Container(ContainerSite::RemoveIntent),
    )
    .expect("the intent was removed through its funnel");
    let appended_at = first_observation(&recovery, EffectSiteId::Event(EventSite::Append))
        .expect("the resume appended");
    assert!(
        reclaimed_at < appended_at,
        "{tag}: the launch was reclaimed (at {reclaimed_at}) before any recovery event (at \
         {appended_at})"
    );
    assert_eq!(
        interrupted_sequences(&fixture),
        vec![1, 2],
        "{tag}: the verification the kill took is settled interrupted after the planted one"
    );

    let driven = drive(&fixture, &DriveSeams::default(), 1);
    assert!(
        matches!(
            driven.progress.first(),
            Some(Ok(Progress::Integrated {
                key: ALPHA,
                sequence: crate::topology::events::SequenceId(3),
                ..
            }))
        ),
        "{tag}: the candidate re-verifies and publishes under the next sequence: {:?}",
        driven.progress
    );
    assert_replays_twice_equal(&fixture, tag);
}

#[test]
fn a_kill_before_the_gate_containers_git_view_is_mounted_is_reclaimed_by_the_next_resume() {
    a_kill_at_the_gate_containers_git_view_mount_is_reclaimed_by_the_next_resume(
        HookPhase::Before,
        "mount-kill-before-engine",
    );
}

#[test]
fn a_kill_after_the_gate_containers_git_view_is_mounted_is_reclaimed_by_the_next_resume() {
    a_kill_at_the_gate_containers_git_view_mount_is_reclaimed_by_the_next_resume(
        HookPhase::After,
        "mount-kill-after-engine",
    );
}

#[cfg(unix)]
#[test]
fn a_resume_over_a_creation_prefix_waits_out_a_lease_copy_a_sibling_fork_kept_from_its_ref_write() {
    a_resume_over_a_creation_that_stopped_after_its_marker_was_removed_converges(
        true,
        "creation-stopped-at-p8-sibling-copy",
        &|fixture| {
            let parked = crate::workspace_manager::fixture::ParkedFork::holding_the_lease_of(
                &fixture.public(),
            );
            assert!(
                rundir::observe_cleanup_hold(&fixture.public(), &mut NoHooks),
                "the parked fork's copy alone holds the lease the prefix's ref write took"
            );
            fixture.release_once_held.replace(Some(parked));
        },
    );
}

#[cfg(unix)]
#[test]
fn a_lease_copy_a_sibling_fork_kept_from_the_first_resume_is_waited_out_before_its_death_is_read() {
    use crate::workspace_manager::fixture::ParkedFork;

    let tag = "first-dies-sibling-copy";
    let fixture = Fixture::healthy(tag);
    let (_, handle) = resume_as(
        &fixture,
        FIRST_RESUMER,
        &runtime_holding_the_record(),
        &mut HarnessTopologyHooks::new(harness()),
    )
    .expect("the run's first resume");
    drop(handle);
    let parked = ParkedFork::holding_the_lease_of(&fixture.public());
    let holder = parked.pid();
    assert!(
        rundir::is_running(&fixture.public()),
        "the copy the parked fork {holder} keeps reads the run as held, in one observation"
    );
    fixture.release_once_held.replace(Some(parked));
    assert_no_process_holds_the_run(&fixture, tag);
    let Some((released_at, status)) = fixture.holder_released.get() else {
        panic!(
            "the wait observed the copy held and, from inside that observation, released the \
             fork {holder}: without the wait there is no observation and no release"
        );
    };
    assert_eq!(
        released_at, 1,
        "the wait's first observation read the copy held, and the run was read after the release"
    );
    assert!(
        status.success(),
        "the released fork exited cleanly: {status:?}"
    );
}

#[cfg(unix)]
#[test]
fn a_lease_copy_that_outlives_the_bound_still_fails_the_first_incarnations_death() {
    use crate::workspace_manager::fixture::ParkedFork;

    let tag = "first-dies-copy-past-bound";
    let fixture = Fixture::healthy(tag);
    let (_, handle) = resume_as(
        &fixture,
        FIRST_RESUMER,
        &runtime_holding_the_record(),
        &mut HarnessTopologyHooks::new(harness()),
    )
    .expect("the run's first resume");
    drop(handle);
    fixture.release_bound.set(Duration::from_millis(500));
    let parked = ParkedFork::holding_the_lease_of(&fixture.public());
    let failed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        assert_no_process_holds_the_run(&fixture, tag);
    }));
    assert!(
        parked.is_alive(),
        "the copy's holder {} lived through the whole bound",
        parked.pid()
    );
    drop(parked);
    let message = failed
        .expect_err("a copy that outlives the bound fails the observation")
        .downcast::<String>()
        .map(|text| *text)
        .unwrap_or_default();
    assert!(
        message.contains(&format!("{tag}: and no process holds the run"))
            && message.contains("CleanupHoldPastBound")
            && message.contains("cleanup.lock"),
        "the failure names the lease's expired wait and the lease the run lock's acquisition \
         refused on: {message}"
    );
}

#[cfg(unix)]
#[test]
fn a_lease_observation_that_fails_still_fails_the_first_incarnations_death_at_once() {
    use crate::workspace_manager::fixture::unreadable_until_read_held;

    let tag = "first-dies-lease-unobservable";
    let fixture = Fixture::healthy(tag);
    let (_, handle) = resume_as(
        &fixture,
        FIRST_RESUMER,
        &runtime_holding_the_record(),
        &mut HarnessTopologyHooks::new(harness()),
    )
    .expect("the run's first resume");
    drop(handle);
    let public = fixture.public();
    if let Err(held) = wait_for_cleanup_hold_release_within(&public, RELEASE_BOUND) {
        panic!("this process's own copies of the lease are released first: {held}");
    }
    assert!(
        !rundir::is_running(&public),
        "no process holds the run, and no observation of it fails, before the lease is made \
         unreadable"
    );
    fixture.release_bound.set(Duration::from_millis(500));
    let unreadable = unreadable_until_read_held(&public.join("cleanup.lock"));
    assert!(
        rundir::is_running(&public),
        "production reads a lease it cannot inspect as held, fail-closed"
    );
    let failed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        assert_no_process_holds_the_run(&fixture, tag);
    }));
    assert!(
        unreadable.never_read_held(),
        "no observation read the unreadable lease as a holder: a wait that did put its mode back \
         and passed on the next"
    );
    drop(unreadable);
    let message = failed
        .expect_err("an observation that fails fails the first incarnation's death")
        .downcast::<String>()
        .map(|text| *text)
        .unwrap_or_default();
    assert!(
        message.contains(&format!("{tag}: and no process holds the run")),
        "the failure is the observation's, made at once: {message}"
    );
}

#[cfg(unix)]
#[test]
fn a_lease_observation_that_fails_still_fails_a_creation_prefixs_first_resume_at_once() {
    use crate::workspace_manager::fixture::{UnreadableUntilReadHeld, unreadable_until_read_held};

    let armed: RefCell<Option<UnreadableUntilReadHeld>> = RefCell::new(None);
    let failed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        a_resume_over_a_creation_that_stopped_after_its_marker_was_removed_converges(
            true,
            "creation-stopped-at-p8-lease-unobservable",
            &|fixture| {
                let public = fixture.public();
                if let Err(held) = wait_for_cleanup_hold_release_within(&public, RELEASE_BOUND) {
                    panic!("this process's own copies of P8's lease are released first: {held}");
                }
                assert!(
                    !rundir::observe_cleanup_hold(&public, &mut NoHooks),
                    "the lease is free, and its observation does not fail, before it is made \
                     unreadable"
                );
                fixture.release_bound.set(Duration::from_millis(500));
                armed.replace(Some(unreadable_until_read_held(
                    &public.join("cleanup.lock"),
                )));
                assert!(
                    rundir::observe_cleanup_hold(&public, &mut NoHooks),
                    "production reads a lease it cannot inspect as held, fail-closed"
                );
            },
        );
    }));
    let message = failed.err().map(|payload| {
        payload
            .downcast::<String>()
            .map(|text| *text)
            .unwrap_or_default()
    });
    let Some(unreadable) = armed.into_inner() else {
        panic!("the body reached its resume, having made the lease unreadable: {message:?}");
    };
    assert!(
        unreadable.never_read_held(),
        "no observation read the unreadable lease as a holder: a wait that did put its mode back, \
         and the resume converged"
    );
    drop(unreadable);
    let message =
        message.expect("an observation that fails fails the creation prefix's first resume");
    assert!(
        message.contains("cleanup lease"),
        "the failure is the lease observation's, made at once: {message}"
    );
}

#[cfg(unix)]
#[test]
fn a_lease_copy_that_outlives_the_bound_still_refuses_a_creation_prefixs_first_resume() {
    use crate::workspace_manager::fixture::ParkedFork;

    let parked: RefCell<Option<ParkedFork>> = RefCell::new(None);
    let failed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        a_resume_over_a_creation_that_stopped_after_its_marker_was_removed_converges(
            true,
            "creation-stopped-at-p8-copy-past-bound",
            &|fixture| {
                fixture.release_bound.set(Duration::from_millis(500));
                parked.replace(Some(ParkedFork::holding_the_lease_of(&fixture.public())));
            },
        );
    }));
    let Some(parked) = parked.into_inner() else {
        panic!("the body reached its resume, with a copy of P8's lease parked before it");
    };
    assert!(
        parked.is_alive(),
        "the copy's holder {} lived through the whole bound",
        parked.pid()
    );
    drop(parked);
    let message = failed
        .expect_err("a copy that outlives the bound refuses the resume")
        .downcast::<String>()
        .map(|text| *text)
        .unwrap_or_default();
    assert!(
        message.contains("still has a process of its own alive")
            && message.contains("still held after the full 500ms bound"),
        "the production refusal, with the wait's report that its whole bound ran out: {message}"
    );
}

pub(super) const STAGING_PATH_KILL_CHILD: &str =
    "engine::topology::recover::tests::staging_path_kill_child";

fn kill_the_staging_path(fixture: &Fixture, coordinate: &str, tag: &str) -> usize {
    use crate::engine::topology::scaffold::KILL_CHILD_BOUND;
    use crate::workspace_manager::fixture::{died_by_abort, run_kill_child_within};

    let planted = durable_kinds(fixture).len();
    let Some(status) = run_kill_child_within(
        STAGING_PATH_KILL_CHILD,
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

fn a_kill_between_the_staging_intent_and_its_worktree_leaves_an_intent_the_next_resume_reclaims(
    coordinate: &str,
    site: EffectSiteId,
    tag: &str,
) {
    let fixture = Fixture::build(
        tag,
        Damage {
            two_tasks: true,
            ..Damage::default()
        },
    );
    let (_planted, head) = plant_stale_queued_candidate(&fixture);
    let planted = kill_the_staging_path(&fixture, coordinate, tag);
    assert_eq!(
        kinds_after(&fixture, planted),
        vec!["run_resumed"],
        "{tag}: the staging path records nothing before its verification starts"
    );
    let manager = fixture.manager();
    let slot =
        crate::engine::topology::integrate::staging_slot(crate::topology::events::SequenceId(1));
    let staging = manager.slot_path(&slot);
    assert_eq!(
        manager.intents().expect("intents"),
        vec![slot.clone()],
        "{tag}: R10: the staging intent is durable, and it is the only intent"
    );
    assert!(
        !staging.exists() && !registered_with_git(&manager, &staging),
        "{tag}: and no staging worktree was added for it, nor registered"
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
        "{tag}: no prepared pin exists"
    );

    let observed = harness();
    let mut hooks = HarnessTopologyHooks::new(Arc::clone(&observed)).recording_durability();
    let (recovered, handle) = resume_with_real_refs_hooked(&fixture, &mut hooks)
        .expect("the resume reclaims the staging intent rather than refusing");
    assert_eq!(recovered.interrupted, 0, "{tag}: nothing is in flight");
    assert_staging_residue_reclaimed(&fixture, &staging, &handle);
    {
        let seen = observed.lock().unwrap_or_else(PoisonError::into_inner);
        for phase in [HookPhase::Before, HookPhase::After] {
            assert!(
                seen.observed(EffectSiteId::Worktree(WorktreeSite::RemoveStaging), phase)
                    && seen.observed(
                        EffectSiteId::Worktree(WorktreeSite::RemoveStagingIntent),
                        phase
                    ),
                "{tag}: the reclaim went through the staging slot's own funnels ({phase})"
            );
        }
        for own in [
            EffectSiteId::Worktree(WorktreeSite::WriteStagingIntent),
            EffectSiteId::Worktree(WorktreeSite::AddStaging),
            EffectSiteId::Ref(RefSite::PinPrepared),
        ] {
            assert!(
                !seen.observed(own, HookPhase::Before),
                "{tag}: the recovery performs no `{own}` of its own"
            );
        }
    }
    drop(handle);
    assert_replays_twice_equal(&fixture, tag);

    let driven = drive_hooked(&fixture, &DriveSeams::default(), 1, &mut hooks);
    assert_the_candidate_integrates_under_the_next_sequence_on_the_moved_head(
        &fixture, &driven, &head, tag,
    );
    for phase in [HookPhase::Before, HookPhase::After] {
        assert!(
            observed
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .observed(site, phase),
            "{tag}: the next step performs `{site}` ({phase}) from the prefix in which nothing \
             was performed"
        );
    }
}

#[test]
fn a_kill_after_the_staging_intent_leaves_an_intent_the_next_resume_reclaims_and_the_candidate_integrates()
 {
    a_kill_between_the_staging_intent_and_its_worktree_leaves_an_intent_the_next_resume_reclaims(
        "after-staging-intent",
        EffectSiteId::Worktree(WorktreeSite::WriteStagingIntent),
        "kill-after-staging-intent",
    );
}

#[test]
fn a_kill_before_the_staging_worktree_is_added_leaves_an_intent_the_next_resume_reclaims_and_the_candidate_integrates()
 {
    a_kill_between_the_staging_intent_and_its_worktree_leaves_an_intent_the_next_resume_reclaims(
        "before-staging-add",
        EffectSiteId::Worktree(WorktreeSite::AddStaging),
        "kill-before-staging-add",
    );
}

#[test]
fn a_kill_after_the_proposals_pin_leaves_a_pinned_staging_worktree_the_next_resume_reclaims_with_its_pin_and_the_candidate_integrates()
 {
    use crate::workspace_manager::fixture::git;

    let tag = "kill-after-prepared-pin";
    let fixture = Fixture::build(
        tag,
        Damage {
            two_tasks: true,
            ..Damage::default()
        },
    );
    let (_planted, head) = plant_stale_queued_candidate(&fixture);
    let planted = kill_the_staging_path(&fixture, "after-prepared-pin", tag);
    assert_eq!(
        kinds_after(&fixture, planted),
        vec!["run_resumed"],
        "{tag}: the pin precedes the verification's start, so nothing durable records the \
         sequence"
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
    let pin = crate::engine::topology::integrate::prepared_pin_ref(
        RUN_ID,
        crate::topology::events::SequenceId(1),
    );
    assert_eq!(
        ref_target(&fixture, pin.as_str()),
        Some(proposal.clone()),
        "{tag}: R12: the prepared pin names the proposal"
    );
    assert!(
        !crate::workspace_manager::unreachable_objects(&fixture.repo_root)
            .expect("fsck")
            .contains(&proposal),
        "{tag}: and keeps it reachable"
    );

    let observed = harness();
    let mut hooks = HarnessTopologyHooks::new(Arc::clone(&observed)).recording_durability();
    let (recovered, handle) = resume_with_real_refs_hooked(&fixture, &mut hooks)
        .expect("the resume reclaims the pinned staging worktree rather than refusing");
    assert_eq!(recovered.interrupted, 0, "{tag}: nothing is in flight");
    assert_staging_residue_reclaimed(&fixture, &staging, &handle);
    assert_eq!(
        ref_target(&fixture, pin.as_str()),
        None,
        "{tag}: the orphan pin at the next sequence is deleted, so the sequence can take the name"
    );
    {
        let seen = observed.lock().unwrap_or_else(PoisonError::into_inner);
        for phase in [HookPhase::Before, HookPhase::After] {
            assert!(
                seen.observed(EffectSiteId::Ref(RefSite::DeletePreparedPin), phase),
                "{tag}: the pin's deletion went through its own funnel ({phase})"
            );
            assert!(
                seen.observed(EffectSiteId::Worktree(WorktreeSite::RemoveStaging), phase)
                    && seen.observed(
                        EffectSiteId::Worktree(WorktreeSite::RemoveStagingIntent),
                        phase
                    ),
                "{tag}: and the reclaim through the staging slot's ({phase})"
            );
        }
        for own in [
            EffectSiteId::Ref(RefSite::PinPrepared),
            EffectSiteId::Worktree(WorktreeSite::WriteStagingIntent),
            EffectSiteId::Worktree(WorktreeSite::AddStaging),
        ] {
            assert!(
                !seen.observed(own, HookPhase::Before),
                "{tag}: the recovery performs no `{own}` of its own"
            );
        }
    }
    drop(handle);
    assert!(
        crate::workspace_manager::unreachable_objects(&fixture.repo_root)
            .expect("fsck")
            .contains(&proposal)
            && object_present(&fixture, &proposal),
        "{tag}: the unpinned proposal commit is left to Git, neither adopted nor deleted"
    );
    assert_replays_twice_equal(&fixture, tag);

    let driven = drive_hooked(&fixture, &DriveSeams::default(), 1, &mut hooks);
    assert_the_candidate_integrates_under_the_next_sequence_on_the_moved_head(
        &fixture, &driven, &head, tag,
    );
    for phase in [HookPhase::Before, HookPhase::After] {
        assert!(
            observed
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .observed(EffectSiteId::Ref(RefSite::PinPrepared), phase),
            "{tag}: the next step pins its own proposal ({phase})"
        );
    }
}

/// A lineage member's prepared candidate: it widens its lineage by the region
/// its diff touched and takes no lease of its own.
pub(super) fn lineage_candidate_prepared(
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
pub(super) fn commit_editing(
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

fn refuses_end(fold: &TopologyFold, outcome: RunOutcome, halted_at: Option<TaskKey>) -> String {
    let refused = fold
        .plan_transition(&event(run_finished(outcome.clone(), halted_at)))
        .expect_err("the fold refuses this end");
    assert!(
        matches!(
            refused,
            crate::topology::fold::FoldError::OutcomeMismatch { .. }
        ),
        "`run_finished({outcome:?})` is refused as an outcome mismatch and not as anything else: \
         {refused}"
    );
    refused.to_string()
}

fn accepts_end(fold: &TopologyFold, outcome: RunOutcome, halted_at: Option<TaskKey>) {
    fold.plan_transition(&event(run_finished(outcome.clone(), halted_at)))
        .unwrap_or_else(|error| panic!("`run_finished({outcome:?})` is the derived end: {error}"));
}

#[test]
fn closure_refuses_an_in_flight_generation_and_an_unresolved_transaction_before_any_append() {
    use crate::engine::topology::closure;

    let in_flight = Fixture::build(
        "closure-in-flight",
        Damage {
            extra: vec![dispatched(), attempt_started(1)],
            ..Damage::default()
        },
    );
    let fold = replayed(&in_flight);
    let shapes = closure::unclosable(&fold);
    assert!(
        shapes.len() == 1 && shapes[0].contains("is in flight"),
        "an attempt started and never settled is the in-flight shape: {shapes:?}"
    );
    let text = closure::refuse_unclosable(&fold)
        .expect_err("closure refuses a log with an attempt in flight")
        .to_string();
    assert!(
        text.contains("is in flight")
            && text.contains("PR11")
            && text.contains("nothing was appended"),
        "{text}"
    );

    let mut trace = crate::topology::census::tests::deferred_verification_trace();
    let outage = trace
        .pop()
        .expect("the trace ends in the outage that deferred the candidate");
    assert!(
        matches!(
            outage.body,
            TopologyEventBody::MergeVerificationUnavailable { .. }
        ),
        "{:?}",
        outage.body.kind()
    );
    let unresolved = TopologyFold::replay(crate::topology::census::tests::inputs(), &trace)
        .expect("a verification started and never settled replays");
    assert!(unresolved.transaction().is_some());
    let shapes = closure::unclosable(&unresolved);
    assert!(
        shapes.len() == 1 && shapes[0].contains("is unresolved"),
        "a verification started and never settled is the unresolved-transaction shape: {shapes:?}"
    );
    let text = closure::refuse_unclosable(&unresolved)
        .expect_err("closure refuses a log with an integration sequence open")
        .to_string();
    assert!(
        text.contains("is unresolved")
            && text.contains("PR11")
            && text.contains("nothing was appended"),
        "{text}"
    );
}

#[test]
fn a_live_worktree_missing_close_reclaims_the_generations_worktree_and_intent() {
    use crate::engine::topology::select::Ceiling;

    let fixture = Fixture::healthy("closure-live-close-scrub");
    let harness = harness();
    let adapters = crate::engine::topology::scaffold::ScaffoldAdapters::erroring();
    let manager = fixture.manager();
    let slot = crate::engine::topology::dispatch::task_slot(ALPHA, GEN);
    let worktree = manager.slot_path(&slot);

    with_live_run(
        &fixture,
        &harness,
        Ceiling::unlimited(),
        &adapters,
        |run, seams, hooks| {
            let first = run.step(seams, hooks).expect("the first attempt settles");
            assert!(
                matches!(
                    first,
                    Progress::Settled {
                        accepted: false,
                        ..
                    }
                ),
                "{first:?}"
            );
            assert!(run.fold().ready_retry(ALPHA), "the generation is retained");
            assert!(worktree.exists());

            let git_file = std::fs::read_to_string(worktree.join(".git"))
                .expect("a linked worktree's .git file");
            let git_dir = PathBuf::from(
                git_file
                    .trim()
                    .strip_prefix("gitdir: ")
                    .expect("the .git file names the worktree's git dir"),
            );
            crate::workspace_manager::fixture::write_file(&git_dir.join("index.lock"), b"");

            let second = run
                .step(seams, hooks)
                .expect("the retry finds the residue and closes");
            assert_eq!(
                second,
                Progress::GenerationClosed { key: ALPHA },
                "the verification fails and the generation closes instead of retrying"
            );
            assert!(
                !worktree.exists(),
                "the live `Close` arm removes the closed generation's worktree (R9: pruned, \
                 forced, with its administrative residue)"
            );
            assert!(
                !manager.intents().expect("intents").contains(&slot),
                "and its durable intent, which `G4G` measured still present after a live close"
            );
            let closed =
                closed_generations(&TopologyFold::parse_log(&fixture.log_bytes()).expect("parses"));
            assert_eq!(closed.len(), 1);
            assert_eq!(
                closed[0].reason,
                crate::topology::events::GenerationCloseReason::WorktreeMissing
            );

            let third = run
                .step(seams, hooks)
                .expect("the next iteration dispatches afresh");
            assert!(
                matches!(third, Progress::Settled { key: ALPHA, .. }),
                "{third:?}"
            );
        },
    );
    let dispatches: Vec<u32> = TopologyFold::parse_log(&fixture.log_bytes())
        .expect("parses")
        .iter()
        .filter_map(|event| match &event.body {
            TopologyEventBody::TaskDispatched { data } => Some(data.generation.0),
            _ => None,
        })
        .collect();
    assert_eq!(
        dispatches,
        vec![0, 1],
        "a closed generation is never recreated; the next attempt opens generation 1 in its \
         own slot"
    );
}

#[test]
fn over_budget_prefix_without_budget_exceeded_is_not_ending() {
    use crate::topology::events::DerivedOutcome;

    let fixture = Fixture::build(
        "closure-over-budget",
        Damage {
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
    let before = replayed(&fixture);
    assert!(before.ready(ALPHA) && before.structurally_admissible());
    assert!(before.budget_stop().is_none());
    assert_eq!(
        before.derived_outcome(),
        DerivedOutcome::NotEnding,
        "whatever the (unmodeled) spend, a state with admissible work and no \
         `budget_exceeded` is not ending"
    );
    let text = refuses_end(&before, RunOutcome::BudgetExceeded, None);
    assert!(text.contains("not ending"), "{text}");

    let driven = drive(
        &fixture,
        &DriveSeams {
            run_ceiling_usd: Some(0.000_001),
            ..DriveSeams::default()
        },
        3,
    );
    assert!(
        matches!(driven.progress.first(), Some(Ok(Progress::BudgetExceeded))),
        "the ceiling refuses alpha's next spawn and records it before any effect: {:?}",
        driven.progress
    );
    assert!(
        matches!(
            driven.progress.get(1),
            Some(Ok(Progress::Finished {
                outcome: RunOutcome::BudgetExceeded,
                closed: 0,
                ..
            }))
        ),
        "with the record durable, closure ends the run for budget: {:?}",
        driven.progress
    );
    assert!(
        matches!(driven.progress.get(2), Some(Err(error)) if error.to_string().contains("already finished as `budget exceeded`")),
        "{:?}",
        driven.progress
    );
    let kinds = durable_kinds(&fixture);
    assert_eq!(
        &kinds[kinds.len() - 2..],
        ["budget_exceeded", "run_finished"],
        "`budget_exceeded` precedes the budget-driven end: {kinds:?}"
    );
    assert!(driven.runs.is_empty(), "nothing spawned after the stop");
    assert_eq!(driven.entitlements_held, 0);
}

#[test]
fn run_finished_complete_refused_with_queued_candidate() {
    use crate::topology::events::DerivedOutcome;

    let fixture = Fixture::healthy("closure-queued-candidate");
    let planted = plant_queued_candidate(&fixture);
    let fold = replayed(&fixture);
    assert!(
        fold.integration_admissible(),
        "the queued candidate is eligible"
    );
    assert_eq!(fold.derived_outcome(), DerivedOutcome::NotEnding);
    let text = refuses_end(&fold, RunOutcome::Complete, None);
    assert!(
        text.contains("complete") && text.contains("not ending"),
        "{text}"
    );
    refuses_end(&fold, RunOutcome::Parked, None);

    let driven = drive(&fixture, &DriveSeams::default(), 3);
    assert!(
        matches!(
            driven.progress.first(),
            Some(Ok(Progress::Integrated { key: ALPHA, .. }))
        ),
        "the loop integrates the queued candidate rather than ending: {:?}",
        driven.progress
    );
    assert!(
        matches!(
            driven.progress.get(1),
            Some(Ok(Progress::Finished {
                outcome: RunOutcome::Complete,
                closed: 0,
                ..
            }))
        ),
        "and ends Complete once the queue is empty and every task terminal: {:?}",
        driven.progress
    );
    assert_eq!(
        ref_target(&fixture, planted.candidate.candidate_ref.as_str()),
        None,
        "Complete finalization prunes the candidates ref (R11)"
    );
    assert!(report_of(&fixture).retained_candidates.is_empty());
    assert_eq!(finished_events(&driven.log).len(), 1);
}

#[test]
fn run_finished_parked_refused_with_admissible_work() {
    use crate::topology::events::DerivedOutcome;

    let fixture = Fixture::two_tasks("closure-parked-admissible");
    append_events(
        &fixture,
        &[
            dispatched(),
            attempt_started_in(&fixture, 1),
            parked_settlement(1, "q-alpha-parked"),
        ],
    );
    let fold = replayed(&fixture);
    assert_eq!(fold.task_state(ALPHA), Some(TaskState::AwaitingInput));
    assert!(fold.questions_open() && fold.ready(BETA));
    assert_eq!(fold.derived_outcome(), DerivedOutcome::NotEnding);
    let text = refuses_end(&fold, RunOutcome::Parked, None);
    assert!(
        text.contains("parked") && text.contains("not ending"),
        "{text}"
    );
    refuses_end(&fold, RunOutcome::Complete, None);

    let driven = drive(&fixture, &DriveSeams::default(), 1);
    assert!(
        matches!(
            driven.progress.first(),
            Some(Ok(Progress::Settled { key: BETA, .. }))
        ),
        "the open question parks alpha alone; beta runs: {:?}",
        driven.progress
    );
    assert!(
        finished_events(&driven.log).is_empty(),
        "nothing ended the run while work was admissible"
    );
}

#[test]
fn run_finished_parked_or_complete_refused_while_deferred_items_exist() {
    use crate::engine::topology::select::Ceiling;
    use crate::topology::events::DerivedOutcome;

    let fixture = Fixture::healthy("closure-deferred-task");
    let harness = harness();
    let adapters = crate::engine::topology::scaffold::ScaffoldAdapters::rate_limiting();
    with_live_run(
        &fixture,
        &harness,
        Ceiling::unlimited(),
        &adapters,
        |run, seams, hooks| {
            let first = run.step(seams, hooks).expect("the outage defers alpha");
            assert!(
                matches!(
                    first,
                    Progress::Settled {
                        accepted: false,
                        spent_attempt: false,
                        ..
                    }
                ),
                "{first:?}"
            );
            let fold = run.fold();
            assert_eq!(fold.task_state(ALPHA), Some(TaskState::Deferred));
            assert!(fold.backoff_pending());
            assert_eq!(fold.derived_outcome(), DerivedOutcome::NotEnding);
            refuses_end(fold, RunOutcome::Complete, None);
            refuses_end(fold, RunOutcome::Parked, None);

            let second = run.step(seams, hooks).expect("the loop sleeps the backoff");
            assert!(
                matches!(second, Progress::Waited { round: 1, .. }),
                "a deferred task with neither a halt nor a budget stop wakes, it does not close: \
                 {second:?}"
            );
            assert!(
                finished_events(&TopologyFold::parse_log(&fixture.log_bytes()).expect("parses"))
                    .is_empty()
            );
        },
    );

    let fixture = Fixture::two_tasks("closure-deferred-candidate");
    plant_stale_verification(&fixture);
    append_events(
        &fixture,
        &[TopologyEventBody::MergeVerificationUnavailable {
            data: crate::topology::events::MergeVerificationUnavailable {
                sequence: crate::topology::events::SequenceId(1),
                cause: crate::topology::events::UnavailableCause::Infrastructure {
                    kind: crate::topology::events::InfrastructureKind::RunnerSpawnFailure,
                },
                outcome: crate::topology::events::UnavailableOutcome::Deferred { defers: 1 },
                reviews: Vec::new(),
            },
        }],
    );
    let fold = replayed(&fixture);
    assert!(
        fold.queue()
            .expect("started")
            .entries()
            .iter()
            .any(|entry| entry.verification_deferred),
        "the candidate is verification-deferred"
    );
    assert!(fold.backoff_pending() && !fold.integration_admissible());
    assert_eq!(fold.derived_outcome(), DerivedOutcome::NotEnding);
    refuses_end(&fold, RunOutcome::Complete, None);
    refuses_end(&fold, RunOutcome::Parked, None);
    let observed = ledger::observe(
        &fold,
        &replayed_with_events(&fixture).1,
        &ledger::PhysicalInventory::default(),
        &ledger::ProcessLocal::default(),
    );
    assert_eq!(
        observed
            .observation(Row::R14)
            .and_then(|observation| observation.part("verification_defers")),
        Some(Fact::Present(1)),
        "R14's verification-defer counter is the candidate's, consumed once here"
    );
}

#[test]
fn run_finished_halted_and_budget_exceeded_accepted_with_deferred_items() {
    use crate::engine::topology::select::Ceiling;
    use crate::topology::events::DerivedOutcome;

    let fixture = Fixture::two_tasks("closure-halted-deferred");
    let mut hooks = HarnessTopologyHooks::new(harness());
    let (_, mut handle) = resume_as(&fixture, RESUMER, &runtime_holding_the_record(), &mut hooks)
        .expect("the started run resumes");
    plant_live(
        &fixture,
        &mut handle,
        vec![
            dispatched(),
            attempt_started_in(&fixture, 1),
            attempt_finished(
                1,
                AttemptSettlement::Closed {
                    transition: SettlementTransition::Deferred {
                        defers: 1,
                        reason: "the pool was exhausted".to_owned(),
                    },
                    lease: LeaseDisposition::PredictedReleased,
                },
            ),
            for_task(BETA, "beta", dispatched()),
            for_task(BETA, "beta", attempt_started_in(&fixture, 1)),
            for_task(
                BETA,
                "beta",
                attempt_finished(
                    1,
                    AttemptSettlement::Closed {
                        transition: SettlementTransition::Failed {
                            halts_run: true,
                            reason: "the ladder ran out".to_owned(),
                        },
                        lease: LeaseDisposition::PredictedReleased,
                    },
                ),
            ),
        ],
        &mut hooks,
    );
    {
        let fold = &handle.fold;
        assert_eq!(fold.task_state(ALPHA), Some(TaskState::Deferred));
        assert!(
            fold.backoff_pending(),
            "the deferral is pending in the live epoch: nothing woke it"
        );
        assert_eq!(fold.halted_at(), Some(BETA));
        assert_eq!(
            fold.derived_outcome(),
            DerivedOutcome::Ending(RunOutcome::Halted),
            "a halting settlement yields Halted whatever is deferred"
        );
        accepts_end(fold, RunOutcome::Halted, Some(BETA));
        refuses_end(fold, RunOutcome::Parked, None);
        refuses_end(fold, RunOutcome::Complete, None);
        refuses_end(fold, RunOutcome::BudgetExceeded, None);
    }
    let seams = DriveSeams::default();
    let runner = driven_runner(&seams);
    let driven = drive_handle(&fixture, handle, &seams, 2, &runner, &mut hooks);
    assert!(
        matches!(
            driven.progress.first(),
            Some(Ok(Progress::Finished {
                outcome: RunOutcome::Halted,
                closed: 0,
                ..
            }))
        ),
        "the loop's first selection, with alpha still deferred, is the halted closure: {:?}",
        driven.progress
    );
    assert!(
        matches!(driven.progress.get(1), Some(Err(error)) if error.to_string().contains("already finished as `halted`")),
        "{:?}",
        driven.progress
    );
    let ends = finished_events(&driven.log);
    assert_eq!(ends.len(), 1);
    assert_eq!(
        (ends[0].outcome.clone(), ends[0].halted_at),
        (RunOutcome::Halted, Some(BETA))
    );
    assert_eq!(
        replayed(&fixture).task_state(ALPHA),
        Some(TaskState::Deferred),
        "the deferral is void with the halted run, not woken by it"
    );

    let fixture = Fixture::two_tasks("closure-budget-deferred");
    let harness = harness();
    let adapters = crate::engine::topology::scaffold::ScaffoldAdapters::rate_limiting();
    with_live_run(
        &fixture,
        &harness,
        Ceiling {
            run_usd: Some(0.2),
            task_usd: None,
        },
        &adapters,
        |run, seams, hooks| {
            let first = run.step(seams, hooks).expect("the outage defers alpha");
            assert!(
                matches!(first, Progress::Settled { key: ALPHA, .. }),
                "{first:?}"
            );
            assert_eq!(run.fold().task_state(ALPHA), Some(TaskState::Deferred));
            let second = run.step(seams, hooks).expect("the ceiling refuses beta");
            assert!(matches!(second, Progress::BudgetExceeded), "{second:?}");
            let fold = run.fold();
            assert!(fold.backoff_pending(), "the deferral is still pending");
            assert_eq!(
                fold.derived_outcome(),
                DerivedOutcome::Ending(RunOutcome::BudgetExceeded),
                "pending backoff never blocks BudgetExceeded once common holds"
            );
            accepts_end(fold, RunOutcome::BudgetExceeded, None);
            refuses_end(fold, RunOutcome::Parked, None);
            refuses_end(fold, RunOutcome::Complete, None);
            let third = run
                .step(seams, hooks)
                .expect("closure ends the run for budget");
            assert!(
                matches!(
                    third,
                    Progress::Finished {
                        outcome: RunOutcome::BudgetExceeded,
                        closed: 0,
                        ..
                    }
                ),
                "{third:?}"
            );
            assert_eq!(
                run.fold().task_state(ALPHA),
                Some(TaskState::Deferred),
                "step (5b) appends nothing for a deferred item: it stays resumably_open"
            );
        },
    );
    let ends = finished_events(&TopologyFold::parse_log(&fixture.log_bytes()).expect("parses"));
    assert_eq!(ends.len(), 1);
    assert_eq!(ends[0].outcome, RunOutcome::BudgetExceeded);

    let fresh = Arc::new(Mutex::new(HookHarness::new()));
    let (_, handle) =
        resume_with_real_refs(&fixture, &fresh).expect("a budget-stopped run resumes");
    assert_eq!(handle.fold.task_state(ALPHA), Some(TaskState::Pending));
    assert!(handle.fold.budget_stop().is_none());

    let fixture = Fixture::two_tasks("closure-halted-verification-deferred");
    let planted = plant_queued_candidate(&fixture);
    let mut hooks = HarnessTopologyHooks::new(Arc::new(Mutex::new(HookHarness::new())));
    let (_, mut handle) = resume_as(&fixture, RESUMER, &runtime_holding_the_record(), &mut hooks)
        .expect("the started run resumes");
    let pin = plant_live_verification_deferral(&fixture, &mut handle, &planted, &mut hooks);
    plant_live(
        &fixture,
        &mut handle,
        vec![
            for_task(BETA, "beta", dispatched()),
            for_task(BETA, "beta", attempt_started_in(&fixture, 1)),
            for_task(
                BETA,
                "beta",
                attempt_finished(
                    1,
                    AttemptSettlement::Closed {
                        transition: SettlementTransition::Failed {
                            halts_run: true,
                            reason: "the ladder ran out".to_owned(),
                        },
                        lease: LeaseDisposition::PredictedReleased,
                    },
                ),
            ),
        ],
        &mut hooks,
    );
    {
        let fold = &handle.fold;
        assert!(
            verification_deferred(fold),
            "the candidate is verification-deferred live"
        );
        assert!(fold.backoff_pending() && fold.halted_at() == Some(BETA));
        assert_eq!(
            fold.derived_outcome(),
            DerivedOutcome::Ending(RunOutcome::Halted),
            "a halting settlement yields Halted with a verification deferred"
        );
        accepts_end(fold, RunOutcome::Halted, Some(BETA));
        refuses_end(fold, RunOutcome::Complete, None);
        refuses_end(fold, RunOutcome::Parked, None);
    }
    let seams = DriveSeams::default();
    let runner = driven_runner(&seams);
    let driven = drive_handle(&fixture, handle, &seams, 2, &runner, &mut hooks);
    assert!(
        matches!(
            driven.progress.first(),
            Some(Ok(Progress::Finished {
                outcome: RunOutcome::Halted,
                closed: 0,
                ..
            }))
        ),
        "the halted closure finishes over a verification-deferred candidate: {:?}",
        driven.progress
    );
    assert!(
        matches!(driven.progress.get(1), Some(Err(error)) if error.to_string().contains("already finished as `halted`")),
        "{:?}",
        driven.progress
    );
    let ends = finished_events(&driven.log);
    assert_eq!(ends.len(), 1);
    assert_eq!(
        (ends[0].outcome.clone(), ends[0].halted_at),
        (RunOutcome::Halted, Some(BETA))
    );
    assert!(
        verification_deferred(&replayed(&fixture)),
        "the deferral is void with the halted run, not woken by it"
    );
    assert_eq!(
        ref_target(&fixture, planted.candidate.candidate_ref.as_str()).as_deref(),
        Some(planted.commit.as_str()),
        "Halted retains the deferred candidate's candidates ref (R11)"
    );
    assert!(
        ref_target(&fixture, pin.as_str()).is_none(),
        "and finalization's step (iv) pruned its prepared pin, as at every outcome"
    );

    let fixture = Fixture::two_tasks("closure-budget-verification-deferred");
    let planted = plant_queued_candidate(&fixture);
    let mut hooks = HarnessTopologyHooks::new(Arc::new(Mutex::new(HookHarness::new())));
    let (_, mut handle) = resume_as(&fixture, RESUMER, &runtime_holding_the_record(), &mut hooks)
        .expect("the started run resumes");
    let epoch = handle.fold.epoch().expect("the resume opened an epoch").0;
    let pin = plant_live_verification_deferral(&fixture, &mut handle, &planted, &mut hooks);
    plant_live(
        &fixture,
        &mut handle,
        vec![budget_exceeded(epoch)],
        &mut hooks,
    );
    {
        let fold = &handle.fold;
        assert!(verification_deferred(fold) && fold.backoff_pending());
        assert!(fold.budget_stop().is_some());
        assert_eq!(
            fold.derived_outcome(),
            DerivedOutcome::Ending(RunOutcome::BudgetExceeded),
            "a pending verification backoff never blocks BudgetExceeded once common holds"
        );
        accepts_end(fold, RunOutcome::BudgetExceeded, None);
        refuses_end(fold, RunOutcome::Parked, None);
        refuses_end(fold, RunOutcome::Complete, None);
    }
    let seams = DriveSeams::default();
    let runner = driven_runner(&seams);
    let driven = drive_handle(&fixture, handle, &seams, 1, &runner, &mut hooks);
    assert!(
        matches!(
            driven.progress.first(),
            Some(Ok(Progress::Finished {
                outcome: RunOutcome::BudgetExceeded,
                closed: 0,
                ..
            }))
        ),
        "the budget closure finishes over a verification-deferred candidate: {:?}",
        driven.progress
    );
    let ends = finished_events(&driven.log);
    assert_eq!(ends.len(), 1);
    assert_eq!(ends[0].outcome, RunOutcome::BudgetExceeded);
    assert!(
        verification_deferred(&replayed(&fixture)),
        "step (5b) appends nothing for a deferred candidate: it stays resumably_open"
    );
    assert_eq!(
        ref_target(&fixture, planted.candidate.candidate_ref.as_str()).as_deref(),
        Some(planted.commit.as_str()),
        "BudgetExceeded retains the deferred candidate's candidates ref (R11)"
    );
    assert!(
        ref_target(&fixture, pin.as_str()).is_none(),
        "and its prepared pin is pruned by step (iv)"
    );
    let fresh = Arc::new(Mutex::new(HookHarness::new()));
    let (_, handle) =
        resume_with_real_refs(&fixture, &fresh).expect("a budget-stopped run resumes");
    assert!(
        !verification_deferred(&handle.fold),
        "the resume wakes the deferred candidate"
    );
    assert!(handle.fold.budget_stop().is_none());
}

fn verification_deferred(fold: &TopologyFold) -> bool {
    fold.queue().is_some_and(|queue| {
        queue
            .entries()
            .iter()
            .any(|entry| entry.verification_deferred)
    })
}

fn plant_live_verification_deferral(
    fixture: &Fixture,
    handle: &mut RunHandle,
    planted: &PlantedTransaction,
    hooks: &mut dyn TopologyHooks,
) -> GitRef {
    use crate::workspace_manager::fixture::git;
    let moved = commit_on(
        fixture,
        fixture.base_sha.as_str(),
        "moved.txt",
        "the head moved\n",
        "upstroke: the head moved",
    );
    let proposal = commit_on(
        fixture,
        moved.as_str(),
        "candidate.txt",
        "the candidate edit\n",
        "upstroke: proposal s0",
    );
    let pin = crate::engine::topology::integrate::prepared_pin_ref(
        RUN_ID,
        crate::topology::events::SequenceId(0),
    );
    git(
        &fixture.repo_root,
        &["update-ref", pin.as_str(), proposal.as_str()],
    );
    plant_live(
        fixture,
        handle,
        vec![
            TopologyEventBody::MergeVerificationStarted {
                data: crate::topology::events::MergeVerificationStarted {
                    sequence: crate::topology::events::SequenceId(0),
                    candidate: planted.candidate.clone(),
                    basis: crate::topology::events::VerificationBasis::StaleClean {
                        prepared_ref: pin.clone(),
                    },
                    expected_head: moved,
                    proposed_sha: proposal,
                },
            },
            TopologyEventBody::MergeVerificationUnavailable {
                data: crate::topology::events::MergeVerificationUnavailable {
                    sequence: crate::topology::events::SequenceId(0),
                    cause: crate::topology::events::UnavailableCause::Infrastructure {
                        kind: crate::topology::events::InfrastructureKind::RunnerSpawnFailure,
                    },
                    outcome: crate::topology::events::UnavailableOutcome::Deferred { defers: 1 },
                    reviews: Vec::new(),
                },
            },
        ],
        hooks,
    );
    pin
}

fn recorded_spend(fixture: &Fixture) -> f64 {
    crate::engine::topology::select::Spend::replay(
        &TopologyFold::parse_log(&fixture.log_bytes()).expect("the planted log parses"),
    )
    .run_usd()
}

fn step_until_budget_stop(
    run: &mut crate::engine::topology::run::TopologyRun,
    seams: &crate::engine::topology::run::RunSeams<'_>,
    hooks: &mut dyn TopologyHooks,
) -> Vec<String> {
    let mut shapes = Vec::new();
    for _ in 0..6 {
        let step = run.step(seams, hooks);
        shapes.push(progress_shape(&step));
        if matches!(step, Ok(Progress::BudgetExceeded)) {
            return shapes;
        }
    }
    panic!("no budget stop within six steps: {shapes:?}");
}

#[test]
fn a_fault_between_the_closure_close_and_its_scrub_is_reclaimed_by_the_next_resume() {
    use crate::engine::topology::select::Ceiling;
    use crate::topology::fold::GenerationClass;

    let fixture = Fixture::two_tasks("closure-prefix-fault");
    publish_alpha(&fixture);
    let shared = harness();
    let adapters = crate::engine::topology::scaffold::ScaffoldAdapters::erroring();
    let manager = fixture.manager();
    let slot = crate::engine::topology::dispatch::task_slot(BETA, GEN);
    let worktree = manager.slot_path(&slot);
    let refs_before = candidates_refs_of(&fixture);
    assert_eq!(
        refs_before.len(),
        1,
        "alpha's candidates ref stands before the closure: {refs_before:?}"
    );
    let mut armed = ArmedFinalization::answering_at_nth(
        &shared,
        (
            EffectSiteId::Worktree(WorktreeSite::Remove),
            HookPhase::Before,
        ),
        Injection::Error,
        2,
    );
    let error = with_live_run_hooked(
        &fixture,
        &mut armed,
        Ceiling {
            run_usd: Some(recorded_spend(&fixture) + 0.01),
            task_usd: None,
        },
        &adapters,
        |run, seams, hooks| {
            let shapes = step_until_budget_stop(run, seams, hooks);
            assert_eq!(
                shapes,
                vec!["settled(k1, false)", "BudgetExceeded"],
                "alpha's recorded cost and beta's one attempt meet the ceiling"
            );
            assert!(
                matches!(
                    run.fold()
                        .task(BETA)
                        .and_then(|task| task.generations.first())
                        .map(|generation| &generation.class),
                    Some(GenerationClass::RetainedIdle { .. })
                ),
                "beta's session is retained at the stop: {shapes:?}"
            );
            run.step(seams, hooks)
                .expect_err("the scrub after the close is refused, and the command ends")
        },
    );
    assert!(
        message(&error).contains("Worktree.Remove") || message(&error).contains("injected"),
        "{}",
        message(&error)
    );
    assert_eq!(
        shared.lock().unwrap_or_else(PoisonError::into_inner).count(
            EffectSiteId::Worktree(WorktreeSite::Remove),
            HookPhase::Before
        ),
        2,
        "the resume's scrub of alpha's closed generation came first; the closure's scrub of \
         beta's is the one faulted"
    );
    let log = TopologyFold::parse_log(&fixture.log_bytes()).expect("the log parses");
    let closed = closed_generations(&log);
    assert_eq!(
        closed.len(),
        1,
        "one close for the retained generation: {closed:?}"
    );
    assert_eq!((closed[0].key, closed[0].generation), (BETA, GEN));
    assert!(
        finished_events(&log).is_empty(),
        "the fault stopped closure before `run_finished`"
    );
    assert!(
        worktree.exists() && manager.intents().expect("intents").contains(&slot),
        "the fault came before the removal: the worktree and intent stand"
    );
    assert_eq!(
        log.iter()
            .filter(|event| matches!(event.body, TopologyEventBody::BudgetExceeded { .. }))
            .count(),
        1
    );

    let (recovered, handle) =
        resume_with_real_refs(&fixture, &harness()).expect("the interrupted closure resumes");
    assert!(
        !worktree.exists() && !manager.intents().expect("intents").contains(&slot),
        "the resume reclaims the closed generation's worktree and intent"
    );
    assert_eq!(
        candidates_refs_of(&fixture),
        refs_before,
        "every candidates ref is kept"
    );
    assert!(
        recovered.resumed.budget_stop_cleared,
        "the epoch's stop is cleared"
    );
    assert!(handle.fold.budget_stop().is_none() && handle.fold.finished().is_none());
    assert_eq!(
        closed_generations(&TopologyFold::parse_log(&fixture.log_bytes()).expect("parses")).len(),
        1,
        "the resume closes nothing again"
    );
    let seams = DriveSeams {
        run_ceiling_usd: Some(0.2),
        ..DriveSeams::default()
    };
    let runner = driven_runner(&seams);
    let mut hooks = HarnessTopologyHooks::new(harness());
    let driven = drive_handle(&fixture, handle, &seams, 1, &runner, &mut hooks);
    assert!(
        matches!(driven.progress.first(), Some(Ok(Progress::BudgetExceeded))),
        "the ceiling is met again in the new epoch: {:?}",
        driven.progress
    );
    let log = TopologyFold::parse_log(&fixture.log_bytes()).expect("the log parses");
    let mut resumes = 0u32;
    let mut stops: Vec<(u32, u32)> = Vec::new();
    for event in &log {
        match &event.body {
            TopologyEventBody::RunResumed { .. } => resumes += 1,
            TopologyEventBody::BudgetExceeded { data } => stops.push((data.epoch.0, resumes)),
            _ => {}
        }
    }
    assert_eq!(
        stops,
        vec![(1, 1), (2, 2)],
        "a budget stop per epoch as (epoch, resumes before it)"
    );
}

#[test]
fn an_append_error_at_the_run_ending_close_ends_the_command_and_the_next_resume_closes_the_generation()
 {
    use crate::engine::topology::select::Ceiling;
    use crate::topology::events::GenerationCloseReason;
    use crate::topology::fold::GenerationClass;

    for (point, durable, fail_barrier) in [
        (SubEffectPoint::Written, false, false),
        (SubEffectPoint::WrittenFull, true, false),
        (SubEffectPoint::WrittenFull, true, true),
    ] {
        let tag = format!(
            "close-append-{point}{}",
            if fail_barrier { "-barrier-fails" } else { "" }
        );
        let fixture = Fixture::two_tasks(&tag);
        publish_alpha(&fixture);
        let shared = harness();
        let adapters = crate::engine::topology::scaffold::ScaffoldAdapters::erroring();
        let manager = fixture.manager();
        let slot = crate::engine::topology::dispatch::task_slot(BETA, GEN);
        let worktree = manager.slot_path(&slot);
        let refs_before = candidates_refs_of(&fixture);
        assert_eq!(refs_before.len(), 1, "{tag}: alpha's candidates ref stands");
        let untouched_after = [
            EffectSiteId::Worktree(WorktreeSite::Remove),
            EffectSiteId::Worktree(WorktreeSite::RemoveIntent),
            EffectSiteId::RunDir(RunDirSite::WriteReport),
        ];
        let (error, poisoned, counts_before) = with_live_run(
            &fixture,
            &shared,
            Ceiling {
                run_usd: Some(recorded_spend(&fixture) + 0.01),
                task_usd: None,
            },
            &adapters,
            |run, seams, hooks| {
                let shapes = step_until_budget_stop(run, seams, hooks);
                assert_eq!(
                    shapes,
                    vec!["settled(k1, false)", "BudgetExceeded"],
                    "{tag}: alpha's recorded cost and beta's one attempt meet the ceiling"
                );
                assert!(
                    matches!(
                        run.fold()
                            .task(BETA)
                            .and_then(|task| task.generations.first())
                            .map(|generation| &generation.class),
                        Some(GenerationClass::RetainedIdle { .. })
                    ),
                    "{tag}: beta's session is retained at the stop: {shapes:?}"
                );
                let counts_before: Vec<u32> = {
                    let mut seen = shared.lock().unwrap_or_else(PoisonError::into_inner);
                    seen.arm(
                        EffectSiteId::Event(EventSite::Append),
                        point,
                        InjectionMode::ErrorReturn,
                    )
                    .expect("the point supports an error return");
                    if fail_barrier {
                        seen.arm(
                            EffectSiteId::Event(EventSite::OpenLog),
                            SubEffectPoint::SyncPrefix,
                            InjectionMode::ErrorReturn,
                        )
                        .expect("the barrier supports an error return");
                    }
                    untouched_after
                        .iter()
                        .map(|site| seen.count(*site, HookPhase::Before))
                        .collect()
                };
                let error = run
                    .step(seams, hooks)
                    .expect_err("the generation_closed append errors and ends the command");
                (error, run.fold().is_poisoned(), counts_before)
            },
        );
        let text = message(&error);
        assert!(
            text.contains("generation_closed"),
            "{tag}: the protocol names the event kind: {text}"
        );
        assert_eq!(
            text.contains("undetermined"),
            fail_barrier,
            "{tag}: the outcome is undetermined exactly when the replacement barrier failed \
             after the whole line was written, and asserted otherwise: {text}"
        );
        assert!(poisoned, "{tag}: the fold is poisoned");
        assert!(
            worktree.exists() && manager.intents().expect("intents").contains(&slot),
            "{tag}: the error came before the scrub: the worktree and intent stand"
        );
        {
            let seen = shared.lock().unwrap_or_else(PoisonError::into_inner);
            for (site, before) in untouched_after.iter().zip(counts_before) {
                assert_eq!(
                    seen.count(*site, HookPhase::Before),
                    before,
                    "{tag}: `{site}` ran after the append error"
                );
            }
        }
        assert!(
            !fixture.public().join("report.json").exists(),
            "{tag}: no report was derived from the poisoned fold"
        );
        let log =
            TopologyFold::parse_log(&fixture.log_bytes()).expect("the reader drops a torn tail");
        assert_eq!(
            closed_generations(&log).len(),
            usize::from(durable),
            "{tag}: the close is durable exactly when the whole line was written"
        );
        assert!(finished_events(&log).is_empty(), "{tag}");

        let (recovered, handle) =
            resume_with_real_refs(&fixture, &harness()).expect("the interrupted closure resumes");
        assert_log_replays_twice_equal(&fixture, Some(&handle.fold), &tag);
        assert!(
            !worktree.exists() && !manager.intents().expect("intents").contains(&slot),
            "{tag}: the resume reclaims the closed generation's worktree and intent"
        );
        assert_eq!(
            candidates_refs_of(&fixture),
            refs_before,
            "{tag}: every candidates ref is kept"
        );
        assert!(
            recovered.resumed.budget_stop_cleared,
            "{tag}: the epoch's stop is cleared"
        );
        assert!(handle.fold.budget_stop().is_none() && handle.fold.finished().is_none());
        let closed = closed_generations(
            &TopologyFold::parse_log(&fixture.log_bytes()).expect("the log parses"),
        );
        assert_eq!(
            closed.len(),
            1,
            "{tag}: one close for beta's generation: {closed:?}"
        );
        assert_eq!((closed[0].key, closed[0].generation), (BETA, GEN), "{tag}");
        let expected = if durable {
            GenerationCloseReason::RunEnding {
                outcome: RunOutcome::BudgetExceeded,
            }
        } else {
            GenerationCloseReason::ResumeDiscardsRetainedSession
        };
        assert_eq!(
            closed[0].reason, expected,
            "{tag}: a durable close is the closure's own; a torn one is redone by the resume"
        );
    }
}

#[test]
fn run_finished_budget_exceeded_refused_after_halting_drain_settlement() {
    use crate::topology::events::DerivedOutcome;

    let fixture = Fixture::healthy("closure-halting-drain");
    let mut hooks = HarnessTopologyHooks::new(harness());
    let (_, mut handle) = resume_as(&fixture, RESUMER, &runtime_holding_the_record(), &mut hooks)
        .expect("the started run resumes");
    let epoch = handle.fold.epoch().expect("the resume opened an epoch").0;
    plant_live(
        &fixture,
        &mut handle,
        vec![
            dispatched(),
            attempt_started(1),
            budget_exceeded(epoch),
            attempt_finished(
                1,
                AttemptSettlement::Closed {
                    transition: SettlementTransition::Failed {
                        halts_run: true,
                        reason: "the drained settlement halts".to_owned(),
                    },
                    lease: LeaseDisposition::PredictedReleased,
                },
            ),
        ],
        &mut hooks,
    );
    let fold = handle.fold.clone();
    assert!(fold.budget_stop().is_some() && fold.halted_at() == Some(ALPHA));
    assert_eq!(
        fold.derived_outcome(),
        DerivedOutcome::Ending(RunOutcome::Halted),
        "halt outranks budget"
    );
    let text = refuses_end(&fold, RunOutcome::BudgetExceeded, None);
    assert!(text.contains("budget") && text.contains("halted"), "{text}");
    accepts_end(&fold, RunOutcome::Halted, Some(ALPHA));

    let seams = DriveSeams::default();
    let runner = driven_runner(&seams);
    let driven = drive_handle(&fixture, handle, &seams, 1, &runner, &mut hooks);
    assert!(
        matches!(
            driven.progress.first(),
            Some(Ok(Progress::Finished {
                outcome: RunOutcome::Halted,
                closed: 0,
                ..
            }))
        ),
        "{:?}",
        driven.progress
    );
    let ends = finished_events(&driven.log);
    assert_eq!(ends.len(), 1);
    assert_eq!(
        (ends[0].outcome.clone(), ends[0].halted_at),
        (RunOutcome::Halted, Some(ALPHA))
    );
    assert!(
        ref_target(&fixture, fixture.started.integration_ref.as_str()).is_some(),
        "the integration ref is not finalization's to touch"
    );
}

#[test]
fn run_finished_halted_accepted_after_declined_verification_park() {
    let options =
        crate::engine::coordinator::topology_question_options(crate::ir::QuestionKind::Clarify);
    let fixture = Fixture::two_tasks("closure-declined-park");
    let (candidate, _, _) = plant_stale_verification(&fixture);
    append_events(
        &fixture,
        &[TopologyEventBody::MergeVerificationUnavailable {
            data: crate::topology::events::MergeVerificationUnavailable {
                sequence: crate::topology::events::SequenceId(1),
                cause: crate::topology::events::UnavailableCause::HumanRequired {
                    verdict: "a person must decide this integration".to_owned(),
                },
                outcome: crate::topology::events::UnavailableOutcome::Parked {
                    question: crate::topology::events::FrozenQuestion {
                        id: crate::ir::QuestionId("q-park-declined".to_owned()),
                        key: ALPHA,
                        kind: crate::ir::QuestionKind::Clarify,
                        context: "integration verification needs a person".to_owned(),
                        options,
                    },
                },
                reviews: Vec::new(),
            },
        }],
    );
    let driven = drive(
        &fixture,
        &DriveSeams {
            answer: Some(crate::ir::Answer::Declined),
            answer_delivery: AnswerDelivery::Blocking,
            halts_run: true,
            ..DriveSeams::default()
        },
        3,
    );
    assert!(
        matches!(
            driven.progress.first(),
            Some(Ok(Progress::Answered {
                key: ALPHA,
                declined: true,
                ..
            }))
        ),
        "the hard block ingests the decline: {:?}",
        driven.progress
    );
    assert!(
        matches!(
            driven.progress.get(1),
            Some(Ok(Progress::Finished {
                outcome: RunOutcome::Halted,
                closed: 0,
                ..
            }))
        ),
        "and the closure ends the run Halted: {:?}",
        driven.progress
    );
    let fold = replayed(&fixture);
    assert_eq!(fold.halted_at(), Some(ALPHA));
    assert_eq!(fold.task_state(ALPHA), Some(TaskState::Failed));
    assert_eq!(fold.finished(), Some(&RunOutcome::Halted));
    assert!(
        fold.queue().expect("started").is_empty(),
        "a declined verification park consumes the queue position (R6)"
    );
    assert_eq!(
        ref_target(&fixture, candidate.candidate_ref.as_str()).as_deref(),
        Some(candidate.commit_sha.as_str()),
        "Halted retains the candidates ref (R11, forensic)"
    );
    let report = report_of(&fixture);
    assert_eq!(report.outcome, Some(RunOutcome::Halted));
    assert_eq!(report.halted_at, Some(ALPHA.0));
    assert!(
        report
            .retained_candidates
            .iter()
            .any(|retained| retained.candidates_ref == candidate.candidate_ref.as_str()),
        "and the report lists it: {:?}",
        report.retained_candidates
    );
}

#[test]
fn replayed_conflicting_outcome_refused() {
    let fixture = Fixture::build(
        "closure-conflicting-outcome",
        Damage {
            extra: vec![
                dispatched(),
                attempt_started(1),
                parked_settlement(1, "q-alpha-parked"),
                run_finished(RunOutcome::Complete, None),
            ],
            ..Damage::default()
        },
    );
    let events = TopologyFold::parse_log(&fixture.log_bytes()).expect("the forged log parses");
    let error = TopologyFold::replay(fixture.inputs(), &events)
        .expect_err("the checked replay refuses the conflicting outcome");
    assert!(
        matches!(
            error,
            crate::topology::fold::FoldError::OutcomeMismatch { .. }
        ),
        "{error}"
    );
    let text = error.to_string();
    assert!(
        text.contains("complete") && text.contains("parked"),
        "the refusal names both outcomes: {text}"
    );

    let harness = harness();
    let runtime = runtime_holding_the_record();
    let certifies = AlwaysCertifies;
    let given = Given::healthy(&fixture, &runtime, &certifies);
    let before = fixture.log_bytes();
    let (result, _) = resume(&fixture, &harness, &given);
    let refused = message(&result.expect_err("a resume refuses at the barrier"));
    assert!(
        refused.contains("parked") && refused.contains("complete"),
        "the barrier's checked replay carries the same refusal: {refused}"
    );
    assert_eq!(
        fixture.log_bytes(),
        before,
        "nothing appended; the run stays resumable"
    );
    assert!(
        !fixture.public().join("report.json").exists(),
        "no report is derived from a log the fold refuses"
    );
}
