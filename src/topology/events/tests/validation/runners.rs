use super::*;

pub(super) fn run_a_credential_volume_name_is_compared_byte_for_byte_at_a_fixed_key() {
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

pub(super) fn run_a_mount_list_differs_in_any_field_of_any_mount_and_in_its_length() {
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

pub(super) fn run_a_mount_record_is_complete_only_when_its_paths_and_identity_are_spelled_exactly()
{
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
