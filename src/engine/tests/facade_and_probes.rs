#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

#[cfg(test)]
mod facade_and_containment;
#[cfg(test)]
mod gate_worktree_probe;
#[cfg(test)]
mod replacement_witnesses;
#[cfg(test)]
mod role_probe;
#[cfg(test)]
mod runner_routing;
#[cfg(test)]
mod witness_fixtures_and_shapes;

const ROLE_PROBE: &str = "UPSTROKE_V1_ROLE_PROBE";

fn role_probe_gates() -> String {
    format!(
        "[[gates]]\nname = \"role-probe\"\n\
         cmd = '\"{}\" --exact engine::tests::facade_and_probes::v1_role_probe_gate --ignored --nocapture'\n",
        std::env::current_exe().expect("this test binary").display()
    )
}

fn probe_git(dir: &Path, args: &[&str]) -> Result<String, String> {
    let out = TestCommand::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .map_err(|error| error.to_string())?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_owned())
    }
}

fn take_role_records(probe: &Path) -> Vec<String> {
    let log = probe.join("log");
    let mut lines = Vec::new();
    let mut entries: Vec<PathBuf> = fs::read_dir(&log)
        .map(|entries| {
            entries
                .filter_map(Result::ok)
                .map(|entry| entry.path())
                .collect()
        })
        .unwrap_or_default();
    entries.sort();
    for entry in entries {
        let text = fs::read_to_string(&entry).expect("a role's record");
        lines.extend(text.lines().map(str::to_owned));
        fs_remove_file(&entry).expect("the record, taken");
    }
    lines
}

fn assert_every_role_read_the_recorded_graph(records: &[String], when: &str) {
    for role in ["worker", "gate", "reviewer"] {
        assert!(
            records
                .iter()
                .any(|line| line.starts_with(&format!("{role} "))),
            "{when}: no {role} ran a probe: {records:#?}"
        );
    }
    let failed: Vec<&String> = records
        .iter()
        .filter(|line| !line.contains(" ok "))
        .collect();
    assert!(failed.is_empty(), "{when}: {failed:#?}");
}

fn take_role_and_operator_records(probe: &Path) -> (Vec<String>, Vec<String>) {
    take_role_records(probe)
        .into_iter()
        .partition(|line| !line.starts_with("operator "))
}

fn install_a_replaced_graph(repo: &Path, probe: &Path) -> (String, String) {
    fs_create_dir_all(repo.join("dir")).expect("the replaced tree's directory");
    fs_write(repo.join("blob.txt"), "recorded-blob\n").expect("the replaced blob");
    fs_write(repo.join("dir").join("inner.txt"), "recorded-tree\n").expect("the replaced tree");
    git_in(repo, &["add", "-A"]);
    git_in(repo, &["commit", "-q", "-m", "recorded-commit"]);
    let id = |spec: &str| git_in(repo, &["rev-parse", spec]).trim().to_owned();
    let (commit, blob, tree, inner) = (
        id("HEAD"),
        id("HEAD:blob.txt"),
        id("HEAD:dir"),
        id("HEAD:dir/inner.txt"),
    );
    let written = |name: &str, content: &str| {
        let file = probe.join(name);
        fs_write(&file, content).expect("a replacing object's content");
        git_in(repo, &["hash-object", "-w", &file.to_string_lossy()])
            .trim()
            .to_owned()
    };
    let replacing_blob = written("replacing-blob", "replacing-blob\n");
    let replacing_inner = written("replacing-inner", "replacing-tree\n");
    let index = probe.join("replacing-index");
    let with_index = |args: &[&str]| {
        let out = TestCommand::new("git")
            .arg("-C")
            .arg(repo)
            .args(args)
            .env("GIT_INDEX_FILE", &index)
            .output()
            .expect("run git");
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_owned()
    };
    with_index(&[
        "update-index",
        "--add",
        "--cacheinfo",
        &format!("100644,{replacing_inner},inner.txt"),
    ]);
    let replacing_tree = with_index(&["write-tree"]);
    let replacing_commit = git_in(
        repo,
        &[
            "commit-tree",
            &id("HEAD^{tree}"),
            "-p",
            "HEAD^",
            "-m",
            "replacing-commit",
        ],
    )
    .trim()
    .to_owned();
    git_in(repo, &["replace", &blob, &replacing_blob]);
    git_in(repo, &["replace", &tree, &replacing_tree]);
    git_in(repo, &["replace", &commit, &replacing_commit]);
    crate::workspace_manager::fixture::pin_replacement_refs_in(repo);
    git_in(repo, &["config", "extensions.worktreeConfig", "true"]);
    git_in(
        repo,
        &["config", "--worktree", "core.useReplaceRefs", "true"],
    );
    (
        blob.clone(),
        format!(
            "blob {blob} recorded-blob\ntree {tree} {inner}\ncommit {commit} recorded-commit\n\
             candidate recorded-candidate replacing-candidate\nworktree true\n"
        ),
    )
}

fn write_probe_spec(probe: &Path, entry: &Path, spec: &str) {
    for directory in ["fixtures", "log"] {
        fs_create_dir_all(probe.join(directory)).expect("the probe's directories");
    }
    fs_write(
        probe.join("spec"),
        format!("include {}\n{spec}", include_for(entry).display()),
    )
    .expect("the probe's spec");
}

#[test]
fn the_legacy_engine_routes_every_process_through_the_runner() {
    runner_routing::run_the_legacy_engine_routes_every_process_through_the_runner();
}

#[test]
fn a_retried_attempt_with_two_passes_and_a_reask_assigns_every_identity_from_production() {
    runner_routing::run_a_retried_attempt_with_two_passes_and_a_reask_assigns_every_identity_from_production();
}

