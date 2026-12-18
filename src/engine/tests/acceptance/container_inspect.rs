#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

pub(super) fn container_acceptance_creates(
    snapshot: &serde_json::Value,
    from: usize,
    to: usize,
) -> Vec<serde_json::Value> {
    snapshot["operations"]
        .as_array()
        .expect("the journal's operations")
        .iter()
        .filter(|operation| {
            operation["op"] == "create"
                && operation["runtime"]
                    .as_u64()
                    .and_then(|runtime| usize::try_from(runtime).ok())
                    .is_some_and(|runtime| (from..to).contains(&runtime))
        })
        .cloned()
        .collect()
}

/// After one public call: the daemon lists no container labelled with the
/// call's private root, and no container intent remains on disk.
pub(super) fn container_acceptance_end_state(
    call: &str,
    repo: &Path,
    journal: &crate::runner::container::observed::Journal,
    from: usize,
    to: usize,
) -> serde_json::Value {
    let snapshot = journal.snapshot();
    let labels: std::collections::BTreeSet<String> =
        container_acceptance_creates(&snapshot, from, to)
            .iter()
            .filter_map(|create| {
                create["outcome"]["planned"]["labels"]["upstroke.private_root"]
                    .as_str()
                    .map(str::to_owned)
            })
            .collect();
    assert!(
        !labels.is_empty(),
        "{call}: the call created containers labelled with a private root"
    );
    for label in &labels {
        let remaining = crate::runner::container::observed::labelled(label)
            .unwrap_or_else(|error| panic!("{call}: the runtime lists by label: {error}"));
        assert!(
            remaining.is_empty(),
            "{call}: no container labelled with this private root remains: {remaining:?}"
        );
    }
    let intents = crate::runner::container::observed::intent_directory(&private_root_for(repo));
    let entries: Vec<String> = match fs::read_dir(&intents) {
        Ok(entries) => entries
            .map(|entry| {
                entry
                    .expect("an intent directory entry")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(error) => panic!("{call}: {}: {error}", intents.display()),
    };
    assert!(
        entries.is_empty(),
        "{call}: every container intent was removed: {entries:?}"
    );
    serde_json::json!({
        "private_root_labels": labels,
        "labelled_containers_remaining": [],
        "intent_directory_entries": entries,
    })
}

fn container_acceptance_role(invocation: &str) -> &'static str {
    if invocation.starts_with("p.shell.") {
        "probe-shell"
    } else if invocation.starts_with("p.agent-") {
        "probe-agent"
    } else if invocation.contains(".worker.") {
        "worker"
    } else if invocation.contains(".gate") {
        "gate"
    } else if invocation.contains(".review_") {
        "review"
    } else {
        panic!("`{invocation}` is no invocation this record knows")
    }
}

/// What every container of one run is checked against: the run's own records
/// and the journal's operations.
pub(super) struct ContainerAcceptanceRecorded<'a> {
    pub(super) case: &'a str,
    pub(super) run_id: &'a str,
    pub(super) image_id: &'a str,
    pub(super) policy_digest: &'a str,
    pub(super) operations: &'a [serde_json::Value],
}

