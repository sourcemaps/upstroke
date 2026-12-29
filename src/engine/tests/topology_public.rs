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
            models: None,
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

// ===========================================================================
// What a capture refuses, held in whole runs
// ===========================================================================
//
// A capture refuses, before its Git stages anything, a worktree whose index
// records a repository, one that holds a repository Git does not ignore, and
// one with a path it would stage under a clean or smudge filter the
// configuration names (`Workspace::capture_problem`). The runs below go
// through the public entry point with the topology stub, whose worker is a
// shell script run in its worktree. Where a worker leaves a filter, the
// filter's clean command is the planted program, which appends a line to a
// marker outside the worktree. Every worker ends by checking that the marker
// does not stand yet, so a line in it can only come from something the run
// started after the worker ended.

/// `text` as one POSIX shell word: in single quotes, with each single quote
/// in it written as `'\''`.
#[cfg(unix)]
fn shell_word(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

/// Shell lines that leave a repository at `dir` with one committed file,
/// `f.txt`, which holds `one`.
#[cfg(unix)]
fn a_repository_in(dir: &str) -> String {
    format!(
        "git init -q {dir}\n\
         printf 'one\\n' > {dir}/f.txt\n\
         git -C {dir} add f.txt\n\
         git -C {dir} -c user.name=worker -c user.email=worker@upstroke.local commit -q -m one\n"
    )
}

/// Shell lines that give the repository at `dir` an attributes file that puts
/// `f.txt` under a filter, set that filter's clean command to the planted
/// program in the repository's own configuration, and write `two` into
/// `f.txt`. The new content has the length of the old one, because Git sees a
/// change of size without reading the file, and then never runs the filter.
#[cfg(unix)]
fn the_planted_filter_in(dir: &str) -> String {
    format!(
        "printf 'f.txt filter=planted\\n' > {dir}/.gitattributes\n\
         git -C {dir} config filter.planted.clean \"$planted\"\n\
         printf 'two\\n' > {dir}/f.txt\n"
    )
}

/// The topology stub behind an adapter that reports in its probe that it
/// resumes sessions and answers a session id from every `parse`, so that a
/// retry after one of its attempts could keep that attempt's worktree.
#[cfg(unix)]
struct SessionKeepingStub(TopologyStub);

#[cfg(unix)]
impl AgentAdapter for SessionKeepingStub {
    fn id(&self) -> &'static str {
        self.0.id()
    }

    fn probe(&self, runner: &dyn crate::runner::Runner) -> Result<Caps, UpstrokeError> {
        Ok(Caps {
            session_resume: true,
            ..self.0.probe(runner)?
        })
    }

    fn build(&self, run: &TaskRun) -> Result<CommandSpec, UpstrokeError> {
        self.0.build(run)
    }

    fn parse(&self, out: &ProcessOutput) -> Result<Outcome, UpstrokeError> {
        Ok(Outcome {
            session_id: Some("topology-stub-session".to_owned()),
            ..self.0.parse(out)?
        })
    }
}

/// [`SessionKeepingStub`], shareable across the coordinator's pipeline threads.
#[cfg(unix)]
struct SessionKeepingStubs(std::sync::Arc<SessionKeepingStub>);

#[cfg(unix)]
impl AdapterSource for SessionKeepingStubs {
    fn get(&self, id: &str) -> Option<&dyn AgentAdapter> {
        (id == TOPOLOGY_STUB).then_some(&*self.0 as &dyn AgentAdapter)
    }

    fn shared(&self) -> Option<std::sync::Arc<dyn AdapterSource + Send + Sync>> {
        Some(std::sync::Arc::new(Self(std::sync::Arc::clone(&self.0))))
    }
}

/// What one run of [`run_one_task`] left, read once nothing held the run.
#[cfg(unix)]
struct OneTaskRun {
    tree: ScratchTree,
    repo: PathBuf,
    report: Result<RunReport, UpstrokeError>,
    events: Vec<serde_json::Value>,
    /// The marker's text, `None` when no marker stands.
    planted: Option<String>,
    /// Whether the gate marker stands.
    gated: bool,
}

#[cfg(unix)]
impl OneTaskRun {
    /// The directory outside the worktree that `"$outside"` names.
    fn outside(&self) -> PathBuf {
        self.tree.path().join("outside")
    }
}

