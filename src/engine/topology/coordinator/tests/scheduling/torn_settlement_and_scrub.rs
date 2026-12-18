#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::super::*;

fn served_while_alpha_waits(tag: &str, failing: &'static [(u32, u32)], at: TearAt) {
    served_while_alpha_waits_with(tag, failing, at, RunOutcome::Complete, |_, _| {});
}

fn served_while_alpha_waits_with(
    tag: &str,
    failing: &'static [(u32, u32)],
    at: TearAt,
    outcome: RunOutcome,
    prepare: impl FnOnce(&Wide, &mut TearHeld) + Send + 'static,
) {
    let (what, tag) = (tag.to_owned(), tag.to_owned());
    bounded(&what, move || {
        let tasks = two_independent();
        let plans = WidePlans {
            gates: 2,
            ..WidePlans::default()
        };
        let mut wide = Wide::started_with(&tag, &tasks, 2, plans, holding(&tasks, failing));
        let common = wide.env.fixture.manager.common_git_dir().to_path_buf();
        let before = crate::workspace_manager::contended_attempts(&common);
        let mut hooks = TearHeld::new(&wide, "foreign-held", at);
        prepare(&wide, &mut hooks);
        let pipelines = wide.env.pipelines();
        let runner = Arc::clone(&wide.env.runner);
        let mut scheduler = Scheduler::scripted(
            &runner,
            Box::new(beta_settles_while_alpha_holds_its_first_gate),
        );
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
        assert_eq!(outcome_of(&progress), outcome);
        assert!(
            crate::workspace_manager::contended_attempts(&common) > before,
            "the access failed on the tear first"
        );
        assert!(wide.run.invocations_balance());
    });
}

fn candidate_prepared_of_beta(body: &TopologyEventBody) -> bool {
    matches!(body, TopologyEventBody::CandidatePrepared { data } if data.key == TaskKey(0))
}

fn generation_closed_of_beta(body: &TopologyEventBody) -> bool {
    matches!(body, TopologyEventBody::GenerationClosed { data } if data.key == TaskKey(0))
}

pub(super) fn a_pipeline_is_served_while_a_settlements_path_read_waits_on_a_torn_registration() {
    served_while_alpha_waits(
        "registry-served-changed-paths",
        &[],
        TearAt::Access(attempt_started_of(1), 1),
    );
}

pub(super) fn a_pipeline_is_served_while_a_settlements_parent_check_waits_on_a_torn_registration() {
    served_while_alpha_waits(
        "registry-served-commit-parent",
        &[],
        TearAt::Fold(candidate_prepared_of_beta),
    );
}

pub(super) fn a_pipeline_is_served_while_a_settlements_tree_check_waits_on_a_torn_registration() {
    served_while_alpha_waits(
        "registry-served-commit-tree",
        &[],
        TearAt::Access(candidate_prepared_of_beta, 2),
    );
}

pub(super) fn a_pipeline_is_served_while_a_settlements_worktree_removal_waits_on_a_torn_registration()
 {
    served_while_alpha_waits_with(
        "registry-served-reclaim-worktree",
        &[],
        TearAt::Fold(candidate_created_of_beta),
        RunOutcome::Complete,
        |_, hooks| hooks.tearing(Torn::GitdirMissing),
    );
}

pub(super) fn a_pipeline_is_served_while_a_settlements_intent_removal_waits_on_a_torn_registration()
{
    served_while_alpha_waits(
        "registry-served-reclaim-intent",
        &[],
        TearAt::Access(candidate_created_of_beta, 2),
    );
}

pub(super) fn a_pipeline_is_served_while_an_integrations_decision_waits_on_a_torn_registration() {
    served_while_alpha_waits(
        "registry-served-decide",
        &[],
        TearAt::Access(candidate_created_of_beta, 3),
    );
}

pub(super) fn a_pipeline_is_served_while_an_integrations_publication_waits_on_a_torn_registration()
{
    served_while_alpha_waits(
        "registry-served-publish",
        &[],
        TearAt::Fold(merge_prepared_of_beta),
    );
}

pub(super) fn a_pipeline_is_served_while_a_publications_swap_recheck_waits_on_a_torn_registration()
{
    served_while_alpha_waits(
        "registry-served-swap-recheck",
        &[],
        TearAt::Access(merge_prepared_of_beta, 2),
    );
}

pub(super) fn a_pipeline_is_served_while_a_retrys_worktree_check_waits_on_a_torn_registration() {
    served_while_alpha_waits(
        "registry-served-retry-verify",
        &[(0, 1)],
        TearAt::Fold(retained_attempt_finished_of_beta),
    );
}

fn closing_attempt_finished_of_beta(body: &TopologyEventBody) -> bool {
    matches!(body, TopologyEventBody::AttemptFinished { data }
        if data.key == TaskKey(0)
            && matches!(data.settlement, crate::topology::events::AttemptSettlement::Closed { .. }))
}

pub(super) fn a_pipeline_is_served_while_a_closed_retrys_worktree_scrub_waits_on_a_torn_registration()
 {
    served_while_a_closed_retry_scrubs("registry-served-retry-close-worktree", Torn::GitdirMissing);
}

pub(super) fn a_pipeline_is_served_while_a_closed_retrys_intent_scrub_waits_on_a_torn_registration()
{
    served_while_a_closed_retry_scrubs("registry-served-retry-close-intent", Torn::CommondirEmpty);
}

fn served_while_a_closed_retry_scrubs(tag: &str, torn: Torn) {
    served_while_alpha_waits_with(
        tag,
        &[(0, 1)],
        TearAt::Fold(generation_closed_of_beta),
        RunOutcome::Complete,
        move |wide, hooks| {
            hooks.tearing(torn);
            let slot =
                wide.env
                    .fixture
                    .manager
                    .slot_path(&crate::engine::topology::dispatch::task_slot(
                        TaskKey(0),
                        GenerationId(0),
                    ));
            hooks.also = Some((
                retained_attempt_finished_of_beta,
                Box::new(move || {
                    crate::workspace_manager::fixture::write_file(
                        &slot.join("left-by-hand.txt"),
                        b"the retained worktree no longer holds the retained tree\n",
                    );
                    crate::workspace_manager::fixture::git(&slot, &["add", "left-by-hand.txt"]);
                }),
            ));
        },
    );
}

pub(super) fn a_pipeline_is_served_while_a_failed_settlements_worktree_scrub_waits_on_a_torn_registration()
 {
    served_while_a_failed_settlement_scrubs(
        "registry-served-settle-scrub-worktree",
        Torn::GitdirMissing,
    );
}

pub(super) fn a_pipeline_is_served_while_a_failed_settlements_intent_scrub_waits_on_a_torn_registration()
 {
    served_while_a_failed_settlement_scrubs(
        "registry-served-settle-scrub-intent",
        Torn::CommondirEmpty,
    );
}

fn served_while_a_failed_settlement_scrubs(tag: &str, torn: Torn) {
    served_while_alpha_waits_with(
        tag,
        &[(0, 1), (0, 2)],
        TearAt::Fold(closing_attempt_finished_of_beta),
        RunOutcome::Parked,
        move |_, hooks| hooks.tearing(torn),
    );
}
