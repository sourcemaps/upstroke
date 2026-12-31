#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

pub(super) fn run_a_gate_that_replaces_objects_in_its_own_fixture_passes_under_the_v1_runner() {
    let tree = temp_engine_scratch("v1-own-fixture");
    let status = crate::workspace_manager::fixture::run_challenged_replacement_witness_child(
        "engine::tests::facade_and_probes::v1_own_fixture_helper",
        &[(ROLE_PROBE, tree.path().as_os_str().to_owned())],
    );
    assert!(
        status.success(),
        "the child runs a v0.1 task in a repository with nothing under `refs/replace/`, \
         whose worker, gate and reviewer each create a repository of their own, install a \
         replacement in it and read it back, and ended {status:?}"
    );
}

pub(super) fn run_v1_own_fixture_helper() {
    if crate::util::test_ambient::env_var_os(crate::workspace_manager::fixture::REPLACEMENT_WITNESS)
        .is_none()
    {
        return;
    }
    crate::workspace_manager::fixture::assert_replacement_controls_pinned("v1-own-fixture");
    let probe = PathBuf::from(
        crate::util::test_ambient::env_var_os(ROLE_PROBE).expect("the probe's directory"),
    );
    let (_tree, repo) = temp_engine_repo("v1o");
    seed(
        &repo,
        "## Implement the widget\n<!-- upstroke: id=t1 depends= -->\n",
        Some(&format!(
            "[interaction]\nmode = \"never\"\n\n{}",
            role_probe_gates()
        )),
    );
    assert!(
        git_in(&repo, &["replace", "-l"]).trim().is_empty(),
        "the managed repository holds no replacement"
    );
    write_probe_spec(&probe, &repo, "");
    let mut opts = options(&repo);
    opts.config_path = Some(repo.join("upstroke.toml"));
    let report = run_with(
        &opts,
        &fake(Effect::EditFile).probing_with(RoleProbe::new(&[])),
    )
    .expect("the run");
    let (records, _) = take_role_and_operator_records(&probe);
    assert_eq!(
        report.outcome(),
        RunOutcome::Complete,
        "{report:?}\n{records:#?}"
    );
    assert_every_role_read_the_recorded_graph(&records, "the run");
}

pub(super) fn run_the_v1_include_names_the_managed_repository_however_its_path_is_spelled() {
    let tree = temp_engine_scratch("v1-shapes");
    let status = crate::workspace_manager::fixture::run_challenged_replacement_witness_child(
        "engine::tests::facade_and_probes::v1_shapes_helper",
        &[(ROLE_PROBE, tree.path().as_os_str().to_owned())],
    );
    assert!(
        status.success(),
        "the child runs a v0.1 task in repositories with replacements whose paths carry \
         glob characters, spaces and a quote, that are entered through a symbolic link, \
         keep their Git directory elsewhere or behind a link, are linked worktrees, or are \
         spelled in another case, and ended {status:?}"
    );
}

fn shaped_engine_repo(repo: &Path) {
    git_in(repo, &["config", "user.email", "test@upstroke.local"]);
    git_in(repo, &["config", "user.name", "upstroke tests"]);
    fs_write(repo.join("README.md"), "seed\n").expect("seed");
    seed(
        repo,
        "## Implement the widget\n<!-- upstroke: id=t1 depends= -->\n",
        Some(&format!(
            "[interaction]\nmode = \"never\"\n\n{}",
            role_probe_gates()
        )),
    );
}

pub(super) fn run_v1_shapes_helper() {
    if crate::util::test_ambient::env_var_os(crate::workspace_manager::fixture::REPLACEMENT_WITNESS)
        .is_none()
    {
        return;
    }
    crate::workspace_manager::fixture::assert_replacement_controls_pinned("v1-shapes");
    let probe = PathBuf::from(
        crate::util::test_ambient::env_var_os(ROLE_PROBE).expect("the probe's directory"),
    );
    let tree = temp_engine_scratch("v1p");
    let root = tree.path();
    let init = |repo: &Path, args: &[&str]| {
        fs_create_dir_all(repo).expect("the repository's directory");
        let mut all = vec!["init", "-q", "-b", "main"];
        all.extend_from_slice(args);
        git_in(repo, &all);
    };
    let mut shapes: Vec<(&str, PathBuf)> = Vec::new();

    let spelled = if cfg!(windows) {
        "a [x] '"
    } else {
        "a [x]*? '"
    };
    let repo = root.join(spelled).join("repo");
    init(&repo, &[]);
    shapes.push(("glob characters, spaces and a quote", repo));

    let store = root.join("s").join("store.git");
    let repo = root.join("s").join("repo");
    init(&repo, &["--separate-git-dir", &store.to_string_lossy()]);
    shapes.push(("a separate Git directory", repo));

    let main = root.join("l").join("main");
    init(&main, &[]);
    shaped_engine_repo(&main);
    let repo = root.join("l").join("repo");
    git_in(
        &main,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "linked",
            &repo.to_string_lossy(),
        ],
    );
    shapes.push(("entered through a linked worktree", repo));

    #[cfg(unix)]
    {
        let real = root.join("e").join("real");
        init(&real, &[]);
        let link = root.join("e").join("repo");
        fs_symlink(&real, &link).expect("a link to the repository");
        shapes.push(("entered through a symbolic link", link));

        let repo = root.join("g").join("repo");
        init(&repo, &[]);
        let elsewhere = root.join("g").join("elsewhere.git");
        fs_rename(repo.join(".git"), &elsewhere).expect("the Git directory, moved");
        fs_symlink(&elsewhere, repo.join(".git")).expect("a link to it");
        shapes.push(("a Git directory behind a symbolic link", repo));
    }
    if cfg!(any(windows, target_os = "macos")) {
        let repo = root.join("c").join("repo");
        init(&repo, &[]);
        shapes.push(("spelled in another case", root.join("c").join("REPO")));
    }

    for (shape, entry) in shapes {
        if shape != "entered through a linked worktree" {
            shaped_engine_repo(&entry);
        }
        let (blob, spec) = install_a_replaced_graph(&entry, &probe);
        write_probe_spec(&probe, &entry, &spec);
        let mut opts = options(&entry);
        opts.config_path = Some(entry.join("upstroke.toml"));
        let report = run_with(
            &opts,
            &fake(Effect::EditFile).probing_with(RoleProbe::new(&[])),
        )
        .unwrap_or_else(|error| panic!("{shape}: the run: {error}"));
        let (records, _) = take_role_and_operator_records(&probe);
        assert_eq!(
            report.outcome(),
            RunOutcome::Complete,
            "{shape}: {report:?}\n{records:#?}"
        );
        assert_every_role_read_the_recorded_graph(&records, shape);
        assert_eq!(
            git_in(&entry, &["cat-file", "-p", &blob]).trim(),
            "replacing-blob",
            "{shape}: the operator's Git still honours the replacements"
        );
    }
}
