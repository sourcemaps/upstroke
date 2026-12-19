// Allowlist placement: the funnel section of `effects/allowlist.toml`, which

#![allow(clippy::disallowed_methods, clippy::disallowed_types)]
#![forbid(clippy::disallowed_macros)]

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};

use super::census_domain::{CrateRoots, InventoryRefusal};
use super::{
    CLIPPY_TOML, EFFECT_SITES_JSON, FUNNEL_MODULES_JSON, REGENERATE, RESIDUE_CLASSES_JSON,
};
use crate::rundir::scratch_tree::ScratchTree;
use crate::topology::effects::{EffectSiteId, effect_sites, effect_sites_json};

mod ci_cases;
mod ci_workflow;
mod crate_roots;
mod crate_under_test;
mod denylist;
mod facade_fences;
mod fences;
mod macros;
mod modules;
mod records;
mod tokens;

use ci_workflow::host_unit_complaints;
pub(crate) use crate_under_test::{CrateUnderTest, crate_under_test};
use crate_under_test::{
    dependency_arg, extern_dependencies, extern_upstroke_arg, has_arg_pair, scratch_dir,
};
use denylist::FACADE_ALLOW_OF_306;
use modules::is_the_literal_mod_tests_form;
use records::{
    Allowlist, AllowlistEntry, ClippyToml, ModuleClassification, Wrappers, allowlist, denylist,
    denylist_from, repo_root, scanned_sources, wrappers, wrappers_from,
};

mod policy;

use policy::host_conditional_paths;

mod classification;

use classification::checks;

pub(in crate::effects) fn crate_roots() -> &'static CrateRoots {
    static ROOTS: std::sync::OnceLock<CrateRoots> = std::sync::OnceLock::new();
    ROOTS.get_or_init(|| crate_roots_of(&repo_root()).unwrap_or_else(|refusal| panic!("{refusal}")))
}

pub(in crate::effects) fn crate_roots_of(
    manifest_dir: &Path,
) -> Result<CrateRoots, InventoryRefusal> {
    let manifest = manifest_dir.join("Cargo.toml");
    CrateRoots::from_metadata_json(&cargo_metadata_json(&manifest)?, &manifest)
}

fn cargo_metadata_json(manifest: &Path) -> Result<String, InventoryRefusal> {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let output = std::process::Command::new(cargo)
        .args([
            "metadata",
            "--format-version",
            "1",
            "--no-deps",
            "--offline",
        ])
        .arg("--manifest-path")
        .arg(manifest)
        .output()
        .map_err(|error| InventoryRefusal::NotRun {
            manifest: manifest.to_path_buf(),
            why: error.to_string(),
        })?;
    if !output.status.success() {
        return Err(InventoryRefusal::Failed {
            manifest: manifest.to_path_buf(),
            status: output.status.to_string(),
            stderr: String::from_utf8_lossy(&output.stderr).trim().to_owned(),
        });
    }
    String::from_utf8(output.stdout).map_err(|error| InventoryRefusal::Unreadable {
        manifest: manifest.to_path_buf(),
        why: error.to_string(),
    })
}

#[test]
fn clippy_toml_turns_the_allowances_on_and_gives_unwrap_none() {
    records::clippy_toml_turns_the_allowances_on_and_gives_unwrap_none();
}

#[test]
fn the_readiness_expectations_are_per_site_and_both_records_say_so() {
    records::the_readiness_expectations_are_per_site_and_both_records_say_so();
}

#[test]
fn every_allow_of_a_governed_lint_is_module_level_and_in_the_allowlist() {
    fences::every_allow_of_a_governed_lint_is_module_level_and_in_the_allowlist();
}

#[test]
fn the_fence_rule_names_a_deny_that_could_forbid_and_excuses_one_that_could_not() {
    fences::the_fence_rule_names_a_deny_that_could_forbid_and_excuses_one_that_could_not();
}

#[test]
fn every_fence_of_a_governed_lint_forbids_wherever_forbid_would_compile() {
    fences::every_fence_of_a_governed_lint_forbids_wherever_forbid_would_compile();
}

#[test]
fn the_production_fence_rule_names_a_deny_only_test_code_excuses_and_excuses_one_production_code_does()
 {
    fences::the_production_fence_rule_names_a_deny_only_test_code_excuses_and_excuses_one_production_code_does();
}

#[test]
fn the_production_fence_rule_reads_the_effective_activation_of_every_allowance() {
    fences::the_production_fence_rule_reads_the_effective_activation_of_every_allowance();
}

#[test]
fn an_allowance_the_placement_census_does_not_read_excuses_no_deny() {
    fences::an_allowance_the_placement_census_does_not_read_excuses_no_deny();
}

#[test]
fn an_allowance_rustc_reads_whatever_separates_or_spells_its_tokens_is_one_the_placement_census_reads()
 {
    fences::an_allowance_rustc_reads_whatever_separates_or_spells_its_tokens_is_one_the_placement_census_reads();
}

#[test]
fn no_deny_of_a_governed_lint_is_excused_by_test_code_alone() {
    fences::no_deny_of_a_governed_lint_is_excused_by_test_code_alone();
}

#[test]
fn the_unclassified_fence_rule_names_a_silent_file_and_excuses_one_a_forbid_reaches() {
    fences::the_unclassified_fence_rule_names_a_silent_file_and_excuses_one_a_forbid_reaches();
}

#[test]
fn an_undecided_prologue_is_no_fence_to_the_censuses_that_read_one() {
    fences::an_undecided_prologue_is_no_fence_to_the_censuses_that_read_one();
}

#[test]
fn every_unclassified_production_file_states_each_governed_lint_or_inherits_its_forbid() {
    fences::every_unclassified_production_file_states_each_governed_lint_or_inherits_its_forbid();
}

#[test]
fn every_classified_module_carries_a_file_level_fence_or_allowance_of_a_governed_lint() {
    fences::every_classified_module_carries_a_file_level_fence_or_allowance_of_a_governed_lint();
}

#[test]
fn the_governed_lint_pairs_classified_modules_leave_unstated_only_shrink() {
    fences::the_governed_lint_pairs_classified_modules_leave_unstated_only_shrink();
}

#[test]
fn the_placement_scan_refuses_an_allow_that_is_not_module_level_and_sees_through_no_disguise() {
    fences::the_placement_scan_refuses_an_allow_that_is_not_module_level_and_sees_through_no_disguise();
}

#[test]
fn the_three_blunt_governed_lints_are_used_by_nobody() {
    fences::the_three_blunt_governed_lints_are_used_by_nobody();
}

#[test]
fn cargo_toml_declares_no_lint_table_that_could_allow_a_governed_lint() {
    fences::cargo_toml_declares_no_lint_table_that_could_allow_a_governed_lint();
}

#[test]
fn every_crate_root_forbids_non_local_definitions() {
    macros::every_crate_root_forbids_non_local_definitions();
}

#[test]
fn every_macro_invocation_where_a_governed_lint_is_not_forbidden_is_inside_a_function_body() {
    macros::every_macro_invocation_where_a_governed_lint_is_not_forbidden_is_inside_a_function_body(
    );
}

#[test]
fn the_macro_position_reader_refuses_every_position_outside_a_function_body() {
    macros::the_macro_position_reader_refuses_every_position_outside_a_function_body();
}

#[test]
fn the_macro_position_reader_names_each_invocation_and_the_line_of_its_bang() {
    macros::the_macro_position_reader_names_each_invocation_and_the_line_of_its_bang();
}

#[test]
fn the_macro_census_domain_is_every_production_file_a_governed_lint_can_be_lowered_in() {
    macros::the_macro_census_domain_is_every_production_file_a_governed_lint_can_be_lowered_in();
}

