#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use super::super::{USED_GOVERNED_LINTS, blank_comments_and_strings, normalize_lint};
use super::cfg::WHOLE_FILE_TEST_MODULES;
use super::{clippy_outcome, clippy_outcomes, repo_root, scanned_sources, scratch_dir};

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

pub(super) fn the_file_level_lint_reader_is_a_census_instrument_and_not_a_shipped_api() {
    fn absent_from_production(source: &str) -> Vec<String> {
        let production = crate::effects::production_code(source);
        let whole = blank_comments_and_strings(source);
        let mut wrong = Vec::new();
        for needle in [
            "fn file_level_lint_state(",
            "fn what_a_lint_path_names(",
            "mod lint_levels",
        ] {
            if !whole.contains(needle) {
                wrong.push(format!("`{needle}` is not in src/effects.rs at all"));
            }
            if production.contains(needle) {
                wrong.push(format!(
                    "`{needle}` survives into the production region, which makes it a shipped \
                     surface rather than a census instrument"
                ));
            }
        }
        wrong
    }

    let source = fs::read_to_string(repo_root().join("src/effects.rs")).expect("src/effects.rs");
    assert!(
        absent_from_production(&source).is_empty(),
        "{:#?}",
        absent_from_production(&source)
    );
    let crlf = source.replace('\n', "\r\n");
    assert!(
        absent_from_production(&crlf).is_empty(),
        "{:#?}",
        absent_from_production(&crlf)
    );

    assert!(
        blank_comments_and_strings(&source).contains("pub(crate) mod lint_levels"),
        "the lint reader's module is no longer `pub(crate)`"
    );
    assert!(
        !blank_comments_and_strings(&source).contains("pub mod lint_levels"),
        "the lint reader's module is `pub`, which is the surface this repair removed"
    );

    for prologue in [
        "#![deny(clippy::disallowed_types)]\n",
        "#![deny(clippy::disallowed_types)]\r\n",
        "//! docs\r\n#![allow(clippy::too_many_arguments)]\r\n#![forbid(clippy::disallowed_macros)]\r\n",
    ] {
        let wanted = if prologue.contains("forbid") {
            ("clippy::disallowed_macros", Some("forbid"))
        } else {
            ("clippy::disallowed_types", Some("deny"))
        };
        assert_eq!(
            crate::effects::lint_levels::file_level_lint_state(prologue, wanted.0),
            wanted.1,
            "{prologue:?}"
        );
    }
}

