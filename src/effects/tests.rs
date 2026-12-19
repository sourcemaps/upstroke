// Allowlist placement: the funnel section of `effects/allowlist.toml`, which

#![allow(clippy::disallowed_methods, clippy::disallowed_types)]
#![forbid(clippy::disallowed_macros)]

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use super::census_domain::{CrateRoots, InventoryRefusal};
use super::{
    ALLOWLIST_TOML, CLIPPY_TOML, EFFECT_SITES_JSON, FUNNEL_MODULES_JSON, REGENERATE,
    RESIDUE_CLASSES_JSON, USED_GOVERNED_LINTS, WRAPPERS_TOML, governed_allows, normalize_lint,
    topology_modules_among,
};
use crate::rundir::scratch_tree::ScratchTree;
use crate::topology::effects::{EffectSiteId, effect_sites, effect_sites_json};

mod ci_workflow;
mod denylist;
mod fences;
mod macros;
mod modules;
mod tokens;

use ci_workflow::host_unit_complaints;
use denylist::{
    ENGINE_FACADE, EngineModule, FACADE_ALLOW_OF_306, engine_module_tree, governed_lints_in_use,
    items_beyond_declarations, recorded_allows,
};
use fences::file_level_denies;
use modules::is_the_literal_mod_tests_form;

mod policy;

use policy::host_conditional_paths;

mod classification;

use classification::checks;

pub(super) fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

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

