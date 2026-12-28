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

// ===========================================================================
// PR12: a schema-4 run through the public entry points
// ===========================================================================
//
// The stub agent is a real CLI as far as the runner is concerned: every probe,
// worker and reviewer is a native-shell process the production `HostRunner`
// starts in the run's own worktrees. Nothing here replaces the runner, the
// workspace manager, the loop or the event log.

pub(super) const TOPOLOGY_STUB: &str = "claude-code";
pub(super) const TOPOLOGY_STUB_REVIEW: &str = "UPSTROKE-TOPOLOGY-STUB-REVIEW";
const TOPOLOGY_STUB_VERDICT: &str = "```json\n{\"pass\": true, \"reasons\": [\"meets the \
                                     acceptance criteria\"], \"required_changes\": []}\n```";
const TOPOLOGY_STUB_QUESTION: &str =
    "UPSTROKE-QUESTION: which of the two widget formats does the spec mean?";
const TOPOLOGY_STUB_ASKS: &str = "UPSTROKE-TOPOLOGY-STUB-ASKS";
/// The worker's edit: one line appended to `agent-output.txt`, spelled so that
/// both shells `shell_spec` picks run it alike, `cmd /C` on Windows and `sh -c`
/// elsewhere (`gates::ShellKind::native`). `echo` is a builtin of both and `>>`
/// appends in both; with no space before `>>`, `cmd` writes no trailing blank.
/// `cmd` ends the line with CRLF and `sh` with LF, and every assertion over the
/// file reads it by content. The `printf '…\n'` spelling this replaces was a
/// `sh` command: `cmd` does not quote with `'`, has no `printf` builtin, and
/// opens a redirection's file before it looks the program up.
pub(super) const TOPOLOGY_STUB_EDIT: &str = "echo edited by the topology stub>> agent-output.txt";

pub(super) struct TopologyStub {
    worker_script: String,
    // Concurrent workers must consume each scripted question at most once.
    questions_left: Mutex<usize>,
}

impl TopologyStub {
    pub(super) fn new(worker_script: &str, questions: usize) -> Self {
        Self {
            worker_script: worker_script.to_owned(),
            questions_left: Mutex::new(questions),
        }
    }
}

impl AgentAdapter for TopologyStub {
    fn id(&self) -> &'static str {
        TOPOLOGY_STUB
    }

    fn probe(&self, runner: &dyn crate::runner::Runner) -> Result<Caps, UpstrokeError> {
        let request = crate::agent::probe_request(
            TOPOLOGY_STUB,
            shell_spec("exit 0"),
            0,
            Duration::from_secs(60),
        )?;
        let output = runner.run_blocking(&request)?;
        if output.code != Some(0) {
            return Err(UpstrokeError::Agent {
                message: format!("the topology stub's probe exited {:?}", output.code),
            });
        }
        Ok(Caps {
            version: "0.0.0-topology-stub".to_owned(),
            json_output: true,
            session_resume: false,
            cost_reporting: true,
            read_only_mode: true,
            acp: false,
            model_list: false,
        })
    }

    fn build(&self, run: &TaskRun) -> Result<CommandSpec, UpstrokeError> {
        if run.profile.permissions == PermissionMode::ReadOnly {
            return Ok(shell_spec(&format!("echo {TOPOLOGY_STUB_REVIEW}")));
        }
        Ok(shell_spec(&self.worker_script))
    }

    fn parse(&self, out: &ProcessOutput) -> Result<Outcome, UpstrokeError> {
        // Only a worker that exited cleanly completed, as a real adapter reads
        // its end (`agent::claude`'s `parse_output`): a timeout is a timeout,
        // and any other end is an agent error whose stderr the attempt reports.
        // Read as `Completed`, a failed edit was reported as an empty diff.
        if out.timed_out || out.output_limited || out.code != Some(0) {
            return Ok(Outcome {
                status: if out.timed_out {
                    OutcomeStatus::Timeout
                } else {
                    OutcomeStatus::AgentError
                },
                diff: String::new(),
                detail: None,
                session_id: None,
                usage: None,
                cost_usd: Some(0.01),
                transcript_path: PathBuf::new(),
                duration: out.duration,
            });
        }
        let detail = if out.stdout.contains(TOPOLOGY_STUB_REVIEW) {
            TOPOLOGY_STUB_VERDICT
        } else if out.stdout.contains(TOPOLOGY_STUB_ASKS) {
            TOPOLOGY_STUB_QUESTION
        } else {
            let mut left = self
                .questions_left
                .lock()
                .map_err(|_| UpstrokeError::Agent {
                    message: "topology stub lock poisoned".to_owned(),
                })?;
            if *left > 0 {
                *left -= 1;
                TOPOLOGY_STUB_QUESTION
            } else {
                "done"
            }
        };
        Ok(Outcome {
            status: OutcomeStatus::Completed,
            diff: String::new(),
            detail: Some(detail.to_owned()),
            session_id: None,
            usage: None,
            cost_usd: Some(0.01),
            transcript_path: PathBuf::new(),
            duration: out.duration,
        })
    }
}

