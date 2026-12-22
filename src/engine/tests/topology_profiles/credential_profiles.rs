#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

fn profiled_pool_file(tree: &ScratchTree, profile: &Path) -> PathBuf {
    let path = tree.path().join("profiled-pools.toml");
    fs_write(
        &path,
        format!(
            "[pools.claude-max]\nkind = \"subscription-window\"\nagent = \"claude-code\"\n\
             profile = {}\n",
            toml::Value::String(profile.display().to_string())
        ),
    )
    .expect("the profiled pools file");
    path
}

pub(super) fn run_the_profiled_pool_fixture_writes_a_profile_toml_reads_back() {
    let (tree, _repo) = temp_engine_repo("profiled-pool-fixture-encoding");
    let profile = Path::new("/tmp/O'Brien/a \"b\"/c\\d");
    let path = profiled_pool_file(&tree, profile);
    let text = fs::read_to_string(&path).expect("read the profiled pools file");
    let table: toml::Table = toml::from_str(&text)
        .unwrap_or_else(|error| panic!("the fixture's file is not TOML: {error}\n{text}"));
    let read_back = table
        .get("pools")
        .and_then(|pools| pools.get("claude-max"))
        .and_then(|pool| pool.get("profile"))
        .and_then(toml::Value::as_str);
    assert_eq!(read_back, Some("/tmp/O'Brien/a \"b\"/c\\d"), "{text}");
}

const FIXTURE_OAUTH_TOKEN: &str = "sk-ant-oat01-engine-fixture-token-value";

fn an_oauth_token_is_set(key: &str) -> Option<std::ffi::OsString> {
    (key == "CLAUDE_CODE_OAUTH_TOKEN").then(|| std::ffi::OsString::from(FIXTURE_OAUTH_TOKEN))
}

fn no_oauth_token(_key: &str) -> Option<std::ffi::OsString> {
    None
}

