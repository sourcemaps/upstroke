#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::collections::BTreeSet;
use std::path::PathBuf;

use super::*;
use crate::config::RunnerMount;

#[cfg(any(unix, windows))]
#[test]
fn every_target_a_fresh_run_refuses_is_refused_in_a_recorded_policy_before_the_runtime_is_asked() {
    let world = mount_world("recorded-targets");
    let context = world.context();
    let today = mounted_selection(vec![configured(&world.shared, "/data", true)]);
    let (runtime, _trace) = ready_runtime();
    let record =
        resolve_container(&runtime, &today, &context).expect("the record a fresh run makes");
    let Some(template) = record.mounts.first() else {
        panic!("the fresh record carries its mount: {record:?}");
    };
    assert_eq!(
        recheck_recorded_mounts(&record),
        Ok(()),
        "the control: the record a fresh run made is rechecked clean"
    );

    let mut cells: Vec<Vec<&str>> = REFUSED_TARGETS
        .iter()
        .map(|(target, _)| vec![*target])
        .collect();
    for (_, first, second) in NESTED_TARGETS {
        let mut pair = vec![first, second];
        pair.sort_unstable();
        cells.push(pair);
    }
    cells.extend(
        fixtures::REFUSED_RECORDED_TARGETS
            .iter()
            .map(|(targets, _)| targets.to_vec()),
    );
    let mut self_consistent = 0_usize;
    for targets in &cells {
        let (fresh_runtime, _) = ready_runtime();
        let fresh = resolve_container(
            &fresh_runtime,
            &mounted_selection(
                targets
                    .iter()
                    .map(|target| configured(&world.shared, target, true))
                    .collect(),
            ),
            &context,
        );
        let Err(InspectionRefusal::MountRefused { reason, .. }) = fresh else {
            panic!("a fresh run refuses {targets:?}, and it answered {fresh:?}");
        };
        let Some(offending) = targets.last() else {
            panic!("a cell names a target");
        };
        let expected = InspectionRefusal::RecordedTargetRefused {
            mount: mount_label(&template.source, offending),
            reason,
        };
        let planted = fixtures::with_recorded_targets(&record, targets);
        assert_eq!(
            recheck_recorded_mounts(&planted),
            Err(expected.clone()),
            "{targets:?}: a recorded policy is refused by the rule a fresh run applies, with the \
             reason it gives"
        );

        let (rebuild_runtime, trace) = ready_runtime();
        let mut warnings = Vec::new();
        let rebuilt = rebuild_by_inspection(&rebuild_runtime, &planted, &today, &mut warnings);
        if planted.completeness() == Ok(()) {
            self_consistent += 1;
            assert_eq!(
                rebuilt,
                Err(expected),
                "{targets:?}: a self-consistent record is refused by the target rule"
            );
        } else {
            assert_eq!(
                rebuilt,
                Err(InspectionRefusal::RecordIncomplete(
                    RunnerRecordDefect::MountRecordMalformed
                )),
                "{targets:?}: a record its own shape refuses is refused as malformed"
            );
        }
        assert!(
            trace.ops().is_empty(),
            "{targets:?}: the runtime was asked before the record was refused: {:?}",
            trace.rendered()
        );
        assert!(
            warnings.is_empty(),
            "{targets:?}: a refusal warned {warnings:?}"
        );
    }
    assert_eq!(
        cells.len(),
        REFUSED_TARGETS.len() + NESTED_TARGETS.len() + fixtures::REFUSED_RECORDED_TARGETS.len()
    );
    assert_eq!(
        self_consistent,
        cells.len() - 4,
        "every cell but the non-absolute, empty and space-led targets and the repeated pair is \
         a self-consistent record, which only the target rule refuses"
    );
}