/// Runs one task through the public entry point, held to `attempts` attempts
/// on its one rung, without review, and with one gate that appends a line to
/// a gate marker outside the worktree and succeeds. `prepare` gets the
/// repository before it is seeded. The worker runs `worker` under `set -e`,
/// then writes `TOO EARLY` into the marker if the marker already stands, and
/// exits `exit`. The script starts by setting `marker`, `outside` and
/// `planted`, each to one shell word: the marker's path, the path of a
/// directory, both outside the worktree, and the planted program, a clean
/// filter's command that appends a line to the marker and then copies its
/// input to its output. The worker names them `"$marker"`, `"$outside"` and
/// `"$planted"`. With `keeps_sessions` the stub is behind
/// [`SessionKeepingStub`].
#[cfg(unix)]
fn run_one_task(
    tag: &str,
    attempts: u32,
    prepare: impl FnOnce(&Path),
    worker: &str,
    exit: i32,
    keeps_sessions: bool,
) -> OneTaskRun {
    let text = |path: &Path| -> String {
        path.to_str()
            .unwrap_or_else(|| panic!("the path is no UTF-8: {}", path.display()))
            .to_owned()
    };
    let (tree, repo) = temp_engine_repo(tag);
    let marker = tree.path().join("planted-marker");
    let gate_marker = tree.path().join("gate-marker");
    let outside = tree.path().join("outside");
    fs_create_dir(&outside).expect("a directory outside the worktree");
    prepare(&repo);
    let gate = toml::Value::String(format!(
        "echo the gate ran >> {}",
        shell_word(&text(&gate_marker))
    ));
    seed(
        &repo,
        "## Implement the widget\n<!-- upstroke: id=t1 kind=implement depends= -->\nMake it.\n",
        Some(&format!(
            "[routing]\nimplement = {{ chain = [\"small\"], attempts_per = {attempts} }}\n\
             review = {{ enabled = false }}\n\n\
             [[gates]]\nname = \"gate-marker\"\ncmd = {gate}\n"
        )),
    );
    let planted = format!(
        "echo the planted program ran >> {}; cat",
        shell_word(&text(&marker))
    );
    let script = format!(
        "marker={}\noutside={}\nplanted={}\n\
         set -e\n{worker}\nif [ -e \"$marker\" ]; then echo TOO EARLY >> \"$marker\"; fi\n\
         exit {exit}\n",
        shell_word(&text(&marker)),
        shell_word(&text(&outside)),
        shell_word(&planted),
    );
    let stub = TopologyStub::new(&script, 0);
    let opts = topology_options(&repo);
    let report = if keeps_sessions {
        run_with(
            &opts,
            &SessionKeepingStubs(std::sync::Arc::new(SessionKeepingStub(stub))),
        )
    } else {
        run_with(&opts, &SharedTopologyStubs(std::sync::Arc::new(stub)))
    };
    let events = match rundir::run_dir_names(&repo).as_slice() {
        [run_id] => {
            until_released(&repo, run_id);
            log_events(&repo, run_id)
        }
        _ => Vec::new(),
    };
    let planted = match fs::read_to_string(&marker) {
        Ok(text) => Some(text),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => panic!("reading the marker {}: {error}", marker.display()),
    };
    let gated = gate_marker.try_exists().unwrap_or_else(|error| {
        panic!(
            "asking whether the gate marker {} stands: {error}",
            gate_marker.display()
        )
    });
    OneTaskRun {
        planted,
        gated,
        tree,
        repo,
        report,
        events,
    }
}

#[cfg(unix)]
fn events_named<'a>(events: &'a [serde_json::Value], kind: &str) -> Vec<&'a serde_json::Value> {
    events
        .iter()
        .filter(|event| event["event"] == kind)
        .collect()
}

