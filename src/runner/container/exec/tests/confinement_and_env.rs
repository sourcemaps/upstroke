#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]
use super::super::*;
use super::helpers::{INCARNATION_1, RUN_ID, VOLUMES, gate_id, repo_key};
#[cfg(unix)]
use super::pure_builders::effective_ids;
use super::pure_builders::{
    CWD_RELATIVE_PATH, IMAGE_ID, IMAGE_PATH, IMAGE_REFERENCE, INCARNATION_2, OTHER_IMAGE_ID,
    agent_probe_id, container_policy, hostile_bindings, image_environment, naming_its_settings,
    requests, review_pass_id, settings_mounts, shell_probe_id, sources, target_of, worker_id,
};
use super::{Fixture, materialized_settings};
use crate::gates::ShellKind;
use crate::runner::container::list_intents;
use crate::runner::container::resolve::fixtures;
use crate::runner::container::runtime::RuntimeOp;
use crate::runner::container::view::fixtures as repo;
use crate::runner::host::{self, HostEnvironment};
use crate::runner::{AgentId, ProbeTarget, gate_request, review_request, worker_request};
use crate::topology::events::ImageIdentity;
use std::collections::BTreeSet;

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

pub(super) fn the_view_path_the_census_prunes_is_the_one_the_invocation_mounts() {
    let fixture = Fixture::new("view-path-convention", true);
    let runner = fixture.runner();
    let mut seen = std::collections::BTreeSet::new();
    for ordinal in 0..3 {
        let request = worker_request(
            ShellKind::Sh.spec("exit 0"),
            fixture.task_a.clone(),
            AgentId::new("claude-code"),
            Duration::from_secs(10),
            worker_id(ordinal),
        );
        let plan = runner.plan(&request).expect("plans");
        let name = plan.launch.name.clone();

        let expected = fixture.private_root.join("views").join(name.as_str());
        assert_eq!(
            plan.launch.view.path, expected,
            "the invocation mounts a view the census would not look for"
        );
        assert_eq!(
            crate::runner::container::census::view_path(&fixture.private_root, &name),
            expected,
            "the census prunes a view the invocation would not have mounted"
        );
        assert!(
            plan.mounts().iter().any(|mount| matches!(
                mount,
                Mount::Path { source, .. } if source == &expected
            )),
            "{:?}",
            plan.mounts()
        );
        seen.insert(expected);
    }
    assert_eq!(
        seen.len(),
        3,
        "three invocations must give three view paths; a convention that ignored the \
         container name would give one"
    );
}

pub(super) fn the_mount_set_is_the_roles_own_and_reaches_nothing_of_the_coordinators() {
    let fixture = Fixture::new("mounts", true);
    let runner = fixture.runner();
    let request = worker_request(
        ShellKind::Sh.spec("exit 0"),
        fixture.task_a.clone(),
        AgentId::new("claude-code"),
        Duration::from_secs(10),
        worker_id(0),
    );
    let plan = runner.plan(&request).expect("plans");

    let mounts = plan.mounts();
    let targets: Vec<&str> = mounts.iter().map(Mount::target).collect();
    assert_eq!(
        targets,
        vec![
            "/upstroke/workspace",
            "/upstroke/gitview",
            "/upstroke/gitobjects",
            "/upstroke/workspace/.git",
            "/upstroke/credentials/claude-code",
            "/tmp",
        ],
        "the mount set moved"
    );
    assert_eq!(
        target_of(mounts, "/upstroke/gitobjects").map(Mount::read_only),
        Some(true),
        "the borrowed object store is read-only (DESIGN.md:612)"
    );
    assert_eq!(
        target_of(mounts, "/upstroke/workspace").map(Mount::read_only),
        Some(false),
        "an implementer writes to its worktree"
    );
    assert_eq!(
        target_of(mounts, "/tmp"),
        Some(&Mount::Tmpfs {
            target: "/tmp".to_owned()
        }),
        "the scratch surface is not a tmpfs"
    );
    assert!(
        plan.launch.spec.read_only_root,
        "the container layer is writable, so `gate write outside mount fails` does not hold"
    );

    let withheld = fixture.withheld();
    assert!(withheld.len() >= 8, "the fixture withholds {withheld:?}");
    for (category, path) in &withheld {
        assert!(
            path.exists(),
            "{path:?} does not exist, so withholding it proves nothing"
        );
        for source in sources(mounts) {
            assert!(
                !path.starts_with(&source),
                "the mount `{}` hands the container `{}` ({})",
                source.display(),
                path.display(),
                category.passage()
            );
        }
    }
    assert!(
        fixture.confinement().violations(mounts).is_empty(),
        "{:?}",
        fixture.confinement().violations(mounts)
    );

    let hostile = vec![Mount::Path {
        source: fixture.root.clone(),
        target: "/everything".to_owned(),
        read_only: false,
    }];
    let found = fixture.confinement().violations(&hostile);
    let categories: BTreeSet<&str> = Withheld::ALL
        .iter()
        .filter(|category| found.iter().any(|entry| entry.contains(category.passage())))
        .map(|category| category.passage())
        .collect();
    assert_eq!(
        categories.len(),
        Withheld::ALL.len(),
        "a mount of the whole tree did not name every withheld category: {found:#?}"
    );
    assert_eq!(Withheld::ALL.len(), 4);
}

