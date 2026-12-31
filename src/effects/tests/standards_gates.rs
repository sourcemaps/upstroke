#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use super::super::{blank_comments_and_strings, production_code};
use super::records::WHOLE_FILE_TEST_MODULES;
use super::workflow::{field, parse_workflow, scalar, steps_of};
use super::{repo_root, scanned_sources};

fn is_whole_file_test_module(rel_path: &str) -> bool {
    let Some(under_src) = rel_path.strip_prefix("src/") else {
        return false;
    };
    let needle = Path::new(under_src);
    WHOLE_FILE_TEST_MODULES.iter().any(|p| p == needle)
}

const BANNED_CLIPPY_GROUPS: [&str; 3] = ["pedantic", "nursery", "restriction"];
const PINNED_TOKIO_FEATURES: [&str; 3] = ["rt", "rt-multi-thread", "sync"];
const BANNED_HTTP_TLS_CRATES: [&str; 12] = [
    "reqwest",
    "hyper",
    "ureq",
    "http",
    "rustls",
    "native-tls",
    "openssl",
    "curl",
    "surf",
    "isahc",
    "attohttpc",
    "tungstenite",
];
const FROZEN_PRODUCTION_RC_SITES: [(&str, usize); 1] = [("src/rundir/cleanup.rs", 3)];
const FROZEN_PRODUCTION_RWLOCK_SITES: [(&str, usize); 1] =
    [("src/workspace_manager/registry.rs", 2)];

