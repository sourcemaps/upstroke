#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

#[cfg(test)]
mod checkout_and_lease;
#[cfg(test)]
mod common_dir_resume;
#[cfg(test)]
mod projections_and_budgets;
#[cfg(test)]
mod question_prefixes;
#[cfg(test)]
mod resume_ceilings;
#[cfg(test)]
mod retained_husks;
#[cfg(test)]
mod status_and_questions;
#[cfg(test)]
mod unread_log_resume;

#[derive(Debug, Clone, Copy)]
enum ExclusionState {
    Absent,
    Changed,
}

/// Leaves the checkout's run exclusion absent — `.upstroke` itself gone when nothing else is in
/// it — or holding bytes that exclude nothing, so that making it is visible in every path and
/// byte it touches.
fn put_exclusion(repo: &Path, state: ExclusionState) {
    let namespace = repo.join(".upstroke");
    let exclusion = namespace.join(".gitignore");
    match state {
        ExclusionState::Absent => {
            if exclusion.exists() {
                fs_remove_file(&exclusion).expect("the exclusion, removed");
            }
            if namespace.exists()
                && fs::read_dir(&namespace)
                    .expect("the namespace")
                    .next()
                    .is_none()
            {
                fs_remove_dir(&namespace).expect("the empty namespace, removed");
            }
        }
        ExclusionState::Changed => {
            fs_create_dir_all(&namespace).expect("the namespace");
            fs_write(&exclusion, "# excludes nothing\n").expect("an exclusion of other bytes");
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub(super) enum IncludeState {
    Absent,
    Changed,
}

/// Leaves `root`'s include absent — its whole `git` directory gone — or holding other bytes in
/// a directory a writer would tighten, so that publishing it is visible in every path, byte and
/// mode it touches.
pub(super) fn put_include(root: &Path, state: IncludeState) {
    let directory = root.join("git");
    match state {
        IncludeState::Absent => {
            if directory.exists() {
                fs_remove_dir_all(&directory).expect("the include's directory, removed");
            }
        }
        IncludeState::Changed => {
            fs_create_dir_all(&directory).expect("the include's directory");
            fs_write(
                directory.join("recorded-objects.gitconfig"),
                "[core]\n\tuseReplaceRefs = true\n",
            )
            .expect("an include holding other bytes");
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt as _;
                fs_set_permissions(&directory, fs::Permissions::from_mode(0o755))
                    .expect("a directory the include's writer would tighten");
            }
        }
    }
}

/// What one path under a private root is: its kind, its permission bits and its bytes or target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum PrivateEntry {
    Directory { mode: u32 },
    File { mode: u32, bytes: Vec<u8> },
    Link { target: PathBuf },
}

pub(super) fn snapshot_under(
    top: &Path,
    outside_git: bool,
    case: &str,
) -> std::collections::BTreeMap<PathBuf, PrivateEntry> {
    fn mode(metadata: &fs::Metadata) -> u32 {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            metadata.permissions().mode()
        }
        #[cfg(not(unix))]
        {
            u32::from(metadata.permissions().readonly())
        }
    }
    let at = if case.is_empty() {
        String::new()
    } else {
        format!("{case}: ")
    };
    let failed = |what: &str, path: &Path, error: &std::io::Error| {
        format!(
            "{at}the snapshot of {}: {what} {}: {error}",
            top.display(),
            path.display()
        )
    };
    let mut entries = std::collections::BTreeMap::new();
    let first = fs::symlink_metadata(top)
        .unwrap_or_else(|error| panic!("{}", failed("the metadata of", top, &error)));
    entries.insert(
        PathBuf::new(),
        PrivateEntry::Directory { mode: mode(&first) },
    );
    let mut pending = vec![top.to_path_buf()];
    while let Some(directory) = pending.pop() {
        let listed = fs::read_dir(&directory)
            .unwrap_or_else(|error| panic!("{}", failed("listing", &directory, &error)));
        for entry in listed {
            let path = entry
                .unwrap_or_else(|error| panic!("{}", failed("an entry of", &directory, &error)))
                .path();
            let relative = path
                .strip_prefix(top)
                .expect("under the snapshot's top")
                .to_path_buf();
            if outside_git && relative == Path::new(".git") {
                continue;
            }
            let metadata = fs::symlink_metadata(&path)
                .unwrap_or_else(|error| panic!("{}", failed("the metadata of", &path, &error)));
            let found = if metadata.file_type().is_symlink() {
                PrivateEntry::Link {
                    target: fs::read_link(&path).unwrap_or_else(|error| {
                        panic!("{}", failed("the target of", &path, &error))
                    }),
                }
            } else if metadata.is_dir() {
                pending.push(path);
                PrivateEntry::Directory {
                    mode: mode(&metadata),
                }
            } else {
                PrivateEntry::File {
                    mode: mode(&metadata),
                    bytes: fs::read(&path)
                        .unwrap_or_else(|error| panic!("{}", failed("reading", &path, &error))),
                }
            };
            entries.insert(relative, found);
        }
    }
    entries
}