pub(super) fn a_workspace_that_contains_a_withheld_path_is_refused_before_any_effect() {
    let fixture = Fixture::new("hostile-ws", true);
    let runner = fixture.runner();
    for (tag, workspace, expected) in [
        (
            "the repository root",
            fixture.repo.clone(),
            vec![Withheld::PublicLog, Withheld::AuthoritativeGit],
        ),
        (
            "the private root",
            fixture.private_root.clone(),
            vec![Withheld::PrivateArtifacts, Withheld::SiblingWorktree],
        ),
        (
            "the filesystem root",
            fixture
                .repo
                .ancestors()
                .last()
                .expect("every path has a root")
                .to_path_buf(),
            Withheld::ALL.to_vec(),
        ),
    ] {
        let request = worker_request(
            ShellKind::Sh.spec("exit 0"),
            workspace,
            AgentId::new("claude-code"),
            Duration::from_secs(10),
            worker_id(0),
        );
        let refusal = runner
            .plan(&request)
            .expect_err("a workspace containing a withheld path is refused");
        let message = refusal.to_string();
        for category in expected {
            assert!(
                message.contains(category.passage()),
                "{tag}: the refusal does not name {category:?}: {message}"
            );
        }
    }
    assert!(
        list_intents(&fixture.private_root)
            .expect("scan")
            .is_empty()
    );
    assert!(fixture.runtime.fake().container_names().is_empty());
}

pub(super) fn only_the_reviewer_receives_a_read_only_worktree() {
    let fixture = Fixture::new("ro-review", true);
    let runner = fixture.runner();
    let mut read_only = Vec::new();
    let mut writable = Vec::new();
    let mut without = Vec::new();
    for request in requests(&fixture.task_a) {
        let plan = runner.plan(&request).expect("plans");
        match target_of(plan.mounts(), "/upstroke/workspace") {
            Some(mount) if mount.read_only() => read_only.push(request.role.label()),
            Some(_) => writable.push(request.role.label()),
            None => without.push(request.role.label()),
        }
    }
    assert_eq!(read_only, vec!["review".to_owned()], "{read_only:?}");
    assert_eq!(
        writable,
        vec!["implement".to_owned(), "gate".to_owned()],
        "{writable:?}"
    );
    assert_eq!(
        without,
        vec!["probe(claude-code)".to_owned(), "probe(shell)".to_owned()],
        "{without:?}"
    );
    assert_eq!(read_only.len() + writable.len() + without.len(), 5);
}

#[cfg(unix)]
pub(super) fn every_role_and_probe_gets_the_recorded_mounts_and_review_and_probes_get_them_read_only()
 {
    let fixture = Fixture::new("configured-mounts", true);
    let (policy, shared, tools) = fixture.mounted_policy();
    let mounted = fixture.runner_over(policy);
    let plain = fixture.runner();
    let mut forced = Vec::new();
    let mut as_recorded = Vec::new();
    for request in requests(&fixture.task_a) {
        let role = request.role.label();
        let plan = mounted.plan(&request).expect("plans");
        assert_eq!(
            target_of(plan.mounts(), "/data"),
            Some(&Mount::Path {
                source: shared.clone(),
                target: "/data".to_owned(),
                read_only: true,
            }),
            "{role}: the recorded read-only mount"
        );
        let tools_mount = target_of(plan.mounts(), "/opt/tools").expect("the read-write mount");
        assert_eq!(
            tools_mount,
            &Mount::Path {
                source: tools.clone(),
                target: "/opt/tools".to_owned(),
                read_only: forces_configured_mounts_read_only(&request.role),
            },
            "{role}: the recorded read-write mount"
        );
        if tools_mount.read_only() {
            forced.push(role.clone());
        } else {
            as_recorded.push(role.clone());
        }
        let own: Vec<&Mount> = plan
            .mounts()
            .iter()
            .filter(|mount| !matches!(mount.target(), "/data" | "/opt/tools"))
            .collect();
        let unmounted = plain.plan(&request).expect("plans");
        assert_eq!(
            own,
            unmounted.mounts().iter().collect::<Vec<_>>(),
            "{role}: a configured mount changed the role's own mounts"
        );
        assert!(
            fixture.confinement().violations(plan.mounts()).is_empty(),
            "{role}: {:?}",
            fixture.confinement().violations(plan.mounts())
        );
    }
    assert_eq!(
        forced,
        vec![
            "probe(claude-code)".to_owned(),
            "probe(shell)".to_owned(),
            "review".to_owned()
        ]
    );
    assert_eq!(
        as_recorded,
        vec!["implement".to_owned(), "gate".to_owned()],
        "a gate is given an explicitly read-write mount as the operator recorded it"
    );
}

#[cfg(unix)]
pub(super) fn the_docker_argument_names_exactly_the_recorded_mount() {
    let fixture = Fixture::new("mount-argument", true);
    let (policy, shared, tools) = fixture.mounted_policy();
    let runner = fixture.runner_over(policy);
    for request in requests(&fixture.task_a) {
        let plan = runner.plan(&request).expect("plans");
        let args = crate::runner::container::docker_create_arguments(&plan.launch.spec)
            .expect("every planned mount is carried exactly");
        let options: Vec<&str> = args
            .windows(2)
            .filter(|pair| pair[0] == "--mount")
            .map(|pair| pair[1].as_str())
            .collect();
        let read_only = forces_configured_mounts_read_only(&request.role);
        for (source, target, readonly) in
            [(&shared, "/data", true), (&tools, "/opt/tools", read_only)]
        {
            let expected = format!(
                "type=bind,source={},target={target}{}",
                source.to_str().expect("utf-8"),
                if readonly { ",readonly" } else { "" }
            );
            assert_eq!(
                options
                    .iter()
                    .filter(|option| option.contains(&format!("target={target}")))
                    .copied()
                    .collect::<Vec<_>>(),
                vec![expected.as_str()],
                "{}: the argument does not denote the recorded mount",
                request.role.label()
            );
        }
        assert_eq!(
            options.len(),
            plan.mounts().len(),
            "an argument for every mount and no other"
        );
    }
}

