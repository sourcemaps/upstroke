#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

#[cfg(test)]
mod completions;
#[cfg(test)]
mod dispatch_and_halt;
#[cfg(test)]
mod shutdown;
#[cfg(test)]
mod torn_dispatch_and_probers;
#[cfg(test)]
mod torn_repair_and_stale_integration;
#[cfg(test)]
mod torn_settlement_and_scrub;

pub(super) struct Seeded(pub(super) u64);

impl Seeded {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    pub(super) fn below(&mut self, bound: usize) -> usize {
        let bound = u64::try_from(bound.max(1)).expect("a small bound");
        usize::try_from(self.next() % bound).expect("below a usize bound")
    }
}

pub(super) type Script<'r> = Box<dyn FnMut(&Quiescent<'_>) -> Option<Release> + 'r>;

enum Order<'r> {
    First,
    Seeded(Seeded),
    Script(Script<'r>),
}

pub(in super::super) struct Scheduler<'r> {
    runner: &'r RecordingRunner,
    order: Order<'r>,
    pub(super) released: Vec<InvocationId>,
    pub(super) points: usize,
    pub(super) widest: usize,
    pub(super) widest_slotted: usize,
}

impl<'r> Scheduler<'r> {
    pub(super) fn first(runner: &'r RecordingRunner) -> Self {
        Self::with(runner, Order::First)
    }

    pub(super) fn seeded(runner: &'r RecordingRunner, seed: u64) -> Self {
        Self::with(runner, Order::Seeded(Seeded(seed)))
    }

    pub(super) fn scripted(runner: &'r RecordingRunner, script: Script<'r>) -> Self {
        Self::with(runner, Order::Script(script))
    }

    fn with(runner: &'r RecordingRunner, order: Order<'r>) -> Self {
        runner.enter_late();
        Self {
            runner,
            order,
            released: Vec::new(),
            points: 0,
            widest: 0,
            widest_slotted: 0,
        }
    }
}

impl Quiescence for Scheduler<'_> {
    fn granted(&mut self, invocation: &InvocationId) {
        assert!(
            self.runner.admit(invocation, BOUND),
            "`{invocation}` was granted and did not reach the runner within {BOUND:?}"
        );
    }

    fn quiescent(&mut self, view: &Quiescent<'_>) -> Release {
        for invocation in &view.invoking {
            assert!(
                self.runner.inside(invocation),
                "`{invocation}` is granted and not inside the runner at a quiescent point"
            );
        }
        self.points += 1;
        self.widest = self.widest.max(view.invoking.len());
        self.widest_slotted = self.widest_slotted.max(
            view.invoking
                .iter()
                .filter(|invocation| crate::engine::topology::identity::is_slotted(invocation))
                .count(),
        );
        // Sort a snapshot so scripted observers still see the original invocation order.
        let mut invoking = view.invoking.clone();
        invoking.sort();
        let choice = match &mut self.order {
            Order::First => invoking.first().cloned().map(Release::Invocation),
            Order::Seeded(seeded) => {
                let index = seeded.below(invoking.len());
                invoking.get(index).cloned().map(Release::Invocation)
            }
            Order::Script(script) => {
                script(view).or_else(|| invoking.first().cloned().map(Release::Invocation))
            }
        };
        match choice {
            Some(Release::Invocation(invocation)) => {
                self.runner
                    .release(&invocation, BOUND)
                    .unwrap_or_else(|error| panic!("releasing `{invocation}`: {error}"));
                // The trace retains the identity after the coordinator takes the release.
                self.released.push(invocation.clone());
                Release::Invocation(invocation)
            }
            Some(other) => other,
            None => Release::Nothing,
        }
    }
}

pub(super) fn holding(tasks: &[WideTask], failing_gates: &[(u32, u32)]) -> RecordingRunner {
    let runner = RecordingRunner::new().answering(wide_responder(tasks, failing_gates));
    runner.hold();
    runner
}