#[test]
fn the_legacy_section_is_frozen_and_may_only_shrink() {
    denylist::the_legacy_section_is_frozen_and_may_only_shrink();
}

#[test]
fn the_legacy_section_never_contains_a_topology_module() {
    denylist::the_legacy_section_never_contains_a_topology_module();
}

#[test]
fn every_allowlist_entry_carries_its_justification_and_names_a_real_file() {
    denylist::every_allowlist_entry_carries_its_justification_and_names_a_real_file();
}

#[test]
fn the_denylist_names_every_primitive_the_packet_enumerates() {
    denylist::the_denylist_names_every_primitive_the_packet_enumerates();
}

#[test]
fn every_denied_path_this_host_can_resolve_does_resolve() {
    let tree = scratch_dir("resolve");
    let scratch = tree.path();
    let denied_text = fs::read_to_string(repo_root().join(CLIPPY_TOML)).expect("clippy.toml");
    let stripped = denied_text.replace(", allow-invalid = true", "");
    assert_ne!(stripped, denied_text, "no allow-invalid entry to strip");
    fs::write(scratch.join(CLIPPY_TOML), &stripped).expect("the probe config");

    let unresolved = unresolved_paths(scratch, "probe");
    let expected: BTreeSet<String> = host_conditional_paths()
        .into_iter()
        .map(str::to_owned)
        .collect();
    assert_eq!(
        unresolved, expected,
        "the set of paths this host cannot resolve moved. Anything new here is a \
         denial that enforces nothing."
    );

    let with_typo = format!("{stripped}\n[[extra]]\n",).replace("[[extra]]\n", "");
    let with_typo = with_typo.replace(
        "disallowed-methods = [",
        "disallowed-methods = [\n    { path = \"std::fs::wrrite\", reason = \"UPSTROKE-EFFECT: control\" },",
    );
    fs::write(scratch.join(CLIPPY_TOML), with_typo).expect("the control config");
    let control = unresolved_paths(scratch, "control");
    assert!(
        control.contains("std::fs::wrrite"),
        "the control typo was not reported: {control:?}"
    );
}

fn unresolved_paths(dir: &Path, tag: &str) -> BTreeSet<String> {
    let built = crate_under_test();
    let source = dir.join(format!("{tag}.rs"));
    fs::write(&source, "pub fn nothing() {}\n").expect("the probe source");
    let out = dir.join(format!("{tag}-out"));
    fs::create_dir_all(&out).expect("an output directory");
    let mut command = std::process::Command::new(clippy_driver());
    command
        .env("CLIPPY_CONF_DIR", dir)
        .args([
            "--edition",
            "2024",
            "--crate-type",
            "lib",
            "--emit=metadata",
        ])
        .arg("--out-dir")
        .arg(&out)
        .args(built.rustc_args());
    for (name, path) in extern_dependencies(&built.dependency_dirs) {
        let mut pair = OsString::from(name);
        pair.push("=");
        pair.push(path);
        command.arg("--extern").arg(pair);
    }
    let output = command
        .arg(&source)
        .output()
        .expect("clippy-driver runs; the lint gate uses the same binary");
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    stderr
        .lines()
        .filter(|line| line.contains("does not refer to a reachable"))
        .filter_map(|line| {
            let start = line.find('`')? + 1;
            let end = line[start..].find('`')? + start;
            Some(line[start..end].to_owned())
        })
        .collect()
}

#[test]
fn every_platform_conditional_denial_names_something_real() {
    denylist::every_platform_conditional_denial_names_something_real();
}

#[test]
fn every_declared_effect_denial_refuses_for_the_reason_it_declares() {
    denylist::every_declared_effect_denial_refuses_for_the_reason_it_declares();
}

#[test]
fn socket_denials_refuse_types_and_constructors() {
    denylist::socket_denials_refuse_types_and_constructors();
}

#[test]
fn the_topology_root_re_denies_every_lint_the_engine_facade_allows() {
    let denied = facade_fences::assert_topology_root_source_fence();
    let tree = scratch_dir("facade");
    let scratch = tree.path();
    fs::write(
        scratch.join("facade-child.rs"),
        facade_fences::TOPOLOGY_CHILD_FIXTURE,
    )
    .expect("the child fixture");
    fs::write(
        scratch.join("facade-topology-open.rs"),
        facade_fences::TOPOLOGY_OPEN_FIXTURE,
    )
    .expect("the open topology fixture");
    fs::write(
        scratch.join("facade-topology-denying.rs"),
        facade_fences::topology_denying_fixture(&denied),
    )
    .expect("the denying topology fixture");
    let facade_allow = facade_fences::topology_facade_allow();

    let (control_ok, control) = lint_fixture(
        scratch,
        "facade_control",
        &facade_fences::topology_root_source("", "facade-topology-open.rs"),
    );
    let (inherited_ok, inherited) = lint_fixture(
        scratch,
        "facade_inherit",
        &facade_fences::topology_root_source(&facade_allow, "facade-topology-open.rs"),
    );
    let (tree_ok, tree) = lint_fixture(
        scratch,
        "facade_tree",
        &facade_fences::topology_root_source(&facade_allow, "facade-topology-denying.rs"),
    );
    facade_fences::assert_topology_root_compiled_outcomes(
        (control_ok, &control),
        (inherited_ok, &inherited),
        (tree_ok, &tree),
    );
}

#[test]
fn every_child_the_engine_facade_declares_re_denies_or_records_what_it_inherits() {
    facade_fences::assert_engine_facade_children_source_fences();

    let tree = scratch_dir("siblings");
    let scratch = tree.path();
    let fence = facade_fences::sibling_fence();
    fs::write(
        scratch.join("sibling-open.rs"),
        facade_fences::SIBLING_FIXTURE,
    )
    .expect("the open sibling fixture");
    fs::write(
        scratch.join("sibling-fenced.rs"),
        format!("{fence}{}", facade_fences::SIBLING_FIXTURE),
    )
    .expect("the fenced sibling fixture");
    fs::write(
        scratch.join("sibling-topology.rs"),
        facade_fences::sibling_topology_fixture(),
    )
    .expect("the topology fixture");

    let (control_ok, control) = lint_fixture(
        scratch,
        "siblings_control",
        &facade_fences::sibling_root_source("", "sibling-open.rs"),
    );
    let (hole_ok, hole) = lint_fixture(
        scratch,
        "siblings_inherited",
        &facade_fences::sibling_root_source(FACADE_ALLOW_OF_306, "sibling-open.rs"),
    );
    let (tree_ok, tree) = lint_fixture(
        scratch,
        "siblings_fenced",
        &facade_fences::sibling_root_source(FACADE_ALLOW_OF_306, "sibling-fenced.rs"),
    );
    facade_fences::assert_engine_facade_sibling_outcomes(
        (control_ok, &control),
        (hole_ok, &hole),
        (tree_ok, &tree),
    );
}

#[test]
fn the_engine_facade_allows_no_governed_lint_and_refuses_both_escape_routes() {
    let header = facade_fences::assert_engine_facade_source_fences();

    let tree = scratch_dir("routes");
    let scratch = tree.path();
    for (route, held_by_the_facade, reach) in facade_fences::ESCAPE_ROUTES {
        fs::write(
            scratch.join(format!("routes-topology-{route}.rs")),
            facade_fences::escape_route_topology_fixture(reach),
        )
        .expect("the topology fixture");

        let (control_ok, control) = lint_fixture(
            scratch,
            &format!("routes_{route}_control"),
            &facade_fences::escape_route_facade_source("", held_by_the_facade, route),
        );
        let (hole_ok, hole) = lint_fixture(
            scratch,
            &format!("routes_{route}_under_the_allow_of_306"),
            &facade_fences::escape_route_facade_source(
                FACADE_ALLOW_OF_306,
                held_by_the_facade,
                route,
            ),
        );
        let (tree_ok, tree_shape) = lint_fixture(
            scratch,
            &format!("routes_{route}_this_tree"),
            &facade_fences::escape_route_facade_source(&header, held_by_the_facade, route),
        );
        facade_fences::assert_engine_facade_escape_route_outcomes(
            route,
            (control_ok, &control),
            (hole_ok, &hole),
            (tree_ok, &tree_shape),
        );
    }
}

