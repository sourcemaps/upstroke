use super::*;

#[test]
fn a_credential_volume_name_is_compared_byte_for_byte_at_a_fixed_key() {
    let base = "upstroke-creds-Zeta";
    let movers: [(&str, String); 6] = [
        ("ASCII case only", base.to_ascii_lowercase()),
        ("trailing whitespace only", format!("{base}  ")),
        ("leading whitespace only", format!("  {base}")),
        ("one interior byte", base.replacen("creds", "cred5", 1)),
        ("a multi-byte character", base.replacen('Z', "Ü", 1)),
        ("length alone", format!("{base}{base}")),
    ];
    for (name, moved) in movers {
        assert_ne!(moved, base, "the {name} mover did not move anything");
        let mut other = container_runner();
        other.credential_volumes = Some(volumes(&[
            ("zeta-agent", moved.as_str()),
            ("alpha-agent", "upstroke-creds-ALPHA  "),
        ]));
        assert_eq!(
            container_runner().difference(&other),
            Some(RunnerField::CredentialVolumes),
            "a volume name differing by {name} was accepted"
        );
        assert_eq!(
            other.difference(&container_runner()),
            Some(RunnerField::CredentialVolumes)
        );
    }
}

fn windows_identity(
    kind: MountSourceKind,
    volume_serial: u64,
    file_id: &str,
) -> MountSourceIdentity {
    MountSourceIdentity::Windows {
        kind,
        volume_serial,
        file_id: file_id.to_owned(),
    }
}

const FILE_ID: &str = "00112233445566778899aabbccddeeff";

const OTHER_FILE_ID: &str = "ffeeddccbbaa99887766554433221100";

fn windows_mounted_runner() -> RunnerPolicy {
    let mut policy = container_runner();
    policy.mounts = vec![
        recorded_mount(
            r"C:\Users\Operator\Shared Cache\Ünicode",
            "/cache",
            true,
            windows_identity(MountSourceKind::Directory, 0x1234_5678_9abc_def0, FILE_ID),
        ),
        recorded_mount(
            r"D:\tools\cc.exe",
            "/opt/cc",
            false,
            windows_identity(MountSourceKind::File, u64::MAX, OTHER_FILE_ID),
        ),
    ];
    policy
}

