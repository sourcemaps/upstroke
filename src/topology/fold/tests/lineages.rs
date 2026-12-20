use super::*;

#[cfg(test)]
mod age_ordering;
#[cfg(test)]
mod failures_and_release;
#[cfg(test)]
mod member_answers;
#[cfg(test)]
mod pipeline_and_outcomes;
#[cfg(test)]
mod regions_and_leases;

#[test]
fn regions_overlap_component_wise_and_repo_wide_overlaps_everything() {
    regions_and_leases::run_regions_overlap_component_wise_and_repo_wide_overlaps_everything();
}

#[test]
fn an_ordinary_candidate_waits_for_any_lineage_and_a_member_only_for_older_ones() {
    regions_and_leases::run_an_ordinary_candidate_waits_for_any_lineage_and_a_member_only_for_older_ones();
}

#[test]
fn a_lineage_lease_only_ever_grows_and_a_released_one_is_gone() {
    regions_and_leases::run_a_lineage_lease_only_ever_grows_and_a_released_one_is_gone();
}

#[test]
fn a_generations_holding_decides_the_disposition_its_settlements_record() {
    regions_and_leases::run_a_generations_holding_decides_the_disposition_its_settlements_record();
}

#[test]
fn a_predicted_region_is_the_literal_prefix_of_every_hint() {
    regions_and_leases::run_a_predicted_region_is_the_literal_prefix_of_every_hint();
}

#[test]
fn the_pipeline_entitlement_is_what_the_fold_derives_it_to_be() {
    pipeline_and_outcomes::run_the_pipeline_entitlement_is_what_the_fold_derives_it_to_be();
}

#[test]
fn a_run_reaches_complete_only_when_every_task_has_settled() {
    pipeline_and_outcomes::run_a_run_reaches_complete_only_when_every_task_has_settled();
}

#[test]
fn halt_and_budget_outrank_every_structural_source_that_can_coexist_with_them() {
    pipeline_and_outcomes::run_halt_and_budget_outrank_every_structural_source_that_can_coexist_with_them();
}

#[test]
fn complete_refuses_each_residue_it_leaves_behind_one_at_a_time() {
    pipeline_and_outcomes::run_complete_refuses_each_residue_it_leaves_behind_one_at_a_time();
}

#[test]
fn backoff_is_what_is_waiting_now_and_not_what_once_waited() {
    pipeline_and_outcomes::run_backoff_is_what_is_waiting_now_and_not_what_once_waited();
}

#[test]
fn a_failure_blocks_the_whole_dependency_closure_and_not_only_its_neighbours() {
    pipeline_and_outcomes::run_a_failure_blocks_the_whole_dependency_closure_and_not_only_its_neighbours();
}

#[test]
fn a_quiet_lineage_member_accepts_questions_and_decline_settles_the_lineage() {
    member_answers::run_a_quiet_lineage_member_accepts_questions_and_decline_settles_the_lineage();
}

#[test]
fn a_decline_clears_the_execution_backoff_of_the_lineage_member_holding_it() {
    member_answers::run_a_decline_clears_the_execution_backoff_of_the_lineage_member_holding_it();
}

fn repair_attempt_started(fold: &TopologyFold, key: TaskKey) -> TopologyEvent {
    let mut start = attempt_started(fold, key, 0, 1, 0);
    if let TopologyEventBody::AttemptStarted { data } = &mut start.body {
        data.materialization_observed = Some(Materialization::Conflict);
    }
    start
}

#[test]
fn a_repair_members_terminal_failure_folds_its_lineage_live_and_on_replay() {
    failures_and_release::run_a_repair_members_terminal_failure_folds_its_lineage_live_and_on_replay();
}

#[test]
fn an_ordinary_tasks_terminal_failure_leaves_a_live_lineage_exactly_as_it_was() {
    failures_and_release::run_an_ordinary_tasks_terminal_failure_leaves_a_live_lineage_exactly_as_it_was();
}

#[test]
fn a_lineage_lease_is_released_exactly_once_and_a_second_release_is_refused() {
    failures_and_release::run_a_lineage_lease_is_released_exactly_once_and_a_second_release_is_refused();
}

#[test]
fn an_age_once_granted_is_never_reused_and_a_lineage_created_after_a_release_waits_behind_every_survivor()
 {
    age_ordering::run_an_age_once_granted_is_never_reused_and_a_lineage_created_after_a_release_waits_behind_every_survivor();
}

#[test]
fn a_lineage_created_after_a_release_waits_behind_the_older_survivor_it_widens_onto_live_and_on_replay()
 {
    age_ordering::run_a_lineage_created_after_a_release_waits_behind_the_older_survivor_it_widens_onto_live_and_on_replay();
}