pub(super) fn worker(invocation: &InvocationId) -> Option<TaskKey> {
    match invocation {
        InvocationId::Attempt {
            key,
            role: AttemptRole::Worker,
            ..
        } => Some(*key),
        _ => None,
    }
}

pub(super) fn attempt_key(invocation: &InvocationId) -> Option<u32> {
    match invocation {
        InvocationId::Attempt { key, .. } => Some(key.0),
        _ => None,
    }
}

pub(super) fn role_of(invocation: &InvocationId) -> Option<AttemptRole> {
    match invocation {
        InvocationId::Attempt { role, .. } => Some(*role),
        _ => None,
    }
}

pub(super) fn released(
    view: &Quiescent<'_>,
    wanted: impl Fn(&InvocationId) -> bool,
) -> Option<Release> {
    // Pick from a sorted snapshot without reordering the observed invocations.
    let mut invoking = view.invoking.clone();
    invoking.sort();
    invoking
        .into_iter()
        .find(|invocation| wanted(invocation))
        .map(Release::Invocation)
}

pub(super) fn scheduled_here(every: std::ops::Range<u64>, on_windows: &[u64]) -> Vec<u64> {
    assert!(
        !on_windows.is_empty() && on_windows.iter().all(|seed| every.contains(seed)),
        "the Windows schedules {on_windows:?} are a subset of {every:?}"
    );
    if cfg!(windows) {
        on_windows.to_vec()
    } else {
        every.collect()
    }
}

pub(super) const BINDING: &str = "whose identity is";

pub(super) fn forged() -> Box<Judged> {
    Box::new(Judged {
        capture: crate::engine::topology::attempt::Capture {
            tree: "4b825dc642cb6eb9a060e54bf8d69288fbee4904".to_owned(),
            parent: "4b825dc642cb6eb9a060e54bf8d69288fbee4904".to_owned(),
            unresolved: Vec::new(),
            refused: None,
        },
        assessed: crate::engine::topology::attempt::Assessment {
            outcome: crate::ir::Outcome {
                status: crate::ir::OutcomeStatus::Completed,
                diff: "diff --git a/forged b/forged\n".to_owned(),
                detail: None,
                session_id: None,
                usage: None,
                cost_usd: None,
                transcript_path: std::path::PathBuf::new(),
                duration: Duration::from_millis(1),
            },
            failure: None,
        },
        judgement: Judgement {
            gates: Vec::new(),
            reviews: Vec::new(),
            failure: None,
        },
    })
}

/// A charge for [`forged`], at a price no worker of the scaffold reports: a discarded completion
/// that had it recorded would show in the log.
pub(super) fn forged_charge() -> crate::engine::topology::attempt::AttemptSpend {
    let mut charged = crate::engine::topology::attempt::AttemptSpend::default();
    charged.worker_reported(Some(1_000.0));
    charged
}

pub(super) fn shutdown_at_first_point(runner: &RecordingRunner) -> Scheduler<'_> {
    let mut shut = false;
    Scheduler::scripted(
        runner,
        Box::new(move |view: &Quiescent<'_>| {
            if shut {
                return None;
            }
            shut = true;
            assert!(view.injector.inject(ToCoordinator::Shutdown));
            Some(Release::Injected)
        }),
    )
}

pub(super) struct Watching {
    inner: crate::engine::topology::seams::HarnessTopologyHooks,
    manager: crate::workspace_manager::WorkspaceManager,
    seen: Vec<(&'static str, Vec<crate::workspace_manager::Slot>)>,
}

impl Watching {
    fn over(wide: &Wide) -> Self {
        Self {
            inner: wide.env.hooks(),
            // The returned observer keeps the manager for the incarnation it watched.
            manager: wide.env.fixture.manager.clone(),
            seen: Vec::new(),
        }
    }

