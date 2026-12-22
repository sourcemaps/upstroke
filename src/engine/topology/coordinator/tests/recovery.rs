use super::*;

#[cfg(test)]
mod arrival_and_intake;
#[cfg(test)]
mod cancellation_settlement;
#[cfg(test)]
mod kill_and_terminal_resume;
#[cfg(test)]
mod reconciliation_grants;
#[cfg(test)]
mod shutdown_and_stop_resume;

const RECOVERY_CANCELLED: &str = "recovery step (f) settles it interrupted, and its \
                                  candidate, whose task failed, is not verified again";

fn failing_sibling(
    run: &TopologyRun,
    root: TaskKey,
    source: CandidateRef,
    halts_run: bool,
) -> Vec<TopologyEventBody> {
    let mut events = sibling_parked_on(run, root, source);
    if let Some(TopologyEventBody::AttemptFinished { data }) = events.last_mut() {
        if let Some(failure) = data.record.failure.as_mut() {
            failure.kind = crate::ladder::FailureKind::GateFailed;
            failure.reason = "the sibling's gates failed and its ladder is spent".to_owned();
        }
        data.settlement = crate::topology::events::AttemptSettlement::Closed {
            transition: crate::topology::events::SettlementTransition::Failed {
                halts_run,
                reason: "the sibling's ladder is spent".to_owned(),
            },
            lease: crate::topology::events::LeaseDisposition::LineageHeld,
        };
    }
    events
}

fn sibling_failed_on(
    run: &TopologyRun,
    root: TaskKey,
    source: CandidateRef,
) -> Vec<TopologyEventBody> {
    failing_sibling(run, root, source, false)
}

fn sibling_failed_halting_on(
    run: &TopologyRun,
    root: TaskKey,
    source: CandidateRef,
) -> Vec<TopologyEventBody> {
    failing_sibling(run, root, source, true)
}

fn sibling_parked_and_declined_on(
    run: &TopologyRun,
    root: TaskKey,
    source: CandidateRef,
) -> Vec<TopologyEventBody> {
    let key = TaskKey(
        u32::try_from(
            run.fold()
                .registry()
                .expect("a started run has a registry")
                .len(),
        )
        .expect("a small registry"),
    );
    let mut events = sibling_parked_on(run, root, source);
    events.push(TopologyEventBody::QuestionAnswered {
        data: crate::topology::events::QuestionAnswered4 {
            key,
            question: crate::ir::QuestionId("sibling".to_owned()),
            answer: crate::topology::events::Answer4::Declined {
                decline_halts_run: false,
            },
            via: "the scheduler declines the sibling's question".to_owned(),
            text: None,
        },
    });
    events
}

#[test]
fn a_stop_answers_a_request_its_intake_still_buffers() {
    arrival_and_intake::run_a_stop_answers_a_request_its_intake_still_buffers();
}

#[test]
fn a_halt_after_the_verifications_result_arrived_interrupts_it_and_publishes_nothing() {
    arrival_and_intake::run_a_halt_after_the_verifications_result_arrived_interrupts_it_and_publishes_nothing();
}

#[test]
fn a_decline_that_cancels_the_open_verification_goes_on_to_integrate_the_queued_candidate() {
    arrival_and_intake::run_a_decline_that_cancels_the_open_verification_goes_on_to_integrate_the_queued_candidate();
}

#[test]
fn a_cancelled_verification_is_settled_interrupted_before_its_residue_is_reclaimed() {
    cancellation_settlement::run_a_cancelled_verification_is_settled_interrupted_before_its_residue_is_reclaimed();
}

#[test]
fn a_failed_sibling_settlement_settles_the_verification_its_lineage_had_started_interrupted() {
    cancellation_settlement::run_a_failed_sibling_settlement_settles_the_verification_its_lineage_had_started_interrupted();
}

#[test]
fn a_halting_decline_settles_the_cancelled_verification_in_closure_before_run_finished() {
    cancellation_settlement::run_a_halting_decline_settles_the_cancelled_verification_in_closure_before_run_finished();
}

