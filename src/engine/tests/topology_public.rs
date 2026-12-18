#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

#[cfg(test)]
mod entry_and_records;
#[cfg(test)]
mod git_env_and_object_graph;
#[cfg(test)]
mod parallel_slots_and_announcements;
#[cfg(test)]
mod recorded_shell;
#[cfg(test)]
mod resume_refusals_and_proofs;
#[cfg(test)]
mod signal_recovery;

#[test]
fn the_topology_stubs_edit_appends_one_line_per_run_under_the_native_shell() {
    entry_and_records::run_the_topology_stubs_edit_appends_one_line_per_run_under_the_native_shell(
    );
}

#[test]
fn the_topology_stub_completes_only_a_worker_that_exited_cleanly() {
    entry_and_records::run_the_topology_stub_completes_only_a_worker_that_exited_cleanly();
}

#[test]
fn a_schema_4_run_is_created_driven_and_merged_through_the_public_entry_point() {
    entry_and_records::run_a_schema_4_run_is_created_driven_and_merged_through_the_public_entry_point();
}

#[test]
fn a_schema_4_run_on_an_unshareable_source_is_driven_by_the_step_loop() {
    entry_and_records::run_a_schema_4_run_on_an_unshareable_source_is_driven_by_the_step_loop();
}

#[test]
fn a_schema_4_run_wider_than_one_refuses_an_unshareable_source_before_any_lock() {
    entry_and_records::run_a_schema_4_run_wider_than_one_refuses_an_unshareable_source_before_any_lock();
}

#[cfg(unix)]
#[test]
fn a_schema_4_run_runs_two_workers_at_once_and_the_configured_slot_limits_bound_them() {
    parallel_slots_and_announcements::run_a_schema_4_run_runs_two_workers_at_once_and_the_configured_slot_limits_bound_them();
}

#[cfg(unix)]
#[test]
fn a_resumed_schema_4_run_acts_on_todays_slot_limits() {
    parallel_slots_and_announcements::run_a_resumed_schema_4_run_acts_on_todays_slot_limits();
}

#[test]
fn a_schema_4_run_publishes_its_records_in_order_and_records_one_runner() {
    entry_and_records::run_a_schema_4_run_publishes_its_records_in_order_and_records_one_runner();
}

#[test]
fn at_width_one_the_step_loop_and_the_concurrent_driver_project_alike() {
    entry_and_records::run_at_width_one_the_step_loop_and_the_concurrent_driver_project_alike();
}

#[test]
fn a_resume_selects_its_reader_by_the_logs_header_and_refuses_before_any_lock() {
    resume_refusals_and_proofs::run_a_resume_selects_its_reader_by_the_logs_header_and_refuses_before_any_lock();
}

#[test]
fn a_schema_4_resume_refuses_a_missing_private_half_or_a_changed_plan_and_warns_on_limits() {
    resume_refusals_and_proofs::run_a_schema_4_resume_refuses_a_missing_private_half_or_a_changed_plan_and_warns_on_limits();
}

#[test]
fn a_schema_4_resume_proves_its_owner_and_commit_records_before_it_writes_its_include() {
    resume_refusals_and_proofs::run_a_schema_4_resume_proves_its_owner_and_commit_records_before_it_writes_its_include();
}

#[cfg(unix)]
#[test]
#[ignore = "spawned by the recorded-shell guards, in a process whose PATH holds a fake shell"]
fn recorded_shell_helper() {
    recorded_shell::run_recorded_shell_helper();
}

#[cfg(unix)]
#[test]
fn a_zero_gate_schema_4_resume_probes_its_recorded_shell_when_todays_config_names_an_unavailable_one()
 {
    recorded_shell::run_a_zero_gate_schema_4_resume_probes_its_recorded_shell_when_todays_config_names_an_unavailable_one();
}

#[cfg(unix)]
#[test]
fn a_zero_gate_schema_4_resume_refuses_its_unavailable_recorded_shell_whatever_todays_config_names()
{
    recorded_shell::run_a_zero_gate_schema_4_resume_refuses_its_unavailable_recorded_shell_whatever_todays_config_names();
}

#[test]
fn a_schema_4_log_without_a_recorded_shell_is_refused_and_never_resumed_under_another() {
    recorded_shell::run_a_schema_4_log_without_a_recorded_shell_is_refused_and_never_resumed_under_another();
}

#[cfg(unix)]
#[test]
fn a_schema_4_run_ended_by_a_signal_mid_attempt_resumes_and_settles_the_attempt() {
    signal_recovery::run_a_schema_4_run_ended_by_a_signal_mid_attempt_resumes_and_settles_the_attempt();
}

#[cfg(unix)]
#[test]
fn the_signal_tests_helper_is_settled_when_its_readiness_or_its_signal_fails() {
    signal_recovery::run_the_signal_tests_helper_is_settled_when_its_readiness_or_its_signal_fails(
    );
}

#[cfg(unix)]
#[test]
fn the_signal_tests_helper_is_settled_when_the_command_delivering_its_signal_never_exits() {
    signal_recovery::run_the_signal_tests_helper_is_settled_when_the_command_delivering_its_signal_never_exits();
}

#[cfg(unix)]
#[test]
#[ignore = "subprocess helper"]
fn topology_signalled_child() {
    signal_recovery::run_topology_signalled_child();
}

#[cfg(unix)]
#[test]
fn a_schema_4_question_is_announced_before_its_sibling_is_released() {
    parallel_slots_and_announcements::run_a_schema_4_question_is_announced_before_its_sibling_is_released();
}

#[cfg(unix)]
#[test]
#[ignore = "subprocess helper"]
fn topology_announcing_child() {
    parallel_slots_and_announcements::run_topology_announcing_child();
}

#[cfg(unix)]
#[test]
fn a_schema_4_run_and_resume_read_the_recorded_graph_and_leave_other_repositories_theirs() {
    git_env_and_object_graph::run_a_schema_4_run_and_resume_read_the_recorded_graph_and_leave_other_repositories_theirs();
}

#[cfg(unix)]
#[test]
#[ignore = "subprocess helper"]
fn topology_object_graph_helper() {
    git_env_and_object_graph::run_topology_object_graph_helper();
}

#[cfg(unix)]
#[test]
fn a_schema_4_run_under_a_relative_common_dir_completes_and_its_roles_see_the_absolute_one() {
    git_env_and_object_graph::run_a_schema_4_run_under_a_relative_common_dir_completes_and_its_roles_see_the_absolute_one();
}

#[cfg(unix)]
#[test]
#[ignore = "subprocess helper"]
fn relative_common_dir_topology_helper() {
    git_env_and_object_graph::run_relative_common_dir_topology_helper();
}

#[cfg(unix)]
#[test]
fn a_relative_object_directory_refuses_a_schema_4_run_and_its_resume_before_any_lock() {
    git_env_and_object_graph::run_a_relative_object_directory_refuses_a_schema_4_run_and_its_resume_before_any_lock();
}

#[cfg(unix)]
#[test]
#[ignore = "subprocess helper"]
fn relative_object_directory_topology_helper() {
    git_env_and_object_graph::run_relative_object_directory_topology_helper();
}