#[test]
fn no_scanned_source_includes_a_file_no_scan_reads() {
    denylist::no_scanned_source_includes_a_file_no_scan_reads();
}

#[test]
fn a_declaring_module_holds_declarations_and_re_exports_and_nothing_else() {
    denylist::a_declaring_module_holds_declarations_and_re_exports_and_nothing_else();
}

#[test]
fn every_inline_module_under_the_engine_facade_is_walked_and_answered_for() {
    denylist::every_inline_module_under_the_engine_facade_is_walked_and_answered_for();
}

#[test]
fn every_separator_rustc_reads_is_one_every_reader_here_reads() {
    tokens::every_separator_rustc_reads_is_one_every_reader_here_reads();
}

#[test]
fn the_placement_census_reads_an_attribute_whatever_rustc_reads_between_its_tokens() {
    tokens::the_placement_census_reads_an_attribute_whatever_rustc_reads_between_its_tokens();
}

#[test]
fn the_placement_census_names_a_lint_as_clippy_does_and_no_further() {
    tokens::the_placement_census_names_a_lint_as_clippy_does_and_no_further();
}

#[test]
fn the_module_walk_reads_an_attribute_whatever_rustc_reads_between_its_tokens() {
    tokens::the_module_walk_reads_an_attribute_whatever_rustc_reads_between_its_tokens();
}

#[test]
fn the_prologue_readers_read_an_inner_attribute_whatever_rustc_reads_between_its_tokens() {
    tokens::the_prologue_readers_read_an_inner_attribute_whatever_rustc_reads_between_its_tokens();
}

pub(super) fn lint_fixture(dir: &Path, tag: &str, body: &str) -> (bool, Vec<(String, String)>) {
    let built = crate_under_test();
    let source = dir.join(format!("{tag}.rs"));
    fs::write(&source, body).expect("the fixture");
    let out = dir.join(format!("{tag}-out"));
    fs::create_dir_all(&out).expect("an output directory");
    let mut command = std::process::Command::new(clippy_driver());
    command
        .env("CLIPPY_CONF_DIR", repo_root())
        .args([
            "--edition",
            "2024",
            "--crate-type",
            "lib",
            "--emit=metadata",
            "--error-format=json",
        ])
        .arg("--out-dir")
        .arg(&out)
        .args(built.rustc_args());
    for (name, path) in extern_dependencies(&built.dependency_dirs) {
        let mut pair = OsString::from(name);
        pair.push("=");
        pair.push(path);
        command.arg("--extern").arg(pair);
    }
    let output = command
        .arg(&source)
        .output()
        .expect("clippy-driver runs; the lint gate uses the same binary");
    let stderr = String::from_utf8_lossy(&output.stderr);
    let mut diagnostics = Vec::new();
    for line in stderr.lines() {
        let Ok(value) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        let Some(code) = value
            .get("code")
            .and_then(|code| code.get("code"))
            .and_then(serde_json::Value::as_str)
        else {
            continue;
        };
        if !code.starts_with("clippy::disallowed") {
            continue;
        }
        let message = value
            .get("message")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .to_owned();
        diagnostics.push((code.to_owned(), message));
    }
    (output.status.success(), diagnostics)
}

pub(super) fn clippy_outcome(
    dir: &Path,
    tag: &str,
    source: &str,
    cfgs: &[&str],
) -> (bool, Vec<(String, String)>) {
    let file = dir.join(format!("{tag}.rs"));
    fs::write(&file, source).expect("the fixture");
    let out = dir.join("out");
    fs::create_dir_all(&out).expect("an output directory");
    let mut command = std::process::Command::new(clippy_driver());
    command
        .env("CLIPPY_CONF_DIR", repo_root())
        .args([
            "--edition",
            "2024",
            "--crate-type",
            "lib",
            "--emit=metadata",
            "--error-format=json",
        ])
        .arg("--out-dir")
        .arg(&out);
    for cfg in cfgs {
        command.arg("--cfg").arg(cfg);
    }
    let output = command
        .arg(&file)
        .output()
        .expect("clippy-driver runs; the lint gate uses the same binary");
    let mut diagnostics = Vec::new();
    for line in String::from_utf8_lossy(&output.stderr).lines() {
        let Ok(value) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        let Some(code) = value
            .get("code")
            .and_then(|code| code.get("code"))
            .and_then(serde_json::Value::as_str)
        else {
            continue;
        };
        let level = value
            .get("level")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default();
        diagnostics.push((level.to_owned(), code.to_owned()));
    }
    (output.status.success(), diagnostics)
}

pub(super) fn clippy_outcomes(
    dir: &Path,
    tag: &str,
    cases: &[impl AsRef<str>],
    cfgs: &[&str],
) -> Vec<(bool, Vec<(String, String)>)> {
    let mut source = String::new();
    let mut case_lines = Vec::with_capacity(cases.len());
    for (index, case) in cases.iter().enumerate() {
        let first = source.matches('\n').count() + 1;
        let case = case.as_ref();
        source.push_str(&format!("pub mod case_{index} {{\n{case}\n}}\n"));
        case_lines.push(first..=source.matches('\n').count());
    }
    let file = dir.join(format!("{tag}.rs"));
    fs::write(&file, &source).expect("the batched fixture");
    let out = dir.join("out");
    fs::create_dir_all(&out).expect("an output directory");
    let mut command = std::process::Command::new(clippy_driver());
    command
        .env("CLIPPY_CONF_DIR", repo_root())
        .args([
            "--edition",
            "2024",
            "--crate-type",
            "lib",
            "--emit=metadata",
            "--error-format=json",
        ])
        .arg("--out-dir")
        .arg(&out);
    for cfg in cfgs {
        command.arg("--cfg").arg(cfg);
    }
    let output = command
        .arg(&file)
        .output()
        .expect("clippy-driver runs; the lint gate uses the same binary");
    let mut outcomes: Vec<(bool, Vec<(String, String)>)> = vec![(true, Vec::new()); cases.len()];
    for line in String::from_utf8_lossy(&output.stderr).lines() {
        let Ok(value) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        let level = value
            .get("level")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default();
        let code = value
            .get("code")
            .and_then(|code| code.get("code"))
            .and_then(serde_json::Value::as_str);
        let primary = value
            .get("spans")
            .and_then(serde_json::Value::as_array)
            .and_then(|spans| {
                spans.iter().find(|span| {
                    span.get("is_primary").and_then(serde_json::Value::as_bool) == Some(true)
                })
            });
        let in_this_file = primary
            .filter(|span| {
                span.get("file_name")
                    .and_then(serde_json::Value::as_str)
                    .is_some_and(|name| Path::new(name).file_name() == file.file_name())
            })
            .and_then(|span| span.get("line_start"))
            .and_then(serde_json::Value::as_u64)
            .and_then(|line| usize::try_from(line).ok());
        let case =
            in_this_file.and_then(|line| case_lines.iter().position(|lines| lines.contains(&line)));
        let Some(outcome) = case.and_then(|case| outcomes.get_mut(case)) else {
            assert!(
                primary.is_none() && code.is_none(),
                "`{tag}`: clippy-driver reported {level} {code:?} at no case's lines: {line}"
            );
            continue;
        };
        if level == "error" {
            outcome.0 = false;
        }
        if let Some(code) = code {
            outcome.1.push((level.to_owned(), code.to_owned()));
        }
    }
    assert_eq!(
        output.status.success(),
        outcomes.iter().all(|(built, _)| *built),
        "`{tag}`: clippy-driver's exit status disagrees with the errors attributed to the cases, \
         so a case's outcome cannot be read from this batch: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    outcomes
}

pub(super) fn clippy_driver() -> &'static Path {
    static DRIVER: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    DRIVER.get_or_init(|| {
        let sysroot = std::process::Command::new("rustc")
            .arg("--print")
            .arg("sysroot")
            .output()
            .expect("rustc runs; it built this test");
        let sysroot = PathBuf::from(String::from_utf8_lossy(&sysroot.stdout).trim().to_owned());
        let name = if cfg!(windows) {
            "clippy-driver.exe"
        } else {
            "clippy-driver"
        };
        let in_sysroot = sysroot.join("bin").join(name);
        if in_sysroot.is_file() {
            return in_sysroot;
        }
        PathBuf::from(name)
    })
}