#[test]
fn the_rebuild_returns_the_recorded_runner_exactly_however_the_config_differs() {
    let mut moved_reference = selection();
    moved_reference.image = Some("someone/else:9".to_owned());
    let mut fewer_volumes = selection();
    fewer_volumes.credential_volumes.remove("codex");
    let mut host_now = RunnerSelection::host_default();
    host_now.from_config = true;

    let mut unavailable_mount = selection();
    unavailable_mount.mounts = vec![RunnerMount {
        source: PathBuf::from("/nonexistent/upstroke-resolve-test/mount"),
        target: "/data".to_owned(),
        read_only: true,
    }];
    let configs = [
        ("identical", selection()),
        ("moved reference", moved_reference),
        ("fewer volumes", fewer_volumes),
        ("host now", host_now),
        ("absent section", RunnerSelection::host_default()),
        (
            "a newly configured mount that does not exist",
            unavailable_mount,
        ),
    ];
    for (label, today) in configs {
        let (runtime, _trace) = ready_runtime();
        let mut warnings = Vec::new();
        let rebuilt = rebuild_by_inspection(&runtime, &recorded(), &today, &mut warnings)
            .expect("a ready runtime rebuilds");
        assert_eq!(
            rebuilt,
            recorded(),
            "`{label}`: today's config reached the rebuilt runner"
        );
        assert_eq!(
            runner_policy_sha256(&rebuilt),
            runner_policy_sha256(&recorded()),
            "`{label}`: the rebuilt runner carries a different runner_policy_sha256, so \
             run_resumed(4).runner would be a FoldError"
        );
    }
}

#[test]
fn a_config_that_differs_warns_naming_the_field_that_moved() {
    let mut host_now = RunnerSelection::host_default();
    host_now.from_config = true;
    let mut moved_reference = selection();
    moved_reference.image = Some("someone/else:9".to_owned());
    let mut renamed_volume = selection();
    renamed_volume
        .credential_volumes
        .insert("codex".to_owned(), "another-volume".to_owned());
    let mut extra_volume = selection();
    extra_volume
        .credential_volumes
        .insert("copilot".to_owned(), "creds-copilot".to_owned());
    let mut reference_and_volumes = selection();
    reference_and_volumes.image = Some("someone/else:9".to_owned());
    reference_and_volumes.credential_volumes.remove("codex");
    let mut only_reference = selection();
    only_reference.image = Some("someone/else:9".to_owned());
    let mut only_volumes = selection();
    only_volumes.credential_volumes.remove("codex");
    let mut mounted = selection();
    mounted.mounts = vec![RunnerMount {
        source: PathBuf::from("/opt/toolchain"),
        target: "/opt/toolchain".to_owned(),
        read_only: false,
    }];
    assert_eq!(
        configured_difference(&recorded(), &only_reference),
        Some(RunnerField::ImageReference)
    );
    assert_eq!(
        configured_difference(&recorded(), &only_volumes),
        Some(RunnerField::CredentialVolumes)
    );

    let cases: Vec<(&str, RunnerSelection, Option<RunnerField>)> = vec![
        ("identical", selection(), None),
        ("kind", host_now, Some(RunnerField::Kind)),
        (
            "image reference",
            moved_reference,
            Some(RunnerField::ImageReference),
        ),
        (
            "renamed volume",
            renamed_volume,
            Some(RunnerField::CredentialVolumes),
        ),
        (
            "extra volume",
            extra_volume,
            Some(RunnerField::CredentialVolumes),
        ),
        (
            "reference and volumes together",
            reference_and_volumes,
            Some(RunnerField::ImageReference),
        ),
        (
            "a mount configured today",
            mounted,
            Some(RunnerField::Mounts),
        ),
    ];

    let mut named = BTreeSet::new();
    for (label, today, expected) in cases {
        assert_eq!(
            configured_difference(&recorded(), &today),
            expected,
            "`{label}`: the wrong field was named"
        );
        let (runtime, _trace) = ready_runtime();
        let mut warnings = Vec::new();
        rebuild_by_inspection(&runtime, &recorded(), &today, &mut warnings).expect("rebuilds");
        match expected {
            None => assert!(
                warnings.is_empty(),
                "`{label}`: an identical config warned: {warnings:?}"
            ),
            Some(field) => {
                let warning = warnings
                    .iter()
                    .find(|warning| warning.contains("differs from the runner this run recorded"))
                    .unwrap_or_else(|| panic!("`{label}`: no difference warning in {warnings:?}"));
                assert!(
                    warning.contains(&field.to_string()),
                    "`{label}`: the warning does not name `{field}`: {warning}"
                );
                assert!(
                    warning.contains("is ignored"),
                    "`{label}`: the warning does not say the config was ignored: {warning}"
                );
                named.insert(field.to_string());
            }
        }
    }

    assert_eq!(
        named,
        [
            RunnerField::Kind,
            RunnerField::ImageReference,
            RunnerField::CredentialVolumes,
            RunnerField::Mounts,
        ]
        .into_iter()
        .map(|field| field.to_string())
        .collect::<BTreeSet<_>>(),
        "the set of fields a config difference can name has moved"
    );
    for unreachable in [
        RunnerField::Policy,
        RunnerField::ImagePresence,
        RunnerField::ImageId,
        RunnerField::ImageDigest,
    ] {
        assert!(
            !named.contains(&unreachable.to_string()),
            "`{unreachable}` is not a field `upstroke.toml` can move"
        );
    }
}

