#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use super::super::lint_levels::{
    Applied, applied_attributes, attribute_arguments, attribute_name, top_level_arguments,
};
use super::super::{
    ALLOWLIST_TOML, Predicate, USED_GOVERNED_LINTS, blank_comments_and_strings, governed_allows,
    normalize_lint, parse_predicate, with_literal_identity,
};
use super::cfg::WHOLE_FILE_TEST_MODULES;
use super::ci_model::{self, CI_TARGETS};
use super::denylist::{DECLARATION_ONLY_MODULES, governed_lints_in_use};
use super::policy::marker_before;
use super::{AllowlistEntry, allowlist, clippy_outcomes, repo_root, scanned_sources, scratch_dir};

pub(super) fn file_level_denies(source: &str, lint: &str) -> bool {
    matches!(
        crate::effects::lint_levels::file_level_lint_state(source, lint),
        Some("deny" | "forbid")
    )
}

pub(super) fn every_allow_of_a_governed_lint_is_module_level_and_in_the_allowlist() {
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
            if !allow.module_level
                && allow.keywords == ["expect"]
                && entry.expect_sites > 0
                && allow.reasoned
                && allow
                    .lints
                    .iter()
                    .all(|lint| file_level_denies(&source, lint))
            {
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

pub(super) fn module_directory(path: &Path) -> PathBuf {
    let heads_its_directory = path
        .file_name()
        .is_some_and(|file| file == "mod.rs" || file == "lib.rs" || file == "main.rs");
    match path.parent() {
        Some(directory) if heads_its_directory => directory.to_path_buf(),
        _ => path.with_extension(""),
    }
}

fn governed_deny_lists_written_anywhere(source: &str) -> Vec<BTreeSet<&'static str>> {
    let text: String = blank_comments_and_strings(source)
        .chars()
        .filter(|character| !super::super::is_rustc_whitespace(*character))
        .collect();
    let used = governed_lints_in_use();
    let mut lists = Vec::new();
    let mut pieces = text.split("deny(");
    let mut before = pieces.next().unwrap_or_default();
    for piece in pieces {
        let part_of_a_longer_word = before
            .chars()
            .next_back()
            .is_some_and(|last| last.is_alphanumeric() || last == '_');
        if !part_of_a_longer_word {
            let list: BTreeSet<&'static str> = piece
                .split(')')
                .next()
                .unwrap_or_default()
                .split(',')
                .filter_map(normalize_lint)
                .filter(|lint| used.contains(*lint))
                .collect();
            if !list.is_empty() {
                lists.push(list);
            }
        }
        before = piece;
    }
    lists
}

fn fences_that_deny_where_forbid_would_compile(sources: &[(String, String)]) -> Vec<String> {
    let allowed: Vec<(&Path, BTreeSet<&'static str>)> = sources
        .iter()
        .map(|(path, source)| {
            let lints: BTreeSet<&'static str> = governed_allows(source)
                .iter()
                .flat_map(|allow| allow.lints.iter())
                .filter_map(|lint| normalize_lint(lint))
                .collect();
            (Path::new(path), lints)
        })
        .filter(|(_, lints)| !lints.is_empty())
        .collect();
    let mut wrong = Vec::new();
    for (path, source) in sources {
        let read: BTreeSet<&'static str> = USED_GOVERNED_LINTS
            .iter()
            .filter(|lint| {
                crate::effects::lint_levels::file_level_lint_state(source, lint) == Some("deny")
            })
            .filter_map(|lint| normalize_lint(lint))
            .collect();
        let lists = governed_deny_lists_written_anywhere(source);
        let swept: BTreeSet<&'static str> = lists.iter().flatten().copied().collect();
        for lint in read.difference(&swept) {
            wrong.push(format!(
                "{path}: `file_level_lint_state` reads `deny` of `{lint}` and the sweep for a \
                 written `deny(` found none, so the two disagree and this census measures nothing"
            ));
        }
        let file = Path::new(path);
        let below = module_directory(file);
        let refused: BTreeSet<&'static str> = allowed
            .iter()
            .filter(|(other, _)| *other == file || other.starts_with(&below))
            .flat_map(|(_, lints)| lints.iter().copied())
            .collect();
        for list in lists {
            if !list.is_disjoint(&refused) {
                continue;
            }
            wrong.push(format!(
                "{path} fences {list:?} with `deny`, and no allowance of any of them sits in it \
                 or in a module file below it, so `forbid` compiles here and would make an inner \
                 `allow` E0453 instead of a level an attribute can reopen{}",
                if list.is_subset(&read) {
                    ""
                } else {
                    "; `file_level_lint_state` does not read this attribute as the file's level"
                }
            ));
        }
    }
    wrong
}

pub(super) fn the_fence_rule_names_a_deny_that_could_forbid_and_excuses_one_that_could_not() {
    fn tree(files: &[(&str, &str)]) -> Vec<(String, String)> {
        files
            .iter()
            .map(|(path, source)| ((*path).to_owned(), (*source).to_owned()))
            .collect()
    }
    const DENY: &str = "#![deny(clippy::disallowed_methods)]\nfn go() {}\n";
    const FORBID: &str = "#![forbid(clippy::disallowed_methods)]\nfn go() {}\n";
    const ALLOW: &str = "#![allow(clippy::disallowed_methods)]\nfn go() {}\n";

    let named = fences_that_deny_where_forbid_would_compile(&tree(&[
        ("src/a.rs", FORBID),
        ("src/a/b.rs", DENY),
        ("src/c.rs", ALLOW),
    ]));
    assert_eq!(named.len(), 1, "{named:#?}");
    assert!(
        named.iter().all(|line| line.starts_with("src/a/b.rs ")),
        "the refusal names the file that dropped to `deny`: {named:#?}"
    );

    for (what, files) in [
        ("every fence forbids", vec![("src/a.rs", FORBID)]),
        (
            "an out-of-line child allows",
            vec![("src/a.rs", DENY), ("src/a/tests.rs", ALLOW)],
        ),
        (
            "a grandchild under a `mod.rs` allows",
            vec![("src/a/mod.rs", DENY), ("src/a/b/c.rs", ALLOW)],
        ),
        (
            "a module under a `lib.rs` allows",
            vec![("src/lib.rs", DENY), ("src/a.rs", ALLOW)],
        ),
        (
            "a module under a `main.rs` allows",
            vec![("src/main.rs", DENY), ("src/a/b.rs", ALLOW)],
        ),
        (
            "one attribute fences three lints and the child allows one of them",
            vec![
                (
                    "src/a.rs",
                    "#![deny(\n    clippy::disallowed_methods,\n    clippy::disallowed_types,\n    \
                     clippy::disallowed_macros\n)]\n",
                ),
                ("src/a/tests.rs", ALLOW),
            ],
        ),
        (
            "the file carries its own per-site expectation",
            vec![(
                "src/a.rs",
                "#![deny(clippy::disallowed_methods)]\n\
                 #[expect(clippy::disallowed_methods, reason = \"site 1 of 1\")]\nfn go() {}\n",
            )],
        ),
        (
            "`deny` is spelled only in a comment and a string",
            vec![(
                "src/a.rs",
                "// #![deny(clippy::disallowed_methods)]\n\
                 const F: &str = \"#![deny(clippy::disallowed_methods)]\";\n",
            )],
        ),
        (
            "the lint is not a governed one",
            vec![("src/a.rs", "#![deny(clippy::indexing_slicing)]\n")],
        ),
    ] {
        let named = fences_that_deny_where_forbid_would_compile(&tree(&files));
        assert!(named.is_empty(), "{what}: {named:#?}");
    }

    for (what, files) in [
        (
            "a sibling's allowance is not below the fence",
            vec![("src/a.rs", DENY), ("src/b.rs", ALLOW)],
        ),
        (
            "a name that only starts like the fence's is not below it",
            vec![("src/a.rs", DENY), ("src/ab/tests.rs", ALLOW)],
        ),
        (
            "the parent's allowance is above the fence, which is what it fences against",
            vec![("src/a.rs", ALLOW), ("src/a/b.rs", DENY)],
        ),
        (
            "the file's own allowance is of another lint, in another attribute",
            vec![(
                "src/a.rs",
                "#![allow(clippy::disallowed_methods)]\n#![deny(clippy::disallowed_macros)]\n",
            )],
        ),
        (
            "the allowance below is of another lint",
            vec![
                ("src/a.rs", "#![deny(clippy::disallowed_types)]\n"),
                ("src/a/tests.rs", ALLOW),
            ],
        ),
    ] {
        let named = fences_that_deny_where_forbid_would_compile(&tree(&files));
        assert_eq!(named.len(), 1, "{what}: {named:#?}");
    }

    for spelling in [
        "# ![deny(clippy::disallowed_methods)]\n",
        "#! [deny(clippy::disallowed_methods)]\n",
        "#![deny (clippy::disallowed_methods)]\n",
        "#![deny(\n    clippy::disallowed_types,\n    clippy :: disallowed_methods\n)]\n",
        "#![cfg_attr(all(), deny(clippy::disallowed_methods))]\n",
        "fn go() {}\n#[deny(clippy::disallowed_methods)]\nfn late() {}\n",
    ] {
        let named = fences_that_deny_where_forbid_would_compile(&tree(&[("src/a.rs", spelling)]));
        assert_eq!(named.len(), 1, "{spelling:?}: {named:#?}");
        assert!(
            named.iter().all(|line| line.starts_with("src/a.rs ")),
            "{spelling:?}: {named:#?}"
        );
    }

    let mixed = "#![forbid(clippy::disallowed_types)]\n#![deny(clippy::disallowed_methods)]\n";
    let named = fences_that_deny_where_forbid_would_compile(&tree(&[("src/a.rs", mixed)]));
    assert_eq!(named.len(), 1, "{named:#?}");
    assert!(
        named
            .iter()
            .all(|line| line.contains("disallowed_methods") && !line.contains("disallowed_types")),
        "only the lint still at `deny` is named: {named:#?}"
    );
}

pub(super) fn every_fence_of_a_governed_lint_forbids_wherever_forbid_would_compile() {
    let sources = scanned_sources();
    let forbidding = sources
        .iter()
        .filter(|(_, source)| {
            USED_GOVERNED_LINTS.iter().any(|lint| {
                crate::effects::lint_levels::file_level_lint_state(source, lint) == Some("forbid")
            })
        })
        .count();
    assert!(
        forbidding > 0,
        "no scanned file forbids a governed lint, so the sweep below is measuring nothing"
    );
    let wrong = fences_that_deny_where_forbid_would_compile(&sources);
    assert!(wrong.is_empty(), "{wrong:#?}");
}

pub(super) fn is_whole_file_test_module(path: &str) -> bool {
    path.strip_prefix("src/").is_some_and(|under_src| {
        WHOLE_FILE_TEST_MODULES
            .iter()
            .any(|module| module.to_string_lossy().replace('\\', "/") == under_src)
    })
}

pub(super) struct ReadAttribute {
    start: usize,
    end: usize,
    inner: bool,
    stack: usize,
    name: String,
    text: Option<String>,
}

pub(super) fn attributes_in_stacks(source: &str, blanked: &str) -> Vec<ReadAttribute> {
    let bytes = blanked.as_bytes();
    let mut found = Vec::new();
    let mut at = 0;
    let mut stack = 0;
    let mut previous: Option<(usize, bool)> = None;
    while let Some(byte) = bytes.get(at) {
        if *byte != b'#' {
            at += 1;
            continue;
        }
        let bang = skip_whitespace(bytes, at + 1);
        let inner = bytes.get(bang) == Some(&b'!');
        let open = if inner {
            skip_whitespace(bytes, bang + 1)
        } else {
            bang
        };
        if bytes.get(open) != Some(&b'[') {
            at += 1;
            continue;
        }
        let Some(close) = super::super::matching(bytes, open, b'[', b']') else {
            break;
        };
        let contiguous = previous.is_some_and(|(end, was_inner)| {
            was_inner == inner
                && blanked
                    .get(end..at)
                    .is_some_and(|gap| gap.bytes().all(|byte| byte.is_ascii_whitespace()))
        });
        if !contiguous {
            stack += 1;
        }
        let shape = blanked.get(open + 1..close).unwrap_or_default();
        found.push(ReadAttribute {
            start: at,
            end: close + 1,
            inner,
            stack,
            name: attribute_name(shape.trim()).to_owned(),
            text: source
                .get(open + 1..close)
                .and_then(|raw| with_literal_identity(raw, shape)),
        });
        previous = Some((close + 1, inner));
        at = close + 1;
    }
    found
}

fn skip_whitespace(bytes: &[u8], from: usize) -> usize {
    let mut at = from;
    while bytes.get(at).is_some_and(u8::is_ascii_whitespace) {
        at += 1;
    }
    at
}

struct Gate {
    from: usize,
    to: usize,
    predicate: Option<Predicate>,
}

fn under_every_predicate(under: Vec<Result<Predicate, String>>) -> Option<Vec<Predicate>> {
    under.into_iter().collect::<Result<Vec<_>, _>>().ok()
}

fn generated_gates(attribute: &ReadAttribute) -> Vec<Option<Predicate>> {
    if !matches!(attribute.name.as_str(), "cfg" | "cfg_attr") {
        return Vec::new();
    }
    let Some(text) = &attribute.text else {
        return vec![None];
    };
    applied_attributes(text.trim())
        .into_iter()
        .filter(|applied| attribute_name(applied.text) == "cfg")
        .map(|Applied { text, under }| {
            let gate = parse_predicate(attribute_arguments(text).unwrap_or_default()).ok()?;
            let under = under_every_predicate(under)?;
            Some(if under.is_empty() {
                gate
            } else {
                Predicate::Any(vec![Predicate::Not(Box::new(Predicate::All(under))), gate])
            })
        })
        .collect()
}

fn brace_blocks(bytes: &[u8]) -> Vec<(usize, usize)> {
    let mut open = Vec::new();
    let mut blocks = Vec::new();
    for (at, byte) in bytes.iter().enumerate() {
        match byte {
            b'{' => open.push(at),
            b'}' => blocks.extend(open.pop().map(|from| (from, at))),
            _ => {}
        }
    }
    blocks
}

fn gates_in_the_file(blanked: &str, attributes: &[ReadAttribute]) -> Vec<Gate> {
    let bytes = blanked.as_bytes();
    let blocks = brace_blocks(bytes);
    let mut gates = Vec::new();
    for attribute in attributes {
        let predicates = generated_gates(attribute);
        if predicates.is_empty() {
            continue;
        }
        let (from, to) = if attribute.inner {
            blocks
                .iter()
                .filter(|(open, close)| *open < attribute.start && attribute.start < *close)
                .min_by_key(|(open, close)| close - open)
                .map_or((0, bytes.len()), |(open, close)| (*open, close + 1))
        } else {
            let stack = attributes
                .iter()
                .filter(|other| !other.inner && other.stack == attribute.stack);
            let first = stack
                .clone()
                .map(|other| other.start)
                .min()
                .unwrap_or(attribute.start);
            let last = stack.map(|other| other.end).max().unwrap_or(attribute.end);
            let item = skip_whitespace(bytes, last);
            (
                first,
                super::super::configured_item_end(bytes, item).max(last),
            )
        };
        gates.extend(predicates.into_iter().map(|predicate| Gate {
            from,
            to,
            predicate,
        }));
    }
    gates
}

fn governed_lints_allowed_by(applied: &str) -> Vec<&'static str> {
    if !matches!(attribute_name(applied), "allow" | "expect") {
        return Vec::new();
    }
    attribute_arguments(applied).map_or_else(Vec::new, |list| {
        top_level_arguments(list)
            .into_iter()
            .filter_map(normalize_lint)
            .collect()
    })
}

fn allowance_applies_in_a_production_build(
    at: usize,
    under: Vec<Result<Predicate, String>>,
    gates: &[Gate],
) -> bool {
    let Some(mut conjuncts) = under_every_predicate(under) else {
        return false;
    };
    for gate in gates
        .iter()
        .filter(|gate| (gate.from..gate.to).contains(&at))
    {
        let Some(predicate) = &gate.predicate else {
            return false;
        };
        conjuncts.push(predicate.clone());
    }
    some_production_build_satisfies(&Predicate::All(conjuncts))
}

fn some_production_build_satisfies(predicate: &Predicate) -> bool {
    CI_TARGETS
        .iter()
        .any(|target| holds_in_the_production_build(predicate, target) == Some(true))
}

fn holds_in_the_production_build(
    predicate: &Predicate,
    target: &ci_model::CiTarget,
) -> Option<bool> {
    match predicate {
        Predicate::Test => Some(false),
        Predicate::Other(written) => atom_in_the_production_build(written, target),
        Predicate::Not(inner) => holds_in_the_production_build(inner, target).map(|value| !value),
        Predicate::All(parts) => {
            let mut decided = Some(true);
            for part in parts {
                match holds_in_the_production_build(part, target) {
                    Some(false) => return Some(false),
                    Some(true) => {}
                    None => decided = None,
                }
            }
            decided
        }
        Predicate::Any(parts) => {
            let mut decided = Some(false);
            for part in parts {
                match holds_in_the_production_build(part, target) {
                    Some(true) => return Some(true),
                    Some(false) => {}
                    None => decided = None,
                }
            }
            decided
        }
    }
}

fn atom_in_the_production_build(written: &str, target: &ci_model::CiTarget) -> Option<bool> {
    let Some((key, value)) = written.split_once('=') else {
        let flag = written.trim();
        return CI_TARGETS
            .iter()
            .any(|each| each.flags.contains(&flag))
            .then(|| target.flags.contains(&flag));
    };
    let key = key.trim();
    let value = super::super::census_domain::literal_token_value(value.trim())?;
    CI_TARGETS
        .iter()
        .all(|each| each.keys.iter().any(|(name, _)| *name == key))
        .then(|| {
            target
                .keys
                .iter()
                .any(|(name, set)| *name == key && *set == value)
        })
}

pub(super) fn governed_allows_in_the_production_build(source: &str) -> BTreeSet<&'static str> {
    let blanked = blank_comments_and_strings(source);
    let attributes = attributes_in_stacks(source, &blanked);
    let gates = gates_in_the_file(&blanked, &attributes);
    let mut allowed = BTreeSet::new();
    for attribute in &attributes {
        let Some(text) = &attribute.text else {
            continue;
        };
        let recorded: BTreeSet<String> = governed_allows(
            source
                .get(attribute.start..attribute.end)
                .unwrap_or_default(),
        )
        .into_iter()
        .flat_map(|allow| allow.lints)
        .collect();
        for Applied { text, under } in applied_attributes(text.trim()) {
            let lints: Vec<&'static str> = governed_lints_allowed_by(text)
                .into_iter()
                .filter(|lint| recorded.contains(*lint))
                .collect();
            if !lints.is_empty()
                && allowance_applies_in_a_production_build(attribute.start, under, &gates)
            {
                allowed.extend(lints);
            }
        }
    }
    allowed
}

