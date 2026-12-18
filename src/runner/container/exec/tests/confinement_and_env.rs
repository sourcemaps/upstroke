#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]
use super::super::*;
use super::helpers::{INCARNATION_1, RUN_ID, VOLUMES, repo_key};
use crate::runner::container::view::fixtures as repo;
use crate::runner::host::{self, HostEnvironment};
use crate::runner::{AgentId, ProbeTarget};

pub(super) fn a_container_name_is_scoped_to_its_build_slot() {
    use crate::runner::container::fake::scoped_repo_key;

    let slot2 = scoped_repo_key("/mnt/ramtarget/slot2");
    let slot3 = scoped_repo_key("/mnt/ramtarget/slot3");

    assert_ne!(
        slot2, slot3,
        "two build slots share a repository key, so their container names \
         collide and each run's pre-clean kills the other's container"
    );
    assert_eq!(
        slot2,
        scoped_repo_key("/mnt/ramtarget/slot2"),
        "the key is not stable for one slot, so a pre-clean cannot match the \
         residue its own previous run left — the only thing it is for"
    );
    for (scope, key) in [
        ("/mnt/ramtarget/slot2", &slot2),
        ("/mnt/ramtarget/slot3", &slot3),
        ("", &scoped_repo_key("")),
    ] {
        assert!(
            key.len() == 16 && key.chars().all(|c| c.is_ascii_hexdigit()),
            "`{scope}` derives `{key}`, which is not the sixteen hex \
             characters `workspace_manager::REPO_KEY_HEX_CHARS` requires"
        );
    }
    assert_eq!(
        repo_key(),
        scoped_repo_key(&std::env::var("CARGO_TARGET_DIR").unwrap_or_default()),
        "the cached key is not this process's own scope's"
    );
}

pub(super) fn a_configured_mount_that_lies_inside_a_withheld_directory_is_refused_and_a_roles_own_is_not()
 {
    let tree = repo::scratch("configured-confinement");
    let root = tree.path();
    let repo_dir = root.join("repo");
    let git_dir = repo_dir.join(".git");
    let relocated = root.join("relocated");
    let common = relocated.join("common");
    let identity = RunIdentity {
        private_root: root.join("private"),
        run_id: RUN_ID.to_owned(),
        run_dir: root.join("public"),
        incarnation: INCARNATION_1.to_owned(),
        repo_key: repo_key().to_owned(),
    };
    let confinement = Confinement::of_run(
        &identity,
        &repo_dir,
        RepositoryGit {
            git_dir: &git_dir,
            common_dir: &common,
        },
    );
    let mount = |source: PathBuf| Mount::Path {
        source,
        target: "/data".to_owned(),
        read_only: false,
    };
    for (relation, source, own_rule_refuses) in [
        ("is", common.clone(), true),
        ("contains", relocated.clone(), true),
        ("lies inside", common.join("refs"), false),
    ] {
        let mounted = [mount(source)];
        let found = confinement.configured_violations(&mounted);
        let [only] = found.as_slice() else {
            panic!("`{relation}`: one configured violation, of the common directory: {found:?}");
        };
        assert!(
            only.contains(&format!("{relation} `{}`", common.display()))
                && only.contains(Withheld::AuthoritativeGit.passage()),
            "`{relation}`: {only}"
        );
        assert_eq!(
            !confinement.violations(&mounted).is_empty(),
            own_rule_refuses,
            "`{relation}`: the rule for a role's own mounts is unchanged, one-directional"
        );
    }
    let beside = [mount(root.join("shared"))];
    assert!(
        confinement.configured_violations(&beside).is_empty()
            && confinement.violations(&beside).is_empty(),
        "a directory beside every withheld path is no violation"
    );
}

