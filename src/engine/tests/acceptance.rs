#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

#[cfg(test)]
mod container_fixture;
#[cfg(test)]
mod container_inspect;
#[cfg(test)]
mod container_record;
#[cfg(test)]
mod container_run;
#[cfg(test)]
mod container_witness;
#[cfg(test)]
mod host;

/// Record bytes per chunk line: 192 hex characters, so no line passes about 250.
const HOST_ACCEPTANCE_CHUNK: usize = 96;

/// The only environment names the record reads. Provenance, never proof: the CI
/// run, attempt, job and runner a reader of the log can check the record against.
const HOST_ACCEPTANCE_CI_VARIABLES: [&str; 15] = [
    "GITHUB_ACTIONS",
    "GITHUB_REPOSITORY",
    "GITHUB_WORKFLOW",
    "GITHUB_EVENT_NAME",
    "GITHUB_SHA",
    "GITHUB_REF",
    "GITHUB_RUN_ID",
    "GITHUB_RUN_ATTEMPT",
    "GITHUB_JOB",
    "RUNNER_NAME",
    "RUNNER_OS",
    "RUNNER_ARCH",
    "RUNNER_ENVIRONMENT",
    "ImageOS",
    "ImageVersion",
];

/// Each run's four records, by name and by the half of the run that holds them.
const HOST_ACCEPTANCE_FILES: [(&str, &str); 4] = [
    ("events.jsonl", "public"),
    ("report.json", "public"),
    ("owner.json", "private"),
    ("committed.json", "private"),
];

/// The names that select another repository's Git context. The harness's own
/// checkout is read without them, so the record names the repository the test
/// binary was built from and not one an inherited variable points at.
const HARNESS_GIT_CONTEXT: [&str; 10] = [
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_COMMON_DIR",
    "GIT_IMPLICIT_WORK_TREE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_CONFIG",
    "GIT_CONFIG_COUNT",
    "GIT_CONFIG_PARAMETERS",
];

fn host_acceptance_sha256(bytes: &[u8]) -> String {
    format!("{:x}", <sha2::Sha256 as sha2::Digest>::digest(bytes))
}

fn host_acceptance_hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut hex = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        hex.push(char::from(DIGITS[usize::from(byte >> 4)]));
        hex.push(char::from(DIGITS[usize::from(byte & 0x0f)]));
    }
    hex
}

/// Git in the checkout this test binary was compiled from, never a scratch run
/// repository, with [`HARNESS_GIT_CONTEXT`] removed from the child's environment.
fn harness_git(args: &[&str]) -> String {
    let mut git = TestCommand::new("git");
    git.arg("-C").arg(env!("CARGO_MANIFEST_DIR")).args(args);
    for name in HARNESS_GIT_CONTEXT {
        git.env_remove(name);
    }
    let out = git
        .output()
        .expect("git runs in the harness's own checkout");
    assert!(
        out.status.success(),
        "git {args:?} in the harness's own checkout: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).expect("git prints UTF-8")
}

/// The test binary that is running, by its own bytes: streamed, so a large
/// harness is never held in memory, and compared with its length on disk.
fn host_acceptance_current_exe() -> serde_json::Value {
    use std::io::Read as _;

    let exe = std::env::current_exe().expect("the test binary's own path");
    let mut file = fs::File::open(&exe).expect("the test binary opens for reading");
    let mut hasher = <sha2::Sha256 as sha2::Digest>::new();
    let mut buffer = vec![0_u8; 1 << 20];
    let mut bytes: u64 = 0;
    loop {
        let read = file.read(&mut buffer).expect("the test binary reads");
        if read == 0 {
            break;
        }
        sha2::Digest::update(&mut hasher, &buffer[..read]);
        bytes += u64::try_from(read).expect("one read fits in u64");
    }
    assert_eq!(
        bytes,
        fs::metadata(&exe)
            .expect("the test binary's metadata")
            .len(),
        "the whole test binary was hashed"
    );
    serde_json::json!({
        "file_name": exe.file_name().map(|name| name.to_string_lossy().into_owned()),
        "bytes": bytes,
        "sha256": format!("{:x}", sha2::Digest::finalize(hasher)),
    })
}

/// What built and ran the record: the crate, the platform, the test binary's
/// digest and the source checkout's HEAD and tree.
fn host_acceptance_harness() -> serde_json::Value {
    let status = harness_git(&[
        "--no-optional-locks",
        "status",
        "--porcelain",
        "--untracked-files=no",
    ]);
    serde_json::json!({
        "crate": env!("CARGO_PKG_NAME"),
        "crate_version": env!("CARGO_PKG_VERSION"),
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "family": std::env::consts::FAMILY,
        "current_exe": host_acceptance_current_exe(),
        "source": {
            "manifest_dir": env!("CARGO_MANIFEST_DIR"),
            "head": harness_git(&["rev-parse", "HEAD"]).trim(),
            "tree": harness_git(&["rev-parse", "HEAD^{tree}"]).trim(),
            "tracked_changes": !status.trim().is_empty(),
        },
    })
}

/// [`HOST_ACCEPTANCE_CI_VARIABLES`], each a string or null, and whether any is set.
fn host_acceptance_ci() -> serde_json::Value {
    let mut variables = serde_json::Map::new();
    for name in HOST_ACCEPTANCE_CI_VARIABLES {
        let value = crate::util::test_ambient::env_var_os(name)
            .map_or(serde_json::Value::Null, |value| {
                serde_json::Value::String(value.to_string_lossy().into_owned())
            });
        variables.insert(name.to_owned(), value);
    }
    let present = variables.values().any(|value| !value.is_null());
    serde_json::json!({
        "state": if present { "present" } else { "absent" },
        "statement": if present {
            "provenance only: environment text naming the CI run; the native binding checks the \
             checkout and source against the actual job and review head"
        } else {
            "none of the allowlisted CI variables is set: this record was not made by a GitHub \
             Actions job"
        },
        "variables": variables,
    })
}

pub(super) fn run_host_acceptance_record() {
    host::run_host_acceptance_record();
}

pub(super) fn run_container_acceptance_record() {
    container_record::run_container_acceptance_record();
}
