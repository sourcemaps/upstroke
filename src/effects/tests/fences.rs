#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use super::cfg::WHOLE_FILE_TEST_MODULES;

mod forbid;
mod oracles;
mod placement;
mod production;
mod production_cases;
mod roll_call;

pub(super) use forbid::{
    every_fence_of_a_governed_lint_forbids_wherever_forbid_would_compile,
    the_fence_rule_names_a_deny_that_could_forbid_and_excuses_one_that_could_not,
};
pub(super) use oracles::{
    an_allowance_rustc_reads_whatever_separates_or_spells_its_tokens_is_one_the_placement_census_reads,
    an_allowance_the_placement_census_does_not_read_excuses_no_deny,
    the_production_fence_rule_reads_the_effective_activation_of_every_allowance,
};
pub(super) use placement::{
    cargo_toml_declares_no_lint_table_that_could_allow_a_governed_lint,
    every_allow_of_a_governed_lint_is_module_level_and_in_the_allowlist,
    the_placement_scan_refuses_an_allow_that_is_not_module_level_and_sees_through_no_disguise,
    the_three_blunt_governed_lints_are_used_by_nobody,
};
pub(super) use production::{
    denies_the_production_build_could_forbid,
    no_deny_of_a_governed_lint_is_excused_by_test_code_alone,
};
pub(super) use production_cases::the_production_fence_rule_names_a_deny_only_test_code_excuses_and_excuses_one_production_code_does;
pub(super) use roll_call::{
    an_undecided_prologue_is_no_fence_to_the_censuses_that_read_one,
    every_classified_module_carries_a_file_level_fence_or_allowance_of_a_governed_lint,
    every_unclassified_production_file_states_each_governed_lint_or_inherits_its_forbid,
    the_governed_lint_pairs_classified_modules_leave_unstated_only_shrink,
    the_unclassified_fence_rule_names_a_silent_file_and_excuses_one_a_forbid_reaches,
};

pub(super) fn file_level_denies(source: &str, lint: &str) -> bool {
    matches!(
        crate::effects::lint_levels::file_level_lint_state(source, lint),
        Some("deny" | "forbid")
    )
}

pub(super) fn module_directory(path: &Path) -> PathBuf {
    let heads_its_directory = path
        .file_name()
        .is_some_and(|file| file == "mod.rs" || file == "lib.rs" || file == "main.rs");
    match path.parent() {
        Some(directory) if heads_its_directory => directory.to_path_buf(),
        _ => path.with_extension(""),
    }
}

pub(super) fn is_whole_file_test_module(path: &str) -> bool {
    path.strip_prefix("src/").is_some_and(|under_src| {
        WHOLE_FILE_TEST_MODULES
            .iter()
            .any(|module| module.to_string_lossy().replace('\\', "/") == under_src)
    })
}

pub(super) fn ancestor_module_files(path: &str, sources: &BTreeMap<String, String>) -> Vec<String> {
    let Some(module) = path
        .strip_prefix("src/")
        .and_then(|under| under.strip_suffix(".rs"))
    else {
        return Vec::new();
    };
    let mut segments: Vec<&str> = module.split('/').collect();
    if segments.last() == Some(&"mod") {
        segments.pop();
    }
    let mut ancestors = Vec::new();
    for depth in (0..segments.len()).rev() {
        let candidates = if depth == 0 {
            vec!["src/lib.rs".to_owned(), "src/main.rs".to_owned()]
        } else {
            let prefix = segments.get(..depth).unwrap_or_default().join("/");
            vec![format!("src/{prefix}.rs"), format!("src/{prefix}/mod.rs")]
        };
        ancestors.extend(
            candidates
                .into_iter()
                .find(|candidate| sources.contains_key(candidate)),
        );
    }
    ancestors
}
