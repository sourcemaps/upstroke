#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

fn challenge_every_scope(truthful: &Path, probe: &Path) -> Vec<(&'static str, std::ffi::OsString)> {
    vec![
        ("GIT_CONFIG_SYSTEM", truthful.as_os_str().to_owned()),
        ("GIT_CONFIG_NOSYSTEM", "0".into()),
        ("GIT_CONFIG_GLOBAL", truthful.as_os_str().to_owned()),
        ("GIT_CONFIG_COUNT", "1".into()),
        ("GIT_CONFIG_KEY_0", "core.useReplaceRefs".into()),
        ("GIT_CONFIG_VALUE_0", "true".into()),
        (
            "GIT_CONFIG_PARAMETERS",
            "'core.useReplaceRefs'='true'".into(),
        ),
        (ROLE_PROBE, probe.as_os_str().to_owned()),
    ]
}

const OVERLAY_SAYS_TRUE: [(&str, &str); 4] = [
    ("GIT_CONFIG_COUNT", "1"),
    ("GIT_CONFIG_KEY_0", "core.useReplaceRefs"),
    ("GIT_CONFIG_VALUE_0", "true"),
    ("GIT_CONFIG_PARAMETERS", "'core.useReplaceRefs'='true'"),
];

fn assert_every_scope_says_true(repo: &Path) {
    let scopes = git_in(
        repo,
        &["config", "--show-scope", "--get-all", "core.useReplaceRefs"],
    );
    for scope in ["system", "global", "local", "worktree"] {
        assert!(
            scopes.lines().any(|line| line == format!("{scope}\ttrue")),
            "the challenge must reach Git at `{scope}` scope: {scopes:?}"
        );
    }
    assert_eq!(
        scopes
            .lines()
            .filter(|line| *line == "command\ttrue")
            .count(),
        2,
        "and at command scope twice, `GIT_CONFIG_COUNT` and `GIT_CONFIG_PARAMETERS`: {scopes:?}"
    );
    assert!(
        !scopes.contains("false"),
        "nothing the operator has says `false`: {scopes:?}"
    );
}

fn configuration_of(repo: &Path, also: &[&Path]) -> Vec<(PathBuf, Vec<u8>)> {
    let common = PathBuf::from(
        git_in(
            repo,
            &["rev-parse", "--path-format=absolute", "--git-common-dir"],
        )
        .trim(),
    );
    let mut files: Vec<PathBuf> = also.iter().map(|file| file.to_path_buf()).collect();
    let mut named: Vec<PathBuf> = fs::read_dir(&common)
        .expect("the common directory")
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .is_some_and(|name| name.to_string_lossy().starts_with("config"))
        })
        .collect();
    named.sort();
    files.extend(named);
    files
        .into_iter()
        .map(|file| {
            let bytes = fs::read(&file).expect("a configuration file");
            (file, bytes)
        })
        .collect()
}

pub(super) fn run_the_v1_conductor_keeps_every_role_on_the_recorded_graph_of_its_own_repository() {
    let tree = temp_engine_scratch("v1-role-graph");
    let truthful = tree.path().join("true.gitconfig");
    fs_write(&truthful, "[core]\n\tuseReplaceRefs = true\n").expect("a `true` for two scopes");
    let status = crate::workspace_manager::fixture::run_challenged_replacement_witness_child(
        "engine::tests::facade_and_probes::v1_role_graph_helper",
        &challenge_every_scope(&truthful, tree.path()),
    );
    assert!(
        status.success(),
        "the child runs and resumes a v0.1 run whose worker, gates and reviewers each read \
         a repository with blob, tree and commit replacements, under `core.useReplaceRefs = \
         true` at every scope, and ended {status:?}"
    );
}

