#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::collections::BTreeSet;

use super::*;

#[test]
fn the_resolved_container_policy_is_the_record_inv23_describes() {
    let (runtime, _trace) = ready_runtime();
    let policy = resolve_container(&runtime, &selection(), &MountContext::unbound())
        .expect("a ready runtime resolves");

    assert_eq!(policy.kind, RunnerKind::Container);
    assert_eq!(policy.policy, RunnerContract::ContainerV1);
    let image = policy.image.as_ref().expect("a container records an image");
    assert_eq!(
        image.reference, REFERENCE,
        "the reference is the operator's, from `[runner] image`"
    );
    assert_eq!(
        image.id, IMAGE_ID,
        "the id is the runtime's immutable answer"
    );
    assert_eq!(
        image.digest.as_deref(),
        Some(MANIFEST),
        "the manifest digest, because this runtime reported one"
    );
    assert_eq!(
        policy.credential_volumes.as_ref(),
        Some(&volumes()),
        "the per-agent credential volume names, verbatim"
    );
    policy
        .completeness()
        .expect("PR3 accepts the record PR6 resolves");
}

#[test]
fn the_recorded_reference_is_the_operators_and_never_the_runtimes() {
    let (runtime, _trace) = ready_runtime();
    runtime.tag("mirror.example/upstroke:latest", IMAGE_ID);
    runtime.tag("aaa-sorts-first/upstroke:1", IMAGE_ID);

    let inspection = runtime
        .image_by_reference(REFERENCE)
        .expect("inspects")
        .expect("present");
    assert_eq!(
        inspection.references.len(),
        3,
        "the fixture does not offer the resolver a choice: {:?}",
        inspection.references
    );
    assert_ne!(
        inspection.references.first().map(String::as_str),
        Some(REFERENCE),
        "the configured reference sorts first, so `references[0]` would accidentally be right"
    );

    let policy =
        resolve_container(&runtime, &selection(), &MountContext::unbound()).expect("resolves");
    assert_eq!(
        policy.image.expect("image").reference,
        REFERENCE,
        "the record took a reference from the runtime's answer"
    );
}

#[test]
fn resolution_issues_only_read_only_operations_in_the_scopes_order() {
    let (runtime, trace) = ready_runtime();
    resolve_container(&runtime, &selection(), &MountContext::unbound()).expect("resolves");

    assert_eq!(
        trace.ops(),
        vec![
            RuntimeOp::Probe,
            RuntimeOp::InspectImageByReference,
            RuntimeOp::InspectVolume,
            RuntimeOp::InspectVolume,
        ],
        "the inspection sequence moved: {:?}",
        trace.rendered()
    );
    assert!(
        trace.ops().iter().all(|op| !op.is_effect()),
        "resolution reached an effectful operation: {:?}",
        trace.rendered()
    );
    let asked: Vec<String> = trace
        .rendered()
        .into_iter()
        .filter(|entry| entry.starts_with("rt:inspect-volume:"))
        .collect();
    assert_eq!(
        asked,
        vec![
            format!("rt:inspect-volume:{CLAUDE_VOLUME}"),
            format!("rt:inspect-volume:{CODEX_VOLUME}"),
        ]
    );
}

#[test]
fn a_runtime_reporting_no_digest_and_one_reporting_an_empty_string_both_resolve_to_none() {
    for (label, reported) in [("absent", None), ("empty string", Some(""))] {
        let trace = ContainerTrace::recording();
        let runtime = FakeRuntime::new(trace);
        runtime.add_image(IMAGE_ID, reported);
        runtime.tag(REFERENCE, IMAGE_ID);
        runtime.add_volume(CLAUDE_VOLUME);
        runtime.add_volume(CODEX_VOLUME);

        let policy =
            resolve_container(&runtime, &selection(), &MountContext::unbound()).expect("resolves");
        assert_eq!(
            policy.image.as_ref().expect("image").digest,
            None,
            "`{label}`: a runtime that reported no usable manifest digest still put one in the \
             record"
        );
        policy
            .completeness()
            .expect("a container without a digest is a complete record");
    }

    let mut absent = recorded();
    let mut empty = recorded();
    absent.image.as_mut().expect("image").digest = None;
    empty.image.as_mut().expect("image").digest = Some(String::new());
    assert_ne!(absent, empty, "the two fixtures are the same value");
    assert_ne!(
        canonical_bytes(&absent),
        canonical_bytes(&empty),
        "`digest: None` and `digest: Some(\"\")` canonicalize alike"
    );
    assert_ne!(
        runner_policy_sha256(&absent),
        runner_policy_sha256(&empty),
        "and the digest INV-23 compares exactly does not separate them either"
    );
}

