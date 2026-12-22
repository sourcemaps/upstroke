#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

#[cfg(test)]
mod ceilings_and_resume;
#[cfg(test)]
mod cleanup_and_recovery;
#[cfg(test)]
mod deferral_signals;
#[cfg(test)]
mod pool_attribution_and_signals;
#[cfg(test)]
mod rate_limit_reset_parsing;
#[cfg(test)]
mod spend_approvals_and_reports;

fn pools_file(repo: &Path, content: &str) -> PathBuf {
    let dir = private_root_for(repo);
    fs_create_dir_all(&dir).expect("pools dir");
    let path = dir.join("pools.toml");
    fs_write(&path, content).expect("pools file");
    path
}

const CLAUDE_POOL: &str = "[pools.claude-max]\nkind = \"subscription-window\"\nagent = \
                               \"claude-code\"\nsources = [\"signals\", \"self\"]\n";

#[test]
fn a_run_budget_stops_the_run_exactly_once_and_survives_replay() {
    ceilings_and_resume::a_run_budget_stops_the_run_exactly_once_and_survives_replay();
}

#[test]
fn a_task_budget_also_ends_the_run_and_says_which_ceiling_it_was() {
    ceilings_and_resume::a_task_budget_also_ends_the_run_and_says_which_ceiling_it_was();
}

#[test]
fn resuming_with_a_higher_ceiling_continues_the_run_the_budget_stopped() {
    ceilings_and_resume::resuming_with_a_higher_ceiling_continues_the_run_the_budget_stopped();
}

#[test]
fn a_resume_that_does_not_raise_the_ceiling_stops_again_rather_than_running_past_it() {
    ceilings_and_resume::a_resume_that_does_not_raise_the_ceiling_stops_again_rather_than_running_past_it();
}

#[test]
fn legacy_resume_with_a_higher_budget_flag_continues_past_configured_run_ceiling() {
    ceilings_and_resume::legacy_resume_with_a_higher_budget_flag_continues_past_configured_run_ceiling();
}

#[test]
fn legacy_resume_honors_a_budget_flag_when_no_run_ceiling_is_configured() {
    ceilings_and_resume::legacy_resume_honors_a_budget_flag_when_no_run_ceiling_is_configured();
}

#[test]
fn legacy_resume_refuses_an_invalid_budget_flag() {
    ceilings_and_resume::legacy_resume_refuses_an_invalid_budget_flag();
}

#[test]
fn pr565_legacy_task_stop_hint() {
    ceilings_and_resume::pr565_legacy_task_stop_hint();
}

#[test]
fn pr565_invalid_budget_while_worktree_is_held() {
    ceilings_and_resume::pr565_invalid_budget_while_worktree_is_held();
}

#[test]
fn pr565_run_stop_needs_config_reminder() {
    ceilings_and_resume::pr565_run_stop_needs_config_reminder();
}

#[test]
fn pr565_budget_stop_preserves_operator_notes() {
    cleanup_and_recovery::pr565_budget_stop_preserves_operator_notes();
}

#[test]
fn pr565_multi_retry_budget_stop_hands_back_a_clean_tree() {
    cleanup_and_recovery::pr565_multi_retry_budget_stop_hands_back_a_clean_tree();
}

#[test]
fn pr565_retry_budget_stop_preserves_operator_notes() {
    cleanup_and_recovery::pr565_retry_budget_stop_preserves_operator_notes();
}

#[test]
fn pr565_preserved_retry_budget_stop_names_rejected_output() {
    cleanup_and_recovery::pr565_preserved_retry_budget_stop_names_rejected_output();
}

#[test]
fn a_frontier_escalation_over_the_threshold_parks_for_approval_then_runs_it() {
    spend_approvals_and_reports::a_frontier_escalation_over_the_threshold_parks_for_approval_then_runs_it();
}

#[test]
fn a_declined_spend_approval_fails_the_task_through_the_halt_policy() {
    spend_approvals_and_reports::a_declined_spend_approval_fails_the_task_through_the_halt_policy();
}

#[test]
fn a_chain_that_starts_at_frontier_never_asks_to_approve_spend() {
    spend_approvals_and_reports::a_chain_that_starts_at_frontier_never_asks_to_approve_spend();
}

#[test]
fn attempts_are_attributed_to_the_pool_that_paid_them() {
    pool_attribution_and_signals::attempts_are_attributed_to_the_pool_that_paid_them();
}

#[test]
fn a_legacy_run_refuses_a_profiled_pool_at_preflight_rather_than_ignore_it() {
    pool_attribution_and_signals::a_legacy_run_refuses_a_profiled_pool_at_preflight_rather_than_ignore_it();
}

#[test]
fn a_pinned_live_attempt_records_its_selection_origin() {
    pool_attribution_and_signals::a_pinned_live_attempt_records_its_selection_origin();
}

#[test]
fn a_rate_limit_marks_its_pool_exhausted_and_a_recovery_retires_the_signal() {
    pool_attribution_and_signals::a_rate_limit_marks_its_pool_exhausted_and_a_recovery_retires_the_signal();
}

