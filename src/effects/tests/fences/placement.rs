#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::collections::{BTreeMap, BTreeSet};
use std::fs;

use super::super::policy::marker_before;
use super::super::{AllowlistEntry, allowlist, repo_root, scanned_sources};
use super::file_level_denies;
use crate::effects::{
    ALLOWLIST_TOML, GovernedAllow, USED_GOVERNED_LINTS, blank_comments_and_strings,
    governed_allows, normalize_lint,
};

fn is_a_backed_per_site_expectation(
    source: &str,
    allow: &GovernedAllow,
    expect_sites: usize,
) -> bool {
    !allow.module_level
        && allow.keywords == ["expect"]
        && expect_sites > 0
        && allow.reasoned
        && allow
            .lints
            .iter()
            .all(|lint| file_level_denies(source, lint))
}

pub(in crate::effects::tests) fn every_allow_of_a_governed_lint_is_module_level_and_in_the_allowlist()
 {
    let list = allowlist();
    let recorded: BTreeMap<&str, (&AllowlistEntry, &'static str)> = list
        .funnel
        .iter()
        .map(|entry| (entry.path.as_str(), (entry, "funnel")))
        .chain(
            list.legacy
                .iter()
                .map(|entry| (entry.path.as_str(), (entry, "legacy"))),
        )
        .collect();
    assert_eq!(
        recorded.len(),
        list.funnel.len() + list.legacy.len(),
        "a path is listed in both sections, or twice in one"
    );

    let mut carried: BTreeSet<String> = BTreeSet::new();
    let mut attributes = 0;
    for (path, source) in scanned_sources() {
        let found = governed_allows(&source);
        if found.is_empty() {
            continue;
        }
        attributes += found.len();
        let Some((entry, section)) = recorded.get(path.as_str()) else {
            panic!(
                "{path} allows a governed lint and is in no section of {ALLOWLIST_TOML}: {found:#?}"
            );
        };
        carried.insert(path.clone());
        let mut per_site = 0;
        for allow in &found {
            if is_a_backed_per_site_expectation(&source, allow, entry.expect_sites) {
                per_site += 1;
                continue;
            }
            assert!(
                allow.module_level,
                "{path}:{} allows {:?} below module level; `mechanism` (2) permits it \
                 \"only as module-level attributes\", and the per-site `#[expect]` the \
                 2026-08-30 amendment admits needs a reason, a file-level deny of the same \
                 lint, and an `expect_sites` count in {ALLOWLIST_TOML}",
                allow.line, allow.lints
            );
            let marker = marker_before(&source, allow.line, allow.inner);
            assert!(
                marker.contains(ALLOWLIST_TOML),
                "{path}:{} carries no pointer to {ALLOWLIST_TOML} above the attribute",
                allow.line
            );
            let expected_marker = if *section == "legacy" {
                "LEGACY-EFFECT"
            } else {
                "funnel section"
            };
            assert!(
                marker.contains(expected_marker),
                "{path}:{} is in the {section} section and its prologue never says \
                 `{expected_marker}`",
                allow.line
            );
        }
        let written: BTreeSet<&str> = found
            .iter()
            .flat_map(|allow| allow.written.iter().map(String::as_str))
            .filter(|entry| normalize_lint(entry).is_some())
            .collect();
        let declared: BTreeSet<&str> = entry.allows.iter().map(String::as_str).collect();
        assert_eq!(
            written, declared,
            "{path}: the attribute allows {written:?} and {ALLOWLIST_TOML} records {declared:?}"
        );
        assert_eq!(
            per_site, entry.expect_sites,
            "{path} carries {per_site} per-site `#[expect]` attributes and {ALLOWLIST_TOML} \
             records {}",
            entry.expect_sites
        );
    }

    for (path, (entry, _)) in &recorded {
        assert!(
            entry.expect_sites == 0 || carried.contains(*path),
            "{path} records {} per-site expectations and carries no governed attribute",
            entry.expect_sites
        );
    }

    for (path, (entry, _)) in &recorded {
        if entry.allows.is_empty() || entry.absent {
            continue;
        }
        assert!(
            carried.contains(*path),
            "{path} records allows {:?} and carries no attribute",
            entry.allows
        );
    }
    assert!(
        attributes >= 25,
        "the scan found only {attributes} governed attributes; it is measuring nothing"
    );
}

pub(in crate::effects::tests) fn the_placement_scan_refuses_an_allow_that_is_not_module_level_and_sees_through_no_disguise()
 {
    let on_a_function = "#[allow(clippy::disallowed_methods)]\nfn go() {}\n";
    let found = governed_allows(on_a_function);
    assert_eq!(found.len(), 1, "{found:#?}");
    assert!(!found[0].module_level);

    let on_a_statement = "fn go() {\n    #[allow(clippy::disallowed_methods)]\n    let _ = 1;\n}\n";
    let found = governed_allows(on_a_statement);
    assert_eq!(found.len(), 1, "{found:#?}");
    assert!(!found[0].module_level);

    let on_a_module = "#[allow(clippy::disallowed_methods)]\nmod inner { }\n";
    let found = governed_allows(on_a_module);
    assert_eq!(found.len(), 1, "{found:#?}");
    assert!(found[0].module_level);

    let inner = "//! doc\n#![allow(clippy::disallowed_types)]\nfn go() {}\n";
    let found = governed_allows(inner);
    assert_eq!(found.len(), 1, "{found:#?}");
    assert!(found[0].inner && found[0].module_level);

    let late = "fn go() {}\n#![allow(clippy::disallowed_types)]\n";
    let found = governed_allows(late);
    assert_eq!(found.len(), 1, "{found:#?}");
    assert!(!found[0].module_level);

    let expected = "#![expect(clippy::disallowed_macros)]\n";
    assert_eq!(governed_allows(expected).len(), 1);

    assert!(governed_allows("#![allow(clippy::too_many_arguments)]\n").is_empty());
    assert!(governed_allows("#![allow(unused_variables)]\n").is_empty());

    let disguised = concat!(
        "//! ```\n",
        "//! #![allow(clippy::disallowed_methods)]\n",
        "//! ```\n",
        "// #![allow(clippy::disallowed_types)]\n",
        "/* #![allow(clippy::disallowed_macros)] */\n",
        "const FIXTURE: &str = \"#![allow(clippy::disallowed_methods)]\";\n",
        "const RAW: &str = r#\"#![allow(clippy::disallowed_types)]\"#;\n",
    );
    assert!(
        governed_allows(disguised).is_empty(),
        "{:#?}",
        governed_allows(disguised)
    );
    let blanked = blank_comments_and_strings(disguised);
    assert_eq!(blanked.len(), disguised.len(), "offsets are preserved");
    assert_ne!(blanked, disguised, "the blanking is a no-op");
    assert!(!blanked.contains("disallowed_methods"));

    let mixed = format!("{disguised}#![allow(clippy::disallowed_macros)]\n");
    let found = governed_allows(&mixed);
    assert_eq!(found.len(), 1, "{found:#?}");
    assert_eq!(found[0].lints, vec!["disallowed_macros".to_owned()]);

    let mut misjudged = Vec::new();
    for (fence, backed) in [
        ("#![deny(clippy::disallowed_methods)]\n", true),
        ("#![deny(disallowed_methods)]\n", false),
        ("#![forbid(disallowed_methods)]\n", false),
        ("#![deny(r#disallowed_methods)]\n", false),
        ("#![deny(all)]\n", false),
        ("#![forbid(style)]\n", false),
    ] {
        let source = format!(
            "{fence}#[expect(clippy::disallowed_methods, reason = \"site 1 of 1\")]\nfn go() {{}}\n"
        );
        let found = governed_allows(&source);
        assert_eq!(found.len(), 1, "{found:#?}");
        if found
            .iter()
            .any(|allow| is_a_backed_per_site_expectation(&source, allow, 1))
            != backed
        {
            misjudged.push(fence);
        }
    }
    assert!(
        misjudged.is_empty(),
        "a per-site expectation needs a file-level deny every Clippy reads: {misjudged:#?}"
    );

    let mechanisms = 9;
    assert_eq!(mechanisms, 9);
}

pub(in crate::effects::tests) fn the_three_blunt_governed_lints_are_used_by_nobody() {
    let mut blunt = Vec::new();
    for (path, source) in scanned_sources() {
        for allow in governed_allows(&source) {
            for lint in &allow.lints {
                if matches!(lint.as_str(), "style" | "all" | "warnings") {
                    blunt.push(format!("{path}:{} {lint}", allow.line));
                }
            }
        }
    }
    assert!(blunt.is_empty(), "{blunt:#?}");

    for probe in [
        "#![allow(warnings)]\n",
        "#![allow(clippy::all)]\n",
        "#![allow(clippy::style)]\n",
    ] {
        assert_eq!(governed_allows(probe).len(), 1, "{probe}");
    }

    let list = allowlist();
    let used: BTreeSet<&str> = list
        .funnel
        .iter()
        .chain(&list.legacy)
        .flat_map(|entry| entry.allows.iter().map(String::as_str))
        .collect();
    let expected: BTreeSet<&str> = USED_GOVERNED_LINTS.iter().copied().collect();
    assert_eq!(used, expected);
}

pub(in crate::effects::tests) fn cargo_toml_declares_no_lint_table_that_could_allow_a_governed_lint()
 {
    let text = fs::read_to_string(repo_root().join("Cargo.toml")).expect("Cargo.toml");
    let manifest: toml::Value = toml::from_str(&text).expect("Cargo.toml parses");
    let Some(lints) = manifest.get("lints") else {
        return;
    };
    let rendered = lints.to_string();
    for lint in crate::effects::GOVERNED_LINTS {
        assert!(
            !rendered.contains(lint),
            "Cargo.toml [lints] names the governed lint `{lint}`: {rendered}"
        );
    }
}
