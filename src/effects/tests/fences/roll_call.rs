#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::collections::BTreeMap;

use super::super::denylist::DECLARATION_ONLY_MODULES;
use super::super::scanned_sources;
use super::{ancestor_module_files, file_level_denies, is_whole_file_test_module};
use crate::effects::{ALLOWLIST_TOML, USED_GOVERNED_LINTS};

fn unclassified_production_files_leaving_a_governed_lint_unfenced(
    sources: &[(String, String)],
    classified: &[&str],
    declaration_only: &[&str],
    is_test_module: &dyn Fn(&str) -> bool,
) -> Vec<String> {
    let by_path: BTreeMap<String, String> = sources.iter().cloned().collect();
    let mut named = Vec::new();
    for (path, source) in sources {
        if !path.starts_with("src/")
            || classified.contains(&path.as_str())
            || declaration_only.contains(&path.as_str())
            || is_test_module(path)
        {
            continue;
        }
        let ancestors = ancestor_module_files(path, &by_path);
        for lint in USED_GOVERNED_LINTS {
            let own = crate::effects::lint_levels::file_level_lint_state(source, lint);
            if matches!(own, Some("forbid" | "deny" | "allow" | "expect")) {
                continue;
            }
            let inherited = ancestors.iter().find_map(|ancestor| {
                by_path
                    .get(ancestor)
                    .and_then(|above| {
                        crate::effects::lint_levels::file_level_lint_state(above, lint)
                    })
                    .map(|level| (ancestor.as_str(), level))
            });
            match inherited {
                Some((_, "forbid")) => {}
                Some((ancestor, level @ ("allow" | "expect"))) => named.push(format!(
                    "{path}: `{lint}` is stated at no level and the production build inherits \
                     `{level}` from {ancestor}: an allowance recorded for that file reaches this \
                     one without a row of its own"
                )),
                Some((ancestor, level)) => named.push(format!(
                    "{path}: `{lint}` is stated at no level and the production build inherits \
                     `{level}` from {ancestor}, which an inner `allow` the placement scan does not \
                     read lowers"
                )),
                None => named.push(format!(
                    "{path}: `{lint}` is stated at no level and no ancestor states it, so the \
                     production build takes it from `-D warnings` alone, which an inner `allow` \
                     the placement scan does not read lowers"
                )),
            }
        }
    }
    named
}

