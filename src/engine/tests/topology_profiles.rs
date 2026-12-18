#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

fn recorded_case_fold(repo: &Path, run_id: &str) -> (String, bool) {
    let line = fs::read_to_string(rundir::public_dir(repo, run_id).join("events.jsonl"))
        .expect("the run's event log")
        .lines()
        .next()
        .expect("a committed first line")
        .to_owned();
    let first: serde_json::Value = serde_json::from_str(&line).expect("an event");
    let fold = first["data"]["path_policy"]["case_fold"]
        .as_bool()
        .expect("run_started(4) records a case policy");
    (line, fold)
}

/// P12-W11 (D7). A public fresh run records the case-fold resolver's answer in
/// `run_started(4)`'s `path_policy`, and a resume never changes it, even where
/// the resolver would now answer differently. The managed repository's
/// `core.ignorecase` changes between each run's creation and its resume, and a
/// fresh run made after each change shows what the resolver answers then.
///
/// The namespace is observed the way the resolver observes it (one name, looked
/// up in the other case, beside the private root). Where it folds, every answer
/// is `true`, so only "a resume never changes it" can be shown there.
///
/// On a case-sensitive namespace, the run that recorded `true` resumes over a
/// root that does not fold. The resume continues on the record and warns (D7's
/// resume side), while the run that recorded `false` resumes without a word.
#[test]
fn a_fresh_run_records_the_case_policy_and_a_resume_never_changes_it() {
    let (tree, repo) = temp_engine_repo("topology-case-record");
    let probe = tree.path().join("case-probe");
    fs_write(&probe, b"lower case\n").expect("the case probe");
    let folds_here = tree.path().join("CASE-PROBE").exists();
    let answer = |run: &RunReport| {
        let [asked] = run.questions.as_slice() else {
            panic!("one question: {run:#?}");
        };
        submit_answer(
            &repo,
            &asked.question.id.to_string(),
            crate::answer::Reply::Text("the first".to_owned()),
        )
        .expect("the answer is recorded");
    };
    let resumed = |run: &RunReport, stub: &TopologyStub| {
        let mut resume = resume_options(&repo, &run.run_id);
        resume.private_root = None;
        let report = resume_with(&resume, &BorrowedTopologyStub(stub)).expect("the resume");
        assert_eq!(report.outcome(), RunOutcome::Complete, "{report:#?}");
        until_released(&repo, &run.run_id);
        report
    };
    let warns_of_a_sensitive_root = |report: &RunReport| {
        report.warnings.iter().any(|warning| {
            warning.contains("recorded `case_fold = true`")
                && warning.contains("case-sensitive now")
        })
    };
    let parked = |stub: &TopologyStub| {
        let run =
            run_with(&topology_options(&repo), &BorrowedTopologyStub(stub)).expect("the run parks");
        assert_eq!(run.outcome(), RunOutcome::Parked, "{run:#?}");
        until_released(&repo, &run.run_id);
        run
    };

    git_in(&repo, &["config", "core.ignorecase", "false"]);
    let sensitive_stub = TopologyStub::new(TOPOLOGY_STUB_EDIT, 1);
    let recorded_off = parked(&sensitive_stub);
    let (off_line, off_fold) = recorded_case_fold(&repo, &recorded_off.run_id);
    assert_eq!(
        off_fold, folds_here,
        "with `core.ignorecase = false` the record is the namespace's own answer"
    );

    git_in(&repo, &["config", "core.ignorecase", "true"]);
    let union_stub = TopologyStub::new(TOPOLOGY_STUB_EDIT, 1);
    let recorded_on = parked(&union_stub);
    let (on_line, on_fold) = recorded_case_fold(&repo, &recorded_on.run_id);
    assert!(on_fold, "`core.ignorecase = true` joins the union");
    if !folds_here {
        assert_ne!(
            off_fold, on_fold,
            "the premise on a case-sensitive namespace: the resolver now answers differently"
        );
    }

    answer(&recorded_off);
    let resumed_off = resumed(&recorded_off, &sensitive_stub);
    assert!(
        !warns_of_a_sensitive_root(&resumed_off),
        "a record of `false` that the root agrees with says nothing: {:?}",
        resumed_off.warnings
    );
    assert_eq!(
        recorded_case_fold(&repo, &recorded_off.run_id).0,
        off_line,
        "the resume under `core.ignorecase = true` left the record byte for byte"
    );
    let observed = crate::engine::topology::observe::observe(&repo, &recorded_off.run_id)
        .expect("observes")
        .expect("a schema-4 log");
    assert_eq!(
        observed
            .started()
            .expect("a started run")
            .path_policy
            .case_fold,
        off_fold,
        "the resumed run's fold reads the recorded policy"
    );

    git_in(&repo, &["config", "core.ignorecase", "false"]);
    let today_stub = TopologyStub::new(TOPOLOGY_STUB_EDIT, 0);
    let today = run_with(&topology_options(&repo), &BorrowedTopologyStub(&today_stub))
        .expect("a fresh run today");
    until_released(&repo, &today.run_id);
    assert_eq!(
        recorded_case_fold(&repo, &today.run_id).1,
        folds_here,
        "with `core.ignorecase = false` again, a fresh run records the namespace's answer"
    );
    answer(&recorded_on);
    let resumed_on = resumed(&recorded_on, &union_stub);
    assert_eq!(
        warns_of_a_sensitive_root(&resumed_on),
        !folds_here,
        "a record of `true` over a root that does not fold continues and warns: {:?}",
        resumed_on.warnings
    );
    assert_eq!(
        recorded_case_fold(&repo, &recorded_on.run_id).0,
        on_line,
        "the resume under `core.ignorecase = false` left the record byte for byte"
    );
}

/// The program a configured reviewer's adapter asks the runner for in P12-W17.
/// Nothing installs it.
const ABSENT_REVIEWER_CLI: &str = "upstroke-p12-w17-absent-reviewer-cli";

fn probe_an_absent_cli(
    adapter: &'static str,
    program: &'static str,
    runner: &dyn crate::runner::Runner,
) -> Result<Caps, UpstrokeError> {
    let request = crate::agent::probe_request(
        adapter,
        CommandSpec::new(program).arg("--version"),
        0,
        Duration::from_secs(60),
    )?;
    let output = runner.run_blocking(&request).map_err(|cause| {
        crate::agent::bin::boundary_refused(
            program,
            "nothing installs it",
            &UpstrokeError::from(cause),
        )
    })?;
    Err(UpstrokeError::Agent {
        message: format!(
            "`{program}` answered with {:?}, so the witness's premise, an absent CLI, does not \
             hold",
            output.code
        ),
    })
}

/// A `copilot` adapter whose CLI is not installed: its probe asks the run's own
/// runner to start a program that is not on `PATH`, and refuses the way
/// `CopilotAdapter` does when its CLI is absent (`agent::bin::boundary_refused`).
struct AbsentReviewerCli;

impl AgentAdapter for AbsentReviewerCli {
    fn id(&self) -> &'static str {
        crate::agent::copilot::ADAPTER_ID
    }

    fn probe(&self, runner: &dyn crate::runner::Runner) -> Result<Caps, UpstrokeError> {
        probe_an_absent_cli(
            crate::agent::copilot::ADAPTER_ID,
            ABSENT_REVIEWER_CLI,
            runner,
        )
    }

    fn build(&self, _run: &TaskRun) -> Result<CommandSpec, UpstrokeError> {
        Err(UpstrokeError::Agent {
            message: "an absent CLI is never built".to_owned(),
        })
    }

    fn parse(&self, _out: &ProcessOutput) -> Result<Outcome, UpstrokeError> {
        Err(UpstrokeError::Agent {
            message: "an absent CLI is never parsed".to_owned(),
        })
    }
}

/// The same `copilot` reviewer with its CLI present: it probes the shell and
/// reviews as the topology stub does.
struct PresentReviewerCli<'a>(&'a TopologyStub);

impl AgentAdapter for PresentReviewerCli<'_> {
    fn id(&self) -> &'static str {
        crate::agent::copilot::ADAPTER_ID
    }

    fn probe(&self, runner: &dyn crate::runner::Runner) -> Result<Caps, UpstrokeError> {
        let request = crate::agent::probe_request(
            crate::agent::copilot::ADAPTER_ID,
            shell_spec("exit 0"),
            0,
            Duration::from_secs(60),
        )?;
        let output = runner.run_blocking(&request)?;
        if output.code != Some(0) {
            return Err(UpstrokeError::Agent {
                message: format!("the present reviewer's probe exited {:?}", output.code),
            });
        }
        Ok(Caps {
            version: "0.0.0-present-reviewer".to_owned(),
            json_output: true,
            session_resume: false,
            cost_reporting: true,
            read_only_mode: true,
            acp: false,
            model_list: false,
        })
    }

    fn build(&self, run: &TaskRun) -> Result<CommandSpec, UpstrokeError> {
        self.0.build(run)
    }

    fn parse(&self, out: &ProcessOutput) -> Result<Outcome, UpstrokeError> {
        self.0.parse(out)
    }
}