#[test]
fn resolution_refuses_each_of_its_faults_before_any_lock_or_effect() {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Fault {
        None,
        RuntimeUnreachable,
        RuntimeFails,
        ReferenceAbsent,
        ImageUnidentified,
        VolumeAbsent,
    }

    const FAULTS: &[Fault] = &[
        Fault::None,
        Fault::RuntimeUnreachable,
        Fault::RuntimeFails,
        Fault::ReferenceAbsent,
        Fault::ImageUnidentified,
        Fault::VolumeAbsent,
    ];

    let mut refusals = BTreeSet::new();
    for fault in FAULTS {
        let (runtime, trace) = ready_runtime();
        match fault {
            Fault::None => {}
            Fault::RuntimeUnreachable => runtime.set_unreachable(RuntimeOp::Probe),
            Fault::RuntimeFails => runtime.set_failing(RuntimeOp::InspectImageByReference),
            Fault::ReferenceAbsent => runtime.tag(REFERENCE, "sha256:not-a-real-id"),
            Fault::ImageUnidentified => {
                runtime.add_image("", None);
                runtime.tag(REFERENCE, "");
            }
            Fault::VolumeAbsent => runtime.remove_volume(CODEX_VOLUME),
        }

        let outcome = resolve_container(&runtime, &selection(), &MountContext::unbound());

        assert!(
            trace.ops().iter().all(|op| !op.is_effect()),
            "{fault:?}: resolution reached an effectful operation: {:?}",
            trace.rendered()
        );

        match (fault, outcome) {
            (Fault::None, Ok(policy)) => {
                assert_eq!(policy.image.expect("image").id, IMAGE_ID);
            }
            (Fault::RuntimeUnreachable, Err(refusal)) => {
                assert_eq!(
                    refusal,
                    InspectionRefusal::RuntimeUnavailable {
                        operation: RuntimeOp::Probe,
                        detail: "the fake runtime is armed unreachable for this operation"
                            .to_owned(),
                    }
                );
                assert!(refusal.is_runtime_unavailable());
                assert_eq!(trace.ops(), vec![RuntimeOp::Probe]);
                refusals.insert("runtime unreachable");
            }
            (Fault::RuntimeFails, Err(refusal)) => {
                assert_eq!(
                    refusal.to_string(),
                    "the container runtime refused `inspect-image-by-reference` (the fake \
                     runtime is armed failing for this operation)"
                );
                assert!(
                    refusal.is_runtime_unavailable(),
                    "a runtime that answered with a failure is still a runtime that could not \
                     establish the runner"
                );
                refusals.insert("runtime failed");
            }
            (Fault::ReferenceAbsent, Err(refusal)) => {
                assert_eq!(
                    refusal,
                    InspectionRefusal::ImageReferenceAbsent {
                        reference: REFERENCE.to_owned(),
                    }
                );
                assert!(
                    refusal.to_string().contains("nothing is pulled implicitly"),
                    "the refusal does not say why it is not a fetch: {refusal}"
                );
                assert!(!trace.ops().contains(&RuntimeOp::InspectVolume));
                refusals.insert("reference absent");
            }
            (Fault::ImageUnidentified, Err(refusal)) => {
                assert_eq!(
                    refusal,
                    InspectionRefusal::ImageNotIdentified {
                        reference: REFERENCE.to_owned(),
                    }
                );
                refusals.insert("image unidentified");
            }
            (Fault::VolumeAbsent, Err(refusal)) => {
                assert_eq!(
                    refusal,
                    InspectionRefusal::CredentialVolumeAbsent {
                        agent: "codex".to_owned(),
                        volume: CODEX_VOLUME.to_owned(),
                    },
                    "the refusal must name the agent, not just the volume"
                );
                assert_eq!(
                    trace
                        .rendered()
                        .iter()
                        .filter(|entry| entry.starts_with("rt:inspect-volume:"))
                        .count(),
                    2
                );
                refusals.insert("volume absent");
            }
            (fault, outcome) => panic!("{fault:?} produced {outcome:?}"),
        }
    }
    assert_eq!(
        refusals.len(),
        5,
        "five distinct refusals were driven: {refusals:?}"
    );
}

#[test]
fn the_pre_lock_sequence_reaches_no_lock_no_marker_and_no_probe_when_resolution_refuses() {
    for (label, ready) in [("ready", true), ("no image", false)] {
        let log = SharedLog::default();
        let (fake, _trace) = ready_runtime();
        if !ready {
            fake.tag(REFERENCE, "sha256:not-a-real-id");
        }
        let runtime = LoggingRuntime {
            inner: fake,
            log: log.clone(),
        };

        let resolved = resolve_container(&runtime, &selection(), &MountContext::unbound());
        if resolved.is_ok() {
            log.push("lock:worktree");
            log.push("effect:public-dir");
            log.push("effect:marker");
            log.push("spawn:probe");
        }

        let entries = log.entries();
        let inspections = entries
            .iter()
            .filter(|entry| entry.starts_with("rt:"))
            .count();
        assert_eq!(
            inspections,
            if ready { 4 } else { 2 },
            "{label}: {entries:?}"
        );

        let after: Vec<&String> = entries
            .iter()
            .filter(|entry| !entry.starts_with("rt:"))
            .collect();
        if ready {
            assert_eq!(
                after,
                vec![
                    "lock:worktree",
                    "effect:public-dir",
                    "effect:marker",
                    "spawn:probe"
                ],
                "{label}: {entries:?}"
            );
            let first_after = entries
                .iter()
                .position(|entry| !entry.starts_with("rt:"))
                .expect("the driver ran");
            assert_eq!(
                first_after, inspections,
                "{label}: an inspection happened after the lock: {entries:?}"
            );
        } else {
            assert!(
                after.is_empty(),
                "{label}: a refused resolution still reached {after:?}"
            );
        }
    }
}