mod ci_model;

mod workflow;

#[test]
fn the_workflow_parser_rejects_duplicate_keys_and_reads_on_as_a_string() {
    ci_workflow::the_workflow_parser_rejects_duplicate_keys_and_reads_on_as_a_string();
}

#[test]
fn the_workflow_shape_oracle_refuses_every_escape_the_ledger_names() {
    ci_workflow::the_workflow_shape_oracle_refuses_every_escape_the_ledger_names();
}

#[test]
fn the_workflow_that_runs_these_tests_installs_the_compiler_they_need() {
    ci_workflow::the_workflow_that_runs_these_tests_installs_the_compiler_they_need();
}

#[test]
fn the_hosted_windows_leg_still_links_every_test_binary() {
    ci_workflow::the_hosted_windows_leg_still_links_every_test_binary();
}

#[test]
fn no_repository_file_overrides_what_ci_compiles_or_runs() {
    ci_workflow::no_repository_file_overrides_what_ci_compiles_or_runs();
}

#[test]
fn no_repository_file_adds_a_host_unit_the_macos_cross_checks_cannot_reach() {
    ci_workflow::no_repository_file_adds_a_host_unit_the_macos_cross_checks_cannot_reach();
}

#[test]
fn no_repository_file_host_unit_check_names_each_host_unit() {
    let fixture = |tag: &str, manifest: &str, build_file: bool| -> ScratchTree {
        let tree = scratch_dir(tag);
        fs::write(tree.path().join("Cargo.toml"), manifest).expect("the fixture's manifest");
        if build_file {
            fs::write(tree.path().join("build.rs"), "fn main() {}\n")
                .expect("the fixture's build script");
        }
        tree
    };
    for (tag, manifest, build_file, cause) in ci_cases::host_unit_cases() {
        let tree = fixture(tag, &manifest, build_file);
        let complaints = host_unit_complaints(tree.path());
        ci_cases::assert_host_unit_complaints(tag, &complaints, cause);
    }
}

#[test]
fn the_windows_leg_counts_the_tests_it_ran() {
    ci_workflow::the_windows_leg_counts_the_tests_it_ran();
}

#[test]
fn the_windows_suite_checks_refuse_a_second_run_and_a_masked_exit() {
    ci_workflow::the_windows_suite_checks_refuse_a_second_run_and_a_masked_exit();
}

#[test]
fn the_hosted_windows_shards_run_the_suite_on_the_compiler_they_install() {
    ci_workflow::the_hosted_windows_shards_run_the_suite_on_the_compiler_they_install();
}

#[test]
fn the_shard_tables_run_every_test_in_exactly_one_shard() {
    ci_workflow::the_shard_tables_run_every_test_in_exactly_one_shard();
}

#[cfg(target_os = "linux")]
mod merge_gate_answers {
    use std::fs;
    use std::process::Command;

    use super::ci_cases;
    use super::ci_model::{AGGREGATE_JOB, CI_WORKFLOW};
    use super::scratch_dir;
    use super::workflow::{ci_workflow_text, field, field_names, parse_workflow, scalar, steps_of};

    #[test]
    fn the_aggregate_requires_the_hosted_windows_shards_and_every_other_gate() {
        let doc = parse_workflow(&ci_workflow_text()).expect(CI_WORKFLOW);
        let step = field(&doc, "jobs")
            .and_then(|jobs| field(jobs, AGGREGATE_JOB))
            .map(steps_of)
            .and_then(|steps| steps.first())
            .expect("the aggregate has a step");
        let script = scalar(step, "run").expect("the aggregate's step has a script");
        let variables = field(step, "env").map(field_names).unwrap_or_default();
        assert!(
            variables.contains(ci_cases::HOSTED) && variables.len() > 1,
            "the aggregate does not read the hosted Windows shards' result and another gate's: \
             {variables:?}"
        );
        let gates: Vec<&str> = variables.iter().map(String::as_str).collect();

        let tree = scratch_dir("merge-gate");
        let script_file = tree.path().join("merge-gate.sh");
        fs::write(&script_file, script).expect("the aggregate's script");
        let passes = |results: &[(&str, &str)]| -> bool {
            Command::new("bash")
                .args(["--noprofile", "--norc", "-eo", "pipefail"])
                .arg(&script_file)
                .env_clear()
                .env("PATH", std::env::var_os("PATH").unwrap_or_default())
                .envs(results.iter().copied())
                .output()
                .expect("bash runs the aggregate's script")
                .status
                .success()
        };

        ci_cases::assert_aggregate_gate_matrix(&gates, passes);
    }
}

#[test]
fn the_msrv_leg_checks_the_floor_the_manifest_publishes_on_every_platform() {
    ci_workflow::the_msrv_leg_checks_the_floor_the_manifest_publishes_on_every_platform();
}

#[test]
fn the_workflow_scope_rustflags_pin_refuses_weakening_and_every_override() {
    ci_workflow::the_workflow_scope_rustflags_pin_refuses_weakening_and_every_override();
}

pub(crate) mod cfg;

#[test]
fn the_cfg_census_evaluates_effective_predicates_against_the_valuations_ci_sets() {
    ci_workflow::the_cfg_census_evaluates_effective_predicates_against_the_valuations_ci_sets();
}

#[test]
fn every_platform_this_crate_configures_for_has_a_clippy_gate_the_aggregate_requires() {
    ci_workflow::every_platform_this_crate_configures_for_has_a_clippy_gate_the_aggregate_requires(
    );
}

#[test]
fn cfg_regions_propagates_inherited_guards_through_unattributed_child_modules() {
    ci_workflow::cfg_regions_propagates_inherited_guards_through_unattributed_child_modules();
}

#[test]
fn cfg_regions_catches_uncompilable_platform_conflicts_through_unattributed_children() {
    ci_workflow::cfg_regions_catches_uncompilable_platform_conflicts_through_unattributed_children(
    );
}

#[test]
fn every_externally_reachable_fn_of_a_legacy_or_shared_module_is_classified() {
    checks::reachable_fns_are_classified();
}

#[test]
fn every_name_more_than_one_callable_bears_is_pinned_by_its_count() {
    checks::shared_names_are_pinned();
}

#[test]
fn a_second_callable_under_a_classified_name_is_refused_and_a_renamed_one_is_unclassified() {
    checks::the_collision_witness_and_its_renamed_control();
}

#[test]
fn a_fn_behind_any_separator_is_unclassified_and_a_legal_escape_hides_no_brace() {
    checks::the_separator_and_escape_witnesses_and_their_controls();
}