/// The topology stub for the chain, and one reviewer adapter beside it.
struct StubAndReviewer<'a> {
    stub: &'a TopologyStub,
    reviewer: &'a dyn AgentAdapter,
}

impl AdapterSource for StubAndReviewer<'_> {
    fn get(&self, id: &str) -> Option<&dyn AgentAdapter> {
        if id == TOPOLOGY_STUB {
            Some(self.stub as &dyn AgentAdapter)
        } else {
            (id == self.reviewer.id()).then_some(self.reviewer)
        }
    }
}

/// The review tier pinned to `copilot`, and the chain held to a rung the stub
/// serves, so `copilot` is a configured reviewer and nothing else.
const COPILOT_REVIEWER_CONFIG: &str = "[routing]\n\
                                       implement = { chain = [\"small\"], attempts_per = 1 }\n\
                                       review = { tier = \"frontier\" }\n\n\
                                       [[pins]]\ntier = \"frontier\"\nagent = \"copilot\"\n\
                                       model = \"gpt-5.3-codex\"\n";

#[test]
fn a_configured_reviewer_whose_cli_is_absent_fails_creation_before_p5b_and_commits_nothing() {
    let (_tree, repo) = temp_engine_repo("topology-absent-reviewer");
    seed(&repo, ONE_ATTEMPT_PLAN, Some(COPILOT_REVIEWER_CONFIG));
    let stub = TopologyStub::new(TOPOLOGY_STUB_EDIT, 0);
    let refused = run_with(
        &topology_options(&repo),
        &StubAndReviewer {
            stub: &stub,
            reviewer: &AbsentReviewerCli,
        },
    )
    .expect_err("an absent reviewer CLI refuses creation");
    let said = refused.to_string();
    assert!(
        said.contains("stopped at P3c"),
        "after the execution root's claim, before P4 certified: {said}"
    );
    assert!(said.contains(ABSENT_REVIEWER_CLI), "{said}");
    assert!(said.contains("could not be executed"), "{said}");
    assert_a_refused_creation_left_nothing(&repo, &said);

    let present = PresentReviewerCli(&stub);
    let report = run_with(
        &topology_options(&repo),
        &StubAndReviewer {
            stub: &stub,
            reviewer: &present,
        },
    )
    .expect("with its CLI present, the same configuration creates the run");
    assert_eq!(report.outcome(), RunOutcome::Complete, "{report:#?}");
    let first = first_line_of_the_log(&repo, &report.run_id);
    assert_eq!(
        first["data"]["probed_agents"],
        serde_json::json!(["claude-code", "copilot"]),
        "{first}"
    );
    until_released(&repo, &report.run_id);
}

fn assert_a_refused_creation_left_nothing(repo: &Path, said: &str) {
    assert_eq!(
        execution_roots_under(&private_root_for(repo)),
        Vec::<String>::new(),
        "the creator settled the root it claimed before it reclaimed either half: {said}"
    );
    assert_eq!(
        rundir::run_dir_names(repo),
        Vec::<String>::new(),
        "no run directory is left behind"
    );
    let private_runs = private_root_for(repo).join("runs");
    let mut committed_records = Vec::new();
    let mut stack = vec![private_runs.clone()];
    while let Some(dir) = stack.pop() {
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(error) if dir == private_runs && error.kind() == std::io::ErrorKind::NotFound => {
                continue;
            }
            Err(error) => panic!("list {}: {error}", dir.display()),
        };
        for entry in entries {
            let path = entry
                .unwrap_or_else(|error| panic!("read an entry of {}: {error}", dir.display()))
                .path();
            let is_dir = fs::metadata(&path)
                .unwrap_or_else(|error| panic!("stat {}: {error}", path.display()))
                .is_dir();
            if is_dir {
                stack.push(path);
            } else if path
                .file_name()
                .is_some_and(|name| name == "committed.json")
            {
                committed_records.push(path);
            }
        }
    }
    assert_eq!(
        committed_records,
        Vec::<PathBuf>::new(),
        "no private half carries a commit record"
    );
    assert_eq!(
        git_in(
            repo,
            &[
                "for-each-ref",
                "--format=%(refname)",
                "refs/heads/upstroke/"
            ]
        ),
        "",
        "no integration ref"
    );
}

#[test]
#[should_panic(expected = "list ")]
fn an_absent_alternative_reviewer_cli_refusal_check_fails_on_a_runs_it_cannot_list() {
    let (_tree, repo) = temp_engine_repo("refusal-check-unlistable-runs");
    let private_root = private_root_for(&repo);
    fs_create_dir_all(&private_root).expect("create the private root");
    fs_write(private_root.join("runs"), "not a directory")
        .expect("put a file where the private runs directory would be");
    assert_a_refused_creation_left_nothing(&repo, "a fixture, not a refusal");
}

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

#[test]
fn the_profiled_pool_fixture_writes_a_profile_toml_reads_back() {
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

struct CountedStub {
    stub: TopologyStub,
    probes: std::sync::atomic::AtomicUsize,
    builds: std::sync::atomic::AtomicUsize,
}

impl CountedStub {
    fn new() -> Self {
        Self {
            stub: TopologyStub::new(TOPOLOGY_STUB_EDIT, 0),
            probes: std::sync::atomic::AtomicUsize::new(0),
            builds: std::sync::atomic::AtomicUsize::new(0),
        }
    }

    fn asked(&self) -> (usize, usize) {
        (
            self.probes.load(std::sync::atomic::Ordering::SeqCst),
            self.builds.load(std::sync::atomic::Ordering::SeqCst),
        )
    }
}

impl AgentAdapter for CountedStub {
    fn id(&self) -> &'static str {
        self.stub.id()
    }

    fn probe(&self, runner: &dyn crate::runner::Runner) -> Result<Caps, UpstrokeError> {
        self.probes
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.stub.probe(runner)
    }

    fn build(&self, run: &TaskRun) -> Result<CommandSpec, UpstrokeError> {
        self.builds
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.stub.build(run)
    }

    fn parse(&self, out: &ProcessOutput) -> Result<Outcome, UpstrokeError> {
        self.stub.parse(out)
    }
}

impl AdapterSource for CountedStub {
    fn get(&self, id: &str) -> Option<&dyn AgentAdapter> {
        (id == TOPOLOGY_STUB).then_some(self as &dyn AgentAdapter)
    }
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

#[test]
fn a_fresh_schema_4_run_whose_pool_names_a_missing_profile_is_refused_before_anything_is_created() {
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

#[test]
fn a_fresh_schema_4_run_whose_pool_names_a_relative_profile_is_refused_before_anything_is_created()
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

#[test]
fn a_fresh_schema_4_run_whose_profile_an_oauth_token_would_override_is_refused_before_anything_is_created()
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

const ABSENT_ALTERNATIVE_CLI: &str = "upstroke-absent-codex-alternative-cli";

#[derive(Default)]
struct AbsentAlternativeCli {
    probes: std::sync::atomic::AtomicUsize,
    builds: std::sync::atomic::AtomicUsize,
}

impl AbsentAlternativeCli {
    fn asked(&self) -> (usize, usize) {
        (
            self.probes.load(std::sync::atomic::Ordering::SeqCst),
            self.builds.load(std::sync::atomic::Ordering::SeqCst),
        )
    }
}

impl AgentAdapter for AbsentAlternativeCli {
    fn id(&self) -> &'static str {
        crate::agent::codex::ADAPTER_ID
    }

    fn probe(&self, runner: &dyn crate::runner::Runner) -> Result<Caps, UpstrokeError> {
        self.probes
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        probe_an_absent_cli(
            crate::agent::codex::ADAPTER_ID,
            ABSENT_ALTERNATIVE_CLI,
            runner,
        )
    }

    fn build(&self, _run: &TaskRun) -> Result<CommandSpec, UpstrokeError> {
        self.builds
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Err(UpstrokeError::Agent {
            message: "an absent CLI is never built".to_owned(),
        })
    }

    fn parse(&self, _out: &ProcessOutput) -> Result<Outcome, UpstrokeError> {
        Err(UpstrokeError::Agent {
            message: "an absent CLI is never parsed".to_owned(),
        })
    }
}

const FRONTIER_IMPLEMENTS_CONFIG: &str =
    "[routing]\nimplement = { chain = [\"frontier\"], attempts_per = 1 }\n";

#[cfg(unix)]
struct RosterAdapters<'a> {
    worker: &'a dyn AgentAdapter,
    codex: &'a crate::agent::codex::fixture::ConfiguredCodex,
}

#[cfg(unix)]
impl AdapterSource for RosterAdapters<'_> {
    fn get(&self, id: &str) -> Option<&dyn AgentAdapter> {
        if id == self.worker.id() {
            Some(self.worker)
        } else {
            self.codex.get(id)
        }
    }
}