/// The paths whose entry differs between two snapshots, each with how, and never its bytes.
pub(super) fn moved_entries(
    before: &std::collections::BTreeMap<PathBuf, PrivateEntry>,
    after: &std::collections::BTreeMap<PathBuf, PrivateEntry>,
) -> Vec<String> {
    let mut moved = Vec::new();
    for (path, entry) in after {
        match before.get(path) {
            None => moved.push(format!("created {}", path.display())),
            Some(earlier) if earlier != entry => moved.push(format!("changed {}", path.display())),
            Some(_) => {}
        }
    }
    for path in before.keys().filter(|path| !after.contains_key(*path)) {
        moved.push(format!("removed {}", path.display()));
    }
    moved
}

pub(super) fn every_ref(repo: &Path) -> String {
    git_in(repo, &["for-each-ref", "--format=%(refname) %(objectname)"])
}

/// Everything persistent in the checkout but its Git directory, the checkout itself included,
/// by path relative to it: the operator's files and the engine's `.upstroke` namespace, its
/// exclusion and every run's public half with its log. [`private_snapshot`]'s walk, without
/// `.git`, whose refs [`every_ref`] reads and whose lease file belongs to the lease's holder.
fn public_snapshot(repo: &Path) -> std::collections::BTreeMap<PathBuf, PrivateEntry> {
    snapshot_under(repo, true, "")
}

fn public_snapshot_in(
    repo: &Path,
    case: &str,
) -> std::collections::BTreeMap<PathBuf, PrivateEntry> {
    snapshot_under(repo, true, case)
}

/// With nothing holding the lease, `command` is admitted and makes the run exclusion and the
/// include from their absent states: the exclusion's fixed `*`, the include's fixed bytes, and
/// on Unix the include's directory at `0700`.
fn assert_admitted_and_published(
    repo: &Path,
    command: impl Fn() -> Result<RunReport, UpstrokeError>,
) -> RunReport {
    let home = private_root_for(repo);
    put_exclusion(repo, ExclusionState::Absent);
    put_include(&home, IncludeState::Absent);
    let report = command().expect("with the lease free the command is admitted");
    until_released(repo, &report.run_id);
    assert_eq!(
        fs::read(repo.join(".upstroke").join(".gitignore")).expect("the run exclusion"),
        b"*\n",
        "the admitted command made the run exclusion"
    );
    assert_eq!(
        fs::read(include_for(repo)).expect("the include"),
        crate::runner::host::RECORDED_OBJECTS_INCLUDE,
        "the admitted command published the include"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = fs::metadata(home.join("git"))
            .expect("the include's directory")
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o700, "{mode:o}");
    }
    report
}

fn with_initial_read_failing<T>(log: &Path, call: impl FnOnce() -> T) -> (T, usize) {
    let fault = crate::engine::topology::entry::initial_log_read_fault::arm(log);
    let result = call();
    (result, fault.hits())
}

fn assert_the_initial_read_refused(refused: Option<UpstrokeError>, log: &Path, case: &str) {
    match refused {
        Some(UpstrokeError::Io { path, source }) => {
            assert_eq!(path, log, "{case}: the refusal names another path");
            assert_eq!(
                source.to_string(),
                crate::engine::topology::entry::initial_log_read_fault::INJECTED,
                "{case}: the refusal is not the failed read's own"
            );
        }
        other => panic!("{case}: not the failed initial read's own refusal: {other:?}"),
    }
}

#[test]
fn a_schema_4_status_reads_the_committed_prefix_and_leaves_the_log_as_it_found_it() {
    status_and_questions::a_schema_4_status_reads_the_committed_prefix_and_leaves_the_log_as_it_found_it();
}

#[test]
fn a_schema_4_follow_prints_one_line_per_event_and_no_raw_control_whatever_the_plan_or_the_record_holds()
 {
    status_and_questions::a_schema_4_follow_prints_one_line_per_event_and_no_raw_control_whatever_the_plan_or_the_record_holds();
}

