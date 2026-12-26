#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::container_fixture::{
    ContainerWitness, SharedContainerWitness, container_acceptance_fixture,
};
use super::container_inspect::container_acceptance_end_state;
use super::container_run::{
    ContainerAcceptanceCase, ContainerAcceptanceParked, container_acceptance_run,
};
use super::*;

// ---------------------------------------------------------------------------
// G7: the native CONTAINER acceptance record
// ---------------------------------------------------------------------------
//
// One ignored test, selected by its exact name only by the platform capture
// recipes under `.github/g7-platform-environment/`, never by a required job.
// It drives two schema-4 runs whose `[runner]` selects the container boundary
// through the public entry points, on the production `ContainerRunner` over
// the production runtime, which `engine::topology::entry::container_runtime`
// observes while armed. The constants below define the record framing and
// version.

/// The first field of every line of the container record's framing.
const CONTAINER_ACCEPTANCE_MARKER: &str = "UPSTROKE-CONTAINER-ACCEPTANCE-RECORD";

/// The container framing's version, the second field of every line.
const CONTAINER_ACCEPTANCE_FRAMING: &str = "v1";

/// The image reference both runs select. Required: never defaulted, pulled or skipped.
const CONTAINER_ACCEPTANCE_IMAGE: &str = "UPSTROKE_CONTAINER_ACCEPTANCE_IMAGE";

/// A complete fresh schema-4 container run: `engine::run_with` over the two-task plan.
fn container_acceptance_fresh(image: &str) -> serde_json::Value {
    let (tree, repo) = temp_engine_repo("container-acceptance-fresh");
    let fixture = container_acceptance_fixture(tree.path(), &repo, image);
    let witness = std::sync::Arc::new(ContainerWitness::new(0, private_root_for(&repo)));
    let source = SharedContainerWitness(std::sync::Arc::clone(&witness));
    let journal = crate::runner::container::observed::Journal::default();
    let report = {
        let _armed = crate::engine::topology::entry::container_runtime::arm(&journal);
        run_with(&topology_options(&repo), &source)
            .expect("the fresh schema-4 container run completes")
    };
    let constructed = journal.runtimes();
    until_released(&repo, &report.run_id);
    let end_state = container_acceptance_end_state("fresh", &repo, &journal, 0, constructed);
    assert_eq!(report.outcome(), RunOutcome::Complete, "{report:#?}");
    assert!(
        committed(&report, "t1") && committed(&report, "t2"),
        "{report:#?}"
    );
    assert_merged_on_the_integration_branch(&repo, &report);
    let probes = witness
        .owner_at_probe
        .lock()
        .expect("container witness")
        .len();
    container_acceptance_run(&ContainerAcceptanceCase {
        case: "fresh",
        repo: &repo,
        run_id: &report.run_id,
        witness: &witness,
        journal: &journal,
        calls: vec![serde_json::json!({
            "entry": "engine::run_with",
            "outcome": "complete",
            "adapter_probes": probes,
            "runtimes": [0, constructed],
            "end_state": end_state,
        })],
        fixture: &fixture,
        parked: None,
    })
}

