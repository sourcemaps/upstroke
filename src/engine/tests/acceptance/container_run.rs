#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::container_fixture::{
    CONTAINER_ACCEPTANCE_DIR_TARGET, CONTAINER_ACCEPTANCE_FILE_TARGET, ContainerAcceptanceFixture,
    ContainerWitness,
};
use super::container_inspect::{
    ContainerAcceptanceRecorded, container_acceptance_container, container_acceptance_creates,
    container_acceptance_journaled, container_acceptance_traced,
};
use super::container_witness::verify_container_witness_and_host_effects;
use super::*;

/// What the parked epoch of the resumed container run left, read before it was answered.
pub(super) struct ContainerAcceptanceParked {
    pub(super) log_bytes: usize,
    pub(super) log_sha256: String,
    pub(super) owner_sha256: String,
}

/// One container case's inputs to [`container_acceptance_run`].
pub(super) struct ContainerAcceptanceCase<'a> {
    pub(super) case: &'a str,
    pub(super) repo: &'a Path,
    pub(super) run_id: &'a str,
    pub(super) witness: &'a ContainerWitness,
    pub(super) journal: &'a crate::runner::container::observed::Journal,
    pub(super) calls: Vec<serde_json::Value>,
    pub(super) fixture: &'a ContainerAcceptanceFixture,
    pub(super) parked: Option<&'a ContainerAcceptanceParked>,
}