pub(in crate::effects::tests) fn the_unclassified_fence_rule_names_a_silent_file_and_excuses_one_a_forbid_reaches()
 {
    fn tree(files: &[(&str, &str)]) -> Vec<(String, String)> {
        files
            .iter()
            .map(|(path, source)| ((*path).to_owned(), (*source).to_owned()))
            .collect()
    }
    fn named(files: &[(&str, &str)], classified: &[&str], test_modules: &[&str]) -> Vec<String> {
        unclassified_production_files_leaving_a_governed_lint_unfenced(
            &tree(files),
            classified,
            &["src/lib.rs"],
            &|path| test_modules.contains(&path),
        )
    }
    const SILENT: &str = "fn go() {}\n";
    const FORBID: &str = "#![forbid(clippy::disallowed_methods, clippy::disallowed_types, \
                          clippy::disallowed_macros)]\nfn go() {}\n";
    const DENY: &str = "#![deny(clippy::disallowed_methods, clippy::disallowed_types, \
                        clippy::disallowed_macros)]\nfn go() {}\n";

    for (what, files, classified, test_modules, expected) in [
        (
            "a silent file under a silent, declaration-only root takes every lint from \
             -D warnings alone; the root itself is held code-free by the declaration guard",
            vec![("src/lib.rs", "pub mod a;\n"), ("src/a.rs", SILENT)],
            vec![],
            vec![],
            3,
        ),
        (
            "a silent child of a root that denies inherits a level an allow lowers",
            vec![("src/a.rs", DENY), ("src/a/b.rs", SILENT)],
            vec![],
            vec![],
            3,
        ),
        (
            "a silent child of a root that allows one lint and forbids the rest inherits the \
             allowance, which reaches it without a row of its own",
            vec![
                (
                    "src/a.rs",
                    "#![allow(clippy::disallowed_methods)]\n#![forbid(clippy::disallowed_types, \
                     clippy::disallowed_macros)]\nfn go() {}\n",
                ),
                ("src/a/b.rs", SILENT),
            ],
            vec![],
            vec![],
            1,
        ),
        (
            "`warn` is a statement without being a fence or an allowance",
            vec![(
                "src/a.rs",
                "#![warn(clippy::disallowed_methods)]\n#![forbid(clippy::disallowed_types, \
                 clippy::disallowed_macros)]\nfn go() {}\n",
            )],
            vec![],
            vec![],
            1,
        ),
        (
            "a child of a root that forbids in the production build only is reached by that \
             forbid; a lint the root leaves unstated is named in the root and in the child",
            vec![
                (
                    "src/a.rs",
                    "#![cfg_attr(not(test), forbid(clippy::disallowed_methods, \
                     clippy::disallowed_types))]\nfn go() {}\n",
                ),
                ("src/a/b.rs", SILENT),
            ],
            vec![],
            vec![],
            2,
        ),
    ] {
        let found = named(&files, &classified, &test_modules);
        assert_eq!(found.len(), expected, "{what}: {found:#?}");
    }

    let root_not_held = unclassified_production_files_leaving_a_governed_lint_unfenced(
        &tree(&[("src/lib.rs", "pub mod a;\n"), ("src/a.rs", SILENT)]),
        &[],
        &[],
        &|_| false,
    );
    assert_eq!(
        root_not_held.len(),
        6,
        "a silent root nobody holds to declarations is named for every lint too: \
         {root_not_held:#?}"
    );

    for (what, files, classified, test_modules) in [
        (
            "the file states every lint itself",
            vec![("src/a.rs", FORBID)],
            vec![],
            vec![],
        ),
        (
            "a `deny` is a statement here; whether it could be `forbid` is the fence sweep's \
             question, and the two roots that state one hold only declarations",
            vec![("src/a.rs", DENY)],
            vec![],
            vec![],
        ),
        (
            "a silent child under a forbidding root",
            vec![("src/a.rs", FORBID), ("src/a/b.rs", SILENT)],
            vec![],
            vec![],
        ),
        (
            "a silent grandchild under a forbidding `mod.rs` root",
            vec![("src/a/mod.rs", FORBID), ("src/a/b/c.rs", SILENT)],
            vec![],
            vec![],
        ),
        (
            "a silent module under a forbidding crate root",
            vec![("src/lib.rs", FORBID), ("src/a.rs", SILENT)],
            vec![],
            vec![],
        ),
        (
            "a classified module is the roll-call guard's, not this rule's",
            vec![("src/a.rs", SILENT)],
            vec!["src/a.rs"],
            vec![],
        ),
        (
            "a whole-file test module has no production region",
            vec![("src/a/tests.rs", SILENT)],
            vec![],
            vec!["src/a/tests.rs"],
        ),
        (
            "an example is its own crate root and reaches nothing in the library",
            vec![("examples/probe.rs", SILENT)],
            vec![],
            vec![],
        ),
    ] {
        let found = named(&files, &classified, &test_modules);
        assert!(found.is_empty(), "{what}: {found:#?}");
    }
}

