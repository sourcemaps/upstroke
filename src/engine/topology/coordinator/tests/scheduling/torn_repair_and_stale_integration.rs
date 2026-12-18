#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::super::*;

fn served_while_a_repair_waits(
    tag: &str,
    failing: &[(u32, u32)],
    at: TearAt,
    torn: Torn,
    residue: bool,
) {
    let (what, tag, failing) = (tag.to_owned(), tag.to_owned(), failing.to_vec());
    bounded(&what, move || {
        let tasks = two_independent();
        let plans = WidePlans {
            gates: 2,
            ..WidePlans::default()
        };
        let mut wide = Wide::started_with(&tag, &tasks, 2, plans, holding(&tasks, &failing));
        let common = wide.env.fixture.manager.common_git_dir().to_path_buf();
        let leftover = common.join("worktrees").join("residue");
        let mut hooks = TearHeld::new(&wide, "foreign-held", at);
        hooks.tearing(torn);
        if residue {
            let slot = crate::engine::topology::dispatch::task_slot(TaskKey(9), GenerationId(0));
            wide.env
                .fixture
                .manager
                .write_intent(&mut crate::workspace_manager::NoHooks, &slot)
                .expect("the residue's intent");
            let checkout = wide.env.fixture.manager.slot_path(&slot).join(".git");
            let (admin, head) = (leftover.clone(), wide.env.fixture.head.clone());
            let (TearAt::Fold(when) | TearAt::Access(when, _)) = at;
            hooks.also = Some((
                when,
                Box::new(move || {
                    crate::workspace_manager::fixture::write_file(
                        &admin.join("HEAD"),
                        format!("{head}\n").as_bytes(),
                    );
                    crate::workspace_manager::fixture::write_file(
                        &admin.join("gitdir"),
                        format!(
                            "{}\n",
                            crate::workspace_manager::fixture::as_git_writes_it(&checkout)
                        )
                        .as_bytes(),
                    );
                    crate::workspace_manager::fixture::write_file(&admin.join("commondir"), b"");
                }),
            ));
        }
        let planted = hooks.planted();
        let pipelines = wide.env.pipelines();
        let runner = Arc::clone(&wide.env.runner);
        let mut scheduler = Scheduler::scripted(&runner, alpha_waits_for_the_tear(planted));
        let slept = crate::workspace_manager::fixture::slept_pauses();
        let progress = wide
            .run
            .run_concurrently(
                &wide.env.seams(),
                &pipelines,
                &mut hooks,
                Some(&mut scheduler),
            )
            .expect("the access is passed once the coordinator served a pipeline meanwhile");
        assert_eq!(
            crate::workspace_manager::fixture::slept_pauses(),
            slept,
            "no wait of a registry access the coordinator made slept on its thread"
        );
        drop(scheduler);
        hooks
            .finish()
            .expect("an invocation reached the runner while the access waited on the tear");
        drop(hooks);
        assert_eq!(outcome_of(&progress), RunOutcome::Complete);
        assert!(
            !leftover.exists(),
            "the repair removed the dead add's residue"
        );
        assert!(wide.run.invocations_balance());
    });
}