#[cfg(unix)]
#[test]
fn a_roster_upgrade_preserves_sequential_review_identity_until_a_compatible_retry() {
    use crate::agent::codex::fixture::{ConfiguredCodex, Roster};

    for (schema, recorded) in [(3, true), (2, true), (2, false)] {
        for mismatch in [Roster::Earlier, Roster::AddedEffortMissing] {
            let (tree, repo) = temp_engine_repo("roster-resume");
            seed(
                &repo,
                "## Work\n<!-- upstroke: id=t1 kind=implement depends= -->\n",
                Some(&format!(
                    "{FRONTIER_IMPLEMENTS_CONFIG}\n[interaction]\nmode = \"never\"\n"
                )),
            );
            let codex = ConfiguredCodex::new(&tree.path().join("codex"));
            let initial_worker = TopologyStub::new(TOPOLOGY_STUB_EDIT, 1);
            let initial = run_with(
                &options(&repo),
                &RosterAdapters {
                    worker: &initial_worker,
                    codex: &codex,
                },
            )
            .expect("a compatible run parks with an independent reviewer");
            assert_eq!(initial.outcome(), RunOutcome::Parked);
            let paths = paths_of(&repo, &initial.run_id);
            let original = events::recorded_reviews(&events_of(&repo, &initial.run_id))
                .cloned()
                .expect("review plan recorded");
            assert_eq!(
                original
                    .alternative
                    .as_ref()
                    .map(|binding| binding.model.as_str()),
                Some("gpt-6-astra")
            );
            if schema == 2 {
                rewrite_run_started_as_schema_two_missing_review_fields(
                    &paths,
                    &["pass_timeout_secs", "enabled", "alternative_available"],
                );
                if !recorded {
                    strip_run_started_field(&paths, "reviews");
                }
            }
            let before = fs::read(paths.events()).expect("persisted run");
            let worker = CountedStub::new();
            codex.roster(mismatch);
            let error = resume_with(
                &resume_options(&repo, &initial.run_id),
                &RosterAdapters {
                    worker: &worker,
                    codex: &codex,
                },
            )
            .expect_err("the added requirement cannot erase an independent reviewer")
            .to_string();
            assert!(error.contains("codex roster upgrade"), "{error}");
            assert!(error.contains("Restore a compatible Codex CLI"), "{error}");
            assert!(error.contains("retry the original command"), "{error}");
            assert_eq!(worker.asked().1, 0, "no worker or primary review built");
            assert_eq!(fs::read(paths.events()).expect("unchanged log"), before);
            assert!(!codex.calls().lines().any(|line| line.contains("--model")));

            codex.roster(Roster::Full);
            let retry_worker = TopologyStub::new(TOPOLOGY_STUB_EDIT, 1);
            let answer = || {
                ScriptedAnswers::new(vec![Answer::Answered {
                    text: "continue with the original plan".to_owned(),
                }])
            };
            let retry = resume_harness(
                &resume_options(&repo, &initial.run_id),
                &Harness {
                    adapters: &RosterAdapters {
                        worker: &retry_worker,
                        codex: &codex,
                    },
                    answers: Some(&answer()),
                    sleeper: None,
                },
            )
            .expect("restoring the full roster permits the original plan");
            assert_eq!(retry.outcome(), RunOutcome::Parked);
            let established = events::recorded_complete_reviews(&events_of(&repo, &initial.run_id))
                .cloned()
                .expect("the restored retry records complete review identity");
            assert_eq!(established, original);
            let completed = resume_harness(
                &resume_options(&repo, &initial.run_id),
                &Harness {
                    adapters: &RosterAdapters {
                        worker: &worker,
                        codex: &codex,
                    },
                    answers: Some(&answer()),
                    sleeper: None,
                },
            )
            .expect("subsequent four-model resume replays the preserved plan");
            assert_eq!(completed.outcome(), RunOutcome::Complete);
            assert_eq!(task(&completed, "t1").review_models, ["gpt-6-astra"]);
            assert!(codex.calls().contains("--model gpt-6-astra"));
            assert_eq!(
                events::recorded_complete_reviews(&events_of(&repo, &initial.run_id)),
                Some(&original)
            );
        }
    }
}

#[cfg(unix)]
#[test]
fn unrelated_codex_unavailability_keeps_the_sequential_optional_alternative_fallback() {
    use crate::agent::codex::fixture::{ConfiguredCodex, Roster};

    for unavailability in [
        Roster::EarlierModelMissing,
        Roster::EarlierEffortMissing,
        Roster::UnrelatedFailure,
        Roster::Malformed,
        Roster::Absent,
    ] {
        let (tree, repo) = temp_engine_repo("roster-optional");
        seed(
            &repo,
            "## Work\n<!-- upstroke: id=t1 kind=implement depends= -->\n",
            Some(&format!(
                "{FRONTIER_IMPLEMENTS_CONFIG}\n[interaction]\nmode = \"never\"\n"
            )),
        );
        let codex = ConfiguredCodex::new(&tree.path().join("codex"));
        let initial_worker = TopologyStub::new(TOPOLOGY_STUB_EDIT, 1);
        let initial = run_with(
            &options(&repo),
            &RosterAdapters {
                worker: &initial_worker,
                codex: &codex,
            },
        )
        .expect("compatible initial run");
        assert_eq!(initial.outcome(), RunOutcome::Parked);
        codex.roster(unavailability);
        let worker = TopologyStub::new(TOPOLOGY_STUB_EDIT, 0);
        let answers = ScriptedAnswers::new(vec![Answer::Answered {
            text: "continue".to_owned(),
        }]);
        let resumed = resume_harness(
            &resume_options(&repo, &initial.run_id),
            &Harness {
                adapters: &RosterAdapters {
                    worker: &worker,
                    codex: &codex,
                },
                answers: Some(&answers),
                sleeper: None,
            },
        )
        .expect("pre-existing unavailability still permits optional fallback");
        assert_eq!(resumed.outcome(), RunOutcome::Complete);
        assert_eq!(task(&resumed, "t1").review_models, ["claude-opus-5"]);
        assert!(
            resumed
                .warnings
                .iter()
                .any(|warning| warning.contains("same-model review"))
        );
    }
}

#[cfg(unix)]
#[test]
fn schema_four_replays_its_codex_reviewer_after_roster_restoration() {
    use crate::agent::codex::fixture::{ConfiguredCodex, Roster};

    let (tree, repo) = temp_engine_repo("roster-schema4");
    seed(
        &repo,
        "## Work\n<!-- upstroke: id=t1 kind=implement depends= -->\n",
        Some(FRONTIER_IMPLEMENTS_CONFIG),
    );
    let codex = ConfiguredCodex::new(&tree.path().join("codex"));
    let initial_worker = TopologyStub::new(TOPOLOGY_STUB_EDIT, 1);
    let initial = run_with(
        &topology_options(&repo),
        &RosterAdapters {
            worker: &initial_worker,
            codex: &codex,
        },
    )
    .expect("schema-4 run with the full roster");
    assert_eq!(initial.outcome(), RunOutcome::Parked);
    let first = first_line_of_the_log(&repo, &initial.run_id);
    assert_eq!(first["data"]["schema"], 4);
    assert_eq!(
        first["data"]["probed_agents"],
        serde_json::json!(["claude-code", "codex"])
    );
    codex.roster(Roster::Earlier);
    let worker = CountedStub::new();
    let error = resume_with(
        &resume_options(&repo, &initial.run_id),
        &RosterAdapters {
            worker: &worker,
            codex: &codex,
        },
    )
    .expect_err("schema 4 still requires its recorded probe set")
    .to_string();
    assert!(error.contains("codex roster upgrade"), "{error}");
    assert_eq!(worker.asked().1, 0);
    codex.roster(Roster::Full);
    let answers = ScriptedAnswers::new(vec![Answer::Answered {
        text: "continue".to_owned(),
    }]);
    let resumed = resume_harness(
        &resume_options(&repo, &initial.run_id),
        &Harness {
            adapters: &RosterAdapters {
                worker: &worker,
                codex: &codex,
            },
            answers: Some(&answers),
            sleeper: None,
        },
    )
    .expect("schema-4 retry after restoring the roster");
    assert_eq!(resumed.outcome(), RunOutcome::Complete);
    assert_eq!(task(&resumed, "t1").review_models, ["gpt-6-astra"]);
    assert_eq!(first_line_of_the_log(&repo, &initial.run_id), first);
    until_released(&repo, &initial.run_id);
}

const FRONTIER_IMPLEMENTS_CROSS_FAMILY_OFF_CONFIG: &str = "[routing]\n\
     implement = { chain = [\"frontier\"], attempts_per = 1 }\n\
     review = { cross_family = false }\n";