#[cfg(unix)]
pub(super) fn a_recorded_policy_whose_targets_a_fresh_run_refuses_starts_no_container() {
    use crate::error::ProcessFate;
    use crate::runner::container::runtime::RuntimeOp;

    let fixture = Fixture::new("recorded-target-plan", true);
    let (policy, _shared, _tools) = fixture.mounted_policy();
    let request = gate_request(
        ShellKind::Sh.spec("exit 0"),
        fixture.task_a.clone(),
        Duration::from_secs(10),
        gate_id(0),
    );
    fixture
        .runner_over(fixtures::with_recorded_targets(&policy, &["/data"]))
        .plan(&request)
        .expect("the control: the same record at a target a fresh run accepts plans");

    for (targets, needle) in fixtures::REFUSED_RECORDED_TARGETS {
        let planted = fixtures::with_recorded_targets(&policy, targets);
        assert_eq!(
            planted.completeness(),
            Ok(()),
            "{targets:?}: the record is self-consistent, so only the target rule can refuse it"
        );
        let refused = fixture
            .runner_over(planted)
            .run_blocking(&request)
            .expect_err("a recorded target a fresh run refuses refuses the invocation");
        assert_eq!(
            refused.fate,
            ProcessFate::NeverStarted,
            "{targets:?}: {refused}"
        );
        let message = refused.to_string();
        assert!(
            message.contains("is refused for this container") && message.contains(needle),
            "{targets:?}: the refusal names the target rule: {message}"
        );
    }
    assert!(
        !fixture
            .runtime
            .fake()
            .journal()
            .iter()
            .any(|entry| entry.op == RuntimeOp::Create),
        "a refused record created a container: {:?}",
        fixture.runtime.fake().journal()
    );
    assert!(
        list_intents(&fixture.private_root)
            .expect("scan")
            .is_empty(),
        "a refused plan wrote an intent"
    );
    assert!(fixture.runtime.fake().container_names().is_empty());
}

pub(super) fn the_public_constructor_withholds_every_category_from_every_role() {
    let fixture = Fixture::new("default-confinement", true);
    let runner = ContainerRunner::new(
        container_policy(),
        fixture.identity.clone(),
        &fixture.repo,
        fixtures::plain_checkout(&fixture.repo.join(".git")),
        image_environment(),
        Box::new(fixture.runtime.clone()),
    )
    .expect("a container policy");

    let execution_root =
        crate::workspace_manager::execution_root_of(&fixture.private_root, repo_key(), RUN_ID);
    let hostile: Vec<(Withheld, PathBuf)> = vec![
        (Withheld::PublicLog, fixture.paths.public.clone()),
        (Withheld::PrivateArtifacts, fixture.private_root.clone()),
        (Withheld::SiblingWorktree, execution_root),
        (Withheld::AuthoritativeGit, fixture.repo.clone()),
    ];

    let mut refused = 0_usize;
    let mut probe_cells = 0_usize;
    let mut named: BTreeSet<Withheld> = BTreeSet::new();
    for (category, workspace) in &hostile {
        for request in requests(workspace) {
            if receives_a_worktree(&request.role) {
                let refusal = runner
                    .plan(&request)
                    .expect_err("a workspace containing a withheld path is refused");
                let message = refusal.to_string();
                assert!(
                    message.contains(category.passage()),
                    "{} / {}: {message}",
                    request.role,
                    workspace.display()
                );
                named.insert(*category);
                refused += 1;
            } else {
                let plan = runner
                    .plan(&request)
                    .expect("a probe has no worktree to refuse");
                for source in sources(plan.mounts()) {
                    assert!(
                        !source.starts_with(workspace),
                        "{}: a probe was handed `{}`",
                        request.role,
                        source.display()
                    );
                }
                probe_cells += 1;
            }
        }
    }
    assert_eq!(
        refused,
        4 * 3,
        "four categories crossed with three worktree roles"
    );
    assert_eq!(
        probe_cells,
        4 * 2,
        "four categories crossed with two probe roles"
    );
    assert_eq!(named.len(), Withheld::ALL.len(), "{named:?}");

    let mut planned = 0_usize;
    for request in requests(&fixture.task_a) {
        runner
            .plan(&request)
            .expect("the role's own worktree plans");
        planned += 1;
    }
    assert_eq!(planned, 5);

    assert!(
        list_intents(&fixture.private_root)
            .expect("scan")
            .is_empty()
    );
    assert!(fixture.runtime.fake().container_names().is_empty());
}

