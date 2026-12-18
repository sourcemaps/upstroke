#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::super::{clippy_outcomes, scratch_dir};
use super::denies_the_production_build_could_forbid;
use crate::effects::{USED_GOVERNED_LINTS, governed_allows, normalize_lint};

const NO_PRODUCTION_BUILD_APPLIES: &[(&str, &str)] = &[
    (
        "nested_platform_test",
        "#[cfg_attr(unix, cfg_attr(test, allow(LINT)))]\nmod m {}\n",
    ),
    (
        "nested_inactive",
        "#[cfg_attr(not(test), cfg_attr(test, allow(LINT)))]\nmod m {}\n",
    ),
    (
        "nested_all_test",
        "#[cfg_attr(all(), cfg_attr(test, allow(LINT)))]\nmod m {}\n",
    ),
    (
        "nested_never",
        "#[cfg_attr(not(test), cfg_attr(any(), allow(LINT)))]\nmod m {}\n",
    ),
    (
        "nested_expect",
        "#[cfg_attr(unix, cfg_attr(test, expect(LINT)))]\nmod m {}\n",
    ),
    (
        "conditional_cfg_test",
        "#[cfg_attr(not(test), cfg(test))]\n#[allow(LINT)]\nmod m {}\n",
    ),
    (
        "conditional_cfg_never",
        "#[cfg_attr(not(test), cfg(any()))]\n#[allow(LINT)]\nmod m {}\n",
    ),
    (
        "conditional_cfg_before",
        "#[allow(LINT)]\n#[cfg_attr(not(test), cfg(any()))]\nmod m {}\n",
    ),
    (
        "conditional_cfg_inside",
        "#[cfg_attr(not(test), cfg(any()))]\nmod m { #![allow(LINT)] }\n",
    ),
    ("literal_false", "#[cfg(any())]\n#[allow(LINT)]\nmod m {}\n"),
    (
        "composite_test",
        "#[cfg(all(test, unix))]\n#[allow(LINT)]\nmod m {}\n",
    ),
    (
        "outer_test_os",
        "#[cfg(all(test, target_os = \"linux\"))]\n#[allow(LINT)]\nmod m {}\n",
    ),
    (
        "attr_test_os",
        "#[cfg_attr(all(test, target_os = \"linux\"), allow(LINT))]\nmod m {}\n",
    ),
    (
        "test_feature",
        "#[cfg(all(test, feature = \"main_r3\"))]\n#[expect(LINT)]\nmod m {}\n",
    ),
    (
        "inactive_feature",
        "#[cfg(all(any(), feature = \"never\"))]\n#[allow(LINT)]\nmod m {}\n",
    ),
    (
        "enclosing_test_os",
        "#[cfg(all(test, target_os = \"linux\"))]\nmod m { #![allow(LINT)] }\n",
    ),
    (
        "conditional_cfg_test_inside",
        "#[cfg_attr(not(test), cfg(test))]\nmod m { #![allow(LINT)] }\n",
    ),
    (
        "inactive_enclosing_function",
        "#[cfg(any())]\nfn f() { #[allow(LINT)] let _ = 1; }\n",
    ),
    (
        "two_scopes_one_line",
        "#[cfg_attr(not(test), allow(dead_code))] #[cfg_attr(test, allow(LINT))]\nmod m {}\n",
    ),
    (
        "escaped_quote_in_a_test_conjunction",
        "#[cfg(all(feature = \"a\\\"\", test, feature = \"b\\\"\"))]\n#[allow(LINT)]\nmod m {}\n",
    ),
    (
        "correlated_generated_gate",
        "#[cfg_attr(unix, cfg(test), allow(LINT))]\nmod m {}\n",
    ),
    (
        "contradictory_platforms",
        "#[cfg(all(unix, windows))]\n#[allow(LINT)]\nmod m {}\n",
    ),
    (
        "contradictory_values",
        "#[cfg(all(target_os = \"linux\", target_os = \"macos\"))]\n#[allow(LINT)]\nmod m {}\n",
    ),
    (
        "nested_contradiction",
        "#[cfg_attr(unix, cfg_attr(target_family = \"windows\", allow(LINT)))]\nmod m {}\n",
    ),
    (
        "self_contradiction",
        "#[cfg(all(target_os = \"linux\", not(target_os = \"linux\")))]\n#[allow(LINT)]\nmod m {}\n",
    ),
    (
        "enclosing_module_gated_twice",
        "#[cfg(test)]\nmod outer {\n    #[cfg(unix)]\n    mod inner {\n        #![allow(LINT)]\n    }\n}\n",
    ),
    (
        "raw_spelling_negated",
        "#[cfg_attr(all(target_os = \"linux\", not(target_os = r\"linux\")), allow(LINT))]\nmod m {}\n",
    ),
    (
        "hashed_raw_spelling_negated",
        "#[cfg_attr(all(target_os = \"linux\", not(target_os = r###\"linux\"###)), allow(LINT))]\nmod m {}\n",
    ),
    (
        "byte_escape_negated",
        "#[cfg_attr(all(target_os = \"linux\", not(target_os = \"lin\\x75x\")), allow(LINT))]\nmod m {}\n",
    ),
    (
        "unicode_escape_negated",
        "#[cfg_attr(all(target_os = \"linux\", not(target_os = \"lin\\u{75}x\")), allow(LINT))]\nmod m {}\n",
    ),
    (
        "underscored_unicode_escape_negated",
        "#[cfg_attr(all(target_os = \"lin\\u{7_5}x\", not(target_os = r#\"linux\"#)), allow(LINT))]\nmod m {}\n",
    ),
    (
        "continued_line_negated",
        "#[cfg_attr(all(target_os = \"lin\\\n        ux\", not(target_os = \"linux\")), allow(LINT))]\nmod m {}\n",
    ),
    (
        "raw_string_keeps_its_backslash",
        "#[cfg_attr(all(target_os = \"linux\", target_os = r\"lin\\x75x\"), allow(LINT))]\nmod m {}\n",
    ),
    (
        "raw_spelling_of_the_other_family",
        "#[cfg_attr(all(unix, target_family = r\"windows\"), allow(LINT))]\nmod m {}\n",
    ),
    (
        "an_os_of_the_other_family",
        "#[cfg_attr(all(target_os = \"linux\", target_family = \"windows\"), allow(LINT))]\nmod m {}\n",
    ),
    (
        "a_family_flag_beside_the_other_os",
        "#[cfg_attr(all(unix, target_os = \"windows\"), allow(LINT))]\nmod m {}\n",
    ),
    (
        "a_feature_no_valuation_sets",
        "#[cfg(feature = \"x\")]\n#[allow(LINT)]\nmod m {}\n",
    ),
    (
        "an_unknown_atom_negated_twice",
        "#[cfg_attr(not(not(some_flag_nothing_sets)), allow(LINT))]\nmod m {}\n",
    ),
    ("raw_cfg_gate", "#[r#cfg(test)]\n#[allow(LINT)]\nmod m {}\n"),
    (
        "raw_cfg_attr_gate",
        "#[r#cfg_attr(not(test), cfg(test))]\n#[allow(LINT)]\nmod m {}\n",
    ),
    (
        "raw_generated_cfg",
        "#[cfg_attr(not(test), r#cfg(test))]\n#[allow(LINT)]\nmod m {}\n",
    ),
];