#[test]
fn an_absent_alternative_reviewer_cli_refuses_creation_while_cross_family_is_unset() {
    let (_tree, repo) = temp_engine_repo("topology-absent-alternative-unset");
    seed(&repo, ONE_ATTEMPT_PLAN, Some(FRONTIER_IMPLEMENTS_CONFIG));
    let stub = TopologyStub::new(TOPOLOGY_STUB_EDIT, 0);
    let codex = AbsentAlternativeCli::default();
    let refused = run_with(
        &topology_options(&repo),
        &StubAndReviewer {
            stub: &stub,
            reviewer: &codex,
        },
    )
    .expect_err("with cross_family unset, the alternative's absent CLI refuses creation");
    let said = refused.to_string();
    assert!(
        said.contains("stopped at P3c"),
        "after the execution root's claim, before P4 certified: {said}"
    );
    assert!(said.contains(ABSENT_ALTERNATIVE_CLI), "{said}");
    assert!(said.contains("could not be executed"), "{said}");
    assert_eq!(
        codex.asked(),
        (1, 0),
        "the alternative was probed once and never built: {said}"
    );
    assert_a_refused_creation_left_nothing(&repo, &said);
}

#[test]
fn an_absent_alternative_reviewer_cli_is_never_probed_once_cross_family_is_false() {
    let (_tree, repo) = temp_engine_repo("topology-absent-alternative-off");
    seed(
        &repo,
        ONE_ATTEMPT_PLAN,
        Some(FRONTIER_IMPLEMENTS_CROSS_FAMILY_OFF_CONFIG),
    );
    let stub = TopologyStub::new(TOPOLOGY_STUB_EDIT, 0);
    let codex = AbsentAlternativeCli::default();
    let report = run_with(
        &topology_options(&repo),
        &StubAndReviewer {
            stub: &stub,
            reviewer: &codex,
        },
    )
    .expect("with cross_family = false, the alternative's absent CLI does not refuse creation");
    assert_eq!(report.outcome(), RunOutcome::Complete, "{report:#?}");
    assert!(
        committed(&report, "t1") && committed(&report, "t2"),
        "{report:#?}"
    );
    let first = first_line_of_the_log(&repo, &report.run_id);
    assert_eq!(
        first["data"]["probed_agents"],
        serde_json::json!(["claude-code"]),
        "{first}"
    );
    assert_eq!(
        codex.asked(),
        (0, 0),
        "the alternative's CLI was neither probed nor run"
    );
    for id in ["t1", "t2"] {
        assert_eq!(
            task(&report, id).review_models,
            ["claude-opus-5"],
            "the primary reviewed `{id}`, the work its own model implemented"
        );
    }
    let switched: Vec<&String> = report
        .warnings
        .iter()
        .filter(|warning| warning.contains("cross_family = false"))
        .collect();
    assert_eq!(
        switched.len(),
        1,
        "exactly one cross_family = false warning: {:?}",
        report.warnings
    );
    assert!(
        switched[0].contains("claude-code/claude-opus-5"),
        "it names the primary that reviews its own work: {switched:?}"
    );
    until_released(&repo, &report.run_id);
}

#[test]
fn a_fresh_run_on_an_unborn_branch_is_refused_before_it_creates_anything_and_a_born_one_runs() {
    let tree = temp_engine_scratch("topology-unborn");
    let repo = tree.path().join("repo");
    fs_create_dir(&repo).expect("the repository, a child of the guarded tree");
    git_in(&repo, &["init", "-q", "-b", "main"]);
    git_in(&repo, &["config", "user.email", "test@upstroke.local"]);
    git_in(&repo, &["config", "user.name", "upstroke tests"]);
    git_in(&repo, &["config", "maintenance.auto", "false"]);
    assert!(
        !repo
            .join(".git")
            .join("refs")
            .join("heads")
            .join("main")
            .exists()
            && !repo.join(".git").join("packed-refs").exists(),
        "the premise: the branch is unborn"
    );
    let plan = "## Implement the widget\n<!-- upstroke: id=t1 depends= -->\nMake it.\n";
    let outside = tree.path().join("plan.md");
    fs_write(&outside, plan).expect("the plan, outside the worktree, which stays clean");
    let mut opts = topology_options(&repo);
    opts.plan_path = outside;
    let home = private_root_for(&repo);

    let foreign_id = crate::ulid::ulid();
    let foreign = crate::workspace_manager::WorkspaceManager::derive(
        &repo,
        &home,
        &foreign_id,
        &crate::ulid::ulid(),
    )
    .expect("another run's manager");
    foreign
        .create_execution_root(&mut crate::workspace_manager::NoHooks)
        .expect("another run's root, in the same namespace");
    fs_write(
        foreign.execution_root().join("theirs.txt"),
        b"another run's bytes",
    )
    .expect("another run's content");
    let foreign_before = private_snapshot(foreign.execution_root());

    let stub = ObservedStub::new(0);
    let refused = run_with(&opts, &BorrowedObserved(&stub))
        .expect_err("an unborn branch has no base commit to record");
    let said = refused.to_string();
    assert!(
        said.contains("rev-parse") && said.contains("HEAD"),
        "the refusal is the base commit's: {said}"
    );
    assert_eq!(
        execution_roots_under(&home),
        vec![foreign_id.clone()],
        "the refused run left an execution root behind: {said}"
    );
    assert!(
        rundir::run_dir_names(&repo).is_empty(),
        "no run directory was published"
    );
    assert!(!home.join("runs").exists(), "no private half was made");
    assert!(stub.built().is_empty(), "nothing was built");
    assert_eq!(
        private_snapshot(foreign.execution_root()),
        foreign_before,
        "another run's root changed"
    );
    drop(WorktreeLock::acquire(&repo).expect("the lease is free after the refusal"));

    fs_write(repo.join("README.md"), "seed\n").expect("seed");
    fs_write(repo.join("plan.md"), plan).expect("the plan, now in the repository");
    git_in(&repo, &["add", "-A"]);
    git_in(&repo, &["commit", "-q", "-m", "seed"]);
    let source = SharedTopologyStubs(std::sync::Arc::new(TopologyStub::new(
        TOPOLOGY_STUB_EDIT,
        0,
    )));
    let report =
        run_with(&topology_options(&repo), &source).expect("a fresh run on the born branch");
    until_released(&repo, &report.run_id);
    assert_eq!(report.outcome(), RunOutcome::Complete, "{report:#?}");
    assert_eq!(
        recorded_execution_root(&repo, &report.run_id)
            .file_name()
            .map(|name| name.to_string_lossy().into_owned()),
        Some(report.run_id.clone()),
        "the run created and recorded its own root"
    );
    assert_eq!(
        private_snapshot(foreign.execution_root()),
        foreign_before,
        "another run's root changed"
    );
}

/// Where `no_committer_identity_helper` records that it ran.
#[cfg(unix)]
const NO_IDENTITY_MARKER: &str = "UPSTROKE_FINDINGS2_NO_IDENTITY_MARKER";

/// FINDINGS2_3, the committer-identity parity check (root's checkpoint-3
/// disposition). At `b9d15bdb` the legacy engine asked the operator for no
/// identity: every commit it put on a run's branch was `commit-tree` with
/// `upstroke`'s (`Workspace::commit_tree_with_upstroke_identity`). The schema-4
/// integration's proposal cherry-pick took the committer from the operator's
/// configuration, so a repository without one stopped there (the CLI
/// scenario's case C at `ad513bdf`). That was an activation regression, and the
/// cherry-pick now carries the engine's committer identity.
///
/// The child runs with every ambient Git control taken away. In it, the
/// repository's own identity is removed and `user.useConfigOnly` is set, so Git
/// can find no committer identity at all, which is checked first. Two
/// independent tasks at width 2 make the second merge a stale candidate's
/// cherry-pick, which is checked too.
#[cfg(unix)]
#[test]
fn a_schema_4_run_integrates_where_git_has_no_committer_identity() {
    let tree = temp_engine_scratch("no-committer-identity");
    let marker = tree.path().join("ran");
    let status = crate::workspace_manager::fixture::run_challenged_replacement_witness_child(
        "engine::tests::topology_profiles::no_committer_identity_helper",
        &[(NO_IDENTITY_MARKER, marker.clone().into_os_string())],
    );
    assert!(
        status.success(),
        "a schema-4 run in a repository and environment without a committer identity, \
         ended {status:?}"
    );
    assert!(
        marker.exists(),
        "the child never reached the helper, so it measured nothing"
    );
}

