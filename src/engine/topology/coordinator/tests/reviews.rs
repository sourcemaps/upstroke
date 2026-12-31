#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

#[cfg(test)]
mod attempt_charges;
#[cfg(test)]
mod halts_declines_and_arrivals;
#[cfg(test)]
mod registry_refusals;
#[cfg(test)]
mod retry_wait_shutdowns;
#[cfg(test)]
mod width_one_and_resume;
#[cfg(test)]
mod width_three_faults_and_kills;

pub(in super::super) struct FailingOnce {
    pub(super) effects: crate::workspace_manager::HarnessEffects,
    pub(super) fail_at: Option<(crate::topology::effects::EffectSiteId, u32)>,
}

impl crate::workspace_manager::EffectHooks for FailingOnce {
    fn phase(
        &mut self,
        site: crate::topology::effects::EffectSiteId,
        phase: crate::topology::effects::HookPhase,
    ) -> crate::topology::effects::Injection {
        let answer = self.effects.phase(site, phase);
        if phase != crate::topology::effects::HookPhase::Before {
            return answer;
        }
        match self.fail_at {
            Some((at, 0)) if at == site => {
                self.fail_at = None;
                crate::topology::effects::Injection::Error
            }
            Some((at, skip)) if at == site => {
                self.fail_at = Some((at, skip - 1));
                answer
            }
            _ => answer,
        }
    }

    fn durability_ledger(&self) -> crate::util::DurabilityLedger {
        self.effects.durability_ledger()
    }

    fn refusal_cause(&self) -> Option<String> {
        self.effects.refusal_cause()
    }
}

pub(super) struct CasFailing {
    inner: crate::engine::topology::seams::HarnessTopologyHooks,
    effects: FailingOnce,
}

impl CasFailing {
    pub(super) fn over(wide: &Wide) -> Self {
        Self {
            inner: wide.env.hooks(),
            effects: FailingOnce {
                // The fault injector and the pipeline hooks share the run's harness.
                effects: crate::workspace_manager::HarnessEffects::new(std::sync::Arc::clone(
                    &wide.env.harness,
                )),
                fail_at: None,
            },
        }
    }

    pub(super) fn fail_the_next(&mut self, site: crate::topology::effects::RefSite) {
        self.fail_after(site, 0);
    }

    pub(super) fn fail_after(&mut self, site: crate::topology::effects::RefSite, passing: u32) {
        self.effects.fail_at = Some((crate::topology::effects::EffectSiteId::Ref(site), passing));
    }
}

impl TopologyHooks for CasFailing {
    fn effects(&mut self) -> &mut dyn crate::workspace_manager::EffectHooks {
        &mut self.effects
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
}

fn alpha_then_beta(runner: &RecordingRunner) -> Scheduler<'_> {
    Scheduler::scripted(
        runner,
        Box::new(|view: &Quiescent<'_>| {
            if count(view.run.events(), "task_merged") == 0 {
                return released(view, |invocation| attempt_key(invocation) == Some(0));
            }
            released(view, |invocation| attempt_key(invocation) == Some(1))
                .or_else(|| released(view, sequence_invocation))
        }),
    )
}

fn resumed_to_completion(wide: Wide, tasks: &[WideTask], key: TaskKey, sequence: SequenceId) {
    let live = wide.run.spend().clone();
    let (_, mut resumed) = wide
        .resume("inc-2", holding(tasks, &[]), unlimited())
        .expect("the next process resumes once the fault is repaired");
    resumed_spend_is_the_live_one(&resumed, key, &live, sequence);
    let runner = Arc::clone(&resumed.env.runner);
    let mut scheduler = Scheduler::first(&runner);
    let progress = drive(&mut resumed, Some(&mut scheduler)).expect("the resumed run completes");
    drop(scheduler);
    assert_eq!(outcome_of(&progress), RunOutcome::Complete);
    records_both_passes(&resumed, sequence);
}

fn resumed_spend_is_the_live_one(
    resumed: &Wide,
    key: TaskKey,
    live: &crate::engine::topology::select::Spend,
    sequence: SequenceId,
) {
    let events = resumed.env.durable_events();
    let kinds = kinds_of(&events);
    assert_eq!(
        terminals_of(&events, sequence),
        vec!["merge_verification_interrupted"],
        "recovery settles the refused sequence interrupted: {kinds:?}"
    );
    let of_sequence = |kind: &str| {
        events
            .iter()
            .position(|event| event.body.kind() == kind && event.body.sequence() == Some(sequence))
            .unwrap_or_else(|| panic!("no {kind} for sequence {}: {kinds:?}", sequence.0))
    };
    assert!(
        of_sequence("merge_verification_charged") < of_sequence("merge_verification_interrupted"),
        "recovery's interrupted terminal follows the record: {kinds:?}"
    );
    let replayed = resumed.run.spend();
    for (what, replayed, live) in [
        ("run", replayed.run_usd(), live.run_usd()),
        ("task", replayed.task_usd(key), live.task_usd(key)),
    ] {
        assert!(
            (replayed - live).abs() < 1e-9,
            "the next process replays the {what}'s total its predecessor charged live, both \
             passes included: {live} -> {replayed}"
        );
    }
}

