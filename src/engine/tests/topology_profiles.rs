#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

#[cfg(test)]
mod credential_profiles;
#[cfg(test)]
mod integration_and_export;
#[cfg(test)]
mod private_roots;
#[cfg(test)]
mod resume_and_approvals;
#[cfg(test)]
mod reviewer_probes;
#[cfg(test)]
mod roster_upgrades;

fn assert_a_refused_creation_left_nothing(repo: &Path, said: &str) {
    assert_eq!(
        execution_roots_under(&private_root_for(repo)),
        Vec::<String>::new(),
        "the creator settled the root it claimed before it reclaimed either half: {said}"
    );
    assert_eq!(
        rundir::run_dir_names(repo),
        Vec::<String>::new(),
        "no run directory is left behind"
    );
    let private_runs = private_root_for(repo).join("runs");
    let mut committed_records = Vec::new();
    let mut stack = vec![private_runs.clone()];
    while let Some(dir) = stack.pop() {
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(error) if dir == private_runs && error.kind() == std::io::ErrorKind::NotFound => {
                continue;
            }
            Err(error) => panic!("list {}: {error}", dir.display()),
        };
        for entry in entries {
            let path = entry
                .unwrap_or_else(|error| panic!("read an entry of {}: {error}", dir.display()))
                .path();
            let is_dir = fs::metadata(&path)
                .unwrap_or_else(|error| panic!("stat {}: {error}", path.display()))
                .is_dir();
            if is_dir {
                stack.push(path);
            } else if path
                .file_name()
                .is_some_and(|name| name == "committed.json")
            {
                committed_records.push(path);
            }
        }
    }
    assert_eq!(
        committed_records,
        Vec::<PathBuf>::new(),
        "no private half carries a commit record"
    );
    assert_eq!(
        git_in(
            repo,
            &[
                "for-each-ref",
                "--format=%(refname)",
                "refs/heads/upstroke/"
            ]
        ),
        "",
        "no integration ref"
    );
}

/// The model the default bindings give the frontier tier (`catalog::example_binding`).
const FRONTIER_MODEL: &str = "claude-opus-5";

/// The mark a task's body carries to make its workers below the frontier end without an
/// edit, so that its ladder must escalate onto the frontier.
pub(super) const ESCALATES: &str = "UPSTROKE-ESCALATES";

/// A ladder from the mid tier onto the frontier for implementation tasks, an approval once the
/// run has reported half a cent of spend, and nobody at a terminal.
const SPEND_APPROVAL_CONFIG: &str = "[routing]\n\
     implement = { chain = [\"mid\", \"frontier\"], attempts_per = 1 }\n\n\
     [interaction]\nmode = \"never\"\nask_before = { frontier_escalation_over_usd = 0.005 }\n";

/// What [`ObservedStub`] was asked to build.
#[derive(Debug, Clone)]
pub(super) struct Built {
    model: String,
    pub(super) reviewer: bool,
    pub(super) prompt: String,
}

/// The topology stub, recording every worker and reviewer it is asked to build: the model, whether
/// it reviews, and the prompt it was handed. A worker below the frontier tier whose prompt
/// carries [`ESCALATES`] ends without an edit.
pub(super) struct ObservedStub {
    stub: TopologyStub,
    // Pipeline threads append one record per build. Tests read it after the TaskRun borrow ends.
    built: Mutex<Vec<Built>>,
}

impl ObservedStub {
    pub(super) fn new(questions: usize) -> Self {
        Self {
            stub: TopologyStub::new(TOPOLOGY_STUB_EDIT, questions),
            built: Mutex::new(Vec::new()),
        }
    }

    /// An owned snapshot lets tests compare runs without holding the lock across a resume.
    pub(super) fn built(&self) -> Vec<Built> {
        self.built
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// The model each worker ran on, in order.
    pub(super) fn workers(&self) -> Vec<String> {
        self.built()
            .into_iter()
            .filter(|built| !built.reviewer)
            .map(|built| built.model)
            .collect()
    }
}

impl AgentAdapter for ObservedStub {
    fn id(&self) -> &'static str {
        self.stub.id()
    }