#[cfg(unix)]
#[test]
#[ignore = "subprocess helper"]
fn no_committer_identity_helper() {
    if std::env::var_os(crate::workspace_manager::fixture::REPLACEMENT_WITNESS).is_none() {
        return;
    }
    let marker = PathBuf::from(std::env::var_os(NO_IDENTITY_MARKER).expect("the marker"));
    fs_write(&marker, b"ran\n").expect("the marker");
    let (_tree, repo) = temp_engine_repo("no-identity");
    seed(
        &repo,
        TWO_INDEPENDENT_TASKS,
        Some("[engine]\nmax_parallel = 2\n\n[routing]\nreview = { enabled = false }\n"),
    );
    git_in(&repo, &["config", "--unset", "user.name"]);
    git_in(&repo, &["config", "--unset", "user.email"]);
    git_in(&repo, &["config", "user.useConfigOnly", "true"]);
    let ident = TestCommand::new("git")
        .arg("-C")
        .arg(&repo)
        .args(["var", "GIT_COMMITTER_IDENT"])
        .output()
        .expect("run git var");
    assert!(
        !ident.status.success(),
        "the premise: Git finds no committer identity in this repository and environment"
    );

    let source = SharedTopologyStubs(std::sync::Arc::new(TopologyStub::new(
        "printf 'edited by the topology stub\\n' > \"out.$$.txt\"",
        0,
    )));
    let report = run_with(&topology_options(&repo), &source)
        .expect("the run integrates without an operator identity");
    until_released(&repo, &report.run_id);
    assert_eq!(report.outcome(), RunOutcome::Complete, "{report:#?}");
    assert!(
        committed(&report, "t1") && committed(&report, "t2"),
        "{report:#?}"
    );
    let projected = crate::engine::topology::observe::observe(&repo, &report.run_id)
        .expect("observes")
        .expect("a schema-4 log")
        .report()
        .expect("projects");
    let picked = projected
        .integration_ledger
        .iter()
        .find(|row| row.basis == "stale_clean")
        .and_then(|row| row.proposed_sha.clone())
        .unwrap_or_else(|| {
            panic!(
                "the premise: one merge was a stale candidate's cherry-pick: {:#?}",
                projected.integration_ledger
            )
        });
    assert_eq!(
        git_in(&repo, &["log", "-1", "--format=%cn <%ce>", &picked]).trim(),
        "upstroke <upstroke@upstroke.local>",
        "the cherry-picked proposal carries the engine's committer identity"
    );
}

/// Three tasks in flight from one base. The two in slots `k0` and `k1` both
/// create `shared.txt` with different contents, and the one in `k2` writes a file
/// of its own: whichever merges first, a later candidate is stale and clean (a
/// merge verification) and another conflicts (a merge rejection, which spawns a
/// merge-repair task).
#[cfg(unix)]
const THREE_INDEPENDENT_TASKS: &str = "## Implement the widget\n\
                                       <!-- upstroke: id=t1 depends= paths=widget/** -->\n\
                                       Make it.\n\n## Implement the gadget\n\
                                       <!-- upstroke: id=t2 depends= paths=gadget/** -->\n\
                                       Make that.\n\n## Implement the gizmo\n\
                                       <!-- upstroke: id=t3 depends= paths=gizmo/** -->\n\
                                       Make the third.\n";

#[cfg(unix)]
const CONFLICTING_WORKER: &str = "case \"$(basename \"$PWD\")\" in k2-*) f=own.txt ;; *) f=shared.txt ;; \
                                  esac; sleep 1; printf 'written by %s\\n' \"$$\" > \"$f\"";

/// P12-W18. `export-decisions` over a schema-4 run with a merge-repair task:
/// one row per attempt, in today's columns, the repair task's attempts joined to
/// the frozen registry by its display id, and no verification or merge event as
/// a row. Each row is settled as the log settles its attempt: one that
/// succeeded, by `candidate_prepared`, is `passed`, with its finish and cost.
#[cfg(unix)]
#[test]
fn a_schema_4_export_keeps_todays_rows_and_joins_a_repair_task_to_the_registry() {
    let (_tree, repo) = temp_engine_repo("topology-export");
    seed(
        &repo,
        THREE_INDEPENDENT_TASKS,
        Some("[engine]\nmax_parallel = 3\nmax_merge_repairs = 2\n"),
    );
    let source = SharedTopologyStubs(std::sync::Arc::new(TopologyStub::new(
        CONFLICTING_WORKER,
        0,
    )));
    let report = run_with(&topology_options(&repo), &source).expect("the run ends");
    until_released(&repo, &report.run_id);
    let log = fs::read_to_string(rundir::public_dir(&repo, &report.run_id).join("events.jsonl"))
        .expect("the log");
    let kinds: Vec<String> = log
        .lines()
        .map(|line| {
            serde_json::from_str::<serde_json::Value>(line).expect("an event")["event"]
                .as_str()
                .unwrap_or_default()
                .to_owned()
        })
        .collect();
    assert!(
        kinds.iter().any(|kind| kind == "merge_rejected"),
        "the fixture's premise: a candidate's merge was rejected ({kinds:?})"
    );
    assert!(
        kinds
            .iter()
            .any(|kind| kind == "merge_verification_started"),
        "and verifications ran ({kinds:?})"
    );
    let starts = kinds
        .iter()
        .filter(|kind| *kind == "attempt_started")
        .count();

    let loaded = crate::export::load(&repo, &report.run_id).expect("the schema-4 export loads");
    assert_eq!(
        loaded.rows.len(),
        starts,
        "one row per attempt, and nothing else becomes a row"
    );
    let mut jsonl = Vec::new();
    crate::export::write(&loaded.rows, crate::export::Format::Jsonl, &mut jsonl).expect("jsonl");
    let rows: Vec<serde_json::Value> = String::from_utf8(jsonl)
        .expect("utf8")
        .lines()
        .map(|line| serde_json::from_str(line).expect("a row"))
        .collect();
    let task_ids: Vec<&str> = rows
        .iter()
        .map(|row| row["task_id"].as_str().unwrap_or_default())
        .collect();
    assert!(
        task_ids
            .iter()
            .any(|id| *id != "t1" && *id != "t2" && *id != "t3"),
        "a repair task's attempts are rows, joined by its display id: {task_ids:?}"
    );
    let passed = kinds
        .iter()
        .filter(|kind| *kind == "candidate_prepared")
        .count();
    let settled_as = |outcome: &str| {
        rows.iter()
            .filter(|row| row["outcome"] == outcome)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        settled_as("passed").len(),
        passed,
        "every attempt the log settles by `candidate_prepared` is exported as passed: {rows:#?}"
    );
    assert!(
        settled_as("interrupted").is_empty(),
        "the log interrupts no attempt, and a finished run leaves none dangling: {rows:#?}"
    );
    for row in settled_as("passed") {
        assert!(
            row["attempt_finished_at"].is_string() && row["cost_usd"].is_number(),
            "a passed row carries its settlement's finish and cost: {row}"
        );
    }
    let keys: Vec<String> = rows[0]
        .as_object()
        .expect("a row is an object")
        .keys()
        .cloned()
        .collect();
    for row in &rows {
        let these: Vec<String> = row
            .as_object()
            .expect("a row is an object")
            .keys()
            .cloned()
            .collect();
        assert_eq!(these, keys, "every row has today's columns");
    }
    let mut csv = Vec::new();
    crate::export::write(&loaded.rows, crate::export::Format::Csv, &mut csv).expect("csv");
    let csv = String::from_utf8(csv).expect("utf8");
    assert!(
        csv.starts_with("schema_version,run_id,upstroke_version,run_started_at,"),
        "{csv}"
    );
    assert_eq!(
        csv.lines().count(),
        starts + 1,
        "a header and one line per attempt"
    );
}

/// A directory name no string spells: a byte UTF-8 never produces on Unix, an unpaired
/// surrogate on Windows.
#[cfg(unix)]
fn a_root_name_no_string_can_spell() -> std::ffi::OsString {
    use std::os::unix::ffi::OsStringExt as _;
    std::ffi::OsString::from_vec(b"private-\xff".to_vec())
}

#[cfg(windows)]
fn a_root_name_no_string_can_spell() -> std::ffi::OsString {
    use std::os::windows::ffi::OsStringExt as _;
    let mut units: Vec<u16> = "private-".encode_utf16().collect();
    units.push(0xD800);
    std::ffi::OsString::from_wide(&units)
}

/// J4, `PR12-NONUTF8-PRIVATE-ROOT-LOSSY-IDENTITY`. A schema-4 run records its private half and
/// execution root as text. At the reviewed head a private root holding a byte UTF-8 never
/// produces was recorded lossily, and the resume then looked for another directory. The root
/// is now refused before any lock, and afterwards nothing of the run exists: no run directory
/// in the repository and nothing under the root. A filesystem that refuses such a name
/// (`EILSEQ`, APFS) cannot hold the root at all. There the run is refused earlier, where the
/// root is first read, and the test asserts that refusal and that nothing of the run exists,
/// under a label naming the assertions such a host cannot reach, as the `EILSEQ` cell of
/// `runner/container/resolve/tests.rs` does.
#[test]
fn a_schema_4_run_refuses_a_private_root_no_string_can_spell_before_any_state() {
    let (tree, repo) = temp_engine_repo("topology-unspellable-root");
    let private = tree.path().join(a_root_name_no_string_can_spell());
    // Where the name exists, the run reaches the UTF-8 guard, and its refusal and the empty root
    // are asserted. Where creating it fails with `EILSEQ`, no such root can exist: the run is
    // refused where the root is first read (`prelock::authorized_private_root`), before the
    // UTF-8 guard, and the root is asserted to be still absent. Any other outcome fails.
    let (label, needle, created) = match fs_create_dir(&private) {
        Ok(()) => ("not UTF-8", "is not valid UTF-8".to_owned(), true),
        #[cfg(unix)]
        Err(error) if error.raw_os_error() == Some(libc::EILSEQ) => (
            "not UTF-8, refused by this host with EILSEQ: refused where the root is read, before \
             the UTF-8 guard, so the UTF-8 refusal and the empty-root check are not reached",
            format!("failed to read {}", private.display()),
            false,
        ),
        Err(error) => panic!("a private root UTF-8 cannot spell: {error}"),
    };
    let mut opts = topology_options(&repo);
    opts.private_root = Some(private.clone());
    let source = SharedTopologyStubs(std::sync::Arc::new(TopologyStub::new(
        TOPOLOGY_STUB_EDIT,
        0,
    )));
    let refused = run_with(&opts, &source).expect_err("an unspellable private root is refused");
    assert!(
        refused.to_string().contains(&needle),
        "{label}: the refusal says why: {refused}"
    );
    assert!(
        rundir::run_dir_names(&repo).is_empty(),
        "{label}: no run directory exists after the refusal"
    );
    if created {
        assert!(
            fs::read_dir(&private)
                .expect("the refused root is still readable")
                .next()
                .is_none(),
            "{label}: nothing was created under the refused root"
        );
    } else {
        assert!(
            fs::symlink_metadata(&private).is_err(),
            "{label}: the root this host refused was not created by the run"
        );
    }
}