/// The follow-up C record's §6.11: C's instance-only repair (C-I1) waits
/// through the coordinator. The residue is an earlier incarnation's: its
/// intent of a slot, and the registration of its own instance of that slot,
/// torn as a killed `git worktree add` leaves it. The repair's plan names
/// that instance by its tag, and the removal that takes it meets a foreign
/// registration torn at its own start; a pipeline is served while it
/// waits. At `905ed0c8`, the provisional merge of #329's head `ce55ca91`
/// (not #329's final head), the instance's removal slept on the
/// coordinator's thread, no pipeline was served, and the access refused
/// at its deadline.
fn served_while_an_earlier_instances_repair_waits(
    tag: &str,
    failing: &[(u32, u32)],
    at: TearAt,
    torn: Torn,
) {
    let (what, tag, failing) = (tag.to_owned(), tag.to_owned(), failing.to_vec());
    bounded(&what, move || {
        let tasks = two_independent();
        let plans = WidePlans {
            gates: 2,
            ..WidePlans::default()
        };
        let mut wide = Wide::started_with(&tag, &tasks, 2, plans, holding(&tasks, &failing));
        let common = wide.env.fixture.manager.common_git_dir().to_path_buf();
        let leftover = common.join("worktrees").join("earlier-residue");
        let mut hooks = TearHeld::new(&wide, "foreign-held", at);
        hooks.tearing(torn);
        let earlier = WorkspaceManager::derive(
            &wide.env.fixture.base,
            &wide.env.fixture.private,
            crate::workspace_manager::fixture::RUN_ID,
            "inc-earlier",
        )
        .expect("a manager of the run's earlier incarnation");
        assert_ne!(
            earlier.instance_tag(),
            wide.env.fixture.manager.instance_tag(),
            "the residue is another incarnation's"
        );
        let slot = crate::engine::topology::dispatch::task_slot(TaskKey(9), GenerationId(0));
        earlier
            .write_intent(&mut crate::workspace_manager::NoHooks, &slot)
            .expect("the earlier incarnation's intent");
        let checkout = earlier.slot_path(&slot).join(".git");
        let (admin, head) = (leftover.clone(), wide.env.fixture.head.clone());
        let (TearAt::Fold(when) | TearAt::Access(when, _)) = at;
        hooks.also = Some((
            when,
            Box::new(move || {
                crate::workspace_manager::fixture::write_file(
                    &admin.join("HEAD"),
                    format!("{head}\n").as_bytes(),
                );
                crate::workspace_manager::fixture::write_file(
                    &admin.join("gitdir"),
                    format!(
                        "{}\n",
                        crate::workspace_manager::fixture::as_git_writes_it(&checkout)
                    )
                    .as_bytes(),
                );
                crate::workspace_manager::fixture::write_file(&admin.join("commondir"), b"");
            }),
        ));
        let planted = hooks.planted();
        let pipelines = wide.env.pipelines();
        let runner = Arc::clone(&wide.env.runner);
        let mut scheduler = Scheduler::scripted(&runner, alpha_waits_for_the_tear(planted));
        let contended = crate::workspace_manager::contended_attempts(&common);
        let slept = crate::workspace_manager::fixture::slept_pauses();
        let progress = wide
            .run
            .run_concurrently(
                &wide.env.seams(),
                &pipelines,
                &mut hooks,
                Some(&mut scheduler),
            )
            .expect("the access is passed once the coordinator served a pipeline meanwhile");
        assert_eq!(
            crate::workspace_manager::fixture::slept_pauses(),
            slept,
            "no wait of a registry access the coordinator made slept on its thread"
        );
        drop(scheduler);
        hooks
            .finish()
            .expect("an invocation reached the runner while the access waited on the tear");
        drop(hooks);
        assert_eq!(outcome_of(&progress), RunOutcome::Complete);
        assert!(
            crate::workspace_manager::contended_attempts(&common) > contended,
            "the access failed on the tear first"
        );
        assert!(
            !leftover.exists(),
            "the repair removed the earlier incarnation's torn instance"
        );
        assert!(wide.run.invocations_balance());
    });
}

pub(super) fn a_pipeline_is_served_while_an_earlier_instances_repair_removal_waits_on_a_torn_registration()
 {
    served_while_an_earlier_instances_repair_waits(
        "served-earlier-repair-removal",
        &[],
        TearAt::Access(candidate_created_of_beta, 4),
        Torn::GitdirMissing,
    );
}

pub(super) fn a_pipeline_is_served_while_a_verifications_earlier_instance_repair_removal_waits() {
    served_while_an_earlier_instances_repair_waits(
        "served-earlier-verify-repair",
        &[(0, 1)],
        TearAt::Access(retained_attempt_finished_of_beta, 3),
        Torn::GitdirMissing,
    );
}

pub(super) fn a_pipeline_is_served_while_an_intent_removals_repair_plan_waits_on_a_torn_registration()
 {
    served_while_a_repair_waits(
        "registry-served-intent-repair-plan",
        &[],
        TearAt::Access(candidate_created_of_beta, 3),
        Torn::GitdirMissing,
        true,
    );
}