#[test]
fn a_worker_that_cannot_be_spawned_returns_an_error_and_settles_nothing() {
    runner_routing::run_a_worker_that_cannot_be_spawned_returns_an_error_and_settles_nothing();
}

#[test]
fn the_engine_facade_blanked_region_guard_checks_blanked_and_retained_bytes() {
    facade_and_containment::run_the_engine_facade_blanked_region_guard_checks_blanked_and_retained_bytes();
}

#[test]
fn the_engine_facade_exposes_exactly_the_items_the_packet_enumerates() {
    facade_and_containment::run_the_engine_facade_exposes_exactly_the_items_the_packet_enumerates();
}

#[test]
fn every_public_write_coordinator_entry_point_establishes_containment() {
    facade_and_containment::run_every_public_write_coordinator_entry_point_establishes_containment(
    );
}

#[test]
fn no_read_only_public_entry_point_establishes_containment() {
    facade_and_containment::run_no_read_only_public_entry_point_establishes_containment();
}

#[test]
fn a_facade_run_refuses_before_any_effect_when_containment_fails() {
    facade_and_containment::run_a_facade_run_refuses_before_any_effect_when_containment_fails();
}

#[test]
fn a_facade_resume_refuses_before_any_effect_when_containment_fails() {
    facade_and_containment::run_a_facade_resume_refuses_before_any_effect_when_containment_fails();
}

#[test]
#[ignore = "a v0.1 worker the role witnesses start"]
fn v1_role_probe_worker() {
    role_probe::run_v1_role_probe_worker();
}

#[test]
#[ignore = "a v0.1 gate the role witnesses start"]
fn v1_role_probe_gate() {
    role_probe::run_v1_role_probe_gate();
}

#[test]
#[ignore = "a v0.1 reviewer the role witnesses start"]
fn v1_role_probe_reviewer() {
    role_probe::run_v1_role_probe_reviewer();
}

#[test]
fn the_v1_conductor_keeps_every_role_on_the_recorded_graph_of_its_own_repository() {
    replacement_witnesses::run_the_v1_conductor_keeps_every_role_on_the_recorded_graph_of_its_own_repository();
}

#[test]
#[ignore = "subprocess helper"]
fn v1_role_graph_helper() {
    replacement_witnesses::run_v1_role_graph_helper();
}

#[test]
fn a_gate_that_replaces_objects_in_its_own_fixture_passes_under_the_v1_runner() {
    witness_fixtures_and_shapes::run_a_gate_that_replaces_objects_in_its_own_fixture_passes_under_the_v1_runner();
}

#[test]
#[ignore = "subprocess helper"]
fn v1_own_fixture_helper() {
    witness_fixtures_and_shapes::run_v1_own_fixture_helper();
}

#[test]
fn a_refused_an_interrupted_and_a_resumed_v1_run_leave_git_configuration_as_they_found_it() {
    replacement_witnesses::run_a_refused_an_interrupted_and_a_resumed_v1_run_leave_git_configuration_as_they_found_it();
}

#[test]
#[ignore = "subprocess helper"]
fn v1_configuration_helper() {
    replacement_witnesses::run_v1_configuration_helper();
}

#[test]
#[ignore = "spawned by the configuration witness"]
fn v1_interrupted_run_helper() {
    replacement_witnesses::run_v1_interrupted_run_helper();
}

#[test]
fn sibling_v1_runs_in_one_repository_share_one_include_and_keep_their_roles_recorded() {
    replacement_witnesses::run_sibling_v1_runs_in_one_repository_share_one_include_and_keep_their_roles_recorded();
}

#[test]
#[ignore = "subprocess helper"]
fn v1_siblings_helper() {
    replacement_witnesses::run_v1_siblings_helper();
}

#[test]
#[ignore = "spawned by the siblings witness"]
fn v1_sibling_run_helper() {
    replacement_witnesses::run_v1_sibling_run_helper();
}

#[test]
fn a_gates_worktree_setting_is_attempted_again_only_past_another_registrations_empty_commondir() {
    gate_worktree_probe::run_a_gates_worktree_setting_is_attempted_again_only_past_another_registrations_empty_commondir();
}

#[test]
fn a_gates_worktree_setting_answers_what_the_probe_answers_when_nothing_tears() {
    gate_worktree_probe::run_a_gates_worktree_setting_answers_what_the_probe_answers_when_nothing_tears();
}

#[cfg(target_os = "linux")]
#[test]
fn the_gate_role_probe_stand_in_writer_leaves_no_writer_in_another_threads_fork() {
    gate_worktree_probe::run_the_gate_role_probe_stand_in_writer_leaves_no_writer_in_another_threads_fork();
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "subprocess helper; holds forked descriptors away from other tests"]
fn gate_probe_writer_helper() {
    gate_worktree_probe::run_gate_probe_writer_helper();
}

#[cfg(unix)]
#[test]
fn the_gate_role_sets_its_worktree_value_again_only_past_another_registrations_empty_commondir() {
    gate_worktree_probe::run_the_gate_role_sets_its_worktree_value_again_only_past_another_registrations_empty_commondir();
}

#[cfg(unix)]
#[test]
#[ignore = "subprocess helper"]
fn the_gate_role_probe_cases_child() {
    gate_worktree_probe::run_the_gate_role_probe_cases_child();
}

#[test]
fn the_v1_include_names_the_managed_repository_however_its_path_is_spelled() {
    witness_fixtures_and_shapes::run_the_v1_include_names_the_managed_repository_however_its_path_is_spelled();
}

#[test]
#[ignore = "subprocess helper"]
fn v1_shapes_helper() {
    witness_fixtures_and_shapes::run_v1_shapes_helper();
}