/// J4's other side: a private root whose name holds U+FFFD is valid UTF-8, so it is not
/// refused, and the run records both paths that hang from it exactly. The resume finds the
/// run's private half through the recorded locator alone, and refuses only because the run
/// has finished. Each recorded path is spelled as the code that derives it spells it: the
/// private half from the root as `fs::canonicalize` resolves it (`prelock`), and the execution
/// root as the workspace manager spells the paths it derives, without Windows' verbatim prefix
/// (`fixture::canonical`). Native Windows CI run 41579577562 failed when this test compared the
/// execution root with the first spelling.
#[test]
fn a_private_root_named_with_the_replacement_character_is_recorded_exactly() {
    let (tree, repo) = temp_engine_repo("topology-replacement-root");
    let private = tree.path().join("private-\u{FFFD}");
    fs_create_dir(&private).expect("a private root whose name is valid UTF-8");
    let mut opts = topology_options(&repo);
    opts.private_root = Some(private.clone());
    let source = SharedTopologyStubs(std::sync::Arc::new(TopologyStub::new(
        TOPOLOGY_STUB_EDIT,
        0,
    )));
    let report = run_with(&opts, &source).expect("the run completes");
    until_released(&repo, &report.run_id);
    let canonical = fs::canonicalize(&private).expect("the private root canonicalizes");
    let recorded = first_line_of_the_log(&repo, &report.run_id);
    assert_eq!(
        recorded["data"]["private_dir"].as_str(),
        canonical.join("runs").join(&report.run_id).to_str(),
        "the private half is recorded exactly"
    );
    // The root as the workspace manager spells it: `fs::canonicalize` above, through
    // `strip_verbatim` on Windows and unchanged elsewhere.
    let managed_root = crate::workspace_manager::fixture::canonical(&private);
    let execution_root = recorded["data"]["execution_root"]
        .as_str()
        .expect("the execution root is recorded");
    assert!(
        Path::new(execution_root).starts_with(managed_root.join("workspaces")),
        "the execution root is recorded exactly under the root: {execution_root}"
    );
    let mut resume = resume_options(&repo, &report.run_id);
    resume.private_root = None;
    let refused =
        resume_with(&resume, &source).expect_err("a finished run has nothing to continue");
    assert!(
        refused.to_string().contains("already finished"),
        "the recorded locator names the run's private half: {refused}"
    );
}

#[cfg(unix)]
const UNSPELLABLE_HOME_REPO: &str = "UPSTROKE_UNSPELLABLE_HOME_REPO";

#[cfg(unix)]
#[derive(Debug, Default, PartialEq, Eq)]
struct TreeSnapshot {
    entries: Vec<PathBuf>,
    unread: Vec<PathBuf>,
}

#[cfg(unix)]
fn every_path_under(root: &Path) -> TreeSnapshot {
    let not_found = |error: &std::io::Error| error.kind() == std::io::ErrorKind::NotFound;
    let relative = |path: &Path| {
        path.strip_prefix(root)
            .expect("an entry under the root")
            .to_path_buf()
    };
    let mut snapshot = TreeSnapshot::default();
    let mut pending = vec![root.to_path_buf()];
    while let Some(directory) = pending.pop() {
        let listed = match fs::read_dir(&directory) {
            Ok(listed) => listed,
            Err(error) if not_found(&error) => {
                snapshot.unread.push(relative(&directory));
                continue;
            }
            Err(error) => panic!("list {}: {error}", directory.display()),
        };
        for entry in listed {
            let entry = entry
                .unwrap_or_else(|error| panic!("an entry of {}: {error}", directory.display()));
            let path = entry.path();
            match entry.file_type() {
                Ok(kind) => {
                    if kind.is_dir() {
                        pending.push(path.clone());
                    }
                    snapshot.entries.push(relative(&path));
                }
                Err(error) if not_found(&error) => snapshot.unread.push(relative(&path)),
                Err(error) => panic!("the type of {}: {error}", path.display()),
            }
        }
    }
    snapshot.entries.sort();
    snapshot.unread.sort();
    snapshot
}

#[cfg(unix)]
#[test]
fn the_tree_snapshot_lists_by_the_platforms_own_names_and_types_and_notes_what_it_cannot_read() {
    let tree = temp_engine_scratch("tree-snapshot");
    let directory = tree.path().join("d");
    fs_create_dir(&directory).expect("a directory");
    fs_write(directory.join("f"), "a file\n").expect("a file");
    fs_symlink(tree.path().join("absent"), tree.path().join("dangling"))
        .expect("a link to nothing");
    fs_symlink(&directory, tree.path().join("linked")).expect("a link to the directory");
    assert_eq!(
        every_path_under(tree.path()),
        TreeSnapshot {
            entries: ["d", "d/f", "dangling", "linked"]
                .into_iter()
                .map(PathBuf::from)
                .collect(),
            unread: Vec::new(),
        },
        "every entry by its listed name, links not followed"
    );
    assert_eq!(
        every_path_under(&tree.path().join("absent")),
        TreeSnapshot {
            entries: Vec::new(),
            unread: vec![PathBuf::new()],
        },
        "a root that cannot be read is noted, not a panic"
    );
}

#[cfg(unix)]
#[test]
fn a_schema_4_run_refuses_an_unspellable_default_private_root_before_it_creates_anything() {
    for home_exists in [true, false] {
        let (tree, repo) = temp_engine_repo(&format!(
            "topology-unspellable-home-{}",
            u8::from(home_exists)
        ));
        let home = tree.path().join(a_root_name_no_string_can_spell());
        if home_exists {
            match fs_create_dir(&home) {
                Ok(()) => {}
                Err(error) if error.raw_os_error() == Some(libc::EILSEQ) => continue,
                Err(error) => panic!("a home directory UTF-8 cannot spell: {error}"),
            }
        }
        let snapshot = || (every_path_under(tree.path()), every_path_under(&home));
        let before = snapshot();
        let ended = crate::agent::proc::test_support::run_test_isolated(
            "engine::tests::topology_profiles::unspellable_default_root_child",
            &[
                ("HOME", home.as_os_str()),
                ("USERPROFILE", home.as_os_str()),
                (UNSPELLABLE_HOME_REPO, repo.as_os_str()),
            ],
            Duration::from_secs(300),
        );
        let after = snapshot();
        assert_eq!(
            (&after.0.entries, &after.1.entries),
            (&before.0.entries, &before.1.entries),
            "home exists: {home_exists}: the refusal created nothing, the recorded-objects \
             include included. Listed and not read, under the tree and the home: before {:?}, \
             after {:?}: {ended}",
            (&before.0.unread, &before.1.unread),
            (&after.0.unread, &after.1.unread)
        );
        assert!(
            ended.status.is_some_and(|status| status.success())
                && ended.stdout.contains("1 passed"),
            "home exists: {home_exists}: the run is refused for its default root: {ended}"
        );
        assert!(
            fs::symlink_metadata(home.join(".upstroke")).is_err(),
            "home exists: {home_exists}: no default root under the home"
        );
    }
}

#[cfg(unix)]
#[test]
#[ignore = "subprocess helper"]
fn unspellable_default_root_child() {
    let Some(repo) = std::env::var_os(UNSPELLABLE_HOME_REPO).map(PathBuf::from) else {
        return;
    };
    let mut opts = options(&repo);
    opts.legacy_writer = false;
    opts.private_root = None;
    let source = SharedTopologyStubs(std::sync::Arc::new(TopologyStub::new(
        TOPOLOGY_STUB_EDIT,
        0,
    )));
    let refused = run_with(&opts, &source).expect_err("an unspellable default root is refused");
    let said = refused.to_string();
    assert!(
        said.contains("the default private root") && said.contains("is not valid UTF-8"),
        "{said}"
    );
    assert!(said.contains("Nothing was locked or created"), "{said}");
    assert!(
        rundir::run_dir_names(&repo).is_empty(),
        "no run directory exists after the refusal"
    );
}