#[test]
fn a_fresh_schema_4_run_refuses_a_staged_an_unstaged_or_an_untracked_change_before_any_worker_or_log()
 {
    checkout_and_lease::a_fresh_schema_4_run_refuses_a_staged_an_unstaged_or_an_untracked_change_before_any_worker_or_log();
}

#[test]
fn a_schema_4_status_prints_the_ledger_run_reports_for_a_completed_and_an_interrupted_run() {
    status_and_questions::a_schema_4_status_prints_the_ledger_run_reports_for_a_completed_and_an_interrupted_run();
}

#[cfg(unix)]
#[test]
fn a_schema_4_status_prints_the_integration_review_spend_run_reports_and_its_floor_once_cut_off() {
    status_and_questions::a_schema_4_status_prints_the_integration_review_spend_run_reports_and_its_floor_once_cut_off();
}

#[cfg(unix)]
#[test]
fn a_wide_run_stopped_at_its_budget_warns_once_that_started_work_can_add_to_its_total() {
    status_and_questions::a_wide_run_stopped_at_its_budget_warns_once_that_started_work_can_add_to_its_total();
}

#[test]
fn a_completed_schema_4_run_leaves_no_generated_file_for_an_ordinary_git_add_to_take() {
    checkout_and_lease::a_completed_schema_4_run_leaves_no_generated_file_for_an_ordinary_git_add_to_take();
}

#[test]
fn a_schema_4_resume_restores_a_missing_run_exclusion() {
    checkout_and_lease::a_schema_4_resume_restores_a_missing_run_exclusion();
}

#[cfg(unix)]
#[test]
fn a_run_refuses_a_committed_link_at_its_ignore_file_and_leaves_what_it_leads_to() {
    checkout_and_lease::a_run_refuses_a_committed_link_at_its_ignore_file_and_leaves_what_it_leads_to();
}

#[cfg(unix)]
#[test]
fn a_schema_4_resume_refuses_a_link_put_at_the_ignore_file_while_the_run_was_parked() {
    checkout_and_lease::a_schema_4_resume_refuses_a_link_put_at_the_ignore_file_while_the_run_was_parked();
}

#[cfg(unix)]
#[test]
fn a_run_refuses_a_committed_link_at_a_folder_of_its_files_and_changes_nothing_there() {
    checkout_and_lease::a_run_refuses_a_committed_link_at_a_folder_of_its_files_and_changes_nothing_there();
}

#[cfg(unix)]
#[test]
fn a_run_started_below_the_root_refuses_a_committed_link_there_and_at_the_root() {
    checkout_and_lease::a_run_started_below_the_root_refuses_a_committed_link_there_and_at_the_root(
    );
}

#[cfg(unix)]
#[test]
fn a_schema_4_resume_refuses_a_link_in_the_runs_folder_and_writes_nothing_through_it() {
    checkout_and_lease::a_schema_4_resume_refuses_a_link_in_the_runs_folder_and_writes_nothing_through_it();
}

#[cfg(unix)]
#[test]
fn a_run_refuses_a_committed_link_among_the_run_folders_and_removes_nothing_there() {
    checkout_and_lease::a_run_refuses_a_committed_link_among_the_run_folders_and_removes_nothing_there();
}

#[cfg(windows)]
#[test]
fn a_run_refuses_a_junction_among_the_run_folders_and_keeps_its_target() {
    checkout_and_lease::a_run_refuses_a_junction_among_the_run_folders_and_keeps_its_target();
}

#[cfg(unix)]
#[test]
fn a_schema_4_resume_refuses_a_link_among_the_run_folders_and_removes_nothing_there() {
    checkout_and_lease::a_schema_4_resume_refuses_a_link_among_the_run_folders_and_removes_nothing_there();
}

#[cfg(unix)]
#[test]
fn a_schema_4_resume_started_below_the_root_refuses_a_link_at_the_root() {
    checkout_and_lease::a_schema_4_resume_started_below_the_root_refuses_a_link_at_the_root();
}

#[cfg(unix)]
#[test]
fn a_link_in_another_runs_folder_is_refused_before_the_checkout_is_leased() {
    checkout_and_lease::a_link_in_another_runs_folder_is_refused_before_the_checkout_is_leased();
}

#[cfg(unix)]
#[test]
fn a_run_refuses_settings_that_lead_to_the_checkouts_lease() {
    checkout_and_lease::a_run_refuses_settings_that_lead_to_the_checkouts_lease();
}

#[test]
fn a_schema_4_resume_refuses_a_private_folder_in_the_checkout_and_writes_nothing_there() {
    checkout_and_lease::a_schema_4_resume_refuses_a_private_folder_in_the_checkout_and_writes_nothing_there();
}