pub(super) fn denies_the_production_build_could_forbid(
    sources: &[(String, String)],
    is_test_module: &dyn Fn(&str) -> bool,
) -> Vec<String> {
    let by_path: BTreeMap<String, String> = sources.iter().cloned().collect();
    let test_code = |path: &str| {
        is_test_module(path)
            || ancestor_module_files(path, &by_path)
                .iter()
                .any(|ancestor| is_test_module(ancestor))
    };
    let allowed: Vec<(&Path, BTreeSet<&'static str>)> = sources
        .iter()
        .filter(|(path, _)| !test_code(path))
        .map(|(path, source)| {
            (
                Path::new(path),
                governed_allows_in_the_production_build(source),
            )
        })
        .filter(|(_, lints)| !lints.is_empty())
        .collect();
    let mut named = Vec::new();
    for (path, source) in sources {
        if test_code(path) {
            continue;
        }
        let file = Path::new(path);
        let below = module_directory(file);
        for lint in USED_GOVERNED_LINTS {
            if crate::effects::lint_levels::file_level_lint_state(source, lint) != Some("deny") {
                continue;
            }
            let Some(bare) = normalize_lint(lint) else {
                continue;
            };
            let excused = allowed.iter().any(|(other, lints)| {
                (*other == file || other.starts_with(&below)) && lints.contains(bare)
            });
            if !excused {
                named.push(format!(
                    "{path}: `{lint}` is `deny` at file level, and every allowance of it in the \
                     file or in a module file below it sits in test code, so \
                     `#![cfg_attr(not(test), forbid({lint}))]` compiles in the production build \
                     and would make an inner `allow` there E0453 instead of a level an attribute \
                     can reopen"
                ));
            }
        }
    }
    named
}

pub(super) fn the_production_fence_rule_names_a_deny_only_test_code_excuses_and_excuses_one_production_code_does()
 {
    fn tree(files: &[(&str, &str)]) -> Vec<(String, String)> {
        files
            .iter()
            .map(|(path, source)| ((*path).to_owned(), (*source).to_owned()))
            .collect()
    }
    fn named(files: &[(&str, &str)], test_modules: &[&str]) -> Vec<String> {
        denies_the_production_build_could_forbid(&tree(files), &|path| test_modules.contains(&path))
    }
    const DENY: &str = "#![deny(clippy::disallowed_methods)]\nfn go() {}\n";
    const ALLOW: &str = "#![allow(clippy::disallowed_methods)]\nfn go() {}\n";
    const INLINE_TEST_ALLOW: &str =
        "#[cfg(test)]\n#[allow(clippy::disallowed_methods)]\nmod tests {\n    fn t() {}\n}\n";

    for (what, files, test_modules) in [
        (
            "the shape src/agent/bin.rs carried at e851b676: the file's only allowance is an outer \
             attribute on its inline `#[cfg(test)]` module",
            vec![("src/a.rs", &*format!("{DENY}{INLINE_TEST_ALLOW}"))],
            vec![],
        ),
        (
            "the attributes of the inline test module in the other order",
            vec![(
                "src/a.rs",
                &*format!(
                    "{DENY}#[allow(clippy::disallowed_methods)]\n#[cfg(test)]\nmod tests {{\n}}\n"
                ),
            )],
            vec![],
        ),
        (
            "an inner allowance written inside the `#[cfg(test)]` module's braces",
            vec![(
                "src/a.rs",
                &*format!(
                    "{DENY}#[cfg(test)]\nmod tests {{\n    #![allow(clippy::disallowed_methods)]\n}}\n"
                ),
            )],
            vec![],
        ),
        (
            "the only allowance below is a whole-file test module",
            vec![("src/a.rs", DENY), ("src/a/tests.rs", ALLOW)],
            vec!["src/a/tests.rs"],
        ),
        (
            "no allowance below at all",
            vec![("src/a.rs", DENY)],
            vec![],
        ),
        (
            "a sibling's allowance is not below the fence",
            vec![("src/a.rs", DENY), ("src/b.rs", ALLOW)],
            vec![],
        ),
        (
            "the file's own allowance is of another lint",
            vec![(
                "src/a.rs",
                "#![deny(clippy::disallowed_methods)]\n#![allow(clippy::disallowed_types)]\n",
            )],
            vec![],
        ),
        (
            "the inline test module is gated by `cfg(all(test))`",
            vec![(
                "src/a.rs",
                &*format!(
                    "{DENY}#[cfg(all(test))]\n#[allow(clippy::disallowed_methods)]\nmod tests {{\n}}\n"
                ),
            )],
            vec![],
        ),
        (
            "`cfg(all(test))` written after the allowance",
            vec![(
                "src/a.rs",
                &*format!(
                    "{DENY}#[allow(clippy::disallowed_methods)]\n#[cfg(all(test))]\nmod tests {{\n}}\n"
                ),
            )],
            vec![],
        ),
        (
            "`cfg(all(test, unix))`: a test module on one platform, a production module on none",
            vec![(
                "src/a.rs",
                &*format!(
                    "{DENY}#[cfg(all(test, unix))]\n#[allow(clippy::disallowed_methods)]\nmod tests {{\n}}\n"
                ),
            )],
            vec![],
        ),
        (
            "`cfg(any(test))`",
            vec![(
                "src/a.rs",
                &*format!(
                    "{DENY}#[cfg(any(test))]\n#[allow(clippy::disallowed_methods)]\nmod tests {{\n}}\n"
                ),
            )],
            vec![],
        ),
        (
            "two `cfg` attributes on the module, `cfg(test)` and `cfg(unix)`",
            vec![(
                "src/a.rs",
                &*format!(
                    "{DENY}#[cfg(test)]\n#[cfg(unix)]\n#[allow(clippy::disallowed_methods)]\nmod tests {{\n}}\n"
                ),
            )],
            vec![],
        ),
        (
            "the allowance itself is applied only under `cfg_attr(test, ..)`",
            vec![(
                "src/a.rs",
                &*format!(
                    "{DENY}#[cfg_attr(test, allow(clippy::disallowed_methods))]\nmod tests {{\n}}\n"
                ),
            )],
            vec![],
        ),
        (
            "a per-site expectation applied only under `cfg_attr(test, ..)`",
            vec![(
                "src/a.rs",
                &*format!(
                    "{DENY}#[cfg_attr(test, expect(clippy::disallowed_methods))]\nfn t() {{}}\n"
                ),
            )],
            vec![],
        ),
        (
            "an item no build compiles, `cfg(any())`",
            vec![(
                "src/a.rs",
                &*format!(
                    "{DENY}#[cfg(any())]\n#[allow(clippy::disallowed_methods)]\nmod never {{\n}}\n"
                ),
            )],
            vec![],
        ),
        (
            "an inner allowance inside a module gated by `cfg(all(test, unix))`",
            vec![(
                "src/a.rs",
                &*format!(
                    "{DENY}#[cfg(all(test, unix))]\nmod tests {{\n    #![allow(clippy::disallowed_methods)]\n}}\n"
                ),
            )],
            vec![],
        ),
        (
            "an inner allowance in a module nested inside one gated by `cfg(all(test, unix))`",
            vec![(
                "src/a.rs",
                &*format!(
                    "{DENY}#[cfg(all(test, unix))]\npub(crate) mod tests {{\n    mod deeper {{\n        \
                     #![allow(clippy::disallowed_methods)]\n    }}\n}}\n"
                ),
            )],
            vec![],
        ),
        (
            "a `cfg(not(not(test)))` module is a test module however it is spelled",
            vec![(
                "src/a.rs",
                &*format!(
                    "{DENY}#[cfg(not(not(test)))]\n#[allow(clippy::disallowed_methods)]\nmod tests {{\n}}\n"
                ),
            )],
            vec![],
        ),
        (
            "a feature no CI valuation sets establishes no production build",
            vec![(
                "src/a.rs",
                &*format!(
                    "{DENY}#[cfg(feature = \"x\")]\n#[allow(clippy::disallowed_methods)]\nmod m {{\n}}\n"
                ),
            )],
            vec![],
        ),
        (
            "an allowance only a macro's expansion writes, which the placement census does not \
             read",
            vec![(
                "src/a.rs",
                &*format!(
                    "{DENY}macro_rules! lower {{\n    ($level:ident) => {{\n        \
                     #[$level(clippy::disallowed_methods)]\n        mod m {{}}\n    }};\n}}\n\
                     lower!(allow);\n"
                ),
            )],
            vec![],
        ),
    ] {
        let found = named(&files, &test_modules);
        assert_eq!(found.len(), 1, "{what}: {found:#?}");
        assert!(
            found.iter().all(|line| line.starts_with("src/a.rs: ")),
            "{what}: {found:#?}"
        );
    }

    for (what, files, test_modules) in [
        (
            "the repair: `forbid` in the production build, the inline test allowance kept",
            vec![(
                "src/a.rs",
                &*format!(
                    "#![cfg_attr(not(test), forbid(clippy::disallowed_methods))]\n{INLINE_TEST_ALLOW}"
                ),
            )],
            vec![],
        ),
        (
            "every fence forbids",
            vec![(
                "src/a.rs",
                "#![forbid(clippy::disallowed_methods)]\nfn go() {}\n",
            )],
            vec![],
        ),
        (
            "a production child allows the lint, so `forbid` is E0453 in every build",
            vec![("src/a.rs", DENY), ("src/a/b.rs", ALLOW)],
            vec![],
        ),
        (
            "the file's own production region allows the lint",
            vec![(
                "src/a.rs",
                "#![deny(clippy::disallowed_methods)]\n#[allow(clippy::disallowed_methods)]\nfn go() {}\n",
            )],
            vec![],
        ),
        (
            "an allowance whose tokens are written apart, which rustc applies and the placement \
             census reads",
            vec![(
                "src/a.rs",
                &*format!("{DENY}# [allow (clippy::disallowed_methods)]\nmod m {{\n}}\n"),
            )],
            vec![],
        ),
        (
            "a platform-gated allowance is production code on that platform",
            vec![(
                "src/a.rs",
                &*format!(
                    "{DENY}#[cfg(windows)]\n#[allow(clippy::disallowed_methods)]\nmod win {{\n}}\n"
                ),
            )],
            vec![],
        ),
        (
            "a whole-file test module that fences has no production region to forbid in",
            vec![("src/a/tests.rs", DENY)],
            vec!["src/a/tests.rs"],
        ),
        (
            "a `deny` the file-level reader does not read is the sweep's, not this rule's",
            vec![(
                "src/a.rs",
                "fn go() {}\n#[deny(clippy::disallowed_methods)]\nfn late() {}\n",
            )],
            vec![],
        ),
        (
            "a `cfg(not(test))` module is production code",
            vec![(
                "src/a.rs",
                &*format!(
                    "{DENY}#[cfg(not(test))]\n#[allow(clippy::disallowed_methods)]\nmod production {{\n}}\n"
                ),
            )],
            vec![],
        ),
        (
            "an allowance applied under `cfg_attr(not(test), ..)` is a production allowance",
            vec![(
                "src/a.rs",
                &*format!(
                    "{DENY}#[cfg_attr(not(test), allow(clippy::disallowed_methods))]\nmod m {{\n}}\n"
                ),
            )],
            vec![],
        ),
        (
            "`cfg(all())` holds in every build",
            vec![(
                "src/a.rs",
                &*format!(
                    "{DENY}#[cfg(all())]\n#[allow(clippy::disallowed_methods)]\nmod m {{\n}}\n"
                ),
            )],
            vec![],
        ),
        (
            "`cfg(any(test, unix))` holds in a production build on one platform",
            vec![(
                "src/a.rs",
                &*format!(
                    "{DENY}#[cfg(any(test, unix))]\n#[allow(clippy::disallowed_methods)]\nmod m {{\n}}\n"
                ),
            )],
            vec![],
        ),
        (
            "an inner allowance inside a `cfg(unix)` module",
            vec![(
                "src/a.rs",
                &*format!(
                    "{DENY}#[cfg(unix)]\nmod m {{\n    #![allow(clippy::disallowed_methods)]\n}}\n"
                ),
            )],
            vec![],
        ),
        (
            "a raw attribute name is the attribute",
            vec![(
                "src/a.rs",
                &*format!("{DENY}#[r#allow(clippy::disallowed_methods)]\nmod m {{\n}}\n"),
            )],
            vec![],
        ),
    ] {
        let found = named(&files, &test_modules);
        assert!(found.is_empty(), "{what}: {found:#?}");
    }
}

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

pub(super) fn the_production_fence_rule_reads_the_effective_activation_of_every_allowance() {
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

pub(super) fn an_allowance_the_placement_census_does_not_read_excuses_no_deny() {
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

pub(super) fn an_allowance_rustc_reads_whatever_separates_or_spells_its_tokens_is_one_the_placement_census_reads()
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

pub(super) fn no_deny_of_a_governed_lint_is_excused_by_test_code_alone() {
    let sources = scanned_sources();
    let denying = sources
        .iter()
        .filter(|(_, source)| {
            USED_GOVERNED_LINTS.iter().any(|lint| {
                crate::effects::lint_levels::file_level_lint_state(source, lint) == Some("deny")
            })
        })
        .count();
    assert!(
        denying > 0,
        "no scanned file denies a governed lint at file level, so this census is measuring \
         nothing"
    );
    let named = denies_the_production_build_could_forbid(&sources, &is_whole_file_test_module);
    assert!(
        named.is_empty(),
        "{} file-level `deny` fence(s) of a governed lint could be `forbid` in the production \
         build: in each, the production region compiles under a `deny` that an inner `allow` the \
         placement scan does not read -- macro-written, or spelled apart -- lowers, the shape \
         #318's first review executed a write through in src/agent/bin.rs and #318 then executed \
         in src/runner/container/census.rs, exec.rs and resolve.rs and under src/engine/mod.rs \
         before fencing all five. Write `#![cfg_attr(not(test), forbid(..))]` for the lint -- the \
         test-only allowance below still compiles, because the lib test target carries no forbid \
         -- or `forbid` where nothing below allows it at all. The pairs:\n{named:#?}",
        named.len()
    );
}

pub(super) fn unclassified_production_files_leaving_a_governed_lint_unfenced(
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

pub(super) fn the_unclassified_fence_rule_names_a_silent_file_and_excuses_one_a_forbid_reaches() {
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

pub(super) fn an_undecided_prologue_is_no_fence_to_the_censuses_that_read_one() {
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
    ] {
        let source = format!("{prologue}fn go() {{}}\n");
        let resolution = crate::effects::lint_levels::file_level_lint_resolution(&source, LINT);
        assert!(
            resolution.undecided && resolution.level.is_none(),
            "{what}: {resolution:?}"
        );
        assert!(
            !file_level_denies(&source, LINT),
            "{what}: the per-site expectation rule read an undecided prologue as a fence"
        );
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

pub(super) fn every_unclassified_production_file_states_each_governed_lint_or_inherits_its_forbid()
{
    let sources = scanned_sources();
    let stating = sources
        .iter()
        .filter(|(path, source)| {
            path.starts_with("src/")
                && !super::super::CLASSIFIED_MODULES.contains(&path.as_str())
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
        super::super::CLASSIFIED_MODULES,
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

fn governed_lints_no_classified_module_states_at_file_level() -> Vec<UnstatedLint> {
    let sources: BTreeMap<String, String> = scanned_sources().into_iter().collect();
    let mut unstated = Vec::new();
    for path in super::super::CLASSIFIED_MODULES {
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

pub(super) fn every_classified_module_carries_a_file_level_fence_or_allowance_of_a_governed_lint() {
    let unstated = governed_lints_no_classified_module_states_at_file_level();
    let mut per_file: BTreeMap<&str, usize> = BTreeMap::new();
    for entry in &unstated {
        *per_file.entry(entry.path.as_str()).or_default() += 1;
    }
    assert!(
        per_file.len() < super::super::CLASSIFIED_MODULES.len(),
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

pub(super) fn the_governed_lint_pairs_classified_modules_leave_unstated_only_shrink() {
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

pub(super) fn the_placement_scan_refuses_an_allow_that_is_not_module_level_and_sees_through_no_disguise()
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

    let mechanisms = 9;
    assert_eq!(mechanisms, 9);
}

pub(super) fn the_three_blunt_governed_lints_are_used_by_nobody() {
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

pub(super) fn cargo_toml_declares_no_lint_table_that_could_allow_a_governed_lint() {
    let text = fs::read_to_string(repo_root().join("Cargo.toml")).expect("Cargo.toml");
    let manifest: toml::Value = toml::from_str(&text).expect("Cargo.toml parses");
    let Some(lints) = manifest.get("lints") else {
        return;
    };
    let rendered = lints.to_string();
    for lint in super::super::GOVERNED_LINTS {
        assert!(
            !rendered.contains(lint),
            "Cargo.toml [lints] names the governed lint `{lint}`: {rendered}"
        );
    }
}
