use super::*;

pub(super) fn run_a_mount_list_round_trips_with_every_field_and_refuses_anything_else() {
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

pub(super) fn run_a_reader_from_before_mounts_refuses_a_mount_list_and_reads_every_record_without_one()
 {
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