    pub(super) fn intents_when(&self, kind: &str) -> &[crate::workspace_manager::Slot] {
        self.seen
            .iter()
            .find(|(seen, _)| *seen == kind)
            .map(|(_, intents)| intents.as_slice())
            .unwrap_or_else(|| panic!("no `{kind}` was appended"))
    }
}

impl TopologyHooks for Watching {
    fn effects(&mut self) -> &mut dyn crate::workspace_manager::EffectHooks {
        self.inner.effects()
    }

    fn rundir(&mut self) -> &mut dyn crate::rundir::RunDirHooks {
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
        if let Some(last) = events.last() {
            let intents = self.manager.intents().expect("the intents are listable");
            self.seen.push((last.body.kind(), intents));
        }
    }
}

pub(super) fn drive_watching(
    wide: &mut Wide,
    observer: &mut dyn Quiescence,
) -> (Result<Progress, UpstrokeError>, Watching) {
    let mut watching = Watching::over(wide);
    let pipelines = wide.env.pipelines();
    let progress =
        wide.run
            .run_concurrently(&wide.env.seams(), &pipelines, &mut watching, Some(observer));
    (progress, watching)
}

pub(super) fn gate_snapshot_names(
    manager: &WorkspaceManager,
    key: u32,
    generation: u32,
    attempts: &[u32],
) -> Vec<String> {
    attempts
        .iter()
        .map(|attempt| {
            manager
                .slot_path(&crate::workspace_manager::Slot::Snapshot {
                    name: crate::workspace_manager::SnapshotName::gates(key, generation, *attempt),
                })
                .file_name()
                .and_then(|name| name.to_str())
                .map(str::to_owned)
                .unwrap_or_default()
        })
        .collect()
}

pub(super) fn snapshot_names(intents: &[crate::workspace_manager::Slot]) -> Vec<String> {
    intents
        .iter()
        .filter_map(|slot| match slot {
            crate::workspace_manager::Slot::Snapshot { name } => Some(name.as_str().to_owned()),
            _ => None,
        })
        .collect()
}

#[test]
fn two_independent_tasks_overlap_merge_through_one_queue_and_the_dependent_starts_on_both() {
    dispatch_and_halt::two_independent_tasks_overlap_merge_through_one_queue_and_the_dependent_starts_on_both();
}

#[test]
fn disjoint_hints_dispatch_together_overlapping_and_absent_hints_serialize() {
    dispatch_and_halt::disjoint_hints_dispatch_together_overlapping_and_absent_hints_serialize();
}

#[test]
fn the_coordinator_settles_promotes_and_dispatches_while_a_verification_is_open() {
    dispatch_and_halt::the_coordinator_settles_promotes_and_dispatches_while_a_verification_is_open(
    );
}

#[test]
fn halt_cancels_in_flight_attempt_at_width_three() {
    dispatch_and_halt::halt_cancels_in_flight_attempt_at_width_three();
}

#[test]
fn halt_interrupts_verification() {
    dispatch_and_halt::halt_interrupts_verification();
}

#[test]
fn stale_duplicate_and_mismatched_completions_are_discarded_with_a_warning_and_counted() {
    completions::stale_duplicate_and_mismatched_completions_are_discarded_with_a_warning_and_counted();
}

#[test]
fn a_pipelines_completion_naming_another_attempt_of_its_task_is_discarded_and_its_pipeline_kept() {
    completions::a_pipelines_completion_naming_another_attempt_of_its_task_is_discarded_and_its_pipeline_kept();
}

#[test]
fn a_pipelines_completion_carrying_another_live_pipelines_identity_is_discarded_and_settles_nothing()
 {
    completions::a_pipelines_completion_carrying_another_live_pipelines_identity_is_discarded_and_settles_nothing();
}

#[test]
fn a_pipelines_completion_for_an_identity_the_fold_closed_is_discarded_and_settles_nothing() {
    completions::a_pipelines_completion_for_an_identity_the_fold_closed_is_discarded_and_settles_nothing();
}

#[test]
fn a_shutdown_cancels_every_live_pipeline_and_ends_the_command_resumably() {
    shutdown::a_shutdown_cancels_every_live_pipeline_and_ends_the_command_resumably();
}

#[test]
fn a_shutdown_releases_each_invocation_once_whether_pending_unstarted_running_or_finished() {
    shutdown::a_shutdown_releases_each_invocation_once_whether_pending_unstarted_running_or_finished();
}

#[test]
fn a_shutdown_with_pipelines_in_flight_is_settled_by_the_next_resume_whose_ledgers_start_empty() {
    shutdown::a_shutdown_with_pipelines_in_flight_is_settled_by_the_next_resume_whose_ledgers_start_empty();
}

#[test]
fn a_verification_beside_another_processs_registration_write_in_flight_spends_no_deferral() {
    torn_dispatch_and_probers::a_verification_beside_another_processs_registration_write_in_flight_spends_no_deferral();
}

#[test]
fn a_verification_beside_a_registration_that_stays_torn_ends_resumably_and_its_resume_reverifies() {
    torn_dispatch_and_probers::a_verification_beside_a_registration_that_stays_torn_ends_resumably_and_its_resume_reverifies();
}

#[test]
fn a_foreign_writer_whose_handshake_never_arrives_writes_nothing_and_says_so() {
    torn_dispatch_and_probers::a_foreign_writer_whose_handshake_never_arrives_writes_nothing_and_says_so();
}

#[test]
fn a_foreign_writer_is_cancelled_and_joined_before_its_fixture_is_reclaimed() {
    torn_dispatch_and_probers::a_foreign_writer_is_cancelled_and_joined_before_its_fixture_is_reclaimed();
}

#[test]
fn a_prober_cancelled_after_the_attempt_it_waits_for_reports_it_and_finishes_the_tear() {
    torn_dispatch_and_probers::a_prober_cancelled_after_the_attempt_it_waits_for_reports_it_and_finishes_the_tear();
}

#[test]
fn a_prober_cancelled_before_anything_it_waits_for_leaves_the_tear_and_says_so() {
    torn_dispatch_and_probers::a_prober_cancelled_before_anything_it_waits_for_leaves_the_tear_and_says_so();
}

#[test]
fn a_pipeline_is_granted_while_a_dispatchs_head_check_waits_on_a_torn_registration() {
    torn_dispatch_and_probers::a_pipeline_is_granted_while_a_dispatchs_head_check_waits_on_a_torn_registration();
}

#[test]
fn a_pipeline_is_granted_while_a_dispatchs_revalidation_waits_on_a_torn_registration() {
    torn_dispatch_and_probers::a_pipeline_is_granted_while_a_dispatchs_revalidation_waits_on_a_torn_registration();
}

#[test]
fn a_pipeline_is_granted_while_a_dispatchs_intent_waits_on_a_torn_registration() {
    torn_dispatch_and_probers::a_pipeline_is_granted_while_a_dispatchs_intent_waits_on_a_torn_registration();
}

#[test]
fn a_pipeline_is_granted_while_a_dispatchs_add_gate_waits_on_a_torn_registration() {
    torn_dispatch_and_probers::a_pipeline_is_granted_while_a_dispatchs_add_gate_waits_on_a_torn_registration();
}

#[test]
fn a_pipeline_is_granted_while_a_dispatchs_add_waits_on_a_torn_registration() {
    torn_dispatch_and_probers::a_pipeline_is_granted_while_a_dispatchs_add_waits_on_a_torn_registration();
}

#[test]
fn a_pipeline_is_served_while_a_settlements_path_read_waits_on_a_torn_registration() {
    torn_settlement_and_scrub::a_pipeline_is_served_while_a_settlements_path_read_waits_on_a_torn_registration();
}

#[test]
fn a_pipeline_is_served_while_a_settlements_parent_check_waits_on_a_torn_registration() {
    torn_settlement_and_scrub::a_pipeline_is_served_while_a_settlements_parent_check_waits_on_a_torn_registration();
}

#[test]
fn a_pipeline_is_served_while_a_settlements_tree_check_waits_on_a_torn_registration() {
    torn_settlement_and_scrub::a_pipeline_is_served_while_a_settlements_tree_check_waits_on_a_torn_registration();
}

#[test]
fn a_pipeline_is_served_while_a_settlements_worktree_removal_waits_on_a_torn_registration() {
    torn_settlement_and_scrub::a_pipeline_is_served_while_a_settlements_worktree_removal_waits_on_a_torn_registration();
}

#[test]
fn a_pipeline_is_served_while_a_settlements_intent_removal_waits_on_a_torn_registration() {
    torn_settlement_and_scrub::a_pipeline_is_served_while_a_settlements_intent_removal_waits_on_a_torn_registration();
}

#[test]
fn a_pipeline_is_served_while_an_integrations_decision_waits_on_a_torn_registration() {
    torn_settlement_and_scrub::a_pipeline_is_served_while_an_integrations_decision_waits_on_a_torn_registration();
}

#[test]
fn a_pipeline_is_served_while_an_integrations_publication_waits_on_a_torn_registration() {
    torn_settlement_and_scrub::a_pipeline_is_served_while_an_integrations_publication_waits_on_a_torn_registration();
}

#[test]
fn a_pipeline_is_served_while_a_publications_swap_recheck_waits_on_a_torn_registration() {
    torn_settlement_and_scrub::a_pipeline_is_served_while_a_publications_swap_recheck_waits_on_a_torn_registration();
}

#[test]
fn a_pipeline_is_served_while_a_retrys_worktree_check_waits_on_a_torn_registration() {
    torn_settlement_and_scrub::a_pipeline_is_served_while_a_retrys_worktree_check_waits_on_a_torn_registration();
}

#[test]
fn a_pipeline_is_served_while_an_earlier_instances_repair_removal_waits_on_a_torn_registration() {
    torn_repair_and_stale_integration::a_pipeline_is_served_while_an_earlier_instances_repair_removal_waits_on_a_torn_registration();
}

#[test]
fn a_pipeline_is_served_while_a_verifications_earlier_instance_repair_removal_waits() {
    torn_repair_and_stale_integration::a_pipeline_is_served_while_a_verifications_earlier_instance_repair_removal_waits();
}

#[test]
fn a_pipeline_is_served_while_an_intent_removals_repair_plan_waits_on_a_torn_registration() {
    torn_repair_and_stale_integration::a_pipeline_is_served_while_an_intent_removals_repair_plan_waits_on_a_torn_registration();
}

#[test]
fn a_pipeline_is_served_while_an_intent_removals_repair_removal_waits_on_a_torn_registration() {
    torn_repair_and_stale_integration::a_pipeline_is_served_while_an_intent_removals_repair_removal_waits_on_a_torn_registration();
}

#[test]
fn a_pipeline_is_served_while_an_intent_removals_second_revalidation_waits_on_a_torn_registration()
{
    torn_repair_and_stale_integration::a_pipeline_is_served_while_an_intent_removals_second_revalidation_waits_on_a_torn_registration();
}

#[test]
fn a_pipeline_is_served_while_a_verifications_repair_plan_waits_on_a_torn_registration() {
    torn_repair_and_stale_integration::a_pipeline_is_served_while_a_verifications_repair_plan_waits_on_a_torn_registration();
}

#[test]
fn a_pipeline_is_served_while_a_verifications_second_revalidation_waits_on_a_torn_registration() {
    torn_repair_and_stale_integration::a_pipeline_is_served_while_a_verifications_second_revalidation_waits_on_a_torn_registration();
}

#[test]
fn a_pipeline_is_served_while_a_verifications_worktree_read_waits_on_a_torn_registration() {
    torn_repair_and_stale_integration::a_pipeline_is_served_while_a_verifications_worktree_read_waits_on_a_torn_registration();
}

#[test]
fn a_pipeline_is_served_while_a_closed_retrys_worktree_scrub_waits_on_a_torn_registration() {
    torn_settlement_and_scrub::a_pipeline_is_served_while_a_closed_retrys_worktree_scrub_waits_on_a_torn_registration();
}

#[test]
fn a_pipeline_is_served_while_a_closed_retrys_intent_scrub_waits_on_a_torn_registration() {
    torn_settlement_and_scrub::a_pipeline_is_served_while_a_closed_retrys_intent_scrub_waits_on_a_torn_registration();
}

#[test]
fn a_pipeline_is_served_while_a_failed_settlements_worktree_scrub_waits_on_a_torn_registration() {
    torn_settlement_and_scrub::a_pipeline_is_served_while_a_failed_settlements_worktree_scrub_waits_on_a_torn_registration();
}

#[test]
fn a_pipeline_is_served_while_a_failed_settlements_intent_scrub_waits_on_a_torn_registration() {
    torn_settlement_and_scrub::a_pipeline_is_served_while_a_failed_settlements_intent_scrub_waits_on_a_torn_registration();
}

#[test]
fn a_pipeline_is_served_while_a_stale_integrations_intent_waits_on_a_torn_registration() {
    torn_repair_and_stale_integration::a_pipeline_is_served_while_a_stale_integrations_intent_waits_on_a_torn_registration();
}

#[test]
fn a_pipeline_is_served_while_a_stale_integrations_add_gate_waits_on_a_torn_registration() {
    torn_repair_and_stale_integration::a_pipeline_is_served_while_a_stale_integrations_add_gate_waits_on_a_torn_registration();
}

#[test]
fn a_pipeline_is_served_while_a_stale_integrations_add_waits_on_a_torn_registration() {
    torn_repair_and_stale_integration::a_pipeline_is_served_while_a_stale_integrations_add_waits_on_a_torn_registration();
}

#[test]
fn a_pipeline_is_served_while_a_stale_integrations_pick_waits_on_a_torn_registration() {
    torn_repair_and_stale_integration::a_pipeline_is_served_while_a_stale_integrations_pick_waits_on_a_torn_registration();
}

#[test]
fn a_pipeline_is_served_while_a_publications_staging_removal_waits_on_a_torn_registration() {
    torn_repair_and_stale_integration::a_pipeline_is_served_while_a_publications_staging_removal_waits_on_a_torn_registration();
}

#[test]
fn a_pipeline_is_served_while_a_publications_staging_intent_removal_waits_on_a_torn_registration() {
    torn_repair_and_stale_integration::a_pipeline_is_served_while_a_publications_staging_intent_removal_waits_on_a_torn_registration();
}

#[test]
fn a_pipeline_is_served_while_an_integrations_snapshot_discovery_waits_on_an_unreadable_registration()
 {
    torn_repair_and_stale_integration::a_pipeline_is_served_while_an_integrations_snapshot_discovery_waits_on_an_unreadable_registration();
}

#[test]
fn a_pipeline_is_served_while_a_conflicts_classification_waits_on_a_torn_registration() {
    torn_repair_and_stale_integration::a_pipeline_is_served_while_a_conflicts_classification_waits_on_a_torn_registration();
}

#[test]
fn a_pipeline_is_served_while_a_rejections_staging_reclaim_waits_on_a_torn_registration() {
    torn_repair_and_stale_integration::a_pipeline_is_served_while_a_rejections_staging_reclaim_waits_on_a_torn_registration();
}

#[test]
fn a_pipeline_is_served_while_a_rejections_staging_intent_reclaim_waits_on_a_torn_registration() {
    torn_repair_and_stale_integration::a_pipeline_is_served_while_a_rejections_staging_intent_reclaim_waits_on_a_torn_registration();
}

#[test]
fn a_pipeline_is_served_while_a_repairs_materialization_waits_on_a_torn_registration() {
    torn_repair_and_stale_integration::a_pipeline_is_served_while_a_repairs_materialization_waits_on_a_torn_registration();
}