#[test]
fn a_verifications_own_error_after_two_paid_passes_is_recorded_before_the_step_ends_at_width_one() {
    width_one_and_resume::a_verifications_own_error_after_two_paid_passes_is_recorded_before_the_step_ends_at_width_one();
}

#[test]
fn a_restart_after_two_recorded_passes_still_refuses_the_ceiling() {
    width_one_and_resume::a_restart_after_two_recorded_passes_still_refuses_the_ceiling();
}

#[test]
fn an_unresolved_reviewer_after_two_paid_passes_is_recorded_and_its_transaction_stays_open_at_width_one()
 {
    width_one_and_resume::an_unresolved_reviewer_after_two_paid_passes_is_recorded_and_its_transaction_stays_open_at_width_one();
}

#[test]
fn an_unresolved_reviewer_after_two_paid_passes_is_recorded_at_width_three() {
    width_three_faults_and_kills::an_unresolved_reviewer_after_two_paid_passes_is_recorded_at_width_three();
}

#[test]
fn a_halt_after_the_verifications_two_pass_result_arrived_records_both_before_the_interrupted_terminal()
 {
    halts_declines_and_arrivals::a_halt_after_the_verifications_two_pass_result_arrived_records_both_before_the_interrupted_terminal();
}

#[test]
fn a_shutdown_after_the_verifications_two_pass_result_arrived_records_both() {
    halts_declines_and_arrivals::a_shutdown_after_the_verifications_two_pass_result_arrived_records_both();
}

#[test]
fn another_pipelines_error_after_the_verifications_two_pass_result_arrived_records_both() {
    halts_declines_and_arrivals::another_pipelines_error_after_the_verifications_two_pass_result_arrived_records_both();
}

#[test]
fn a_verifications_own_error_after_two_paid_passes_at_width_three_is_recorded_before_the_command_ends()
 {
    width_three_faults_and_kills::a_verifications_own_error_after_two_paid_passes_at_width_three_is_recorded_before_the_command_ends();
}

#[test]
fn a_halt_while_a_paid_verification_runs_records_the_two_passes_its_cancelled_pipeline_reports() {
    halts_declines_and_arrivals::a_halt_while_a_paid_verification_runs_records_the_two_passes_its_cancelled_pipeline_reports();
}

#[test]
fn a_decline_while_a_paid_verification_runs_records_its_two_passes_against_the_released_sequence() {
    halts_declines_and_arrivals::a_decline_while_a_paid_verification_runs_records_its_two_passes_against_the_released_sequence();
}

#[test]
fn a_decline_after_the_verifications_two_pass_result_arrived_records_both_against_the_released_sequence()
 {
    halts_declines_and_arrivals::a_decline_after_the_verifications_two_pass_result_arrived_records_both_against_the_released_sequence();
}

#[test]
fn a_second_recording_of_a_sequence_is_refused_before_its_line_and_warned() {
    width_one_and_resume::a_second_recording_of_a_sequence_is_refused_before_its_line_and_warned();
}

#[test]
fn the_charged_records_append_error_replaces_the_verifications_error_as_the_commands_outcome() {
    width_three_faults_and_kills::the_charged_records_append_error_replaces_the_verifications_error_as_the_commands_outcome();
}

#[test]
fn the_charged_records_append_error_in_finish_replaces_the_halt_and_runs_no_closure() {
    halts_declines_and_arrivals::the_charged_records_append_error_in_finish_replaces_the_halt_and_runs_no_closure();
}

#[test]
fn a_verification_that_fails_before_any_charge_records_nothing() {
    width_one_and_resume::a_verification_that_fails_before_any_charge_records_nothing();
}

#[test]
fn a_publication_failure_after_merge_prepared_records_nothing() {
    width_three_faults_and_kills::a_publication_failure_after_merge_prepared_records_nothing();
}

#[test]
fn a_kill_before_the_charged_record_leaves_the_verification_to_recovery_with_unknown_spend() {
    width_three_faults_and_kills::a_kill_before_the_charged_record_leaves_the_verification_to_recovery_with_unknown_spend();
}

#[test]
fn a_torn_charged_record_is_truncated_and_recovered_as_before_it() {
    width_three_faults_and_kills::a_torn_charged_record_is_truncated_and_recovered_as_before_it();
}