    fn probe(&self, runner: &dyn crate::runner::Runner) -> Result<Caps, UpstrokeError> {
        self.stub.probe(runner)
    }

    fn build(&self, run: &TaskRun) -> Result<CommandSpec, UpstrokeError> {
        let reviewer = run.profile.permissions == PermissionMode::ReadOnly;
        self.built
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(Built {
                model: run.profile.model.clone(),
                reviewer,
                prompt: run.prompt.clone(),
            });
        if !reviewer && run.profile.model != FRONTIER_MODEL && run.prompt.contains(ESCALATES) {
            return Ok(shell_spec("exit 0"));
        }
        self.stub.build(run)
    }

    fn parse(&self, out: &ProcessOutput) -> Result<Outcome, UpstrokeError> {
        self.stub.parse(out)
    }
}

/// [`ObservedStub`], shareable across the coordinator's pipeline threads.
pub(super) struct SharedObserved(pub(super) std::sync::Arc<ObservedStub>);

impl AdapterSource for SharedObserved {
    fn get(&self, id: &str) -> Option<&dyn AgentAdapter> {
        (id == TOPOLOGY_STUB).then_some(&*self.0 as &dyn AgentAdapter)
    }

    fn shared(&self) -> Option<std::sync::Arc<dyn AdapterSource + Send + Sync>> {
        Some(std::sync::Arc::new(Self(std::sync::Arc::clone(&self.0))))
    }
}

/// [`ObservedStub`] behind a source that cannot be shared: the step loop.
pub(super) struct BorrowedObserved<'a>(pub(super) &'a ObservedStub);

impl AdapterSource for BorrowedObserved<'_> {
    fn get(&self, id: &str) -> Option<&dyn AgentAdapter> {
        (id == TOPOLOGY_STUB).then_some(self.0 as &dyn AgentAdapter)
    }
}

/// One task whose ladder escalates from the mid tier onto the frontier.
fn escalating_plan() -> String {
    format!("## One\n<!-- upstroke: id=t1 kind=implement depends= -->\n{ESCALATES}\n")
}

struct CountedStub {
    stub: TopologyStub,
    probes: std::sync::atomic::AtomicUsize,
    builds: std::sync::atomic::AtomicUsize,
}

impl CountedStub {
    fn new() -> Self {
        Self {
            stub: TopologyStub::new(TOPOLOGY_STUB_EDIT, 0),
            probes: std::sync::atomic::AtomicUsize::new(0),
            builds: std::sync::atomic::AtomicUsize::new(0),
        }
    }

    fn asked(&self) -> (usize, usize) {
        (
            self.probes.load(std::sync::atomic::Ordering::SeqCst),
            self.builds.load(std::sync::atomic::Ordering::SeqCst),
        )
    }
}

impl AgentAdapter for CountedStub {
    fn id(&self) -> &'static str {
        self.stub.id()
    }

    fn probe(&self, runner: &dyn crate::runner::Runner) -> Result<Caps, UpstrokeError> {
        self.probes
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.stub.probe(runner)
    }

    fn build(&self, run: &TaskRun) -> Result<CommandSpec, UpstrokeError> {
        self.builds
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.stub.build(run)
    }

    fn parse(&self, out: &ProcessOutput) -> Result<Outcome, UpstrokeError> {
        self.stub.parse(out)
    }
}

impl AdapterSource for CountedStub {
    fn get(&self, id: &str) -> Option<&dyn AgentAdapter> {
        (id == TOPOLOGY_STUB).then_some(self as &dyn AgentAdapter)
    }
}

const FRONTIER_IMPLEMENTS_CONFIG: &str =
    "[routing]\nimplement = { chain = [\"frontier\"], attempts_per = 1 }\n";

#[test]
fn a_fresh_run_records_the_case_policy_and_a_resume_never_changes_it() {
    resume_and_approvals::run_a_fresh_run_records_the_case_policy_and_a_resume_never_changes_it();
}

#[test]
fn a_configured_reviewer_whose_cli_is_absent_fails_creation_before_p5b_and_commits_nothing() {
    reviewer_probes::run_a_configured_reviewer_whose_cli_is_absent_fails_creation_before_p5b_and_commits_nothing();
}