#[test]
fn a_start_folder_that_leads_out_of_the_checkout_is_refused() {
    checkout_and_lease::a_start_folder_that_leads_out_of_the_checkout_is_refused();
}

#[test]
fn a_schema_4_resume_refuses_private_checkout_markers_and_preserves_private_files() {
    checkout_and_lease::a_schema_4_resume_refuses_private_checkout_markers_and_preserves_private_files();
}

#[test]
fn private_checkout_check_uses_git_markers() {
    checkout_and_lease::private_checkout_check_uses_git_markers();
}

#[cfg(unix)]
#[test]
fn a_schema_4_resume_stops_at_an_option_where_a_candidates_base_belongs() {
    checkout_and_lease::a_schema_4_resume_stops_at_an_option_where_a_candidates_base_belongs();
}

#[cfg(unix)]
#[test]
fn a_schema_4_resume_takes_no_pin_that_is_not_the_runs_own() {
    checkout_and_lease::a_schema_4_resume_takes_no_pin_that_is_not_the_runs_own();
}

#[cfg(unix)]
#[test]
fn a_schema_4_resume_takes_no_candidate_ref_that_is_not_the_runs_own() {
    checkout_and_lease::a_schema_4_resume_takes_no_candidate_ref_that_is_not_the_runs_own();
}

#[test]
fn rules_that_reach_the_ignore_file_after_the_check_are_kept() {
    checkout_and_lease::rules_that_reach_the_ignore_file_after_the_check_are_kept();
}

#[test]
fn only_a_missing_an_empty_or_a_starred_plain_file_can_be_the_ignore_file() {
    checkout_and_lease::only_a_missing_an_empty_or_a_starred_plain_file_can_be_the_ignore_file();
}

#[test]
fn a_fresh_schema_4_run_that_loses_the_worktree_lease_publishes_no_exclusion_and_no_include() {
    checkout_and_lease::a_fresh_schema_4_run_that_loses_the_worktree_lease_publishes_no_exclusion_and_no_include();
}

#[test]
fn a_schema_4_resume_that_loses_the_worktree_lease_restores_no_exclusion_and_writes_no_include() {
    checkout_and_lease::a_schema_4_resume_that_loses_the_worktree_lease_restores_no_exclusion_and_writes_no_include();
}

#[cfg(unix)]
#[test]
fn a_fresh_schema_4_run_over_the_default_root_that_loses_the_worktree_lease_creates_nothing_under_home()
 {
    checkout_and_lease::a_fresh_schema_4_run_over_the_default_root_that_loses_the_worktree_lease_creates_nothing_under_home();
}

#[cfg(unix)]
#[test]
#[ignore = "subprocess helper"]
fn default_root_lease_child() {
    checkout_and_lease::default_root_lease_child();
}

#[cfg(unix)]
#[test]
fn engine_resume_refuses_an_older_run_recorded_under_todays_home_and_changes_nothing() {
    checkout_and_lease::engine_resume_refuses_an_older_run_recorded_under_todays_home_and_changes_nothing();
}

#[cfg(unix)]
#[test]
#[ignore = "subprocess helper"]
fn engine_resume_child() {
    checkout_and_lease::engine_resume_child();
}

#[test]
fn a_schema_4_resume_whose_router_cannot_read_its_log_refuses_before_publishing_anything() {
    unread_log_resume::a_schema_4_resume_whose_router_cannot_read_its_log_refuses_before_publishing_anything();
}

#[cfg(unix)]
#[test]
fn a_schema_4_resume_over_the_default_root_whose_router_cannot_read_its_log_creates_nothing_under_home()
 {
    unread_log_resume::a_schema_4_resume_over_the_default_root_whose_router_cannot_read_its_log_creates_nothing_under_home();
}

#[cfg(unix)]
#[test]
#[ignore = "subprocess helper"]
fn default_root_unread_resume_child() {
    unread_log_resume::default_root_unread_resume_child();
}

#[test]
#[ignore = "subprocess helper"]
fn worktree_lease_contender() {
    retained_husks::worktree_lease_contender();
}

#[test]
fn a_retained_schema_4_husk_is_refused_before_any_root_is_published() {
    retained_husks::a_retained_schema_4_husk_is_refused_before_any_root_is_published();
}

#[cfg(unix)]
#[test]
fn a_retained_schema_4_husk_resumed_over_the_default_root_creates_nothing_under_home() {
    retained_husks::a_retained_schema_4_husk_resumed_over_the_default_root_creates_nothing_under_home();
}

#[cfg(unix)]
#[test]
#[ignore = "subprocess helper"]
fn default_root_husk_resume_child() {
    retained_husks::default_root_husk_resume_child();
}