pub(super) fn run_v1_role_graph_helper() {
    if crate::util::test_ambient::env_var_os(crate::workspace_manager::fixture::REPLACEMENT_WITNESS)
        .is_none()
    {
        return;
    }
    let probe = PathBuf::from(
        crate::util::test_ambient::env_var_os(ROLE_PROBE).expect("the probe's directory"),
    );
    let truthful = PathBuf::from(
        crate::util::test_ambient::env_var_os("GIT_CONFIG_GLOBAL").expect("the challenge"),
    );
    fs_create_dir_all(probe.join("fixtures")).expect("the fixtures' parent");
    fs_create_dir_all(probe.join("log")).expect("the records' directory");

    let (_tree, repo) = temp_engine_repo("v1g");
    seed(
        &repo,
        "## Implement the widget\n<!-- upstroke: id=t1 kind=implement depends= -->\n",
        Some(&format!(
            "[interaction]\nmode = \"never\"\n\n\
             [routing]\nimplement = {{ chain = [\"small\"], attempts_per = 1 }}\n\n{}",
            role_probe_gates()
        )),
    );
    let (blob, spec) = install_a_replaced_graph(&repo, &probe);
    let include = private_root_for(&repo)
        .join("git")
        .join("recorded-objects.gitconfig");
    fs_write(
        probe.join("spec"),
        format!("include {}\n{spec}", include.display()),
    )
    .expect("the probe's spec");
    assert_every_scope_says_true(&repo);
    assert_eq!(
        git_in(&repo, &["cat-file", "-p", &blob]).trim(),
        "replacing-blob",
        "the operator's own Git honours the replacements, or nothing below is measured"
    );
    let configuration = configuration_of(&repo, &[&truthful]);

    let mut opts = options(&repo);
    opts.config_path = Some(repo.join("upstroke.toml"));
    let probing =
        RoleProbe::new(&OVERLAY_SAYS_TRUE).reading_as_the_operator(&probe.join("log"), &blob);
    let first = run_with(
        &opts,
        &source(vec![Effect::EditFile], vec![ReviewBehavior::Fail]).probing_with(probing.clone()),
    )
    .expect("the first run");
    assert_eq!(first.outcome(), RunOutcome::Parked, "{first:?}");
    let (records, operator) = take_role_and_operator_records(&probe);
    assert_every_role_read_the_recorded_graph(&records, "the first run");
    assert!(
        !operator.is_empty()
            && operator
                .iter()
                .all(|line| line == "operator blob replacing-blob"),
        "while the run's roles read the recorded graph, the operator's own Git kept reading \
         the replacements: {operator:?}"
    );
    assert_eq!(
        configuration_of(&repo, &[&truthful]),
        configuration,
        "the run changed no Git configuration"
    );
    assert_eq!(
        fs::read(&include).expect("the include"),
        crate::runner::host::RECORDED_OBJECTS_INCLUDE
    );

    fs_remove_file(&include).expect("the include, gone before the resume");
    let question = first
        .questions
        .first()
        .expect("a question was raised")
        .question
        .id
        .to_string();
    submit_answer(
        &repo,
        &question[..8],
        crate::answer::Reply::Text("the widget lives in src/widget.rs".to_owned()),
    )
    .expect("answer");
    let resumed = resume_with(
        &resume_options(&repo, &first.run_id),
        &source(vec![Effect::EditFile], vec![ReviewBehavior::Pass]).probing_with(probing),
    )
    .expect("the resume");
    assert_eq!(resumed.outcome(), RunOutcome::Complete, "{resumed:?}");
    assert!(committed(&resumed, "t1"), "{resumed:?}");
    let (records, operator) = take_role_and_operator_records(&probe);
    assert_every_role_read_the_recorded_graph(&records, "the resume");
    assert!(
        !operator.is_empty()
            && operator
                .iter()
                .all(|line| line == "operator blob replacing-blob"),
        "{operator:?}"
    );
    assert_eq!(
        fs::read(&include).expect("the include the resume wrote again"),
        crate::runner::host::RECORDED_OBJECTS_INCLUDE
    );
    assert_eq!(
        configuration_of(&repo, &[&truthful]),
        configuration,
        "the resume changed no Git configuration"
    );
    assert_eq!(
        git_in(&repo, &["cat-file", "-p", &blob]).trim(),
        "replacing-blob",
        "and afterwards the operator's Git still honours the replacements"
    );
    assert_eq!(
        git_in(
            &repo,
            &[
                "--no-replace-objects",
                "-c",
                "core.useReplaceRefs=false",
                "show",
                "HEAD:candidate.txt"
            ]
        )
        .trim(),
        "recorded-candidate",
        "the task committed the bytes its worker wrote, not the replacement it installed"
    );
}

pub(super) fn run_a_refused_an_interrupted_and_a_resumed_v1_run_leave_git_configuration_as_they_found_it()
 {
    let tree = temp_engine_scratch("v1-configuration");
    let truthful = tree.path().join("true.gitconfig");
    fs_write(&truthful, "[core]\n\tuseReplaceRefs = true\n").expect("a `true` for two scopes");
    let status = crate::workspace_manager::fixture::run_challenged_replacement_witness_child(
        "engine::tests::facade_and_probes::v1_configuration_helper",
        &challenge_every_scope(&truthful, tree.path()),
    );
    assert!(
        status.success(),
        "the child refuses a run over a dirty checkout, kills one inside its attempt and \
         resumes it, comparing every Git configuration file after each, and ended {status:?}"
    );
}