pub(super) fn a_pipeline_is_served_while_an_intent_removals_repair_removal_waits_on_a_torn_registration()
 {
    served_while_a_repair_waits(
        "registry-served-intent-repair-removal",
        &[],
        TearAt::Access(candidate_created_of_beta, 4),
        Torn::GitdirMissing,
        true,
    );
}

pub(super) fn a_pipeline_is_served_while_an_intent_removals_second_revalidation_waits_on_a_torn_registration()
 {
    served_while_a_repair_waits(
        "registry-served-intent-second-revalidation",
        &[],
        TearAt::Access(candidate_created_of_beta, 5),
        Torn::CommondirEmpty,
        true,
    );
}

pub(super) fn a_pipeline_is_served_while_a_verifications_repair_plan_waits_on_a_torn_registration()
{
    served_while_a_repair_waits(
        "registry-served-verify-repair-plan",
        &[(0, 1)],
        TearAt::Access(retained_attempt_finished_of_beta, 2),
        Torn::GitdirMissing,
        true,
    );
}

pub(super) fn a_pipeline_is_served_while_a_verifications_second_revalidation_waits_on_a_torn_registration()
 {
    served_while_a_repair_waits(
        "registry-served-verify-second-revalidation",
        &[(0, 1)],
        TearAt::Access(retained_attempt_finished_of_beta, 4),
        Torn::CommondirEmpty,
        true,
    );
}

pub(super) fn a_pipeline_is_served_while_a_verifications_worktree_read_waits_on_a_torn_registration()
 {
    served_while_a_repair_waits(
        "registry-served-verify-worktree-read",
        &[(0, 1)],
        TearAt::Access(retained_attempt_finished_of_beta, 2),
        Torn::CommondirEmpty,
        false,
    );
}

fn served_while_a_stale_integration_waits(tag: &str, conflicting: bool, at: TearAt) {
    served_while_a_stale_integration_waits_under(
        tag,
        conflicting,
        at,
        Torn::CommondirEmpty,
        alpha_waits_for_gammas_integration,
    );
}