/// One container, validated from the journal: its planned spec, the intent on
/// disk, the daemon's own inspection at creation and before removal, and the
/// start, collection and removal that followed, all in one runtime.
pub(super) fn container_acceptance_container(
    recorded: &ContainerAcceptanceRecorded<'_>,
    create: &serde_json::Value,
    epoch: usize,
    incarnation: &str,
) -> serde_json::Value {
    let ContainerAcceptanceRecorded {
        case,
        run_id,
        image_id,
        policy_digest,
        operations,
    } = *recorded;
    let name = create["target"].as_str().expect("a container name");
    let runtime = &create["runtime"];
    let outcome = &create["outcome"];
    let planned = &outcome["planned"];
    let at = |what: &str| format!("{case}: `{name}` {what}");
    assert_eq!(planned["name"], name, "{}", at("is the planned name"));
    assert_eq!(
        planned["image_id"],
        image_id,
        "{}",
        at("is planned from the recorded image id")
    );
    assert_eq!(
        outcome["result"]["ok"]["reported_image_id"],
        image_id,
        "{}: {outcome}",
        at("was created and reports the recorded image id")
    );
    assert_eq!(
        outcome["owner_published"],
        true,
        "{}",
        at("was created after owner.json")
    );

    let inspected = &outcome["inspect_at_create"]["parsed"]["value"];
    assert!(
        inspected.is_object(),
        "{}: {}",
        at("has the daemon's inspection at creation"),
        outcome["inspect_at_create"]
    );
    assert_eq!(
        inspected["Image"],
        image_id,
        "{}",
        at("inspects as the recorded image id")
    );
    assert_eq!(
        inspected["Name"],
        format!("/{name}"),
        "{}",
        at("inspects by its name")
    );
    let labels = planned["labels"].as_object().expect("the planned labels");
    for (key, value) in labels {
        assert_eq!(
            &inspected["Labels"][key],
            value,
            "{}",
            at(&format!("carries {key}"))
        );
    }
    assert_eq!(
        planned["read_only_root"],
        true,
        "{}",
        at("plans a read-only root")
    );
    assert_eq!(
        inspected["ReadonlyRootfs"],
        true,
        "{}",
        at("has a read-only root")
    );
    assert_eq!(
        inspected["User"],
        planned["user"].as_str().unwrap_or_default(),
        "{}",
        at("runs as its planned user")
    );
    assert_eq!(
        inspected["WorkingDir"],
        planned["workdir"],
        "{}",
        at("has its workdir")
    );

    let planned_mounts = planned["mounts"].as_array().expect("the planned mounts");
    let daemon_mounts = inspected["Mounts"].as_array().cloned().unwrap_or_default();
    let requested = inspected["HostConfigMounts"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let mut mounts = Vec::new();
    for mount in planned_mounts {
        let target = mount["target"].as_str().expect("a mount target");
        let read_only = mount["read_only"].as_bool().expect("a read-only flag");
        let kind = mount["type"].as_str().expect("a mount type");
        let request = requested
            .iter()
            .find(|request| request["Target"] == target)
            .unwrap_or_else(|| panic!("{}: {requested:?}", at(&format!("was asked for {target}"))));
        assert_eq!(
            request["Type"],
            kind,
            "{}",
            at(&format!("asked for a {kind} at {target}"))
        );
        let held = daemon_mounts
            .iter()
            .find(|held| held["Destination"] == target);
        if kind == "tmpfs" {
            mounts.push(serde_json::json!({
                "target": target,
                "type": kind,
                "requested": request,
                "held": held,
            }));
            continue;
        }
        let held =
            held.unwrap_or_else(|| panic!("{}: {daemon_mounts:?}", at(&format!("holds {target}"))));
        assert_eq!(
            held["Type"],
            kind,
            "{}",
            at(&format!("holds a {kind} at {target}"))
        );
        assert_eq!(
            held["RW"],
            !read_only,
            "{}",
            at(&format!("holds {target} read-only={read_only}"))
        );
        if kind == "bind" && !cfg!(windows) {
            assert_eq!(
                held["Source"],
                mount["source"],
                "{}",
                at(&format!("binds {target} from the planned source"))
            );
        }
        mounts.push(serde_json::json!({
            "target": target,
            "type": kind,
            "read_only": read_only,
            "planned_source": mount["source"],
            "argument": mount["argument"],
            "requested_source": request["Source"],
            "inspect_source": held["Source"],
            "inspect_rw": held["RW"],
        }));
    }
    for held in &daemon_mounts {
        assert!(
            planned_mounts
                .iter()
                .any(|mount| mount["target"] == held["Destination"]),
            "{}: {held}",
            at("holds no mount it was not planned")
        );
    }

    let intent = &outcome["intent"]["parsed"];
    assert!(
        intent["invocation"].is_string(),
        "{}: {}",
        at("has its intent on disk, parsed as the runner's record"),
        outcome["intent"]
    );
    assert_eq!(intent["run_id"], run_id, "{}", at("intends this run"));
    assert_eq!(
        intent["incarnation"],
        incarnation,
        "{}",
        at("intends its epoch's incarnation")
    );
    assert_eq!(
        intent["invocation"].as_str(),
        labels
            .get("upstroke.invocation")
            .and_then(serde_json::Value::as_str),
        "{}",
        at("intends the invocation it is labelled with")
    );
    assert_eq!(
        intent["runner_policy_sha256"],
        policy_digest,
        "{}",
        at("intends the recorded RunnerPolicy's digest")
    );
    assert_eq!(
        labels
            .get("upstroke.incarnation")
            .and_then(serde_json::Value::as_str),
        Some(incarnation),
        "{}",
        at("is labelled with its epoch's incarnation")
    );
    assert_eq!(
        labels
            .get("upstroke.run")
            .and_then(serde_json::Value::as_str),
        Some(run_id),
        "{}",
        at("is labelled with this run")
    );

    let find = |op: &str| {
        let found: Vec<&serde_json::Value> = operations
            .iter()
            .filter(|operation| {
                operation["op"] == op
                    && operation["target"] == name
                    && &operation["runtime"] == runtime
            })
            .collect();
        let [one] = found.as_slice() else {
            panic!(
                "{}: {found:?}",
                at(&format!("has exactly one {op} in its runtime"))
            );
        };
        *one
    };
    let started = find("start");
    assert!(
        started["outcome"]["ok"].is_null() && started["outcome"]["error"].is_null(),
        "{}: {started}",
        at("started")
    );
    let collected = find("collect");
    let exit_code = collected["outcome"]["ok"]["exit_code"]
        .as_i64()
        .unwrap_or_else(|| panic!("{}: {collected}", at("was collected with an exit code")));
    assert_eq!(exit_code, 0, "{}", at("exited 0"));
    let removed = find("remove");
    assert_eq!(
        removed["outcome"]["result"]["ok"],
        "process-gone",
        "{}: {removed}",
        at("was removed with its process gone")
    );
    let before = &removed["outcome"]["inspect_before_remove"]["parsed"]["value"];
    assert!(
        before.is_object(),
        "{}: {removed}",
        at("was inspected before its removal")
    );
    assert_eq!(
        before["Id"],
        inspected["Id"],
        "{}",
        at("is the container that was created")
    );
    assert_eq!(
        before["Image"],
        image_id,
        "{}",
        at("still inspects as the recorded image id")
    );
    assert_eq!(
        before["State"]["Status"],
        "exited",
        "{}",
        at("had exited before its removal")
    );
    assert_eq!(
        before["State"]["ExitCode"],
        exit_code,
        "{}",
        at("exited as collected")
    );
    assert_ne!(
        before["State"]["StartedAt"],
        "0001-01-01T00:00:00Z",
        "{}",
        at("had been started")
    );
    let sequence =
        |operation: &serde_json::Value| operation["sequence"].as_u64().expect("a sequence");
    assert!(
        sequence(create) < sequence(started)
            && sequence(started) < sequence(collected)
            && sequence(collected) < sequence(removed),
        "{}",
        at("was created, started, collected and removed in that order")
    );
    let stops: Vec<&serde_json::Value> = operations
        .iter()
        .filter(|operation| {
            operation["op"] == "stop"
                && operation["target"] == name
                && &operation["runtime"] == runtime
        })
        .collect();
    assert!(
        stops.len() <= 1,
        "{}: {stops:?}",
        at("was stopped at most once")
    );
    for stop in &stops {
        assert!(
            stop["outcome"]["result"]["ok"].is_string(),
            "{}: {stop}",
            at("was stopped and settled")
        );
        assert!(
            sequence(collected) < sequence(stop) && sequence(stop) < sequence(removed),
            "{}",
            at("was stopped by its release, after its collection and before its removal")
        );
    }
    let invocation = intent["invocation"]
        .as_str()
        .expect("the intent's invocation, asserted above")
        .to_owned();
    serde_json::json!({
        "name": name,
        "runtime": runtime,
        "epoch": epoch,
        "incarnation": incarnation,
        "invocation": invocation,
        "role": container_acceptance_role(&invocation),
        "container_id": inspected["Id"],
        "image": inspected["Image"],
        "config_image": inspected["ConfigImage"],
        "user": inspected["User"],
        "readonly_rootfs": inspected["ReadonlyRootfs"],
        "workdir": inspected["WorkingDir"],
        "command": inspected["Cmd"],
        "mounts": mounts,
        "exit_code": exit_code,
        "started_at": before["State"]["StartedAt"],
        "finished_at": before["State"]["FinishedAt"],
        "sequence": [sequence(create), sequence(started), sequence(collected), sequence(removed)],
        "release_stops": stops
            .iter()
            .map(|stop| serde_json::json!({
                "sequence": stop["sequence"],
                "mode": stop["outcome"]["mode"],
                "settled": stop["outcome"]["result"]["ok"],
            }))
            .collect::<Vec<_>>(),
        "inspect_at_create_sha256": outcome["inspect_at_create"]["sha256"],
        "inspect_before_remove_sha256": removed["outcome"]["inspect_before_remove"]["sha256"],
        "intent_sha256": outcome["intent"]["sha256"],
    })
}

/// The product runtime's own trace of one runtime, by the names each effect was asked about.
pub(super) fn container_acceptance_traced(
    runtime: &serde_json::Value,
    op: &str,
) -> std::collections::BTreeSet<String> {
    let prefix = format!("rt:{op}:");
    runtime["trace"]
        .as_array()
        .expect("a runtime's trace")
        .iter()
        .filter_map(|run| run[0].as_str())
        .filter_map(|entry| entry.strip_prefix(&prefix))
        .map(str::to_owned)
        .collect()
}

pub(super) fn container_acceptance_journaled(
    operations: &[serde_json::Value],
    runtime: usize,
    op: &str,
) -> std::collections::BTreeSet<String> {
    operations
        .iter()
        .filter(|operation| operation["op"] == op && operation["runtime"] == runtime)
        .filter_map(|operation| operation["target"].as_str().map(str::to_owned))
        .collect()
}
