#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

#[test]
fn no_module_outside_the_container_runner_writes_a_container_intent() {
    const WRITERS: &[&str] = &[
        "ContainerIntent",
        "ContainerName",
        "containers_dir",
        "CONTAINERS_DIR",
        "container::write_intent",
    ];
    const ALLOWED: &[(&str, &str)] = &[
        (
            "src/runner/container.rs",
            "the Container funnel facade (re-exports `intent_store` and holds `#[cfg(test)]` helpers)",
        ),
        (
            "src/runner/container/intent_store.rs",
            "the durable intent-persistence funnel that writes, lists, and removes them",
        ),
        (
            "src/runner/container/ops.rs",
            "the runtime/view Container funnel bodies that take `ContainerName`",
        ),
        (
            "src/runner/container/lifecycle.rs",
            "the container release/cancel/reclaim orchestration that passes `ContainerName` to the funnels",
        ),
        ("src/runner/container/intent.rs", "the record itself"),
        (
            "src/runner/container/census.rs",
            "the census that reclaims them",
        ),
        (
            "src/runner/container/exec.rs",
            "the ContainerRunner that owns an invocation",
        ),
        (
            "src/runner/container/exec/tests.rs",
            "that runner's own suite, out of line since W1. It is ALLOWED and \
             not EXCLUDED because this census scans the whole file: the text \
             was inside `exec.rs` and was scanned there, and it is the only \
             place `container::write_intent` matches, so excluding it would \
             leave needle control (b) matching nothing",
        ),
    ];
    const EXCLUDED: &[&str] = &[
        "src/effects/tests/modules.rs",
        "src/engine/topology/coverage/tests.rs",
        "src/engine/topology/create/tests/containers.rs",
        "src/engine/topology/recover/tests.rs",
        "src/engine/topology/recover/tests/publication.rs",
        "src/engine/topology/recover/tests/resume_core.rs",
        "src/runner/container/census/tests.rs",
        "src/runner/container/census/tests/evidence_and_reachability.rs",
        "src/runner/container/census/tests/helpers.rs",
        "src/runner/container/census/tests/real_docker.rs",
        "src/runner/container/fake.rs",
        "src/runner/container/resolve/tests.rs",
        "src/runner/container/tests.rs",
        "src/runner/container/tests/client.rs",
        "src/runner/container/tests/fake_runtime.rs",
        "src/runner/container/tests/reclaim.rs",
    ];

    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let allowed: BTreeSet<PathBuf> = ALLOWED
        .iter()
        .map(|(path, _)| Path::new(path).components().collect())
        .collect();
    let excluded_paths: BTreeSet<PathBuf> = EXCLUDED
        .iter()
        .map(|path| Path::new(path).components().collect())
        .collect();
    let coordinator_path: PathBuf = Path::new("src/engine/coordinator.rs")
        .components()
        .collect();
    for excluded in EXCLUDED {
        assert!(
            root.join(excluded).is_file(),
            "`{excluded}` is excluded from this census and names no file; an exclusion that \
             matches nothing today is one that matches whatever is created at that path \
             tomorrow"
        );
    }
    let mut sorted = EXCLUDED.to_vec();
    sorted.sort_unstable();
    assert_eq!(
        EXCLUDED,
        &sorted[..],
        "`EXCLUDED` is read by eye, so it is written sorted"
    );
    let mut offenders = Vec::new();
    let mut found: BTreeSet<PathBuf> = BTreeSet::new();
    let mut matched_needles: BTreeSet<&str> = BTreeSet::new();
    let mut scanned = 0;
    for path in rust_sources(&root.join("src")) {
        let relative_path = path.strip_prefix(&root).expect("under the manifest");
        if excluded_paths.contains(relative_path) {
            continue;
        }
        let source = fs::read_to_string(&path).expect("read source");
        let scanned_text = crate::effects::blank_comments_and_strings(&source);
        scanned += 1;
        for writer in WRITERS {
            if scanned_text.contains(writer) {
                if allowed.contains(relative_path) {
                    found.insert(relative_path.to_path_buf());
                    matched_needles.insert(writer);
                } else {
                    offenders.push(format!("{} names `{writer}`", relative_path.display()));
                }
            }
        }
        if relative_path == coordinator_path {
            assert!(
                scanned_text.contains("fn run_harness_inner_on"),
                "the census does not reach the legacy coordinator's body, so it cannot hold a \
                 claim about what a legacy process writes"
            );
        }
    }
    assert!(scanned > 20, "the walk found the tree: {scanned}");
    assert!(
        offenders.is_empty(),
        "a module outside the container runner can write a container intent, so a legacy \
         process could own a container with no run identity behind it: {offenders:#?}"
    );
    assert_eq!(
        found.len(),
        ALLOWED.len(),
        "the census found {found:?} of {ALLOWED:?}, so it is not looking at what it claims to"
    );
    assert_eq!(
        matched_needles,
        WRITERS.iter().copied().collect::<BTreeSet<_>>(),
        "a `WRITERS` needle matches nothing in the allowed files, so the prohibition it \
         encodes is not being enforced on anything"
    );
}