pub(in crate::effects::tests) fn an_undecided_prologue_is_no_fence_to_the_censuses_that_read_one() {
    const LINT: &str = "clippy::disallowed_methods";
    for (what, prologue) in [
        (
            "a list entry rustc refuses",
            "#![forbid(clippy::disallowed_methods)]\n#![allow(footool::disallowed_types)]\n",
        ),
        (
            "a predicate the grammar refuses",
            "#![deny(clippy::disallowed_methods)]\n\
             #![cfg_attr(not(te st), allow(clippy::disallowed_methods))]\n",
        ),
        (
            "`warnings` lowering a `warn`",
            "#![warn(clippy::disallowed_methods)]\n#![allow(warnings)]\n",
        ),
        (
            "a platform the production valuations disagree on",
            "#![cfg_attr(unix, forbid(clippy::disallowed_methods))]\n",
        ),
        (
            "a `deny` without `clippy::`, which one Clippy takes and another does not know",
            "#![deny(disallowed_methods)]\n",
        ),
        (
            "a `forbid` without `clippy::`, which one Clippy takes and another does not know",
            "#![forbid(disallowed_methods)]\n",
        ),
    ] {
        let source = format!("{prologue}fn go() {{}}\n");
        let resolution = crate::effects::lint_levels::file_level_lint_resolution(&source, LINT);
        assert!(
            resolution.undecided && resolution.level.is_none(),
            "{what}: {resolution:?}"
        );
        for asked in [LINT, "disallowed_methods"] {
            assert!(
                !file_level_denies(&source, asked),
                "{what}, asked as `{asked}`: the per-site expectation rule read an undecided prologue \
                 as a fence"
            );
        }
        let own = unclassified_production_files_leaving_a_governed_lint_unfenced(
            &[("src/a.rs".to_owned(), source.clone())],
            &[],
            &[],
            &|_| false,
        );
        assert!(
            own.iter()
                .any(|line| line.starts_with(&format!("src/a.rs: `{LINT}`"))),
            "{what}: the roll-call guard read an undecided prologue as a fence: {own:#?}"
        );
        let inherited = unclassified_production_files_leaving_a_governed_lint_unfenced(
            &[
                ("src/a.rs".to_owned(), source.clone()),
                ("src/a/b.rs".to_owned(), "fn go() {}\n".to_owned()),
            ],
            &[],
            &["src/a.rs"],
            &|_| false,
        );
        assert!(
            inherited
                .iter()
                .any(|line| line.starts_with(&format!("src/a/b.rs: `{LINT}`"))),
            "{what}: a child took an undecided ancestor as the forbid it inherits: {inherited:#?}"
        );
    }
}

pub(in crate::effects::tests) fn every_unclassified_production_file_states_each_governed_lint_or_inherits_its_forbid()
 {
    let sources = scanned_sources();
    let stating = sources
        .iter()
        .filter(|(path, source)| {
            path.starts_with("src/")
                && !crate::effects::CLASSIFIED_MODULES.contains(&path.as_str())
                && USED_GOVERNED_LINTS.iter().all(|lint| {
                    crate::effects::lint_levels::file_level_lint_state(source, lint).is_some()
                })
        })
        .count();
    assert!(
        stating > 10,
        "only {stating} unclassified files state every governed lint at file level, so this \
         census is measuring nothing"
    );
    let named = unclassified_production_files_leaving_a_governed_lint_unfenced(
        &sources,
        crate::effects::CLASSIFIED_MODULES,
        DECLARATION_ONLY_MODULES,
        &is_whole_file_test_module,
    );
    assert!(
        named.is_empty(),
        "{} governed-lint pair(s) in production files outside `CLASSIFIED_MODULES` are fenced \
         by nothing: the file states no level for the lint and inherits no `forbid` from an \
         ancestor, so the shape Gate 5's fourth run executed in src/capacity.rs, and #318's \
         second MAIN review executed in src/plan/mod.rs, applies unchanged \
         (`GUARD-DECISION-SILENT-PRODUCTION-FILES-OUTSIDE-THE-ROLL-CALL`). Write \
         `#![forbid(clippy::disallowed_methods, clippy::disallowed_types, \
         clippy::disallowed_macros)]` in the file's prologue, `cfg_attr(not(test), forbid(..))` \
         for a lint only whole-file test children allow, or the fence at the root the file \
         descends from; a classified module is judged by the roll-call guard instead, and a \
         module `a_declaring_module_holds_declarations_and_re_exports_and_nothing_else` holds \
         code-free hosts nothing. The pairs:\n{named:#?}",
        named.len()
    );
}

const UNSTATED_GOVERNED_LINT_PAIRS_IN_CLASSIFIED_MODULES: usize = 29;