pub(super) fn the_execution_root_and_its_worktree_namespaces_are_withheld_and_one_worktree_is_not()
{
    let fixture = Fixture::new("exec-root", true);
    let runner = fixture.runner();
    let execution_root =
        crate::workspace_manager::execution_root_of(&fixture.private_root, repo_key(), RUN_ID);
    let namespaces: Vec<PathBuf> = vec![
        execution_root.clone(),
        execution_root.join("tasks"),
        execution_root.join("merge"),
        execution_root.join("snapshots"),
    ];

    let confinement = Confinement::of_run(
        &fixture.identity,
        &fixture.repo,
        fixtures::plain_checkout(&fixture.repo.join(".git")),
    );
    for path in &namespaces {
        assert!(
            confinement
                .entries()
                .iter()
                .any(|(category, entry)| *category == Withheld::SiblingWorktree && entry == path),
            "`of_run` does not withhold `{}`: {:?}",
            path.display(),
            confinement.entries()
        );
    }

    let mut refused = 0_usize;
    for path in &namespaces {
        for request in requests(path) {
            if !receives_a_worktree(&request.role) {
                continue;
            }
            let refusal = runner
                .plan(&request)
                .expect_err("a mount containing every worktree is refused");
            assert!(
                refusal
                    .to_string()
                    .contains(Withheld::SiblingWorktree.passage()),
                "{} / {}: {refusal}",
                request.role,
                path.display()
            );
            refused += 1;
        }
    }
    assert_eq!(
        refused,
        4 * 3,
        "four namespace directories, three worktree roles"
    );

    let mut planned = 0_usize;
    for workspace in [&fixture.task_a, &fixture.task_b, &fixture.merge] {
        for request in requests(workspace) {
            if !receives_a_worktree(&request.role) {
                continue;
            }
            runner
                .plan(&request)
                .unwrap_or_else(|error| panic!("{}: {error}", workspace.display()));
            planned += 1;
        }
    }
    assert_eq!(planned, 3 * 3, "three worktrees, three worktree roles");
}

pub(super) fn every_role_gets_a_read_only_root_and_one_ephemeral_scratch_mount() {
    let fixture = Fixture::new("read-only-root", true);
    let runner = fixture.runner();
    let mut rows = 0_usize;
    for request in requests(&fixture.task_a) {
        let plan = runner.plan(&request).expect("plans");
        assert!(
            plan.launch.spec.read_only_root,
            "{}: the container layer is writable, so a write outside every declared \
             mount would succeed",
            request.role
        );
        let scratch: Vec<Mount> = plan
            .mounts()
            .iter()
            .filter(|mount| matches!(mount, Mount::Tmpfs { .. }))
            .cloned()
            .collect();
        assert_eq!(
            scratch,
            vec![Mount::Tmpfs {
                target: "/tmp".to_owned()
            }],
            "{}: {:?}",
            request.role,
            plan.mounts()
        );
        for mount in plan.mounts() {
            let declared = match mount {
                Mount::Path { .. } | Mount::Volume { .. } => true,
                Mount::Tmpfs { target } => target == "/tmp",
            };
            assert!(declared, "{}: {mount:?}", request.role);
        }
        rows += 1;
    }
    assert_eq!(rows, 5);
}

pub(super) fn an_agents_own_settings_file_is_bound_read_only_and_named_by_its_container_path() {
    let fixture = Fixture::new("settings-bind", true);
    let runner = fixture.runner();
    let settings = fixture.paths.settings();
    assert_eq!(
        settings,
        fixture
            .private_root
            .join("runs")
            .join(&fixture.identity.run_id)
            .join("settings"),
        "the runner recognizes the directory `RunPaths` materializes settings into"
    );
    let (worker_own, reviewer_own) = materialized_settings(&fixture);
    let claude = AgentId::new("claude-code");
    let worker = worker_request(
        naming_its_settings(&worker_own),
        fixture.task_a.clone(),
        claude.clone(),
        Duration::from_secs(10),
        worker_id(0),
    );
    let review = review_request(
        naming_its_settings(&reviewer_own),
        fixture.task_a.clone(),
        claude,
        Duration::from_secs(10),
        review_pass_id(),
    );
    for (request, own, inside) in [
        (&worker, &worker_own, "/upstroke/settings/t1-1.json"),
        (&review, &reviewer_own, "/upstroke/settings/t1-review.json"),
    ] {
        let plan = runner.plan(request).expect("plans");
        let mounts = plan.mounts();
        let targets: Vec<&str> = mounts.iter().map(Mount::target).collect();
        assert_eq!(
            targets,
            vec![
                "/upstroke/workspace",
                "/upstroke/gitview",
                "/upstroke/gitobjects",
                "/upstroke/workspace/.git",
                "/upstroke/credentials/claude-code",
                "/tmp",
                inside,
            ],
            "{:?}: the role's own mounts, and its one settings file",
            request.role
        );
        assert_eq!(
            settings_mounts(mounts),
            vec![&Mount::Path {
                source: own.clone(),
                target: inside.to_owned(),
                read_only: true,
            }],
            "{:?}: exactly its own file, read-only, and no other invocation's",
            request.role
        );
        assert_eq!(
            plan.launch.spec.command,
            vec!["claude", "-p", "--settings", inside],
            "{:?}: the agent is given the container's path",
            request.role
        );
        assert!(
            !plan
                .launch
                .spec
                .command
                .iter()
                .any(|arg| arg.contains(&*fixture.private_root.to_string_lossy())),
            "{:?}: no host path reaches the container's argv: {:?}",
            request.role,
            plan.launch.spec.command
        );
        assert!(
            fixture.confinement().violations(mounts).is_empty(),
            "{:?}",
            fixture.confinement().violations(mounts)
        );
        for (category, path) in &fixture.withheld() {
            for source in sources(mounts) {
                assert!(
                    !path.starts_with(&source),
                    "the mount `{}` hands the container `{}` ({})",
                    source.display(),
                    path.display(),
                    category.passage()
                );
            }
        }
        assert!(
            !sources(mounts)
                .iter()
                .any(|source| source == &settings || source == &fixture.paths.private),
            "{:?}: the settings directory and the private half stay withheld",
            request.role
        );
    }
}

