use super::*;

#[cfg(test)]
mod answers;
#[cfg(test)]
mod eligibility;
#[cfg(test)]
mod merge_rejections;
#[cfg(test)]
mod question_parking;
#[cfg(test)]
mod repair_admission;
#[cfg(test)]
mod run_stops;

#[test]
fn a_rejection_creates_or_widens_exactly_one_lineage_and_registers_its_repair() {
    merge_rejections::run_a_rejection_creates_or_widens_exactly_one_lineage_and_registers_its_repair();
}

#[test]
fn a_conflict_opens_and_closes_its_own_transaction() {
    merge_rejections::run_a_conflict_opens_and_closes_its_own_transaction();
}

#[test]
fn a_lineage_past_its_repair_limit_registers_only_a_human_required_repair() {
    repair_admission::run_a_lineage_past_its_repair_limit_registers_only_a_human_required_repair();
}

#[test]
fn a_lineage_that_has_consumed_its_allowance_registers_only_a_human_required_repair() {
    repair_admission::run_a_lineage_that_has_consumed_its_allowance_registers_only_a_human_required_repair();
}

#[test]
fn an_empty_intersection_ladder_records_no_tier_no_ceiling_and_the_raised_floor() {
    repair_admission::run_an_empty_intersection_ladder_records_no_tier_no_ceiling_and_the_raised_floor();
}

#[test]
fn an_answer_names_an_open_question_of_that_task_and_an_option_it_offered() {
    answers::run_an_answer_names_an_open_question_of_that_task_and_an_option_it_offered();
}

#[test]
fn a_decline_fails_its_task_and_halts_only_when_its_recorded_policy_says_so() {
    answers::run_a_decline_fails_its_task_and_halts_only_when_its_recorded_policy_says_so();
}

#[test]
fn a_continuation_is_offered_only_for_an_open_generation_no_attempt_has_used() {
    eligibility::run_a_continuation_is_offered_only_for_an_open_generation_no_attempt_has_used();
}

#[test]
fn the_eligible_integration_candidate_is_the_first_the_queue_still_offers() {
    eligibility::run_the_eligible_integration_candidate_is_the_first_the_queue_still_offers();
}

#[test]
fn a_bare_question_is_refused_while_its_task_holds_an_open_generation() {
    question_parking::run_a_bare_question_is_refused_while_its_task_holds_an_open_generation();
}

#[test]
fn the_question_an_attempt_raises_rides_on_its_settlement_and_a_decline_then_ends_the_run() {
    question_parking::run_the_question_an_attempt_raises_rides_on_its_settlement_and_a_decline_then_ends_the_run();
}

#[test]
fn bare_questions_refuse_terminal_tasks_and_allow_quiet_parked_lineages() {
    question_parking::run_bare_questions_refuse_terminal_tasks_and_allow_quiet_parked_lineages();
}

#[test]
fn a_bare_question_is_refused_on_the_candidate_under_integration() {
    question_parking::run_a_bare_question_is_refused_on_the_candidate_under_integration();
}

#[test]
fn a_task_whose_candidate_is_queued_is_not_dispatched_again() {
    eligibility::run_a_task_whose_candidate_is_queued_is_not_dispatched_again();
}

#[test]
fn an_answer_is_refused_after_a_halt_or_a_budget_stop_in_the_same_epoch() {
    answers::run_an_answer_is_refused_after_a_halt_or_a_budget_stop_in_the_same_epoch();
}

#[test]
fn a_budget_stop_belongs_to_the_epoch_that_hit_the_ceiling() {
    run_stops::run_a_budget_stop_belongs_to_the_epoch_that_hit_the_ceiling();
}

#[test]
fn a_budget_stop_records_a_ceiling_its_own_recorded_spend_reached() {
    run_stops::run_a_budget_stop_records_a_ceiling_its_own_recorded_spend_reached();
}

#[test]
fn a_budget_exceeded_with_a_zero_or_negative_ceiling_is_refused() {
    run_stops::run_a_budget_exceeded_with_a_zero_or_negative_ceiling_is_refused();
}

#[test]
fn a_wait_never_elapses_under_a_halt_or_a_budget_stop() {
    run_stops::run_a_wait_never_elapses_under_a_halt_or_a_budget_stop();
}