const SOME_PRODUCTION_BUILD_APPLIES: &[(&str, &str)] = &[
    ("every_build", "#[allow(LINT)]\nmod m {}\n"),
    (
        "not_test",
        "#[cfg_attr(not(test), allow(LINT))]\nmod m {}\n",
    ),
    ("all_empty", "#[cfg(all())]\n#[allow(LINT)]\nmod m {}\n"),
    (
        "every_ci_platform",
        "#[cfg(any(unix, windows))]\n#[allow(LINT)]\nmod m {}\n",
    ),
    (
        "nested_not_test",
        "#[cfg_attr(any(unix, windows), cfg_attr(not(test), allow(LINT)))]\nmod m {}\n",
    ),
    (
        "gate_generated_in_test_only",
        "#[cfg_attr(test, cfg(any()))]\n#[allow(LINT)]\nmod m {}\n",
    ),
    (
        "inside_a_production_module",
        "#[cfg(not(test))]\nmod m { #![allow(LINT)] }\n",
    ),
    (
        "inside_a_production_function",
        "#[cfg(not(test))]\nfn f() { #[allow(LINT)] let _ = 1; }\n",
    ),
    (
        "second_attribute_on_the_line",
        "#[cfg_attr(test, allow(dead_code))] #[cfg_attr(not(test), allow(LINT))]\nmod m {}\n",
    ),
    (
        "tautology_over_one_value",
        "#[cfg(any(target_os = \"linux\", not(target_os = \"linux\")))]\n#[allow(LINT)]\nmod m {}\n",
    ),
    (
        "string_valued_and_every_ci_platform",
        "#[cfg(any(unix, windows, target_os = \"linux\"))]\n#[allow(LINT)]\nmod m {}\n",
    ),
    (
        "each_ci_platform_spelled_another_way",
        "#[cfg(any(target_os = r\"linux\", target_os = \"ma\\x63os\", target_os = \"win\\u{6_4}ows\"))]\n#[allow(LINT)]\nmod m {}\n",
    ),
    (
        "each_family_spelled_another_way",
        "#[cfg_attr(any(all(unix, target_family = r#\"unix\"#), all(windows, target_family = \"win\\u{64}ows\")), allow(LINT))]\nmod m {}\n",
    ),
    ("raw_attribute_name", "#[r#allow(LINT)]\nmod m {}\n"),
];