/// A separate container run that parks on its one question, is answered through
/// `answer::answer` and is finished by `engine::resume_with`: two epochs of one
/// run id, each released before the next command and before the records are read.
fn container_acceptance_resumed(image: &str) -> serde_json::Value {
    let (tree, repo) = temp_engine_repo("container-acceptance-resumed");
    let fixture = container_acceptance_fixture(tree.path(), &repo, image);
    let witness = std::sync::Arc::new(ContainerWitness::new(1, private_root_for(&repo)));
    let source = SharedContainerWitness(std::sync::Arc::clone(&witness));
    let journal = crate::runner::container::observed::Journal::default();
    let parked = {
        let _armed = crate::engine::topology::entry::container_runtime::arm(&journal);
        run_with(&topology_options(&repo), &source).expect("the container run parks")
    };
    let at_park = journal.runtimes();
    until_released(&repo, &parked.run_id);
    let parked_end = container_acceptance_end_state("parked", &repo, &journal, 0, at_park);
    assert_eq!(parked.outcome(), RunOutcome::Parked, "{parked:#?}");
    let [asked] = parked.questions.as_slice() else {
        panic!("one question: {parked:#?}");
    };
    let question = asked.question.id.to_string();
    let parked_probes = witness
        .owner_at_probe
        .lock()
        .expect("container witness")
        .len();
    let log_at_park =
        fs::read(rundir::public_dir(&repo, &parked.run_id).join("events.jsonl")).expect("the log");
    let owner_at_park = fs::read(private_dir_of(&repo, &parked.run_id).join("owner.json"))
        .expect("owner.json at the park");

    submit_answer(
        &repo,
        &question,
        crate::answer::Reply::Text("the first".to_owned()),
    )
    .expect("the answer is recorded");
    until_released(&repo, &parked.run_id);
    let at_answer = journal.runtimes();
    let mut resume = resume_options(&repo, &parked.run_id);
    resume.private_root = None;
    let report = {
        let _armed = crate::engine::topology::entry::container_runtime::arm(&journal);
        resume_with(&resume, &source).expect("the resume completes the container run")
    };
    let at_resume = journal.runtimes();
    until_released(&repo, &report.run_id);
    let resumed_end =
        container_acceptance_end_state("resumed", &repo, &journal, at_answer, at_resume);
    assert_eq!(report.run_id, parked.run_id, "one run across both epochs");
    assert_eq!(report.outcome(), RunOutcome::Complete, "{report:#?}");
    assert!(
        committed(&report, "t1") && committed(&report, "t2"),
        "{report:#?}"
    );
    assert_merged_on_the_integration_branch(&repo, &report);
    let probes = witness
        .owner_at_probe
        .lock()
        .expect("container witness")
        .len();
    container_acceptance_run(&ContainerAcceptanceCase {
        case: "parked-answered-resumed",
        repo: &repo,
        run_id: &report.run_id,
        witness: &witness,
        journal: &journal,
        calls: vec![
            serde_json::json!({
                "entry": "engine::run_with",
                "outcome": "parked",
                "question": question,
                "adapter_probes": parked_probes,
                "runtimes": [0, at_park],
                "end_state": parked_end,
            }),
            serde_json::json!({
                "entry": "answer::answer",
                "question": question,
                "reply": "the first",
                "runtimes": [at_park, at_answer],
            }),
            serde_json::json!({
                "entry": "engine::resume_with",
                "outcome": "complete",
                "adapter_probes": probes - parked_probes,
                "runtimes": [at_answer, at_resume],
                "end_state": resumed_end,
            }),
        ],
        fixture: &fixture,
        parked: Some(&ContainerAcceptanceParked {
            log_bytes: log_at_park.len(),
            log_sha256: host_acceptance_sha256(&log_at_park),
            owner_sha256: host_acceptance_sha256(&owner_at_park),
        }),
    })
}

/// The container record's bytes in `host_acceptance_frame`'s line shape, under
/// [`CONTAINER_ACCEPTANCE_MARKER`] so that neither record's reader takes the other's lines.
fn container_acceptance_frame(record: &[u8]) -> String {
    let digest = host_acceptance_sha256(record);
    let tag = &digest[..16];
    let chunks: Vec<&[u8]> = record.chunks(HOST_ACCEPTANCE_CHUNK).collect();
    let summary = format!("{tag} {} {} {digest}", chunks.len(), record.len());
    let mut lines = vec![format!(
        "{CONTAINER_ACCEPTANCE_MARKER} {CONTAINER_ACCEPTANCE_FRAMING} BEGIN {summary}"
    )];
    lines.extend(chunks.iter().enumerate().map(|(index, chunk)| {
        format!(
            "{CONTAINER_ACCEPTANCE_MARKER} {CONTAINER_ACCEPTANCE_FRAMING} {tag} {} {}",
            index + 1,
            host_acceptance_hex(chunk)
        )
    }));
    lines.push(format!(
        "{CONTAINER_ACCEPTANCE_MARKER} {CONTAINER_ACCEPTANCE_FRAMING} END {summary}"
    ));
    lines.join("\n") + "\n"
}