#[cfg(unix)]
#[test]
fn the_default_root_check_judges_the_path_the_root_will_resolve_to() {
    use std::os::unix::ffi::OsStrExt as _;

    let check = crate::engine::topology::prelock::refuse_unspellable_default_root;
    let tree = temp_engine_scratch("default-root-spelling");
    let home = tree.path().join("home");
    fs_create_dir(&home).expect("a home text spells");
    check(&home.join(".upstroke")).expect("a missing root under a home text spells");
    check(&home).expect("an existing root text spells");

    let unspellable = tree.path().join(std::ffi::OsStr::from_bytes(b"home-\xff"));
    let refused = check(&unspellable.join(".upstroke"))
        .expect_err("a missing root under a missing home no string spells");
    assert!(
        refused.to_string().contains("is not valid UTF-8")
            && refused
                .to_string()
                .contains("Nothing was locked or created"),
        "{refused}"
    );
    let linked = match fs_symlink(&home, &unspellable) {
        Ok(()) => {
            check(&unspellable.join(".upstroke"))
                .expect("a link no string spells that resolves to a home text spells");
            true
        }
        Err(error) if error.raw_os_error() == Some(libc::EILSEQ) => false,
        Err(error) => panic!("a link whose name no string spells: {error}"),
    };
    let mut expected = vec![PathBuf::from("home")];
    if linked {
        expected.push(PathBuf::from(std::ffi::OsStr::from_bytes(b"home-\xff")));
    }
    expected.sort();
    assert_eq!(
        every_path_under(tree.path()),
        TreeSnapshot {
            entries: expected,
            unread: Vec::new(),
        },
        "the checks created nothing"
    );
}

/// J3, `PR12-REPORT-OMITS-INTEGRATION-REVIEW-SPEND` (both reviews). Three tasks in flight from
/// one base: a later candidate is stale and clean, so its integration verification runs a
/// review the run's spend ledger charges. At the reviewed head the CLI report collected
/// attempt records only and its total missed that charge ($0.10 against $0.11 recorded; the
/// second witness, $0.0400 against $0.0500). The report now carries those passes on the
/// candidate's task, once, and its total, and the tasks' own totals, are the ledger's, with no
/// mismatch warning.
#[cfg(unix)]
#[test]
fn a_schema_4_report_counts_every_integration_review_once() {
    let (_tree, repo) = temp_engine_repo("topology-integration-spend");
    seed(
        &repo,
        THREE_INDEPENDENT_TASKS,
        Some("[engine]\nmax_parallel = 3\nmax_merge_repairs = 2\n"),
    );
    let source = SharedTopologyStubs(std::sync::Arc::new(TopologyStub::new(
        CONFLICTING_WORKER,
        0,
    )));
    let report = run_with(&topology_options(&repo), &source).expect("the run ends");
    until_released(&repo, &report.run_id);
    let log = fs::read(rundir::public_dir(&repo, &report.run_id).join("events.jsonl"))
        .expect("the run's log");
    let events = crate::topology::fold::TopologyFold::parse_log(&log).expect("the log parses");
    let ledger = crate::engine::topology::select::Spend::replay(&events).run_total();
    let integration = crate::engine::topology::select::IntegrationReviews::replay(&events);
    let integration_cost: f64 = integration.all().filter_map(|review| review.cost_usd).sum();
    assert!(
        integration_cost > 0.0,
        "the premise: an integration verification charged a review"
    );
    assert!(
        (report.total_cost_usd - ledger).abs() < 1e-9,
        "the report's total {} is the ledger's {ledger}",
        report.total_cost_usd
    );
    let tasks: f64 = report
        .tasks
        .iter()
        .filter_map(TaskReport::total_cost_usd)
        .sum();
    assert!(
        (tasks - ledger).abs() < 1e-9,
        "the tasks' own totals {tasks} add up to the ledger's {ledger}"
    );
    assert!(
        !report
            .warnings
            .iter()
            .any(|warning| warning.contains("differs from")),
        "no cost mismatch is reported: {:?}",
        report.warnings
    );
}

/// J7, PR12 regression review #4: a schema-4 resume runs the gates its run recorded and says
/// how today's config differs, as `resume_runs_the_gates_the_run_recorded_not_todays` pins for
/// the sequential engine (DESIGN §17). At the reviewed head the resume restored the recorded
/// gates without comparing them, so an edited gate passed unremarked. Today's config here edits
/// one gate's command and another's timeout, renames a third, and changes the shell: the
/// warning names every edit, and the recorded gates, not today's failing command, decide the
/// run.
#[test]
fn a_schema_4_resume_runs_the_recorded_gates_and_names_how_todays_differ() {
    let config = |shell: &str, check: &str, lint_secs: u64, third: &str| {
        format!(
            "[interaction]\nmode = \"never\"\n\n{shell}\
             [[gates]]\nname = \"check\"\ncmd = \"{check}\"\ntimeout_secs = 600\n\n\
             [[gates]]\nname = \"lint\"\ncmd = \"git --version\"\ntimeout_secs = {lint_secs}\n\n\
             [[gates]]\nname = \"{third}\"\ncmd = \"git --version\"\ntimeout_secs = 600\n"
        )
    };
    let (tree, repo) = temp_engine_repo("topology-gates-recorded");
    seed(
        &repo,
        WORKER_ONLY_PLAN,
        Some(&config("", "git --version", 600, "old")),
    );
    let source = SharedTopologyStubs(std::sync::Arc::new(TopologyStub::new(
        TOPOLOGY_STUB_EDIT,
        1,
    )));
    let parked = run_with(&topology_options(&repo), &source).expect("the run parks");
    assert_eq!(parked.outcome(), RunOutcome::Parked, "{parked:#?}");
    until_released(&repo, &parked.run_id);
    let [asked] = parked.questions.as_slice() else {
        panic!("one question: {parked:#?}");
    };
    submit_answer(
        &repo,
        &asked.question.id.to_string(),
        crate::answer::Reply::Text("the first".to_owned()),
    )
    .expect("the answer is recorded");

    let today = tree.path().join("today.toml");
    fs_write(
        &today,
        config(
            "[engine]\nshell = \"pwsh\"\n\n",
            "git frobnicate-not-a-command",
            900,
            "new",
        ),
    )
    .expect("today's config");
    let mut resume = resume_options(&repo, &parked.run_id);
    resume.private_root = None;
    resume.config_path = Some(today);
    let resumed = resume_with(&resume, &source).expect("the resume completes the run");

    assert_eq!(resumed.outcome(), RunOutcome::Complete, "{resumed:#?}");
    assert!(
        committed(&resumed, "t1"),
        "the recorded `check` ran, not today's failing command: {resumed:#?}"
    );
    assert_eq!(resumed.gates, ["check", "lint", "old"]);
    let warning = resumed
        .warnings
        .iter()
        .find(|warning| warning.contains("the gates in today's config differ"))
        .unwrap_or_else(|| panic!("no gate-difference warning: {:?}", resumed.warnings));
    let native = crate::gates::ShellKind::native().program();
    for edit in [
        format!(
            "`check` runs `git --version` and today's config says `git frobnicate-not-a-command`, \
             and runs under `{native}` and today's config says `pwsh`"
        ),
        format!(
            "`lint` runs under `{native}` and today's config says `pwsh`, and has 600s to finish \
             and today's config allows 900s"
        ),
        "`old` (`git --version`) is in the record and not in today's config".to_owned(),
        "`new` (`git --version`) is in today's config and not in the record".to_owned(),
        "Start a new run to adopt them".to_owned(),
    ] {
        assert!(warning.contains(&edit), "names `{edit}`: {warning}");
    }
}
/// J1, PR12 regression review #1 (P1). A schema-4 ladder that escalates onto the frontier once
/// the run's reported spend has reached `ask_before.frontier_escalation_over_usd` asks first,
/// as the sequential engine's `should_approve_spend` does (DESIGN §12). At the reviewed head the
/// schema-4 entry never supplied the control and the frontier ran unasked. Here, under the
/// coordinator, the question parks the run before any frontier worker starts, a resume with no
/// answer parks again and starts nothing, and the approval then runs the frontier attempt.
#[test]
fn a_schema_4_frontier_escalation_over_the_threshold_waits_for_its_approval() {
    let (_tree, repo) = temp_engine_repo("topology-approve-spend");
    seed(&repo, &escalating_plan(), Some(SPEND_APPROVAL_CONFIG));
    let stub = std::sync::Arc::new(ObservedStub::new(0));
    let source = SharedObserved(std::sync::Arc::clone(&stub));
    let parked = run_with(&topology_options(&repo), &source).expect("the run parks");
    assert_eq!(parked.outcome(), RunOutcome::Parked, "{parked:#?}");
    let [asked] = parked.questions.as_slice() else {
        panic!("one question: {parked:#?}");
    };
    assert_eq!(asked.question.kind, QuestionKind::ApproveSpend);
    for named in ["frontier", "$0.0100"] {
        assert!(
            asked.question.context.contains(named),
            "the question names `{named}`: {}",
            asked.question.context
        );
    }
    assert_eq!(
        stub.workers(),
        ["claude-sonnet-5"],
        "no frontier worker ran unapproved"
    );
    until_released(&repo, &parked.run_id);

    let mut resume = resume_options(&repo, &parked.run_id);
    resume.private_root = None;
    let again = resume_with(&resume, &source).expect("an unanswered resume parks again");
    assert_eq!(again.outcome(), RunOutcome::Parked, "{again:#?}");
    assert_eq!(
        stub.workers(),
        ["claude-sonnet-5"],
        "and still runs nothing on the frontier"
    );
    until_released(&repo, &parked.run_id);

    submit_answer(
        &repo,
        &asked.question.id.to_string(),
        crate::answer::Reply::Option(1),
    )
    .expect("the approval is recorded");
    let report = resume_with(&resume, &source).expect("the approved run completes");
    assert_eq!(report.outcome(), RunOutcome::Complete, "{report:#?}");
    assert!(committed(&report, "t1"), "{report:#?}");
    assert_eq!(stub.workers(), ["claude-sonnet-5", FRONTIER_MODEL]);
    let events = log_events(&repo, &parked.run_id);
    let at = |kind: &str| events.iter().position(|event| event["event"] == kind);
    let raised = at("question_raised").expect("the question");
    let answered = at("question_answered").expect("its answer");
    let frontier = events
        .iter()
        .position(|event| event["event"] == "attempt_started" && event["data"]["rung"] == 1)
        .expect("the frontier attempt");
    assert!(
        raised < answered && answered < frontier,
        "asked, then approved, then run: {raised}, {answered}, {frontier}"
    );
}

