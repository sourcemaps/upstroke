#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

#[cfg(test)]
mod budget_stop_and_drain;
#[cfg(test)]
mod concurrency_invariants;
#[cfg(test)]
mod halt_and_lineage_cancellation;
#[cfg(test)]
mod pipeline_faults;
#[cfg(test)]
mod run_finished_outcomes;
#[cfg(test)]
mod seeded_projections;

#[test]
fn over_budget_prefix_without_budget_exceeded_is_not_ending_at_width_three() {
    budget_stop_and_drain::over_budget_prefix_without_budget_exceeded_is_not_ending_at_width_three(
    );
}

#[test]
fn a_budget_stop_drains_live_pipelines_to_their_settlements_and_ends_budget_exceeded() {
    budget_stop_and_drain::a_budget_stop_drains_live_pipelines_to_their_settlements_and_ends_budget_exceeded();
}

#[test]
fn the_overshoot_notes_bound_the_remaining_spend_of_every_pipeline_live_at_the_stop() {
    budget_stop_and_drain::the_overshoot_notes_bound_the_remaining_spend_of_every_pipeline_live_at_the_stop();
}

#[test]
fn run_finished_halted_and_budget_exceeded_accepted_with_deferred_items_at_width_three() {
    run_finished_outcomes::run_finished_halted_and_budget_exceeded_accepted_with_deferred_items_at_width_three();
}

#[test]
fn run_finished_budget_exceeded_refused_after_halting_drain_settlement_at_width_three() {
    budget_stop_and_drain::run_finished_budget_exceeded_refused_after_halting_drain_settlement_at_width_three();
}

#[test]
fn a_halting_settlement_drained_after_a_budget_stop_cancels_the_live_worker_and_ends_halted_at_width_three()
 {
    budget_stop_and_drain::a_halting_settlement_drained_after_a_budget_stop_cancels_the_live_worker_and_ends_halted_at_width_three();
}

#[test]
fn a_halt_whose_cancelled_process_is_unresolved_ends_the_command_without_closing() {
    halt_and_lineage_cancellation::a_halt_whose_cancelled_process_is_unresolved_ends_the_command_without_closing();
}

#[test]
fn run_finished_complete_refused_with_queued_candidate_at_width_three() {
    run_finished_outcomes::run_finished_complete_refused_with_queued_candidate_at_width_three();
}

#[test]
fn run_finished_parked_refused_with_admissible_work_at_width_three() {
    run_finished_outcomes::run_finished_parked_refused_with_admissible_work_at_width_three();
}

#[test]
fn run_finished_parked_or_complete_refused_while_deferred_items_exist_at_width_three() {
    run_finished_outcomes::run_finished_parked_or_complete_refused_while_deferred_items_exist_at_width_three();
}

#[test]
fn run_finished_halted_accepted_after_declined_verification_park_at_width_three() {
    run_finished_outcomes::run_finished_halted_accepted_after_declined_verification_park_at_width_three();
}

#[test]
fn replayed_conflicting_outcome_refused_at_width_three() {
    run_finished_outcomes::replayed_conflicting_outcome_refused_at_width_three();
}

#[test]
fn a_verifications_review_spend_is_charged_before_the_next_selection() {
    budget_stop_and_drain::a_verifications_review_spend_is_charged_before_the_next_selection();
}

#[test]
fn a_closure_never_settles_in_flight_work_its_coordinator_did_not_cancel() {
    halt_and_lineage_cancellation::a_closure_never_settles_in_flight_work_its_coordinator_did_not_cancel();
}

#[test]
fn one_seed_reproduces_one_run_down_to_what_each_process_saw_when_it_started() {
    seeded_projections::one_seed_reproduces_one_run_down_to_what_each_process_saw_when_it_started();
}

#[test]
fn out_of_order_completions_bind_to_their_own_identities_under_seeded_permutations() {
    seeded_projections::out_of_order_completions_bind_to_their_own_identities_under_seeded_permutations();
}

#[test]
fn independent_tasks_dispatch_together_and_keep_per_key_projections_under_every_seed() {
    seeded_projections::independent_tasks_dispatch_together_and_keep_per_key_projections_under_every_seed();
}

#[test]
fn selecting_attempt_level_events_by_a_kind_field_keeps_nothing_and_is_rejected() {
    seeded_projections::selecting_attempt_level_events_by_a_kind_field_keeps_nothing_and_is_rejected();
}

#[test]
fn a_keys_attempt_level_projection_depends_on_its_own_trace_alone() {
    seeded_projections::a_keys_attempt_level_projection_depends_on_its_own_trace_alone();
}

#[test]
fn a_chain_plan_projects_identically_at_widths_three_and_one() {
    seeded_projections::a_chain_plan_projects_identically_at_widths_three_and_one();
}

#[test]
fn concurrent_attempts_at_one_generation_and_attempt_use_distinct_snapshot_slots() {
    concurrency_invariants::concurrent_attempts_at_one_generation_and_attempt_use_distinct_snapshot_slots();
}

#[test]
fn live_state_equals_replay_after_every_append_at_width_three() {
    concurrency_invariants::live_state_equals_replay_after_every_append_at_width_three();
}

#[test]
fn a_retained_retry_is_admitted_beside_other_pipelines_and_regates_on_fresh_snapshots() {
    concurrency_invariants::a_retained_retry_is_admitted_beside_other_pipelines_and_regates_on_fresh_snapshots();
}

#[test]
fn adversarial_orders_with_one_slot_per_agent_and_pool_always_reach_run_finished() {
    concurrency_invariants::adversarial_orders_with_one_slot_per_agent_and_pool_always_reach_run_finished();
}

