#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

pub(super) fn assert_every_container_effect_in_the_tree_goes_through_the_funnel() {
    const PRIMITIVES: &[&str] = &[
        "runtime.create(",
        "runtime.start(",
        "runtime.stop(",
        "runtime.remove(",
        "view.materialize(",
        "view.discard(",
        ".materialize(",
        ".discard(",
    ];
    const FUNNEL: &str = "src/runner/container/ops.rs";

    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut offenders = Vec::new();
    let mut scanned = 0;
    for path in walk(&root.join("src")) {
        let relative = path
            .strip_prefix(&root)
            .expect("under the manifest")
            .to_string_lossy()
            .replace('\\', "/");
        if relative == FUNNEL {
            continue;
        }
        if relative == "src/runner/container/fake.rs"
            || relative == "src/runner/container/tests.rs"
            || relative == "src/runner/container/exec/tests.rs"
        {
            continue;
        }
        let source = fs::read_to_string(&path).expect("read source");
        let production =
            crate::effects::blank_comments_and_strings(&crate::effects::production_region(&source));
        scanned += 1;
        for primitive in PRIMITIVES {
            if production.contains(primitive) {
                offenders.push(format!("{relative} names `{primitive}`"));
            }
        }
    }
    assert!(scanned > 20, "the walk found the tree: {scanned}");
    assert!(offenders.is_empty(), "{offenders:#?}");

    let funnel = fs::read_to_string(root.join(FUNNEL)).expect("the funnel");
    let production =
        crate::effects::blank_comments_and_strings(&crate::effects::production_region(&funnel));
    for primitive in [
        "runtime.create(",
        "runtime.start(",
        "runtime.stop(",
        "runtime.remove(",
    ] {
        assert!(
            production.contains(primitive),
            "the funnel does not name `{primitive}`; the census above is measuring nothing"
        );
    }
}

pub(super) fn walk(dir: &Path) -> Vec<PathBuf> {
    let mut entries: Vec<PathBuf> = fs::read_dir(dir)
        .expect("read src")
        .map(|entry| entry.expect("entry").path())
        .collect();
    entries.sort();
    let mut found = Vec::new();
    for path in entries {
        if path.is_dir() {
            found.extend(walk(&path));
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            found.push(path);
        }
    }
    found
}

fn stated_lint_level(source: &str, lint: &str) -> Option<&'static str> {
    crate::effects::lint_levels::file_level_lint_state(source, lint)
}

fn closes_the_hole(stated: Option<&str>) -> bool {
    matches!(stated, Some("allow" | "deny" | "forbid"))
}

fn allowlist_records(path: &str, lint: &str) -> bool {
    let raw = fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("effects")
            .join("allowlist.toml"),
    )
    .expect("the allowlist");
    raw.split("[[")
        .filter(|block| block.contains(&format!("path = \"{path}\"")))
        .any(|block| {
            let Some(allows) = block.split("allows = [").nth(1) else {
                return false;
            };
            let end = allows.find(']').unwrap_or(allows.len());
            allows[..end].contains(lint)
        })
}