#[test]
fn a_shutdown_after_the_decline_leaves_the_cancelled_verification_to_the_resume() {
    shutdown_and_stop_resume::run_a_shutdown_after_the_decline_leaves_the_cancelled_verification_to_the_resume();
}

#[test]
fn a_synced_append_error_on_the_decline_leaves_the_cancelled_verification_to_the_resume() {
    shutdown_and_stop_resume::run_a_synced_append_error_on_the_decline_leaves_the_cancelled_verification_to_the_resume();
}

#[test]
fn an_unresolved_end_in_a_cancelled_verification_ends_the_command_and_the_resume_settles_it() {
    shutdown_and_stop_resume::run_an_unresolved_end_in_a_cancelled_verification_ends_the_command_and_the_resume_settles_it();
}

#[test]
fn a_failed_append_of_the_cancelled_verifications_terminal_resumes_from_the_surviving_prefix() {
    kill_and_terminal_resume::run_a_failed_append_of_the_cancelled_verifications_terminal_resumes_from_the_surviving_prefix();
}

#[test]
fn a_late_passing_result_of_a_cancelled_verification_is_discarded_and_nothing_is_published() {
    arrival_and_intake::run_a_late_passing_result_of_a_cancelled_verification_is_discarded_and_nothing_is_published();
}

#[test]
fn a_result_that_arrived_before_the_decline_is_dropped_and_its_verification_settles_interrupted() {
    arrival_and_intake::run_a_result_that_arrived_before_the_decline_is_dropped_and_its_verification_settles_interrupted();
}

#[test]
fn a_halting_decline_records_the_passes_its_cancelled_verification_charged_before_the_closures_terminal()
 {
    cancellation_settlement::run_a_halting_decline_records_the_passes_its_cancelled_verification_charged_before_the_closures_terminal();
}

#[test]
fn a_registry_stop_after_a_lineage_failure_records_the_cancelled_verifications_passes_and_leaves_its_terminal_to_the_resume()
 {
    shutdown_and_stop_resume::run_a_registry_stop_after_a_lineage_failure_records_the_cancelled_verifications_passes_and_leaves_its_terminal_to_the_resume();
}

#[test]
fn a_kill_at_the_declines_synced_append_resumes_into_the_interrupted_terminal() {
    kill_and_terminal_resume::run_a_kill_at_the_declines_synced_append_resumes_into_the_interrupted_terminal();
}

#[cfg(target_os = "linux")]
#[test]
fn a_kill_at_the_declines_synced_append_resumes_through_a_non_utf8_handoff_directory() {
    kill_and_terminal_resume::run_a_kill_at_the_declines_synced_append_resumes_through_a_non_utf8_handoff_directory();
}

#[test]
fn the_kill_handoff_hands_the_parent_back_a_root_no_string_can_spell() {
    kill_and_terminal_resume::run_the_kill_handoff_hands_the_parent_back_a_root_no_string_can_spell(
    );
}

#[test]
fn stopping_two_closed_pipelines_grants_neither_the_pair_the_first_one_frees() {
    reconciliation_grants::run_stopping_two_closed_pipelines_grants_neither_the_pair_the_first_one_frees();
}

#[test]
fn a_pipeline_whose_identity_closed_is_granted_nothing_before_it_is_stopped() {
    reconciliation_grants::run_a_pipeline_whose_identity_closed_is_granted_nothing_before_it_is_stopped();
}

#[test]
fn a_recorded_halt_withdraws_every_waiting_request_before_reconciliation_frees_a_pair() {
    reconciliation_grants::run_a_recorded_halt_withdraws_every_waiting_request_before_reconciliation_frees_a_pair();
}

#[test]
fn a_budget_stop_drains_so_the_pair_reconciliation_frees_reaches_an_open_waiter() {
    reconciliation_grants::run_a_budget_stop_drains_so_the_pair_reconciliation_frees_reaches_an_open_waiter();
}

#[test]
fn no_grant_reaches_an_open_pipeline_between_a_recorded_halt_and_the_pass_that_acts_on_it() {
    reconciliation_grants::run_no_grant_reaches_an_open_pipeline_between_a_recorded_halt_and_the_pass_that_acts_on_it();
}