pub(super) fn only_the_invocations_own_settings_file_is_bound_and_no_argument_grants_another() {
    let fixture = Fixture::new("settings-own-only", true);
    let runner = fixture.runner();
    let (worker_own, reviewer_own) = materialized_settings(&fixture);
    let claude = AgentId::new("claude-code");
    let ten = Duration::from_secs(10);
    let host = |path: &Path| path.to_string_lossy().into_owned();

    let with_another = worker_request(
        naming_its_settings(&worker_own).arg(host(&reviewer_own)),
        fixture.task_a.clone(),
        claude.clone(),
        ten,
        worker_id(0),
    );
    let plan = runner.plan(&with_another).expect("plans");
    assert_eq!(
        settings_mounts(plan.mounts()),
        vec![&Mount::Path {
            source: worker_own.clone(),
            target: "/upstroke/settings/t1-1.json".to_owned(),
            read_only: true,
        }],
        "another invocation's settings file named in the argv is given no mount"
    );
    assert_eq!(
        plan.launch.spec.command,
        vec![
            "claude".to_owned(),
            "-p".to_owned(),
            "--settings".to_owned(),
            "/upstroke/settings/t1-1.json".to_owned(),
            host(&reviewer_own),
        ],
        "only the intended argument is rewritten; the other stays the host path it was"
    );

    for (case, request) in [
        (
            "an argument naming a settings file, with no metadata",
            worker_request(
                crate::runner::CommandSpec::new("claude")
                    .arg("--settings")
                    .arg(host(&worker_own)),
                fixture.task_a.clone(),
                claude.clone(),
                ten,
                worker_id(1),
            ),
        ),
        (
            "metadata whose file no argument names",
            worker_request(
                crate::runner::CommandSpec::new("codex")
                    .arg("exec")
                    .settings_file(Some(worker_own.clone())),
                fixture.task_a.clone(),
                claude.clone(),
                ten,
                worker_id(2),
            ),
        ),
        (
            "a gate carrying metadata and the argument",
            gate_request(
                naming_its_settings(&worker_own),
                fixture.task_a.clone(),
                ten,
                gate_id(0),
            ),
        ),
        (
            "an agent probe carrying metadata and the argument",
            crate::agent::probe_request("claude-code", naming_its_settings(&worker_own), 0, ten)
                .expect("an agent probe request"),
        ),
    ] {
        let plan = runner.plan(&request).expect("plans");
        assert!(
            settings_mounts(plan.mounts()).is_empty(),
            "{case}: no settings mount: {:?}",
            plan.mounts()
        );
        let mut expected = vec![request.command.program.clone()];
        expected.extend(request.command.args.iter().cloned());
        assert_eq!(
            plan.launch.spec.command, expected,
            "{case}: the argv is the command's own"
        );
    }
}

pub(super) fn the_container_runner_refuses_a_request_carrying_a_credential_profile_before_starting_anything()
 {
    let fixture = Fixture::new("credential-profile", true);
    let runner = fixture.runner();
    let profile = fixture.root.join("pool-profile");
    let ten = Duration::from_secs(10);
    for (tag, request) in [
        (
            "a worker",
            worker_request(
                ShellKind::Sh.spec("exit 0"),
                fixture.task_a.clone(),
                AgentId::new("claude-code"),
                ten,
                worker_id(0),
            ),
        ),
        (
            "a gate",
            gate_request(
                ShellKind::Sh.spec("exit 0"),
                fixture.task_a.clone(),
                ten,
                gate_id(0),
            ),
        ),
    ] {
        assert!(
            runner.plan(&request).is_ok(),
            "{tag}: the control: the same request with no profile plans"
        );
        let ops = fixture.trace.ops();
        let profiled = request.with_credential_profile(profile.clone());
        let refused = runner
            .run_blocking(&profiled)
            .expect_err("a request carrying a credential profile is refused");
        assert_eq!(
            refused.fate,
            crate::error::ProcessFate::NeverStarted,
            "{tag}: {refused}"
        );
        let message = refused.source.to_string();
        assert!(
            message.contains("a pool's profile is supported on the host runner only")
                && message.contains(&*profile.to_string_lossy()),
            "{tag}: the refusal does not say why, or for which profile: {message}"
        );
        assert_eq!(
            fixture.trace.ops(),
            ops,
            "{tag}: the refused request asked the container runtime something"
        );
        assert!(
            fixture.runtime.fake().container_names().is_empty(),
            "{tag}: a container exists"
        );
        assert!(
            list_intents(&fixture.private_root)
                .expect("scan")
                .is_empty(),
            "{tag}: an intent was written"
        );
    }
}

#[cfg(unix)]
pub(super) fn every_container_is_created_as_the_coordinators_user() {
    let expected = effective_ids();
    let fixture = Fixture::new("container-user", true);
    let runner = fixture.runner();
    let mut roles = BTreeSet::new();
    for request in requests(&fixture.task_a) {
        let plan = runner.plan(&request).expect("plans");
        assert_eq!(
            plan.launch.spec.user,
            Some(expected),
            "{:?} is not created as the coordinator's effective uid and gid",
            request.role
        );
        let args = crate::runner::container::docker_create_arguments(&plan.launch.spec)
            .expect("the planned mounts are carried exactly");
        let at = args
            .iter()
            .position(|arg| arg == "--user")
            .unwrap_or_else(|| panic!("{:?}: no --user in {args:?}", request.role));
        assert_eq!(
            args.get(at + 1),
            Some(&format!("{}:{}", expected.uid, expected.gid)),
            "{:?}: {args:?}",
            request.role
        );
        assert!(
            at < args
                .iter()
                .position(|arg| *arg == plan.launch.spec.image_id)
                .expect("the image id"),
            "{:?}: --user is an option of `docker create`, before the image: {args:?}",
            request.role
        );
        roles.insert(request.role.label());
    }
    assert_eq!(
        roles.len(),
        5,
        "both probes, the worker, the gate and the reviewer: {roles:?}"
    );
}