/// One released container run's records and observation, asserted and returned
/// as its part of the record: everything `host_acceptance_run` asserts of a
/// host run, with the container runner and its image identity in its place, and
/// every container of every epoch validated by [`container_acceptance_container`].
pub(super) fn container_acceptance_run(input: &ContainerAcceptanceCase<'_>) -> serde_json::Value {
    let case = input.case;
    let repo = input.repo;
    let run_id = input.run_id;
    let witness = input.witness;
    let journal = input.journal;
    let fixture = input.fixture;
    let parked = input.parked;
    let probes = witness
        .owner_at_probe
        .lock()
        .expect("container witness")
        .clone();
    assert!(
        !probes.is_empty() && probes.iter().all(|published| *published),
        "{case}: owner.json was published before every adapter probe: {probes:?}"
    );
    let public = rundir::public_dir(repo, run_id);
    let private = private_dir_of(repo, run_id);
    let files: Vec<(&str, &str, Vec<u8>)> = HOST_ACCEPTANCE_FILES
        .iter()
        .map(|(name, half)| {
            let directory = if *half == "public" { &public } else { &private };
            let path = directory.join(name);
            let bytes = fs::read(&path)
                .unwrap_or_else(|error| panic!("{case}: {}: {error}", path.display()));
            (*name, *half, bytes)
        })
        .collect();
    let bytes_of = |wanted: &str| {
        files
            .iter()
            .find(|(name, _, _)| *name == wanted)
            .map(|(_, _, bytes)| bytes.as_slice())
            .unwrap_or_else(|| panic!("{case}: no {wanted}"))
    };
    let parse = |name: &str| -> serde_json::Value {
        serde_json::from_slice(bytes_of(name))
            .unwrap_or_else(|error| panic!("{case}: {name} parses: {error}"))
    };

    let log = bytes_of("events.jsonl");
    let events: Vec<serde_json::Value> = std::str::from_utf8(log)
        .expect("events.jsonl is UTF-8")
        .lines()
        .map(|line| serde_json::from_str(line).expect("an event"))
        .collect();
    let first_line = &log[..log
        .iter()
        .position(|byte| *byte == b'\n')
        .expect("a committed first line")];
    let first_digest = host_acceptance_sha256(first_line);
    let started = events.first().expect("a first event");
    assert_eq!(started["event"], "run_started", "{case}");
    assert_eq!(
        started["data"]["schema"], 4,
        "{case}: the public entry point wrote schema 4"
    );
    assert_eq!(started["data"]["run_id"], run_id, "{case}");
    assert_eq!(started["data"]["branch"], format!("upstroke/run-{run_id}"));
    assert_eq!(
        started["data"]["shell"], "sh",
        "{case}: the run recorded the image's shell"
    );
    let runner = &started["data"]["runner"];
    assert_eq!(
        runner["kind"], "container",
        "{case}: the production ContainerRunner ran it"
    );
    assert_eq!(runner["policy"], "container-v1", "{case}: {runner}");
    assert_eq!(
        runner["image"]["reference"], fixture.image,
        "{case}: the configured reference is recorded"
    );
    let image_id = runner["image"]["id"]
        .as_str()
        .filter(|id| !id.is_empty())
        .unwrap_or_else(|| panic!("{case}: run_started records an image id: {runner}"))
        .to_owned();
    assert_eq!(
        runner["credential_volumes"],
        serde_json::json!({}),
        "{case}: {runner}"
    );
    let recorded_mounts = runner["mounts"].as_array().expect("the recorded mounts");
    assert_eq!(
        recorded_mounts
            .iter()
            .map(|mount| (mount["target"].clone(), mount["read_only"].clone()))
            .collect::<Vec<_>>(),
        vec![
            (
                serde_json::json!(CONTAINER_ACCEPTANCE_DIR_TARGET),
                serde_json::json!(false)
            ),
            (
                serde_json::json!(CONTAINER_ACCEPTANCE_FILE_TARGET),
                serde_json::json!(true)
            ),
        ],
        "{case}: both configured mounts are recorded: {runner}"
    );
    let policy: crate::topology::events::RunnerPolicy = serde_json::from_value(runner.clone())
        .unwrap_or_else(|error| panic!("{case}: run_started's runner is a RunnerPolicy: {error}"));
    let policy_digest = crate::runner::policy::runner_policy_sha256(&policy);
    let runner_bytes = serde_json::to_vec(runner).expect("run_started's runner");
    let same_runner =
        |value: &serde_json::Value| serde_json::to_vec(value).expect("a runner") == runner_bytes;

    let committed = parse("committed.json");
    assert_eq!(
        committed["run_started_sha256"],
        format!("sha256:{first_digest}"),
        "{case}: committed.json names the digest of the committed first line"
    );
    assert_eq!(committed["run_id"], run_id, "{case}");
    assert_eq!(
        committed["incarnation"], started["data"]["incarnation"],
        "{case}"
    );

    let owner = parse("owner.json");
    assert!(
        same_runner(&owner["runner"]),
        "{case}: owner.json records the runner run_started(4) records"
    );
    assert_eq!(owner["run_id"], run_id, "{case}");
    assert_eq!(
        owner["incarnation"], started["data"]["incarnation"],
        "{case}"
    );

    let resumed: Vec<&serde_json::Value> = events
        .iter()
        .filter(|event| event["event"] == "run_resumed")
        .collect();
    assert_eq!(
        resumed.is_empty(),
        parked.is_none(),
        "{case}: a resumed run records its resume, a fresh one none"
    );
    assert!(
        resumed
            .iter()
            .all(|event| same_runner(&event["data"]["runner"])),
        "{case}: every epoch records the runner run_started(4) records"
    );

    let report_bytes = bytes_of("report.json");
    let report = parse("report.json");
    assert!(
        same_runner(&report["runner"]),
        "{case}: report.json names the runner run_started(4) records"
    );
    assert_eq!(report["run_id"], run_id, "{case}");
    assert_eq!(report["outcome"], "complete", "{case}");
    let projected = crate::engine::topology::observe::observe(repo, run_id)
        .expect("observes")
        .expect("a schema-4 log")
        .report()
        .expect("projects");
    assert!(
        projected.is_fresh_against(report_bytes),
        "{case}: report.json is the projection of the committed log"
    );

    let merged: Vec<String> = events
        .iter()
        .filter(|event| event["event"] == "task_merged")
        .map(|event| {
            event["data"]["merged_sha"]
                .as_str()
                .expect("a merged sha")
                .to_owned()
        })
        .collect();
    assert_eq!(merged.len(), 2, "{case}: both tasks merged: {merged:?}");
    let integration_ref = started["data"]["integration_ref"]
        .as_str()
        .expect("run_started names its integration ref");
    assert_eq!(integration_ref, format!("refs/heads/upstroke/run-{run_id}"));
    let at_ref = git_in(repo, &["rev-parse", integration_ref])
        .trim()
        .to_owned();
    assert_eq!(
        Some(&at_ref),
        merged.last(),
        "{case}: the recorded integration ref holds the last merge the log records"
    );
    let last = events.last().expect("a last event");
    assert_eq!(last["event"], "run_finished", "{case}");
    assert_eq!(last["data"]["outcome"], "complete", "{case}");

    if let Some(parked) = parked {
        assert!(
            log.len() > parked.log_bytes
                && host_acceptance_sha256(&log[..parked.log_bytes]) == parked.log_sha256,
            "{case}: the resumed log continues the parked log byte for byte"
        );
        assert_eq!(
            host_acceptance_sha256(bytes_of("owner.json")),
            parked.owner_sha256,
            "{case}: owner.json is the record the run was created with, unchanged by the resume"
        );
    }

    let mut epochs: Vec<String> = vec![
        started["data"]["incarnation"]
            .as_str()
            .expect("run_started's incarnation")
            .to_owned(),
    ];
    epochs.extend(resumed.iter().map(|event| {
        event["data"]["incarnation"]
            .as_str()
            .expect("run_resumed's incarnation")
            .to_owned()
    }));
    let mut attempts: Vec<std::collections::BTreeSet<(u64, u64, u64)>> =
        vec![std::collections::BTreeSet::new(); epochs.len()];
    let mut epoch = 0;
    for event in &events {
        if event["event"] == "run_resumed" {
            epoch += 1;
        }
        if event["event"] == "attempt_started" {
            let number = |field: &str| {
                event["data"][field]
                    .as_u64()
                    .unwrap_or_else(|| panic!("{case}: attempt_started's {field}: {event}"))
            };
            attempts[epoch].insert((number("key"), number("generation"), number("attempt")));
        }
    }

    let snapshot = journal.snapshot();
    let runtimes = snapshot["runtimes"]
        .as_array()
        .expect("the journal's runtimes");
    let operations = snapshot["operations"]
        .as_array()
        .expect("the journal's operations");
    let mut runners: Vec<usize> = Vec::new();
    for call in &input.calls {
        let range = call["runtimes"].as_array().expect("a call's runtime range");
        let index = |at: usize| {
            range[at]
                .as_u64()
                .and_then(|index| usize::try_from(index).ok())
                .expect("a runtime index")
        };
        let (from, to) = (index(0), index(1));
        if call["entry"] == "answer::answer" {
            assert_eq!(
                from, to,
                "{case}: answer::answer constructed no container runtime"
            );
            continue;
        }
        assert_eq!(
            to - from,
            3,
            "{case}: {}: the public composition constructed three runtimes: {call}",
            call["entry"]
        );
        for (inspection, runtime) in runtimes.iter().enumerate().skip(from).take(2) {
            assert!(
                runtime["identity"].is_null(),
                "{case}: runtime {inspection} serves inspection, not a run's containers"
            );
        }
        assert_ne!(
            runtimes[from]["site"],
            runtimes[from + 1]["site"],
            "{case}: the two inspection runtimes were constructed at two sites"
        );
        let runner_runtime = &runtimes[from + 2];
        assert_eq!(
            runner_runtime["identity"]["run_id"],
            run_id,
            "{case}: runtime {} is this run's container runner",
            from + 2
        );
        for runtime in &runtimes[from..to] {
            assert!(
                runtime["site"]
                    .as_str()
                    .is_some_and(|site| site.starts_with("src/engine/topology/entry.rs:")),
                "{case}: every runtime was constructed by the schema-4 entry: {runtime}"
            );
        }
        runners.push(from + 2);
    }
    assert_eq!(
        runners.len(),
        epochs.len(),
        "{case}: one container runner per recorded epoch"
    );
    assert_eq!(
        input
            .calls
            .last()
            .and_then(|call| call["runtimes"][1].as_u64())
            .and_then(|to| usize::try_from(to).ok()),
        Some(runtimes.len()),
        "{case}: every runtime the journal holds was constructed by one of the case's calls"
    );

    for (index, runtime) in runtimes.iter().enumerate() {
        let runner_epoch = runners.iter().position(|runner| *runner == index);
        for op in ["create", "start", "stop", "remove"] {
            let traced = container_acceptance_traced(runtime, op);
            let journaled = container_acceptance_journaled(operations, index, op);
            assert_eq!(
                traced, journaled,
                "{case}: runtime {index}'s own trace and the journal name the same {op}s"
            );
            if runner_epoch.is_none() {
                assert!(
                    journaled.is_empty(),
                    "{case}: runtime {index} performed no {op}: {journaled:?}"
                );
            }
        }
    }

    let recorded = ContainerAcceptanceRecorded {
        case,
        run_id,
        image_id: &image_id,
        policy_digest: &policy_digest,
        operations,
    };
    let mut containers: Vec<serde_json::Value> = Vec::new();
    for (epoch, runner) in runners.iter().enumerate() {
        let incarnation = epochs[epoch].as_str();
        assert_eq!(
            runtimes[*runner]["identity"]["incarnation"], incarnation,
            "{case}: the epoch-{epoch} runner serves that epoch's incarnation"
        );
        let creates = container_acceptance_creates(&snapshot, *runner, *runner + 1);
        assert!(
            !creates.is_empty(),
            "{case}: epoch {epoch} created containers"
        );
        let validated: Vec<serde_json::Value> = creates
            .iter()
            .map(|create| container_acceptance_container(&recorded, create, epoch, incarnation))
            .collect();
        let roles = |role: &str| {
            validated
                .iter()
                .filter(|container| container["role"] == role)
                .count()
        };
        assert!(
            roles("probe-shell") >= 1 && roles("probe-agent") >= 1,
            "{case}: epoch {epoch} probed the shell and the agent inside the image"
        );
        let first_work = validated
            .iter()
            .filter(|container| {
                !container["role"]
                    .as_str()
                    .is_some_and(|role| role.starts_with("probe-"))
            })
            .filter_map(|container| container["sequence"][0].as_u64())
            .min();
        let last_probe = validated
            .iter()
            .filter(|container| {
                container["role"]
                    .as_str()
                    .is_some_and(|role| role.starts_with("probe-"))
            })
            .filter_map(|container| container["sequence"][3].as_u64())
            .max();
        assert!(
            first_work.is_none() || last_probe < first_work,
            "{case}: epoch {epoch}'s probes ran and were removed before its first work container"
        );
        let workers: std::collections::BTreeSet<(u64, u64, u64)> = validated
            .iter()
            .filter(|container| container["role"] == "worker")
            .map(|container| {
                let invocation = container["invocation"].as_str().expect("an invocation");
                let number = |prefix: char, part: &str| {
                    part.strip_prefix(prefix)
                        .and_then(|digits| digits.parse::<u64>().ok())
                        .unwrap_or_else(|| panic!("{case}: `{invocation}`'s {prefix} field"))
                };
                let parts: Vec<&str> = invocation.split('.').collect();
                (
                    number('k', parts[0]),
                    number('g', parts[1]),
                    number('a', parts[2]),
                )
            })
            .collect();
        assert_eq!(
            workers, attempts[epoch],
            "{case}: epoch {epoch}'s worker containers are exactly its recorded attempts"
        );
        containers.extend(validated);
    }

    let witness_report = verify_container_witness_and_host_effects(
        case,
        repo,
        integration_ref,
        witness,
        fixture,
        &containers,
    );

    let count = |role: &str| {
        containers
            .iter()
            .filter(|container| container["role"] == role)
            .count()
    };
    let mut embedded = serde_json::Map::new();
    for (name, half, bytes) in &files {
        embedded.insert(
            (*name).to_owned(),
            serde_json::json!({
                "half": half,
                "bytes": bytes.len(),
                "sha256": host_acceptance_sha256(bytes),
                "utf8": std::str::from_utf8(bytes)
                    .unwrap_or_else(|error| panic!("{case}: {name} is UTF-8: {error}")),
            }),
        );
    }
    serde_json::json!({
        "case": case,
        "run_id": run_id,
        "calls": input.calls,
        "outcome": "complete",
        "branch": started["data"]["branch"],
        "integration_ref": integration_ref,
        "integration_ref_sha": at_ref,
        "merged_shas": merged,
        "base_sha": started["data"]["base_sha"],
        "runner": runner,
        "runner_policy_sha256": policy_digest,
        "owner_published_at_each_adapter_probe": probes,
        "first_line": {
            "text": std::str::from_utf8(first_line).expect("the first line is UTF-8"),
            "bytes": first_line.len(),
            "sha256": first_digest,
        },
        "committed_run_started_sha256": committed["run_started_sha256"],
        "epochs": epochs,
        "report_fresh": true,
        "parked_log": parked.map(|parked| serde_json::json!({
            "bytes": parked.log_bytes,
            "sha256": parked.log_sha256,
        })),
        "owner_sha256_at_park": parked.map(|parked| parked.owner_sha256.clone()),
        "containers": containers,
        "container_counts": {
            "total": containers.len(),
            "probe_shell": count("probe-shell"),
            "probe_agent": count("probe-agent"),
            "worker": count("worker"),
            "gate": count("gate"),
            "review": count("review"),
        },
        "witness": witness_report.witness,
        "host_effects": witness_report.host_effects,
        "journal": snapshot,
        "files": embedded,
    })
}