/// A worker that leaves a repository in its worktree, with a filter in that
/// repository's own configuration and a gitmodules file that tells Git to
/// ignore it, parks its task on its one attempt. The capture refused the
/// worktree before its Git staged anything, so nothing the run started ran the
/// filter; the attempt is recorded with its cost, and no gate ran for it.
#[cfg(unix)]
#[test]
fn a_schema_4_run_parks_a_worker_that_leaves_a_repository_and_starts_nothing_in_it() {
    let run = run_one_task(
        "capture-leaves-repo",
        1,
        |_| {},
        &format!(
            "{}{}printf '[submodule \"sub\"]\\n\\tpath = sub\\n\\turl = ./sub\\n\\tignore = all\\n' \
             > .gitmodules\n",
            a_repository_in("sub"),
            the_planted_filter_in("sub"),
        ),
        0,
        false,
    );
    assert!(
        run.planted.is_none(),
        "nothing the run started ran the planted program: {:?}",
        run.planted
    );
    let report = run.report.as_ref().expect("the run ended Ok");
    assert_eq!(report.outcome(), RunOutcome::Parked, "{report:#?}");
    let [asked] = report.questions.as_slice() else {
        panic!("one question was raised: {report:#?}");
    };
    let context = &asked.question.context;
    let reason = context
        .find(
            "`sub` is a Git repository inside the worktree, and Upstroke's Git does not look \
             inside one.",
        )
        .unwrap_or_else(|| panic!("the question names `sub` and why it refused: {context}"));
    let advice = context
        .find("or Upstroke refused the worktree the attempt left")
        .unwrap_or_else(|| panic!("the question's advice names a refused worktree: {context}"));
    assert!(
        advice < reason,
        "the advice stands above the reason: {context}"
    );
    assert_eq!(
        events_named(&run.events, "attempt_started").len(),
        1,
        "one attempt started: {:#?}",
        run.events
    );
    let finished = events_named(&run.events, "attempt_finished");
    let [finished] = finished.as_slice() else {
        panic!("one attempt finished: {:#?}", run.events);
    };
    let record = &finished["data"]["record"];
    assert_eq!(record["cost_usd"].as_f64(), Some(0.01), "{record}");
    assert_eq!(record["failure"]["kind"], "review_input_opaque", "{record}");
    assert!(!run.gated, "no gate ran for the refused attempt");
}

/// A worker that leaves a repository Git cannot open parks its task: the
/// listing that would name the repository fails, and that failure is a
/// refusal, never an error that ends the run. Because the cause can be the
/// machine's, the question speaks of Git, memory and the disk before it says
/// what to tell the next worker.
#[cfg(unix)]
#[test]
fn a_schema_4_run_parks_a_worker_that_leaves_a_repository_git_cannot_open() {
    let run = run_one_task(
        "capture-leaves-shut-repo",
        1,
        |_| {},
        &format!("{}: > sub/.git/commondir\n", a_repository_in("sub")),
        0,
        false,
    );
    let report = run.report.as_ref().expect("the run ended Ok");
    assert_eq!(report.outcome(), RunOutcome::Parked, "{report:#?}");
    let [asked] = report.questions.as_slice() else {
        panic!("one question was raised: {report:#?}");
    };
    let context = &asked.question.context;
    let (_, reason) = context
        .split_once("Git cannot list the files the worktree holds (")
        .unwrap_or_else(|| panic!("the question says what failed: {context}"));
    let (said, advice) = reason
        .split_once("), so ")
        .unwrap_or_else(|| panic!("the question gives Git's own words: {context}"));
    assert!(said.contains("sub/.git/commondir"), "{context}");
    assert!(
        advice.starts_with(
            "Upstroke cannot tell whether a Git repository stands there and stages nothing \
             further. Check Git, memory and the disk first. If those are sound, say in your \
             answer that the worker must leave a worktree Git can list",
        ),
        "{context}"
    );
    let finished = events_named(&run.events, "attempt_finished");
    let [finished] = finished.as_slice() else {
        panic!("one attempt finished: {:#?}", run.events);
    };
    let record = &finished["data"]["record"];
    assert_eq!(record["failure"]["kind"], "review_input_opaque", "{record}");
    assert!(!run.gated, "no gate ran for the refused attempt");
}

/// After a capture refused a worktree, the retry starts in a fresh worktree,
/// even under an adapter that resumes sessions and answered one: the second
/// worker does not find the repository the first one left. Each attempt keeps
/// the failure its worker's own exit gave it.
#[cfg(unix)]
#[test]
fn a_schema_4_retry_after_a_refused_capture_starts_in_a_fresh_worktree() {
    let run = run_one_task(
        "capture-refused-retry",
        2,
        |_| {},
        &format!(
            "if mkdir \"$outside/first\" 2>/dev/null; then\n\
             {}\
             echo left > \"$outside/first/left-sub\"\n\
             elif [ -d sub ]; then\n\
             {}\
             echo 'sub was there' > \"$outside/second\"\n\
             else\n\
             echo 'sub was not there' > \"$outside/second\"\n\
             fi\n",
            a_repository_in("sub"),
            the_planted_filter_in("sub"),
        ),
        3,
        true,
    );
    assert!(
        run.planted.is_none(),
        "nothing the run started ran the planted program: {:?}",
        run.planted
    );
    assert!(
        run.outside().join("first").join("left-sub").exists(),
        "the premise: the first worker left the repository"
    );
    let second =
        fs::read_to_string(run.outside().join("second")).expect("the second worker's finding");
    assert_eq!(
        second, "sub was not there\n",
        "the retry's worktree is fresh"
    );
    let finished = events_named(&run.events, "attempt_finished");
    assert_eq!(
        finished.len(),
        2,
        "two attempts finished: {:#?}",
        run.events
    );
    for event in finished {
        assert_eq!(
            event["data"]["record"]["failure"]["kind"], "agent_error",
            "each attempt keeps its worker's own failure: {event}"
        );
    }
}