#[test]
fn an_effectful_name_is_shared_only_by_bearers_of_one_path() {
    checks::the_shared_effectful_pin_witness_and_its_controls();
}

#[test]
fn a_shared_effectful_name_is_placed_by_its_braces_and_not_by_what_a_header_spells() {
    checks::the_spelling_defeats_and_their_controls();
}

#[test]
fn the_owner_reading_places_each_header_or_leaves_it_unread() {
    checks::the_owner_reading_places_each_header_or_leaves_it_unread();
}

#[test]
fn every_effectful_wrapper_is_on_the_disallowed_list() {
    checks::effectful_wrappers_are_denied();
}

#[test]
fn only_the_binary_crate_root_leaves_its_crate_path_empty() {
    checks::crate_paths_name_the_modules();
}

#[test]
fn every_funnel_classified_fn_names_a_site() {
    checks::funnel_rows_name_a_site();
}

#[test]
fn every_libc_item_the_tree_names_is_classified_and_the_effects_are_denied() {
    checks::libc_items_are_classified_and_denied();
}

mod artifacts;

use artifacts::{SAMPLING_N, artifact_content, funnel_module_record, residue_record};

#[test]
fn the_checked_in_effect_sites_json_is_what_the_enums_generate() {
    let generated = format!(
        "{}\n",
        effect_sites_json().expect("the inventory serializes")
    );
    let path = repo_root().join(EFFECT_SITES_JSON);
    if std::env::var_os(REGENERATE).is_some() {
        fs::write(&path, &generated).expect("write the inventory");
    }
    let on_disk = fs::read_to_string(&path)
        .unwrap_or_else(|_| panic!("{EFFECT_SITES_JSON} is missing; run with {REGENERATE}=1"));
    let on_disk = artifact_content(&on_disk);
    assert_eq!(
        on_disk, generated,
        "{EFFECT_SITES_JSON} is stale; regenerate with {REGENERATE}=1"
    );
    assert_eq!(effect_sites().len(), EffectSiteId::all().len());
    assert!(on_disk.contains("\"site\": \"Event.OpenLog\""));
    assert!(on_disk.contains("\"site\": \"Object.CandidateCommitTree\""));
}

#[test]
fn the_checked_in_funnel_module_record_states_where_the_bodies_are() {
    let generated = funnel_module_record();
    let path = repo_root().join(FUNNEL_MODULES_JSON);
    if std::env::var_os(REGENERATE).is_some() {
        fs::write(&path, &generated).expect("write the funnel-module record");
    }
    let on_disk =
        artifact_content(&fs::read_to_string(&path).unwrap_or_else(|_| {
            panic!("{FUNNEL_MODULES_JSON} is missing; run with {REGENERATE}=1")
        }));
    assert_eq!(
        on_disk, generated,
        "{FUNNEL_MODULES_JSON} is stale; regenerate with {REGENERATE}=1"
    );

    artifacts::assert_funnel_module_record(&on_disk);
}

#[test]
fn every_site_the_inventory_declares_has_a_funnel_that_names_it_or_is_recorded_absent() {
    modules::every_site_the_inventory_declares_has_a_funnel_that_names_it_or_is_recorded_absent();
}

#[test]
fn no_production_api_exports_a_writable_process_command() {
    modules::no_production_api_exports_a_writable_process_command();
}

#[test]
fn the_checked_in_residue_class_record_is_what_the_enums_generate() {
    let generated = residue_record();
    let path = repo_root().join(RESIDUE_CLASSES_JSON);
    if std::env::var_os(REGENERATE).is_some() {
        fs::write(&path, &generated).expect("write the residue record");
    }
    let on_disk = fs::read_to_string(&path)
        .unwrap_or_else(|_| panic!("{RESIDUE_CLASSES_JSON} is missing; run with {REGENERATE}=1"));
    let on_disk = artifact_content(&on_disk);
    assert_eq!(
        on_disk, generated,
        "{RESIDUE_CLASSES_JSON} is stale; regenerate with {REGENERATE}=1"
    );

    let harness = fs::read_to_string(repo_root().join("src/workspace_manager/tests.rs"))
        .expect("src/workspace_manager/tests.rs");
    assert!(
        harness.contains(&format!("const SAMPLING_N: u32 = {SAMPLING_N};")),
        "the sampling harness no longer runs N = {SAMPLING_N}"
    );
    assert!(on_disk.contains(&format!("\"sampling_n\": {SAMPLING_N}")));
}

#[test]
fn every_file_durability_barrier_in_a_funnel_module_goes_through_one_call() {
    modules::every_file_durability_barrier_in_a_funnel_module_goes_through_one_call();
}

mod source_oracles;

use source_oracles::oracles;

#[test]
fn no_site_enums_row_mapping_has_a_wildcard_arm() {
    oracles::site_row_mappings_have_no_wildcard_arm();
}

#[test]
fn the_row_mapping_census_reads_the_declared_production_module() {
    oracles::the_row_mapping_census_domain_is_the_declared_module();
}

#[test]
fn no_topology_module_calls_a_funnel_in_production() {
    oracles::topology_production_names_no_funnel();
}

#[test]
fn the_reachable_fn_parser_finds_each_shape_this_tree_uses() {
    oracles::the_reachable_fn_parser_finds_every_shape();
}

#[test]
fn a_configured_item_above_a_production_fn_does_not_hide_it_from_the_domain() {
    oracles::the_domain_reaches_past_a_configured_item();
}

#[test]
fn every_classified_module_that_declares_a_visible_fn_has_a_domain() {
    oracles::every_classified_module_that_declares_a_visible_fn_has_a_domain();
}

#[test]
fn the_comment_blanker_models_raw_strings_and_still_blanks_comments() {
    oracles::the_comment_blanker_models_raw_strings();
}

#[test]
fn the_two_blankers_each_carry_their_own_contract_in_the_notes() {
    oracles::the_notes_give_each_blanker_its_own_contract();
}

#[test]
fn a_multi_byte_char_literal_does_not_desync_the_blanker() {
    oracles::a_multi_byte_char_literal_keeps_the_blankers_phase();
}

#[test]
fn a_region_that_cannot_find_an_items_end_blanks_the_attribute_not_the_file() {
    oracles::an_unfindable_item_end_blanks_the_attribute();
}

mod contract_mappings;

use contract_mappings::mappings;

#[test]
fn every_test_the_container_fault_row_names_is_a_test_in_this_tree() {
    mappings::every_fault_row_name_is_a_test_in_the_tree();
}

#[test]
fn the_container_fault_row_predicate_refuses_a_name_that_is_only_prose() {
    mappings::the_presence_predicate_refuses_a_non_test_shape();
}