pub(super) fn scanned_sources() -> Vec<(String, String)> {
    fn walk(dir: &Path, into: &mut Vec<PathBuf>) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        let mut paths: Vec<PathBuf> = entries.map(|e| e.expect("entry").path()).collect();
        paths.sort();
        for path in paths {
            if path.is_dir() {
                walk(&path, into);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                into.push(path);
            }
        }
    }
    let root = repo_root();
    let mut files = Vec::new();
    walk(&root.join("src"), &mut files);
    walk(&root.join("examples"), &mut files);
    assert!(files.len() > 30, "the walk found the tree: {}", files.len());
    files
        .into_iter()
        .map(|path| {
            let relative = path
                .strip_prefix(&root)
                .expect("under the manifest")
                .to_string_lossy()
                .replace('\\', "/");
            (relative, fs::read_to_string(&path).expect("read source"))
        })
        .collect()
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Allowlist {
    #[serde(default)]
    pub(super) funnel: Vec<AllowlistEntry>,
    #[serde(default)]
    pub(super) legacy: Vec<AllowlistEntry>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct AllowlistEntry {
    pub(super) path: String,
    #[serde(default)]
    pub(super) allows: Vec<String>,
    #[serde(default)]
    pub(super) expect_sites: usize,
    #[serde(default)]
    pub(super) absent: bool,
    pub(super) packet: String,
    #[serde(default)]
    pub(super) review: String,
    #[serde(default)]
    pub(super) legacy_effect: String,
    #[serde(default)]
    pub(super) shrinks_when: String,
}

pub(super) fn allowlist() -> Allowlist {
    let text =
        fs::read_to_string(repo_root().join(ALLOWLIST_TOML)).expect("effects/allowlist.toml");
    toml::from_str(&text).expect("the allowlist parses")
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ClippyToml {
    #[serde(default, rename = "disallowed-methods")]
    pub(super) disallowed_methods: Vec<DeniedPath>,
    #[serde(default, rename = "disallowed-types")]
    pub(super) disallowed_types: Vec<DeniedPath>,
    #[serde(default, rename = "disallowed-macros")]
    pub(super) disallowed_macros: Vec<DeniedPath>,
    #[serde(default, rename = "allow-expect-in-tests")]
    pub(super) allow_expect_in_tests: bool,
    #[serde(default, rename = "allow-panic-in-tests")]
    pub(super) allow_panic_in_tests: bool,
    #[serde(default, rename = "allow-print-in-tests")]
    pub(super) allow_print_in_tests: bool,
}

#[test]
fn clippy_toml_turns_the_allowances_on_and_gives_unwrap_none() {
    let clippy = denylist();
    assert!(
        clippy.allow_expect_in_tests,
        "§7 allows .expect( with a message in tests"
    );
    assert!(
        clippy.allow_panic_in_tests,
        "§7 allows panic! in a test's own assertion helpers"
    );
    assert!(clippy.allow_print_in_tests, "§7 allows printing from tests");
    let text = fs::read_to_string(repo_root().join(CLIPPY_TOML)).expect("clippy.toml");
    assert!(
        !text.contains("allow-unwrap-in-tests"),
        "§7: .unwrap() has no allowance -- it is denied everywhere, tests included"
    );
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct DeniedPath {
    pub(super) path: String,
    pub(super) reason: String,
    #[serde(default, rename = "allow-invalid")]
    pub(super) allow_invalid: bool,
}

impl ClippyToml {
    pub(super) fn all(&self) -> impl Iterator<Item = &DeniedPath> {
        self.disallowed_methods
            .iter()
            .chain(&self.disallowed_types)
            .chain(&self.disallowed_macros)
    }

    fn paths(&self) -> BTreeSet<&str> {
        self.all().map(|entry| entry.path.as_str()).collect()
    }
}

pub(super) fn denylist() -> ClippyToml {
    let text = fs::read_to_string(repo_root().join(CLIPPY_TOML)).expect("clippy.toml");
    denylist_from(&text)
}

pub(super) fn denylist_from(text: &str) -> ClippyToml {
    toml::from_str(text).expect("clippy.toml parses")
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Wrappers {
    pub(super) module: Vec<ModuleClassification>,
    pub(super) libc: LibcClassification,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ModuleClassification {
    pub(super) path: String,
    pub(super) crate_path: String,
    #[serde(default)]
    pub(super) funnel: Vec<String>,
    #[serde(default)]
    pub(super) effectful: Vec<String>,
    #[serde(default)]
    pub(super) effectful_unnameable: Vec<String>,
    #[serde(default)]
    pub(super) effect_free: Vec<String>,
    #[serde(default)]
    pub(super) shared: BTreeMap<String, usize>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct LibcClassification {
    pub(super) effect: Vec<String>,
    pub(super) not_an_effect: Vec<String>,
}

pub(super) fn wrappers() -> Wrappers {
    let text = fs::read_to_string(repo_root().join(WRAPPERS_TOML)).expect("effects/wrappers.toml");
    wrappers_from(&text)
}

pub(super) fn wrappers_from(text: &str) -> Wrappers {
    toml::from_str(text).expect("the wrapper classification parses")
}

#[test]
fn the_readiness_expectations_are_per_site_and_both_records_say_so() {
    const READINESS: &str = "src/agent/proc/test_support/readiness.rs";
    const LINT: &str = "clippy::disallowed_methods";
    const SITES: usize = 6;
    const DECISION: &str = "standards/02_standards_automated_baseline.md";
    const SPELLED: [&str; 8] = [
        "one", "two", "three", "four", "five", "six", "seven", "eight",
    ];
    let sites_in_words = SPELLED[SITES - 1];

    let source = fs::read_to_string(repo_root().join(READINESS)).expect("the readiness module");

    for lint in USED_GOVERNED_LINTS {
        let level = if *lint == LINT { "deny" } else { "forbid" };
        assert_eq!(
            crate::effects::lint_levels::file_level_lint_state(&source, lint),
            Some(level),
            "{READINESS} must {level} `{lint}` at file-module level: `deny` for the one lint its \
             per-site expectations narrow, where `forbid` is E0453 at each of them, and `forbid` \
             for every other, which nothing in the file lowers"
        );
    }

    let found = governed_allows(&source);
    let per_site: Vec<&crate::effects::GovernedAllow> =
        found.iter().filter(|allow| !allow.module_level).collect();
    assert_eq!(
        per_site.len(),
        SITES,
        "{READINESS} carries {} per-site governed attributes: {per_site:#?}",
        per_site.len()
    );
    assert!(
        found.len() == SITES,
        "a governed attribute at module level is a file-scope allowance and this file has \
         none: {found:#?}"
    );
    for allow in &per_site {
        assert_eq!(allow.keywords, ["expect"], "{READINESS}:{}", allow.line);
        assert_eq!(allow.written, [LINT], "{READINESS}:{}", allow.line);
        assert!(allow.reasoned, "{READINESS}:{} has no reason", allow.line);
    }
    let indices: BTreeSet<usize> = (1..=SITES)
        .filter(|index| source.contains(&format!("site {index} of {SITES}")))
        .collect();
    assert_eq!(
        indices,
        (1..=SITES).collect::<BTreeSet<usize>>(),
        "each expectation's reason names which of the {SITES} sites it is"
    );

    let list = allowlist();
    let row = list
        .funnel
        .iter()
        .find(|entry| entry.path == READINESS)
        .expect("the readiness row is in the funnel section");
    assert_eq!(row.allows, vec![LINT.to_owned()]);
    assert_eq!(row.expect_sites, SITES);

    let phrase = format!("five distinct denied paths across {sites_in_words} sites");
    let shouted = phrase.to_uppercase();
    let allowlist_text =
        fs::read_to_string(repo_root().join(ALLOWLIST_TOML)).expect("the allowlist");
    for (record, text, needle) in [
        (READINESS, source.as_str(), phrase.as_str()),
        (ALLOWLIST_TOML, allowlist_text.as_str(), shouted.as_str()),
    ] {
        for spelling in [text.to_owned(), text.replace('\n', "\r\n")] {
            assert!(
                spelling.lines().any(|line| line.contains(needle)),
                "{record} no longer states `{needle}` on a line of its own"
            );
        }
        assert!(
            text.contains(DECISION),
            "{record} does not cite `{DECISION}`, which is what admits the placement"
        );
    }

    assert!(
        repo_root().join(DECISION).is_file(),
        "`{DECISION}` is cited by both records and is not in the tree"
    );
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

fn extern_dependencies(dirs: &[PathBuf]) -> Vec<(String, PathBuf)> {
    let mut best: BTreeMap<String, (std::time::SystemTime, PathBuf)> = BTreeMap::new();
    let entries = dirs
        .iter()
        .filter_map(|dir| fs::read_dir(dir).ok())
        .flatten();
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let Some(stem) = name
            .strip_prefix("lib")
            .and_then(|n| n.strip_suffix(".rlib"))
        else {
            continue;
        };
        let Some((crate_name, _)) = stem.rsplit_once('-') else {
            continue;
        };
        if crate_name == "upstroke" {
            continue;
        }
        let stamp = path
            .metadata()
            .and_then(|meta| meta.modified())
            .unwrap_or(std::time::UNIX_EPOCH);
        let key = crate_name.replace('-', "_");
        if best.get(&key).is_none_or(|(seen, _)| stamp >= *seen) {
            best.insert(key, (stamp, path));
        }
    }
    best.into_iter()
        .map(|(name, (_, path))| (name, path))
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
    // #306 (`PR7-WRAPPERS-EMPTY-DOMAIN`) put `#![allow(clippy::disallowed_methods)]`
    // on `src/engine/mod.rs` so the v0.1 facade could call two conductor entry
    // points denied by path. A lint level is scoped by the module tree, so
    // that allow reached every module under `engine::topology` -- forty files,
    // none writing an attribute of its own -- and the placement scan could not
    // see it: `governed_allows` records what a file WRITES, and a child
    // exempted by inheritance writes nothing. What stopped it was
    // `#![deny(..)]` on `src/engine/topology.rs`, the one root every topology
    // child descends from. The facade's allow is gone since 2026-09-20
    // (`PR306-FACADE-INLINE-ESCAPE`: its entry points moved into the conductor
    // modules, and `the_engine_facade_allows_no_governed_lint_and_refuses_both_escape_routes`
    // holds that), and the root's deny stays: it is what keeps the topology
    // closed against an allow written above it, by the facade again or by
    // anything else, and an attribute somebody can delete is a weaker
    // guarantee than the absence of an allow ever was. So this test holds it
    // twice: lexically, from the two files, and executed, by compiling the
    // same shape -- an ancestor with the allow #306 wrote, a topology root
    // with this tree's deny, a child reaching one denied primitive per
    // governed lint -- against the real denylist, beside the shape without
    // the deny, which is what removing it would leave.
    const FACADE: &str = "src/engine/mod.rs";
    const TOPOLOGY_ROOT: &str = "src/engine/topology.rs";
    const GOVERNED: [&str; 3] = [
        "clippy::disallowed_methods",
        "clippy::disallowed_types",
        "clippy::disallowed_macros",
    ];
    const MODELLED_ANCESTOR_ALLOW: [&str; 1] = ["clippy::disallowed_methods"];

    let facade = fs::read_to_string(repo_root().join(FACADE)).expect(FACADE);
    let written_by_the_facade: BTreeSet<String> = governed_allows(&facade)
        .iter()
        .flat_map(|allow| allow.lints.iter().cloned())
        .collect();
    let allowed: BTreeSet<String> = MODELLED_ANCESTOR_ALLOW
        .iter()
        .filter_map(|lint| normalize_lint(lint))
        .map(str::to_owned)
        .collect();
    assert!(
        written_by_the_facade.is_subset(&allowed),
        "{FACADE} allows {written_by_the_facade:?}, which is more than the ancestor allow this \
         test models ({allowed:?}); the fixtures below would no longer show what the topology \
         root's deny is held against"
    );

    let topology = fs::read_to_string(repo_root().join(TOPOLOGY_ROOT)).expect(TOPOLOGY_ROOT);
    let denied: Vec<&str> = GOVERNED
        .iter()
        .copied()
        .filter(|lint| file_level_denies(&topology, lint))
        .collect();
    assert_eq!(
        denied, GOVERNED,
        "{TOPOLOGY_ROOT} no longer denies every governed lint at file level, so every module \
         under `engine::topology` inherits whatever a module above it allows -- as it inherited \
         {FACADE}'s allow on #306 -- and the placement scan cannot see it \
         (`PR7-WRAPPERS-EMPTY-DOMAIN`)"
    );
    let mut children = 0;
    for (path, source) in scanned_sources() {
        if !path.starts_with("src/engine/topology/") {
            continue;
        }
        children += 1;
        assert!(
            governed_allows(&source).is_empty(),
            "{path} allows a governed lint below the topology root's deny; that deny is the \
             guarantee this test holds and a child's allow re-opens it"
        );
    }
    assert!(children > 30, "only {children} topology children scanned");

    let tree = scratch_dir("facade");
    let scratch = tree.path();
    fs::write(
        scratch.join("facade-child.rs"),
        "pub fn probe(p: &std::path::Path) -> bool {\n\
         \x20   let _ = upstroke::util::write_text(p, \"x\");\n\
         \x20   println!(\"{}\", p.display());\n\
         \x20   p.exists()\n\
         }\n\
         pub fn takes(_command: std::process::Command) {}\n",
    )
    .expect("the child fixture");
    fs::write(
        scratch.join("facade-topology-open.rs"),
        "#[path = \"facade-child.rs\"]\npub mod child;\n",
    )
    .expect("the open topology fixture");
    fs::write(
        scratch.join("facade-topology-denying.rs"),
        format!(
            "#![deny({})]\n#[path = \"facade-child.rs\"]\npub mod child;\n",
            denied.join(", ")
        ),
    )
    .expect("the denying topology fixture");
    let facade_allow = format!("#![allow({})]\n", MODELLED_ANCESTOR_ALLOW.join(", "));
    let root = |allow: &str, topology_file: &str| {
        format!(
            "{allow}#[path = \"{topology_file}\"]\npub mod topology;\n\
             pub fn conductor(p: &std::path::Path) {{\n\
             \x20   let _ = upstroke::util::write_json(p, &1_u8);\n\
             }}\n"
        )
    };
    let codes = |diagnostics: &[(String, String)]| -> Vec<String> {
        let mut codes: Vec<String> = diagnostics.iter().map(|(code, _)| code.clone()).collect();
        codes.sort();
        codes
    };
    let naming = |diagnostics: &[(String, String)], needle: &str| -> usize {
        diagnostics
            .iter()
            .filter(|(_, message)| message.contains(needle))
            .count()
    };

    // No attribute anywhere: all four reaches are refused, so the fixture
    // sees everything the two shapes below can hide.
    let (ok, control) = lint_fixture(
        scratch,
        "facade_control",
        &root("", "facade-topology-open.rs"),
    );
    assert!(
        ok,
        "the control shape must compile with warnings only: {control:#?}"
    );
    assert_eq!(
        codes(&control),
        vec![
            "clippy::disallowed_macros",
            "clippy::disallowed_methods",
            "clippy::disallowed_methods",
            "clippy::disallowed_types",
        ],
        "{control:#?}"
    );
    assert_eq!(
        naming(&control, "upstroke::util::write_json"),
        1,
        "{control:#?}"
    );
    assert_eq!(
        naming(&control, "upstroke::util::write_text"),
        1,
        "{control:#?}"
    );

    // An ancestor's allow with nothing below it: the child's reach into a
    // denied wrapper goes unrefused, and no file wrote the allow that let it.
    let (ok, inherited) = lint_fixture(
        scratch,
        "facade_inherit",
        &root(&facade_allow, "facade-topology-open.rs"),
    );
    assert!(
        ok,
        "the inherited shape must compile with warnings only: {inherited:#?}"
    );
    assert_eq!(
        codes(&inherited),
        vec!["clippy::disallowed_macros", "clippy::disallowed_types"],
        "a module-level allow on an ancestor did not reach the topology child, so the deny \
         this test holds guards nothing: {inherited:#?}"
    );
    assert_eq!(
        naming(&inherited, "upstroke::util::write_text"),
        0,
        "{inherited:#?}"
    );

    // This tree's root under that ancestor: the root's deny makes the child's
    // three reaches build errors again, and the ancestor's own call stays
    // under the allow it wrote.
    let (ok, tree) = lint_fixture(
        scratch,
        "facade_tree",
        &root(&facade_allow, "facade-topology-denying.rs"),
    );
    assert!(
        !ok,
        "the topology root's deny must make the child's reach a build error: {tree:#?}"
    );
    assert_eq!(
        codes(&tree),
        vec![
            "clippy::disallowed_macros",
            "clippy::disallowed_methods",
            "clippy::disallowed_types",
        ],
        "{tree:#?}"
    );
    assert_eq!(
        naming(&tree, "upstroke::util::write_text"),
        1,
        "the topology child reached a denied wrapper under an ancestor's allow and was not \
         refused: {tree:#?}"
    );
    assert_eq!(
        naming(&tree, "upstroke::util::write_json"),
        0,
        "the ancestor's own call is what its allow is for: {tree:#?}"
    );
}

#[test]
fn every_child_the_engine_facade_declares_re_denies_or_records_what_it_inherits() {
    // #306, round 3 (`PR306-FACADE-ALLOW-ESCAPES-TO-SIBLINGS`): the guard
    // above holds the deny on `src/engine/topology.rs` and walks only the
    // files under it. `src/engine/mod.rs` declares nine other children, and a
    // lint level inherits into each of them just the same: when the facade
    // allowed `disallowed_methods`, `assembly`, `classify`, `options`,
    // `preflight` and `report` wrote no attribute, so they inherited the
    // allow, the placement scan recorded nothing, and the third review proved
    // it -- a `pub(super) fn` in `engine/assembly.rs` calling `std::fs::write`,
    // referenced from a production body of `engine::topology::integrate`,
    // passed clippy and the whole suite. So the boundary is walked from the
    // facade's own `mod` declarations, recursively, never from a list
    // (`engine_module_tree`): every module carries forward the allows in
    // effect at its parent, and for each lint it inherits it must deny that
    // lint at file level or write its own module-level allow that
    // `effects/allowlist.toml` records. The facade's allow is gone since
    // 2026-09-20, and the fences #306 wrote are held anyway, whatever the
    // facade writes: a module the facade declares itself states its own level
    // -- the whole three-lint fence the topology root wrote first, or a
    // recorded allow of its own -- so that the day an allow is written above
    // them again, by anyone, it reaches nothing. Then the review's witness is
    // compiled: an ancestor with the allow #306 wrote, a sibling reaching
    // `std::fs::write`, a denying topology module referencing the sibling --
    // open, the reach is unreported and the crate builds; fenced with the
    // attribute the children write, it is a build error again.
    const FACADE: &str = ENGINE_FACADE;
    const GOVERNED: [&str; 3] = [
        "clippy::disallowed_methods",
        "clippy::disallowed_types",
        "clippy::disallowed_macros",
    ];
    const SIBLING: &str = "pub(crate) fn r2_unrecorded_inherited_effect(\n\
         \x20   p: &std::path::Path,\n\
         ) -> std::io::Result<()> {\n\
         \x20   std::fs::write(p, b\"r2 effect\")\n\
         }\n";

    let governed = governed_lints_in_use();
    let list = allowlist();
    let recorded = recorded_allows(&list);

    let tree = engine_module_tree();
    let mut fenced: Vec<&str> = Vec::new();
    let mut recording: Vec<&str> = Vec::new();
    for module in &tree {
        let EngineModule {
            path,
            parent,
            inherited,
            own,
            denied,
            ..
        } = module;
        let rows = recorded.get(path.as_str());
        for lint in inherited {
            let records = own.contains(lint) && rows.is_some_and(|allows| allows.contains(lint));
            assert!(
                denied.contains(lint) || records,
                "{path}, declared by {parent}, neither denies `{lint}` at file level nor records its \
                 own allow of it in {ALLOWLIST_TOML}, so it is exempt by inheritance from {parent}'s \
                 allow and the placement scan cannot see it -- the third review's sibling witness \
                 (`PR306-FACADE-ALLOW-ESCAPES-TO-SIBLINGS`, #306); it writes {own:?} and the \
                 allowlist records {rows:?}"
            );
        }
        let declared_by_the_facade = parent == FACADE;
        if inherited.is_empty() && !declared_by_the_facade {
            continue;
        }
        if own.is_empty() {
            assert_eq!(
                denied, &governed,
                "{path}, declared by {parent}, writes no allow of its own, so it must carry the \
                 whole fence `src/engine/topology.rs` wrote first -- every governed lint denied at \
                 file level -- whether or not {parent} allows anything today: it inherits \
                 {inherited:?}, and a module that leans on its parent's level is exempt the day \
                 that level changes, which is what #306 did to it"
            );
            fenced.push(path);
        } else {
            assert!(
                rows.is_some_and(|allows| own.is_subset(allows)),
                "{path}, declared by {parent}, writes {own:?} and {ALLOWLIST_TOML} records {rows:?}"
            );
            recording.push(path);
        }
    }
    assert!(
        tree.len() > 40,
        "only {} modules walked from {FACADE}: {:?}",
        tree.len(),
        tree.iter().map(|module| &module.path).collect::<Vec<_>>()
    );
    assert!(
        fenced.len() > 1 && recording.len() > 1,
        "the walk from {FACADE} found {fenced:?} fenced and {recording:?} recording, which is not \
         the tree this guard was written against"
    );

    // The review's witness, compiled: a sibling reaching `std::fs::write`, a
    // topology module carrying the root's deny and referencing the sibling,
    // and an ancestor allowing what this tree's facade allowed on #306.
    let tree = scratch_dir("siblings");
    let scratch = tree.path();
    let fence = format!("#![deny({})]\n", GOVERNED.join(", "));
    fs::write(scratch.join("sibling-open.rs"), SIBLING).expect("the open sibling fixture");
    fs::write(
        scratch.join("sibling-fenced.rs"),
        format!("{fence}{SIBLING}"),
    )
    .expect("the fenced sibling fixture");
    fs::write(
        scratch.join("sibling-topology.rs"),
        format!(
            "{fence}pub fn park(p: &std::path::Path) -> bool {{\n\
             \x20   crate::sibling::r2_unrecorded_inherited_effect(p).is_ok()\n\
             }}\n"
        ),
    )
    .expect("the topology fixture");
    let facade_allow = FACADE_ALLOW_OF_306;
    let root_of = |allow: &str, sibling: &str| {
        format!(
            "{allow}#[path = \"{sibling}\"]\nmod sibling;\n\
             #[path = \"sibling-topology.rs\"]\npub mod topology;\n\
             pub fn conductor(p: &std::path::Path) {{\n\
             \x20   let _ = upstroke::util::write_json(p, &1_u8);\n\
             }}\n"
        )
    };
    let codes = |diagnostics: &[(String, String)]| -> Vec<String> {
        let mut codes: Vec<String> = diagnostics.iter().map(|(code, _)| code.clone()).collect();
        codes.sort();
        codes
    };
    let naming = |diagnostics: &[(String, String)], needle: &str| -> usize {
        diagnostics
            .iter()
            .filter(|(_, message)| message.contains(needle))
            .count()
    };

    // No attribute anywhere: the sibling's reach and the facade's own are
    // both reported, so the fixture sees what the two shapes below can hide.
    let (ok, control) = lint_fixture(scratch, "siblings_control", &root_of("", "sibling-open.rs"));
    assert!(
        ok,
        "the control shape must compile with warnings only: {control:#?}"
    );
    assert_eq!(
        codes(&control),
        vec!["clippy::disallowed_methods", "clippy::disallowed_methods"],
        "{control:#?}"
    );
    assert_eq!(naming(&control, "std::fs::write"), 1, "{control:#?}");
    assert_eq!(
        naming(&control, "upstroke::util::write_json"),
        1,
        "{control:#?}"
    );

    // The allow #306 wrote over an open sibling, the topology root denying: the
    // sibling's reach goes unreported, the crate builds, and no file wrote the
    // allow that let it -- the hole the third review executed.
    let (ok, hole) = lint_fixture(
        scratch,
        "siblings_inherited",
        &root_of(facade_allow, "sibling-open.rs"),
    );
    assert!(
        ok,
        "the inherited shape must compile with warnings only: {hole:#?}"
    );
    assert!(
        hole.is_empty(),
        "an allow above the open sibling did not reach it, so the fence this test holds guards \
         nothing: {hole:#?}"
    );

    // The same ancestor over this tree's sibling: it carries the fence the
    // children write, its reach is a build error again, and the ancestor's own
    // call stays under the allow it wrote.
    let (ok, tree) = lint_fixture(
        scratch,
        "siblings_fenced",
        &root_of(facade_allow, "sibling-fenced.rs"),
    );
    assert!(
        !ok,
        "the sibling's fence must make its reach a build error: {tree:#?}"
    );
    assert_eq!(
        codes(&tree),
        vec!["clippy::disallowed_methods"],
        "{tree:#?}"
    );
    assert_eq!(
        naming(&tree, "std::fs::write"),
        1,
        "the sibling reached a denied primitive under an ancestor's allow and was not refused: \
         {tree:#?}"
    );
    assert_eq!(
        naming(&tree, "upstroke::util::write_json"),
        0,
        "the ancestor's own call is what its allow is for: {tree:#?}"
    );
}

#[test]
fn the_engine_facade_allows_no_governed_lint_and_refuses_both_escape_routes() {
    use crate::effects::lint_levels::leading_inner_attributes;

    const INLINE_ROUTE: &str = "mod r3_inline_child {\n\
         \x20   pub(super) fn r3_inline_inherited_effect(\n\
         \x20       p: &std::path::Path,\n\
         \x20   ) -> std::io::Result<()> {\n\
         \x20       std::fs::write(p, b\"r3 inline effect\")\n\
         \x20   }\n\
         }\n";
    const DIRECT_ROUTE: &str = "fn r3_unclassified_facade_effect(\n\
         \x20   p: &std::path::Path,\n\
         ) -> std::io::Result<()> {\n\
         \x20   std::fs::write(p, b\"r3 facade effect\")\n\
         }\n";

    let governed = governed_lints_in_use();
    let tree = engine_module_tree();
    let by_path: BTreeMap<&str, &EngineModule> = tree
        .iter()
        .map(|module| (module.path.as_str(), module))
        .collect();

    let mut above_topology: BTreeSet<&str> = BTreeSet::new();
    let mut topology_modules = 0;
    for module in &tree {
        if topology_modules_among(&[module.path.as_str()]).is_empty() {
            continue;
        }
        topology_modules += 1;
        let mut at = module.parent.as_str();
        while let Some(parent) = by_path.get(at) {
            above_topology.insert(at);
            at = parent.parent.as_str();
        }
    }
    assert!(
        topology_modules > 30,
        "only {topology_modules} topology modules were walked from {ENGINE_FACADE}"
    );
    assert!(
        above_topology.contains(ENGINE_FACADE)
            && above_topology
                .iter()
                .any(|path| topology_modules_among(&[*path]).is_empty()),
        "the walk found no module outside the topology that a topology module descends from, \
         which is the one thing this test exists to hold: {above_topology:?}"
    );
    for path in &above_topology {
        let module = by_path.get(path).expect("a walked module");
        let written = governed_allows(&module.source);
        assert!(
            written.is_empty(),
            "{path} writes an allow of a governed lint, and a topology module descends from it. \
             Everything in that file -- a private fn, an inline `mod x {{ .. }}` at any depth -- is \
             visible to that topology module and covered by the allow, and nothing classifies \
             it: the two routes the fourth review of #306 executed \
             (`PR306-FACADE-INLINE-ESCAPE`). Move what needs the allow into a module that may \
             carry one; found {written:#?}"
        );
        assert!(
            module.in_effect().is_empty(),
            "{path} has {:?} allowed in effect by inheritance from {}, and a topology module \
             descends from it",
            module.in_effect(),
            module.parent
        );
    }
    for path in &above_topology {
        if !topology_modules_among(&[*path]).is_empty() {
            continue;
        }
        let module = by_path.get(path).expect("a walked module");
        let beyond = items_beyond_declarations(&module.source);
        assert!(
            beyond.is_empty(),
            "{path} holds something other than its leading attributes, `mod x;` declarations and \
             `use` re-exports, and a topology module descends from it. Whatever it holds is \
             visible to that topology module; an inline module, a function, a macro or an \
             `include!` can carry an allow that no scan of this file reads -- the review of \
             409a6138 brought one in through `include!` and one through a macro that substitutes \
             `mod` and `allow` (`PR309-FACADE-EXPANSION-ESCAPE`). Put it in a module this one \
             declares; found (line, item): {beyond:#?}"
        );
    }
    let facade = by_path
        .get(ENGINE_FACADE)
        .expect("the walk starts at the facade");
    assert_eq!(
        facade.denied, governed,
        "{ENGINE_FACADE} no longer denies every governed lint at file level. No walked module \
         stands above it, so without that deny its level -- and the level of every inline module \
         and item in it -- is whatever the crate root and the command line say"
    );

    let tree = scratch_dir("routes");
    let scratch = tree.path();
    let fence = format!("#![deny({})]\n", USED_GOVERNED_LINTS.join(", "));
    let header = leading_inner_attributes(&facade.source);
    assert!(
        header.contains("#![deny("),
        "the facade's leading attributes were read as {header:?}, which carries no deny; the \
         compiled shape below would not be this tree's"
    );
    let routes = [
        (
            "inline",
            INLINE_ROUTE,
            "crate::r3_inline_child::r3_inline_inherited_effect",
        ),
        (
            "direct",
            DIRECT_ROUTE,
            "crate::r3_unclassified_facade_effect",
        ),
    ];
    for (route, held_by_the_facade, reach) in routes {
        fs::write(
            scratch.join(format!("routes-topology-{route}.rs")),
            format!(
                "{fence}pub fn park(p: &std::path::Path) -> bool {{\n\
                 \x20   {reach}(p).is_ok()\n\
                 }}\n"
            ),
        )
        .expect("the topology fixture");
        let facade_of = |attributes: &str| {
            format!(
                "{attributes}\n{held_by_the_facade}\
                 #[path = \"routes-topology-{route}.rs\"]\npub mod topology;\n"
            )
        };
        let naming = |diagnostics: &[(String, String)]| -> usize {
            diagnostics
                .iter()
                .filter(|(code, message)| {
                    code == "clippy::disallowed_methods" && message.contains("std::fs::write")
                })
                .count()
        };

        let (ok, control) =
            lint_fixture(scratch, &format!("routes_{route}_control"), &facade_of(""));
        assert!(
            ok,
            "{route}: the control shape must compile with warnings only: {control:#?}"
        );
        assert_eq!(
            (control.len(), naming(&control)),
            (1, 1),
            "{route}: {control:#?}"
        );

        let (ok, hole) = lint_fixture(
            scratch,
            &format!("routes_{route}_under_the_allow_of_306"),
            &facade_of(FACADE_ALLOW_OF_306),
        );
        assert!(
            ok && hole.is_empty(),
            "{route}: the allow #306 wrote on the facade did not cover what the facade holds, so \
             the refusal below proves nothing: ok={ok} {hole:#?}"
        );

        let (ok, tree_shape) = lint_fixture(
            scratch,
            &format!("routes_{route}_this_tree"),
            &facade_of(header),
        );
        assert!(
            !ok,
            "{route}: under {ENGINE_FACADE}'s own attributes the reach must be a build error, and \
             the fixture built: {tree_shape:#?}"
        );
        assert_eq!(
            (tree_shape.len(), naming(&tree_shape)),
            (1, 1),
            "{route}: a topology module reached `std::fs::write` through what the facade holds \
             and was not refused for exactly that: {tree_shape:#?}"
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
    const PACKAGE: &str =
        "[package]\nname = \"fixture\"\nversion = \"0.1.0\"\nedition = \"2021\"\n";
    let fixture = |tag: &str, manifest: &str, build_file: bool| -> ScratchTree {
        let tree = scratch_dir(tag);
        fs::write(tree.path().join("Cargo.toml"), manifest).expect("the fixture's manifest");
        if build_file {
            fs::write(tree.path().join("build.rs"), "fn main() {}\n")
                .expect("the fixture's build script");
        }
        tree
    };
    let cases: [(&str, String, bool, Option<&str>); 10] = [
        ("host-unit-plain", PACKAGE.to_owned(), false, None),
        (
            "host-unit-build-file",
            PACKAGE.to_owned(),
            true,
            Some("build.rs"),
        ),
        (
            "host-unit-named-build",
            format!("{PACKAGE}build = \"gen.rs\"\n"),
            false,
            Some("[package] build = \"gen.rs\""),
        ),
        (
            "host-unit-build-disabled",
            format!("{PACKAGE}build = false\n"),
            true,
            None,
        ),
        (
            "host-unit-proc-macro",
            format!("{PACKAGE}\n[lib]\nproc-macro = true\n"),
            false,
            Some("proc-macro"),
        ),
        (
            "host-unit-proc-macro-underscore",
            format!("{PACKAGE}\n[lib]\nproc_macro = true\n"),
            false,
            Some("proc_macro"),
        ),
        (
            "host-unit-crate-type-proc-macro",
            format!("{PACKAGE}\n[lib]\ncrate-type = [\"proc-macro\"]\n"),
            false,
            Some("crate-type"),
        ),
        (
            "host-unit-crate-type-underscore-proc-macro",
            format!("{PACKAGE}\n[lib]\ncrate_type = [\"proc-macro\"]\n"),
            false,
            Some("crate_type"),
        ),
        (
            "host-unit-crate-type-library",
            format!("{PACKAGE}\n[lib]\ncrate-type = [\"cdylib\", \"rlib\"]\n"),
            false,
            None,
        ),
        (
            "host-unit-workspace",
            format!("{PACKAGE}\n[workspace]\n"),
            false,
            Some("workspace"),
        ),
    ];
    for (tag, manifest, build_file, cause) in cases {
        let tree = fixture(tag, &manifest, build_file);
        let complaints = host_unit_complaints(tree.path());
        match cause {
            None => assert!(
                complaints.is_empty(),
                "{tag}: the package declares no host unit, yet: {complaints:?}"
            ),
            Some(cause) => {
                assert_eq!(
                    complaints.len(),
                    1,
                    "{tag}: one host unit, so one complaint naming `{cause}`: {complaints:?}"
                );
                assert!(
                    complaints.iter().all(|complaint| complaint.contains(cause)),
                    "{tag}: the complaint does not name `{cause}`: {complaints:?}"
                );
            }
        }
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

    use super::ci_model::{AGGREGATE_JOB, CI_WORKFLOW};
    use super::scratch_dir;
    use super::workflow::{ci_workflow_text, field, field_names, parse_workflow, scalar, steps_of};

    const HOSTED: &str = "TEST_WINDOWS_HOSTED_RESULT";
    const NOT_SUCCESS: [&str; 4] = ["failure", "cancelled", "skipped", "abandoned"];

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
            variables.contains(HOSTED) && variables.len() > 1,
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

        let mut wrong = Vec::new();
        let heavy_gates: Vec<&str> = gates
            .iter()
            .copied()
            .filter(|name| {
                name.ends_with("_RESULT")
                    && *name != "CLASSIFY_RESULT"
                    && *name != "FINDINGS_GATES_RESULT"
            })
            .collect();
        assert!(
            heavy_gates.contains(&HOSTED) && heavy_gates.len() > 1,
            "the aggregate does not read the hosted Windows shards and sibling heavy gates: \
             {heavy_gates:?}"
        );

        for (event, mode) in [
            ("merge_group", "full"),
            ("push", "full"),
            ("pull_request", "full"),
            ("pull_request", ""),
            ("pull_request", "unknown"),
        ] {
            let mut env: Vec<(&str, &str)> = vec![
                ("EVENT_NAME", event),
                ("CLASSIFY_MODE", mode),
                ("CLASSIFY_RESULT", "success"),
                ("FINDINGS_GATES_RESULT", "skipped"),
            ];
            for gate in &heavy_gates {
                env.push((*gate, "success"));
            }
            if !passes(&env) {
                wrong.push(format!(
                    "event={event} mode={mode}: classify and every heavy gate succeeded, but the \
                     aggregate failed"
                ));
            }
            for result in NOT_SUCCESS {
                let mut bad = env.clone();
                bad[2].1 = result;
                if passes(&bad) {
                    wrong.push(format!(
                        "event={event} mode={mode}: CLASSIFY_RESULT={result} passed the aggregate"
                    ));
                }
            }
            for gate in &heavy_gates {
                for result in NOT_SUCCESS {
                    let mut bad = env.clone();
                    for (k, v) in &mut bad {
                        if k == gate {
                            *v = result;
                        }
                    }
                    if passes(&bad) {
                        wrong.push(format!(
                            "event={event} mode={mode}: `{gate}` was `{result}` and every other \
                             gate succeeded: the aggregate passed"
                        ));
                    }
                }
            }
        }

        for event in ["merge_group", "push"] {
            let mut env: Vec<(&str, &str)> = vec![
                ("EVENT_NAME", event),
                ("CLASSIFY_MODE", "findings_only"),
                ("CLASSIFY_RESULT", "success"),
                ("FINDINGS_GATES_RESULT", "success"),
            ];
            for gate in &heavy_gates {
                env.push((*gate, "skipped"));
            }
            if passes(&env) {
                wrong.push(format!(
                    "event={event} with CLASSIFY_MODE=findings_only and skipped heavy gates \
                     passed the aggregate"
                ));
            }
        }

        let mut fast_env: Vec<(&str, &str)> = vec![
            ("EVENT_NAME", "pull_request"),
            ("CLASSIFY_MODE", "findings_only"),
            ("CLASSIFY_RESULT", "success"),
            ("FINDINGS_GATES_RESULT", "success"),
        ];
        for gate in &heavy_gates {
            fast_env.push((*gate, "skipped"));
        }
        if !passes(&fast_env) {
            wrong.push(
                "findings_only pull_request with classify+findings-gates green and heavy gates \
                 skipped failed the aggregate"
                    .to_owned(),
            );
        }
        for result in NOT_SUCCESS {
            let mut bad_classify = fast_env.clone();
            bad_classify[2].1 = result;
            if passes(&bad_classify) {
                wrong.push(format!(
                    "findings_only pull_request: CLASSIFY_RESULT={result} passed the aggregate"
                ));
            }
            let mut bad_fg = fast_env.clone();
            bad_fg[3].1 = result;
            if passes(&bad_fg) {
                wrong.push(format!(
                    "findings_only pull_request: FINDINGS_GATES_RESULT={result} passed the \
                     aggregate"
                ));
            }
        }
        for gate in &heavy_gates {
            for result in ["failure", "cancelled", "abandoned"] {
                let mut bad = fast_env.clone();
                for (k, v) in &mut bad {
                    if k == gate {
                        *v = result;
                    }
                }
                if passes(&bad) {
                    wrong.push(format!(
                        "findings_only pull_request: `{gate}` was `{result}` and passed the \
                         aggregate"
                    ));
                }
            }
        }
        assert!(
            wrong.is_empty(),
            "the aggregate does not enforce the full and findings_only gate contracts:\n{}",
            wrong.join("\n")
        );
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

pub(crate) struct CrateUnderTest {
    pub(crate) rlib: PathBuf,
    pub(crate) dependency_dirs: Vec<PathBuf>,
}

impl CrateUnderTest {
    pub(crate) fn rustc_args(&self) -> Vec<OsString> {
        let explicit = explicit_target_context(&self.rlib);
        let host_dirs = explicit
            .as_ref()
            .and_then(|context| context.host_profile.as_deref())
            .map_or_else(Vec::new, |host_profile| {
                self.host_dependency_dirs(host_profile)
            });
        let target_slots = usize::from(explicit.is_some()) * 2;
        let search_slots = 2 * (self.dependency_dirs.len() + host_dirs.len());
        let mut args = Vec::with_capacity(target_slots + search_slots + 2);
        if let Some(context) = explicit {
            args.push(OsString::from("--target"));
            args.push(context.triple.to_os_string());
        }
        for dir in self.dependency_dirs.iter().chain(&host_dirs) {
            let mut search = OsString::from("dependency=");
            search.push(dir);
            args.push(OsString::from("-L"));
            args.push(search);
        }
        let mut upstroke = OsString::from("upstroke=");
        upstroke.push(&self.rlib);
        args.push(OsString::from("--extern"));
        args.push(upstroke);
        args
    }

    fn host_dependency_dirs(&self, host_profile: &Path) -> Vec<PathBuf> {
        let existing: BTreeSet<&Path> = self.dependency_dirs.iter().map(PathBuf::as_path).collect();
        let mut dirs = Vec::new();
        let host_deps = host_profile.join("deps");
        if host_deps.is_dir() && !existing.contains(host_deps.as_path()) {
            dirs.push(host_deps);
        }
        let host_build = host_profile.join("build");
        if host_build.is_dir() {
            for out in unit_out_dirs(&host_build) {
                if !existing.contains(out.as_path()) {
                    dirs.push(out);
                }
            }
        }
        dirs
    }
}

struct ExplicitTargetContext<'a> {
    triple: &'a OsStr,
    host_profile: Option<PathBuf>,
}

fn explicit_target_context(rlib: &Path) -> Option<ExplicitTargetContext<'_>> {
    let profile_dir = profile_dir_of(rlib)?;
    let profile_name = profile_dir.file_name()?;
    let candidate_dir = profile_dir
        .parent()
        .filter(|dir| !dir.as_os_str().is_empty())?;
    let target_root = candidate_dir
        .parent()
        .filter(|dir| !dir.as_os_str().is_empty());
    let parent_is_cargo_root = target_root.is_some_and(is_cargo_target_root);
    let candidate_is_host_root =
        has_rustc_info(candidate_dir) || (has_cachedir_tag(candidate_dir) && !parent_is_cargo_root);
    if candidate_is_host_root {
        return None;
    }
    let triple = candidate_dir.file_name()?;
    let is_explicit = parent_is_cargo_root || triple.to_str().is_some_and(looks_like_target_triple);
    if !is_explicit {
        return None;
    }
    Some(ExplicitTargetContext {
        triple,
        host_profile: target_root.map(|root| root.join(profile_name)),
    })
}

fn profile_dir_of(rlib: &Path) -> Option<&Path> {
    let dir = rlib.parent()?;
    let dir_name = dir.file_name()?;
    if dir_name == "deps" {
        return dir.parent();
    }
    if dir_name == "out" {
        let unit = dir.parent()?;
        unit.file_name()?;
        let package = unit.parent()?;
        package.file_name()?;
        let build = package.parent()?;
        if build.file_name()? == "build" {
            return build.parent();
        }
    }
    None
}

fn has_rustc_info(dir: &Path) -> bool {
    dir.join(".rustc_info.json").is_file()
}

fn has_cachedir_tag(dir: &Path) -> bool {
    dir.join("CACHEDIR.TAG").is_file()
}

fn is_cargo_target_root(dir: &Path) -> bool {
    has_rustc_info(dir) || has_cachedir_tag(dir)
}

fn looks_like_target_triple(name: &str) -> bool {
    let mut segments = name.split('-');
    let (Some(arch), Some(vendor), Some(os), env, None) = (
        segments.next(),
        segments.next(),
        segments.next(),
        segments.next(),
        segments.next(),
    ) else {
        return false;
    };
    let valid_segment = |segment: &str| {
        !segment.is_empty()
            && segment
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
    };
    if !valid_segment(arch)
        || !valid_segment(vendor)
        || !valid_segment(os)
        || env.is_some_and(|env| !valid_segment(env))
    {
        return false;
    }
    is_recognized_arch(arch) && is_recognized_os(os)
}

fn is_recognized_arch(arch: &str) -> bool {
    const EXACT: &[&str] = &[
        "arm", "i386", "i486", "i586", "i686", "s390x", "wasm32", "wasm64",
    ];
    const PREFIXES: &[&str] = &[
        "x86_64",
        "aarch64",
        "arm64",
        "armeb",
        "armv",
        "loongarch",
        "mips",
        "powerpc",
        "riscv32",
        "riscv64",
        "sparc",
        "thumbv",
    ];
    EXACT.contains(&arch) || PREFIXES.iter().any(|prefix| arch.starts_with(prefix))
}

fn is_recognized_os(os: &str) -> bool {
    const KNOWN_OS: &[&str] = &[
        "aix",
        "android",
        "darwin",
        "dragonfly",
        "emscripten",
        "freebsd",
        "fuchsia",
        "haiku",
        "hermit",
        "hurd",
        "illumos",
        "ios",
        "linux",
        "netbsd",
        "none",
        "openbsd",
        "redox",
        "solaris",
        "tvos",
        "uefi",
        "visionos",
        "wasi",
        "watchos",
        "windows",
    ];
    KNOWN_OS.contains(&os)
}

pub(crate) fn crate_under_test() -> CrateUnderTest {
    let exe = std::env::current_exe().expect("the test executable");
    let beside = exe
        .parent()
        .expect("the test executable is in a directory")
        .to_path_buf();
    if let Some(rlib) = newest_upstroke_rlib(&[beside.as_path()]) {
        return CrateUnderTest {
            rlib,
            dependency_dirs: vec![beside],
        };
    }
    let Some(package) = per_unit_package(&beside) else {
        panic!(
            "no libupstroke-*.rlib beside the test executable in {}, and that directory is not a \
             per-unit `<package>/<unit>/out` directory with `<unit>/fingerprint` beside it, so no \
             other layout was searched. A `cargo test --lib` build compiles no rlib of the \
             library; `cargo build` or `cargo test --all-targets` does",
            beside.display()
        );
    };
    let build = package
        .parent()
        .expect("a per-unit package directory is in the build directory");
    let dependency_dirs = unit_out_dirs(build);
    let own: Vec<&Path> = dependency_dirs
        .iter()
        .filter(|out| out.parent().and_then(Path::parent) == Some(package))
        .map(PathBuf::as_path)
        .collect();
    let Some(rlib) = newest_upstroke_rlib(&own) else {
        panic!(
            "no libupstroke-*.rlib beside the test executable in {}, nor in any of the {} unit \
             output directories {} of its package. A `cargo test --lib` build compiles no rlib of \
             the library; `cargo build` or `cargo test --all-targets` does",
            beside.display(),
            own.len(),
            package.join("*").join("out").display()
        );
    };
    CrateUnderTest {
        rlib,
        dependency_dirs,
    }
}

fn per_unit_package(beside: &Path) -> Option<&Path> {
    if beside.file_name()? != "out" {
        return None;
    }
    let unit = beside.parent()?;
    if !unit.join("fingerprint").is_dir() {
        return None;
    }
    unit.parent()
}

fn unit_out_dirs(build: &Path) -> Vec<PathBuf> {
    let packages = fs::read_dir(build)
        .unwrap_or_else(|error| panic!("the build directory {}: {error}", build.display()));
    let mut dirs = Vec::new();
    for package in packages.flatten() {
        let Ok(units) = fs::read_dir(package.path()) else {
            continue;
        };
        for unit in units.flatten() {
            let out = unit.path().join("out");
            if out.is_dir() {
                dirs.push(out);
            }
        }
    }
    dirs.sort();
    dirs
}

fn newest_upstroke_rlib(dirs: &[&Path]) -> Option<PathBuf> {
    let mut rlibs: Vec<(std::time::SystemTime, PathBuf)> = Vec::new();
    for dir in dirs {
        let entries = fs::read_dir(dir)
            .unwrap_or_else(|error| panic!("the artifact directory {}: {error}", dir.display()));
        rlibs.extend(entries.filter_map(|entry| {
            let path = entry.ok()?.path();
            let name = path.file_name()?.to_str()?;
            (name.starts_with("libupstroke-") && name.ends_with(".rlib")).then(|| {
                let stamp = path
                    .metadata()
                    .and_then(|meta| meta.modified())
                    .unwrap_or(std::time::UNIX_EPOCH);
                (stamp, path)
            })
        }));
    }
    rlibs.sort();
    rlibs.pop().map(|(_, rlib)| rlib)
}

/// A scratch tree for one test, guarded by the token that authorises its
/// deletion.
///
/// The helper here built `temp_dir()/upstroke-effects-<tag>-<pid>` and pre-cleaned it with a
/// discarded `remove_dir_all` before it had any claim on the name, then
/// returned a root nothing reclaimed (`PR64-CLEANUP-003-SCRATCH-PRECLEAN`,
/// `PR7-SCRATCH-FIXTURE-LEAK`). `acquire` refuses an occupied root rather
/// than emptying it, keys on a ULID no recycled pid can supply, and
/// reclaims on drop.
///
/// **Bind the guard to a live local**: `let _ = scratch_dir("x")` drops it at the
/// end of that statement and deletes the fixture.
pub(super) fn scratch_dir(tag: &str) -> ScratchTree {
    let parent = std::env::temp_dir();
    match crate::rundir::scratch_tree::acquire(&parent, tag) {
        Ok(tree) => tree,
        Err(refusal) => panic!(
            "a scratch tree for `{tag}` under {}: {refusal:?}",
            parent.display()
        ),
    }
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

    let parsed: serde_json::Value = serde_json::from_str(&on_disk).expect("the record parses");
    assert_eq!(
        parsed["sites_checked"].as_u64().expect("a count"),
        EffectSiteId::all().len() as u64,
        "the record must cover the whole inventory; a record over a corner of it          would report agreement it never looked for"
    );
    let disagreements: Vec<&str> = parsed["disagreements"]
        .as_array()
        .expect("an array")
        .iter()
        .map(|entry| entry["site"].as_str().expect("a site name"))
        .collect();
    assert_eq!(
        disagreements,
        [
            "Worktree.CreateExecutionRoot",
            "Worktree.RemoveExecutionRoot",
            "Worktree.WriteIntent",
            "Worktree.Add",
            "Worktree.Verify",
            "Worktree.Remove",
            "Worktree.RemoveIntent",
            "Worktree.WriteStagingIntent",
            "Worktree.AddStaging",
            "Worktree.RemoveStaging",
            "Worktree.RemoveStagingIntent",
            "Snapshot.WriteIntent",
            "Snapshot.Add",
            "Snapshot.Remove",
            "Snapshot.RemoveIntent",
            "Ref.CreateIntegration",
            "Ref.CompareAndSwapIntegration",
            "Ref.CreateCandidates",
            "Ref.DeleteCandidatesRef",
            "Ref.PinCandidatePrepared",
            "Ref.DeleteCandidatePin",
            "Ref.PinPrepared",
            "Ref.DeletePreparedPin",
            "Object.CandidateStage",
            "Object.CandidateWriteTree",
            "Object.SnapshotCommitTree",
            "Object.CandidateCommitTree",
            "Object.ProposalCherryPick",
            "Object.RepairMaterialize",
            "RunDir.CreatePublicDir",
            "RunDir.StageMarker",
            "RunDir.PublishMarker",
            "RunDir.RemoveMarker",
            "RunDir.CreatePrivateDir",
            "RunDir.StageOwnerRecord",
            "RunDir.PublishOwnerRecord",
            "RunDir.StageCommitRecord",
            "RunDir.PublishCommitRecord",
            "RunDir.WritePlan",
            "RunDir.WriteReport",
            "RunDir.WriteQuestionPayload",
            "RunDir.RemovePrivateHusk",
            "RunDir.RemovePublicHusk",
            "Answer.StageWrite",
            "Answer.PublishRename",
            "Answer.Ingest",
            "Lock.AcquireRun",
            "Lock.AcquireWorktree",
            "Lock.ProbeCleanupExclusive",
            "Lock.Release",
            "Lock.CreateWorktreeLockFile",
            "Lock.ObserveCleanupHold",
            "Report.Write",
            "Container.WriteIntent",
            "Container.Create",
            "Container.Start",
            "Container.MountGitView",
            "Container.Stop",
            "Container.Remove",
            "Container.UnmountGitView",
            "Container.RemoveIntent",
        ],
        "the set of sites whose funnel bodies are not where the inventory says \
         moved. Each one is a claim a gate report carries about this tree."
    );
    let sites_by_name: BTreeMap<String, EffectSiteId> = EffectSiteId::all()
        .into_iter()
        .map(|site| (site.name(), site))
        .collect();
    for entry in parsed["disagreements"].as_array().expect("an array") {
        let name = entry["site"].as_str().expect("a site name");
        let site = sites_by_name[name];
        assert_eq!(entry["inventory_module"], site.module());
        assert_eq!(entry["funnel_module"], artifacts::funnel_module(site));
        assert_ne!(
            entry["inventory_module"], entry["funnel_module"],
            "disagreement entry {name} must record a genuine module difference"
        );
    }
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
    let elsewhere = std::env::temp_dir().join("upstroke-not-this-package");
    let _ = crate::effects::census_domain::declared_whole_file_test_modules(&elsewhere, &[]);
}

#[test]
fn the_cfg_census_resolves_module_directories_through_the_target_inventory() {
    modules::the_cfg_census_resolves_module_directories_through_the_target_inventory();
}

#[test]
fn the_crate_roots_come_from_the_manifest_and_an_arbitrary_bin_path_is_one() {
    use crate::effects::census_domain::{CrateRoots, InventoryRefusal, module_directory};

    fn by_stem(file: &Path) -> PathBuf {
        let parent = file.parent().expect("a directory").to_path_buf();
        let stem = file.file_stem().expect("a name");
        if stem == "mod" || stem == "lib" || stem == "main" {
            parent
        } else {
            parent.join(stem)
        }
    }

    let tree = scratch_dir("inventory");
    let scratch = tree.path();
    fs::write(
        scratch.join("Cargo.toml"),
        "[package]\n\
         name = \"upstroke-inventory-fixture\"\n\
         version = \"0.0.0\"\n\
         edition = \"2021\"\n\
         \n\
         [lib]\n\
         path = \"src/lib.rs\"\n\
         \n\
         [[bin]]\n\
         name = \"odd\"\n\
         path = \"src/tools/odd.rs\"\n\
         \n\
         [[bin]]\n\
         name = \"nested\"\n\
         path = \"src/deep/nest/main.rs\"\n\
         \n\
         [workspace]\n",
    )
    .expect("the fixture manifest");

    let inventory = crate_roots_of(scratch).expect("cargo reads the fixture manifest");
    assert_eq!(inventory.package_dir(), scratch);
    assert_eq!(
        inventory.roots().collect::<Vec<_>>(),
        vec![
            scratch.join("src/deep/nest/main.rs").as_path(),
            scratch.join("src/lib.rs").as_path(),
            scratch.join("src/tools/odd.rs").as_path(),
        ],
        "the inventory is exactly the manifest's three targets"
    );

    for (file, owns, stem_says) in [
        ("src/tools/odd.rs", "src/tools", "src/tools/odd"),
        ("src/deep/nest/main.rs", "src/deep/nest", "src/deep/nest"),
        ("src/a/lib.rs", "src/a/lib", "src/a"),
    ] {
        let declared_in = scratch.join(file);
        assert_eq!(
            module_directory(&inventory, &declared_in),
            Ok(scratch.join(owns)),
            "`{file}` owns `{owns}`"
        );
        assert_eq!(
            by_stem(&declared_in),
            scratch.join(stem_says),
            "the stem rule's answer for `{file}` is recorded, not guessed"
        );
    }
    let disagreements = ["src/tools/odd.rs", "src/a/lib.rs"]
        .into_iter()
        .filter(|file| {
            let declared_in = scratch.join(file);
            module_directory(&inventory, &declared_in) != Ok(by_stem(&declared_in))
        })
        .count();
    assert_eq!(
        disagreements, 2,
        "the manifest and the stem rule must disagree on the arbitrary bin path and on the \
         nested `lib.rs`, or this control measures nothing"
    );

    let missing = scratch.join("no-such-package");
    assert!(
        matches!(
            crate_roots_of(&missing),
            Err(InventoryRefusal::Failed { .. })
        ),
        "a manifest that does not exist is a refusal, not an empty inventory"
    );
    let manifest = scratch.join("Cargo.toml");
    let refusals: Vec<InventoryRefusal> = [
        "this is not json",
        "{}",
        "{\"packages\":[]}",
        "{\"packages\":[{\"manifest_path\":\"/somewhere/else/Cargo.toml\",\"targets\":[{\"src_path\":\"/somewhere/else/src/lib.rs\"}]}]}",
        "{\"packages\":[{\"manifest_path\":\"PLACEHOLDER\",\"targets\":[]}]}",
        "{\"packages\":[{\"manifest_path\":\"PLACEHOLDER\",\"targets\":[{\"name\":\"x\"}]}]}",
    ]
    .into_iter()
    .map(|document| {
        let document = document.replace(
            "PLACEHOLDER",
            &manifest.display().to_string().replace('\\', "\\\\"),
        );
        CrateRoots::from_metadata_json(&document, &manifest).expect_err("this document is refused")
    })
    .collect();
    assert!(
        matches!(refusals[0], InventoryRefusal::Unreadable { .. }),
        "{:?}",
        refusals[0]
    );
    assert!(
        matches!(refusals[1], InventoryRefusal::Unreadable { .. }),
        "{:?}",
        refusals[1]
    );
    assert!(
        matches!(refusals[2], InventoryRefusal::NoPackage { .. }),
        "{:?}",
        refusals[2]
    );
    assert!(
        matches!(refusals[3], InventoryRefusal::NoPackage { .. }),
        "a document describing a different package is refused rather than adopted: {:?}",
        refusals[3]
    );
    assert!(
        matches!(refusals[4], InventoryRefusal::NoTargets { .. }),
        "{:?}",
        refusals[4]
    );
    assert!(
        matches!(refusals[5], InventoryRefusal::Unreadable { .. }),
        "a target with no `src_path` is unreadable rather than skipped: {:?}",
        refusals[5]
    );
    for refusal in &refusals {
        assert!(
            refusal.to_string().contains("cargo metadata")
                || refusal.to_string().contains("declares no target"),
            "the refusal names the authority it could not reach: {refusal}"
        );
    }

    let live = crate::effects::tests::crate_roots();
    assert_eq!(live.package_dir(), repo_root().as_path());
    assert_eq!(
        live.roots().collect::<Vec<_>>(),
        vec![
            repo_root().join("examples/probe.rs").as_path(),
            repo_root().join("src/lib.rs").as_path(),
            repo_root().join("src/main.rs").as_path(),
        ],
        "this package's exact target inventory"
    );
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

fn has_arg_pair(args: &[OsString], flag: &str, value: impl AsRef<OsStr>) -> bool {
    let flag = OsStr::new(flag);
    let value = value.as_ref();
    args.windows(2)
        .any(|pair| matches!(pair, [a, b] if a.as_os_str() == flag && b.as_os_str() == value))
}

fn dependency_arg(dir: &Path) -> OsString {
    let mut value = OsString::from("dependency=");
    value.push(dir);
    value
}

fn extern_upstroke_arg(rlib: &Path) -> OsString {
    let mut value = OsString::from("upstroke=");
    value.push(rlib);
    value
}

#[test]
fn crate_under_test_rustc_args_omits_target_for_host_and_hyphenated_target_roots() {
    let host_deps = PathBuf::from("root").join("debug").join("deps");
    let host_rlib = host_deps.join("libupstroke-abc.rlib");
    let host_args = CrateUnderTest {
        rlib: host_rlib.clone(),
        dependency_dirs: vec![host_deps.clone()],
    }
    .rustc_args();
    assert!(
        !host_args.iter().any(|arg| arg == "--target"),
        "host classic layout must omit --target: {host_args:?}"
    );
    assert!(has_arg_pair(&host_args, "-L", dependency_arg(&host_deps)));
    assert!(has_arg_pair(
        &host_args,
        "--extern",
        extern_upstroke_arg(&host_rlib)
    ));

    let custom_deps = PathBuf::from("iso-release-d0-20261216")
        .join("debug")
        .join("deps");
    let custom_rlib = custom_deps.join("libupstroke-abc.rlib");
    let custom_args = CrateUnderTest {
        rlib: custom_rlib.clone(),
        dependency_dirs: vec![custom_deps.clone()],
    }
    .rustc_args();
    assert!(
        !custom_args.iter().any(|arg| arg == "--target"),
        "hyphenated custom target root must omit --target: {custom_args:?}"
    );
    assert!(has_arg_pair(
        &custom_args,
        "-L",
        dependency_arg(&custom_deps)
    ));
    assert!(has_arg_pair(
        &custom_args,
        "--extern",
        extern_upstroke_arg(&custom_rlib)
    ));
}

#[test]
fn crate_under_test_rustc_args_emits_target_for_explicit_classic_layouts() {
    let musl_deps = PathBuf::from("root")
        .join("x86_64-unknown-linux-musl")
        .join("debug")
        .join("deps");
    let musl_rlib = musl_deps.join("libupstroke-abc.rlib");
    let musl_args = CrateUnderTest {
        rlib: musl_rlib.clone(),
        dependency_dirs: vec![musl_deps.clone()],
    }
    .rustc_args();
    assert!(
        has_arg_pair(&musl_args, "--target", "x86_64-unknown-linux-musl"),
        "explicit 4-segment target layout must emit --target: {musl_args:?}"
    );
    assert!(has_arg_pair(&musl_args, "-L", dependency_arg(&musl_deps)));
    assert!(has_arg_pair(
        &musl_args,
        "--extern",
        extern_upstroke_arg(&musl_rlib)
    ));

    let darwin_deps = PathBuf::from("root")
        .join("aarch64-apple-darwin")
        .join("debug")
        .join("deps");
    let darwin_rlib = darwin_deps.join("libupstroke-abc.rlib");
    let darwin_args = CrateUnderTest {
        rlib: darwin_rlib.clone(),
        dependency_dirs: vec![darwin_deps.clone()],
    }
    .rustc_args();
    assert!(
        has_arg_pair(&darwin_args, "--target", "aarch64-apple-darwin"),
        "explicit 3-segment target layout must emit --target: {darwin_args:?}"
    );
    assert!(has_arg_pair(
        &darwin_args,
        "-L",
        dependency_arg(&darwin_deps)
    ));
    assert!(has_arg_pair(
        &darwin_args,
        "--extern",
        extern_upstroke_arg(&darwin_rlib)
    ));
}

#[test]
fn crate_under_test_rustc_args_handles_host_and_explicit_per_unit_layouts() {
    let host_out = PathBuf::from("root")
        .join("debug")
        .join("build")
        .join("upstroke")
        .join("u1")
        .join("out");
    let host_rlib = host_out.join("libupstroke-abc.rlib");
    let host_args = CrateUnderTest {
        rlib: host_rlib.clone(),
        dependency_dirs: vec![host_out.clone()],
    }
    .rustc_args();
    assert!(
        !host_args.iter().any(|arg| arg == "--target"),
        "host per-unit layout must omit --target: {host_args:?}"
    );
    assert!(has_arg_pair(&host_args, "-L", dependency_arg(&host_out)));
    assert!(has_arg_pair(
        &host_args,
        "--extern",
        extern_upstroke_arg(&host_rlib)
    ));

    let target_out = PathBuf::from("root")
        .join("aarch64-unknown-linux-musl")
        .join("debug")
        .join("build")
        .join("upstroke")
        .join("u1")
        .join("out");
    let target_rlib = target_out.join("libupstroke-abc.rlib");
    let target_args = CrateUnderTest {
        rlib: target_rlib.clone(),
        dependency_dirs: vec![target_out.clone()],
    }
    .rustc_args();
    assert!(
        has_arg_pair(&target_args, "--target", "aarch64-unknown-linux-musl"),
        "explicit per-unit layout must emit --target: {target_args:?}"
    );
    assert!(has_arg_pair(
        &target_args,
        "-L",
        dependency_arg(&target_out)
    ));
    assert!(has_arg_pair(
        &target_args,
        "--extern",
        extern_upstroke_arg(&target_rlib)
    ));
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