#[cfg(not(unix))]
pub(super) fn every_container_keeps_the_images_user_off_unix() {
    let fixture = Fixture::new("container-user", true);
    let runner = fixture.runner();
    for request in requests(&fixture.task_a) {
        let plan = runner.plan(&request).expect("plans");
        assert_eq!(plan.launch.spec.user, None, "{:?}", request.role);
        assert!(
            !crate::runner::container::docker_create_arguments(&plan.launch.spec)
                .expect("the planned mounts are carried exactly")
                .contains(&"--user".to_owned()),
            "{:?}",
            request.role
        );
    }
}

pub(super) fn the_credential_volume_is_mounted_exactly_when_its_location_is_supplied() {
    let fixture = Fixture::new("creds", true);
    let with_volumes = fixture.runner();
    let without_volumes = ContainerRunner::new(
        RunnerPolicy {
            credential_volumes: None,
            ..container_policy()
        },
        fixture.identity.clone(),
        &fixture.repo,
        fixtures::plain_checkout(&fixture.repo.join(".git")),
        image_environment(),
        Box::new(fixture.runtime.clone()),
    )
    .expect("a container policy with no volumes")
    .with_poll(Duration::ZERO);

    let mut mounted = 0_usize;
    let mut cells = 0_usize;
    let mut volume_names: BTreeSet<String> = BTreeSet::new();
    for (recorded, runner) in [(true, &with_volumes), (false, &without_volumes)] {
        for request in requests(&fixture.task_a) {
            let plan = runner.plan(&request).expect("plans");
            let volume = plan.mounts().iter().find_map(|mount| match mount {
                Mount::Volume { name, target, .. } => Some((name.clone(), target.clone())),
                Mount::Path { .. } | Mount::Tmpfs { .. } => None,
            });
            let key = request.agent.as_ref().and_then(host::credential_location);
            let in_env = key.and_then(|key| {
                plan.env()
                    .iter()
                    .find(|(name, _)| name == key)
                    .map(|(_, value)| value.clone())
                    .filter(|value| !value.is_empty())
            });
            let expected =
                recorded && supplies_credential_location(&request.role) && request.agent.is_some();
            if let Some(key) = key {
                assert!(
                    plan.env().iter().any(|(name, _)| name == key),
                    "{} (recorded: {recorded}): `{key}` is not named at all, so the recorded \
                     image's own value reaches the container",
                    request.role
                );
            }
            assert_eq!(
                volume.is_some(),
                expected,
                "{} (recorded: {recorded}) mounted {volume:?}",
                request.role
            );
            assert_eq!(
                in_env.is_some(),
                volume.is_some(),
                "{}: the mount and the location disagree — {volume:?} vs {in_env:?}",
                request.role
            );
            if let (Some((name, target)), Some(value)) = (volume, in_env) {
                assert_eq!(
                    target, value,
                    "{}: the variable points elsewhere",
                    request.role
                );
                volume_names.insert(name);
                mounted += 1;
            }
            assert_eq!(
                runner
                    .credential_volume_for(&request.role, request.agent.as_ref())
                    .is_some(),
                expected,
                "{}",
                request.role
            );
            cells += 1;
        }
    }
    assert_eq!(cells, 10, "five roles crossed with recorded/absent");
    assert_eq!(mounted, 3, "implement, review and the agent probe, once");

    let mut hostile_cells = 0_usize;
    for request in hostile_bindings(&fixture.task_a) {
        assert!(request.agent.is_some(), "the fixture bound no agent");
        assert!(
            !supplies_credential_location(&request.role),
            "{}: this role does take credentials, so the cell is not hostile",
            request.role
        );
        assert!(
            fixture
                .runtime
                .volume_present("upstroke-creds-claude")
                .expect("reachable"),
            "the volume this role must not receive does not exist"
        );
        let plan = with_volumes.plan(&request).expect("plans");
        assert!(
            !plan
                .mounts()
                .iter()
                .any(|mount| matches!(mount, Mount::Volume { .. })),
            "{}: a role that takes no credentials was handed a credential volume — \
             `host-v1` refuses this shape whatever agent the request names",
            request.role
        );
        assert_eq!(
            plan.env()
                .iter()
                .find(|(key, _)| key == "CLAUDE_CONFIG_DIR")
                .map(|(_, value)| value.as_str()),
            Some(""),
            "{}: and it was told where they live",
            request.role
        );
        assert_eq!(
            with_volumes.credential_volume_for(&request.role, request.agent.as_ref()),
            None,
            "{}",
            request.role
        );
        hostile_cells += 1;
    }
    assert_eq!(
        hostile_cells, 2,
        "a gate and a shell probe, each bound anyway"
    );
    assert_eq!(
        volume_names,
        BTreeSet::from(["upstroke-creds-claude".to_owned()]),
        "the volume is the one the record names for that agent"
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

pub(super) fn every_container_is_created_from_the_recorded_id_even_after_the_reference_moves() {
    let fixture = Fixture::new("recorded-id", true);
    let runner = fixture.runner();
    let request = gate_request(
        ShellKind::Sh.spec("exit 0"),
        fixture.task_a.clone(),
        Duration::from_secs(10),
        gate_id(0),
    );

    let before = runner.plan(&request).expect("plans");
    assert_eq!(before.launch.spec.image_id, IMAGE_ID);

    fixture
        .runtime
        .fake()
        .move_tag(IMAGE_REFERENCE, OTHER_IMAGE_ID);
    assert_eq!(
        fixture
            .runtime
            .image_by_reference(IMAGE_REFERENCE)
            .expect("reachable")
            .expect("present")
            .id,
        OTHER_IMAGE_ID,
        "the fixture did not move the reference"
    );
    let after = runner.plan(&request).expect("plans");
    assert_eq!(
        after.launch.spec.image_id, IMAGE_ID,
        "a moved reference changed what executes (INV-23, DESIGN.md:610)"
    );

    fixture.trace.clear();
    runner.run_blocking(&request).expect("runs");
    assert_eq!(
        fixture
            .trace
            .ops()
            .iter()
            .filter(|op| **op == RuntimeOp::Create)
            .count(),
        1
    );
    assert_eq!(
        fixture
            .trace
            .ops()
            .iter()
            .filter(|op| **op == RuntimeOp::InspectImageByReference)
            .count(),
        0,
        "the runner resolved a reference on the way to creating a container"
    );
}

pub(super) fn a_policy_that_is_not_a_container_policy_is_refused_at_construction() {
    let fixture = Fixture::new("policy", true);
    let cases: Vec<(&str, RunnerPolicy)> = vec![
        ("a host policy", crate::runner::policy::host_policy()),
        (
            "a container policy with no image",
            RunnerPolicy {
                image: None,
                ..container_policy()
            },
        ),
        (
            "a container policy with an empty image id",
            RunnerPolicy {
                image: Some(ImageIdentity {
                    reference: IMAGE_REFERENCE.to_owned(),
                    id: String::new(),
                    digest: None,
                }),
                ..container_policy()
            },
        ),
        (
            "a container kind under the host contract",
            RunnerPolicy {
                policy: RunnerContract::HostV1,
                ..container_policy()
            },
        ),
    ];
    for (tag, policy) in cases {
        ContainerRunner::new(
            policy,
            fixture.identity.clone(),
            &fixture.repo,
            fixtures::plain_checkout(&fixture.repo.join(".git")),
            image_environment(),
            Box::new(fixture.runtime.clone()),
        )
        .err()
        .unwrap_or_else(|| panic!("{tag} was accepted"));
    }
    let runner = ContainerRunner::new(
        container_policy(),
        fixture.identity.clone(),
        &fixture.repo,
        fixtures::plain_checkout(&fixture.repo.join(".git")),
        image_environment(),
        Box::new(fixture.runtime.clone()),
    )
    .expect("accepted");
    assert_eq!(
        runner.policy_digest(),
        crate::runner::policy::runner_policy_sha256(&container_policy())
    );
    assert!(runner.policy_digest().starts_with("sha256:"));
}

pub(super) fn two_incarnations_of_one_probe_are_two_container_invocations() {
    let fixture = Fixture::new("epochs", true);
    let mut names = BTreeSet::new();
    let mut intents = BTreeSet::new();
    for incarnation in [INCARNATION_1, INCARNATION_2] {
        for invocation in [shell_probe_id(), agent_probe_id("claude-code")] {
            let identity = RunIdentity {
                incarnation: incarnation.to_owned(),
                ..fixture.identity.clone()
            };
            let runner = fixture.runner_with(identity);
            let request = if invocation.render().starts_with("p.shell") {
                host::shell_probe_request(ShellKind::Sh, fixture.task_a.clone(), invocation.clone())
            } else {
                crate::agent::probe_request(
                    "claude-code",
                    ShellKind::Sh.spec("claude --version"),
                    0,
                    Duration::from_secs(10),
                )
                .expect("an agent probe request")
            };
            let plan = runner.plan(&request).expect("plans");
            names.insert(plan.launch.name.as_str().to_owned());
            intents.insert(plan.launch.name.intent_path(&fixture.private_root));
            assert_eq!(
                plan.launch.intent.incarnation, incarnation,
                "the record does not carry the incarnation it was built for"
            );
        }
    }
    assert_eq!(shell_probe_id().render(), shell_probe_id().render());
    assert_eq!(names.len(), 4, "{names:?}");
    assert_eq!(intents.len(), 4, "{intents:?}");
}

pub(super) fn probe_and_execution_compose_through_one_code_path() {
    let source = std::fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("src")
            .join("runner")
            .join("container")
            .join("exec.rs"),
    )
    .expect("read this module");
    let production = crate::effects::blank_comments(&crate::effects::production_region(&source));
    assert_eq!(
        production.matches("self.environment.compose(").count(),
        1,
        "the environment is composed in more than one place"
    );
    assert_eq!(
        production.matches("self.plan(").count(),
        1,
        "a request becomes a plan in more than one place"
    );
    assert_eq!(
        production.matches("self.mounts(").count(),
        1,
        "the mount set is built in more than one place"
    );

    let fixture = Fixture::new("parity-probe", true);
    let runner = fixture.runner();
    let overlay = (
        "CLAUDE_CODE_MAX_OUTPUT_TOKENS".to_owned(),
        "8000".to_owned(),
    );
    let pairs: Vec<(&str, RunnerRequest, RunnerRequest)> = vec![
        (
            "the agent probe and the worker it certifies",
            crate::agent::probe_request(
                "claude-code",
                ShellKind::Sh
                    .spec("claude --version")
                    .env(&overlay.0, &overlay.1),
                0,
                Duration::from_secs(10),
            )
            .expect("an agent probe request"),
            worker_request(
                ShellKind::Sh.spec("claude -p").env(&overlay.0, &overlay.1),
                fixture.task_a.clone(),
                AgentId::new("claude-code"),
                Duration::from_secs(10),
                worker_id(0),
            ),
        ),
        (
            "the shell probe and the gate it certifies",
            host::shell_probe_request(ShellKind::Sh, fixture.task_a.clone(), shell_probe_id()),
            gate_request(
                ShellKind::Sh.spec("cargo test"),
                fixture.task_a.clone(),
                Duration::from_secs(10),
                gate_id(0),
            ),
        ),
    ];
    for (tag, probe, execution) in pairs {
        let probed = runner.plan(&probe).expect("plans");
        let executed = runner.plan(&execution).expect("plans");
        assert_eq!(
            probed.launch.spec.image_id, executed.launch.spec.image_id,
            "{tag}: two boundaries"
        );
        let composed = |plan: &InvocationPlan| -> BTreeMap<String, String> {
            plan.env().iter().cloned().collect()
        };
        assert_eq!(
            composed(&probed),
            composed(&executed),
            "{tag}: pre-flight certifies an environment the attempt does not run in"
        );
        let probe_targets: BTreeSet<&str> = probed.mounts().iter().map(Mount::target).collect();
        let execution_targets: BTreeSet<&str> =
            executed.mounts().iter().map(Mount::target).collect();
        assert!(
            probe_targets.is_subset(&execution_targets),
            "{tag}: {probe_targets:?} vs {execution_targets:?}"
        );
        let difference: BTreeSet<&&str> = execution_targets.difference(&probe_targets).collect();
        assert_eq!(
            difference,
            BTreeSet::from([
                &"/upstroke/workspace",
                &"/upstroke/gitview",
                &"/upstroke/gitobjects",
                &"/upstroke/workspace/.git",
            ]),
            "{tag}: the probe and the execution differ by something other than the worktree"
        );
    }
}

pub(super) fn the_working_directory_is_the_runners_own_for_every_role() {
    let fixture = Fixture::new("workdir", true);
    let runner = fixture.runner();
    let mut seen: BTreeMap<String, String> = BTreeMap::new();
    for request in requests(&fixture.task_a) {
        let plan = runner.plan(&request).expect("plans");
        let workdir =
            plan.launch.spec.workdir.clone().unwrap_or_else(|| {
                panic!("{}: the image chose the working directory", request.role)
            });
        seen.insert(request.role.label(), workdir);
    }
    assert_eq!(
        seen,
        BTreeMap::from([
            ("implement".to_owned(), "/upstroke/workspace".to_owned()),
            ("gate".to_owned(), "/upstroke/workspace".to_owned()),
            ("review".to_owned(), "/upstroke/workspace".to_owned()),
            ("probe(shell)".to_owned(), "/tmp".to_owned()),
            ("probe(claude-code)".to_owned(), "/tmp".to_owned()),
        ]),
        "the working directory rule moved"
    );
    for request in requests(&fixture.task_a) {
        let plan = runner.plan(&request).expect("plans");
        let workdir = plan.launch.spec.workdir.clone().expect("pinned");
        assert!(
            plan.mounts().iter().any(|mount| mount.target() == workdir),
            "{}: the working directory `{workdir}` is not a declared mount",
            request.role
        );
    }
}

pub(super) fn a_cwd_relative_or_absent_path_refuses_every_role_before_any_effect() {
    let fixture = Fixture::new("hostile-path", true);
    let cases: Vec<(&str, ContainerEnvironment, &str)> = vec![
        (
            "a relative component",
            ContainerEnvironment::from_image(vec![(
                "PATH".to_owned(),
                CWD_RELATIVE_PATH.to_owned(),
            )]),
            "DESIGN.md:612",
        ),
        (
            "no PATH at all — the production default",
            ContainerEnvironment::inherited(),
            "names no `PATH`",
        ),
    ];
    let mut refused = 0_usize;
    for (tag, environment, expected) in cases {
        let runner = ContainerRunner::new(
            container_policy(),
            fixture.identity.clone(),
            &fixture.repo,
            fixtures::plain_checkout(&fixture.repo.join(".git")),
            environment,
            Box::new(fixture.runtime.clone()),
        )
        .expect("a container policy");
        for request in requests(&fixture.task_a) {
            let refusal = runner
                .plan(&request)
                .expect_err("an environment that cannot certify resolution is refused");
            assert!(
                refusal.to_string().contains(expected),
                "{tag} / {}: {refusal}",
                request.role
            );
            refused += 1;
        }
    }
    assert_eq!(refused, 2 * 5, "two hostile bases crossed with five roles");

    assert!(
        list_intents(&fixture.private_root)
            .expect("scan")
            .is_empty()
    );
    assert!(fixture.runtime.fake().container_names().is_empty());

    let runner = fixture.runner();
    let mut supplied: BTreeSet<String> = BTreeSet::new();
    for request in requests(&fixture.task_a) {
        let plan = runner.plan(&request).expect("plans");
        supplied.insert(
            plan.env()
                .iter()
                .find(|(key, _)| key == "PATH")
                .map(|(_, value)| value.clone())
                .expect("the runner supplies PATH"),
        );
    }
    assert_eq!(
        supplied,
        BTreeSet::from([IMAGE_PATH.to_owned()]),
        "the five roles do not execute under one PATH"
    );
}
