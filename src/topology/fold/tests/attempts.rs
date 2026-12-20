use super::*;

#[cfg(test)]
mod attempt_starts;
#[cfg(test)]
mod binding_overrides;
#[cfg(test)]
mod candidate_records;
#[cfg(test)]
mod preparation_and_promotion;
#[cfg(test)]
mod settlements_and_closes;

#[test]
fn an_attempt_starts_in_the_open_generation_at_the_next_number() {
    attempt_starts::run_an_attempt_starts_in_the_open_generation_at_the_next_number();
}

#[test]
fn a_retained_session_belongs_to_the_incarnation_that_retained_it() {
    attempt_starts::run_a_retained_session_belongs_to_the_incarnation_that_retained_it();
}

#[test]
fn an_attempt_runs_the_frozen_binding_or_the_validated_override() {
    attempt_starts::run_an_attempt_runs_the_frozen_binding_or_the_validated_override();
}

#[test]
fn an_override_is_the_binding_the_frozen_admission_authorized_and_no_other() {
    binding_overrides::run_an_override_is_the_binding_the_frozen_admission_authorized_and_no_other(
    );
}

#[test]
fn an_answer_may_not_take_an_option_its_admission_authorized_no_binding_for() {
    binding_overrides::run_an_answer_may_not_take_an_option_its_admission_authorized_no_binding_for(
    );
}

#[test]
fn an_interruption_closes_its_generation_and_returns_its_task_to_pending() {
    settlements_and_closes::run_an_interruption_closes_its_generation_and_returns_its_task_to_pending();
}

#[test]
fn an_override_replaces_the_frozen_binding_for_every_later_attempt() {
    binding_overrides::run_an_override_replaces_the_frozen_binding_for_every_later_attempt();
}

#[test]
fn a_settlement_records_the_disposition_its_holding_admits() {
    settlements_and_closes::run_a_settlement_records_the_disposition_its_holding_admits();
}

#[test]
fn a_settlement_applies_only_to_the_attempt_that_is_running() {
    settlements_and_closes::run_a_settlement_applies_only_to_the_attempt_that_is_running();
}

#[test]
fn a_generation_is_closed_only_from_an_open_class_with_no_attempt() {
    settlements_and_closes::run_a_generation_is_closed_only_from_an_open_class_with_no_attempt();
}

#[test]
fn a_candidate_prepared_whose_record_failed_is_refused() {
    candidate_records::run_a_candidate_prepared_whose_record_failed_is_refused();
}

#[test]
fn a_candidate_prepared_whose_review_did_not_pass_is_refused() {
    candidate_records::run_a_candidate_prepared_whose_review_did_not_pass_is_refused();
}

#[test]
fn candidate_success_is_judged_against_the_tasks_frozen_review_plan() {
    candidate_records::run_candidate_success_is_judged_against_the_tasks_frozen_review_plan();
}

#[test]
fn a_run_that_froze_verification_off_obliges_no_pass_whatever_it_resolved() {
    candidate_records::run_a_run_that_froze_verification_off_obliges_no_pass_whatever_it_resolved();
}

#[test]
fn the_door_accepts_exactly_the_passes_the_frozen_entry_obliges() {
    candidate_records::run_the_door_accepts_exactly_the_passes_the_frozen_entry_obliges();
}

#[test]
fn an_attempt_finished_whose_record_says_success_is_refused() {
    settlements_and_closes::run_an_attempt_finished_whose_record_says_success_is_refused();
}

#[test]
fn an_attempt_finished_whose_record_names_another_attempt_is_refused() {
    settlements_and_closes::run_an_attempt_finished_whose_record_names_another_attempt_is_refused();
}

#[test]
fn a_successful_attempt_charges_its_rung_live_and_on_replay() {
    settlements_and_closes::run_a_successful_attempt_charges_its_rung_live_and_on_replay();
}

#[test]
fn a_candidate_is_prepared_by_the_generation_whose_attempt_is_in_flight() {
    preparation_and_promotion::run_a_candidate_is_prepared_by_the_generation_whose_attempt_is_in_flight();
}

#[test]
fn a_candidate_names_the_attempt_that_produced_it_live_and_on_replay() {
    preparation_and_promotion::run_a_candidate_names_the_attempt_that_produced_it_live_and_on_replay();
}

#[test]
fn a_promotion_names_the_candidate_that_was_prepared() {
    preparation_and_promotion::run_a_promotion_names_the_candidate_that_was_prepared();
}