#[test]
fn the_view_directory_has_one_definition_in_the_tree() {
    modules::the_view_directory_has_one_definition_in_the_tree();

    let tree = scratch_dir("view-census-inventory");
    let src = tree.path();
    let runner = src.join("runner");
    let container = runner.join("container");
    let unrelated = runner.join("unrelated");
    fs::create_dir_all(&container).expect("container fixture directory");
    fs::create_dir(&unrelated).expect("unrelated fixture directory");
    fs::write(runner.join("container.rs"), "").expect("container fixture file");
    fs::write(container.join("census.rs"), "").expect("nested container fixture file");
    fs::write(unrelated.join("module.rs"), "").expect("unrelated runner fixture file");

    let check_inventory = |expected: &BTreeSet<PathBuf>| {
        let mut opened = Vec::new();
        let result = modules::check_view_census_module_inventory(src, expected, |path| {
            opened.push(path.to_path_buf());
            fs::read_dir(path)
        });
        assert_eq!(
            opened.iter().map(PathBuf::as_path).collect::<Vec<_>>(),
            [runner.as_path(), container.as_path()],
            "the census should open the runner root and its container subtree"
        );
        result
    };
    let expected = BTreeSet::from([
        PathBuf::from("runner/container.rs"),
        PathBuf::from("runner/container/census.rs"),
    ]);
    assert_eq!(check_inventory(&expected), Ok(()));

    fs::write(runner.join("container_fixture.rs"), "").expect("extra container fixture file");
    let mut actual = expected.clone();
    actual.insert(PathBuf::from("runner/container_fixture.rs"));
    assert_eq!(check_inventory(&expected).as_ref(), Err(&actual));

    #[cfg(unix)]
    {
        let unavailable = container.join("unavailable");
        std::os::unix::fs::symlink(container.join("missing-target"), &unavailable)
            .expect("metadata failure fixture");
        let expected_error = fs::metadata(&unavailable).expect_err("the link target is absent");
        let failure = std::panic::catch_unwind(|| {
            modules::check_view_census_module_inventory(src, &actual, |path| fs::read_dir(path))
        })
        .expect_err("the census reports metadata failures inside a selected directory");
        let message = failure
            .downcast_ref::<String>()
            .expect("the metadata failure includes a diagnostic");
        assert_eq!(
            message,
            &format!("metadata {}: {expected_error}", unavailable.display())
        );
    }
}

#[test]
fn the_whole_file_test_modules_are_resolved_from_the_declarations_not_the_file_names() {
    oracles::the_whole_file_modules_are_read_from_the_declarations();
}

#[test]
fn the_module_scan_reads_ancestry_and_visibility_rather_than_text_after_an_attribute() {
    modules::the_module_scan_reads_ancestry_and_visibility_rather_than_text_after_an_attribute();
}

#[test]
fn the_module_scan_reports_inline_modules_at_every_depth_with_what_they_write() {
    modules::the_module_scan_reports_inline_modules_at_every_depth_with_what_they_write();
}

#[test]
fn a_narrowed_cfg_guard_is_test_only_but_is_not_the_literal_mod_tests_form() {
    modules::a_narrowed_cfg_guard_is_test_only_but_is_not_the_literal_mod_tests_form();
}

#[test]
fn the_module_resolver_refuses_every_shape_it_cannot_resolve() {
    modules::the_module_resolver_refuses_every_shape_it_cannot_resolve();
}

#[test]
#[should_panic(expected = "does not describe the tree this census was handed")]
fn a_census_handed_a_source_root_the_manifest_does_not_describe_is_refused() {
    crate_roots::a_census_handed_a_source_root_the_manifest_does_not_describe_is_refused();
}

#[test]
fn the_cfg_census_resolves_module_directories_through_the_target_inventory() {
    modules::the_cfg_census_resolves_module_directories_through_the_target_inventory();
}

#[test]
fn the_crate_roots_come_from_the_manifest_and_an_arbitrary_bin_path_is_one() {
    let tree = scratch_dir("inventory");
    let scratch = tree.path();
    fs::write(scratch.join("Cargo.toml"), crate_roots::FIXTURE_MANIFEST)
        .expect("the fixture manifest");

    let inventory = crate_roots_of(scratch).expect("cargo reads the fixture manifest");
    let missing = scratch.join("no-such-package");
    let missing_result = crate_roots_of(&missing);
    let live = crate::effects::tests::crate_roots();
    crate_roots::assert_crate_roots_inventory(scratch, &inventory, missing_result, live);
}

#[test]
fn the_file_level_lint_reader_is_a_census_instrument_and_not_a_shipped_api() {
    modules::the_file_level_lint_reader_is_a_census_instrument_and_not_a_shipped_api();
}

#[test]
fn the_file_level_lint_reader_answers_what_rustc_does() {
    modules::the_file_level_lint_reader_answers_what_rustc_does();
}

#[test]
fn the_production_code_region_removes_a_configured_item_and_keeps_the_rest() {
    oracles::the_configured_item_is_removed_and_the_rest_kept();
}

#[test]
fn the_production_code_region_excludes_typed_test_functions() {
    oracles::typed_test_functions_are_removed_and_later_code_is_kept();
}

#[test]
fn the_production_code_region_ends_a_test_only_element_where_rustc_does() {
    oracles::a_test_only_element_is_removed_to_where_rustc_ends_it();
}

#[test]
fn a_configured_attribute_in_prose_removes_nothing() {
    oracles::a_configured_attribute_in_prose_is_inert();
}

#[test]
fn the_production_code_region_contains_the_truncated_one() {
    oracles::the_whole_region_contains_the_truncated_one();
}

#[test]
fn every_production_region_that_stops_early_stops_at_a_module() {
    oracles::every_early_stop_is_at_a_module();
}

#[test]
fn every_pr6_refusal_st16_variant_and_invariant_clause_names_a_test_or_an_owner() {
    mappings::every_promised_mapping_names_a_test_or_an_owner();
}

#[test]
fn crate_under_test_rustc_args_omits_target_for_host_and_hyphenated_target_roots() {
    crate_under_test::crate_under_test_rustc_args_omits_target_for_host_and_hyphenated_target_roots(
    );
}

#[test]
fn crate_under_test_rustc_args_emits_target_for_explicit_classic_layouts() {
    crate_under_test::crate_under_test_rustc_args_emits_target_for_explicit_classic_layouts();
}

#[test]
fn crate_under_test_rustc_args_handles_host_and_explicit_per_unit_layouts() {
    crate_under_test::crate_under_test_rustc_args_handles_host_and_explicit_per_unit_layouts();
}