#[test]
fn a_budget_stopped_schema_4_resume_recreates_its_pruned_execution_root_where_it_recorded_it() {
    resume_ceilings::a_budget_stopped_schema_4_resume_recreates_its_pruned_execution_root_where_it_recorded_it();
}

#[cfg(unix)]
#[test]
fn a_schema_4_resume_under_another_effective_common_directory_refuses_before_any_effect() {
    common_dir_resume::a_schema_4_resume_under_another_effective_common_directory_refuses_before_any_effect();
}

#[cfg(unix)]
#[test]
#[ignore = "subprocess helper"]
fn common_dir_refused_resume_child() {
    common_dir_resume::common_dir_refused_resume_child();
}

#[cfg(unix)]
#[test]
#[ignore = "subprocess helper"]
fn common_dir_admitted_resume_child() {
    common_dir_resume::common_dir_admitted_resume_child();
}

#[test]
pub(super) fn a_parked_schema_4_question_is_shown_answered_once_and_ingested_on_resume() {
    status_and_questions::a_parked_schema_4_question_is_shown_answered_once_and_ingested_on_resume(
    );
}

#[test]
fn upstroke_answer_shows_a_plans_control_characters_as_text() {
    status_and_questions::upstroke_answer_shows_a_plans_control_characters_as_text();
}

#[test]
fn a_schema_4_run_and_its_resume_leave_the_checkout_and_print_no_way_back_from_it() {
    checkout_and_lease::a_schema_4_run_and_its_resume_leave_the_checkout_and_print_no_way_back_from_it();
}

#[test]
fn a_prefix_two_legacy_questions_share_with_a_schema_4_question_selects_none_of_them() {
    question_prefixes::a_prefix_two_legacy_questions_share_with_a_schema_4_question_selects_none_of_them();
}

#[cfg(unix)]
#[test]
fn a_prefix_one_legacy_question_shares_with_two_schema_4_questions_selects_none_of_them() {
    question_prefixes::a_prefix_one_legacy_question_shares_with_two_schema_4_questions_selects_none_of_them();
}

#[test]
fn a_schema_4_run_that_cannot_be_read_keeps_a_lone_legacy_prefix_from_answering() {
    question_prefixes::a_schema_4_run_that_cannot_be_read_keeps_a_lone_legacy_prefix_from_answering(
    );
}

#[test]
fn a_run_whose_initial_log_read_fails_after_the_census_keeps_a_shared_prefix_from_answering() {
    question_prefixes::a_run_whose_initial_log_read_fails_after_the_census_keeps_a_shared_prefix_from_answering();
}

#[test]
fn a_settled_schema_4_question_still_counts_against_a_prefix_and_takes_no_answer() {
    question_prefixes::a_settled_schema_4_question_still_counts_against_a_prefix_and_takes_no_answer();
}

#[cfg(unix)]
#[test]
fn a_halted_schema_4_run_projects_where_it_halted_and_its_outcome() {
    projections_and_budgets::a_halted_schema_4_run_projects_where_it_halted_and_its_outcome();
}

#[test]
fn a_completed_schema_4_run_reports_its_failed_tasks_dependents_blocked_live_and_replayed() {
    projections_and_budgets::a_completed_schema_4_run_reports_its_failed_tasks_dependents_blocked_live_and_replayed();
}

#[test]
fn a_schema_4_report_keeps_queued_behind_a_parked_task_and_skipped_behind_a_halting_failure() {
    projections_and_budgets::a_schema_4_report_keeps_queued_behind_a_parked_task_and_skipped_behind_a_halting_failure();
}

#[test]
fn a_schema_4_run_stopped_at_its_budget_projects_the_stop_and_its_outcome() {
    projections_and_budgets::a_schema_4_run_stopped_at_its_budget_projects_the_stop_and_its_outcome(
    );
}

#[cfg(unix)]
#[test]
fn a_task_budget_stop_projects_the_task_it_names() {
    projections_and_budgets::a_task_budget_stop_projects_the_task_it_names();
}

#[cfg(unix)]
#[test]
fn a_task_ceiling_stop_notes_how_to_keep_an_earlier_command_lines_run_ceiling() {
    resume_ceilings::a_task_ceiling_stop_notes_how_to_keep_an_earlier_command_lines_run_ceiling();
}

#[cfg(unix)]
#[test]
fn a_config_given_to_an_earlier_resume_is_kept_by_giving_it_again() {
    resume_ceilings::a_config_given_to_an_earlier_resume_is_kept_by_giving_it_again();
}