fn assert_a_profile_refusal_created_nothing(
    refused: &UpstrokeError,
    repo: &Path,
    stub: &CountedStub,
) -> String {
    let said = refused.to_string();
    assert!(
        matches!(refused, UpstrokeError::Refused { .. }),
        "a refusal, not some other failure: {said}"
    );
    assert!(
        said.starts_with("pre-flight: "),
        "the pre-flight's refusal, in the shape a resume's takes: {said}"
    );
    assert!(
        said.ends_with(
            ". No agent CLI was started and no event was appended; correct the pools file or \
             the environment and run the same command again"
        ),
        "a profile refusal ends in its own closing sentence, true of a fresh run: {said}"
    );
    assert!(
        !said.contains("stopped at"),
        "refused before the run's creation began, not by a creation that then reclaimed what \
         it made: {said}"
    );
    assert_eq!(
        stub.asked(),
        (0, 0),
        "nothing was probed or built for the run: {said}"
    );
    assert_a_refused_creation_left_nothing(repo, &said);
    let private_runs = private_root_for(repo).join("runs");
    let private_halves: Vec<PathBuf> = match fs::read_dir(&private_runs) {
        Ok(entries) => entries
            .map(|entry| {
                entry
                    .unwrap_or_else(|error| {
                        panic!("read an entry of {}: {error}", private_runs.display())
                    })
                    .path()
            })
            .collect(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(error) => panic!("list {}: {error}", private_runs.display()),
    };
    assert_eq!(
        private_halves,
        Vec::<PathBuf>::new(),
        "no private half, committed or not: {said}"
    );
    let absent = |path: &Path| {
        matches!(
            fs::symlink_metadata(path),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound
        )
    };
    let namespace = repo.join(".upstroke");
    assert!(
        absent(&namespace),
        "no run exclusion and no public namespace: {} exists: {said}",
        namespace.display()
    );
    let home = private_root_for(repo);
    assert!(
        fs::symlink_metadata(&home).is_ok_and(|metadata| metadata.is_dir()),
        "the private root is still a directory: {}: {said}",
        home.display()
    );
    let held: Vec<PathBuf> = fs::read_dir(&home)
        .unwrap_or_else(|error| panic!("list {}: {error}", home.display()))
        .map(|entry| {
            entry
                .unwrap_or_else(|error| panic!("read an entry of {}: {error}", home.display()))
                .path()
        })
        .collect();
    assert_eq!(
        held,
        Vec::<PathBuf>::new(),
        "the private root is an empty directory: no include was published under it: {said}"
    );
    let lease = worktree_lock_path(repo);
    assert!(
        absent(&lease),
        "no worktree lease was taken: {} exists: {said}",
        lease.display()
    );
    said
}

fn host_policy() -> crate::topology::events::RunnerPolicy {
    crate::topology::events::RunnerPolicy {
        kind: crate::topology::events::RunnerKind::Host,
        policy: crate::topology::events::RunnerContract::HostV1,
        image: None,
        credential_volumes: None,
        mounts: Vec::new(),
    }
}

pub(super) fn run_a_fresh_schema_4_run_whose_pool_names_a_missing_profile_is_refused_before_anything_is_created()
 {
    let (tree, repo) = temp_engine_repo("topology-profile-missing");
    let missing = tree.path().join("no-such-profile");
    let mut opts = topology_options(&repo);
    opts.pools_path = Some(profiled_pool_file(&tree, &missing));
    opts.coordinator_environment = Some(no_oauth_token);
    let stub = CountedStub::new();

    let refused = run_with(&opts, &stub)
        .expect_err("a profile whose directory does not exist refuses the fresh run");
    let said = assert_a_profile_refusal_created_nothing(&refused, &repo, &stub);
    assert!(
        said.contains(&format!(
            "pool `claude-max` names the credential profile directory `{}`, which does not exist",
            missing.display()
        )),
        "the refusal names the pool and the path: {said}"
    );

    let mut pool = capacity::Pool::discovered(
        "claude-max",
        capacity::PoolKind::SubscriptionWindow,
        TOPOLOGY_STUB,
        Vec::new(),
    );
    pool.profile = Some(missing.display().to_string());
    let runner = crate::runner::host::HostRunner::new();
    let resumed = super::topology::preflight::RunPreflight::new(
        &runner,
        &stub,
        crate::gates::ShellKind::native(),
        &repo,
        vec![TOPOLOGY_STUB.to_owned()],
    )
    .with_pools(&[pool]);
    let on_resume =
        crate::runner::container::resolve::RunnerPreflight::certify(&resumed, &host_policy())
            .expect_err("a resume's pre-flight refuses the same profile");
    assert_eq!(
        said,
        on_resume.to_string(),
        "one refusal, worded once, on both paths"
    );
}

pub(super) fn run_a_fresh_schema_4_run_whose_pool_names_a_relative_profile_is_refused_before_anything_is_created()
 {
    let (tree, repo) = temp_engine_repo("topology-profile-relative");
    let mut opts = topology_options(&repo);
    opts.pools_path = Some(profiled_pool_file(&tree, Path::new(".")));
    opts.coordinator_environment = Some(no_oauth_token);
    let stub = CountedStub::new();

    let refused = run_with(&opts, &stub)
        .expect_err("a relative profile refuses the fresh run, though `.` is a directory");
    let said = assert_a_profile_refusal_created_nothing(&refused, &repo, &stub);
    assert!(
        said.contains(
            "pool `claude-max` names the credential profile `.`, which is a relative path"
        ),
        "the refusal names the pool and the value: {said}"
    );
    assert!(
        !said.contains("resumable"),
        "the refusal precedes `create_run`, so there is no run to resume: {said}"
    );

    let mut pool = capacity::Pool::discovered(
        "claude-max",
        capacity::PoolKind::SubscriptionWindow,
        TOPOLOGY_STUB,
        Vec::new(),
    );
    pool.profile = Some(".".to_owned());
    let runner = crate::runner::host::HostRunner::new();
    let resumed = super::topology::preflight::RunPreflight::new(
        &runner,
        &stub,
        crate::gates::ShellKind::native(),
        &repo,
        vec![TOPOLOGY_STUB.to_owned()],
    )
    .with_pools(&[pool]);
    let on_resume =
        crate::runner::container::resolve::RunnerPreflight::certify(&resumed, &host_policy())
            .expect_err("a resume's pre-flight refuses the same profile");
    assert_eq!(
        said,
        on_resume.to_string(),
        "one refusal, worded once, on both paths"
    );
}

pub(super) fn run_a_fresh_schema_4_run_whose_profile_an_oauth_token_would_override_is_refused_before_anything_is_created()
 {
    let (tree, repo) = temp_engine_repo("topology-profile-token");
    let profile = tree.path().join("profile");
    fs_create_dir(&profile).expect("the profile directory, outside the checkout");
    let mut opts = topology_options(&repo);
    opts.pools_path = Some(profiled_pool_file(&tree, &profile));
    opts.coordinator_environment = Some(an_oauth_token_is_set);
    let stub = CountedStub::new();

    let refused = run_with(&opts, &stub)
        .expect_err("a token that would override the profile refuses the fresh run");
    let said = assert_a_profile_refusal_created_nothing(&refused, &repo, &stub);
    assert!(
        said.starts_with(
            "pre-flight: `CLAUDE_CODE_OAUTH_TOKEN` is set in this coordinator's environment"
        ),
        "the refusal names the variable: {said}"
    );
    assert!(
        said.contains("`claude-max`") && said.contains(&profile.display().to_string()),
        "and the pool and profile the run would not use: {said}"
    );
    assert!(
        !said.contains(FIXTURE_OAUTH_TOKEN),
        "a refusal never carries the credential itself: {said}"
    );

    opts.coordinator_environment = Some(no_oauth_token);
    let report = run_with(&opts, &stub)
        .expect("with no token set, the same profiled configuration creates the run");
    assert_eq!(report.outcome(), RunOutcome::Complete, "{report:#?}");
    until_released(&repo, &report.run_id);

    opts.pools_path = Some(stub_pool_file(&tree));
    opts.coordinator_environment = Some(an_oauth_token_is_set);
    let report = run_with(&opts, &stub)
        .expect("a pool that names no profile is not checked, so the token refuses nothing");
    assert_eq!(report.outcome(), RunOutcome::Complete, "{report:#?}");
    until_released(&repo, &report.run_id);
}

pub(super) fn run_no_attempt_of_a_schema_4_run_or_its_resume_starts_on_a_paid_pool_listed_first() {
    for kind in ["credits", "api-key"] {
        let (tree, repo) = temp_engine_repo(&format!("topology-paid-pool-first-{kind}"));
        let pools = tree.path().join("paid-first-pools.toml");
        fs_write(
            &pools,
            format!(
                "[pools.paid]\nkind = \"{kind}\"\nagent = \"claude-code\"\n\n\
                 [pools.claude-max]\nkind = \"subscription-window\"\nagent = \"claude-code\"\n"
            ),
        )
        .expect("the pools file, its paid pool listed first");
        let mut opts = topology_options(&repo);
        opts.pools_path = Some(pools.clone());
        let source = SharedTopologyStubs(std::sync::Arc::new(TopologyStub::new(
            TOPOLOGY_STUB_EDIT,
            1,
        )));

        let parked = run_with(&opts, &source).expect("the run parks");
        assert_eq!(parked.outcome(), RunOutcome::Parked, "{kind}: {parked:#?}");
        until_released(&repo, &parked.run_id);
        let started_on = || -> Vec<String> {
            log_events(&repo, &parked.run_id)
                .into_iter()
                .filter(|event| event["event"] == "attempt_started")
                .map(|event| {
                    event["data"]["pool"]
                        .as_str()
                        .unwrap_or("<no pool>")
                        .to_owned()
                })
                .collect()
        };
        assert_eq!(
            started_on(),
            ["claude-max"],
            "{kind}: the run's one attempt before it parked started on the included pool, though \
             the `{kind}` pool is listed first for the same agent"
        );

        let [asked] = parked.questions.as_slice() else {
            panic!("{kind}: one question: {parked:#?}");
        };
        submit_answer(
            &repo,
            &asked.question.id.to_string(),
            crate::answer::Reply::Text("the first".to_owned()),
        )
        .expect("the answer is recorded");
        let mut resume = resume_options(&repo, &parked.run_id);
        resume.private_root = None;
        resume.pools_path = Some(pools);
        let resumed = resume_with(&resume, &source).expect("the resume completes the run");
        assert_eq!(
            resumed.outcome(),
            RunOutcome::Complete,
            "{kind}: {resumed:#?}"
        );
        until_released(&repo, &resumed.run_id);

        assert_eq!(
            started_on(),
            ["claude-max"; 3],
            "{kind}: the resume read the pools file again and started every attempt it made on \
             the included pool too"
        );
    }
}