pub(super) fn run_v1_configuration_helper() {
    if crate::util::test_ambient::env_var_os(crate::workspace_manager::fixture::REPLACEMENT_WITNESS)
        .is_none()
    {
        return;
    }
    let probe = PathBuf::from(
        crate::util::test_ambient::env_var_os(ROLE_PROBE).expect("the probe's directory"),
    );
    let truthful = PathBuf::from(
        crate::util::test_ambient::env_var_os("GIT_CONFIG_GLOBAL").expect("the challenge"),
    );
    let (_tree, repo) = temp_engine_repo("v1c");
    seed(
        &repo,
        "## Implement the widget\n<!-- upstroke: id=t1 kind=implement depends= -->\n",
        Some(&format!(
            "[interaction]\nmode = \"never\"\n\n\
             [routing]\nimplement = {{ chain = [\"small\"], attempts_per = 1 }}\n\n{}",
            role_probe_gates()
        )),
    );
    let (blob, spec) = install_a_replaced_graph(&repo, &probe);
    write_probe_spec(&probe, &repo, &spec);
    assert_every_scope_says_true(&repo);
    let configuration = configuration_of(&repo, &[&truthful]);
    let mut opts = options(&repo);
    opts.config_path = Some(repo.join("upstroke.toml"));

    fs_write(repo.join("stray.txt"), "stray\n").expect("a stray file");
    let refused = run_with(
        &opts,
        &fake(Effect::EditFile).probing_with(RoleProbe::new(&OVERLAY_SAYS_TRUE)),
    )
    .expect_err("a checkout with a stray file is refused")
    .to_string();
    assert!(refused.contains("not clean"), "{refused}");
    assert_eq!(
        configuration_of(&repo, &[&truthful]),
        configuration,
        "a refused run changed no Git configuration"
    );
    fs_remove_file(repo.join("stray.txt")).expect("the stray file, gone");

    let died = TestCommand::new(std::env::current_exe().expect("this test binary"))
        .args([
            "--exact",
            "engine::tests::facade_and_probes::v1_interrupted_run_helper",
            "--ignored",
            "--nocapture",
        ])
        .env("UPSTROKE_V1_INTERRUPTED_REPO", &repo)
        .output()
        .expect("spawn the run that dies");
    assert_eq!(
        died.status.code(),
        Some(CRASH_EXIT_CODE),
        "the run must die inside its attempt: {}",
        String::from_utf8_lossy(&died.stderr)
    );
    assert_eq!(
        configuration_of(&repo, &[&truthful]),
        configuration,
        "an interrupted run changed no Git configuration"
    );
    let run_id = rundir::latest_run(&repo).expect("the interrupted run");

    let include = include_for(&repo);
    fs_remove_file(&include).expect("the include both runs wrote, gone before the resume");
    let resumed = resume_with(
        &resume_options(&repo, &run_id),
        &fake(Effect::EditFile).probing_with(
            RoleProbe::new(&OVERLAY_SAYS_TRUE).reading_as_the_operator(&probe.join("log"), &blob),
        ),
    )
    .expect("the resume");
    let (records, operator) = take_role_and_operator_records(&probe);
    assert_eq!(
        resumed.outcome(),
        RunOutcome::Complete,
        "{resumed:?}\n{records:#?}"
    );
    assert_every_role_read_the_recorded_graph(&records, "the resume of an interrupted run");
    assert!(
        !operator.is_empty()
            && operator
                .iter()
                .all(|line| line == "operator blob replacing-blob"),
        "{operator:?}"
    );
    assert_eq!(
        fs::read(&include).expect("the include the resume wrote again"),
        crate::runner::host::RECORDED_OBJECTS_INCLUDE
    );
    assert_eq!(
        configuration_of(&repo, &[&truthful]),
        configuration,
        "the resume changed no Git configuration"
    );
}

pub(super) fn run_v1_interrupted_run_helper() {
    let Some(repo) = crate::util::test_ambient::env_var_os("UPSTROKE_V1_INTERRUPTED_REPO") else {
        return;
    };
    let repo = PathBuf::from(repo);
    let mut opts = options(&repo);
    opts.config_path = Some(repo.join("upstroke.toml"));
    let _ = run_with(
        &opts,
        &fake(Effect::Exit).probing_with(RoleProbe::new(&OVERLAY_SAYS_TRUE)),
    );
    std::process::exit(0);
}