#[test]
fn resolution_and_rebuild_ask_different_questions_of_the_runtime() {
    for reference_present in [true, false] {
        for id_present in [true, false] {
            let trace = ContainerTrace::recording();
            let runtime = FakeRuntime::new(trace);
            runtime.add_volume(CLAUDE_VOLUME);
            runtime.add_volume(CODEX_VOLUME);
            if id_present {
                runtime.add_image(IMAGE_ID, Some(MANIFEST));
            }
            if reference_present {
                let target = if id_present { IMAGE_ID } else { OTHER_ID };
                runtime.add_image(target, Some(MANIFEST));
                runtime.tag(REFERENCE, target);
            }

            let cell = format!("reference={reference_present} id={id_present}");
            let resolved = resolve_container(&runtime, &selection(), &MountContext::unbound());
            let mut warnings = Vec::new();
            let rebuilt = rebuild_by_inspection(&runtime, &recorded(), &selection(), &mut warnings);

            assert_eq!(
                resolved.is_ok(),
                reference_present,
                "{cell}: resolution's answer does not track the reference"
            );
            assert_eq!(
                rebuilt.is_ok(),
                id_present,
                "{cell}: the rebuild's answer does not track the recorded id"
            );
            if !reference_present {
                assert_eq!(
                    resolved.expect_err("an absent image reference refuses inspection"),
                    InspectionRefusal::ImageReferenceAbsent {
                        reference: REFERENCE.to_owned()
                    }
                );
            }
            if !id_present {
                assert_eq!(
                    rebuilt.expect_err("an absent image id refuses inspection"),
                    InspectionRefusal::ImageIdAbsent {
                        id: IMAGE_ID.to_owned()
                    }
                );
            }
        }
    }
}

#[test]
fn the_resolved_records_digest_moves_with_the_id_the_runtime_reported() {
    let mut digests = BTreeSet::new();
    let mut ids = BTreeSet::new();
    for id in [IMAGE_ID, OTHER_ID] {
        let trace = ContainerTrace::recording();
        let runtime = FakeRuntime::new(trace);
        runtime.add_image(id, Some(MANIFEST));
        runtime.tag(REFERENCE, id);
        runtime.add_volume(CLAUDE_VOLUME);
        runtime.add_volume(CODEX_VOLUME);
        let policy =
            resolve_container(&runtime, &selection(), &MountContext::unbound()).expect("resolves");
        ids.insert(policy.image.as_ref().expect("image").id.clone());
        digests.insert(runner_policy_sha256(&policy));
    }
    assert_eq!(ids.len(), 2, "the fixture did not vary the id at all");
    assert_eq!(
        digests.len(),
        2,
        "two runners executing different images carry one runner_policy_sha256"
    );
}

#[test]
fn the_only_volume_operation_the_seam_has_is_a_read_only_presence_question() {
    let volume_ops: Vec<RuntimeOp> = RuntimeOp::ALL
        .iter()
        .copied()
        .filter(|op| op.name().contains("volume"))
        .collect();
    assert_eq!(
        volume_ops,
        vec![RuntimeOp::InspectVolume],
        "the seam grew a volume operation, so a run can now create or prune R20"
    );
    assert!(!RuntimeOp::InspectVolume.is_effect());

    let (runtime, trace) = ready_runtime();
    resolve_container(&runtime, &selection(), &MountContext::unbound()).expect("resolves");
    let mut warnings = Vec::new();
    rebuild_by_inspection(&runtime, &recorded(), &selection(), &mut warnings).expect("rebuilds");
    assert_eq!(
        trace
            .ops()
            .iter()
            .filter(|op| op.name().contains("volume"))
            .count(),
        4,
        "two volumes, twice"
    );
    assert!(trace.ops().iter().all(|op| !op.is_effect()));
    assert!(runtime.volume_present(CLAUDE_VOLUME).expect("inspects"));
    assert!(runtime.volume_present(CODEX_VOLUME).expect("inspects"));
}

#[test]
fn resolution_refuses_a_selection_that_does_not_ask_for_a_container() {
    let (runtime, trace) = ready_runtime();
    let host = RunnerSelection::host_default();
    assert_eq!(
        resolve_container(&runtime, &host, &MountContext::unbound())
            .expect_err("a host selection is not a container selection"),
        InspectionRefusal::NotAContainerSelection {
            kind: RunnerKind::Host
        }
    );
    let mut imageless = selection();
    imageless.image = None;
    assert_eq!(
        resolve_container(&runtime, &imageless, &MountContext::unbound())
            .expect_err("a selection without an image refuses"),
        InspectionRefusal::SelectionWithoutImage
    );
    assert!(
        trace.ops().is_empty(),
        "a selection guard asked the runtime something: {:?}",
        trace.rendered()
    );
}