#[test]
fn an_absent_runner_section_warns_only_when_the_record_is_not_the_default() {
    let mut present_host = RunnerSelection::host_default();
    present_host.from_config = true;
    let absent = RunnerSelection::host_default();
    assert_eq!(
        RunnerSelection {
            from_config: absent.from_config,
            ..present_host.clone()
        },
        absent,
        "the two selections differ by more than `from_config`"
    );

    let host_record = RunnerPolicy {
        kind: RunnerKind::Host,
        policy: RunnerContract::HostV1,
        image: None,
        credential_volumes: None,
        mounts: Vec::new(),
    };

    let cells: Vec<(&str, RunnerPolicy, RunnerSelection, Option<RunnerField>)> = vec![
        (
            "absent section, host record",
            host_record.clone(),
            absent.clone(),
            None,
        ),
        (
            "present host section, host record",
            host_record.clone(),
            present_host.clone(),
            None,
        ),
        (
            "absent section, container record",
            recorded(),
            absent,
            Some(RunnerField::Kind),
        ),
        (
            "present host section, container record",
            recorded(),
            present_host,
            Some(RunnerField::Kind),
        ),
        (
            "present container section, container record",
            recorded(),
            selection(),
            None,
        ),
    ];

    for (label, record, today, expected) in cells {
        assert_eq!(
            configured_difference(&record, &today),
            expected,
            "`{label}`: the wrong field was named"
        );
        let (runtime, _trace) = ready_runtime();
        let mut warnings = Vec::new();
        if record.kind == RunnerKind::Container {
            rebuild_by_inspection(&runtime, &record, &today, &mut warnings).expect("rebuilds");
        }
        let differed = warnings
            .iter()
            .any(|warning| warning.contains("differs from the runner this run recorded"));
        assert_eq!(
            differed,
            expected.is_some() && record.kind == RunnerKind::Container,
            "`{label}`: {warnings:?}"
        );
    }
}

#[test]
fn a_moved_or_vanished_reference_warns_and_the_rebuild_keeps_the_recorded_id() {
    for (label, retag, expect) in [
        ("unchanged", Some(IMAGE_ID), None),
        ("moved", Some(OTHER_ID), Some("now names image")),
        ("vanished", None, Some("no longer resolves")),
    ] {
        let (runtime, trace) = ready_runtime();
        runtime.add_image(OTHER_ID, Some(MANIFEST));
        match retag {
            Some(target) => runtime.move_tag(REFERENCE, target),
            None => runtime.move_tag(REFERENCE, "sha256:nothing-here"),
        }

        let mut warnings = Vec::new();
        let rebuilt = rebuild_by_inspection(&runtime, &recorded(), &selection(), &mut warnings)
            .expect("the recorded id is still present, so the rebuild succeeds");
        assert_eq!(
            rebuilt.image.as_ref().expect("image").id,
            IMAGE_ID,
            "`{label}`: the rebuild took the runtime's current answer instead of the record"
        );
        match expect {
            None => assert!(warnings.is_empty(), "`{label}`: {warnings:?}"),
            Some(needle) => {
                assert_eq!(warnings.len(), 1, "`{label}`: {warnings:?}");
                assert!(
                    warnings[0].contains(needle) && warnings[0].contains(IMAGE_ID),
                    "`{label}`: the warning does not name the recorded id: {}",
                    warnings[0]
                );
            }
        }
        assert!(
            trace.ops().iter().all(|op| !op.is_effect()),
            "`{label}`: the rebuild reached an effectful operation"
        );
    }
}