/// The stub, shareable across the coordinator's pipeline threads.
pub(super) struct SharedTopologyStubs(pub(super) std::sync::Arc<TopologyStub>);

impl AdapterSource for SharedTopologyStubs {
    fn get(&self, id: &str) -> Option<&dyn AgentAdapter> {
        (id == TOPOLOGY_STUB).then_some(&*self.0 as &dyn AgentAdapter)
    }

    fn shared(&self) -> Option<std::sync::Arc<dyn AdapterSource + Send + Sync>> {
        Some(std::sync::Arc::new(Self(std::sync::Arc::clone(&self.0))))
    }
}

/// The same stub behind a source that cannot be shared: the step loop.
pub(super) struct BorrowedTopologyStub<'a>(pub(super) &'a TopologyStub);

impl AdapterSource for BorrowedTopologyStub<'_> {
    fn get(&self, id: &str) -> Option<&dyn AgentAdapter> {
        (id == TOPOLOGY_STUB).then_some(self.0 as &dyn AgentAdapter)
    }
}

pub(super) fn assert_merged_on_the_integration_branch(repo: &Path, report: &RunReport) {
    let merged = git_in(
        repo,
        &[
            "show",
            &format!("refs/heads/{}:agent-output.txt", report.branch),
        ],
    );
    assert!(
        merged.contains("edited by the topology stub"),
        "the integration branch holds the stub's edit: {merged}"
    );
}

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
fn a_checkout_an_agent_refuses_while_its_start_waits_keeps_that_start_from_happening() {
    parallel_slots_and_announcements::run_a_checkout_an_agent_refuses_while_its_start_waits_keeps_that_start_from_happening();
}

#[test]
fn a_run_with_an_antigravity_worker_starts_nothing_where_its_settings_cannot_close_a_folder() {
    parallel_slots_and_announcements::run_a_run_with_an_antigravity_worker_starts_nothing_where_its_settings_cannot_close_a_folder();
}

#[test]
fn a_run_with_an_antigravity_agent_starts_nothing_if_its_base_commit_records_a_submodule() {
    parallel_slots_and_announcements::run_a_run_with_an_antigravity_agent_starts_nothing_if_its_base_commit_records_a_submodule();
}

#[test]
fn a_schema_3_run_with_an_antigravity_agent_starts_no_task_if_head_records_a_submodule() {
    parallel_slots_and_announcements::run_a_schema_3_run_with_an_antigravity_agent_starts_no_task_if_head_records_a_submodule();
}

#[test]
fn a_schema_4_resume_with_an_antigravity_agent_starts_nothing_if_its_base_commit_records_a_submodule()
 {
    parallel_slots_and_announcements::run_a_schema_4_resume_with_an_antigravity_agent_starts_nothing_if_its_base_commit_records_a_submodule();
}

#[test]
fn a_run_reports_the_version_warning_of_an_agent_that_only_reviews() {
    parallel_slots_and_announcements::run_a_run_reports_the_version_warning_of_an_agent_that_only_reviews();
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

#[cfg(unix)]
#[test]
fn a_schema_4_resume_whose_private_half_cannot_be_looked_at_is_an_io_error() {
    resume_refusals_and_proofs::run_a_schema_4_resume_whose_private_half_cannot_be_looked_at_is_an_io_error();
}

#[cfg(unix)]
#[test]
fn a_link_in_place_of_the_private_half_is_refused_however_the_recorded_path_ends() {
    resume_refusals_and_proofs::run_a_link_in_place_of_the_private_half_is_refused_however_the_recorded_path_ends();
}

#[test]
fn a_schema_4_command_that_ends_in_an_error_still_shows_its_warnings() {
    resume_refusals_and_proofs::run_a_schema_4_command_that_ends_in_an_error_still_shows_its_warnings();
}

#[test]
fn a_schema_4_resume_refuses_a_retitled_frozen_plan_by_its_digest_before_any_lock_or_write() {
    resume_refusals_and_proofs::run_a_schema_4_resume_refuses_a_retitled_frozen_plan_by_its_digest_before_any_lock_or_write();
}

#[test]
fn a_schema_4_resume_proves_its_owner_and_commit_records_before_it_writes_its_include() {
    resume_refusals_and_proofs::run_a_schema_4_resume_proves_its_owner_and_commit_records_before_it_writes_its_include();
}

#[test]
fn a_schema_4_resume_refuses_a_log_exchanged_after_its_first_reading() {
    resume_refusals_and_proofs::run_a_schema_4_resume_refuses_a_log_exchanged_after_its_first_reading();
}

#[cfg(unix)]
#[test]
fn a_schema_4_resume_does_not_look_into_an_execution_root_it_has_not_verified() {
    resume_refusals_and_proofs::run_a_schema_4_resume_does_not_look_into_an_execution_root_it_has_not_verified();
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