const ONE_CI_PLATFORM_APPLIES: &[(&str, &str, bool)] = &[
    (
        "raw_spelling_on_linux",
        "#[cfg_attr(all(target_os = \"linux\", target_os = r\"linux\"), allow(LINT))]\nmod m {}\n",
        cfg!(target_os = "linux"),
    ),
    (
        "byte_escape_on_linux",
        "#[cfg_attr(all(target_os = \"linux\", target_os = \"lin\\x75x\"), allow(LINT))]\nmod m {}\n",
        cfg!(target_os = "linux"),
    ),
    (
        "unicode_escape_on_macos",
        "#[cfg_attr(all(target_os = \"macos\", target_os = \"ma\\u{63}os\"), allow(LINT))]\nmod m {}\n",
        cfg!(target_os = "macos"),
    ),
    (
        "hashed_raw_spelling_on_windows",
        "#[cfg_attr(all(target_os = \"windows\", target_os = r##\"windows\"##), allow(LINT))]\nmod m {}\n",
        cfg!(target_os = "windows"),
    ),
];

pub(in crate::effects::tests) fn the_production_fence_rule_reads_the_effective_activation_of_every_allowance()
 {
    fn named(lint: &str, shape: &str) -> Vec<String> {
        denies_the_production_build_could_forbid(
            &[(
                "src/probe.rs".to_owned(),
                format!("#![deny({lint})]\n{}", shape.replace("LINT", lint)),
            )],
            &|_| false,
        )
    }
    let tree = scratch_dir("activation");
    let scratch = tree.path();
    let fenced = |lint: &str, shape: &str| {
        format!(
            "#![cfg_attr(not(test), forbid({lint}))]\n{}",
            shape.replace("LINT", lint)
        )
    };
    let mut compiled = 0;
    for lint in USED_GOVERNED_LINTS {
        let bare = normalize_lint(lint).expect("a governed lint");
        let mut builds: Vec<(&str, &str, &str)> = Vec::new();
        let mut refused: Vec<(&str, &str, &str)> = Vec::new();
        for (tag, shape) in NO_PRODUCTION_BUILD_APPLIES {
            let found = named(lint, shape);
            assert!(
                found.len() == 1 && found.iter().all(|line| line.contains(lint)),
                "`{tag}` for `{lint}`: the allowance applies in no production build, so it \
                 cannot excuse the file's `deny`, and the rule has to name it: {found:#?}"
            );
            builds.push((
                tag,
                shape,
                "the fence the rule asks for does not compile in the production build, so \
                 naming the `deny` was wrong",
            ));
        }
        for (tag, shape) in SOME_PRODUCTION_BUILD_APPLIES {
            let found = named(lint, shape);
            assert!(
                found.is_empty(),
                "`{tag}` for `{lint}`: the allowance applies in a production build, so `forbid` \
                 would be E0453 there and the `deny` is excused: {found:#?}"
            );
            refused.push((
                tag,
                shape,
                "clippy did not refuse the production allowance under the fence, so this \
                 control no longer shows why the rule excuses it",
            ));
        }
        for (tag, shape, here) in ONE_CI_PLATFORM_APPLIES {
            let found = named(lint, shape);
            assert!(
                found.is_empty(),
                "`{tag}` for `{lint}`: one CI platform's production build applies the allowance, \
                 so `forbid` would be E0453 there and the `deny` is excused: {found:#?}"
            );
            let why = "the predicate holds on this host exactly when it names this host's \
                       platform, and clippy disagreed";
            if *here {
                refused.push((tag, shape, why));
            } else {
                builds.push((tag, shape, why));
            }
        }
        let in_test: Vec<(&str, &str, &str)> = NO_PRODUCTION_BUILD_APPLIES
            .iter()
            .map(|(tag, shape)| {
                (
                    *tag,
                    *shape,
                    "the fence the rule asks for does not compile in the test build, so naming \
                     the `deny` was wrong",
                )
            })
            .collect();
        for (batch, cases, cfgs, expect_refused) in [
            ("production", &builds, &[][..], false),
            ("test", &in_test, &["test"][..], false),
            ("refused", &refused, &[][..], true),
        ] {
            let sources: Vec<String> = cases
                .iter()
                .map(|(_, shape, _)| fenced(lint, shape))
                .collect();
            let outcomes = clippy_outcomes(scratch, &format!("{bare}_{batch}"), &sources, cfgs);
            for ((tag, _, why), (built, diagnostics)) in cases.iter().zip(&outcomes) {
                compiled += 1;
                let rejected = diagnostics.iter().any(|(_, code)| code == "E0453");
                assert_eq!(
                    (*built, rejected),
                    (!expect_refused, expect_refused),
                    "`{tag}` for `{lint}` ({batch}): {why}: {diagnostics:?}"
                );
            }
        }
    }
    assert_eq!(
        compiled,
        USED_GOVERNED_LINTS.len()
            * (2 * NO_PRODUCTION_BUILD_APPLIES.len()
                + SOME_PRODUCTION_BUILD_APPLIES.len()
                + ONE_CI_PLATFORM_APPLIES.len()),
        "a fixture was skipped"
    );
}