pub(super) fn run_sibling_v1_runs_in_one_repository_share_one_include_and_keep_their_roles_recorded()
 {
    let tree = temp_engine_scratch("v1-siblings");
    let status = crate::workspace_manager::fixture::run_challenged_replacement_witness_child(
        "engine::tests::facade_and_probes::v1_siblings_helper",
        &[(ROLE_PROBE, tree.path().as_os_str().to_owned())],
    );
    assert!(
        status.success(),
        "the child starts two v0.1 runs at once, in two linked worktrees of one repository \
         with replacements, over one private root with no include in it yet, and ended \
         {status:?}"
    );
}

pub(super) fn run_v1_siblings_helper() {
    if crate::util::test_ambient::env_var_os(crate::workspace_manager::fixture::REPLACEMENT_WITNESS)
        .is_none()
    {
        return;
    }
    crate::workspace_manager::fixture::assert_replacement_controls_pinned("v1-siblings");
    let probe = PathBuf::from(
        crate::util::test_ambient::env_var_os(ROLE_PROBE).expect("the probe's directory"),
    );
    let (_tree, repo) = temp_engine_repo("v1s");
    seed(
        &repo,
        "## Implement the widget\n<!-- upstroke: id=t1 depends= -->\n",
        Some(&format!(
            "[interaction]\nmode = \"never\"\n\n{}",
            role_probe_gates()
        )),
    );
    let (blob, spec) = install_a_replaced_graph(&repo, &probe);
    let home = private_root_for(&repo);
    assert!(!home.exists(), "no run has written an include yet");
    let mut checkouts = Vec::new();
    for sibling in ["a", "b"] {
        let checkout = repo.with_file_name(format!("sibling-{sibling}"));
        git_in(
            &repo,
            &[
                "--no-replace-objects",
                "-c",
                "core.useReplaceRefs=false",
                "worktree",
                "add",
                "-q",
                "-b",
                &format!("sibling-{sibling}"),
                &checkout.to_string_lossy(),
            ],
        );
        git_in(
            &checkout,
            &["config", "--worktree", "core.useReplaceRefs", "true"],
        );
        assert_eq!(
            private_root_for(&checkout),
            home,
            "both siblings' runs keep their private half, and the include, under one root"
        );
        let records = probe.join(format!("sibling-{sibling}"));
        write_probe_spec(
            &records,
            &checkout,
            &spec.replace("-candidate", &format!("-candidate-{sibling}")),
        );
        checkouts.push((sibling, checkout, records));
    }
    let configuration = configuration_of(&repo, &[]);
    let children: Vec<_> = checkouts
        .into_iter()
        .map(|(sibling, checkout, records)| {
            let child = TestCommand::new(std::env::current_exe().expect("this test binary"))
                .args([
                    "--exact",
                    "engine::tests::facade_and_probes::v1_sibling_run_helper",
                    "--ignored",
                    "--nocapture",
                ])
                .env("UPSTROKE_V1_SIBLING_CHECKOUT", &checkout)
                .env(ROLE_PROBE, &records)
                .spawn()
                .expect("spawn a sibling run");
            (sibling, records, child)
        })
        .collect();
    let ended: Vec<_> = children
        .into_iter()
        .map(|(sibling, records, mut child)| {
            (sibling, records, child.wait().expect("a sibling run"))
        })
        .collect();
    for (sibling, records, status) in ended {
        assert!(status.success(), "sibling {sibling} ended {status:?}");
        let (records, _) = take_role_and_operator_records(&records);
        assert_every_role_read_the_recorded_graph(&records, &format!("sibling {sibling}"));
    }
    assert_eq!(
        fs::read(home.join("git").join("recorded-objects.gitconfig")).expect("the shared include"),
        crate::runner::host::RECORDED_OBJECTS_INCLUDE
    );
    assert_eq!(
        configuration_of(&repo, &[]),
        configuration,
        "two runs at once changed no Git configuration"
    );
    assert_eq!(
        git_in(&repo, &["cat-file", "-p", &blob]).trim(),
        "replacing-blob",
        "and the operator's Git still honours the replacements"
    );
}

pub(super) fn run_v1_sibling_run_helper() {
    let Some(checkout) = crate::util::test_ambient::env_var_os("UPSTROKE_V1_SIBLING_CHECKOUT")
    else {
        return;
    };
    let checkout = PathBuf::from(checkout);
    let mut opts = options(&checkout);
    opts.config_path = Some(checkout.join("upstroke.toml"));
    let report = run_with(
        &opts,
        &fake(Effect::EditFile).probing_with(RoleProbe::new(&[])),
    )
    .expect("a sibling run");
    assert_eq!(report.outcome(), RunOutcome::Complete, "{report:?}");
}
