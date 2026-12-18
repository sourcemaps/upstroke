#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use super::super::{
    ALLOWLIST_TOML, CLIPPY_TOML, USED_GOVERNED_LINTS, WRAPPERS_TOML, governed_allows,
};

pub(super) fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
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

    pub(super) fn paths(&self) -> BTreeSet<&str> {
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

pub(super) fn clippy_toml_turns_the_allowances_on_and_gives_unwrap_none() {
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

pub(super) fn the_readiness_expectations_are_per_site_and_both_records_say_so() {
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
        "a governed attribute at module level is a file-scope allowance and {READINESS} has \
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