#[test]
fn crate_under_test_rustc_args_propagates_host_dirs_and_respects_cargo_root_markers() {
    let tree = scratch_dir("rustc-args");
    let scratch = tree.path();

    // Real classic explicit-target layout with `.rustc_info.json` and sibling host `debug/deps`.
    let classic_root = scratch.join("classic-root");
    let classic_host_deps = classic_root.join("debug").join("deps");
    let classic_target_deps = classic_root
        .join("x86_64-unknown-linux-musl")
        .join("debug")
        .join("deps");
    fs::create_dir_all(&classic_host_deps).expect("host deps dir");
    fs::create_dir_all(&classic_target_deps).expect("target deps dir");
    fs::write(classic_root.join(".rustc_info.json"), "{}").expect("cargo marker");
    let classic_rlib = classic_target_deps.join("libupstroke-abc.rlib");
    let classic_args = CrateUnderTest {
        rlib: classic_rlib.clone(),
        dependency_dirs: vec![classic_target_deps.clone()],
    }
    .rustc_args();
    assert!(
        has_arg_pair(&classic_args, "--target", "x86_64-unknown-linux-musl"),
        "classic explicit target must emit --target: {classic_args:?}"
    );
    assert!(
        has_arg_pair(&classic_args, "-L", dependency_arg(&classic_target_deps)),
        "classic explicit target must keep target deps: {classic_args:?}"
    );
    assert!(
        has_arg_pair(&classic_args, "-L", dependency_arg(&classic_host_deps)),
        "classic explicit target must emit host deps for proc-macros: {classic_args:?}"
    );
    assert!(has_arg_pair(
        &classic_args,
        "--extern",
        extern_upstroke_arg(&classic_rlib)
    ));

    // A host dir already listed in `dependency_dirs` is not emitted twice.
    let dedup_args = CrateUnderTest {
        rlib: classic_rlib,
        dependency_dirs: vec![classic_target_deps, classic_host_deps.clone()],
    }
    .rustc_args();
    let host_dep_value = dependency_arg(&classic_host_deps);
    assert_eq!(
        dedup_args
            .iter()
            .filter(|arg| arg.as_os_str() == host_dep_value.as_os_str())
            .count(),
        1,
        "host deps already in dependency_dirs must not be duplicated: {dedup_args:?}"
    );

    // Real per-unit explicit-target layout with `.rustc_info.json` and host proc-macro unit `out`.
    let per_unit_root = scratch.join("per-unit-root");
    let host_unit_out = per_unit_root
        .join("debug")
        .join("build")
        .join("serde_derive")
        .join("u0")
        .join("out");
    let target_unit_out = per_unit_root
        .join("aarch64-unknown-linux-musl")
        .join("debug")
        .join("build")
        .join("upstroke")
        .join("u1")
        .join("out");
    fs::create_dir_all(&host_unit_out).expect("host unit out dir");
    fs::create_dir_all(&target_unit_out).expect("target unit out dir");
    fs::write(per_unit_root.join(".rustc_info.json"), "{}").expect("cargo marker");
    let per_unit_rlib = target_unit_out.join("libupstroke-abc.rlib");
    let per_unit_args = CrateUnderTest {
        rlib: per_unit_rlib.clone(),
        dependency_dirs: vec![target_unit_out.clone()],
    }
    .rustc_args();
    assert!(
        has_arg_pair(&per_unit_args, "--target", "aarch64-unknown-linux-musl"),
        "per-unit explicit target must emit --target: {per_unit_args:?}"
    );
    assert!(
        has_arg_pair(&per_unit_args, "-L", dependency_arg(&target_unit_out)),
        "per-unit explicit target must keep target unit out: {per_unit_args:?}"
    );
    assert!(
        has_arg_pair(&per_unit_args, "-L", dependency_arg(&host_unit_out)),
        "per-unit explicit target must emit host unit out for proc-macros: {per_unit_args:?}"
    );
    assert!(has_arg_pair(
        &per_unit_args,
        "--extern",
        extern_upstroke_arg(&per_unit_rlib)
    ));

    // A target root directory named like a triple that contains `.rustc_info.json` is a host root.
    let triple_named_root = scratch.join("x86_64-unknown-linux-gnu");
    let triple_root_deps = triple_named_root.join("debug").join("deps");
    fs::create_dir_all(&triple_root_deps).expect("triple-named root deps dir");
    fs::write(triple_named_root.join(".rustc_info.json"), "{}").expect("cargo marker");
    let triple_root_rlib = triple_root_deps.join("libupstroke-abc.rlib");
    let triple_root_args = CrateUnderTest {
        rlib: triple_root_rlib.clone(),
        dependency_dirs: vec![triple_root_deps.clone()],
    }
    .rustc_args();
    assert!(
        !triple_root_args.iter().any(|arg| arg == "--target"),
        "host root named like a target triple with Cargo marker must omit --target: \
         {triple_root_args:?}"
    );
    assert!(has_arg_pair(
        &triple_root_args,
        "-L",
        dependency_arg(&triple_root_deps)
    ));
    assert!(has_arg_pair(
        &triple_root_args,
        "--extern",
        extern_upstroke_arg(&triple_root_rlib)
    ));

    // `CACHEDIR.TAG` acts identically as a Cargo target-root marker (both for custom target
    // directories beneath a root and for host roots named like a target triple).
    let cachedir_root = scratch.join("cachedir-root");
    let cachedir_custom_deps = cachedir_root
        .join("my-custom-target")
        .join("debug")
        .join("deps");
    fs::create_dir_all(&cachedir_custom_deps).expect("custom target deps dir");
    fs::write(
        cachedir_root.join("CACHEDIR.TAG"),
        "Signature: 8a477f597d28d172789f06886806bc55\n",
    )
    .expect("cachedir tag");
    let cachedir_custom_args = CrateUnderTest {
        rlib: cachedir_custom_deps.join("libupstroke-abc.rlib"),
        dependency_dirs: vec![cachedir_custom_deps],
    }
    .rustc_args();
    assert!(
        has_arg_pair(&cachedir_custom_args, "--target", "my-custom-target"),
        "target subdir under CACHEDIR.TAG root must emit --target: {cachedir_custom_args:?}"
    );

    let cachedir_triple_root = scratch.join("aarch64-apple-darwin");
    let cachedir_triple_deps = cachedir_triple_root.join("debug").join("deps");
    fs::create_dir_all(&cachedir_triple_deps).expect("cachedir host root deps dir");
    fs::write(
        cachedir_triple_root.join("CACHEDIR.TAG"),
        "Signature: 8a477f597d28d172789f06886806bc55\n",
    )
    .expect("cachedir tag");
    let cachedir_triple_args = CrateUnderTest {
        rlib: cachedir_triple_deps.join("libupstroke-abc.rlib"),
        dependency_dirs: vec![cachedir_triple_deps],
    }
    .rustc_args();
    assert!(
        !cachedir_triple_args.iter().any(|arg| arg == "--target"),
        "host root named like a target triple with CACHEDIR.TAG must omit --target: \
         {cachedir_triple_args:?}"
    );
}

#[test]
fn crate_under_test_rustc_args_handles_cachedir_tag_inside_cross_triple_dir() {
    const CACHEDIR_TAG_BODY: &str = "Signature: 8a477f597d28d172789f06886806bc55\n";

    let tree = scratch_dir("rustc-args-cross-cachedir");
    let scratch = tree.path();

    // Cargo writes `.rustc_info.json` and `CACHEDIR.TAG` at the target root, and also writes
    // `CACHEDIR.TAG` inside `<target-root>/<triple>/` on `--target` builds (classic layout).
    let classic_root = scratch.join("classic-cross");
    let classic_host_deps = classic_root.join("debug").join("deps");
    let classic_triple_dir = classic_root.join("x86_64-unknown-linux-musl");
    let classic_target_deps = classic_triple_dir.join("debug").join("deps");
    fs::create_dir_all(&classic_host_deps).expect("host deps dir");
    fs::create_dir_all(&classic_target_deps).expect("target deps dir");
    fs::write(classic_root.join(".rustc_info.json"), "{}").expect("root rustc_info");
    fs::write(classic_root.join("CACHEDIR.TAG"), CACHEDIR_TAG_BODY).expect("root cachedir tag");
    fs::write(classic_triple_dir.join("CACHEDIR.TAG"), CACHEDIR_TAG_BODY)
        .expect("triple cachedir tag");
    let classic_rlib = classic_target_deps.join("libupstroke-abc.rlib");
    let classic_args = CrateUnderTest {
        rlib: classic_rlib.clone(),
        dependency_dirs: vec![classic_target_deps.clone()],
    }
    .rustc_args();
    assert!(
        has_arg_pair(&classic_args, "--target", "x86_64-unknown-linux-musl"),
        "classic cross layout with CACHEDIR.TAG in triple dir must emit --target: \
         {classic_args:?}"
    );
    assert!(
        has_arg_pair(&classic_args, "-L", dependency_arg(&classic_target_deps)),
        "classic cross layout must keep target deps: {classic_args:?}"
    );
    assert!(
        has_arg_pair(&classic_args, "-L", dependency_arg(&classic_host_deps)),
        "classic cross layout must emit host deps for proc-macros: {classic_args:?}"
    );
    assert!(has_arg_pair(
        &classic_args,
        "--extern",
        extern_upstroke_arg(&classic_rlib)
    ));

    // Same Cargo marker layout for Cargo 1.100+ per-unit cross builds.
    let per_unit_root = scratch.join("per-unit-cross");
    let host_unit_out = per_unit_root
        .join("debug")
        .join("build")
        .join("serde_derive")
        .join("u0")
        .join("out");
    let per_unit_triple_dir = per_unit_root.join("aarch64-unknown-linux-musl");
    let target_unit_out = per_unit_triple_dir
        .join("debug")
        .join("build")
        .join("upstroke")
        .join("u1")
        .join("out");
    fs::create_dir_all(&host_unit_out).expect("host unit out dir");
    fs::create_dir_all(&target_unit_out).expect("target unit out dir");
    fs::write(per_unit_root.join(".rustc_info.json"), "{}").expect("root rustc_info");
    fs::write(per_unit_root.join("CACHEDIR.TAG"), CACHEDIR_TAG_BODY).expect("root cachedir tag");
    fs::write(per_unit_triple_dir.join("CACHEDIR.TAG"), CACHEDIR_TAG_BODY)
        .expect("triple cachedir tag");
    let per_unit_rlib = target_unit_out.join("libupstroke-abc.rlib");
    let per_unit_args = CrateUnderTest {
        rlib: per_unit_rlib.clone(),
        dependency_dirs: vec![target_unit_out.clone()],
    }
    .rustc_args();
    assert!(
        has_arg_pair(&per_unit_args, "--target", "aarch64-unknown-linux-musl"),
        "per-unit cross layout with CACHEDIR.TAG in triple dir must emit --target: \
         {per_unit_args:?}"
    );
    assert!(
        has_arg_pair(&per_unit_args, "-L", dependency_arg(&target_unit_out)),
        "per-unit cross layout must keep target unit out: {per_unit_args:?}"
    );
    assert!(
        has_arg_pair(&per_unit_args, "-L", dependency_arg(&host_unit_out)),
        "per-unit cross layout must emit host unit out for proc-macros: {per_unit_args:?}"
    );
    assert!(has_arg_pair(
        &per_unit_args,
        "--extern",
        extern_upstroke_arg(&per_unit_rlib)
    ));
}