/// J1: a declined spend approval fails the task through the halt policy with nothing spent on
/// the frontier, here through the step loop (the sequential engine's
/// `a_declined_spend_approval_fails_the_task_through_the_halt_policy`).
#[test]
fn a_schema_4_declined_spend_approval_fails_the_task_before_the_frontier_runs() {
    let (_tree, repo) = temp_engine_repo("topology-decline-spend");
    seed(&repo, &escalating_plan(), Some(SPEND_APPROVAL_CONFIG));
    let stub = ObservedStub::new(0);
    let source = BorrowedObserved(&stub);
    let parked = run_with(&topology_options(&repo), &source).expect("the run parks");
    assert_eq!(parked.outcome(), RunOutcome::Parked, "{parked:#?}");
    until_released(&repo, &parked.run_id);
    let [asked] = parked.questions.as_slice() else {
        panic!("one question: {parked:#?}");
    };
    submit_answer(
        &repo,
        &asked.question.id.to_string(),
        crate::answer::Reply::Decline,
    )
    .expect("the decline is recorded");

    let mut resume = resume_options(&repo, &parked.run_id);
    resume.private_root = None;
    let report = resume_with(&resume, &source).expect("the declined run ends");
    assert_eq!(report.outcome(), RunOutcome::Halted, "{report:#?}");
    assert!(
        matches!(task(&report, "t1").status, TaskRunStatus::Failed { .. }),
        "{report:#?}"
    );
    assert_eq!(
        stub.workers(),
        ["claude-sonnet-5"],
        "declining spent nothing on the frontier"
    );
}

/// J1: while one task's escalation waits for its approval, an unrelated task runs to its merge
/// under the coordinator, and the run ends parked on the one question with nothing run on the
/// frontier.
#[test]
fn a_schema_4_spend_approval_parks_only_its_own_task() {
    let (_tree, repo) = temp_engine_repo("topology-approve-spend-alongside");
    seed(
        &repo,
        &format!(
            "{}\n## Two\n<!-- upstroke: id=t2 kind=implement depends= -->\nMake it.\n",
            escalating_plan()
        ),
        Some(&format!(
            "{SPEND_APPROVAL_CONFIG}\n[engine]\nmax_parallel = 2\n"
        )),
    );
    let stub = std::sync::Arc::new(ObservedStub::new(0));
    let source = SharedObserved(std::sync::Arc::clone(&stub));
    let parked = run_with(&topology_options(&repo), &source).expect("the run parks");
    assert_eq!(parked.outcome(), RunOutcome::Parked, "{parked:#?}");
    assert!(
        committed(&parked, "t2"),
        "the unrelated task merged: {parked:#?}"
    );
    assert!(
        matches!(task(&parked, "t1").status, TaskRunStatus::Parked { .. }),
        "{parked:#?}"
    );
    let [asked] = parked.questions.as_slice() else {
        panic!("one question: {parked:#?}");
    };
    assert_eq!(asked.question.kind, QuestionKind::ApproveSpend);
    assert!(
        !stub.workers().iter().any(|model| model == FRONTIER_MODEL),
        "{:?}",
        stub.workers()
    );
}

/// J1: under the threshold an escalation onto the frontier needs no approval, and its attempt
/// runs unasked.
#[test]
fn a_schema_4_frontier_escalation_under_the_threshold_runs_unasked() {
    let (_tree, repo) = temp_engine_repo("topology-spend-under-threshold");
    let config = SPEND_APPROVAL_CONFIG.replace("0.005", "1.0");
    seed(&repo, &escalating_plan(), Some(&config));
    let stub = ObservedStub::new(0);
    let report =
        run_with(&topology_options(&repo), &BorrowedObserved(&stub)).expect("the run completes");
    assert_eq!(report.outcome(), RunOutcome::Complete, "{report:#?}");
    assert!(committed(&report, "t1"), "{report:#?}");
    assert_eq!(stub.workers(), ["claude-sonnet-5", FRONTIER_MODEL]);
    assert!(
        !event_kinds(&repo, &report.run_id)
            .iter()
            .any(|kind| kind == "question_raised"),
        "nothing was asked"
    );
}

/// The words the J2 test answers with: an instruction no prompt holds unless the answer reached
/// it.
const UNIQUE_ANSWER: &str = "Use UNIQUE_ZEBRA_FORMAT_739 for the widget.";

/// J2, PR12 regression review #2 (P1), `PR249-ANSWER-TEXT-NOT-CARRIED`: a person's answer in their
/// own words reaches the resumed worker as an instruction and its reviewer as a decision, under
/// the coordinator and under the step loop, and the log keeps the words. At the reviewed head the
/// answer un-parked the task and reached no agent: `question_answered` kept only an option index
/// and the entry gave every review an empty list of decisions. Each mode parks on the worker's
/// question, takes `upstroke answer --text` and resumes.
#[test]
fn a_schema_4_answer_in_words_reaches_the_next_worker_and_its_reviewer() {
    for shared in [true, false] {
        let (_tree, repo) = temp_engine_repo(&format!("topology-answer-words-{shared}"));
        let stub = std::sync::Arc::new(ObservedStub::new(1));
        let shared_source = SharedObserved(std::sync::Arc::clone(&stub));
        let borrowed_source = BorrowedObserved(&stub);
        let source: &dyn AdapterSource = if shared {
            &shared_source
        } else {
            &borrowed_source
        };
        let parked = run_with(&topology_options(&repo), source).expect("the run parks");
        assert_eq!(parked.outcome(), RunOutcome::Parked, "{parked:#?}");
        until_released(&repo, &parked.run_id);
        let [asked] = parked.questions.as_slice() else {
            panic!("one question: {parked:#?}");
        };
        submit_answer(
            &repo,
            &asked.question.id.to_string(),
            crate::answer::Reply::Text(UNIQUE_ANSWER.to_owned()),
        )
        .expect("the answer is recorded");
        let before = stub.built().len();

        let mut resume = resume_options(&repo, &parked.run_id);
        resume.private_root = None;
        let report = resume_with(&resume, source).expect("the resume completes the run");
        assert_eq!(report.outcome(), RunOutcome::Complete, "{report:#?}");
        let resumed = stub.built().split_off(before);
        let worker = resumed
            .iter()
            .find(|built| !built.reviewer)
            .expect("a resumed worker");
        assert!(
            worker.prompt.contains(UNIQUE_ANSWER)
                && worker
                    .prompt
                    .contains("This is an instruction from a person"),
            "shared {shared}: the worker is told:\n{}",
            worker.prompt
        );
        let reviewer = resumed
            .iter()
            .find(|built| built.reviewer)
            .expect("its reviewer");
        assert!(
            reviewer.prompt.contains(UNIQUE_ANSWER)
                && reviewer.prompt.contains("This is a decision from a person"),
            "shared {shared}: the reviewer is told:\n{}",
            reviewer.prompt
        );
        let answered = log_events(&repo, &parked.run_id)
            .into_iter()
            .find(|event| event["event"] == "question_answered")
            .expect("the answer's record");
        assert_eq!(
            answered["data"]["text"], UNIQUE_ANSWER,
            "shared {shared}: the log keeps the words"
        );
    }
}