struct UnstatedLint {
    path: String,
    lint: &'static str,
    level: Option<&'static str>,
    inherited: Option<(String, &'static str)>,
}

impl UnstatedLint {
    fn describe(&self) -> String {
        let stated = match self.level {
            Some(level) => format!("{}: `{}` is `{level}` at file level", self.path, self.lint),
            None => format!("{}: `{}` is stated at no level", self.path, self.lint),
        };
        match &self.inherited {
            Some((ancestor, level)) => {
                format!("{stated}; the production build inherits `{level}` from {ancestor}")
            }
            None => format!("{stated}; the production build takes it from `-D warnings` alone"),
        }
    }
}

fn governed_lints_no_classified_module_states_at_file_level() -> Vec<UnstatedLint> {
    let sources: BTreeMap<String, String> = scanned_sources().into_iter().collect();
    let mut unstated = Vec::new();
    for path in crate::effects::CLASSIFIED_MODULES {
        let Some(source) = sources.get(*path) else {
            panic!(
                "{path} is in `CLASSIFIED_MODULES` and the scan of src/ and examples/ did not \
                 read it"
            );
        };
        let ancestors = ancestor_module_files(path, &sources);
        for lint in USED_GOVERNED_LINTS {
            let level = crate::effects::lint_levels::file_level_lint_state(source, lint);
            if matches!(level, Some("forbid" | "deny" | "allow" | "expect")) {
                continue;
            }
            let inherited = ancestors.iter().find_map(|ancestor| {
                sources
                    .get(ancestor)
                    .and_then(|above| {
                        crate::effects::lint_levels::file_level_lint_state(above, lint)
                    })
                    .map(|level| (ancestor.clone(), level))
            });
            unstated.push(UnstatedLint {
                path: (*path).to_owned(),
                lint,
                level,
                inherited,
            });
        }
    }
    unstated
}

pub(in crate::effects::tests) fn every_classified_module_carries_a_file_level_fence_or_allowance_of_a_governed_lint()
 {
    let unstated = governed_lints_no_classified_module_states_at_file_level();
    let mut per_file: BTreeMap<&str, usize> = BTreeMap::new();
    for entry in &unstated {
        *per_file.entry(entry.path.as_str()).or_default() += 1;
    }
    assert!(
        per_file.len() < crate::effects::CLASSIFIED_MODULES.len(),
        "no classified module states a governed lint at file level, so this census is \
         measuring nothing"
    );
    let neither: Vec<&str> = per_file
        .iter()
        .filter(|(_, count)| **count == USED_GOVERNED_LINTS.len())
        .map(|(path, _)| *path)
        .collect();
    assert!(
        neither.is_empty(),
        "each of these classified modules carries neither a file-level fence nor a file-level \
         allowance of any governed lint, so every governed lint takes its level in it from \
         `-D warnings` alone, which an inner `allow` the placement scan does not read -- \
         macro-written, or spelled apart -- lowers: the shape Gate 5's fourth run executed in \
         src/capacity.rs and src/runner/invocation.rs \
         (`G5RUN4-RESIDUAL-BYPASS-OUTSIDE-THE-Q5-CARVE-OUT`). Write \
         `#![forbid(clippy::disallowed_methods, clippy::disallowed_types, \
         clippy::disallowed_macros)]` in its prologue, `deny` for a lint an allowance below \
         it needs (`every_fence_of_a_governed_lint_forbids_wherever_forbid_would_compile` says \
         which), or the module-level allow {ALLOWLIST_TOML} records:\n{neither:#?}"
    );
}

pub(in crate::effects::tests) fn the_governed_lint_pairs_classified_modules_leave_unstated_only_shrink()
 {
    let unstated = governed_lints_no_classified_module_states_at_file_level();
    let listed: Vec<String> = unstated.iter().map(UnstatedLint::describe).collect();
    let pinned = UNSTATED_GOVERNED_LINT_PAIRS_IN_CLASSIFIED_MODULES;
    let direction = if unstated.len() > pinned {
        "a classified module leaves a governed lint's level unstated that was stated before, \
         or arrived leaving one unstated, or the pin was lowered below what the tree states; \
         fence the pair -- `forbid`, or `deny` where an allowance below it makes `forbid` \
         E0453 -- record its allowance, or restore the pin"
    } else {
        "a pair was fenced or recorded; lower `UNSTATED_GOVERNED_LINT_PAIRS_IN_CLASSIFIED_MODULES` \
         to the count found, so the residue only ever shrinks"
    };
    assert_eq!(
        unstated.len(),
        pinned,
        "{} governed-lint pairs in classified modules are stated at no file level against \
         {pinned} pinned: {direction}. The pin counts what each prologue states, not which \
         pairs are lowerable: a pair's level in the production build is an ancestor's `forbid`, \
         which no inner `allow` lowers, an ancestor's `deny`, which one the placement scan does \
         not read lowers, or `-D warnings` alone, which one lowers too; each pair below says \
         which. The pairs:\n{listed:#?}",
        unstated.len()
    );
}