/// A worker that puts files under a filter the repository's configuration
/// defines, and rewrites the tracked script that filter runs, parks its task:
/// nothing the run started ran the filter, and the question names it.
#[cfg(unix)]
#[test]
fn a_schema_4_run_never_runs_a_users_filter_from_a_workers_files() {
    let run = run_one_task(
        "capture-users-filter",
        1,
        |repo| {
            fs_create_dir(repo.join("tools")).expect("the tools directory");
            fs_write(repo.join("tools").join("clean.sh"), "cat\n").expect("the tracked script");
            git_in(repo, &["config", "filter.tidy.clean", "sh tools/clean.sh"]);
        },
        "printf '*.md filter=tidy\\n' > .gitattributes\n\
         printf 'notes\\n' > notes.md\n\
         printf '%s\\n' \"$planted\" > tools/clean.sh\n",
        0,
        false,
    );
    assert!(
        run.planted.is_none(),
        "nothing the run started ran the filter: {:?}",
        run.planted
    );
    let report = run.report.as_ref().expect("the run ended Ok");
    assert_eq!(report.outcome(), RunOutcome::Parked, "{report:#?}");
    let [asked] = report.questions.as_slice() else {
        panic!("one question: {report:#?}");
    };
    let context = &asked.question.context;
    assert!(
        context.contains("working-tree path `")
            && context.contains(
                "` uses clean/smudge filter `tidy`; refusing before git add can execute \
                 configured filter code"
            ),
        "the question names the filter: {context}"
    );
}

/// A worker that deletes the attributes file that keeps a folder's files from
/// every filter, writes one at the root that puts them under a filter the
/// repository's configuration defines, edits a file there without changing
/// its length, and rewrites the tracked script that filter runs, parks its
/// task: nothing the run started ran the filter, and the question names the
/// path and the filter.
#[cfg(unix)]
#[test]
fn a_schema_4_run_parks_a_task_whose_file_a_filter_newly_covers() {
    let run = run_one_task(
        "capture-newly-filtered",
        1,
        |repo| {
            fs_create_dir(repo.join("docs")).expect("the docs directory");
            fs_write(repo.join("docs").join(".gitattributes"), "* -filter\n")
                .expect("the docs attributes file");
            fs_write(repo.join("docs").join("a"), "one\n").expect("the tracked file");
            fs_create_dir(repo.join("tools")).expect("the tools directory");
            fs_write(repo.join("tools").join("clean.sh"), "cat\n").expect("the tracked script");
            git_in(repo, &["config", "filter.tidy.clean", "sh tools/clean.sh"]);
        },
        "rm docs/.gitattributes\n\
         printf 'docs/* filter=tidy\\n' > .gitattributes\n\
         printf 'two\\n' > docs/a\n\
         printf '%s\\n' \"$planted\" > tools/clean.sh\n",
        0,
        false,
    );
    assert!(
        run.planted.is_none(),
        "nothing the run started ran the filter: {:?}",
        run.planted
    );
    let report = run.report.as_ref().expect("the run ended Ok");
    assert_eq!(report.outcome(), RunOutcome::Parked, "{report:#?}");
    let [asked] = report.questions.as_slice() else {
        panic!("one question: {report:#?}");
    };
    let context = &asked.question.context;
    assert!(
        context.contains("working-tree path `docs/a` uses clean/smudge filter `tidy`; refusing")
            && context.contains("can execute configured filter code"),
        "the question names the path and the filter: {context}"
    );
}