const ALLOWANCES_THE_PLACEMENT_CENSUS_DOES_NOT_READ: &[(&str, &str)] = &[
    (
        "macro_written_outer",
        "macro_rules! lower {\n    ($level:ident) => {\n        #[$level(LINT)]\n        mod m {}\n    };\n}\nlower!(allow);\n",
    ),
    (
        "macro_written_inner",
        "macro_rules! lower {\n    ($level:ident) => {\n        mod m {\n            #![$level(LINT)]\n        }\n    };\n}\nlower!(allow);\n",
    ),
];

pub(in crate::effects::tests) fn an_allowance_the_placement_census_does_not_read_excuses_no_deny() {
    let tree = scratch_dir("unrecorded");
    let scratch = tree.path();
    for lint in USED_GOVERNED_LINTS {
        let bare = normalize_lint(lint).expect("a governed lint");
        let mut fenced = Vec::new();
        for (tag, shape) in ALLOWANCES_THE_PLACEMENT_CENSUS_DOES_NOT_READ {
            let shape = shape.replace("LINT", lint).replace("BARE", bare);
            let unread = governed_allows(&shape)
                .iter()
                .all(|allow| !allow.lints.iter().any(|named| named == bare));
            assert!(
                unread,
                "`{tag}` for `{lint}`: the placement census reads this allowance, so it is no \
                 witness for the rule below: {shape}"
            );
            let found = denies_the_production_build_could_forbid(
                &[(
                    "src/probe.rs".to_owned(),
                    format!("#![deny({lint})]\n{shape}"),
                )],
                &|_| false,
            );
            assert!(
                found.len() == 1 && found.iter().all(|line| line.contains(lint)),
                "`{tag}` for `{lint}`: an allowance no census records excused a `deny`: {found:#?}"
            );
            fenced.push(format!("#![cfg_attr(not(test), forbid({lint}))]\n{shape}"));
        }
        let outcomes = clippy_outcomes(scratch, bare, &fenced, &[]);
        for ((tag, _), (built, diagnostics)) in ALLOWANCES_THE_PLACEMENT_CENSUS_DOES_NOT_READ
            .iter()
            .zip(&outcomes)
        {
            assert!(
                !built && diagnostics.iter().any(|(_, code)| code == "E0453"),
                "`{tag}` for `{lint}`: clippy did not apply the allowance, so the refusal above \
                 names nothing real: {diagnostics:?}"
            );
        }
    }
}