#[test]
fn the_resolution_module_names_no_lock_no_write_and_no_spawn() {
    const FORBIDDEN: &[&str] = &[
        "WorktreeLock",
        "RunLock",
        "File::",
        "Command::",
        ".spawn(",
        "runtime.create(",
        "runtime.start(",
        "runtime.stop(",
        "runtime.remove(",
        "create_dir",
        "write(",
        "GENERIC_WRITE",
        "GENERIC_ALL",
        "FILE_GENERIC_WRITE",
        "FILE_WRITE_",
        "FILE_APPEND_DATA",
        "CREATE_NEW",
        "CREATE_ALWAYS",
        "OPEN_ALWAYS",
        "TRUNCATE_EXISTING",
        "DELETE_ON_CLOSE",
        "WRITE_DAC",
        "WRITE_OWNER",
    ];
    let source = fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/runner/container/resolve.rs"),
    )
    .expect("this module");
    let production =
        crate::effects::blank_comments_and_strings(&crate::effects::production_region(&source));
    let named: Vec<&str> = FORBIDDEN
        .iter()
        .copied()
        .filter(|needle| production.contains(needle))
        .collect();
    assert!(
        named.is_empty(),
        "resolution reaches {named:?}, so it is no longer read-only by construction"
    );
    const READ_ONLY_FS: &[&str] = &[
        "fs::canonicalize(",
        "fs::symlink_metadata(",
        "fs::MetadataExt",
    ];
    let observations: usize = READ_ONLY_FS
        .iter()
        .map(|call| production.matches(call).count())
        .sum();
    assert_eq!(
        production.matches("fs::").count(),
        observations,
        "resolution names an `fs::` item other than the read-only observations \
         {READ_ONLY_FS:?} that mount resolution and its recheck need"
    );
    assert!(
        observations > 0,
        "the read-only observations are gone, so the allowance above names nothing"
    );
    for call in [
        "CreateFileW(",
        "GetFileInformationByHandle(",
        "GetFileInformationByHandleEx(",
    ] {
        assert_eq!(
            production.matches(call).count(),
            1,
            "the Windows mount identity is one read-attributes open and two reads; `{call}` \
             is not named exactly once"
        );
    }
    for flag in [
        "FILE_READ_ATTRIBUTES",
        "OPEN_EXISTING",
        "FILE_FLAG_OPEN_REPARSE_POINT",
    ] {
        assert!(
            production.contains(flag),
            "the Windows open does not name `{flag}`, so it is not the read-only, \
             existing-object, link-refusing open this census admits"
        );
    }
    assert!(
        production.contains("fn resolve_container"),
        "the production region is empty, so the census above proves nothing"
    );
}

fn rust_sources(dir: &Path) -> Vec<PathBuf> {
    let mut entries: Vec<PathBuf> = fs::read_dir(dir)
        .expect("read dir")
        .map(|entry| entry.expect("entry").path())
        .collect();
    entries.sort();
    let mut out = Vec::new();
    for entry in entries {
        if entry.is_dir() {
            out.extend(rust_sources(&entry));
        } else if entry.extension().is_some_and(|ext| ext == "rs") {
            out.push(entry);
        }
    }
    out
}