#[test]
fn crate_under_test_rustc_args_handles_preexisting_target_root_with_only_rustc_info() {
    const CACHEDIR_TAG_BODY: &str = "Signature: 8a477f597d28d172789f06886806bc55\n";

    let tree = scratch_dir("rustc-args-preexisting-root");
    let scratch = tree.path();

    // Pre-existing classic target root holding only `.rustc_info.json` (no `CACHEDIR.TAG`),
    // while Cargo wrote `CACHEDIR.TAG` inside `<target-root>/<triple>/`.
    let classic_root = scratch.join("classic-preexisting");
    let classic_host_deps = classic_root.join("debug").join("deps");
    let classic_triple_dir = classic_root.join("x86_64-unknown-linux-musl");
    let classic_target_deps = classic_triple_dir.join("debug").join("deps");
    fs::create_dir_all(&classic_host_deps).expect("host deps dir");
    fs::create_dir_all(&classic_target_deps).expect("target deps dir");
    fs::write(classic_root.join(".rustc_info.json"), "{}").expect("root rustc_info");
    fs::write(classic_triple_dir.join("CACHEDIR.TAG"), CACHEDIR_TAG_BODY)
        .expect("triple cachedir tag");
    assert!(
        !classic_root.join("CACHEDIR.TAG").exists(),
        "pre-existing classic target root must omit CACHEDIR.TAG"
    );
    let classic_rlib = classic_target_deps.join("libupstroke-abc.rlib");
    let classic_args = CrateUnderTest {
        rlib: classic_rlib.clone(),
        dependency_dirs: vec![classic_target_deps.clone()],
    }
    .rustc_args();
    assert!(
        has_arg_pair(&classic_args, "--target", "x86_64-unknown-linux-musl"),
        "classic cross layout under rustc_info-only root must emit --target: {classic_args:?}"
    );
    assert!(
        has_arg_pair(&classic_args, "-L", dependency_arg(&classic_target_deps)),
        "classic cross layout under rustc_info-only root must keep target deps: {classic_args:?}"
    );
    assert!(
        has_arg_pair(&classic_args, "-L", dependency_arg(&classic_host_deps)),
        "classic cross layout under rustc_info-only root must emit host deps for proc-macros: \
         {classic_args:?}"
    );
    assert!(has_arg_pair(
        &classic_args,
        "--extern",
        extern_upstroke_arg(&classic_rlib)
    ));

    // Pre-existing per-unit target root holding only `.rustc_info.json` (no `CACHEDIR.TAG`),
    // while Cargo wrote `CACHEDIR.TAG` inside `<target-root>/<triple>/`.
    let per_unit_root = scratch.join("per-unit-preexisting");
    let host_unit_out = per_unit_root
        .join("debug")
        .join("build")
        .join("serde_derive")
        .join("u0")
        .join("out");
    let per_unit_triple_dir = per_unit_root.join("aarch64-unknown-linux-musl");
    let target_unit_out = per_unit_triple_dir
        .join("debug")
        .join("build")
        .join("upstroke")
        .join("u1")
        .join("out");
    fs::create_dir_all(&host_unit_out).expect("host unit out dir");
    fs::create_dir_all(&target_unit_out).expect("target unit out dir");
    fs::write(per_unit_root.join(".rustc_info.json"), "{}").expect("root rustc_info");
    fs::write(per_unit_triple_dir.join("CACHEDIR.TAG"), CACHEDIR_TAG_BODY)
        .expect("triple cachedir tag");
    assert!(
        !per_unit_root.join("CACHEDIR.TAG").exists(),
        "pre-existing per-unit target root must omit CACHEDIR.TAG"
    );
    let per_unit_rlib = target_unit_out.join("libupstroke-abc.rlib");
    let per_unit_args = CrateUnderTest {
        rlib: per_unit_rlib.clone(),
        dependency_dirs: vec![target_unit_out.clone()],
    }
    .rustc_args();
    assert!(
        has_arg_pair(&per_unit_args, "--target", "aarch64-unknown-linux-musl"),
        "per-unit cross layout under rustc_info-only root must emit --target: {per_unit_args:?}"
    );
    assert!(
        has_arg_pair(&per_unit_args, "-L", dependency_arg(&target_unit_out)),
        "per-unit cross layout under rustc_info-only root must keep target unit out: \
         {per_unit_args:?}"
    );
    assert!(
        has_arg_pair(&per_unit_args, "-L", dependency_arg(&host_unit_out)),
        "per-unit cross layout under rustc_info-only root must emit host unit out for \
         proc-macros: {per_unit_args:?}"
    );
    assert!(has_arg_pair(
        &per_unit_args,
        "--extern",
        extern_upstroke_arg(&per_unit_rlib)
    ));

    // Negative control: a triple-named host target root holding only `.rustc_info.json`
    // (no `CACHEDIR.TAG`) must still be recognized as a host root and omit `--target`.
    let host_triple_root = scratch.join("x86_64-unknown-linux-musl");
    let host_triple_deps = host_triple_root.join("debug").join("deps");
    fs::create_dir_all(&host_triple_deps).expect("host triple deps dir");
    fs::write(host_triple_root.join(".rustc_info.json"), "{}").expect("host root rustc_info");
    assert!(
        !host_triple_root.join("CACHEDIR.TAG").exists(),
        "triple-named host root must omit CACHEDIR.TAG"
    );
    let host_triple_rlib = host_triple_deps.join("libupstroke-abc.rlib");
    let host_triple_args = CrateUnderTest {
        rlib: host_triple_rlib.clone(),
        dependency_dirs: vec![host_triple_deps.clone()],
    }
    .rustc_args();
    assert!(
        !host_triple_args.iter().any(|arg| arg == "--target"),
        "triple-named host root holding only .rustc_info.json must omit --target: \
         {host_triple_args:?}"
    );
    assert!(
        has_arg_pair(&host_triple_args, "-L", dependency_arg(&host_triple_deps)),
        "triple-named host root must keep host deps: {host_triple_args:?}"
    );
    assert!(has_arg_pair(
        &host_triple_args,
        "--extern",
        extern_upstroke_arg(&host_triple_rlib)
    ));
}