pub(super) fn the_file_level_lint_reader_answers_what_rustc_does() {
    use crate::effects::lint_levels::{
        Resolution, file_level_lint_resolution, file_level_lint_worlds,
    };

    const GOVERNED: [(&str, &str); 3] = [
        (
            "clippy::disallowed_methods",
            "pub fn go(p: &std::path::Path) { let _ = std::fs::write(p, \"x\"); }\n",
        ),
        (
            "clippy::disallowed_types",
            "pub fn go() -> Option<std::process::Command> { None }\n",
        ),
        (
            "clippy::disallowed_macros",
            "pub fn go() { eprintln!(\"x\"); }\n",
        ),
    ];

    fn predict_world(
        level: Option<&'static str>,
        refused_downgrade: bool,
    ) -> (bool, Vec<&'static str>, bool) {
        if refused_downgrade {
            return (false, Vec::new(), true);
        }
        match level {
            Some("allow" | "expect") => (true, Vec::new(), false),
            None | Some("warn") => (true, vec!["warning"], false),
            Some("deny" | "forbid") => (false, vec!["error"], false),
            other => panic!("the reader answered `{other:?}`, which nothing predicts"),
        }
    }

    fn predict(resolution: Resolution) -> (bool, Vec<&'static str>, bool) {
        assert!(
            !resolution.undecided,
            "a row of the decided table left the reader undecided: {resolution:?}"
        );
        predict_world(resolution.level, resolution.refused_downgrade)
    }

    enum Wants {
        Predicted(Resolution),
        Builds(bool),
        AnotherLintsOldName(Resolution),
        ABareName {
            taken: Resolution,
            unknown: Resolution,
        },
    }

    fn starts_the_file(prologue: &str) -> bool {
        prologue.starts_with('\u{feff}')
            || (prologue.starts_with("#!") && !prologue.starts_with("#!["))
    }

    fn judge_prediction(
        lint: &str,
        tag: &str,
        resolution: Resolution,
        (built, fired, rejected, diagnostics): (bool, Vec<String>, bool, Vec<(String, String)>),
        observed_shapes: &mut BTreeSet<(bool, Vec<String>, bool)>,
    ) {
        let (wants_build, wants_fired, wants_rejected) = predict(resolution);
        assert_eq!(
            (built, fired.clone(), rejected),
            (
                wants_build,
                wants_fired
                    .iter()
                    .map(|level| (*level).to_owned())
                    .collect(),
                wants_rejected
            ),
            "`{tag}` for `{lint}` — the reader answered {resolution:?} and clippy-driver \
             did something else: built={built} fired={fired:?} E0453={rejected}; all \
             diagnostics {diagnostics:?}"
        );
        observed_shapes.insert((built, fired, rejected));
    }

    fn judge(
        lint: &str,
        tag: &str,
        wants: &Wants,
        (built, fired, rejected, diagnostics): (bool, Vec<String>, bool, Vec<(String, String)>),
        observed_shapes: &mut BTreeSet<(bool, Vec<String>, bool)>,
        bare_names_are_unknown: &mut BTreeSet<bool>,
    ) {
        match *wants {
            Wants::Predicted(resolution) => judge_prediction(
                lint,
                tag,
                resolution,
                (built, fired, rejected, diagnostics),
                observed_shapes,
            ),
            Wants::ABareName { taken, unknown } => {
                let is_unknown = diagnostics.iter().any(|(_, code)| code == "unknown_lints");
                bare_names_are_unknown.insert(is_unknown);
                judge_prediction(
                    lint,
                    tag,
                    if is_unknown { unknown } else { taken },
                    (built, fired, rejected, diagnostics),
                    observed_shapes,
                );
            }
            Wants::Builds(builds) => assert_eq!(
                built, builds,
                "`{tag}` for `{lint}`: clippy-driver did built={built} fired={fired:?} \
                 E0453={rejected}; all diagnostics {diagnostics:?}"
            ),
            Wants::AnotherLintsOldName(resolution) => assert!(
                resolution
                    == Resolution {
                        level: Some("deny"),
                        refused_downgrade: false,
                        undecided: false,
                    }
                    && !built
                    && fired == ["error"],
                "`{tag}` for `{lint}`: another lint's old name lowers nothing: \
                 {resolution:?}, built={built} fired={fired:?}; all diagnostics \
                 {diagnostics:?}"
            ),
        }
    }

    let table: &[(&str, &str)] = &[
        ("bare", ""),
        ("allow", "#![allow(clippy::disallowed_methods)]\n"),
        ("warn", "#![warn(clippy::disallowed_methods)]\n"),
        ("deny", "#![deny(clippy::disallowed_methods)]\n"),
        ("forbid", "#![forbid(clippy::disallowed_methods)]\n"),
        ("expect", "#![expect(clippy::disallowed_methods)]\n"),
        (
            "deny_then_allow",
            "#![deny(clippy::disallowed_methods)]\n#![allow(clippy::disallowed_methods)]\n",
        ),
        (
            "allow_then_deny",
            "#![allow(clippy::disallowed_methods)]\n#![deny(clippy::disallowed_methods)]\n",
        ),
        (
            "deny_then_warn",
            "#![deny(clippy::disallowed_methods)]\n#![warn(clippy::disallowed_methods)]\n",
        ),
        (
            "deny_then_expect",
            "#![deny(clippy::disallowed_methods)]\n#![expect(clippy::disallowed_methods)]\n",
        ),
        (
            "allow_warn_deny",
            "#![allow(clippy::disallowed_methods)]\n#![warn(clippy::disallowed_methods)]\n\
             #![deny(clippy::disallowed_methods)]\n",
        ),
        (
            "allow_then_forbid",
            "#![allow(clippy::disallowed_methods)]\n#![forbid(clippy::disallowed_methods)]\n",
        ),
        (
            "forbid_then_allow",
            "#![forbid(clippy::disallowed_methods)]\n#![allow(clippy::disallowed_methods)]\n",
        ),
        (
            "forbid_then_warn",
            "#![forbid(clippy::disallowed_methods)]\n#![warn(clippy::disallowed_methods)]\n",
        ),
        (
            "forbid_then_deny",
            "#![forbid(clippy::disallowed_methods)]\n#![deny(clippy::disallowed_methods)]\n",
        ),
        (
            "cfg_attr_not_test_forbid",
            "#![cfg_attr(not(test), forbid(clippy::disallowed_methods))]\n",
        ),
        (
            "cfg_attr_not_test_deny",
            "#![cfg_attr(not(test), deny(clippy::disallowed_methods))]\n",
        ),
        (
            "cfg_attr_test_allow",
            "#![cfg_attr(test, allow(clippy::disallowed_methods))]\n",
        ),
        (
            "cfg_attr_test_forbid",
            "#![cfg_attr(test, forbid(clippy::disallowed_methods))]\n",
        ),
        (
            "cfg_attr_not_test_forbid_then_allow",
            "#![cfg_attr(not(test), forbid(clippy::disallowed_methods))]\n\
             #![allow(clippy::disallowed_methods)]\n",
        ),
        (
            "allow_then_cfg_attr_not_test_forbid",
            "#![allow(clippy::disallowed_methods)]\n\
             #![cfg_attr(not(test), forbid(clippy::disallowed_methods))]\n",
        ),
        (
            "cfg_attr_not_test_two_attributes",
            "#![cfg_attr(not(test), allow(dead_code), forbid(clippy::disallowed_methods))]\n",
        ),
        (
            "cfg_attr_not_test_deny_then_nested_allow",
            "#![cfg_attr(not(test), deny(clippy::disallowed_methods), \
             cfg_attr(not(test), allow(clippy::disallowed_methods)))]\n",
        ),
        (
            "cfg_attr_not_test_forbid_then_nested_allow",
            "#![cfg_attr(not(test), forbid(clippy::disallowed_methods), \
             cfg_attr(not(test), allow(clippy::disallowed_methods)))]\n",
        ),
        (
            "cfg_attr_nested_not_test_forbid",
            "#![cfg_attr(not(test), cfg_attr(not(test), forbid(clippy::disallowed_methods)))]\n",
        ),
        (
            "deny_then_cfg_attr_not_test_nested_test_allow",
            "#![deny(clippy::disallowed_methods)]\n\
             #![cfg_attr(not(test), cfg_attr(test, allow(clippy::disallowed_methods)))]\n",
        ),
        (
            "deny_then_cfg_attr_test_nested_not_test_allow",
            "#![deny(clippy::disallowed_methods)]\n\
             #![cfg_attr(test, cfg_attr(not(test), allow(clippy::disallowed_methods)))]\n",
        ),
        (
            "cfg_attr_not_test_deny_and_allow_in_one",
            "#![cfg_attr(not(test), deny(clippy::disallowed_methods), \
             allow(clippy::disallowed_methods))]\n",
        ),
        (
            "cfg_attr_test_deny_then_allow",
            "#![cfg_attr(test, deny(clippy::disallowed_methods))]\n\
             #![allow(clippy::disallowed_methods)]\n",
        ),
        (
            "cfg_attr_all_not_test_forbid",
            "#![cfg_attr(all(not(test)), forbid(clippy::disallowed_methods))]\n",
        ),
        (
            "cfg_attr_any_test_or_not_test_forbid",
            "#![cfg_attr(any(test, not(test)), forbid(clippy::disallowed_methods))]\n",
        ),
        (
            "cfg_attr_not_not_test_forbid",
            "#![cfg_attr(not(not(test)), forbid(clippy::disallowed_methods))]\n",
        ),
        (
            "cfg_attr_all_empty_forbid",
            "#![cfg_attr(all(), forbid(clippy::disallowed_methods))]\n",
        ),
        (
            "cfg_attr_any_empty_forbid",
            "#![cfg_attr(any(), forbid(clippy::disallowed_methods))]\n",
        ),
        (
            "deny_then_cfg_attr_any_empty_allow",
            "#![deny(clippy::disallowed_methods)]\n\
             #![cfg_attr(any(), allow(clippy::disallowed_methods))]\n",
        ),
        (
            "same_value_twice_is_one_condition",
            "#![deny(clippy::disallowed_methods)]\n\
             #![cfg_attr(feature = \"x\", allow(clippy::disallowed_methods))]\n\
             #![cfg_attr(feature = \"x\", deny(clippy::disallowed_methods))]\n",
        ),
        (
            "reason_that_spells_the_lint",
            "#![deny(dead_code, reason = \"clippy::disallowed_methods, disallowed_methods\")]\n",
        ),
        (
            "prose_decoy",
            "//! `#![allow(clippy::disallowed_methods)]` is written here in prose.\n\
             #![deny(clippy::disallowed_methods)]\n",
        ),
        (
            "attribute_after_the_prologue",
            "#![deny(clippy::disallowed_methods)]\npub const S: &str = \
             \"#![allow(clippy::disallowed_methods)]\";\n",
        ),
        (
            "raw_allow",
            "#![deny(clippy::disallowed_methods)]\n#![r#allow(clippy::disallowed_methods)]\n",
        ),
        (
            "raw_cfg_attr",
            "#![deny(clippy::disallowed_methods)]\n\
             #![r#cfg_attr(not(test), allow(clippy::disallowed_methods))]\n",
        ),
        (
            "nested_raw_allow",
            "#![cfg_attr(not(test), deny(clippy::disallowed_methods), \
             r#allow(clippy::disallowed_methods))]\n",
        ),
        (
            "raw_tool_name",
            "#![deny(clippy::disallowed_methods)]\n#![allow(r#clippy::disallowed_methods)]\n",
        ),
        (
            "raw_forbid_then_allow",
            "#![r#forbid(clippy::disallowed_methods)]\n#![allow(clippy::disallowed_methods)]\n",
        ),
        (
            "spaced_path",
            "#![deny(clippy::disallowed_methods)]\n#![allow(clippy :: disallowed_methods)]\n",
        ),
        (
            "spaced_bang_deny",
            "# ![deny(clippy::disallowed_methods)]\n",
        ),
        (
            "spaced_bracket_forbid",
            "#! [forbid(clippy::disallowed_methods)]\n",
        ),
        (
            "commented_tokens_deny",
            "#/* a */!/* b */[deny(clippy::disallowed_methods)]\n",
        ),
        (
            "bang_and_bracket_on_two_lines_forbid_then_allow",
            "#!\n[forbid(clippy::disallowed_methods)]\n#![allow(clippy::disallowed_methods)]\n",
        ),
        (
            "allow_clippy_all",
            "#![deny(clippy::disallowed_methods)]\n#![allow(clippy::all)]\n",
        ),
        (
            "allow_clippy_style",
            "#![deny(clippy::disallowed_methods)]\n#![allow(clippy::style)]\n",
        ),
        (
            "expect_clippy_all",
            "#![deny(clippy::disallowed_methods)]\n#![expect(clippy::all)]\n",
        ),
        (
            "warn_clippy_style",
            "#![deny(clippy::disallowed_methods)]\n#![warn(clippy::style)]\n",
        ),
        (
            "allow_then_deny_clippy_all",
            "#![allow(clippy::disallowed_methods)]\n#![deny(clippy::all)]\n",
        ),
        (
            "groups_without_the_lint",
            "#![deny(clippy::disallowed_methods)]\n#![allow(clippy::restriction, \
             clippy::pedantic, clippy::nursery, clippy::cargo, clippy::complexity, \
             clippy::correctness, clippy::perf, clippy::suspicious, restriction)]\n",
        ),
        (
            "forbid_by_a_group_then_allow",
            "#![forbid(clippy::all)]\n#![allow(clippy::disallowed_methods)]\n",
        ),
        ("forbid_by_a_group_alone", "#![forbid(clippy::style)]\n"),
        (
            "forbid_by_a_group_then_deny",
            "#![forbid(clippy::all)]\n#![deny(clippy::disallowed_methods)]\n",
        ),
        (
            "forbid_by_a_group_then_warn",
            "#![forbid(clippy::all)]\n#![warn(clippy::disallowed_methods)]\n",
        ),
        (
            "forbid_then_forbid_by_a_group_then_allow",
            "#![forbid(clippy::disallowed_methods)]\n#![forbid(clippy::all)]\n\
             #![allow(clippy::disallowed_methods)]\n",
        ),
        (
            "forbid_by_a_group_then_forbid_then_allow",
            "#![forbid(clippy::all)]\n#![forbid(clippy::disallowed_methods)]\n\
             #![allow(clippy::disallowed_methods)]\n",
        ),
        (
            "forbid_and_a_group_in_one_list_then_allow",
            "#![forbid(clippy::disallowed_methods, clippy::all)]\n\
             #![allow(clippy::disallowed_methods)]\n",
        ),
        (
            "forbid_then_allow_by_a_group",
            "#![forbid(clippy::disallowed_methods)]\n#![allow(clippy::all)]\n",
        ),
        (
            "forbid_by_a_prefixless_group_then_allow",
            "#![forbid(all)]\n#![allow(clippy::disallowed_methods)]\n",
        ),
        (
            "deny_then_allow_warnings",
            "#![deny(clippy::disallowed_methods)]\n#![allow(warnings)]\n",
        ),
        (
            "forbid_then_allow_warnings",
            "#![forbid(clippy::disallowed_methods)]\n#![allow(warnings)]\n",
        ),
        (
            "inner_doc_comment_between",
            "#![deny(clippy::disallowed_methods)]\n//! doc\n#![allow(clippy::disallowed_methods)]\n",
        ),
        (
            "inner_block_doc_comment_between",
            "#![deny(clippy::disallowed_methods)]\n/*! doc */\n\
             #![allow(clippy::disallowed_methods)]\n",
        ),
        (
            "byte_order_mark",
            "\u{feff}#![deny(clippy::disallowed_methods)]\n",
        ),
        (
            "shebang",
            "#!/usr/bin/env run-cargo-script\n#![deny(clippy::disallowed_methods)]\n",
        ),
        (
            "shebang_whose_next_token_is_a_doc_comment",
            "#!/** d */[allow(clippy::disallowed_methods)]\n#![deny(clippy::disallowed_methods)]\n",
        ),
        (
            "trailing_comma",
            "#![deny(clippy::disallowed_methods)]\n#![allow(clippy::disallowed_methods,)]\n",
        ),
        (
            "raw_reason",
            "#![deny(clippy::disallowed_methods)]\n\
             #![allow(clippy::disallowed_methods, r#reason = \"x\")]\n",
        ),
        (
            "empty_list",
            "#![deny(clippy::disallowed_methods)]\n#![allow()]\n",
        ),
        (
            "names_no_lint_resolves",
            "#![deny(clippy::disallowed_methods)]\n#![allow(clippy::no_such_lint_anywhere, \
             clippy::assign_ops, clippy::DISALLOWED_METHODS, rustdoc::disallowed_methods, \
             rustc::disallowed_methods)]\n",
        ),
        (
            "spaced_bang_allow",
            "#![deny(clippy::disallowed_methods)]\n# ![allow(clippy::disallowed_methods)]\n",
        ),
        (
            "spaced_bracket_allow",
            "#![deny(clippy::disallowed_methods)]\n#! [allow(clippy::disallowed_methods)]\n",
        ),
        (
            "commented_bracket_allow",
            "#![deny(clippy::disallowed_methods)]\n#!/**/[allow(clippy::disallowed_methods)]\n",
        ),
        (
            "comment_separated_allow",
            "#![deny(clippy::disallowed_methods)]\n\
             #/**/!/**/[allow(clippy::disallowed_methods)]\n",
        ),
        (
            "bang_and_bracket_on_two_lines_allow",
            "#![deny(clippy::disallowed_methods)]\n#!\n[allow(clippy::disallowed_methods)]\n",
        ),
        (
            "spaced_keyword_allow",
            "#![deny(clippy::disallowed_methods)]\n#![allow (clippy::disallowed_methods)]\n",
        ),
        (
            "separated_by_marks_allow",
            "#![deny(clippy::disallowed_methods)]\n\
             #\u{200E}!\u{2029}[allow\u{000B}(clippy::disallowed_methods)]\n",
        ),
        (
            "raw_lint_name_allow",
            "#![deny(clippy::disallowed_methods)]\n#![allow(clippy::r#disallowed_methods)]\n",
        ),
        (
            "raw_group_allow",
            "#![deny(clippy::disallowed_methods)]\n#![allow(clippy::r#all)]\n",
        ),
        (
            "prefixless_group_alias_allow",
            "#![deny(clippy::disallowed_methods)]\n#![allow(clippy_all)]\n",
        ),
        (
            "prefixless_group_alias_expect",
            "#![deny(clippy::disallowed_methods)]\n#![expect(clippy_style)]\n",
        ),
    ];

    let bare_names: &[(&str, &str, &str, &str)] = &[
        (
            "deny_then_allow_bare",
            "#![deny(clippy::disallowed_methods)]\n",
            "allow",
            "disallowed_methods",
        ),
        (
            "allow_then_deny_bare",
            "#![allow(clippy::disallowed_methods)]\n",
            "deny",
            "disallowed_methods",
        ),
        ("deny_bare", "", "deny", "disallowed_methods"),
        ("forbid_bare", "", "forbid", "disallowed_methods"),
        (
            "forbid_then_allow_bare",
            "#![forbid(clippy::disallowed_methods)]\n",
            "allow",
            "disallowed_methods",
        ),
        (
            "allow_prefixless_all",
            "#![deny(clippy::disallowed_methods)]\n",
            "allow",
            "all",
        ),
        (
            "allow_prefixless_style",
            "#![deny(clippy::disallowed_methods)]\n",
            "allow",
            "style",
        ),
        ("deny_raw_bare", "", "deny", "r#disallowed_methods"),
        ("deny_prefixless_all", "", "deny", "all"),
        ("deny_prefixless_style", "", "deny", "style"),
        ("forbid_raw_bare", "", "forbid", "r#disallowed_methods"),
        ("forbid_prefixless_all", "", "forbid", "all"),
        ("forbid_prefixless_style", "", "forbid", "style"),
    ];

    let unread: &[(&str, &str, bool)] = &[
        (
            "warnings_lowered_under_warn",
            "#![warn(clippy::disallowed_methods)]\n#![allow(warnings)]\n",
            true,
        ),
        ("warnings_lowered_alone", "#![allow(warnings)]\n", true),
        ("warnings_raised_alone", "#![deny(warnings)]\n", false),
        (
            "three_segment_path",
            "#![deny(clippy::disallowed_methods)]\n\
             #![allow(clippy::disallowed_methods::x)]\n",
            false,
        ),
        (
            "doc_comment_inside",
            "#![deny(clippy::disallowed_methods)]\n\
             #![allow(/** d */ clippy::disallowed_methods)]\n",
            false,
        ),
        (
            "doc_comment_between_hash_and_bang",
            "#![deny(clippy::disallowed_methods)]\n#/** d */![allow(clippy::disallowed_methods)]\n",
            false,
        ),
        (
            "outer_doc_comment_before_an_inner_attribute",
            "/// doc\n#![deny(clippy::disallowed_methods)]\n",
            false,
        ),
        (
            "custom_inner_attribute",
            "#![deny(clippy::disallowed_methods)]\n#![clippy::allow(clippy::disallowed_methods)]\n",
            false,
        ),
        (
            "brackets_for_parentheses",
            "#![deny(clippy::disallowed_methods)]\n#![allow[clippy::disallowed_methods]]\n",
            false,
        ),
        (
            "literal_entry",
            "#![deny(clippy::disallowed_methods)]\n#![allow(\"clippy::disallowed_methods\")]\n",
            false,
        ),
        (
            "name_value_entry",
            "#![deny(clippy::disallowed_methods)]\n\
             #![allow(clippy::disallowed_methods = \"x\")]\n",
            false,
        ),
        (
            "reason_before_the_lint",
            "#![deny(clippy::disallowed_methods)]\n\
             #![allow(reason = \"r\", clippy::disallowed_methods)]\n",
            false,
        ),
        (
            "unknown_tool",
            "#![deny(clippy::disallowed_methods)]\n#![allow(footool::disallowed_methods)]\n",
            false,
        ),
        (
            "leading_path_separator",
            "#![deny(clippy::disallowed_methods)]\n#![allow(::clippy::disallowed_methods)]\n",
            false,
        ),
        (
            "hash_bang_opening_no_attribute",
            "#![deny(clippy::disallowed_methods)]\n#!/bin/sh\n",
            false,
        ),
    ];

    let undecided: &[(&str, &str, bool)] = &[
        (
            "deny_then_cfg_attr_unix_allow",
            "#![deny(clippy::disallowed_methods)]\n#![cfg_attr(unix, allow(clippy::disallowed_methods))]\n",
            true,
        ),
        (
            "deny_then_cfg_attr_windows_allow",
            "#![deny(clippy::disallowed_methods)]\n\
             #![cfg_attr(windows, allow(clippy::disallowed_methods))]\n",
            true,
        ),
        (
            "cfg_attr_unix_forbid",
            "#![cfg_attr(unix, forbid(clippy::disallowed_methods))]\n",
            true,
        ),
        (
            "cfg_attr_unix_forbid_then_deny",
            "#![cfg_attr(unix, forbid(clippy::disallowed_methods))]\n\
             #![deny(clippy::disallowed_methods)]\n",
            true,
        ),
        (
            "forbid_then_cfg_attr_unix_allow",
            "#![forbid(clippy::disallowed_methods)]\n\
             #![cfg_attr(unix, allow(clippy::disallowed_methods))]\n",
            true,
        ),
        (
            "cfg_attr_feature_forbid",
            "#![cfg_attr(feature = \"not(test)\", forbid(clippy::disallowed_methods))]\n",
            true,
        ),
        (
            "cfg_attr_nested_unix_forbid",
            "#![cfg_attr(not(test), cfg_attr(unix, forbid(clippy::disallowed_methods)))]\n",
            true,
        ),
        (
            "cfg_attr_missing_predicate",
            "#![cfg_attr(, forbid(clippy::disallowed_methods))]\n",
            false,
        ),
        (
            "cfg_attr_split_token_predicate",
            "#![cfg_attr(not(te st), forbid(clippy::disallowed_methods))]\n",
            false,
        ),
        (
            "cfg_attr_not_with_two_arguments",
            "#![cfg_attr(not(test, unix), forbid(clippy::disallowed_methods))]\n",
            false,
        ),
        (
            "cfg_attr_unbalanced_predicate",
            "#![cfg_attr(not(test, forbid(clippy::disallowed_methods))]\n",
            false,
        ),
    ];
    let valued: &[(&str, &str, &[&str])] = &[
        (
            "target_os_values",
            "#![deny(clippy::disallowed_methods)]\n\
             #![cfg_attr(target_os = \"linux\", allow(clippy::disallowed_methods))]\n\
             #![cfg_attr(target_os = \"windows\", deny(clippy::disallowed_methods))]\n",
            &[],
        ),
        (
            "target_os_values_nested",
            "#![cfg_attr(not(test), deny(clippy::disallowed_methods), \
             cfg_attr(target_os = \"linux\", allow(clippy::disallowed_methods)), \
             cfg_attr(target_os = \"windows\", deny(clippy::disallowed_methods)))]\n",
            &[],
        ),
        (
            "target_arch_values",
            "#![deny(clippy::disallowed_methods)]\n\
             #![cfg_attr(target_arch = \"x86_64\", allow(clippy::disallowed_methods))]\n\
             #![cfg_attr(target_arch = \"aarch64\", deny(clippy::disallowed_methods))]\n",
            &[],
        ),
        (
            "feature_values",
            "#![deny(clippy::disallowed_methods)]\n\
             #![cfg_attr(feature = \"one\", allow(clippy::disallowed_methods))]\n\
             #![cfg_attr(feature = \"two\", deny(clippy::disallowed_methods))]\n",
            &["feature=\"one\""],
        ),
        (
            "feature_values_reversed",
            "#![deny(clippy::disallowed_methods)]\n\
             #![cfg_attr(feature = \"two\", allow(clippy::disallowed_methods))]\n\
             #![cfg_attr(feature = \"one\", deny(clippy::disallowed_methods))]\n",
            &["feature=\"one\""],
        ),
        (
            "linux_allow_macos_deny",
            "#![deny(clippy::disallowed_methods)]\n\
             #![cfg_attr(target_os = \"linux\", allow(clippy::disallowed_methods))]\n\
             #![cfg_attr(target_os = \"macos\", deny(clippy::disallowed_methods))]\n",
            &[],
        ),
        (
            "linux_expect_macos_deny",
            "#![deny(clippy::disallowed_methods)]\n\
             #![cfg_attr(target_os = \"linux\", expect(clippy::disallowed_methods))]\n\
             #![cfg_attr(target_os = \"macos\", deny(clippy::disallowed_methods))]\n",
            &[],
        ),
        (
            "linux_warn_macos_deny",
            "#![deny(clippy::disallowed_methods)]\n\
             #![cfg_attr(target_os = \"linux\", warn(clippy::disallowed_methods))]\n\
             #![cfg_attr(target_os = \"macos\", deny(clippy::disallowed_methods))]\n",
            &[],
        ),
        (
            "feature_a_allow_b_deny",
            "#![deny(clippy::disallowed_methods)]\n\
             #![cfg_attr(feature = \"a\", allow(clippy::disallowed_methods))]\n\
             #![cfg_attr(feature = \"b\", deny(clippy::disallowed_methods))]\n",
            &["feature=\"a\""],
        ),
        (
            "feature_a_expect_b_deny",
            "#![deny(clippy::disallowed_methods)]\n\
             #![cfg_attr(feature = \"a\", expect(clippy::disallowed_methods))]\n\
             #![cfg_attr(feature = \"b\", deny(clippy::disallowed_methods))]\n",
            &["feature=\"a\""],
        ),
        (
            "feature_a_warn_b_deny",
            "#![deny(clippy::disallowed_methods)]\n\
             #![cfg_attr(feature = \"a\", warn(clippy::disallowed_methods))]\n\
             #![cfg_attr(feature = \"b\", deny(clippy::disallowed_methods))]\n",
            &["feature=\"a\""],
        ),
        (
            "x86_64_allow_aarch64_deny",
            "#![deny(clippy::disallowed_methods)]\n\
             #![cfg_attr(target_arch = \"x86_64\", allow(clippy::disallowed_methods))]\n\
             #![cfg_attr(target_arch = \"aarch64\", deny(clippy::disallowed_methods))]\n",
            &[],
        ),
        (
            "x86_64_expect_aarch64_deny",
            "#![deny(clippy::disallowed_methods)]\n\
             #![cfg_attr(target_arch = \"x86_64\", expect(clippy::disallowed_methods))]\n\
             #![cfg_attr(target_arch = \"aarch64\", deny(clippy::disallowed_methods))]\n",
            &[],
        ),
        (
            "x86_64_warn_aarch64_deny",
            "#![deny(clippy::disallowed_methods)]\n\
             #![cfg_attr(target_arch = \"x86_64\", warn(clippy::disallowed_methods))]\n\
             #![cfg_attr(target_arch = \"aarch64\", deny(clippy::disallowed_methods))]\n",
            &[],
        ),
        (
            "escaped_quote_values",
            "#![deny(clippy::disallowed_methods)]\n\
             #![cfg_attr(feature = \"a\\\", b\", allow(clippy::disallowed_methods))]\n\
             #![cfg_attr(feature = \"a\\\", c\", deny(clippy::disallowed_methods))]\n",
            &["feature=\"a\\\", b\""],
        ),
    ];
    let tree = scratch_dir("levels");
    let scratch = tree.path();
    let mut observed_shapes: BTreeSet<(bool, Vec<String>, bool)> = BTreeSet::new();
    let mut bare_names_are_unknown: BTreeSet<bool> = BTreeSet::new();
    for (lint, body) in GOVERNED {
        let bare = normalize_lint(lint).expect("a governed lint");
        let spelled = |text: &str| text.replace("disallowed_methods", bare);
        let read = |built: bool, diagnostics: Vec<(String, String)>| {
            let fired: Vec<String> = diagnostics
                .iter()
                .filter(|(_, code)| code == lint)
                .map(|(level, _)| level.clone())
                .collect();
            let rejected = diagnostics.iter().any(|(_, code)| code == "E0453");
            (built, fired, rejected, diagnostics)
        };
        let outcome = |tag: &str, source: &str, cfgs: &[&str]| {
            let (built, diagnostics) =
                clippy_outcome(scratch, &format!("{tag}_{bare}"), source, cfgs);
            read(built, diagnostics)
        };
        let mut passes: Vec<(String, String, Wants)> = Vec::new();
        let mut refused: Vec<(String, String, Wants)> = Vec::new();
        let mut alone: Vec<(String, String, Wants)> = Vec::new();

        for (tag, prologue) in table {
            let source = format!("{}{body}", spelled(prologue));
            let resolution = file_level_lint_resolution(&source, lint);
            assert_eq!(
                file_level_lint_resolution(&source.replace('\n', "\r\n"), lint),
                resolution,
                "`{tag}` for `{lint}` reads differently under CRLF"
            );
            let row = ((*tag).to_owned(), source, Wants::Predicted(resolution));
            if starts_the_file(prologue) {
                alone.push(row);
            } else if predict(resolution).2 {
                refused.push(row);
            } else {
                passes.push(row);
            }
        }

        for (tag, before, level, name) in bare_names {
            let source = format!(
                "{}{body}",
                spelled(&format!("{before}#![{level}({name})]\n"))
            );
            let answer = |prologue: &str| {
                file_level_lint_resolution(&format!("{}{body}", spelled(prologue)), lint)
            };
            let taken = answer(&format!("{before}#![{level}(clippy::{name})]\n"));
            let unknown = answer(before);
            assert_ne!(
                predict(taken),
                predict(unknown),
                "`{tag}` for `{lint}`: both answers predict one result, so this row compares nothing"
            );
            let resolution = file_level_lint_resolution(&source, lint);
            assert!(
                resolution.undecided && resolution.level.is_none(),
                "`{tag}` for `{lint}`: one Clippy takes a bare name and another does not know it, \
                 and the reader claimed one answer: {resolution:?}"
            );
            assert_eq!(
                file_level_lint_worlds(&source, lint),
                [taken, unknown]
                    .map(|one| (one.level, one.refused_downgrade))
                    .into(),
                "`{tag}` for `{lint}`: the two answers are the prefixed name's and no statement's"
            );
            assert_eq!(
                file_level_lint_worlds(&source.replace('\n', "\r\n"), lint),
                file_level_lint_worlds(&source, lint),
                "`{tag}` for `{lint}` reads differently under CRLF"
            );
            assert_eq!(
                file_level_lint_worlds(&source, bare),
                file_level_lint_worlds(&source, lint),
                "`{tag}` for `{lint}`: asked as `{bare}`, the reader gives another answer"
            );
            let row = (
                (*tag).to_owned(),
                source,
                Wants::ABareName { taken, unknown },
            );
            if predict(taken).2 || predict(unknown).2 {
                alone.push(row);
            } else {
                passes.push(row);
            }
        }

        let every_undecided = undecided
            .iter()
            .map(|(tag, prologue, compiles)| (*tag, *prologue, *compiles, &[][..]))
            .chain(
                valued
                    .iter()
                    .map(|(tag, prologue, cfgs)| (*tag, *prologue, true, *cfgs)),
            );
        for (tag, prologue, compiles, cfgs) in every_undecided {
            let source = format!("{}{body}", spelled(prologue));
            let resolution = file_level_lint_resolution(&source, lint);
            assert!(
                resolution.level.is_none() && !resolution.refused_downgrade,
                "`{tag}` for `{lint}`: the reader claimed a level no single production valuation \
                 decides: {resolution:?}"
            );
            assert!(
                resolution.undecided || !compiles,
                "`{tag}` for `{lint}`: a prologue rustc compiles under one valuation and not \
                 another is undecided, not silently one of them: {resolution:?}"
            );
            assert_eq!(
                file_level_lint_resolution(&source.replace('\n', "\r\n"), lint),
                resolution,
                "`{tag}` for `{lint}` reads differently under CRLF"
            );
            let worlds = file_level_lint_worlds(&source, lint);
            let (built, fired, rejected, diagnostics) = outcome(tag, &source, cfgs);
            if compiles {
                assert!(
                    worlds.len() > 1,
                    "`{tag}` for `{lint}`: the reader refused to decide a prologue every \
                     valuation agrees on: {worlds:?}"
                );
                assert!(
                    worlds.iter().any(|&(level, refused_downgrade)| {
                        predict_world(level, refused_downgrade)
                            == (built, fired.iter().map(String::as_str).collect(), rejected)
                    }),
                    "`{tag}` for `{lint}`: clippy-driver on this host with {cfgs:?} did \
                     built={built} fired={fired:?} E0453={rejected}, which no production \
                     valuation the reader enumerated predicts: {worlds:?}; all diagnostics \
                     {diagnostics:?}"
                );
            } else {
                assert!(
                    !built,
                    "`{tag}` for `{lint}`: clippy-driver compiled a predicate the reader could \
                     not read; the reader's refusal would have hidden a level: all diagnostics \
                     {diagnostics:?}"
                );
            }
        }

        for (tag, prologue, builds) in unread {
            let source = format!("{}{body}", spelled(prologue));
            let resolution = file_level_lint_resolution(&source, lint);
            assert!(
                resolution.undecided
                    && resolution.level.is_none()
                    && !resolution.refused_downgrade
                    && file_level_lint_worlds(&source, lint).is_empty(),
                "`{tag}` for `{lint}`: the prologue states or changes the lint in a way no census \
                 here reads or rustc refuses, and the reader claimed an answer: {resolution:?}"
            );
            assert_eq!(
                file_level_lint_resolution(&source.replace('\n', "\r\n"), lint),
                resolution,
                "`{tag}` for `{lint}` reads differently under CRLF"
            );
            let row = ((*tag).to_owned(), source, Wants::Builds(*builds));
            if *builds && !starts_the_file(prologue) {
                passes.push(row);
            } else {
                alone.push(row);
            }
        }

        for (renamed, to) in [
            ("disallowed_method", "disallowed_methods"),
            ("disallowed_type", "disallowed_types"),
        ] {
            let source = format!("#![deny({lint})]\n#![allow(clippy::{renamed})]\n{body}");
            let resolution = file_level_lint_resolution(&source, lint);
            let wants = if to == bare {
                Wants::Predicted(resolution)
            } else {
                Wants::AnotherLintsOldName(resolution)
            };
            passes.push((format!("renamed_{renamed}"), source, wants));
        }

        for (batch, rows) in [("passes", &passes), ("refused", &refused)] {
            let sources: Vec<&str> = rows.iter().map(|(_, source, _)| source.as_str()).collect();
            let outcomes = clippy_outcomes(scratch, &format!("{bare}_{batch}"), &sources, &[]);
            for ((tag, _, wants), (built, diagnostics)) in rows.iter().zip(outcomes) {
                judge(
                    lint,
                    tag,
                    wants,
                    read(built, diagnostics),
                    &mut observed_shapes,
                    &mut bare_names_are_unknown,
                );
            }
        }
        for (tag, source, wants) in &alone {
            judge(
                lint,
                tag,
                wants,
                outcome(tag, source, &[]),
                &mut observed_shapes,
                &mut bare_names_are_unknown,
            );
        }

        let deny_then_allow = spelled(
            "#![deny(clippy::disallowed_methods)]\n#![allow(clippy::disallowed_methods)]\n",
        );
        assert_eq!(
            file_level_lint_resolution(&format!("{deny_then_allow}{body}"), lint),
            Resolution {
                level: Some("allow"),
                refused_downgrade: false,
                undecided: false,
            },
            "deny then allow is effectively allow"
        );
        let forbid_then_allow = spelled(
            "#![forbid(clippy::disallowed_methods)]\n#![allow(clippy::disallowed_methods)]\n",
        );
        assert_eq!(
            file_level_lint_resolution(&format!("{forbid_then_allow}{body}"), lint),
            Resolution {
                level: Some("forbid"),
                refused_downgrade: true,
                undecided: false,
            },
            "a forbid cannot be weakened; the attempt is E0453 and not a level"
        );
    }

    assert_eq!(
        bare_names_are_unknown.len(),
        1,
        "one Clippy either takes every bare name or knows none: {bare_names_are_unknown:?}"
    );
    assert!(
        observed_shapes.len() >= 4,
        "the fixtures produced only {} distinct compiler outcomes: {observed_shapes:?}",
        observed_shapes.len()
    );

    let mut restated = Vec::new();
    for (path, source) in scanned_sources() {
        let blanked = blank_comments_and_strings(&source);
        for lint in USED_GOVERNED_LINTS {
            let bare = normalize_lint(lint).expect("a governed lint");
            let stated = blanked
                .split("#![")
                .skip(1)
                .filter(|attribute| {
                    attribute
                        .split(']')
                        .next()
                        .is_some_and(|body| body.contains(bare))
                })
                .count();
            if stated > 1 {
                restated.push(format!(
                    "{path} states `{lint}` in {stated} inner attributes"
                ));
            }
        }
    }
    assert!(
        restated.is_empty(),
        "the ordered reading is exercised by fixtures only while this holds: {restated:#?}"
    );
}