pub(super) fn host_and_container_compose_the_same_environment_for_every_role() {
    let base: Vec<(String, String)> = [
        ("PATH", "/usr/local/bin:/usr/bin:/bin"),
        ("HOME", "/root"),
        ("LANG", "C.UTF-8"),
        ("CLAUDE_CONFIG_DIR", "/host/claude"),
        ("UPSTROKE_SHARED", "shared"),
    ]
    .into_iter()
    .map(|(key, value)| (key.to_owned(), value.to_owned()))
    .collect();
    let host_base: Vec<(std::ffi::OsString, std::ffi::OsString)> = base
        .iter()
        .map(|(key, value)| (key.into(), value.into()))
        .collect();
    let host_env =
        HostEnvironment::with_base(host_base, super::super::super::env::CONTAINER_KEY_CASE);
    let container_env =
        ContainerEnvironment::with_base(base.clone(), super::super::super::env::CONTAINER_KEY_CASE);
    let volumes: BTreeMap<String, String> = VOLUMES
        .iter()
        .map(|(agent, volume)| ((*agent).to_owned(), (*volume).to_owned()))
        .collect();
    let layout = BoundaryLayout::new();
    let overlay = vec![
        ("UPSTROKE_OVERLAY".to_owned(), "1".to_owned()),
        ("LANG".to_owned(), "en_GB.UTF-8".to_owned()),
    ];

    let mut supplied_locations = 0_usize;
    let mut rows = 0_usize;
    for role in ExecutionRole::all() {
        let agent = match &role {
            ExecutionRole::Probe(ProbeTarget::Agent(agent)) => Some(agent.clone()),
            ExecutionRole::Implement | ExecutionRole::Review => Some(AgentId::new("claude-code")),
            ExecutionRole::Gate | ExecutionRole::Probe(ProbeTarget::Shell) => None,
        };
        let scope = RoleScope {
            role: &role,
            agent: agent.as_ref(),
            volumes: &volumes,
            layout: &layout,
        };
        let mut host_composed: BTreeMap<String, String> = host_env
            .compose(&role, agent.as_ref(), None, &overlay)
            .expect("the host composes")
            .into_iter()
            .map(|(key, value)| {
                (
                    key.to_string_lossy().into_owned(),
                    value.to_string_lossy().into_owned(),
                )
            })
            .collect();
        // The one key the two boundaries compose by different mechanisms since PR12's Q2:
        // this host environment's default object graph (`Recorded`) disables replacements
        // with the process-wide variable, and the container states the same policy in the
        // role's projected view config instead, so that other repositories keep theirs.
        // Named and checked here rather than compared.
        assert_eq!(
            host_composed
                .remove(crate::workspace_manager::NO_REPLACEMENT_OBJECTS.0)
                .as_deref(),
            Some(crate::workspace_manager::NO_REPLACEMENT_OBJECTS.1),
            "{role}: the host's default object graph composes the process-wide variable"
        );
        let container_composed: BTreeMap<String, String> = container_env
            .compose(&scope, &overlay)
            .expect("the container composes")
            .into_iter()
            .collect();
        assert!(
            !container_composed.contains_key(crate::workspace_manager::NO_REPLACEMENT_OBJECTS.0),
            "{role}: the container composed a process-wide replacement setting"
        );

        let withheld: BTreeMap<String, String> = container_env
            .withheld_credential_locations(&scope)
            .into_iter()
            .collect();
        for (key, value) in &withheld {
            assert_eq!(value, "", "{role}: `{key}` is withheld with a value");
            assert!(
                !host_composed.contains_key(key),
                "{role}: the host supplies `{key}`, so the container must not withhold it"
            );
            assert_eq!(
                container_composed.get(key).map(String::as_str),
                Some(""),
                "{role}: `{key}` is withheld and is not in the composed vector, so the \
                 image's own value reaches the container"
            );
        }
        let container_supplied: Vec<&String> = container_composed
            .keys()
            .filter(|key| !withheld.contains_key(*key))
            .collect();
        assert_eq!(
            host_composed.keys().collect::<Vec<_>>(),
            container_supplied,
            "{role}: the two runners composed different key sets"
        );
        let location = agent.as_ref().and_then(host::credential_location);
        for (key, host_value) in &host_composed {
            let container_value = &container_composed[key];
            if Some(key.as_str()) == location {
                assert_eq!(host_value, "/host/claude");
                assert_eq!(
                    container_value,
                    &layout.credentials(agent.as_ref().expect("an agent")),
                    "{role}: the container named a location that is not its own"
                );
                supplied_locations += 1;
            } else {
                assert_eq!(
                    host_value, container_value,
                    "{role}: `{key}` composed differently"
                );
            }
        }
        for reserved in host::reserved_keys() {
            let bad = vec![(reserved.to_owned(), "x".to_owned())];
            host_env
                .compose(&role, agent.as_ref(), None, &bad)
                .expect_err("the host refuses");
            container_env
                .compose(&scope, &bad)
                .expect_err("and so does the container");
        }
        rows += 1;
    }
    assert_eq!(rows, 5, "all five roles, both probe targets");
    assert_eq!(
        supplied_locations, 3,
        "implement, review and the agent probe get a location at both boundaries"
    );
    assert!(base.iter().any(|(key, _)| key == "CLAUDE_CONFIG_DIR"));
}