#[test]
#[should_panic(expected = "list ")]
fn an_absent_alternative_reviewer_cli_refusal_check_fails_on_a_runs_it_cannot_list() {
    reviewer_probes::run_an_absent_alternative_reviewer_cli_refusal_check_fails_on_a_runs_it_cannot_list();
}

#[test]
fn the_profiled_pool_fixture_writes_a_profile_toml_reads_back() {
    credential_profiles::run_the_profiled_pool_fixture_writes_a_profile_toml_reads_back();
}

#[test]
fn a_fresh_schema_4_run_whose_pool_names_a_missing_profile_is_refused_before_anything_is_created() {
    credential_profiles::run_a_fresh_schema_4_run_whose_pool_names_a_missing_profile_is_refused_before_anything_is_created();
}

#[test]
fn a_fresh_schema_4_run_whose_pool_names_a_relative_profile_is_refused_before_anything_is_created()
{
    credential_profiles::run_a_fresh_schema_4_run_whose_pool_names_a_relative_profile_is_refused_before_anything_is_created();
}

#[test]
fn a_fresh_schema_4_run_whose_profile_an_oauth_token_would_override_is_refused_before_anything_is_created()
 {
    credential_profiles::run_a_fresh_schema_4_run_whose_profile_an_oauth_token_would_override_is_refused_before_anything_is_created();
}

#[cfg(unix)]
#[test]
fn a_roster_upgrade_preserves_sequential_review_identity_until_a_compatible_retry() {
    roster_upgrades::run_a_roster_upgrade_preserves_sequential_review_identity_until_a_compatible_retry();
}

#[cfg(unix)]
#[test]
fn unrelated_codex_unavailability_keeps_the_sequential_optional_alternative_fallback() {
    roster_upgrades::run_unrelated_codex_unavailability_keeps_the_sequential_optional_alternative_fallback();
}

#[cfg(unix)]
#[test]
fn schema_four_replays_its_codex_reviewer_after_roster_restoration() {
    roster_upgrades::run_schema_four_replays_its_codex_reviewer_after_roster_restoration();
}

#[test]
fn an_absent_alternative_reviewer_cli_refuses_creation_while_cross_family_is_unset() {
    reviewer_probes::run_an_absent_alternative_reviewer_cli_refuses_creation_while_cross_family_is_unset();
}

#[test]
fn an_absent_alternative_reviewer_cli_is_never_probed_once_cross_family_is_false() {
    reviewer_probes::run_an_absent_alternative_reviewer_cli_is_never_probed_once_cross_family_is_false();
}

#[test]
fn a_fresh_run_on_an_unborn_branch_is_refused_before_it_creates_anything_and_a_born_one_runs() {
    integration_and_export::run_a_fresh_run_on_an_unborn_branch_is_refused_before_it_creates_anything_and_a_born_one_runs();
}

#[cfg(unix)]
#[test]
fn a_schema_4_run_integrates_where_git_has_no_committer_identity() {
    integration_and_export::run_a_schema_4_run_integrates_where_git_has_no_committer_identity();
}

#[cfg(unix)]
#[test]
#[ignore = "subprocess helper"]
fn no_committer_identity_helper() {
    integration_and_export::run_no_committer_identity_helper();
}

#[cfg(unix)]
#[test]
fn a_schema_4_export_keeps_todays_rows_and_joins_a_repair_task_to_the_registry() {
    integration_and_export::run_a_schema_4_export_keeps_todays_rows_and_joins_a_repair_task_to_the_registry();
}

#[test]
fn a_schema_4_run_refuses_a_private_root_no_string_can_spell_before_any_state() {
    private_roots::run_a_schema_4_run_refuses_a_private_root_no_string_can_spell_before_any_state();
}

#[test]
fn a_private_root_named_with_the_replacement_character_is_recorded_exactly() {
    private_roots::run_a_private_root_named_with_the_replacement_character_is_recorded_exactly();
}

#[test]
fn a_schema_4_run_recorded_outside_todays_home_is_not_resumed() {
    private_roots::run_a_schema_4_run_recorded_outside_todays_home_is_not_resumed();
}

#[cfg(unix)]
#[test]
fn a_schema_4_run_goes_on_under_a_home_whose_private_folder_is_a_link() {
    private_roots::run_a_schema_4_run_goes_on_under_a_home_whose_private_folder_is_a_link();
}