#[test]
fn a_mount_list_round_trips_with_every_field_and_refuses_anything_else() {
    let unix = mounted_runner();
    let windows = windows_mounted_runner();
    let unix_value = serde_json::to_value(&unix).expect("serialize");
    let windows_value = serde_json::to_value(&windows).expect("serialize");
    assert_eq!(
        unix_value["mounts"],
        serde_json::json!([
            {
                "source": "/srv/Shared Cache/Ünicode",
                "target": "/cache",
                "read_only": true,
                "source_identity": {
                    "platform": "unix",
                    "kind": "directory",
                    "device": 2049_u64,
                    "inode": 1_311_768_467_294_899_695_u64
                }
            },
            {
                "source": "/opt/toolchain/bin/cc",
                "target": "/opt/cc",
                "read_only": false,
                "source_identity": {
                    "platform": "unix",
                    "kind": "file",
                    "device": u64::MAX,
                    "inode": 7_u64
                }
            }
        ])
    );
    assert_eq!(
        windows_value["mounts"],
        serde_json::json!([
            {
                "source": "C:\\Users\\Operator\\Shared Cache\\Ünicode",
                "target": "/cache",
                "read_only": true,
                "source_identity": {
                    "platform": "windows",
                    "kind": "directory",
                    "volume_serial": 0x1234_5678_9abc_def0_u64,
                    "file_id": FILE_ID
                }
            },
            {
                "source": "D:\\tools\\cc.exe",
                "target": "/opt/cc",
                "read_only": false,
                "source_identity": {
                    "platform": "windows",
                    "kind": "file",
                    "volume_serial": u64::MAX,
                    "file_id": OTHER_FILE_ID
                }
            }
        ])
    );
    for (policy, value) in [(&unix, &unix_value), (&windows, &windows_value)] {
        let read: RunnerPolicy = serde_json::from_value(value.clone()).expect("reads back");
        assert_eq!(&read, policy);
        assert_eq!(read.difference(policy), None);
        assert_eq!(read.completeness(), Ok(()));
    }

    let mut refusals = 0_usize;
    for key in ["source", "target", "read_only", "source_identity"] {
        let mut missing = unix_value.clone();
        missing["mounts"][1]
            .as_object_mut()
            .expect("a mount")
            .remove(key)
            .expect("present");
        assert!(
            serde_json::from_value::<RunnerPolicy>(missing).is_err(),
            "a mount without `{key}` was read"
        );
        refusals += 1;
    }
    for (value, keys) in [
        (&unix_value, ["platform", "kind", "device", "inode"]),
        (
            &windows_value,
            ["platform", "kind", "volume_serial", "file_id"],
        ),
    ] {
        for key in keys {
            let mut missing = value.clone();
            missing["mounts"][0]["source_identity"]
                .as_object_mut()
                .expect("an identity")
                .remove(key)
                .expect("present");
            assert!(
                serde_json::from_value::<RunnerPolicy>(missing).is_err(),
                "an identity without `{key}` was read"
            );
            refusals += 1;
        }
    }
    let wrong: [(&serde_json::Value, &str, serde_json::Value); 13] = [
        (&unix_value, "/mounts/0/future", serde_json::json!(true)),
        (
            &unix_value,
            "/mounts/0/source_identity/future",
            serde_json::json!(1),
        ),
        (
            &unix_value,
            "/mounts/0/source_identity/kind",
            serde_json::json!("symlink"),
        ),
        (
            &unix_value,
            "/mounts/0/source_identity/platform",
            serde_json::json!("macos"),
        ),
        (
            &unix_value,
            "/mounts/0/source_identity/device",
            serde_json::json!(-1),
        ),
        (
            &unix_value,
            "/mounts/0/source_identity/inode",
            serde_json::json!("7"),
        ),
        (
            &unix_value,
            "/mounts/0/source_identity/volume_serial",
            serde_json::json!(1),
        ),
        (
            &unix_value,
            "/mounts/0/read_only",
            serde_json::json!("true"),
        ),
        (&unix_value, "/mounts/0/source", serde_json::Value::Null),
        (
            &unix_value,
            "/mounts",
            serde_json::json!({"/cache": "/srv"}),
        ),
        (
            &windows_value,
            "/mounts/0/source_identity/file_id",
            serde_json::json!(7),
        ),
        (
            &windows_value,
            "/mounts/0/source_identity/volume_serial",
            serde_json::json!("1"),
        ),
        (
            &windows_value,
            "/mounts/0/source_identity/inode",
            serde_json::json!(1),
        ),
    ];
    for (value, pointer, replacement) in wrong {
        let mut moved = value.clone();
        let (parent, leaf) = pointer.rsplit_once('/').expect("a pointer");
        let parent = if parent.is_empty() {
            &mut moved
        } else {
            moved.pointer_mut(parent).expect("the parent exists")
        };
        parent
            .as_object_mut()
            .expect("an object")
            .insert(leaf.to_owned(), replacement);
        assert!(
            serde_json::from_value::<RunnerPolicy>(moved).is_err(),
            "`{pointer}` was read with a value the record does not allow"
        );
        refusals += 1;
    }
    assert_eq!(refusals, 4 + 8 + 13);
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PreMountRunnerPolicy {
    kind: RunnerKind,
    policy: RunnerContract,
    #[serde(deserialize_with = "strict::required")]
    image: Option<ImageIdentity>,
    #[serde(deserialize_with = "strict::required")]
    credential_volumes: Option<BTreeMap<String, String>>,
}

#[test]
fn a_reader_from_before_mounts_refuses_a_mount_list_and_reads_every_record_without_one() {
    for policy in [
        host_runner(),
        container_runner(),
        no_digest_runner(),
        empty_credentials_runner(),
    ] {
        let bytes = serde_json::to_vec(&policy).expect("serialize");
        let earlier: PreMountRunnerPolicy =
            serde_json::from_slice(&bytes).expect("the earlier reader reads it");
        let written = serde_json::to_vec(&earlier).expect("serialize");
        assert_eq!(
            written, bytes,
            "the earlier writer and this one write different bytes for the same record"
        );
        let read: RunnerPolicy =
            serde_json::from_slice(&written).expect("this reader reads the earlier bytes");
        assert_eq!(read, policy);
    }

    let mounted = serde_json::to_vec(&mounted_runner()).expect("serialize");
    let refused = serde_json::from_slice::<PreMountRunnerPolicy>(&mounted)
        .expect_err("the earlier reader cannot honour a mount, so it must not read one");
    assert!(
        refused.to_string().contains("unknown field `mounts`"),
        "refused for another reason: {refused}"
    );

    let plan = sample_plan();
    let mut started = run_started(&plan);
    started.runner = mounted_runner();
    let resumed = RunResumed4 {
        incarnation: IncarnationId("01J8ZQKC3N8PD6QRS1UVWXYZ34".to_owned()),
        runner: mounted_runner(),
        probed_agents: vec!["codex".to_owned()],
        upstroke_version: "0.2.1".to_owned(),
    };
    for body in [
        TopologyEventBody::RunStarted {
            data: Box::new(started),
        },
        TopologyEventBody::RunResumed {
            data: Box::new(resumed),
        },
    ] {
        let kind = body.kind();
        let value = payload_of(&body);
        let event: TopologyEvent =
            serde_json::from_value(value.clone()).expect("this reader reads the event");
        assert_eq!(event.body, body, "{kind}");
        assert!(
            serde_json::from_value::<PreMountRunnerPolicy>(value["data"]["runner"].clone())
                .is_err(),
            "{kind}: the earlier reader read the runner it embeds"
        );
    }
}

#[test]
fn a_mount_list_differs_in_any_field_of_any_mount_and_in_its_length() {
    let unix_movers: [(&str, MoveRunner); 11] = [
        ("a source", |policy| policy.mounts[0].source.push('x')),
        ("a target", |policy| policy.mounts[1].target.push('x')),
        ("read-only", |policy| policy.mounts[0].read_only = false),
        ("read-write", |policy| policy.mounts[1].read_only = true),
        ("an identity's kind", |policy| {
            if let MountSourceIdentity::Unix { kind, .. } = &mut policy.mounts[0].source_identity {
                *kind = MountSourceKind::File;
            }
        }),
        ("an identity's device", |policy| {
            if let MountSourceIdentity::Unix { device, .. } = &mut policy.mounts[1].source_identity
            {
                *device = 0;
            }
        }),
        ("an identity's inode", |policy| {
            if let MountSourceIdentity::Unix { inode, .. } = &mut policy.mounts[0].source_identity {
                *inode += 1;
            }
        }),
        ("an identity's platform", |policy| {
            policy.mounts[0].source_identity =
                windows_identity(MountSourceKind::Directory, 2049, FILE_ID);
        }),
        ("a mount fewer", |policy| {
            policy.mounts.pop();
        }),
        ("a mount more", |policy| {
            policy.mounts.push(recorded_mount(
                "/srv/data",
                "/srv/data",
                true,
                unix_identity(MountSourceKind::Directory, 1, 2),
            ));
        }),
        ("no mounts", |policy| policy.mounts.clear()),
    ];
    let windows_movers: [(&str, MoveRunner); 4] = [
        ("a source's case", |policy| {
            policy.mounts[0].source = policy.mounts[0].source.replace("Operator", "operator");
        }),
        ("an identity's kind", |policy| {
            if let MountSourceIdentity::Windows { kind, .. } = &mut policy.mounts[1].source_identity
            {
                *kind = MountSourceKind::Directory;
            }
        }),
        ("an identity's volume", |policy| {
            if let MountSourceIdentity::Windows { volume_serial, .. } =
                &mut policy.mounts[0].source_identity
            {
                *volume_serial += 1;
            }
        }),
        ("one byte of a file id", |policy| {
            if let MountSourceIdentity::Windows { file_id, .. } =
                &mut policy.mounts[0].source_identity
            {
                file_id.replace_range(30.., "fe");
            }
        }),
    ];
    let mut moved = 0_usize;
    for (fixture, movers) in [
        (mounted_runner as fn() -> RunnerPolicy, &unix_movers[..]),
        (windows_mounted_runner, &windows_movers[..]),
    ] {
        let base = fixture();
        assert_eq!(base.completeness(), Ok(()));
        assert_eq!(base.difference(&fixture()), None);
        for (name, mover) in movers {
            let mut other = fixture();
            mover(&mut other);
            assert_ne!(other, base, "moving {name} left the record equal");
            assert_eq!(
                base.difference(&other),
                Some(RunnerField::Mounts),
                "moving {name} was reported as something else"
            );
            assert_eq!(other.difference(&base), Some(RunnerField::Mounts));
            moved += 1;
        }
    }
    assert_eq!(moved, 15);
    let mut volumes_too = mounted_runner();
    volumes_too.mounts.clear();
    volumes_too.credential_volumes = Some(BTreeMap::new());
    assert_eq!(
        mounted_runner().difference(&volumes_too),
        Some(RunnerField::CredentialVolumes),
        "the mount set is compared after every field that was there before it"
    );
    assert_eq!(RunnerField::Mounts.to_string(), "configured mount set");
}

#[test]
fn a_mount_record_is_complete_only_when_its_paths_and_identity_are_spelled_exactly() {
    let unix = |source: &str, target: &str| {
        recorded_mount(
            source,
            target,
            true,
            unix_identity(MountSourceKind::Directory, 1, 1),
        )
    };
    let windows = |source: &str, file_id: &str| {
        recorded_mount(
            source,
            "/w",
            true,
            windows_identity(MountSourceKind::Directory, 1, file_id),
        )
    };
    let malformed = Err(RunnerRecordDefect::MountRecordMalformed);
    let cells: Vec<(&str, Vec<RecordedMount>, Result<(), RunnerRecordDefect>)> = vec![
        ("none", Vec::new(), Ok(())),
        ("one", vec![unix("/srv/a", "/a")], Ok(())),
        (
            "ordered",
            vec![unix("/srv/b", "/a"), unix("/srv/a", "/b")],
            Ok(()),
        ),
        (
            "unordered",
            vec![unix("/srv/a", "/b"), unix("/srv/b", "/a")],
            malformed,
        ),
        (
            "a repeated target",
            vec![unix("/srv/a", "/a"), unix("/srv/b", "/a")],
            malformed,
        ),
        ("a relative source", vec![unix("srv/a", "/a")], malformed),
        ("a relative target", vec![unix("/srv/a", "a")], malformed),
        ("an empty target", vec![unix("/srv/a", "")], malformed),
        (
            "a drive path under a Unix identity",
            vec![unix(r"C:\srv\a", "/a")],
            malformed,
        ),
        ("a drive path", vec![windows(r"C:\srv\a", FILE_ID)], Ok(())),
        (
            "a lowercase drive",
            vec![windows(r"d:\srv", FILE_ID)],
            Ok(()),
        ),
        (
            "a Unix path under a Windows identity",
            vec![windows("/srv/a", FILE_ID)],
            malformed,
        ),
        (
            "forward slashes",
            vec![windows("C:/srv/a", FILE_ID)],
            malformed,
        ),
        (
            "a mixed separator",
            vec![windows(r"C:\srv/a", FILE_ID)],
            malformed,
        ),
        (
            "a verbatim prefix",
            vec![windows(r"\\?\C:\srv\a", FILE_ID)],
            malformed,
        ),
        (
            "a network share",
            vec![windows(r"\\server\share\a", FILE_ID)],
            malformed,
        ),
        (
            "a drive-relative path",
            vec![windows("C:srv", FILE_ID)],
            malformed,
        ),
        (
            "a relative Windows path",
            vec![windows(r"srv\a", FILE_ID)],
            malformed,
        ),
        (
            "a short file id",
            vec![windows(r"C:\a", &FILE_ID[2..])],
            malformed,
        ),
        (
            "a long file id",
            vec![windows(r"C:\a", &format!("{FILE_ID}00"))],
            malformed,
        ),
        (
            "an uppercase file id",
            vec![windows(r"C:\a", &FILE_ID.to_ascii_uppercase())],
            malformed,
        ),
        (
            "a file id that is not hex",
            vec![windows(r"C:\a", &FILE_ID.replace('0', "g"))],
            malformed,
        ),
    ];
    for (name, mounts, expected) in cells {
        let mut policy = container_runner();
        policy.mounts.clone_from(&mounts);
        assert_eq!(policy.completeness(), expected, "a container with {name}");
        let mut host = host_runner();
        host.mounts = mounts;
        let host_expected = if host.mounts.is_empty() {
            Ok(())
        } else {
            Err(RunnerRecordDefect::HostWithContainerFields)
        };
        assert_eq!(host.completeness(), host_expected, "a host with {name}");
    }
    assert!(
        RunnerRecordDefect::MountRecordMalformed
            .to_string()
            .contains("recorded mount"),
        "the defect does not say what it is about"
    );
}

const FROZEN_VOCABULARY: [(&str, bool); 26] = [
    ("run_started", true),
    ("run_resumed", true),
    ("task_spawned", true),
    ("task_dispatched", true),
    ("attempt_started", true),
    ("attempt_finished", true),
    ("attempt_interrupted", true),
    ("generation_closed", true),
    ("defer_wait_elapsed", true),
    ("candidate_prepared", true),
    ("task_candidate_created", true),
    ("merge_verification_started", true),
    ("merge_verification_unavailable", true),
    ("merge_verification_interrupted", true),
    ("merge_prepared", true),
    ("merge_rejected", true),
    ("task_merged", true),
    ("question_raised", true),
    ("question_answered", true),
    ("budget_exceeded", true),
    ("run_finished", true),
    ("capacity_snapshot", false),
    ("pool_exhausted", false),
    ("design_defect", false),
    ("merge_verification_charged", true),
    ("plan_amended", true),
];

#[test]
fn the_vocabulary_and_its_transaction_class_match_a_test_owned_frozen_table() {
    assert_eq!(
        TOPOLOGY_EVENT_KINDS.len(),
        FROZEN_VOCABULARY.len(),
        "the vocabulary changed size"
    );
    for (index, (tag, transactional)) in FROZEN_VOCABULARY.iter().enumerate() {
        assert_eq!(
            &TOPOLOGY_EVENT_KINDS[index], tag,
            "position {index} of the declared vocabulary"
        );
        let body = &every_kind()[index];
        assert_eq!(&body.kind(), tag, "position {index} reports another tag");
        assert_eq!(
            body.is_transaction(),
            *transactional,
            "{tag} is on the wrong side of the transaction boundary"
        );
    }
    let informational: Vec<&str> = FROZEN_VOCABULARY
        .iter()
        .filter(|(_, transactional)| !transactional)
        .map(|(tag, _)| *tag)
        .collect();
    assert_eq!(
        informational,
        vec!["capacity_snapshot", "pool_exhausted", "design_defect"],
        "the lenient class is exactly these three by name"
    );
    assert_eq!(
        FROZEN_VOCABULARY
            .iter()
            .filter(|(_, transactional)| *transactional)
            .count(),
        TOPOLOGY_TRANSACTION_KINDS
    );
}

#[test]
fn the_run_started_this_module_writes_is_the_header_the_probe_reads() {
    use crate::topology::schema::{
        LogHeader, ReaderSelection, TopologyActivation, max_readable_schema, probe_header,
        select_reader_with,
    };

    let plan = sample_plan();
    let event = TopologyEvent {
        ts: "2026-08-17T03:04:05.678Z".to_owned(),
        body: TopologyEventBody::RunStarted {
            data: Box::new(run_started(&plan)),
        },
    };
    let mut bytes = serde_json::to_vec(&event).expect("serialize");
    bytes.push(b'\n');

    assert_eq!(
        probe_header(&bytes),
        Ok(LogHeader {
            event: "run_started".to_owned(),
            schema: TOPOLOGY_SCHEMA,
        }),
        "the header this module writes is not the header the probe reads"
    );
    assert_eq!(
        select_reader_with(&bytes, max_readable_schema(TopologyActivation::Active)),
        Ok(ReaderSelection::Topology)
    );
    assert!(select_reader_with(&bytes, max_readable_schema(TopologyActivation::Inactive)).is_err());

    let torn = &bytes[..bytes.len() - 1];
    assert!(probe_header(torn).is_err());
}

#[test]
fn the_run_header_records_each_resource_identity_in_its_own_slot() {
    let plan = sample_plan();
    let started = run_started(&plan);
    let identities = [
        started.integration_ref.as_str(),
        started.base_sha.as_str(),
        started.execution_root.as_str(),
        started.private_dir.as_str(),
        started.branch.as_str(),
        started.run_id.as_str(),
    ];
    let mut distinct: Vec<&str> = identities.to_vec();
    distinct.sort_unstable();
    distinct.dedup();
    assert_eq!(
        distinct.len(),
        identities.len(),
        "two resource identities share a value, so a projection that read \
         the wrong one would still agree with itself"
    );
    let independent = [
        started.integration_ref.as_str(),
        started.base_sha.as_str(),
        started.execution_root.as_str(),
        started.private_dir.as_str(),
    ];
    for (outer, first) in independent.iter().enumerate() {
        for (inner, second) in independent.iter().enumerate() {
            assert!(
                outer == inner || !first.contains(second),
                "identity {inner} is contained in identity {outer}"
            );
        }
    }
}

#[test]
fn a_halt_is_attributed_to_the_key_its_carrier_names() {
    for key in [0, 1, 5, 19, 4_294_967_295] {
        let failure = HaltCarrier::TaskFailure {
            key: TaskKey(key),
            generation: GenerationId(2),
            attempt: AttemptNumber(3),
        };
        assert_eq!(failure.key(), TaskKey(key));
        let declined = HaltCarrier::DeclinedQuestion {
            key: TaskKey(key),
            question: QuestionId::from("q-park-0007"),
        };
        assert_eq!(declined.key(), TaskKey(key));
    }
    for key in [0, 11, 4_294_967_295] {
        let body = TopologyEventBody::AttemptFinished {
            data: Box::new(AttemptFinished4 {
                key: TaskKey(key),
                generation: GenerationId(2),
                attempt: AttemptNumber(3),
                record: Box::new(attempt_record()),
                settlement: AttemptSettlement::Closed {
                    transition: SettlementTransition::Failed {
                        halts_run: true,
                        reason: "  ladder exhausted  ".to_owned(),
                    },
                    lease: LeaseDisposition::PredictedReleased,
                },
            }),
        };
        assert_eq!(
            body.halt_carrier().map(|carrier| carrier.key()),
            Some(TaskKey(key))
        );
    }
}

#[test]
fn a_budget_stop_is_scoped_to_the_exact_epoch_that_hit_the_ceiling() {
    for epoch in [0, 1, 2, 3, 4, 7, 8, 15, 16, 255, 256, u32::MAX] {
        for budget in [BudgetKind::Run, BudgetKind::Task] {
            let event = BudgetExceeded4 {
                epoch: Epoch(epoch),
                budget,
                limit_usd: 50.0,
                spent_usd: 51.25,
                key: Some(task_key(4)),
            };
            assert_eq!(
                event.stop(),
                BudgetStop {
                    epoch: Epoch(epoch),
                    budget,
                },
                "the stop for epoch {epoch} is not that epoch's"
            );
        }
    }
    let event = BudgetExceeded4 {
        epoch: Epoch(4),
        budget: BudgetKind::Run,
        limit_usd: 50.0,
        spent_usd: 51.25,
        key: None,
    };
    assert_eq!(event.stop().epoch, Epoch(4));
    assert_ne!(event.stop().epoch, Epoch(0));
}

#[test]
fn a_topology_schema_is_exactly_four_and_nothing_near_it() {
    let plan = sample_plan();
    let mut topology = 0_u32;
    for schema in [0, 1, 2, 3, 4, 5, 6, 7, 99, 255, 256, u32::MAX] {
        let mut started = run_started(&plan);
        started.schema = schema;
        let is_topology = started.is_topology_schema();
        assert_eq!(
            is_topology,
            schema == TOPOLOGY_SCHEMA,
            "schema {schema} was classified as topology = {is_topology}"
        );
        if is_topology {
            topology += 1;
        }
    }
    assert_eq!(
        topology, 1,
        "exactly one schema in the domain is the topology"
    );
}

#[test]
fn the_commit_corpus_shares_no_run_a_comparison_could_key_on() {
    let corpus = [
        ("candidate", SHA_CANDIDATE),
        ("head", SHA_HEAD),
        ("third", SHA_THIRD),
        ("base", SHA_BASE),
        ("tree", SHA_TREE),
        ("fourth", SHA_FOURTH),
        ("fifth", SHA_FIFTH),
    ];
    for (name, sha) in corpus {
        assert_eq!(sha.len(), 40, "{name} is not a full sha");
        assert!(
            sha.chars().all(|c| c.is_ascii_hexdigit()),
            "{name} is not hex"
        );
    }
    for (outer, (left_name, left)) in corpus.iter().enumerate() {
        for (inner, (right_name, right)) in corpus.iter().enumerate() {
            if outer >= inner {
                continue;
            }
            assert_ne!(left, right, "{left_name} and {right_name} are the same sha");
            for window in 0..=left.len() - 8 {
                let run = &left[window..window + 8];
                assert!(
                    !right.contains(run),
                    "{left_name} and {right_name} share the run `{run}`, so a comparison \
                     keyed on part of a sha could pass"
                );
            }
        }
    }
}

#[test]
fn merge_prepared_self_consistency_over_the_crossed_disposition_grid() {
    let dispositions = [
        PreparedDisposition::Fast,
        PreparedDisposition::StaleClean,
        PreparedDisposition::AlreadyPresent,
    ];
    let pins = [
        None,
        Some(GitRef::from(
            &format!("refs/upstroke/runs/{RUN_ID}/prepared/6")[..],
        )),
    ];
    let proposals = [
        CommitSha::from(SHA_CANDIDATE),
        CommitSha::from(SHA_HEAD),
        CommitSha::from(SHA_THIRD),
    ];
    let candidates = [
        CommitSha::from(SHA_CANDIDATE),
        CommitSha::from(SHA_FOURTH),
        CommitSha::from(SHA_FIFTH),
    ];
    let sources = [
        VerificationSource::CandidatePrepared {
            key: task_key(2),
            generation: GenerationId(4),
        },
        VerificationSource::Verification {
            sequence: SequenceId(6),
        },
    ];
    let records = [
        None,
        Some(verification(VerificationVerdict::Rejected)),
        Some(verification(VerificationVerdict::Passed)),
    ];

    let head = CommitSha::from(SHA_HEAD);
    let mut cells = 0_u32;
    for disposition in dispositions {
        for pin in &pins {
            for proposed in &proposals {
                for candidate_sha in &candidates {
                    for source in &sources {
                        for record in &records {
                            let event = MergePrepared {
                                sequence: SequenceId(6),
                                disposition,
                                expected_head: head.clone(),
                                proposed_sha: proposed.clone(),
                                key: task_key(2),
                                generation: GenerationId(4),
                                candidate_sha: candidate_sha.clone(),
                                candidate_ref: GitRef::from(
                                    &format!("refs/upstroke/runs/{RUN_ID}/candidates/2/4")[..],
                                ),
                                prepared_ref: pin.clone(),
                                verification_source: source.clone(),
                                verification: record.clone(),
                                satisfies: vec![task_key(2)],
                            };
                            let cited_candidate =
                                matches!(source, VerificationSource::CandidatePrepared { .. });
                            let expected = match disposition {
                                PreparedDisposition::Fast => {
                                    if pin.is_some() {
                                        Err(PreparedDefect::FastWithPreparedRef)
                                    } else if proposed != candidate_sha {
                                        Err(PreparedDefect::FastProposesAnotherCommit)
                                    } else if !cited_candidate {
                                        Err(PreparedDefect::FastWithoutCandidateSource)
                                    } else if record.is_some() {
                                        Err(PreparedDefect::FastWithVerification)
                                    } else {
                                        Ok(())
                                    }
                                }
                                PreparedDisposition::StaleClean => {
                                    if pin.is_none() {
                                        Err(PreparedDefect::StaleWithoutPreparedRef)
                                    } else if cited_candidate {
                                        Err(PreparedDefect::VerifiedWithoutVerificationSource)
                                    } else if record.is_none() {
                                        Err(PreparedDefect::VerifiedWithoutRecord)
                                    } else if !record
                                        .as_ref()
                                        .is_some_and(VerificationRecord::passed)
                                    {
                                        Err(PreparedDefect::VerificationDidNotPass)
                                    } else {
                                        Ok(())
                                    }
                                }
                                PreparedDisposition::AlreadyPresent => {
                                    if *proposed != head {
                                        Err(PreparedDefect::AlreadyPresentMovesTheHead)
                                    } else if cited_candidate {
                                        Err(PreparedDefect::VerifiedWithoutVerificationSource)
                                    } else if record.is_none() {
                                        Err(PreparedDefect::VerifiedWithoutRecord)
                                    } else if !record
                                        .as_ref()
                                        .is_some_and(VerificationRecord::passed)
                                    {
                                        Err(PreparedDefect::VerificationDidNotPass)
                                    } else {
                                        Ok(())
                                    }
                                }
                            };
                            assert_eq!(
                                event.self_consistency(),
                                expected,
                                "{disposition:?}, pin {}, proposed {proposed}, candidate \
                             {candidate_sha}, source {source:?}, record {:?}",
                                pin.is_some(),
                                record.as_ref().map(|r| r.verdict)
                            );
                            cells += 1;
                        }
                    }
                }
            }
        }
    }
    assert_eq!(
        cells,
        3 * 2 * 3 * 3 * 2 * 3,
        "the grid was not crossed in full"
    );
}

#[test]
fn a_fast_publication_publishes_the_commit_that_was_judged() {
    assert_eq!(merge_prepared_fast().self_consistency(), Ok(()));
    assert_eq!(
        merge_prepared_fast().proposed_sha,
        merge_prepared_fast().candidate_sha
    );
    assert!(merge_prepared_fast().prepared_ref.is_none());
    assert!(merge_prepared_fast().verification.is_none());

    let mut near = merge_prepared_fast();
    near.proposed_sha = CommitSha::from(SHA_CANDIDATE_ONE_BYTE_OFF);
    assert_ne!(near.proposed_sha.as_str(), SHA_CANDIDATE);
    assert_eq!(near.proposed_sha.as_str().len(), SHA_CANDIDATE.len());
    assert_eq!(
        near.self_consistency(),
        Err(PreparedDefect::FastProposesAnotherCommit)
    );
    let mut other = merge_prepared_fast();
    other.candidate_sha = CommitSha::from(SHA_CANDIDATE_ONE_BYTE_OFF);
    assert_eq!(
        other.self_consistency(),
        Err(PreparedDefect::FastProposesAnotherCommit)
    );
}

#[test]
fn a_fast_publication_carrying_a_verification_record_is_refused() {
    let mut carrying = merge_prepared_fast();
    assert!(carrying.verification.is_none());
    carrying.verification = Some(verification(VerificationVerdict::Passed));
    assert_eq!(
        carrying.self_consistency(),
        Err(PreparedDefect::FastWithVerification)
    );
}

#[test]
fn a_candidate_commit_is_parented_on_the_base_its_worktree_used() {
    let candidate = candidate_prepared();
    assert!(candidate.parent_is_base());
    assert_eq!(candidate.candidate().commit_sha, candidate.commit_sha);
    assert_eq!(candidate.candidate().key, candidate.key);

    let mut moved = candidate_prepared();
    moved.parent_sha = CommitSha::from(SHA_THIRD);
    assert!(!moved.parent_is_base());

    let mut rebased = candidate_prepared();
    rebased.base_sha = CommitSha::from(SHA_HEAD);
    assert!(!rebased.parent_is_base());

    let base = SHA_BASE;
    let near: [(&str, String); 4] = [
        ("one interior byte", base.replacen("2b1c", "2b1d", 1)),
        ("the same first character", format!("5{}", &SHA_THIRD[1..])),
        (
            "the same last character",
            format!("{}f", &SHA_THIRD[..SHA_THIRD.len() - 1]),
        ),
        (
            "the same first and last characters",
            format!("5{}f", &SHA_THIRD[1..SHA_THIRD.len() - 1]),
        ),
    ];
    for (name, parent) in near {
        assert_ne!(parent, base, "the {name} case did not move anything");
        assert_eq!(parent.len(), base.len(), "{name} changed the length");
        let mut candidate = candidate_prepared();
        candidate.parent_sha = CommitSha::from(&parent[..]);
        assert!(
            !candidate.parent_is_base(),
            "a parent differing by {name} was accepted as the base"
        );
        let mut other = candidate_prepared();
        other.base_sha = CommitSha::from(&parent[..]);
        assert!(!other.parent_is_base(), "{name}, moved on the base");
    }
}

fn finished_with(settlement: AttemptSettlement) -> TopologyEventBody {
    TopologyEventBody::AttemptFinished {
        data: Box::new(AttemptFinished4 {
            key: task_key(5),
            generation: GenerationId(2),
            attempt: AttemptNumber(3),
            record: Box::new(attempt_record()),
            settlement,
        }),
    }
}

fn answered_with(answer: Answer4) -> TopologyEventBody {
    TopologyEventBody::QuestionAnswered {
        data: QuestionAnswered4 {
            key: task_key(3),
            question: QuestionId::from("q-park-0007"),
            answer,
            via: "terminal".to_owned(),
            text: None,
        },
    }
}

#[test]
fn exactly_two_carriers_can_halt_a_run_and_only_when_their_policy_says_so() {
    let halting = [
        (
            finished_with(AttemptSettlement::Closed {
                transition: SettlementTransition::Failed {
                    halts_run: true,
                    reason: "  ladder exhausted  ".to_owned(),
                },
                lease: LeaseDisposition::PredictedReleased,
            }),
            HaltCarrier::TaskFailure {
                key: task_key(5),
                generation: GenerationId(2),
                attempt: AttemptNumber(3),
            },
        ),
        (
            answered_with(Answer4::Declined {
                decline_halts_run: true,
            }),
            HaltCarrier::DeclinedQuestion {
                key: task_key(3),
                question: QuestionId::from("q-park-0007"),
            },
        ),
    ];
    for (body, carrier) in halting {
        assert_eq!(
            body.halt_carrier(),
            Some(carrier.clone()),
            "{}",
            body.kind()
        );
        assert_eq!(carrier.key(), body.key().expect("a halt is attributed"));
    }

    let non_halting = vec![
        finished_with(AttemptSettlement::Closed {
            transition: SettlementTransition::Failed {
                halts_run: false,
                reason: "  ladder exhausted, run continues  ".to_owned(),
            },
            lease: LeaseDisposition::PredictedReleased,
        }),
        finished_with(AttemptSettlement::Closed {
            transition: SettlementTransition::Deferred {
                defers: 2,
                reason: "rate limited".to_owned(),
            },
            lease: LeaseDisposition::PredictedReleased,
        }),
        finished_with(AttemptSettlement::Closed {
            transition: SettlementTransition::Parked {
                question: frozen_question("q-park-0008", task_key(5)),
            },
            lease: LeaseDisposition::PredictedReleased,
        }),
        finished_with(AttemptSettlement::Closed {
            transition: SettlementTransition::Retry,
            lease: LeaseDisposition::PredictedRetained,
        }),
        finished_with(AttemptSettlement::Closed {
            transition: SettlementTransition::Escalated { rung: 1 },
            lease: LeaseDisposition::PredictedReleased,
        }),
        finished_with(AttemptSettlement::Closed {
            transition: SettlementTransition::Succeeded,
            lease: LeaseDisposition::LineageHeld,
        }),
        finished_with(AttemptSettlement::Retained {
            retained_session: SessionId("sess-ÜNI-0042".to_owned()),
            retained_incarnation: Epoch(5),
        }),
        answered_with(Answer4::Declined {
            decline_halts_run: false,
        }),
        answered_with(Answer4::Answered {
            option_index: 0,
            binding_override: None,
        }),
        TopologyEventBody::MergeVerificationUnavailable {
            data: MergeVerificationUnavailable {
                sequence: SequenceId(6),
                cause: UnavailableCause::HumanRequired {
                    verdict: "  a licence question  ".to_owned(),
                },
                outcome: UnavailableOutcome::Parked {
                    question: frozen_question("q-verify-0001", task_key(2)),
                },
                reviews: unavailable_reviews(),
            },
        },
        TopologyEventBody::GenerationClosed {
            data: GenerationClosed {
                key: task_key(6),
                generation: GenerationId(3),
                reason: GenerationCloseReason::RunEnding {
                    outcome: RunOutcome::Halted,
                },
                lease: LeaseDisposition::PredictedReleased,
            },
        },
    ];
    for body in non_halting {
        assert_eq!(body.halt_carrier(), None, "{} halted the run", body.kind());
    }

    for body in every_kind() {
        assert_eq!(body.halt_carrier(), None, "{}", body.kind());
    }
}

#[test]
fn a_settlement_retains_a_session_only_when_it_retained_the_generation() {
    let retained = AttemptFinished4 {
        key: task_key(5),
        generation: GenerationId(2),
        attempt: AttemptNumber(3),
        record: Box::new(attempt_record()),
        settlement: AttemptSettlement::Retained {
            retained_session: SessionId("sess-ÜNI-0042".to_owned()),
            retained_incarnation: Epoch(5),
        },
    };
    assert_eq!(
        retained.retained(),
        Some((&SessionId("sess-ÜNI-0042".to_owned()), Epoch(5)))
    );
    assert!(!retained.halts_run());

    for transition in [
        SettlementTransition::Succeeded,
        SettlementTransition::Retry,
        SettlementTransition::Escalated { rung: 1 },
        SettlementTransition::Deferred {
            defers: 1,
            reason: "rate limited".to_owned(),
        },
        SettlementTransition::Parked {
            question: frozen_question("q", task_key(5)),
        },
        SettlementTransition::Failed {
            halts_run: true,
            reason: "gone".to_owned(),
        },
    ] {
        let halting = matches!(transition, SettlementTransition::Failed { .. });
        let closed = AttemptFinished4 {
            settlement: AttemptSettlement::Closed {
                transition,
                lease: LeaseDisposition::PredictedReleased,
            },
            ..retained.clone()
        };
        assert_eq!(closed.retained(), None);
        assert_eq!(closed.halts_run(), halting);
    }
}

#[test]
fn an_answer_and_its_override_must_name_the_same_question_task_and_option() {
    let outer_keys = [3_u32, 4, 12];
    let other_keys = [5_u32, 12, 4];
    let options = [(2_u32, 10_u32), (0, 8), (7, 15)];
    let questions = [
        ("q-park-0007", "q-park-0005"),
        ("q-park-0007", "q-park-0017"),
        ("q-park-0000", "q-park-0000-b"),
    ];
    let mut cells = 0_u32;
    for index in 0..outer_keys.len() {
        let (chosen_option, other_option) = options[index];
        let (asked, other_question) = questions[index];
        for same_question in [true, false] {
            for same_key in [true, false] {
                for same_option in [true, false] {
                    let answered = QuestionAnswered4 {
                        key: task_key(outer_keys[index]),
                        question: QuestionId::from(asked),
                        answer: Answer4::Answered {
                            option_index: chosen_option,
                            binding_override: Some(BindingOverride {
                                key: if same_key {
                                    task_key(outer_keys[index])
                                } else {
                                    task_key(other_keys[index])
                                },
                                question: QuestionId::from(if same_question {
                                    asked
                                } else {
                                    other_question
                                }),
                                option_index: if same_option {
                                    chosen_option
                                } else {
                                    other_option
                                },
                                agent: "codex".to_owned(),
                                model: "gpt-5.6-sol".to_owned(),
                                effort: Effort::XHigh,
                            }),
                        },
                        via: "terminal".to_owned(),
                        text: None,
                    };
                    cells += 1;
                    let expected = if !same_question {
                        Err(AnswerDefect::OverrideNamesAnotherQuestion)
                    } else if !same_key {
                        Err(AnswerDefect::OverrideNamesAnotherTask)
                    } else if !same_option {
                        Err(AnswerDefect::OverrideNamesAnotherOption)
                    } else {
                        Ok(())
                    };
                    assert_eq!(
                        answered.self_consistency(),
                        expected,
                        "question {same_question}, key {same_key}, option {same_option}, \
                     values {index}"
                    );
                }
            }
        }
    }
    assert_eq!(cells, 3 * 2 * 2 * 2, "the grid was not crossed in full");

    for answer in [
        Answer4::Answered {
            option_index: 0,
            binding_override: None,
        },
        Answer4::Declined {
            decline_halts_run: true,
        },
        Answer4::Declined {
            decline_halts_run: false,
        },
    ] {
        let TopologyEventBody::QuestionAnswered { data } = answered_with(answer) else {
            unreachable!("built as a question_answered")
        };
        assert_eq!(data.self_consistency(), Ok(()));
    }
}

#[test]
fn a_question_is_complete_only_when_it_can_actually_be_answered() {
    let complete = frozen_question("q-park-0007", task_key(3));
    assert!(complete.is_complete());

    let mut no_options = complete.clone();
    no_options.options.clear();
    assert!(!no_options.is_complete());

    let mut no_context = complete.clone();
    no_context.context = "   ".to_owned();
    assert!(!no_context.is_complete());

    let mut no_id = complete.clone();
    no_id.id = QuestionId::from("  ");
    assert!(!no_id.is_complete());

    let mut one_option = complete;
    one_option.options = vec!["proceed".to_owned()];
    assert!(one_option.is_complete());
}

#[test]
fn a_human_finding_always_parks_and_a_park_always_carries_an_answerable_question() {
    let causes = [
        UnavailableCause::HumanRequired {
            verdict: "  a licence question  ".to_owned(),
        },
        UnavailableCause::Infrastructure {
            kind: InfrastructureKind::RateLimited,
        },
        UnavailableCause::Infrastructure {
            kind: InfrastructureKind::ReviewUnavailable,
        },
        UnavailableCause::Infrastructure {
            kind: InfrastructureKind::ReviewerTimeout,
        },
        UnavailableCause::Infrastructure {
            kind: InfrastructureKind::RunnerSpawnFailure,
        },
        UnavailableCause::Infrastructure {
            kind: InfrastructureKind::Other {
                detail: "  the registry returned 503  ".to_owned(),
            },
        },
    ];
    let mut incomplete = frozen_question("q-verify-0001", task_key(2));
    incomplete.options.clear();
    let outcomes = [
        UnavailableOutcome::Deferred { defers: 0 },
        UnavailableOutcome::Deferred { defers: 3 },
        UnavailableOutcome::Parked {
            question: frozen_question("q-verify-0001", task_key(2)),
        },
        UnavailableOutcome::Parked {
            question: incomplete,
        },
    ];

    for cause in &causes {
        for outcome in &outcomes {
            let event = MergeVerificationUnavailable {
                sequence: SequenceId(6),
                cause: cause.clone(),
                outcome: outcome.clone(),
                reviews: unavailable_reviews(),
            };
            let human = matches!(cause, UnavailableCause::HumanRequired { .. });
            let parked = matches!(outcome, UnavailableOutcome::Parked { .. });
            let answerable = match outcome {
                UnavailableOutcome::Parked { question } => question.is_complete(),
                UnavailableOutcome::Deferred { .. } => true,
            };
            let expected = if human && !parked {
                Err(UnavailableDefect::HumanRequiredWithoutPark)
            } else if parked && !answerable {
                Err(UnavailableDefect::ParkedWithoutCompleteQuestion)
            } else {
                Ok(())
            };
            assert_eq!(
                event.self_consistency(),
                expected,
                "cause {cause:?}, outcome {outcome:?}"
            );
        }
    }
}

#[test]
fn every_infrastructure_kind_is_distinguishable_on_the_wire() {
    let kinds = [
        InfrastructureKind::RateLimited,
        InfrastructureKind::ReviewUnavailable,
        InfrastructureKind::ReviewerTimeout,
        InfrastructureKind::RunnerSpawnFailure,
        InfrastructureKind::Other {
            detail: "  the registry returned 503  ".to_owned(),
        },
        InfrastructureKind::Other {
            detail: "a different outage".to_owned(),
        },
    ];
    let mut rendered: Vec<String> = kinds
        .iter()
        .map(|kind| serde_json::to_string(kind).expect("serialize"))
        .collect();
    for (kind, json) in kinds.iter().zip(&rendered) {
        assert_eq!(
            &serde_json::from_str::<InfrastructureKind>(json).expect("deserialize"),
            kind
        );
    }
    let before = rendered.len();
    rendered.sort();
    rendered.dedup();
    assert_eq!(rendered.len(), before, "two outages serialize identically");
}