fn served_while_a_stale_integration_waits_under(
    tag: &str,
    conflicting: bool,
    at: TearAt,
    torn: Torn,
    order: fn(&Quiescent<'_>) -> Option<Release>,
) {
    let (what, tag) = (tag.to_owned(), tag.to_owned());
    bounded(&what, move || {
        let tasks = [
            WideTask::independent("beta"),
            WideTask::independent("alpha"),
            if conflicting {
                WideTask::hinted("gamma", &["src/gamma/"], "src/beta/work.txt")
            } else {
                WideTask::independent("gamma")
            },
        ];
        let mut wide =
            Wide::started_with(&tag, &tasks, 3, WidePlans::default(), holding(&tasks, &[]));
        let common = wide.env.fixture.manager.common_git_dir().to_path_buf();
        let before = crate::workspace_manager::contended_attempts(&common);
        let mut hooks = TearHeld::waking(&wide, "foreign-held", at, Wakes::Ended);
        hooks.tearing(torn);
        let pipelines = wide.env.pipelines();
        let runner = Arc::clone(&wide.env.runner);
        let mut scheduler = Scheduler::scripted(&runner, Box::new(order));
        let slept = crate::workspace_manager::fixture::slept_pauses();
        let progress = wide
            .run
            .run_concurrently(
                &wide.env.seams(),
                &pipelines,
                &mut hooks,
                Some(&mut scheduler),
            )
            .expect("the access is passed once the coordinator served a pipeline meanwhile");
        assert_eq!(
            crate::workspace_manager::fixture::slept_pauses(),
            slept,
            "no wait of a registry access the coordinator made slept on its thread"
        );
        drop(scheduler);
        hooks
            .finish()
            .expect("an invocation left the runner while the access waited on the tear");
        drop(hooks);
        assert_eq!(
            outcome_of(&progress),
            if conflicting {
                RunOutcome::Parked
            } else {
                RunOutcome::Complete
            },
            "a conflict's repair leaves the scaffold's conflict unresolved and parks"
        );
        assert!(
            crate::workspace_manager::contended_attempts(&common) > before,
            "the access failed on the tear first"
        );
        let events = wide.env.durable_events();
        assert_eq!(
            count(&events, "merge_rejected"),
            usize::from(conflicting),
            "{:?}",
            kinds_of(&events)
        );
        assert!(wide.run.invocations_balance());
    });
}

pub(super) fn a_pipeline_is_served_while_a_stale_integrations_intent_waits_on_a_torn_registration()
{
    served_while_a_stale_integration_waits(
        "registry-served-stale-intent",
        false,
        TearAt::Access(candidate_created_of_gamma, 4),
    );
}

pub(super) fn a_pipeline_is_served_while_a_stale_integrations_add_gate_waits_on_a_torn_registration()
 {
    served_while_a_stale_integration_waits(
        "registry-served-stale-add-gate",
        false,
        TearAt::Access(candidate_created_of_gamma, 5),
    );
}

pub(super) fn a_pipeline_is_served_while_a_stale_integrations_add_waits_on_a_torn_registration() {
    served_while_a_stale_integration_waits(
        "registry-served-stale-add",
        false,
        TearAt::Access(candidate_created_of_gamma, 6),
    );
}

pub(super) fn a_pipeline_is_served_while_a_stale_integrations_pick_waits_on_a_torn_registration() {
    served_while_a_stale_integration_waits(
        "registry-served-stale-pick",
        false,
        TearAt::Access(candidate_created_of_gamma, 7),
    );
}

pub(super) fn a_pipeline_is_served_while_a_publications_staging_removal_waits_on_a_torn_registration()
 {
    served_while_a_stale_integration_waits_under(
        "registry-served-staging-removal",
        false,
        TearAt::Fold(task_merged_of_gamma),
        Torn::GitdirMissing,
        alpha_waits_for_gammas_merge,
    );
}

pub(super) fn a_pipeline_is_served_while_a_publications_staging_intent_removal_waits_on_a_torn_registration()
 {
    served_while_a_stale_integration_waits_under(
        "registry-served-staging-intent-removal",
        false,
        TearAt::Fold(task_merged_of_gamma),
        Torn::CommondirEmpty,
        alpha_waits_for_gammas_merge,
    );
}

/// The follow-up C record's §6.11, the proposed frozen hunk C-R1: an
/// integration's snapshot reclaim enumerates through its journal's hooks
/// (`integrate.rs`'s `reclaim_snapshots`, `intents_pausing`), so the registry
/// read that discovers earlier incarnations' instances answers the
/// coordinator's messages while a pipeline is live. It is the eighth registry
/// access after gamma's candidate. Without C-R1 (`2c3e413c`) the read slept
/// on the coordinator's thread to its deadline, no pipeline was served, and
/// the integration was refused.
pub(super) fn a_pipeline_is_served_while_an_integrations_snapshot_discovery_waits_on_an_unreadable_registration()
 {
    served_while_a_stale_integration_waits_under(
        "served-integration-discovery",
        false,
        TearAt::Access(candidate_created_of_gamma, 8),
        Torn::GitdirUnreadable,
        alpha_waits_for_gammas_merge,
    );
}

pub(super) fn a_pipeline_is_served_while_a_conflicts_classification_waits_on_a_torn_registration() {
    served_while_a_stale_integration_waits(
        "registry-served-proposal-state",
        true,
        TearAt::Access(candidate_created_of_gamma, 8),
    );
}

pub(super) fn a_pipeline_is_served_while_a_rejections_staging_reclaim_waits_on_a_torn_registration()
{
    served_while_a_stale_integration_waits_under(
        "registry-served-staging-reclaim",
        true,
        TearAt::Fold(merge_rejected_of_gamma),
        Torn::GitdirMissing,
        alpha_waits_for_gammas_integration,
    );
}

pub(super) fn a_pipeline_is_served_while_a_rejections_staging_intent_reclaim_waits_on_a_torn_registration()
 {
    served_while_a_stale_integration_waits(
        "registry-served-staging-intent-reclaim",
        true,
        TearAt::Fold(merge_rejected_of_gamma),
    );
}

pub(super) fn a_pipeline_is_served_while_a_repairs_materialization_waits_on_a_torn_registration() {
    served_while_a_stale_integration_waits(
        "registry-served-repair-materialize",
        true,
        TearAt::Access(repair_dispatched, 4),
    );
}