#[test]
fn the_rebuild_refuses_each_of_its_faults_before_any_spawn() {
    let today = RunnerSelection {
        image: Some("someone/else:9".to_owned()),
        ..selection()
    };
    assert_eq!(
        configured_difference(&recorded(), &today),
        Some(RunnerField::ImageReference),
        "the fixture config does not differ, so `warnings.is_empty()` below is vacuous"
    );
    #[derive(Debug, Clone, Copy)]
    enum Fault {
        None,
        RuntimeUnavailable,
        RecordedIdAbsent,
        VolumeAbsent,
    }
    const FAULTS: &[Fault] = &[
        Fault::None,
        Fault::RuntimeUnavailable,
        Fault::RecordedIdAbsent,
        Fault::VolumeAbsent,
    ];

    let mut refusals = BTreeSet::new();
    for fault in FAULTS {
        let (runtime, trace) = ready_runtime();
        match fault {
            Fault::None => {}
            Fault::RuntimeUnavailable => runtime.set_all_unreachable(),
            Fault::RecordedIdAbsent => {
                runtime.add_image(OTHER_ID, Some(MANIFEST));
                runtime.move_tag(REFERENCE, OTHER_ID);
                let trace2 = ContainerTrace::recording();
                let replacement = FakeRuntime::new(trace2);
                replacement.add_image(OTHER_ID, Some(MANIFEST));
                replacement.tag(REFERENCE, OTHER_ID);
                replacement.add_volume(CLAUDE_VOLUME);
                replacement.add_volume(CODEX_VOLUME);
                let preflight = RecordingPreflight::accepting(ContainerTrace::off());
                let mut warnings = Vec::new();
                let outcome = rebuild_from_record(
                    &replacement,
                    &recorded(),
                    &today,
                    &preflight,
                    &mut warnings,
                );
                let refusal = outcome.expect_err("the recorded id is absent");
                assert!(refusal.before_any_spawn());
                assert_eq!(preflight.spawns(), 0);
                assert!(
                    warnings.is_empty(),
                    "a refused rebuild warned: {warnings:?}"
                );
                assert!(matches!(
                    refusal,
                    RebuildRefusal::Inspection(InspectionRefusal::ImageIdAbsent { .. })
                ));
                refusals.insert("recorded id absent");
                continue;
            }
            Fault::VolumeAbsent => runtime.remove_volume(CLAUDE_VOLUME),
        }

        let preflight = RecordingPreflight::accepting(trace.clone());
        let mut warnings = Vec::new();
        let outcome = rebuild_from_record(&runtime, &recorded(), &today, &preflight, &mut warnings);

        match (fault, outcome) {
            (Fault::None, Ok(rebuilt)) => {
                assert_eq!(rebuilt, recorded());
                assert_eq!(preflight.spawns(), 1, "the control never spawned");
                assert!(
                    warnings.iter().any(
                        |warning| warning.contains("differs from the runner this run recorded")
                    ),
                    "the differing config did not warn on the successful cell, so the empty \
                     warning lists on the refused cells prove nothing: {warnings:?}"
                );
            }
            (Fault::None, Err(error)) => panic!("the control refused: {error}"),
            (fault, Ok(_)) => panic!("{fault:?} did not refuse"),
            (fault, Err(refusal)) => {
                assert!(
                    refusal.before_any_spawn(),
                    "{fault:?} classified itself as a probe-observed refusal"
                );
                assert_eq!(
                    preflight.spawns(),
                    0,
                    "{fault:?} spawned before refusing: {:?}",
                    trace.rendered()
                );
                assert!(
                    warnings.is_empty(),
                    "{fault:?}: a refused rebuild warned: {warnings:?}"
                );
                match (fault, &refusal) {
                    (
                        Fault::RuntimeUnavailable,
                        RebuildRefusal::Inspection(InspectionRefusal::RuntimeUnavailable {
                            operation,
                            ..
                        }),
                    ) => {
                        assert_eq!(*operation, RuntimeOp::Probe);
                        refusals.insert("runtime unavailable");
                    }
                    (
                        Fault::VolumeAbsent,
                        RebuildRefusal::Inspection(InspectionRefusal::CredentialVolumeAbsent {
                            agent,
                            volume,
                        }),
                    ) => {
                        assert_eq!(agent, "claude-code");
                        assert_eq!(volume, CLAUDE_VOLUME);
                        refusals.insert("volume absent");
                    }
                    (fault, refusal) => panic!("{fault:?} produced {refusal}"),
                }
            }
        }
    }
    assert_eq!(refusals.len(), 3, "three distinct refusals: {refusals:?}");
}