fn cargo_toml_complaints(manifest: &toml::Value) -> Vec<String> {
    let mut out = Vec::new();
    let overflow = manifest
        .get("profile")
        .and_then(|p| p.get("release"))
        .and_then(|r| r.get("overflow-checks"))
        .and_then(toml::Value::as_bool);
    if overflow != Some(true) {
        out.push(format!(
            "[release-overflow] [profile.release].overflow-checks must be true, got {overflow:?}"
        ));
    }
    if let Some(profiles) = manifest.get("profile").and_then(toml::Value::as_table) {
        for (name, table) in profiles {
            if let Some(panic_mode) = table.get("panic").and_then(toml::Value::as_str) {
                if panic_mode != "unwind" {
                    out.push(format!(
                        "[panic-unwind] [profile.{name}].panic must stay \"unwind\", got {panic_mode:?}"
                    ));
                }
            }
        }
    }
    if let Some(clippy_lints) = manifest
        .get("lints")
        .and_then(|l| l.get("clippy"))
        .and_then(toml::Value::as_table)
    {
        for group in BANNED_CLIPPY_GROUPS {
            if clippy_lints.contains_key(group) {
                out.push(format!(
                    "[no-wholesale-lint-group] [lints.clippy] must not enable `{group}` wholesale"
                ));
            }
        }
    }
    let tokio = manifest.get("dependencies").and_then(|d| d.get("tokio"));
    let default_features = tokio
        .and_then(|t| t.get("default-features"))
        .and_then(toml::Value::as_bool);
    if default_features != Some(false) {
        out.push(format!(
            "[tokio-minimal] tokio must set default-features = false, got {default_features:?}"
        ));
    }
    let features: Vec<String> = tokio
        .and_then(|t| t.get("features"))
        .and_then(toml::Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    let expected: Vec<String> = PINNED_TOKIO_FEATURES
        .iter()
        .map(|s| (*s).to_owned())
        .collect();
    if features != expected {
        out.push(format!(
            "[tokio-minimal] tokio features must be exactly {expected:?}, got {features:?}"
        ));
    }
    out
}

pub(super) fn cargo_toml_pins_release_overflow_unwind_lints_and_tokio_features() {
    let raw = fs::read_to_string(repo_root().join("Cargo.toml")).expect("Cargo.toml");
    let manifest: toml::Value = toml::from_str(&raw).expect("Cargo.toml parses");
    assert_eq!(
        cargo_toml_complaints(&manifest),
        Vec::<String>::new(),
        "Cargo.toml violates pinned safety/lint/feature invariants"
    );

    // Negative controls: each invariant must refuse a mutation.
    let no_overflow: toml::Value =
        toml::from_str(&raw.replace("overflow-checks = true", "overflow-checks = false"))
            .expect("mutated manifest parses");
    assert!(
        cargo_toml_complaints(&no_overflow)
            .iter()
            .any(|c| c.contains("[release-overflow]"))
    );

    let abort_panic: toml::Value =
        toml::from_str(&format!("{raw}\npanic = \"abort\"\n")).expect("mutated manifest parses");
    assert!(
        cargo_toml_complaints(&abort_panic)
            .iter()
            .any(|c| c.contains("[panic-unwind]"))
    );

    let wholesale: toml::Value = toml::from_str(&raw.replace(
        "print_stderr = \"deny\"",
        "print_stderr = \"deny\"\npedantic = \"warn\"",
    ))
    .expect("mutated manifest parses");
    assert!(
        cargo_toml_complaints(&wholesale)
            .iter()
            .any(|c| c.contains("[no-wholesale-lint-group]"))
    );

    let extra_tokio: toml::Value = toml::from_str(&raw.replace(
        "features = [\"rt\", \"rt-multi-thread\", \"sync\"]",
        "features = [\"rt\", \"rt-multi-thread\", \"sync\", \"net\"]",
    ))
    .expect("mutated manifest parses");
    assert!(
        cargo_toml_complaints(&extra_tokio)
            .iter()
            .any(|c| c.contains("[tokio-minimal]"))
    );
}

fn lockfile_http_tls_packages(lock_text: &str) -> Vec<String> {
    let lock: toml::Value = toml::from_str(lock_text).expect("Cargo.lock parses");
    let packages = lock
        .get("package")
        .and_then(toml::Value::as_array)
        .expect("Cargo.lock has [[package]]");
    assert!(
        packages.len() >= 20,
        "Cargo.lock domain check: expected >= 20 packages, got {}",
        packages.len()
    );
    packages
        .iter()
        .filter_map(|pkg| pkg.get("name").and_then(toml::Value::as_str))
        .filter(|name| BANNED_HTTP_TLS_CRATES.contains(name))
        .map(str::to_owned)
        .collect()
}

pub(super) fn cargo_lock_links_no_http_or_tls_client_crate() {
    let raw = fs::read_to_string(repo_root().join("Cargo.lock")).expect("Cargo.lock");
    assert_eq!(
        lockfile_http_tls_packages(&raw),
        Vec::<String>::new(),
        "Cargo.lock must not link any HTTP client or TLS stack (DESIGN.md §4.2, §13)"
    );

    // Negative control.
    let mutated = format!("{raw}\n[[package]]\nname = \"reqwest\"\nversion = \"0.12.0\"\n");
    assert_eq!(lockfile_http_tls_packages(&mutated), vec!["reqwest"]);
}

fn is_pinned_workflow_uses(uses: &str) -> bool {
    if uses.starts_with("./") {
        return true;
    }
    if let Some(image) = uses.strip_prefix("docker://") {
        return image.split_once("@sha256:").is_some_and(|(repo, digest)| {
            !repo.is_empty()
                && digest.len() == 64
                && digest
                    .bytes()
                    .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        });
    }
    if uses.contains("://") {
        return false;
    }
    uses.split_once('@').is_some_and(|(target, rev)| {
        !target.is_empty()
            && rev.len() == 40
            && rev.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    })
}

fn unpinned_workflow_actions(name: &str, text: &str) -> Vec<String> {
    let doc = parse_workflow(text).unwrap_or_else(|err| panic!("{name} parses as YAML: {err}"));
    let Some(jobs) = field(&doc, "jobs").and_then(yaml_rust2::Yaml::as_hash) else {
        return vec![format!("{name}: missing jobs map")];
    };
    let mut bad = Vec::new();
    for (job_key, job) in jobs {
        let job_name = job_key.as_str().unwrap_or("?");
        if let Some(job_uses) = scalar(job, "uses").filter(|uses| !is_pinned_workflow_uses(uses)) {
            bad.push(format!("{name}::{job_name} uses unpinned `{job_uses}`"));
        }
        for (idx, step) in steps_of(job).iter().enumerate() {
            let Some(uses) = scalar(step, "uses") else {
                continue;
            };
            if !is_pinned_workflow_uses(uses) {
                bad.push(format!("{name}::{job_name}[{idx}] uses unpinned `{uses}`"));
            }
        }
    }
    bad
}

pub(super) fn every_workflow_pins_every_external_action_to_a_full_commit_sha() {
    let workflows_dir = repo_root().join(".github").join("workflows");
    let mut entries: Vec<_> = fs::read_dir(&workflows_dir)
        .expect("workflows dir")
        .map(|entry| entry.expect("workflow entry").path())
        .filter(|path| {
            path.extension()
                .is_some_and(|ext| ext == "yml" || ext == "yaml")
        })
        .collect();
    entries.sort();
    assert!(
        entries.len() >= 5,
        "expected >= 5 workflows under .github/workflows, got {}",
        entries.len()
    );
    let mut violations = Vec::new();
    for path in &entries {
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .expect("UTF-8 workflow filename");
        let text = fs::read_to_string(path).expect("read workflow");
        violations.extend(unpinned_workflow_actions(name, &text));
    }
    assert_eq!(
        violations,
        Vec::<String>::new(),
        "every external GitHub Action or reusable workflow must pin a 40-hex commit SHA (§15)"
    );

    // Negative controls: step-level action tag, job-level external reusable workflow tag,
    // and mutable external Docker image tag.
    let bad_step_wf = "name: Bad\non: push\njobs:\n  j:\n    runs-on: ubuntu-latest\n    steps:\n      - uses: actions/checkout@v4\n";
    assert_eq!(
        unpinned_workflow_actions("bad-step.yml", bad_step_wf).len(),
        1
    );

    let bad_job_wf = "name: BadJob\non: push\njobs:\n  publish:\n    uses: organization/repository/.github/workflows/publish.yml@main\n";
    assert_eq!(
        unpinned_workflow_actions("bad-job.yml", bad_job_wf).len(),
        1
    );

    let bad_docker_wf = "name: BadDocker\non: push\njobs:\n  j:\n    runs-on: ubuntu-latest\n    steps:\n      - uses: docker://alpine:latest\n";
    assert_eq!(
        unpinned_workflow_actions("bad-docker.yml", bad_docker_wf).len(),
        1
    );

    let ok_job_wf = "name: OkJob\non: push\njobs:\n  local:\n    uses: ./.github/workflows/local.yml\n  pinned:\n    uses: organization/repository/.github/workflows/publish.yml@0123456789abcdef0123456789abcdef01234567\n  docker:\n    runs-on: ubuntu-latest\n    steps:\n      - uses: docker://alpine@sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef\n";
    assert_eq!(
        unpinned_workflow_actions("ok-job.yml", ok_job_wf),
        Vec::<String>::new()
    );
}

fn contains_ident(code: &str, needle: &str) -> bool {
    let bytes = code.as_bytes();
    let n = needle.len();
    let mut start = 0;
    while let Some(pos) = code[start..].find(needle) {
        let abs = start + pos;
        let before_ok = abs == 0 || !is_ident_byte(bytes[abs - 1]);
        let after_ok = abs + n == bytes.len() || !is_ident_byte(bytes[abs + n]);
        if before_ok && after_ok {
            return true;
        }
        start = abs + 1;
    }
    false
}

fn is_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn library_edge_violations(path: &str, source: &str) -> Vec<String> {
    if path == "src/main.rs" || path.starts_with("src/main_tests") || path.starts_with("examples/")
    {
        return Vec::new();
    }
    let prod = production_code(source);
    let mut out = Vec::new();
    for forbidden in ["anyhow", "clap"] {
        if contains_ident(&prod, forbidden) {
            out.push(format!("{path} names `{forbidden}` in library code"));
        }
    }
    out
}

pub(super) fn no_library_module_uses_anyhow_or_clap() {
    let sources = scanned_sources();
    assert!(sources.len() >= 100, "domain check: {}", sources.len());
    let mut violations = Vec::new();
    for (path, source) in &sources {
        violations.extend(library_edge_violations(path, source));
    }
    assert_eq!(
        violations,
        Vec::<String>::new(),
        "CODING_STANDARDS.md §7: anyhow and clap belong only at the binary edge (src/main.rs)"
    );

    // Negative & positive controls.
    assert_eq!(
        library_edge_violations(
            "src/export.rs",
            "pub fn f() -> anyhow::Result<()> { Ok(()) }"
        )
        .len(),
        1
    );
    assert_eq!(
        library_edge_violations(
            "src/export.rs",
            "#[derive(clap::ValueEnum)]\npub enum F { A }"
        )
        .len(),
        1
    );
    assert!(
        library_edge_violations("src/main.rs", "fn main() -> anyhow::Result<()> { Ok(()) }")
            .is_empty()
    );
    assert!(
        library_edge_violations(
            "src/export.rs",
            "// comment mentioning anyhow and clap\npub fn ok() {}"
        )
        .is_empty()
    );
}

fn has_bare_ignore(source: &str) -> bool {
    let blanked = blank_comments_and_strings(source);
    let compact: String = blanked.chars().filter(|c| !c.is_whitespace()).collect();
    compact.contains("#[ignore]")
        || compact.contains("#[cfg_attr(") && compact.contains(",ignore)]")
}

pub(super) fn no_test_uses_bare_ignore_without_a_reason() {
    let sources = scanned_sources();
    let mut bad = Vec::new();
    for (path, source) in &sources {
        if has_bare_ignore(source) {
            bad.push(path.clone());
        }
    }
    assert_eq!(
        bad,
        Vec::<String>::new(),
        "CODING_STANDARDS.md §12: every #[ignore] must carry a reason (`#[ignore = \"...\"]`)"
    );

    assert!(has_bare_ignore("#[test]\n#[ignore]\nfn x() {}"));
    assert!(has_bare_ignore("#[test]\n#[ ignore ]\nfn x() {}"));
    assert!(!has_bare_ignore(
        "#[test]\n#[ignore = \"manual\"]\nfn x() {}"
    ));
    assert!(!has_bare_ignore("// #[ignore]\n#[test]\nfn x() {}"));
}

fn has_rustfmt_skip(source: &str) -> bool {
    let blanked = blank_comments_and_strings(source);
    let compact: String = blanked.chars().filter(|c| !c.is_whitespace()).collect();
    compact.contains("#[rustfmt::skip]") || compact.contains("#![rustfmt::skip]")
}

pub(super) fn no_source_file_uses_rustfmt_skip() {
    let sources = scanned_sources();
    let mut bad = Vec::new();
    for (path, source) in &sources {
        if has_rustfmt_skip(source) {
            bad.push(path.clone());
        }
    }
    assert_eq!(
        bad,
        Vec::<String>::new(),
        "CODING_STANDARDS.md §4: do not suppress rustfmt with #[rustfmt::skip]"
    );

    assert!(has_rustfmt_skip("#[rustfmt::skip]\nfn x() {}"));
    assert!(!has_rustfmt_skip("// #[rustfmt::skip]\nfn x() {}"));
}

fn has_panicking_split_at(source: &str) -> bool {
    let prod = production_code(source);
    let compact: String = prod.chars().filter(|c| !c.is_whitespace()).collect();
    compact.contains(".split_at(") || compact.contains(".split_at_mut(")
}

pub(super) fn no_production_code_uses_panicking_split_at() {
    let sources = scanned_sources();
    let mut bad = Vec::new();
    for (path, source) in &sources {
        if is_whole_file_test_module(path) {
            continue;
        }
        if has_panicking_split_at(source) {
            bad.push(path.clone());
        }
    }
    assert_eq!(
        bad,
        Vec::<String>::new(),
        "CODING_STANDARDS.md §7: use split_at_checked instead of panicking split_at/split_at_mut in production"
    );

    assert!(has_panicking_split_at(
        "pub fn f(s: &str) { let _ = s.split_at(1); }"
    ));
    assert!(!has_panicking_split_at(
        "pub fn f(s: &str) { let _ = s.split_at_checked(1); }"
    ));
    assert!(!has_panicking_split_at(
        "pub fn f() {}\n#[cfg(test)]\nmod tests { fn t(s: &str) { let _ = s.split_at(1); } }"
    ));
}

fn has_format_path_construction(source: &str) -> bool {
    let prod = production_code(source);
    let compact: String = prod.chars().filter(|c| !c.is_whitespace()).collect();
    compact.contains("PathBuf::from(format!(")
        || compact.contains("Path::new(&format!(")
        || compact.contains("Path::new(format!(")
}

pub(super) fn no_production_code_builds_paths_from_format() {
    let sources = scanned_sources();
    let mut bad = Vec::new();
    for (path, source) in &sources {
        if is_whole_file_test_module(path) {
            continue;
        }
        if has_format_path_construction(source) {
            bad.push(path.clone());
        }
    }
    assert_eq!(
        bad,
        Vec::<String>::new(),
        "CODING_STANDARDS.md §8: construct paths via Path::join or OsString, never PathBuf::from(format!(...))"
    );

    assert!(has_format_path_construction(
        "pub fn f(p: &Path) -> PathBuf { PathBuf::from(format!(\"{}.exe\", p.display())) }"
    ));
    assert!(!has_format_path_construction(
        "pub fn f(p: &Path) -> PathBuf { p.join(\"child\") }"
    ));
}

fn count_ident(code: &str, needle: &str) -> usize {
    let bytes = code.as_bytes();
    let n = needle.len();
    let mut count = 0;
    let mut start = 0;
    while let Some(pos) = code[start..].find(needle) {
        let abs = start + pos;
        let before_ok = abs == 0 || !is_ident_byte(bytes[abs - 1]);
        let after_ok = abs + n == bytes.len() || !is_ident_byte(bytes[abs + n]);
        if before_ok && after_ok {
            count += 1;
        }
        start = abs + n;
    }
    count
}

fn production_shared_type_counts(
    sources: &[(String, String)],
    type_name: &str,
) -> BTreeMap<String, usize> {
    let mut counts = BTreeMap::new();
    for (path, source) in sources {
        if !path.starts_with("src/") || is_whole_file_test_module(path) {
            continue;
        }
        let prod = blank_comments_and_strings(&production_code(source));
        let n = count_ident(&prod, type_name);
        if n > 0 {
            counts.insert(path.clone(), n);
        }
    }
    counts
}

pub(super) fn production_rc_and_rwlock_are_frozen_to_reviewed_sites() {
    let sources = scanned_sources();
    let expected_rc: BTreeMap<String, usize> = FROZEN_PRODUCTION_RC_SITES
        .into_iter()
        .map(|(p, n)| (p.to_owned(), n))
        .collect();
    let expected_rwlock: BTreeMap<String, usize> = FROZEN_PRODUCTION_RWLOCK_SITES
        .into_iter()
        .map(|(p, n)| (p.to_owned(), n))
        .collect();

    assert_eq!(
        production_shared_type_counts(&sources, "Rc"),
        expected_rc,
        "CODING_STANDARDS.md §6: production Rc usage is frozen to reviewed sites and counts"
    );
    assert_eq!(
        production_shared_type_counts(&sources, "RwLock"),
        expected_rwlock,
        "CODING_STANDARDS.md §6: production RwLock usage is frozen to reviewed sites and counts"
    );

    // Negative controls (standards/12): an additional use inside an already-approved file
    // must be caught by the per-file occurrence count.
    let mut extra_rwlock = sources.clone();
    let reg = extra_rwlock
        .iter_mut()
        .find(|(path, _)| path == "src/workspace_manager/registry.rs")
        .expect("registry.rs present");
    reg.1
        .push_str("\nfn extra_lock() -> std::sync::RwLock<()> { std::sync::RwLock::new(()) }\n");
    assert_ne!(
        production_shared_type_counts(&extra_rwlock, "RwLock"),
        expected_rwlock,
        "mutation control: an extra RwLock in an approved file must break the frozen count"
    );

    let mut extra_rc = sources;
    let cln = extra_rc
        .iter_mut()
        .find(|(path, _)| path == "src/rundir/cleanup.rs")
        .expect("cleanup.rs present");
    cln.1
        .push_str("\nfn extra_rc() -> Rc<()> { Rc::new(()) }\n");
    assert_ne!(
        production_shared_type_counts(&extra_rc, "Rc"),
        expected_rc,
        "mutation control: an extra Rc in an approved file must break the frozen count"
    );
}