pub(super) fn assert_every_child_module_of_the_container_funnel_states_its_own_lint_level() {
    const GOVERNED: [&str; 3] = [
        "clippy::disallowed_methods",
        "clippy::disallowed_types",
        "clippy::disallowed_macros",
    ];
    const FUNNELS: [&str; 5] = [
        "src/runner/container.rs",
        "src/agent/proc.rs",
        "src/runner/host.rs",
        "src/rundir.rs",
        "src/workspace_manager.rs",
    ];
    const FORBIDDEN_IN_A_FUNNEL: [(&str, &str); 6] = [
        ("src/runner/container.rs", "clippy::disallowed_macros"),
        ("src/agent/proc.rs", "clippy::disallowed_macros"),
        ("src/runner/host.rs", "clippy::disallowed_methods"),
        ("src/runner/host.rs", "clippy::disallowed_macros"),
        ("src/rundir.rs", "clippy::disallowed_macros"),
        ("src/workspace_manager.rs", "clippy::disallowed_macros"),
    ];
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));

    let mut children: Vec<PathBuf> = Vec::new();
    let mut with_children = 0_usize;
    for funnel in FUNNELS {
        let directory = root.join(funnel.strip_suffix(".rs").unwrap_or(funnel));
        if !directory.is_dir() {
            continue;
        }
        with_children += 1;
        let arm = walk(&directory);
        assert!(
            !arm.is_empty(),
            "`{funnel}` has a child directory and the walk returned no file from it, so \
             this funnel's arm of the census is measuring nothing"
        );
        children.extend(arm);
    }
    children.sort();
    assert_eq!(
        with_children,
        FUNNELS.len(),
        "only {with_children} of the {} funnels have an out-of-line child directory; the \
         census is scoped to fewer module trees than the list names",
        FUNNELS.len()
    );
    assert!(
        children.len() >= 9,
        "the walk found only {} child modules; the census is measuring nothing",
        children.len()
    );
    assert!(
        children.contains(&root.join("src/agent/proc/test_support/readiness.rs")),
        "`src/agent/proc/test_support/readiness.rs` is not in the census domain: {children:#?}"
    );
    for child in [
        "src/rundir/classify.rs",
        "src/rundir/discovery.rs",
        "src/rundir/names.rs",
        "src/rundir/ownership.rs",
        "src/rundir/retention.rs",
    ] {
        assert!(
            children.contains(&root.join(child)),
            "the RunDir funnel's child `{child}` is not in the census domain: {children:#?}"
        );
    }
    for child in [
        "src/workspace_manager/containment.rs",
        "src/workspace_manager/fixture.rs",
        "src/workspace_manager/hooks.rs",
        "src/workspace_manager/naming.rs",
        "src/workspace_manager/object.rs",
        "src/workspace_manager/parsers.rs",
        "src/workspace_manager/residue.rs",
        "src/workspace_manager/snapshot_ref.rs",
        "src/workspace_manager/tests.rs",
        "src/workspace_manager/worktree.rs",
    ] {
        assert!(
            children.contains(&root.join(child)),
            "the schema-4 workspace funnel's child `{child}` is not in the census \
             domain: {children:#?}"
        );
    }

    let mut missing = Vec::new();
    let mut unlisted = Vec::new();
    let mut cells = 0;
    for path in &children {
        let relative = path
            .strip_prefix(&root)
            .expect("under the manifest")
            .to_string_lossy()
            .replace('\\', "/");
        let source = fs::read_to_string(path).expect("read source");
        for lint in GOVERNED {
            cells += 1;
            let stated = stated_lint_level(&source, lint);
            if stated == Some("allow") && !allowlist_records(&relative, lint) {
                unlisted.push(format!(
                    "{relative} allows `{lint}` and effects/allowlist.toml does not record it"
                ));
            } else if !closes_the_hole(stated) {
                missing.push(match stated {
                    None => format!("{relative} states no file-module-level level for `{lint}`"),
                    Some(weaker) => format!(
                        "{relative} states `{weaker}` for `{lint}`, which is not a build error"
                    ),
                });
            }
        }
    }
    assert!(
        missing.is_empty(),
        "a child of a Process or Container funnel inherits its allow instead of stating a \
         level of its own, which is `PR6-LANEF-004` reopening:\n{missing:#?}"
    );
    assert!(unlisted.is_empty(), "{unlisted:#?}");
    assert_eq!(cells, children.len() * 3);

    for funnel in FUNNELS {
        let source = fs::read_to_string(root.join(funnel)).expect("a funnel module");
        for lint in GOVERNED {
            let forbidden = FORBIDDEN_IN_A_FUNNEL.contains(&(funnel, lint));
            let level = if forbidden { "forbid" } else { "allow" };
            assert_eq!(
                stated_lint_level(&source, lint),
                Some(level),
                "the funnel `{funnel}` no longer states `{level}` for `{lint}`"
            );
            assert_eq!(
                allowlist_records(funnel, lint),
                !forbidden,
                "the allowlist row of `{funnel}` disagrees with its `{level}` of `{lint}`"
            );
        }
    }

    let readiness = fs::read_to_string(root.join("src/agent/proc/test_support/readiness.rs"))
        .expect("the readiness child");
    for lint in GOVERNED {
        let level = if lint == GOVERNED[0] {
            "deny"
        } else {
            "forbid"
        };
        assert_eq!(
            stated_lint_level(&readiness, lint),
            Some(level),
            "`readiness.rs` no longer states `{level}` for `{lint}` at file scope"
        );
    }
    assert!(allowlist_records(
        "src/agent/proc/test_support/readiness.rs",
        GOVERNED[0]
    ));
    for denied in [GOVERNED[1], GOVERNED[2]] {
        assert!(
            !allowlist_records("src/agent/proc/test_support/readiness.rs", denied),
            "the readiness row records `{denied}`, which the file denies without excepting \
             any site of it"
        );
    }

    assert!(closes_the_hole(Some("deny")));
    assert!(closes_the_hole(Some("forbid")));
    assert!(closes_the_hole(Some("allow")));
    assert!(!closes_the_hole(Some("warn")));
    assert!(!closes_the_hole(Some("expect")));
    assert!(!closes_the_hole(None));

    assert_eq!(
        stated_lint_level("fn go() {}\n", GOVERNED[0]),
        None,
        "a file that states nothing must read as stating nothing"
    );
    for item_level in [
        "#[deny(clippy::disallowed_methods)]\nfn go() {}\n",
        "#[allow(clippy::disallowed_methods)]\nfn go() {}\n",
        "fn go() {\n    #[deny(clippy::disallowed_methods)]\n    let _ = ();\n}\n",
        "mod inner {\n    #![deny(clippy::disallowed_methods)]\n}\n",
    ] {
        assert_eq!(
            stated_lint_level(item_level, GOVERNED[0]),
            None,
            "an attribute below the file module read as the file's own level: {item_level:?}"
        );
    }
    assert_eq!(
        stated_lint_level(
            "fn go() {}\n#![deny(clippy::disallowed_methods)]\n",
            GOVERNED[0]
        ),
        None,
        "an inner attribute after the first item is not a file-module-level one"
    );
    assert_eq!(
        stated_lint_level("#![forbid(clippy::disallowed_methods)]\n", GOVERNED[0]),
        Some("forbid")
    );
    assert_eq!(
        stated_lint_level("#![warn(clippy::disallowed_methods)]\n", GOVERNED[0]),
        Some("warn")
    );
    assert_eq!(
        stated_lint_level("#![deny(disallowed_methods)]\n", GOVERNED[0]),
        None,
        "a name without `clippy::` states nothing to a Clippy that does not know it"
    );
    assert_eq!(
        stated_lint_level(
            "//! docs\n#![allow(clippy::too_many_arguments)]\n#![deny(clippy::disallowed_types)]\n",
            GOVERNED[1]
        ),
        Some("deny")
    );
    assert_eq!(
        stated_lint_level("#![allowance(clippy::disallowed_methods)]\n", GOVERNED[0]),
        None,
        "a longer attribute name that merely starts with a level is not that level"
    );
    for (fixture, lint, expected) in [
        (
            "#![deny(clippy::disallowed_methods)]\n",
            GOVERNED[0],
            Some("deny"),
        ),
        (
            "#![forbid(clippy::disallowed_types)]\n",
            GOVERNED[1],
            Some("forbid"),
        ),
        (
            "//! docs\n#![allow(clippy::disallowed_methods)]\n#![deny(clippy::disallowed_macros)]\n",
            GOVERNED[2],
            Some("deny"),
        ),
        (
            "#[deny(clippy::disallowed_methods)]\nfn go() {}\n",
            GOVERNED[0],
            None,
        ),
        (
            "fn go() {}\n#![deny(clippy::disallowed_methods)]\n",
            GOVERNED[0],
            None,
        ),
    ] {
        assert_eq!(stated_lint_level(fixture, lint), expected, "{fixture:?}");
        assert_eq!(
            stated_lint_level(&fixture.replace('\n', "\r\n"), lint),
            expected,
            "CRLF changed the answer for {fixture:?}"
        );
    }
    for path in [
        "src/agent/proc/test_support/readiness.rs",
        "src/runner/container/env.rs",
    ] {
        let text = fs::read_to_string(root.join(path)).expect("a funnel child");
        for lint in GOVERNED {
            assert_eq!(
                stated_lint_level(&text, lint),
                stated_lint_level(&text.replace('\n', "\r\n"), lint),
                "{path} reads differently under CRLF for `{lint}`"
            );
        }
    }
    assert_eq!(
        stated_lint_level(
            "//! #![allow(clippy::disallowed_methods)]\nfn go() {}\n",
            GOVERNED[0]
        ),
        None,
        "a level quoted in a doc comment is not a level"
    );
    assert_eq!(
        stated_lint_level(
            "const P: &str = \"#![allow(clippy::disallowed_methods)]\";\n",
            GOVERNED[0]
        ),
        None,
        "a level quoted in a string literal is not a level"
    );
    assert_eq!(
        stated_lint_level("#![deny(clippy::disallowed_methods)]\n", GOVERNED[0]),
        Some("deny")
    );
    assert_eq!(
        stated_lint_level("#![allow(clippy::disallowed_methods)]\n", GOVERNED[0]),
        Some("allow")
    );
    assert!(!allowlist_records(
        "src/runner/container/env.rs",
        GOVERNED[0]
    ));
    assert!(allowlist_records(
        "src/runner/container/tests.rs",
        GOVERNED[0]
    ));
    assert!(!allowlist_records(
        "src/runner/container/tests.rs",
        GOVERNED[1]
    ));
    assert!(!allowlist_records(
        "src/agent/proc/test_support/readiness/nowhere.rs",
        GOVERNED[0]
    ));
}