#[cfg(unix)]
#[test]
#[ignore = "subprocess helper"]
fn linked_private_folder_child() {
    private_roots::run_linked_private_folder_child();
}

#[cfg(unix)]
#[test]
fn a_callers_own_adapters_go_on_with_a_parked_run_under_todays_home() {
    private_roots::run_a_callers_own_adapters_go_on_with_a_parked_run_under_todays_home();
}

#[cfg(unix)]
#[test]
#[ignore = "subprocess helper"]
fn own_adapters_resume_child() {
    private_roots::run_own_adapters_resume_child();
}

#[cfg(unix)]
#[test]
fn a_schema_4_resume_with_an_empty_home_does_not_read_the_checkouts_own_settings() {
    private_roots::run_a_schema_4_resume_with_an_empty_home_does_not_read_the_checkouts_own_settings();
}

#[cfg(unix)]
#[test]
#[ignore = "subprocess helper"]
fn empty_home_resume_child() {
    private_roots::run_empty_home_resume_child();
}

#[cfg(unix)]
#[test]
fn the_tree_snapshot_lists_by_the_platforms_own_names_and_types_and_notes_what_it_cannot_read() {
    private_roots::run_the_tree_snapshot_lists_by_the_platforms_own_names_and_types_and_notes_what_it_cannot_read();
}

#[cfg(unix)]
#[test]
fn a_schema_4_run_refuses_an_unspellable_default_private_root_before_it_creates_anything() {
    private_roots::run_a_schema_4_run_refuses_an_unspellable_default_private_root_before_it_creates_anything();
}

#[cfg(unix)]
#[test]
#[ignore = "subprocess helper"]
fn unspellable_default_root_child() {
    private_roots::run_unspellable_default_root_child();
}

#[cfg(unix)]
#[test]
fn the_default_root_check_judges_the_path_the_root_will_resolve_to() {
    private_roots::run_the_default_root_check_judges_the_path_the_root_will_resolve_to();
}

#[test]
fn an_amended_resume_never_goes_on_with_another_run() {
    private_roots::run_an_amended_resume_never_goes_on_with_another_run();
}

#[cfg(unix)]
#[test]
fn an_amended_resume_refuses_a_link_replacing_its_log() {
    private_roots::run_an_amended_resume_refuses_a_link_replacing_its_log();
}

#[cfg(unix)]
#[test]
fn a_schema_4_report_counts_every_integration_review_once() {
    integration_and_export::run_a_schema_4_report_counts_every_integration_review_once();
}

#[test]
fn a_schema_4_resume_runs_the_recorded_gates_and_names_how_todays_differ() {
    resume_and_approvals::run_a_schema_4_resume_runs_the_recorded_gates_and_names_how_todays_differ(
    );
}

#[test]
fn a_schema_4_frontier_escalation_over_the_threshold_waits_for_its_approval() {
    resume_and_approvals::run_a_schema_4_frontier_escalation_over_the_threshold_waits_for_its_approval();
}

#[test]
fn a_schema_4_declined_spend_approval_fails_the_task_before_the_frontier_runs() {
    resume_and_approvals::run_a_schema_4_declined_spend_approval_fails_the_task_before_the_frontier_runs();
}

#[test]
fn a_schema_4_spend_approval_parks_only_its_own_task() {
    resume_and_approvals::run_a_schema_4_spend_approval_parks_only_its_own_task();
}

#[test]
fn a_schema_4_frontier_escalation_under_the_threshold_runs_unasked() {
    resume_and_approvals::run_a_schema_4_frontier_escalation_under_the_threshold_runs_unasked();
}

#[test]
fn a_schema_4_answer_in_words_reaches_the_next_worker_and_its_reviewer() {
    resume_and_approvals::run_a_schema_4_answer_in_words_reaches_the_next_worker_and_its_reviewer();
}

#[test]
fn no_attempt_of_a_schema_4_run_or_its_resume_starts_on_a_paid_pool_listed_first() {
    credential_profiles::run_no_attempt_of_a_schema_4_run_or_its_resume_starts_on_a_paid_pool_listed_first();
}