/// A worker that deletes the rule that would put its new file under a filter
/// nobody configured finishes its task: Git has no program for that filter, and
/// the captured tree no longer names it.
#[cfg(unix)]
#[test]
fn a_schema_4_run_merges_a_new_file_whose_unconfigured_rule_it_deletes() {
    let run = run_one_task(
        "capture-deleted-rule",
        1,
        |repo| {
            fs_write(repo.join(".gitattributes"), "new.asset filter=retired\n")
                .expect("the attributes file");
        },
        "rm .gitattributes\nprintf 'new\\n' > new.asset\n",
        0,
        false,
    );
    assert!(run.gated, "the gate ran and wrote its marker");
    let report = run.report.as_ref().expect("the run ended Ok");
    assert_eq!(report.outcome(), RunOutcome::Complete, "{report:#?}");
    let branch = format!("refs/heads/{}", report.branch);
    let merged = git_in(&run.repo, &["ls-tree", "-r", "--name-only", &branch]);
    assert!(
        merged.lines().any(|path| path == "new.asset")
            && !merged.lines().any(|path| path == ".gitattributes"),
        "{merged}"
    );
}

/// A base that records a submodule parks every task: whether the worker puts
/// a repository in its directory, or the submodule is ignored by the base's
/// gitmodules file or by the worker's, and its directory is gone. The
/// integration branch still records the submodule.
#[cfg(unix)]
#[test]
fn a_schema_4_run_parks_every_task_of_a_repository_with_a_submodule() {
    let rows = [
        (
            "a repository in the submodule's directory",
            false,
            format!(
                "{}{}",
                a_repository_in("vendor"),
                the_planted_filter_in("vendor")
            ),
        ),
        (
            "the base's gitmodules file ignores the submodule",
            true,
            format!("rmdir vendor\n{TOPOLOGY_STUB_EDIT}\n"),
        ),
        (
            "the worker's gitmodules file ignores the submodule",
            false,
            format!(
                "git config -f .gitmodules submodule.vendor.ignore all\nrmdir vendor\n\
                 {TOPOLOGY_STUB_EDIT}\n"
            ),
        ),
    ];
    for (row, ignored, worker) in rows {
        let run = run_one_task(
            "capture-submodule",
            1,
            |repo| {
                let head = git_in(repo, &["rev-parse", "HEAD"]).trim().to_owned();
                git_in(
                    repo,
                    &[
                        "update-index",
                        "--add",
                        "--cacheinfo",
                        &format!("160000,{head},vendor"),
                    ],
                );
                fs_create_dir(repo.join("vendor")).expect("the submodule's empty directory");
                fs_write(
                    repo.join(".gitmodules"),
                    format!(
                        "[submodule \"vendor\"]\n\tpath = vendor\n\turl = ./vendor\n{}",
                        if ignored { "\tignore = all\n" } else { "" }
                    ),
                )
                .expect("the gitmodules file");
            },
            &worker,
            0,
            false,
        );
        assert!(
            run.planted.is_none(),
            "{row}: nothing the run started ran the planted program: {:?}",
            run.planted
        );
        let report = run
            .report
            .as_ref()
            .unwrap_or_else(|error| panic!("{row}: the run ended Ok: {error}"));
        assert_eq!(report.outcome(), RunOutcome::Parked, "{row}: {report:#?}");
        let [asked] = report.questions.as_slice() else {
            panic!("{row}: one question: {report:#?}");
        };
        assert!(
            asked
                .question
                .context
                .contains("`vendor` is recorded as a Git repository of its own (a submodule)."),
            "{row}: {}",
            asked.question.context
        );
        let recorded = git_in(
            &run.repo,
            &[
                "ls-tree",
                &format!("refs/heads/{}", report.branch),
                "vendor",
            ],
        );
        assert!(
            recorded.starts_with("160000 commit "),
            "{row}: the integration branch still records vendor: {recorded}"
        );
    }
}