#[test]
fn the_record_kill_childs_deepest_git_dir_fits_the_windows_budget_under_the_guest_lanes_temporary_directory()
 {
    width_three_faults_and_kills::the_record_kill_childs_deepest_git_dir_fits_the_windows_budget_under_the_guest_lanes_temporary_directory();
}

#[test]
fn an_append_error_on_the_charged_record_follows_the_surviving_prefix() {
    width_three_faults_and_kills::an_append_error_on_the_charged_record_follows_the_surviving_prefix();
}

#[test]
fn a_resume_after_a_charged_record_settles_the_verification_interrupted_and_counts_its_passes_once()
{
    width_one_and_resume::a_resume_after_a_charged_record_settles_the_verification_interrupted_and_counts_its_passes_once();
}

#[test]
fn refusals_across_resumes_each_record_their_passes_and_the_ceiling_stops_the_run() {
    width_one_and_resume::refusals_across_resumes_each_record_their_passes_and_the_ceiling_stops_the_run();
}

#[test]
fn a_registry_refusal_after_two_paid_passes_is_recorded_with_both_at_width_three() {
    registry_refusals::a_registry_refusal_after_two_paid_passes_is_recorded_with_both_at_width_three();
}

#[cfg(unix)]
#[test]
fn a_registry_refusal_after_the_takeover_at_the_third_review_is_recorded_with_both_passes() {
    registry_refusals::a_registry_refusal_after_the_takeover_at_the_third_review_is_recorded_with_both_passes();
}

#[test]
fn a_registry_refusal_after_two_paid_passes_is_recorded_with_both_at_width_one() {
    registry_refusals::a_registry_refusal_after_two_paid_passes_is_recorded_with_both_at_width_one(
    );
}

#[test]
fn a_shutdown_answered_inside_a_retrys_wait_records_the_passes_its_cancelled_verification_charged()
{
    retry_wait_shutdowns::a_shutdown_answered_inside_a_retrys_wait_records_the_passes_its_cancelled_verification_charged();
}

#[test]
fn a_shutdown_answered_inside_a_retrys_wait_after_the_result_arrived_records_both() {
    retry_wait_shutdowns::a_shutdown_answered_inside_a_retrys_wait_after_the_result_arrived_records_both();
}

#[test]
fn the_record_past_a_stop_leaves_the_run_stopped_for_what_follows() {
    retry_wait_shutdowns::the_record_past_a_stop_leaves_the_run_stopped_for_what_follows();
}

#[test]
fn a_torn_candidate_append_leaves_the_live_total_with_the_log() {
    attempt_charges::a_torn_candidate_append_leaves_the_live_total_with_the_log();
}

#[test]
fn a_torn_settlement_append_leaves_the_live_total_with_the_log() {
    attempt_charges::a_torn_settlement_append_leaves_the_live_total_with_the_log();
}

#[test]
fn four_paid_workers_whose_snapshots_fail_use_up_the_ceiling_and_no_fifth_starts() {
    attempt_charges::four_paid_workers_whose_snapshots_fail_use_up_the_ceiling_and_no_fifth_starts(
    );
}

#[test]
fn a_promotion_that_fails_before_its_append_charges_the_attempt_once() {
    attempt_charges::a_promotion_that_fails_before_its_append_charges_the_attempt_once();
}

#[test]
fn a_promotion_that_fails_after_its_append_records_no_charge() {
    attempt_charges::a_promotion_that_fails_after_its_append_records_no_charge();
}

#[test]
fn a_paid_review_before_a_later_snapshot_failure_is_charged_with_its_worker() {
    attempt_charges::a_paid_review_before_a_later_snapshot_failure_is_charged_with_its_worker();
}

#[test]
fn a_sum_the_log_rounds_is_the_same_live_and_after_a_resume() {
    attempt_charges::a_sum_the_log_rounds_is_the_same_live_and_after_a_resume();
}

#[test]
fn a_worker_price_that_is_unusable_is_recorded_as_unknown() {
    attempt_charges::a_worker_price_that_is_unusable_is_recorded_as_unknown();
}

#[test]
fn a_settled_attempts_unusable_worker_price_is_unknown() {
    attempt_charges::a_settled_attempts_unusable_worker_price_is_unknown();
}

#[test]
fn a_promotion_that_fails_after_candidate_prepared_adds_no_charge() {
    attempt_charges::a_promotion_that_fails_after_candidate_prepared_adds_no_charge();
}

#[test]
fn a_second_charge_of_an_attempt_is_refused_before_its_line_and_warned() {
    attempt_charges::a_second_charge_of_an_attempt_is_refused_before_its_line_and_warned();
}

#[test]
fn a_failed_charge_append_is_the_commands_error_and_keeps_the_attempts_own_as_a_warning() {
    attempt_charges::a_failed_charge_append_is_the_commands_error_and_keeps_the_attempts_own_as_a_warning();
}