fn collapsed_prose(text: &str) -> String {
    let mut out = String::new();
    for line in text.lines() {
        let line = line.trim();
        let line = line
            .strip_prefix("//!")
            .or_else(|| line.strip_prefix("///"))
            .or_else(|| line.strip_prefix("//"))
            .unwrap_or(line);
        let line = line.strip_suffix('\\').unwrap_or(line);
        for wordish in line.split_whitespace() {
            if !out.is_empty() {
                out.push(' ');
            }
            out.push_str(wordish);
        }
    }
    out
}

fn denied_call_needles() -> Vec<(String, Vec<String>)> {
    let denylist = fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(crate::effects::CLIPPY_TOML),
    )
    .expect("clippy.toml");
    let table = denylist
        .split("disallowed-methods = [")
        .nth(1)
        .expect("the disallowed-methods table")
        .split("\n]")
        .next()
        .expect("the table ends");
    let mut needles = Vec::new();
    for line in table.lines() {
        let Some(rest) = line.split("path = \"").nth(1) else {
            continue;
        };
        let Some(path) = rest.split('"').next() else {
            continue;
        };
        let segments: Vec<&str> = path.split("::").collect();
        let Some(last) = segments.last() else {
            continue;
        };
        let mut forms = Vec::new();
        if let Some(penult) = segments.len().checked_sub(2).map(|at| segments[at]) {
            forms.push(format!("{penult}::{last}("));
            if penult.starts_with(char::is_uppercase) {
                forms.push(format!(".{last}("));
            }
        } else {
            forms.push(format!("{last}("));
        }
        needles.push((path.to_owned(), forms));
    }
    assert!(
        needles.len() > 50,
        "only {} denied methods were read out of clippy.toml",
        needles.len()
    );
    needles
}