/// Of two independent tasks, the one whose worker leaves a repository without
/// a commit parks, with its attempt's cost recorded, and the other is merged.
/// A resume of the run starts no further attempt.
#[cfg(unix)]
#[test]
fn a_repository_without_a_commit_parks_its_task_and_lets_the_other_finish() {
    for (row, tracked, leave) in [
        ("an untracked repository", false, "git init -q sub\n"),
        (
            "a repository in a tracked file's place",
            true,
            "rm sub\ngit init -q sub\n",
        ),
    ] {
        let (tree, repo) = temp_engine_repo("capture-no-commit");
        if tracked {
            fs_write(repo.join("sub"), "a tracked file\n").expect("the tracked file");
        }
        seed(
            &repo,
            TWO_INDEPENDENT_TASKS,
            Some("[engine]\nmax_parallel = 2\n\n[routing]\nreview = { enabled = false }\n"),
        );
        let first = tree.path().join("first");
        let source = SharedTopologyStubs(std::sync::Arc::new(TopologyStub::new(
            &format!(
                "set -e\nif mkdir {} 2>/dev/null; then\n{TOPOLOGY_STUB_EDIT}\n{leave}else\n\
                 {TOPOLOGY_STUB_EDIT}\nfi\n",
                shell_word(
                    first
                        .to_str()
                        .unwrap_or_else(|| panic!("the path is no UTF-8: {}", first.display()))
                )
            ),
            0,
        )));
        let report = run_with(&topology_options(&repo), &source)
            .unwrap_or_else(|error| panic!("{row}: the run ended Ok: {error}"));
        let with = |merged: bool| -> Vec<&TaskReport> {
            report
                .tasks
                .iter()
                .filter(|task| {
                    if merged {
                        matches!(task.status, TaskRunStatus::Committed { .. })
                    } else {
                        matches!(task.status, TaskRunStatus::Parked { .. })
                    }
                })
                .collect()
        };
        let (parked, merged) = (with(false), with(true));
        let ([parked], [_]) = (parked.as_slice(), merged.as_slice()) else {
            panic!("{row}: one task parked and the other merged: {report:#?}");
        };
        let [record] = parked.attempts.as_slice() else {
            panic!("{row}: the parked task's one attempt: {parked:#?}");
        };
        assert_eq!(record.cost_usd, Some(0.01), "{row}: {record:#?}");
        assert_merged_on_the_integration_branch(&repo, &report);

        until_released(&repo, &report.run_id);
        let mut resume = resume_options(&repo, &report.run_id);
        resume.private_root = None;
        resume_with(&resume, &source)
            .unwrap_or_else(|error| panic!("{row}: the resume ended Ok: {error}"));
        until_released(&repo, &report.run_id);
        assert_eq!(
            event_kinds(&repo, &report.run_id)
                .iter()
                .filter(|kind| *kind == "attempt_started")
                .count(),
            2,
            "{row}: the resume started no further attempt"
        );
    }
}

/// A repository Git ignores, and a Git directory put in a directory whose
/// files are tracked, are no refusal: the run completes and its gate runs, the
/// merged tree holds the worker's edit and records no repository, and nothing
/// the run started ran the filter either repository's configuration names.
#[cfg(unix)]
#[test]
fn an_ignored_repository_and_a_git_directory_among_tracked_files_are_captured() {
    let rows = [
        (
            "an ignored repository",
            false,
            format!(
                "{}{}printf 'sub/\\n' > .gitignore\n",
                a_repository_in("sub"),
                the_planted_filter_in("sub")
            ),
            ".gitignore",
            "sub/\n",
        ),
        (
            "a Git directory among tracked files",
            true,
            "git -C lib init -q\n\
             git -C lib add -A\n\
             git -C lib -c user.name=worker -c user.email=worker@upstroke.local commit -q \
             -m files\n\
             git -C lib config filter.planted.clean \"$planted\"\n\
             printf '* filter=planted\\n' > lib/.git/info/attributes\n\
             printf 'two\\n' > lib/f.txt\n"
                .to_owned(),
            "lib/f.txt",
            "two\n",
        ),
    ];
    for (row, tracked_directory, worker, edited, contents) in rows {
        let run = run_one_task(
            "capture-passes",
            1,
            |repo| {
                if tracked_directory {
                    fs_create_dir(repo.join("lib")).expect("a directory with tracked files");
                    fs_write(repo.join("lib").join("f.txt"), "one\n").expect("a tracked file");
                    fs_write(repo.join("lib").join("kept.txt"), "kept\n").expect("a tracked file");
                }
            },
            &worker,
            0,
            false,
        );
        assert!(
            run.planted.is_none(),
            "{row}: nothing the run started ran the planted program: {:?}",
            run.planted
        );
        assert!(run.gated, "{row}: the gate ran and wrote its marker");
        let report = run
            .report
            .as_ref()
            .unwrap_or_else(|error| panic!("{row}: the run ended Ok: {error}"));
        assert_eq!(report.outcome(), RunOutcome::Complete, "{row}: {report:#?}");
        let branch = format!("refs/heads/{}", report.branch);
        assert_eq!(
            git_in(&run.repo, &["show", &format!("{branch}:{edited}")]),
            contents,
            "{row}: the merged tree holds the worker's edit"
        );
        let merged = git_in(&run.repo, &["ls-tree", "-r", &branch]);
        assert!(
            !merged.lines().any(|entry| entry.starts_with("160000 ")),
            "{row}: the merged tree records no repository: {merged}"
        );
    }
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
