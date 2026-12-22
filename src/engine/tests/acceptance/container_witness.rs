#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::container_fixture::{
    CONTAINER_ACCEPTANCE_FILE_TEXT, CONTAINER_ACCEPTANCE_PROBE, CONTAINER_ACCEPTANCE_REVIEW,
    CONTAINER_ACCEPTANCE_REVIEW_WRITE, CONTAINER_ACCEPTANCE_WORKER, ContainerAcceptanceFixture,
    ContainerWitness,
};
use super::*;

fn container_acceptance_fields(
    stdout: &str,
    marker: &str,
) -> std::collections::BTreeMap<String, String> {
    let line = stdout
        .lines()
        .find(|line| line.starts_with(marker))
        .unwrap_or_else(|| panic!("no `{marker}` line in {stdout:?}"));
    line.split_whitespace()
        .skip(1)
        .filter_map(|field| field.split_once('='))
        .map(|(key, value)| (key.to_owned(), value.to_owned()))
        .collect()
}

#[cfg(unix)]
fn container_acceptance_owner(path: &Path) -> serde_json::Value {
    use std::os::unix::fs::MetadataExt as _;
    let metadata = fs::metadata(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    serde_json::json!({
        "uid": metadata.uid(),
        "gid": metadata.gid(),
        "mode": format!("{:o}", metadata.mode() & 0o7777),
    })
}

#[cfg(not(unix))]
fn container_acceptance_owner(path: &Path) -> serde_json::Value {
    let metadata = fs::metadata(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    serde_json::json!({
        "uid": null,
        "gid": null,
        "readonly": metadata.permissions().readonly(),
    })
}

fn container_acceptance_lines(path: &Path) -> usize {
    match fs::read_to_string(path) {
        Ok(text) => text.lines().count(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => 0,
        Err(error) => panic!("{}: {error}", path.display()),
    }
}

pub(super) struct ContainerWitnessReport {
    pub(super) witness: serde_json::Value,
    pub(super) host_effects: serde_json::Value,
}

/// Validates adapter-witnessed container outputs (probe, worker, review),
/// container process user ids, and host-side mount/branch effects for one run.
pub(super) fn verify_container_witness_and_host_effects(
    case: &str,
    repo: &Path,
    integration_ref: &str,
    witness: &ContainerWitness,
    fixture: &ContainerAcceptanceFixture,
    containers: &[serde_json::Value],
) -> ContainerWitnessReport {
    let count = |role: &str| {
        containers
            .iter()
            .filter(|container| container["role"] == role)
            .count()
    };
    let outputs = witness.outputs.lock().expect("container witness").clone();
    let witnessed = |kind: &str| -> Vec<&serde_json::Value> {
        outputs
            .iter()
            .filter(|output| output["kind"] == kind)
            .collect()
    };
    let planned_user = containers
        .first()
        .map(|container| container["user"].clone())
        .expect("a container");
    assert!(
        containers
            .iter()
            .all(|container| container["user"] == planned_user),
        "{case}: every container ran as one user"
    );
    let ids = |fields: &std::collections::BTreeMap<String, String>| {
        format!(
            "{}:{}",
            fields.get("uid").map_or("?", String::as_str),
            fields.get("gid").map_or("?", String::as_str)
        )
    };
    let probe_outputs = witnessed("probe");
    assert_eq!(
        probe_outputs.len(),
        count("probe-agent"),
        "{case}: the adapter saw one output per agent probe container"
    );
    let mut observed_ids = std::collections::BTreeSet::new();
    for output in &probe_outputs {
        let fields = container_acceptance_fields(
            output["stdout"].as_str().unwrap_or_default(),
            CONTAINER_ACCEPTANCE_PROBE,
        );
        assert_eq!(
            fields.get("system").map(String::as_str),
            Some("Linux"),
            "{case}: {output}"
        );
        assert_eq!(
            fields.get("root_write").map(String::as_str),
            Some("refused"),
            "{case}: {output}"
        );
        assert_eq!(
            fields.get("dir_write").map(String::as_str),
            Some("refused"),
            "{case}: {output}"
        );
        assert_eq!(
            fields.get("file").map(String::as_str),
            Some(CONTAINER_ACCEPTANCE_FILE_TEXT),
            "{case}: {output}"
        );
        observed_ids.insert(ids(&fields));
    }
    let worker_outputs = witnessed("worker");
    assert_eq!(
        worker_outputs.len(),
        count("worker"),
        "{case}: the adapter saw one output per worker container"
    );
    let mut heads = Vec::new();
    for output in &worker_outputs {
        let fields = container_acceptance_fields(
            output["stdout"].as_str().unwrap_or_default(),
            CONTAINER_ACCEPTANCE_WORKER,
        );
        assert_eq!(
            fields.get("readme").map(String::as_str),
            Some("seed"),
            "{case}: {output}"
        );
        assert_eq!(
            fields.get("file").map(String::as_str),
            Some(CONTAINER_ACCEPTANCE_FILE_TEXT),
            "{case}: {output}"
        );
        let head = fields.get("head").cloned().unwrap_or_default();
        assert!(
            head.len() == 40 && head.bytes().all(|byte| byte.is_ascii_hexdigit()),
            "{case}: the worker's Git view names a commit: {output}"
        );
        assert_eq!(
            git_in(repo, &["cat-file", "-t", &head]).trim(),
            "commit",
            "{case}: the commit the container's view names is this repository's"
        );
        heads.push(serde_json::json!({
            "head": head,
            "alternates": fields.get("alternates"),
        }));
        observed_ids.insert(ids(&fields));
    }
    let review_outputs = witnessed("review");
    assert_eq!(
        review_outputs.len(),
        count("review"),
        "{case}: the adapter saw one output per review container"
    );
    for output in &review_outputs {
        let fields = container_acceptance_fields(
            output["stdout"].as_str().unwrap_or_default(),
            CONTAINER_ACCEPTANCE_REVIEW,
        );
        assert_eq!(
            fields.get("workspace_write").map(String::as_str),
            Some("refused"),
            "{case}: {output}"
        );
        assert_eq!(
            fields.get("dir_write").map(String::as_str),
            Some("refused"),
            "{case}: {output}"
        );
        assert_eq!(
            fields.get("file").map(String::as_str),
            Some(CONTAINER_ACCEPTANCE_FILE_TEXT),
            "{case}: {output}"
        );
        observed_ids.insert(ids(&fields));
    }
    if let Some(user) = planned_user.as_str().filter(|user| !user.is_empty()) {
        assert_eq!(
            observed_ids.iter().map(String::as_str).collect::<Vec<_>>(),
            vec![user],
            "{case}: every container's processes ran as the planned user"
        );
    }

    let workers_file = fixture.directory.join("workers.txt");
    let gates_file = fixture.directory.join("gates.txt");
    assert_eq!(
        container_acceptance_lines(&workers_file),
        count("worker"),
        "{case}: every worker container wrote once through the configured directory mount"
    );
    assert_eq!(
        container_acceptance_lines(&gates_file),
        count("gate"),
        "{case}: every gate container wrote once through the configured directory mount"
    );
    for refused in ["review-write", "probe-write"] {
        assert!(
            !fixture.directory.join(refused).exists(),
            "{case}: no read-only role wrote `{refused}`"
        );
    }
    assert_eq!(
        fs::read_to_string(&fixture.file).expect("the configured file"),
        format!("{CONTAINER_ACCEPTANCE_FILE_TEXT}\n"),
        "{case}: the read-only file mount is unchanged"
    );
    let tree_files = git_in(repo, &["ls-tree", "-r", "--name-only", integration_ref]);
    assert!(
        tree_files
            .lines()
            .all(|path| !path.ends_with(CONTAINER_ACCEPTANCE_REVIEW_WRITE)),
        "{case}: no reviewer's write reached the integration branch"
    );

    ContainerWitnessReport {
        witness: serde_json::json!({
            "outputs": outputs,
            "worker_views": heads,
            "process_ids": observed_ids,
        }),
        host_effects: serde_json::json!({
            "workers_txt_lines": container_acceptance_lines(&workers_file),
            "gates_txt_lines": container_acceptance_lines(&gates_file),
            "workers_txt_owner": container_acceptance_owner(&workers_file),
            "configured_file_owner": container_acceptance_owner(&fixture.file),
            "read_only_writes_absent": ["review-write", "probe-write"],
        }),
    }
}