fn denied_calls_in(source: &str) -> BTreeMap<String, usize> {
    let code = crate::effects::blank_comments_and_strings(source);
    let mut found = BTreeMap::new();
    for (path, forms) in denied_call_needles() {
        let count: usize = forms.iter().map(|form| code.matches(form).count()).sum();
        if count > 0 {
            found.insert(path, count);
        }
    }
    found
}

#[test]
fn the_readiness_allowance_names_the_paths_it_is_written_against() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let readiness = root.join("src/agent/proc/test_support/readiness.rs");
    let source = fs::read_to_string(&readiness).expect("the readiness module");

    let expected: BTreeMap<String, usize> = [
        ("std::fs::File::create_new", 1),
        ("std::io::Write::write_all", 1),
        ("std::io::Write::flush", 1),
        ("std::fs::rename", 1),
        ("std::fs::remove_file", 2),
    ]
    .into_iter()
    .map(|(path, count)| ((*path).to_owned(), count))
    .collect();

    let found = denied_calls_in(&source);
    assert_eq!(
        found, expected,
        "the denied primitives readiness.rs reaches are not the ones its allowlist row is \
         written against"
    );
    assert_eq!(found.len(), 5, "five distinct denied paths");
    assert_eq!(
        found.values().sum::<usize>(),
        6,
        "six sites across those five paths"
    );

    assert_eq!(
        denied_calls_in(&source.replace('\n', "\r\n")),
        found,
        "the denied-call census answers differently under CRLF"
    );

    let allowlist = fs::read_to_string(root.join("effects/allowlist.toml")).expect("the allowlist");
    let row = allowlist
        .split("[[")
        .find(|block| block.contains("path = \"src/agent/proc/test_support/readiness.rs\""))
        .expect("the readiness row");
    let readiness_source =
        fs::read_to_string(root.join("src/agent/proc/test_support/readiness.rs"))
            .expect("the readiness module");
    for (record, text, phrase) in [
        (
            "effects/allowlist.toml",
            row,
            "FIVE DISTINCT DENIED PATHS ACROSS SIX SITES",
        ),
        (
            "src/agent/proc/test_support/readiness.rs",
            readiness_source.as_str(),
            "five distinct denied paths across six sites",
        ),
    ] {
        for spelling in [text.to_owned(), text.replace('\n', "\r\n")] {
            assert!(
                collapsed_prose(&spelling).contains(phrase),
                "{record} no longer states `{phrase}`"
            );
        }
    }

    let collapsed_row = collapsed_prose(row);
    for path in expected.keys() {
        assert!(
            collapsed_row.contains(path.as_str()),
            "the readiness allowlist row does not name `{path}`"
        );
    }
}
#[test]
fn every_view_discard_removes_through_the_one_racing_removal() {
    const SUBSTRATE: &[&str] = &[
        "src/runner/container/fake.rs",
        "src/runner/container/tests.rs",
        "src/runner/container/census/tests.rs",
        "src/runner/container/exec/tests.rs",
        "src/runner/container/resolve/tests.rs",
        "src/runner/host/tests.rs",
    ];

    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut offenders = Vec::new();
    let mut occurrences = 0;
    let mut excluded = 0;
    for path in walk(&root.join("src/runner")) {
        let relative = path
            .strip_prefix(&root)
            .expect("under the manifest")
            .to_string_lossy()
            .replace('\\', "/");
        if SUBSTRATE.contains(&relative.as_str()) {
            excluded += 1;
            continue;
        }
        let source = fs::read_to_string(&path).expect("read source");
        let production =
            crate::effects::blank_comments_and_strings(&crate::effects::production_region(&source));
        let flat = production.split_whitespace().collect::<Vec<_>>().join(" ");
        let removals = flat.matches("remove_dir_all(").count();
        let authorised = flat
            .matches("racing_removal(path, || fs::remove_dir_all(path))")
            .count();
        occurrences += removals;
        if removals != authorised {
            offenders.push(format!(
                "{relative} has {removals} directory removal(s) and {authorised} of them go \
                 through `racing_removal`; a `match` on `remove_dir_all` that tolerates only \
                 `NotFound` refuses the loser of a Windows delete-pending race"
            ));
        }
    }
    assert_eq!(
        excluded,
        SUBSTRATE.len(),
        "a file named in SUBSTRATE is not in the tree, so the exclusion is stale"
    );
    assert!(
        occurrences >= 2,
        "the census found {occurrences} directory removals in the production region of \
         src/runner; it is measuring nothing"
    );
    assert!(offenders.is_empty(), "{offenders:#?}");
}