const ALLOWANCES_THE_PLACEMENT_CENSUS_READS_AS_RUSTC_DOES: &[(&str, &str)] = &[
    ("joined", "#[allow(LINT)]\nmod m {}\n"),
    ("spaced_outer", "# [allow(LINT)]\nmod m {}\n"),
    ("commented_outer", "#/* c */[allow(LINT)]\nmod m {}\n"),
    ("mark_outer", "#\u{200E}[allow(LINT)]\nmod m {}\n"),
    ("spaced_keyword", "#[allow (LINT)]\nmod m {}\n"),
    ("keyword_on_its_own_line", "#[allow\n(LINT)]\nmod m {}\n"),
    ("spaced_inner", "mod m {\n    # ![allow(LINT)]\n}\n"),
    ("spaced_bracket_inner", "mod m {\n    #! [allow(LINT)]\n}\n"),
    (
        "marked_inner",
        "mod m {\n    #\u{2028}!\u{200F}[allow\u{0085}(LINT)]\n}\n",
    ),
    ("spaced_path", "#[allow(clippy :: BARE)]\nmod m {}\n"),
    ("raw_lint_name", "#[allow(clippy::r#BARE)]\nmod m {}\n"),
    (
        "raw_lint_name_applied",
        "#[cfg_attr(not(test), allow(clippy::r#BARE))]\nmod m {}\n",
    ),
    ("raw_keyword", "#[r#allow(LINT)]\nmod m {}\n"),
];

pub(in crate::effects::tests) fn an_allowance_rustc_reads_whatever_separates_or_spells_its_tokens_is_one_the_placement_census_reads()
 {
    let tree = scratch_dir("recorded");
    let scratch = tree.path();
    for lint in USED_GOVERNED_LINTS {
        let bare = normalize_lint(lint).expect("a governed lint");
        let renamed = [
            ("disallowed_method", "disallowed_methods"),
            ("disallowed_type", "disallowed_types"),
        ]
        .into_iter()
        .filter(|(_, new)| *new == bare)
        .map(|(old, _)| {
            (
                format!("renamed_{old}"),
                format!("#[allow(clippy::{old})]\nmod m {{}}\n"),
            )
        });
        let shapes: Vec<(String, String)> = ALLOWANCES_THE_PLACEMENT_CENSUS_READS_AS_RUSTC_DOES
            .iter()
            .map(|(tag, shape)| {
                (
                    (*tag).to_owned(),
                    shape.replace("LINT", lint).replace("BARE", bare),
                )
            })
            .chain(renamed)
            .collect();
        let mut fenced = Vec::new();
        for (tag, shape) in &shapes {
            let read: Vec<String> = governed_allows(shape)
                .into_iter()
                .flat_map(|allow| allow.lints)
                .collect();
            assert_eq!(
                read,
                [bare],
                "`{tag}` for `{lint}`: rustc applies this allowance of `{lint}` and the placement \
                 census does not read it as one: {shape:?}"
            );
            let found = denies_the_production_build_could_forbid(
                &[(
                    "src/probe.rs".to_owned(),
                    format!("#![deny({lint})]\n{shape}"),
                )],
                &|_| false,
            );
            assert!(
                found.is_empty(),
                "`{tag}` for `{lint}`: the allowance is read, so `forbid` would be E0453 here and \
                 the `deny` is excused, as it is for the joined spelling: {found:#?}"
            );
            fenced.push(format!("#![cfg_attr(not(test), forbid({lint}))]\n{shape}"));
        }
        let outcomes = clippy_outcomes(scratch, bare, &fenced, &[]);
        assert_eq!(
            outcomes.len(),
            shapes.len(),
            "`{lint}`: a shape was skipped"
        );
        for ((tag, _), (built, diagnostics)) in shapes.iter().zip(&outcomes) {
            assert!(
                !built && diagnostics.iter().any(|(_, code)| code == "E0453"),
                "`{tag}` for `{lint}`: clippy did not apply the allowance, so reading it proves \
                 nothing about what rustc applies: {diagnostics:?}"
            );
        }
    }
}