#[test]
fn a_first_call_whose_re_ask_ends_unresolved_is_charged_and_counts_against_the_ceiling() {
    attempt_charges::a_first_call_whose_re_ask_ends_unresolved_is_charged_and_counts_against_the_ceiling();
}

#[test]
fn a_re_ask_that_answers_is_charged_once() {
    attempt_charges::a_re_ask_that_answers_is_charged_once();
}

#[test]
fn a_verifications_first_call_whose_re_ask_ends_unresolved_is_charged_once() {
    attempt_charges::a_verifications_first_call_whose_re_ask_ends_unresolved_is_charged_once();
}

#[test]
fn a_verifications_first_call_is_recorded_when_its_re_ask_ends_unresolved() {
    attempt_charges::a_verifications_first_call_is_recorded_when_its_re_ask_ends_unresolved();
}

#[test]
fn a_verifications_first_call_is_recorded_when_its_re_ask_panics() {
    attempt_charges::a_verifications_first_call_is_recorded_when_its_re_ask_panics();
}

#[test]
fn a_panic_after_the_worker_returned_keeps_its_price() {
    attempt_charges::a_panic_after_the_worker_returned_keeps_its_price();
}

#[test]
fn a_panic_in_a_re_ask_keeps_the_price_of_the_first_call() {
    attempt_charges::a_panic_in_a_re_ask_keeps_the_price_of_the_first_call();
}

#[test]
fn an_adapter_that_fails_to_name_itself_after_a_reply_keeps_the_replys_price() {
    attempt_charges::an_adapter_that_fails_to_name_itself_after_a_reply_keeps_the_replys_price();
}

#[test]
fn a_failed_charge_append_after_a_panic_is_the_commands_error_and_names_the_attempt() {
    attempt_charges::a_failed_charge_append_after_a_panic_is_the_commands_error_and_names_the_attempt();
}

#[test]
fn a_halt_records_what_a_cancelled_attempt_had_reported_before_its_interruption() {
    attempt_charges::a_halt_records_what_a_cancelled_attempt_had_reported_before_its_interruption();
}

#[test]
fn a_shutdown_records_what_a_running_attempt_had_reported() {
    attempt_charges::a_shutdown_records_what_a_running_attempt_had_reported();
}

#[test]
fn another_pipelines_error_records_what_every_other_attempt_had_reported() {
    attempt_charges::another_pipelines_error_records_what_every_other_attempt_had_reported();
}

#[test]
fn a_late_or_duplicate_completion_of_an_attempt_charges_nothing() {
    attempt_charges::a_late_or_duplicate_completion_of_an_attempt_charges_nothing();
}

#[test]
fn a_shutdown_after_a_halt_records_the_charges_and_leaves_the_closure_to_a_resume() {
    attempt_charges::a_shutdown_after_a_halt_records_the_charges_and_leaves_the_closure_to_a_resume(
    );
}

#[cfg(unix)]
#[test]
fn finish_records_kept_charges_before_waiting_for_a_live_pipeline() {
    crate::agent::proc::stop::alone::run(
        "engine::topology::coordinator::tests::reviews::a_finish_with_a_kept_charge",
        &["finish"],
    );
}

#[cfg(unix)]
#[test]
#[ignore = "subprocess helper"]
fn a_finish_with_a_kept_charge() {
    retry_wait_shutdowns::a_finish_with_a_kept_charge();
}

#[test]
fn a_failed_charge_append_ends_the_command_and_names_every_attempt_not_recorded() {
    attempt_charges::a_failed_charge_append_ends_the_command_and_names_every_attempt_not_recorded();
}

#[test]
fn a_shutdown_while_first_reviews_wait_for_a_slot_records_no_review() {
    retry_wait_shutdowns::a_shutdown_while_first_reviews_wait_for_a_slot_records_no_review();
}

#[test]
fn a_re_ask_refused_before_its_pipeline_is_cancelled_is_a_cancelled_one() {
    retry_wait_shutdowns::a_re_ask_refused_before_its_pipeline_is_cancelled_is_a_cancelled_one();
}

#[cfg(unix)]
#[test]
fn a_review_whose_start_a_signal_refuses_is_recorded_as_no_review() {
    crate::agent::proc::stop::alone::run(
        "engine::topology::coordinator::tests::reviews::a_review_beside_a_signal",
        &[
            "host attempt",
            "host verification",
            "container attempt",
            "container verification",
            "sequential attempt",
            "host attempt, a failure of its own",
            "host attempt, a failure of its own once cancelled",
            "container attempt, a failure of its own",
            "container attempt, a failure of its own once cancelled",
        ],
    );
}

#[cfg(unix)]
#[test]
#[ignore = "subprocess helper"]
fn a_review_beside_a_signal() {
    retry_wait_shutdowns::a_review_beside_a_signal();
}