/// G7's native CONTAINER acceptance record. Two schema-4 runs whose `[runner]`
/// selects the container boundary, through the public entry points with the
/// deterministic stub adapter under the image's `sh`: a complete fresh run, and
/// a separate run parked, answered and resumed. A reachable runtime holding the
/// image named by [`CONTAINER_ACCEPTANCE_IMAGE`] is required, never skipped.
/// Every assertion holds of both runs before a byte is printed; printing is not
/// the verdict, which needs this test's pass line, the command's zero exit and a
/// complete reconstruction whose digests all agree.
pub(super) fn run_container_acceptance_record() {
    let image =
        crate::util::test_ambient::env_var(CONTAINER_ACCEPTANCE_IMAGE).unwrap_or_else(|_| {
            panic!(
                "{CONTAINER_ACCEPTANCE_IMAGE} must name the image reference this record runs from; \
             it is never defaulted, pulled or skipped"
            )
        });
    crate::runner::container::observed::reachable().unwrap_or_else(|reason| {
        panic!("a reachable container runtime is required and was not available: {reason}")
    });
    let daemon = crate::runner::container::observed::daemon();
    let info = &daemon["info"]["parsed"]["value"];
    assert_eq!(
        info["OSType"], "linux",
        "the daemon runs Linux containers: {daemon}"
    );
    let image_answer = crate::runner::container::observed::image(&image);
    let image_id = image_answer["parsed"]["value"]["Id"]
        .as_str()
        .unwrap_or_else(|| {
            panic!("the runtime holds `{image}` already; nothing is pulled: {image_answer}")
        })
        .to_owned();

    let fresh = container_acceptance_fresh(&image);
    let resumed = container_acceptance_resumed(&image);
    assert_ne!(fresh["run_id"], resumed["run_id"], "two runs, two run ids");
    for run in [&fresh, &resumed] {
        assert_eq!(
            run["runner"]["image"]["id"], image_id,
            "{}: the recorded image id is the one the runtime reports for `{image}`",
            run["case"]
        );
    }
    let mut manifest = Vec::new();
    for run in [&fresh, &resumed] {
        for (name, half) in HOST_ACCEPTANCE_FILES {
            let file = &run["files"][name];
            manifest.push(serde_json::json!({
                "case": run["case"],
                "run_id": run["run_id"],
                "file": name,
                "half": half,
                "bytes": file["bytes"],
                "sha256": file["sha256"],
            }));
        }
    }
    let os = std::env::consts::OS;
    let statement = format!(
        "a native {os} coordinator (this test process) drove the {} Docker daemon `{}` ({}, kernel {}, \
         {}); every container ran in that daemon's environment, never natively on {os}",
        info["OSType"].as_str().unwrap_or("?"),
        info["Name"].as_str().unwrap_or("?"),
        info["OperatingSystem"].as_str().unwrap_or("?"),
        info["KernelVersion"].as_str().unwrap_or("?"),
        info["Architecture"].as_str().unwrap_or("?"),
    );
    let record = serde_json::json!({
        "format": "upstroke-container-acceptance-record",
        "format_version": 1,
        "test": "engine::tests::container_acceptance_record",
        "harness": host_acceptance_harness(),
        "ci": host_acceptance_ci(),
        "platform": {
            "coordinator": {
                "os": os,
                "arch": std::env::consts::ARCH,
                "family": std::env::consts::FAMILY,
            },
            "daemon": daemon,
            "statement": statement,
        },
        "image": {
            "variable": CONTAINER_ACCEPTANCE_IMAGE,
            "reference": image,
            "id": image_id,
            "inspect": image_answer,
        },
        "scope": {
            "runner": "container: the production ContainerRunner over the production runtime \
                       created every probe, worker, gate and reviewer container from the recorded \
                       image id; the observer wrapped each runtime the schema-4 entry constructed \
                       and delegated every operation to it",
            "observer": "engine::topology::entry::container_runtime, armed by this test on its own \
                         thread for each public call, journaled every runtime the entry \
                         constructed, every operation, the planned spec and on-disk intent of every \
                         container, and the daemon's inspection at its creation and before its \
                         removal; each runtime's own trace is compared with the journal",
            "provider": "the deterministic stub adapter (engine::tests::ContainerWitness over \
                         TopologyStub's parse) under the image's sh; no provider was called",
            "coordinator": "this test process called engine::run_with, answer::answer and \
                            engine::resume_with; it is not the upstroke CLI process, and no CLI \
                            process was restarted",
            "acceptance": "printed only after every assertion passed; accepted only with the named \
                           test's pass line, exit 0, complete reconstruction and matching digests",
            "not_claimed": "kills, crashes, power loss, reaper or containment behaviour, exhaustive \
                            filesystem or process cleanup, and real providers",
        },
        "runs": [fresh, resumed],
        "manifest": manifest,
    });
    let bytes = serde_json::to_vec(&record).expect("the record serializes");
    let mut stdout = std::io::stdout().lock();
    write_all_to(&mut stdout, container_acceptance_frame(&bytes).as_bytes())
        .expect("the record reaches stdout");
    flush_writer(&mut stdout).expect("the record is flushed");
}