#[test]
fn a_pipeline_error_cancels_the_others_and_ends_the_command_resumably() {
    pipeline_faults::a_pipeline_error_cancels_the_others_and_ends_the_command_resumably();
}

#[test]
fn a_panicking_pipeline_ends_the_command_with_a_defined_error() {
    pipeline_faults::a_panicking_pipeline_ends_the_command_with_a_defined_error();
}

#[test]
fn an_unresolved_end_keeps_its_pair_and_no_waiting_invocation_starts_on_it() {
    pipeline_faults::an_unresolved_end_keeps_its_pair_and_no_waiting_invocation_starts_on_it();
}

#[test]
fn an_unreported_end_keeps_its_pair_and_no_waiting_invocation_starts_on_it() {
    pipeline_faults::an_unreported_end_keeps_its_pair_and_no_waiting_invocation_starts_on_it();
}

#[test]
fn a_fatal_verification_completion_interrupts_on_receipt_without_waiting_for_the_snapshots() {
    pipeline_faults::a_fatal_verification_completion_interrupts_on_receipt_without_waiting_for_the_snapshots();
}

#[test]
fn a_declined_embedded_question_stops_the_verification_its_lineage_had_started() {
    halt_and_lineage_cancellation::a_declined_embedded_question_stops_the_verification_its_lineage_had_started();
}

#[test]
fn a_declined_embedded_question_stops_a_running_sibling_attempt() {
    halt_and_lineage_cancellation::a_declined_embedded_question_stops_a_running_sibling_attempt();
}

#[test]
fn an_answer_with_an_unsupported_binding_stops_no_other_work() {
    halt_and_lineage_cancellation::an_answer_with_an_unsupported_binding_stops_no_other_work();
}

#[test]
fn a_halt_answers_a_request_its_intake_still_buffers() {
    halt_and_lineage_cancellation::a_halt_answers_a_request_its_intake_still_buffers();
}

use super::*;

pub(super) use self::seeded_projections::{
    attempt_level, attempt_level_problems, canonical, dispatched_bases, final_tree, key_of,
};

struct Recording {
    inner: crate::engine::topology::seams::HarnessTopologyHooks,
    folds: Vec<(&'static str, TopologyFold)>,
}

impl Recording {
    fn over(wide: &Wide) -> Self {
        Self {
            inner: wide.env.hooks(),
            folds: Vec::new(),
        }
    }
}

impl TopologyHooks for Recording {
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
            // Later appends must leave each earlier fold available to ending_as.
            self.folds.push((last.body.kind(), fold.clone()));
        }
    }
}

fn ending_as(fold: &TopologyFold, outcome: RunOutcome) -> Result<(), String> {
    let event = TopologyEvent {
        ts: "2026-09-30T00:00:00Z".to_owned(),
        body: TopologyEventBody::RunFinished {
            data: crate::engine::topology::closure::run_finished(fold, outcome),
        },
    };
    fold.plan_transition(&event)
        .map(drop)
        .map_err(|refusal| refusal.to_string())
}

pub(super) const TIGHT: crate::engine::topology::select::Ceiling =
    crate::engine::topology::select::Ceiling {
        run_usd: Some(0.4),
        task_usd: None,
    };

pub(super) fn planted_settlement(
    key: TaskKey,
    transition: crate::topology::events::SettlementTransition,
) -> TopologyEventBody {
    TopologyEventBody::AttemptFinished {
        data: Box::new(crate::topology::events::AttemptFinished4 {
            key,
            generation: GenerationId(0),
            attempt: AttemptNumber(1),
            record: Box::new(crate::events::AttemptRecord {
                attempt: 1,
                tier: "mid".to_owned(),
                model: "scaffold-model".to_owned(),
                pool: None,
                resumed: false,
                duration: Duration::from_millis(5),
                cost_usd: Some(0.5),
                reviews: Vec::new(),
                session_id: None,
                usage: None,
                failure: Some(crate::events::FailureRecord {
                    kind: crate::ladder::FailureKind::GateFailed,
                    origin: crate::ladder::FailureOrigin::Worker,
                    reason: "the planted drained settlement".to_owned(),
                    detail: None,
                }),
            }),
            settlement: crate::topology::events::AttemptSettlement::Closed {
                transition,
                lease: crate::topology::events::LeaseDisposition::PredictedReleased,
            },
        }),
    }
}

pub(super) fn settled_but(run: &mut TopologyRun, held: &[InvocationId]) -> Result<(), String> {
    let ledger = run.broker_mut().invocations();
    let mut running: Vec<String> = ledger.running().into_iter().map(str::to_owned).collect();
    running.sort();
    let mut expected: Vec<String> = held.iter().map(InvocationId::render).collect();
    expected.sort();
    let mut holders: Vec<String> = ledger
        .slots()
        .holders()
        .into_iter()
        .map(InvocationId::render)
        .collect();
    holders.sort();
    let slotted: Vec<String> = held
        .iter()
        .filter(|invocation| crate::engine::topology::identity::is_slotted(invocation))
        .map(InvocationId::render)
        .collect();
    let settled = ledger.completed() + ledger.cancelled();
    if running != expected
        || holders != slotted
        || !ledger.pending().is_empty()
        || !ledger.slots().pending().is_empty()
        || settled + held.len() != ledger.registered()
        || ledger.duplicates() != 0
    {
        return Err(format!(
            "running {running:?} (expected {expected:?}), pair holders {holders:?}, pending \
             {:?}, registered {}, settled {settled}, duplicates {}",
            ledger.pending(),
            ledger.registered(),
            ledger.duplicates()
        ));
    }
    Ok(())
}
