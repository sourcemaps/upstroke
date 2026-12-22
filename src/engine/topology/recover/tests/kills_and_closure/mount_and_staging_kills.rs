#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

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

pub(super) fn run_a_kill_before_the_gate_containers_git_view_is_mounted_is_reclaimed_by_the_next_resume()
 {
    a_kill_at_the_gate_containers_git_view_mount_is_reclaimed_by_the_next_resume(
        HookPhase::Before,
        "mount-kill-before-engine",
    );
}

pub(super) fn run_a_kill_after_the_gate_containers_git_view_is_mounted_is_reclaimed_by_the_next_resume()
 {
    a_kill_at_the_gate_containers_git_view_mount_is_reclaimed_by_the_next_resume(
        HookPhase::After,
        "mount-kill-after-engine",
    );
}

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

pub(super) fn run_a_kill_after_the_staging_intent_leaves_an_intent_the_next_resume_reclaims_and_the_candidate_integrates()
 {
    a_kill_between_the_staging_intent_and_its_worktree_leaves_an_intent_the_next_resume_reclaims(
        "after-staging-intent",
        EffectSiteId::Worktree(WorktreeSite::WriteStagingIntent),
        "kill-after-staging-intent",
    );
}

pub(super) fn run_a_kill_before_the_staging_worktree_is_added_leaves_an_intent_the_next_resume_reclaims_and_the_candidate_integrates()
 {
    a_kill_between_the_staging_intent_and_its_worktree_leaves_an_intent_the_next_resume_reclaims(
        "before-staging-add",
        EffectSiteId::Worktree(WorktreeSite::AddStaging),
        "kill-before-staging-add",
    );
}

pub(super) fn run_a_kill_after_the_proposals_pin_leaves_a_pinned_staging_worktree_the_next_resume_reclaims_with_its_pin_and_the_candidate_integrates()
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