#[test]
fn a_failing_preflight_probe_refuses_after_every_inspection_and_only_a_spawn_observes_it() {
    for (label, message) in [
        (
            "shell",
            "pre-flight: the recorded shell `sh` exited 127 inside the recorded image",
        ),
        (
            "agent CLI",
            "pre-flight: `claude` is not on PATH inside the recorded image",
        ),
    ] {
        let (runtime, trace) = ready_runtime();
        let preflight = RecordingPreflight::refusing(trace.clone(), message);
        let mut warnings = Vec::new();
        let refusal = rebuild_from_record(
            &runtime,
            &recorded(),
            &selection(),
            &preflight,
            &mut warnings,
        )
        .expect_err("a probe that fails inside the image refuses");

        assert!(
            !refusal.before_any_spawn(),
            "`{label}`: a probe-observed refusal claimed it happened before any spawn"
        );
        assert!(matches!(refusal, RebuildRefusal::Preflight(_)));
        assert!(refusal.to_string().contains(message), "{refusal}");

        let calls = preflight.calls();
        assert_eq!(calls.len(), 1, "`{label}`: the probe did not run");
        let (certified, prefix) = &calls[0];
        assert_eq!(
            certified,
            &recorded(),
            "`{label}`: the probe certified something other than the rebuilt record"
        );
        let ops: Vec<&String> = prefix
            .iter()
            .filter(|entry| entry.starts_with("rt:"))
            .collect();
        assert_eq!(
            ops.len(),
            5,
            "`{label}`: the probe ran before the inspections finished: {prefix:?}"
        );
        assert!(
            ops[0].starts_with("rt:probe:")
                && ops[1].starts_with("rt:inspect-image-by-id:")
                && ops[2].starts_with("rt:inspect-volume:")
                && ops[3].starts_with("rt:inspect-volume:")
                && ops[4].starts_with("rt:inspect-image-by-reference:"),
            "`{label}`: the inspection prefix is not the rebuild's: {ops:?}"
        );
        assert!(trace.ops().iter().all(|op| !op.is_effect()));
    }
}

#[test]
fn the_rebuild_refuses_an_incomplete_record_before_asking_the_runtime_anything() {
    let mut without_volumes = recorded();
    without_volumes.credential_volumes = None;
    let (runtime, trace) = ready_runtime();
    let mut warnings = Vec::new();
    assert_eq!(
        rebuild_by_inspection(&runtime, &without_volumes, &selection(), &mut warnings)
            .expect_err("a container record without credential volumes is incomplete"),
        InspectionRefusal::RecordIncomplete(RunnerRecordDefect::ContainerWithoutCredentialVolumes)
    );
    let host = crate::runner::policy::host_policy();
    assert_eq!(
        rebuild_by_inspection(&runtime, &host, &selection(), &mut warnings)
            .expect_err("a host record cannot be rebuilt as a container"),
        InspectionRefusal::NotAContainerSelection {
            kind: RunnerKind::Host
        }
    );
    assert!(
        trace.ops().is_empty(),
        "a record guard asked the runtime something: {:?}",
        trace.rendered()
    );
}