#[test]
fn a_rate_limit_that_names_its_reset_records_it_on_pool_exhausted() {
    rate_limit_reset_parsing::a_rate_limit_that_names_its_reset_records_it_on_pool_exhausted();
}

#[test]
fn a_limit_on_stderr_beside_an_unrelated_result_records_its_reset_on_pool_exhausted() {
    rate_limit_reset_parsing::a_limit_on_stderr_beside_an_unrelated_result_records_its_reset_on_pool_exhausted();
}

#[test]
fn a_limit_on_stderr_outranks_an_unrelated_reset_in_the_result_on_pool_exhausted() {
    rate_limit_reset_parsing::a_limit_on_stderr_outranks_an_unrelated_reset_in_the_result_on_pool_exhausted();
}

#[test]
fn an_unreadable_reset_on_stderr_is_not_replaced_by_the_results_on_pool_exhausted() {
    rate_limit_reset_parsing::an_unreadable_reset_on_stderr_is_not_replaced_by_the_results_on_pool_exhausted();
}

#[test]
fn a_reviewers_limit_on_stderr_beside_an_unrelated_result_records_its_reset_on_pool_exhausted() {
    rate_limit_reset_parsing::a_reviewers_limit_on_stderr_beside_an_unrelated_result_records_its_reset_on_pool_exhausted();
}

#[test]
fn a_reviewers_limit_in_the_result_past_the_reasons_head_records_its_reset_on_pool_exhausted() {
    rate_limit_reset_parsing::a_reviewers_limit_in_the_result_past_the_reasons_head_records_its_reset_on_pool_exhausted();
}

#[test]
fn a_reviewers_quota_limit_in_the_result_outranks_a_generic_limit_on_stderr_on_pool_exhausted() {
    rate_limit_reset_parsing::a_reviewers_quota_limit_in_the_result_outranks_a_generic_limit_on_stderr_on_pool_exhausted();
}

#[test]
fn the_deferral_rate_limit_text_names_one_reset_at_any_time_of_day() {
    deferral_signals::the_deferral_rate_limit_text_names_one_reset_at_any_time_of_day();
}

#[test]
fn a_deferral_rate_limit_keeps_the_reset_pool_exhausted_recorded() {
    deferral_signals::a_deferral_rate_limit_keeps_the_reset_pool_exhausted_recorded();
}

#[test]
fn a_different_later_reset_writes_one_more_pool_exhausted() {
    deferral_signals::a_different_later_reset_writes_one_more_pool_exhausted();
}

#[test]
fn a_rate_limit_after_a_success_retired_its_pool_writes_pool_exhausted_again() {
    deferral_signals::a_rate_limit_after_a_success_retired_its_pool_writes_pool_exhausted_again();
}

#[test]
fn another_agents_rate_limit_naming_a_reset_records_none_on_pool_exhausted() {
    pool_attribution_and_signals::another_agents_rate_limit_naming_a_reset_records_none_on_pool_exhausted();
}

#[test]
fn reviewer_rate_limit_retires_recovered_implementer_pool_live() {
    pool_attribution_and_signals::reviewer_rate_limit_retires_recovered_implementer_pool_live();
}

#[test]
fn the_budget_flag_is_validated_like_the_config_key() {
    ceilings_and_resume::the_budget_flag_is_validated_like_the_config_key();
}

#[test]
fn a_spend_approval_is_not_fed_back_to_the_agent_as_an_instruction() {
    spend_approvals_and_reports::a_spend_approval_is_not_fed_back_to_the_agent_as_an_instruction();
}

#[test]
fn picking_an_option_is_an_un_park_and_not_a_decision() {
    spend_approvals_and_reports::picking_an_option_is_an_un_park_and_not_a_decision();
}

#[test]
fn one_outage_records_one_signal_however_many_deferrals_it_causes() {
    pool_attribution_and_signals::one_outage_records_one_signal_however_many_deferrals_it_causes();
}

#[test]
fn a_budget_stop_hands_back_a_clean_tree() {
    cleanup_and_recovery::a_budget_stop_hands_back_a_clean_tree();
}

#[test]
fn an_unpriced_worker_reads_as_unreported_rather_than_free() {
    spend_approvals_and_reports::an_unpriced_worker_reads_as_unreported_rather_than_free();
}

#[test]
fn a_status_from_a_newer_upstroke_does_not_fail_the_whole_report() {
    spend_approvals_and_reports::a_status_from_a_newer_upstroke_does_not_fail_the_whole_report();
}

#[test]
fn a_report_for_a_dead_run_never_says_a_task_is_running() {
    spend_approvals_and_reports::a_report_for_a_dead_run_never_says_a_task_is_running();
}

#[test]
fn a_budget_stop_keeps_its_outcome_while_a_resume_holds_the_lock() {
    spend_approvals_and_reports::a_budget_stop_keeps_its_outcome_while_a_resume_holds_the_lock();
}

#[test]
fn a_budget_stop_survives_a_git_that_cannot_clean_the_tree() {
    cleanup_and_recovery::a_budget_stop_survives_a_git_that_cannot_clean_the_tree();
}

#[test]
fn a_budget_stop_survives_a_stale_decline_file() {
    cleanup_and_recovery::a_budget_stop_survives_a_stale_decline_file();
}
