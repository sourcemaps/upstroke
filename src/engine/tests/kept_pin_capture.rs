#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

pub(super) const TORN_REGISTRATION: &str = "foreign-torn";

pub(super) fn after_capture_failed(error: impl std::fmt::Display) -> UpstrokeError {
    UpstrokeError::Git {
        message: format!("the test's after-capture step: {error}"),
    }
}

pub(super) fn git_after_capture(root: &Path, args: &[&str]) -> Result<String, UpstrokeError> {
    let output = TestCommand::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .output()
        .map_err(after_capture_failed)?;
    if !output.status.success() {
        return Err(after_capture_failed(format!(
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

pub(super) fn torn_registration_of(repo: &Path) -> PathBuf {
    repo.join(".git").join("worktrees").join(TORN_REGISTRATION)
}

pub(super) fn plant_a_torn_registration_in(repo: &Path) -> std::io::Result<PathBuf> {
    let admin = torn_registration_of(repo);
    fs_create_dir_all(&admin)?;
    let checkout = repo.with_file_name("torn-checkout").join(".git");
    let mut gitdir =
        crate::runner::host::GitdirRule::native().spelling(checkout.as_os_str().as_encoded_bytes());
    gitdir.push(b'\n');
    fs_write(admin.join("gitdir"), gitdir)?;
    fs_write(admin.join("commondir"), b"")?;
    Ok(admin)
}

pub(super) fn repair_the_torn_registration(repo: &Path) {
    fs_remove_dir_all(torn_registration_of(repo)).expect("the operator removes the residue");
}

pub(super) fn captured_marker(repo: &Path) -> PathBuf {
    repo.with_file_name("captured.txt")
}

pub(super) fn record_the_capture(
    workspace: &Workspace,
    candidate: &crate::workspace::CapturedCandidate,
) -> Result<(), UpstrokeError> {
    fs_write(
        captured_marker(workspace.root()),
        format!(
            "{} {} {}",
            candidate.branch_ref, candidate.parent_oid, candidate.tree_oid
        ),
    )
    .map_err(after_capture_failed)
}

pub(super) fn captured(repo: &Path) -> (String, String, String) {
    let text = fs::read_to_string(captured_marker(repo)).expect("the capture was recorded");
    let mut parts = text.split_whitespace().map(str::to_owned);
    let mut next = || parts.next().expect("three captured identities");
    (next(), next(), next())
}

pub(super) fn tear_after_capture(
    workspace: &Workspace,
    candidate: &crate::workspace::CapturedCandidate,
) -> Result<(), UpstrokeError> {
    record_the_capture(workspace, candidate)?;
    plant_a_torn_registration_in(workspace.root())
        .map(|_| ())
        .map_err(after_capture_failed)
}

pub(super) fn unstage_and_tear_after_capture(
    workspace: &Workspace,
    candidate: &crate::workspace::CapturedCandidate,
) -> Result<(), UpstrokeError> {
    record_the_capture(workspace, candidate)?;
    git_after_capture(
        workspace.root(),
        &["reset", "-q", "HEAD", "--", "agent-output.txt"],
    )?;
    plant_a_torn_registration_in(workspace.root())
        .map(|_| ())
        .map_err(after_capture_failed)
}

pub(super) fn move_head_and_tear_after_capture(
    workspace: &Workspace,
    candidate: &crate::workspace::CapturedCandidate,
) -> Result<(), UpstrokeError> {
    record_the_capture(workspace, candidate)?;
    let root = workspace.root();
    let moved = git_after_capture(
        root,
        &[
            "commit-tree",
            "HEAD^{tree}",
            "-p",
            "HEAD",
            "-m",
            "moved after capture",
        ],
    )?;
    git_after_capture(root, &["update-ref", &candidate.branch_ref, &moved])?;
    plant_a_torn_registration_in(root)
        .map(|_| ())
        .map_err(after_capture_failed)
}

pub(super) fn block_the_kept_pin_and_tear_after_capture(
    workspace: &Workspace,
    candidate: &crate::workspace::CapturedCandidate,
) -> Result<(), UpstrokeError> {
    record_the_capture(workspace, candidate)?;
    let root = workspace.root();
    let run_id =
        rundir::latest_run(root).ok_or_else(|| after_capture_failed("no run has started"))?;
    let below = format!(
        "{}{}/blocker",
        super::coordinator::prepared_pin_ref(&run_id, 0, 1),
        crate::workspace::KEPT_PIN_SUFFIX
    );
    git_after_capture(root, &["update-ref", &below, &candidate.parent_oid])?;
    plant_a_torn_registration_in(root)
        .map(|_| ())
        .map_err(after_capture_failed)
}

pub(super) fn block_the_snapshot_store_after_capture(
    workspace: &Workspace,
    candidate: &crate::workspace::CapturedCandidate,
) -> Result<(), UpstrokeError> {
    record_the_capture(workspace, candidate)?;
    let run_id = rundir::latest_run(workspace.root())
        .ok_or_else(|| after_capture_failed("no run has started"))?;
    let store = paths_of(workspace.root(), &run_id).gate_worktrees();
    fs_create_dir_all(&store).map_err(after_capture_failed)?;
    let intents = store.join("intents");
    if intents.is_dir() {
        fs_remove_dir_all(&intents).map_err(after_capture_failed)?;
    }
    fs_write(&intents, "not a directory\n").map_err(after_capture_failed)
}

pub(super) fn fail_after_capture(
    workspace: &Workspace,
    candidate: &crate::workspace::CapturedCandidate,
) -> Result<(), UpstrokeError> {
    record_the_capture(workspace, candidate)?;
    Err(after_capture_failed(
        "an attempt error that is not the registry's",
    ))
}

pub(super) fn replace_the_new_blob_and_tear_after_capture(
    workspace: &Workspace,
    candidate: &crate::workspace::CapturedCandidate,
) -> Result<(), UpstrokeError> {
    record_the_capture(workspace, candidate)?;
    let root = workspace.root();
    let listing = git_after_capture(
        root,
        &[
            "-c",
            "core.useReplaceRefs=false",
            "ls-tree",
            &candidate.tree_oid,
            "new.txt",
        ],
    )?;
    let original = listing
        .split_whitespace()
        .nth(2)
        .ok_or_else(|| after_capture_failed("no new.txt in the captured tree"))?
        .to_owned();
    let other = root.with_file_name("replacement.txt");
    fs_write(&other, "replacement content\n").map_err(after_capture_failed)?;
    let replacement = git_after_capture(root, &["hash-object", "-w", &other.to_string_lossy()])?;
    git_after_capture(root, &["replace", &original, &replacement])?;
    plant_a_torn_registration_in(root)
        .map(|_| ())
        .map_err(after_capture_failed)
}

pub(super) fn replace_the_captured_tree_and_tear_after_capture(
    workspace: &Workspace,
    candidate: &crate::workspace::CapturedCandidate,
) -> Result<(), UpstrokeError> {
    record_the_capture(workspace, candidate)?;
    let root = workspace.root();
    let parent_tree = git_after_capture(
        root,
        &[
            "-c",
            "core.useReplaceRefs=false",
            "rev-parse",
            &format!("{}^{{tree}}", candidate.parent_oid),
        ],
    )?;
    git_after_capture(root, &["replace", &candidate.tree_oid, &parent_tree])?;
    plant_a_torn_registration_in(root)
        .map(|_| ())
        .map_err(after_capture_failed)
}

pub(super) fn one_gated_task(repo: &Path) {
    seed(
        repo,
        "## Implement the widget\n<!-- upstroke: id=t1 kind=implement depends= -->\n",
        Some(
            "[routing]\nimplement = { chain = [\"small\"], attempts_per = 1 }\n\n\
             [[gates]]\nname = \"version\"\ncmd = \"git --version\"\n",
        ),
    );
}

pub(super) fn refusal_options(
    repo: &Path,
    after_capture: super::options::AfterCandidateCapture,
) -> RunOptions {
    let mut opts = options(repo);
    opts.config_path = Some(repo.join("upstroke.toml"));
    opts.after_candidate_capture = Some(after_capture);
    opts
}

pub(super) fn resume_the_run(
    repo: &Path,
    run_id: &str,
    adapters: &dyn AdapterSource,
) -> Result<RunReport, UpstrokeError> {
    resume_harness(
        &resume_options(repo, run_id),
        &Harness {
            adapters,
            answers: None,
            sleeper: None,
        },
    )
}

pub(super) fn kept_pins(repo: &Path) -> Vec<(String, String)> {
    git_in(
        repo,
        &[
            "for-each-ref",
            "--format=%(refname) %(objectname)",
            "refs/upstroke/prepared/",
        ],
    )
    .lines()
    .filter_map(|line| line.split_once(' '))
    .filter(|(name, _)| name.ends_with("-kept"))
    .map(|(name, oid)| (name.to_owned(), oid.to_owned()))
    .collect()
}

pub(super) fn registry_refusal_text(
    result: &Result<RunReport, UpstrokeError>,
    what: &str,
) -> String {
    match result {
        Err(UpstrokeError::RegistryRefused { message }) => message.clone(),
        Err(other) => panic!("{what}: a registry refusal, never {other:?}"),
        Ok(report) => panic!("{what}: a registry refusal, not {report:?}"),
    }
}

pub(super) fn kept_pin_warning(report: &RunReport) -> Option<&String> {
    report
        .warnings
        .iter()
        .find(|warning| warning.contains("-kept"))
}

pub(super) fn tree_of(repo: &Path, revision: &str) -> String {
    git_in(
        repo,
        &[
            "-c",
            "core.useReplaceRefs=false",
            "rev-parse",
            &format!("{revision}^{{tree}}"),
        ],
    )
    .trim()
    .to_owned()
}

pub(super) fn status_of(repo: &Path) -> String {
    git_in(
        repo,
        &[
            "--no-replace-objects",
            "-c",
            "core.useReplaceRefs=false",
            "status",
            "--porcelain",
        ],
    )
}

pub(super) fn advertised_commands(warning: &str, pin: &str) -> Vec<String> {
    warning
        .split('`')
        .skip(1)
        .step_by(2)
        .filter(|span| span.starts_with("git "))
        .map(|span| span.replace("<pin>", pin))
        .collect()
}

pub(super) fn subcommand_of(command: &str) -> String {
    let mut words = command.split_whitespace().skip(1);
    while let Some(word) = words.next() {
        if word == "-c" || word == "-C" {
            words.next();
            continue;
        }
        if word.starts_with('-') {
            continue;
        }
        return word.to_owned();
    }
    String::new()
}

pub(super) fn run_the_advertised(repo: &Path, command: &str) -> std::process::ExitStatus {
    let mut words = command.split_whitespace();
    assert_eq!(words.next(), Some("git"), "{command}");
    TestCommand::new("git")
        .arg("-C")
        .arg(repo)
        .args(words)
        .status()
        .expect("run the advertised command")
}

pub(super) fn follow_the_restore(repo: &Path, warning: &str, pin: &str) -> String {
    let command = advertised_commands(warning, pin)
        .into_iter()
        .find(|command| matches!(subcommand_of(command).as_str(), "restore" | "checkout"))
        .expect("the warning advertises a command for a HEAD still at the pin's parent");
    assert!(run_the_advertised(repo, &command).success(), "{command}");
    command
}

pub(super) fn follow_the_pick(repo: &Path, warning: &str, pin: &str) -> String {
    let commands = advertised_commands(warning, pin);
    let restore = commands
        .iter()
        .position(|command| matches!(subcommand_of(command).as_str(), "restore" | "checkout"))
        .expect("the warning advertises a restore");
    let command = commands
        .into_iter()
        .skip(restore + 1)
        .find(|command| !matches!(subcommand_of(command).as_str(), "update-ref" | "diff"))
        .expect("the warning advertises a command for a later HEAD");
    assert!(run_the_advertised(repo, &command).success(), "{command}");
    command
}

pub(super) fn recorded(repo: &Path, args: &[&str]) -> String {
    let mut full = vec!["--no-replace-objects", "-c", "core.useReplaceRefs=false"];
    full.extend_from_slice(args);
    git_in(repo, &full)
}

pub(super) fn differences_from_the_pin(repo: &Path, pin: &str) -> Vec<String> {
    let mut problems = Vec::new();
    let mut paths = std::collections::BTreeSet::new();
    for entry in recorded(repo, &["ls-tree", "-r", "-z", "--full-tree", pin])
        .split('\0')
        .filter(|entry| !entry.is_empty())
    {
        let (meta, path) = entry.split_once('\t').expect("a tree entry");
        let oid = meta.split_whitespace().nth(2).expect("an object id");
        paths.insert(path.to_owned());
        let bytes = recorded(repo, &["cat-file", "blob", oid]);
        match fs::read_to_string(repo.join(path)) {
            Ok(text) if text == bytes => {}
            Ok(text) => problems.push(format!("{path} holds {text:?}, the pin records {bytes:?}")),
            Err(error) => problems.push(format!("{path} is not in the checkout: {error}")),
        }
    }
    for path in recorded(repo, &["ls-files", "-z"])
        .split('\0')
        .filter(|path| !path.is_empty())
    {
        if !paths.contains(path) {
            problems.push(format!("{path} is in the index, not in the pin"));
        }
    }
    let index = recorded(repo, &["write-tree"]).trim().to_owned();
    if index != tree_of(repo, pin) {
        problems.push(format!("the index's tree is {index}, not the pin's"));
    }
    problems
}

pub(super) struct ShapedWorker {
    inner: FakeAdapter,
}

impl AgentAdapter for ShapedWorker {
    fn id(&self) -> &'static str {
        self.inner.id()
    }

    fn probe(&self, runner: &dyn crate::runner::Runner) -> Result<Caps, UpstrokeError> {
        self.inner.probe(runner)
    }

    fn build(&self, run: &TaskRun) -> Result<CommandSpec, UpstrokeError> {
        if run.profile.permissions != PermissionMode::ReadOnly {
            let write = |name: &str, text: &str| fs_write(run.workspace.join(name), text);
            write("tracked.txt", "paid edit\n").map_err(after_capture_failed)?;
            write("new.txt", "paid new file\n").map_err(after_capture_failed)?;
            fs_remove_file(run.workspace.join("deleted.txt")).map_err(after_capture_failed)?;
        }
        self.inner.build(run)
    }

    fn parse(&self, out: &ProcessOutput) -> Result<Outcome, UpstrokeError> {
        self.inner.parse(out)
    }

    fn materialize_permissions(
        &self,
        profile: &WorkerProfile,
        gate_cmds: &[String],
        dir: &Path,
        stem: &str,
    ) -> Result<Option<PathBuf>, UpstrokeError> {
        self.inner
            .materialize_permissions(profile, gate_cmds, dir, stem)
    }
}

pub(super) struct OneAdapter<A: AgentAdapter> {
    pub(super) adapter: A,
}

impl<A: AgentAdapter> AdapterSource for OneAdapter<A> {
    fn get(&self, id: &str) -> Option<&dyn AgentAdapter> {
        (id == self.adapter.id()).then_some(&self.adapter as &dyn AgentAdapter)
    }
}

pub(super) fn shaped_worker() -> OneAdapter<ShapedWorker> {
    OneAdapter {
        adapter: ShapedWorker {
            inner: FakeAdapter::new(vec![Effect::EditFile], vec![ReviewBehavior::Pass]),
        },
    }
}

pub(super) fn shaped_repo(tag: &str) -> (ScratchTree, PathBuf) {
    let (tree, repo) = temp_engine_repo(tag);
    git_in(&repo, &["config", "core.autocrlf", "false"]);
    fs_write(repo.join("tracked.txt"), "base\n").expect("a tracked file");
    fs_write(repo.join("deleted.txt"), "base\n").expect("a file the worker deletes");
    one_gated_task(&repo);
    (tree, repo)
}

#[test]
fn a_registry_refusal_after_capture_keeps_and_pins_the_captured_candidate_across_both_resumes() {
    let (_tree, repo) = temp_engine_repo("kept-static");
    one_gated_task(&repo);
    let run = run_with(
        &refusal_options(&repo, tear_after_capture),
        &fake(Effect::EditFile),
    );
    let refusal = registry_refusal_text(&run, "the run beside a tear that stays");
    let (_, parent, tree) = captured(&repo);
    let status = status_of(&repo);
    let kept = kept_pins(&repo);
    let [(pin, commit)] = kept.as_slice() else {
        panic!("one kept pin: {kept:?}");
    };
    assert!(
        refusal.contains(pin.as_str()) && refusal.contains("is kept in this checkout"),
        "the refusal names the pin: {refusal}"
    );
    assert!(
        status.contains("agent-output.txt"),
        "the checkout still holds the candidate: {status}"
    );
    assert_eq!(
        tree_of(&repo, commit),
        tree,
        "the pin holds the captured tree"
    );
    assert_eq!(
        git_in(&repo, &["rev-parse", &format!("{commit}^")]).trim(),
        parent,
        "on the captured parent"
    );

    let run_id = rundir::latest_run(&repo).expect("the run started");
    let while_torn = resume_the_run(&repo, &run_id, &fake(Effect::EditFile));
    registry_refusal_text(&while_torn, "the resume while the residue stays");
    assert_eq!(
        status_of(&repo),
        status,
        "the refused resume discards nothing"
    );
    assert_eq!(kept_pins(&repo), kept, "and moves no pin");

    repair_the_torn_registration(&repo);
    let report = resume_the_run(&repo, &run_id, &fake(Effect::EditFile))
        .expect("the resume after the repair");
    assert!(committed(&report, "t1"), "{report:?}");
    let warning = kept_pin_warning(&report).expect("the resume names the kept pin");
    assert!(warning.contains(pin.as_str()), "{warning}");
    assert_eq!(kept_pins(&repo), kept, "no resume removes a kept pin");
}

#[test]
fn a_kept_pin_holds_the_captured_tree_when_the_index_changed_after_capture() {
    let (_tree, repo) = temp_engine_repo("kept-index");
    git_in(&repo, &["config", "core.autocrlf", "false"]);
    one_gated_task(&repo);
    let run = run_with(
        &refusal_options(&repo, unstage_and_tear_after_capture),
        &fake(Effect::EditFile),
    );
    registry_refusal_text(&run, "the run beside a tear that stays");
    let (_, _, tree) = captured(&repo);
    let index = git_in(&repo, &["write-tree"]).trim().to_owned();
    assert_ne!(index, tree, "the index changed after the capture");
    let kept = kept_pins(&repo);
    let [(pin, commit)] = kept.as_slice() else {
        panic!("one kept pin: {kept:?}");
    };
    assert_eq!(
        tree_of(&repo, commit),
        tree,
        "the pin holds the captured candidate, never the index as it stands at the refusal"
    );
    let paid = fs::read_to_string(repo.join("agent-output.txt")).expect("the paid output");

    repair_the_torn_registration(&repo);
    let run_id = rundir::latest_run(&repo).expect("the run started");
    let report =
        resume_the_run(&repo, &run_id, &fake(Effect::NoEdit)).expect("the resume after the repair");
    assert!(
        !repo.join("agent-output.txt").exists(),
        "the resume discarded the checkout's copy"
    );
    let warning = kept_pin_warning(&report).expect("the resume names the kept pin");
    follow_the_restore(&repo, warning, pin);
    assert_eq!(
        fs::read_to_string(repo.join("agent-output.txt")).expect("the restored output"),
        paid,
        "following the warning brings the paid output back"
    );
}

#[test]
fn following_the_kept_pin_warning_at_its_parent_restores_deletions_too() {
    let (_tree, repo) = shaped_repo("kept-restore");
    let run = run_with(
        &refusal_options(&repo, tear_after_capture),
        &shaped_worker(),
    );
    registry_refusal_text(&run, "the shaped run beside a tear that stays");
    let kept = kept_pins(&repo);
    let [(pin, commit)] = kept.as_slice() else {
        panic!("one kept pin: {kept:?}");
    };
    let kept_change = git_in(
        &repo,
        &["diff", "--name-status", &format!("{commit}^"), commit],
    );
    assert!(kept_change.contains("D\tdeleted.txt"), "{kept_change}");

    repair_the_torn_registration(&repo);
    let run_id = rundir::latest_run(&repo).expect("the run started");
    let report =
        resume_the_run(&repo, &run_id, &fake(Effect::NoEdit)).expect("the resume after the repair");
    let warning = kept_pin_warning(&report).expect("the resume names the kept pin");
    let command = follow_the_restore(&repo, warning, pin);
    assert_eq!(
        differences_from_the_pin(&repo, pin),
        Vec::<String>::new(),
        "`{command}` restores the kept tree exactly"
    );
    assert!(
        !repo.join("deleted.txt").exists(),
        "the deletion is restored too"
    );
}

#[test]
fn following_the_kept_pin_warning_on_a_later_head_applies_exactly_the_kept_change() {
    let (_tree, repo) = shaped_repo("kept-later");
    let run = run_with(
        &refusal_options(&repo, tear_after_capture),
        &shaped_worker(),
    );
    registry_refusal_text(&run, "the shaped run beside a tear that stays");
    let kept = kept_pins(&repo);
    let [(pin, commit)] = kept.as_slice() else {
        panic!("one kept pin: {kept:?}");
    };

    repair_the_torn_registration(&repo);
    let run_id = rundir::latest_run(&repo).expect("the run started");
    let report = resume_the_run(&repo, &run_id, &fake(Effect::EditFile))
        .expect("the resume after the repair");
    assert!(committed(&report, "t1"), "{report:?}");
    assert_ne!(
        git_in(&repo, &["rev-parse", "HEAD"]).trim(),
        git_in(&repo, &["rev-parse", &format!("{commit}^")]).trim(),
        "HEAD advanced past the pin's parent"
    );
    let warning = kept_pin_warning(&report).expect("the resume names the kept pin");
    let command = follow_the_pick(&repo, warning, pin);
    let mut staged: Vec<String> = git_in(&repo, &["diff", "--cached", "--name-status", "HEAD"])
        .lines()
        .map(str::to_owned)
        .collect();
    staged.sort_unstable();
    assert_eq!(
        staged,
        ["A\tnew.txt", "D\tdeleted.txt", "M\ttracked.txt"],
        "`{command}` stages exactly the kept change"
    );
}

pub(super) fn a_torn_topology_slot(
    repo: &Path,
) -> (crate::workspace_manager::WorkspaceManager, PathBuf) {
    use crate::workspace_manager::{NoHooks, Slot, WorkspaceManager};
    let private = repo.with_file_name("topo");
    fs_create_dir_all(&private).expect("the topology run's private root");
    let manager = WorkspaceManager::derive(
        repo,
        &private,
        crate::workspace_manager::fixture::RUN_ID,
        "inc-1",
    )
    .expect("a topology manager of the same repository");
    manager
        .create_execution_root(&mut NoHooks)
        .expect("its execution root");
    let slot = Slot::Task {
        key: "alpha".to_owned(),
        generation: 1,
    };
    manager
        .write_intent(&mut NoHooks, &slot)
        .expect("its intent");
    let head = git_in(repo, &["rev-parse", "HEAD"]).trim().to_owned();
    let path = manager
        .add_worktree(&mut NoHooks, &slot, &head)
        .expect("a topology slot");
    let admin = crate::workspace_manager::fixture::tear_registration(&manager, &path);
    (manager, admin)
}

pub(super) fn finish_the_topology_registration(admin: &Path) {
    fs_write(admin.join("commondir"), "../..\n").expect("its writer writes commondir");
    fs_remove_file(admin.join("locked")).expect("and unlocks");
}

#[test]
fn a_topology_slots_torn_registration_refuses_a_legacy_snapshot_and_keeps_its_output() {
    let (_tree, repo) = temp_engine_repo("kept-topo");
    one_gated_task(&repo);
    let (_manager, admin) = a_torn_topology_slot(&repo);
    let run = run_with(
        &refusal_options(&repo, record_the_capture),
        &fake(Effect::EditFile),
    );
    registry_refusal_text(&run, "the run beside a topology writer's residue");
    let (_, _, tree) = captured(&repo);
    assert!(status_of(&repo).contains("agent-output.txt"));
    let kept = kept_pins(&repo);
    let [(pin, commit)] = kept.as_slice() else {
        panic!("one kept pin: {kept:?}");
    };
    assert_eq!(
        tree_of(&repo, commit),
        tree,
        "the pin holds the captured tree"
    );

    finish_the_topology_registration(&admin);
    let run_id = rundir::latest_run(&repo).expect("the run started");
    let report = resume_the_run(&repo, &run_id, &fake(Effect::EditFile))
        .expect("the resume after the topology writer finished");
    assert!(committed(&report, "t1"), "{report:?}");
    let warning = kept_pin_warning(&report).expect("the resume names the kept pin");
    assert!(warning.contains(pin.as_str()), "{warning}");
    assert_eq!(kept_pins(&repo), kept, "no resume removes a kept pin");
}

#[test]
fn an_attempt_error_that_is_not_a_registry_refusal_keeps_the_output_pinned() {
    let (_tree, repo) = temp_engine_repo("kept-not-reg");
    one_gated_task(&repo);
    let run = run_with(
        &refusal_options(&repo, fail_after_capture),
        &fake(Effect::EditFile),
    );
    let Err(UpstrokeError::WithWarnings(warned)) = &run else {
        panic!("the attempt's own error, with the kept note beside it: {run:?}");
    };
    assert!(
        matches!(warned.error.as_ref(), UpstrokeError::Git { message } if message.contains("not the registry's")),
        "the error is the attempt's own, not a registry refusal: {run:?}"
    );
    assert!(
        warned
            .warnings
            .iter()
            .any(|warning| warning.contains("is kept in this checkout and pinned at")),
        "{run:?}"
    );
    assert!(
        status_of(&repo).contains("agent-output.txt"),
        "nothing discarded the attempt's output"
    );
    let kept = kept_pins(&repo);
    let [(_, commit)] = kept.as_slice() else {
        panic!("one kept pin: {kept:?}");
    };
    assert!(
        git_in(&repo, &["ls-tree", "-r", "--name-only", commit]).contains("agent-output.txt"),
        "the pin holds the output"
    );
}

#[test]
fn a_snapshot_failure_that_is_not_the_registrys_keeps_the_output_pinned() {
    let (_tree, repo) = temp_engine_repo("kept-store");
    one_gated_task(&repo);
    let run = run_with(
        &refusal_options(&repo, block_the_snapshot_store_after_capture),
        &fake(Effect::EditFile),
    );
    assert!(
        run.is_err() && !matches!(&run, Err(UpstrokeError::RegistryRefused { .. })),
        "a snapshot store that cannot be made is not the registry's refusal: {run:?}"
    );
    assert!(
        status_of(&repo).contains("agent-output.txt"),
        "nothing discarded the attempt's output"
    );
    assert_eq!(kept_pins(&repo).len(), 1, "the output is pinned");
}

#[test]
fn a_kept_pin_that_cannot_be_written_is_reported_and_nothing_is_discarded() {
    let (_tree, repo) = temp_engine_repo("kept-unpinned");
    one_gated_task(&repo);
    let run = run_with(
        &refusal_options(&repo, block_the_kept_pin_and_tear_after_capture),
        &fake(Effect::EditFile),
    );
    let refusal = registry_refusal_text(&run, "the run whose kept pin's name a ref blocks");
    assert!(
        refusal.contains("is kept in this checkout, and pinning it at")
            && refusal.contains("failed"),
        "the refusal says the pin failed: {refusal}"
    );
    assert!(
        status_of(&repo).contains("agent-output.txt"),
        "nothing is discarded"
    );
    assert_eq!(kept_pins(&repo), Vec::<(String, String)>::new());
}

#[test]
fn a_review_snapshot_refused_after_capture_keeps_and_pins_the_candidate() {
    let (_tree, repo) = temp_engine_repo("kept-review");
    seed(
        &repo,
        "## Implement the widget\n<!-- upstroke: id=t1 depends= -->\n",
        Some("[interaction]\nmode = \"never\"\n"),
    );
    let run = run_with(
        &refusal_options(&repo, tear_after_capture),
        &fake(Effect::EditFile),
    );
    let refusal = registry_refusal_text(&run, "the review snapshot beside a tear that stays");
    let (_, _, tree) = captured(&repo);
    assert!(status_of(&repo).contains("agent-output.txt"));
    let kept = kept_pins(&repo);
    let [(pin, commit)] = kept.as_slice() else {
        panic!("one kept pin: {kept:?}");
    };
    assert!(refusal.contains(pin.as_str()), "{refusal}");
    assert_eq!(
        tree_of(&repo, commit),
        tree,
        "the pin holds the captured tree"
    );
}

pub(super) fn canonical_common_git_dir_of(repo: &Path) -> PathBuf {
    let common = git_in(
        repo,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    );
    fs::canonicalize(common.trim()).expect("the canonical common git dir")
}

pub(super) struct OnceContended {
    done: std::sync::Arc<std::sync::atomic::AtomicBool>,
    writer: std::thread::JoinHandle<Option<usize>>,
}

impl OnceContended {
    fn spawn(repo: &Path, finish: impl FnOnce() + Send + 'static) -> Self {
        let common = canonical_common_git_dir_of(repo);
        let before = crate::workspace_manager::contended_attempts(&common);
        let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stop = std::sync::Arc::clone(&done);
        let writer = std::thread::spawn(move || {
            let watchdog = std::time::Instant::now() + Duration::from_secs(60);
            while std::time::Instant::now() < watchdog
                && !stop.load(std::sync::atomic::Ordering::SeqCst)
            {
                let now = crate::workspace_manager::contended_attempts(&common);
                if now > before {
                    finish();
                    return Some(now - before);
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            None
        });
        Self { done, writer }
    }

    fn join(self) -> Option<usize> {
        self.done.store(true, std::sync::atomic::Ordering::SeqCst);
        self.writer.join().expect("the writer thread")
    }
}

#[test]
fn a_legacy_run_completes_past_a_tear_its_writer_finishes() {
    let (_tree, repo) = temp_engine_repo("tear-legacy");
    one_gated_task(&repo);
    let writer = OnceContended::spawn(&repo, {
        let repo = repo.clone();
        move || repair_the_torn_registration(&repo)
    });
    let run = run_with(
        &refusal_options(&repo, tear_after_capture),
        &fake(Effect::EditFile),
    );
    let contended = writer.join();
    let report = run.expect("the run is attempted past a tear its writer finished");
    assert!(committed(&report, "t1"), "{report:?}");
    assert!(
        contended.is_some(),
        "the snapshot add failed on the tear at least once"
    );
    assert_eq!(
        kept_pins(&repo),
        Vec::<(String, String)>::new(),
        "nothing is kept"
    );
    assert_eq!(status_of(&repo), "", "and nothing is left behind");
}

#[test]
fn a_legacy_run_completes_past_a_topology_slot_its_writer_finishes() {
    let (_tree, repo) = temp_engine_repo("tear-topo");
    one_gated_task(&repo);
    let (_manager, admin) = a_torn_topology_slot(&repo);
    let writer = OnceContended::spawn(&repo, move || finish_the_topology_registration(&admin));
    let run = run_with(
        &refusal_options(&repo, record_the_capture),
        &fake(Effect::EditFile),
    );
    let contended = writer.join();
    let report = run.expect("the run is attempted past the topology writer");
    assert!(committed(&report, "t1"), "{report:?}");
    assert!(
        contended.is_some(),
        "the snapshot add failed on the topology slot's registration at least once"
    );
    assert_eq!(
        kept_pins(&repo),
        Vec::<(String, String)>::new(),
        "nothing is kept"
    );
}

pub(super) fn restore_at_the_parent_under(
    tag: &str,
    after_capture: super::options::AfterCandidateCapture,
) {
    let (_tree, repo) = shaped_repo(tag);
    let run = run_with(&refusal_options(&repo, after_capture), &shaped_worker());
    registry_refusal_text(&run, tag);
    let (_, _, tree) = captured(&repo);
    let kept = kept_pins(&repo);
    let [(pin, _)] = kept.as_slice() else {
        panic!("{tag}: one kept pin: {kept:?}");
    };
    assert_eq!(
        tree_of(&repo, pin),
        tree,
        "{tag}: the pin holds the captured tree"
    );

    repair_the_torn_registration(&repo);
    let run_id = rundir::latest_run(&repo).expect("the run started");
    let report =
        resume_the_run(&repo, &run_id, &fake(Effect::NoEdit)).expect("the resume after the repair");
    assert!(
        !repo.join("new.txt").exists(),
        "{tag}: the resume discarded the checkout's copy"
    );
    let warning = kept_pin_warning(&report).expect("the resume names the kept pin");
    let command = follow_the_restore(&repo, warning, pin);
    assert_eq!(
        differences_from_the_pin(&repo, pin),
        Vec::<String>::new(),
        "{tag}: `{command}` restores the pin as the repository records it"
    );
}

#[test]
fn the_kept_pin_restore_writes_the_recorded_blob_under_a_blob_replacement() {
    restore_at_the_parent_under("kept-blob", replace_the_new_blob_and_tear_after_capture);
}

#[test]
fn the_kept_pin_restore_writes_the_recorded_tree_under_a_tree_replacement() {
    restore_at_the_parent_under(
        "kept-tree",
        replace_the_captured_tree_and_tear_after_capture,
    );
}

pub(super) fn pick_on_a_later_head_under(
    tag: &str,
    after_capture: super::options::AfterCandidateCapture,
    graft: bool,
) {
    let (_tree, repo) = shaped_repo(tag);
    let run = run_with(&refusal_options(&repo, after_capture), &shaped_worker());
    registry_refusal_text(&run, tag);
    let kept = kept_pins(&repo);
    let [(pin, commit)] = kept.as_slice() else {
        panic!("{tag}: one kept pin: {kept:?}");
    };

    repair_the_torn_registration(&repo);
    let run_id = rundir::latest_run(&repo).expect("the run started");
    let report = resume_the_run(&repo, &run_id, &fake(Effect::EditFile))
        .expect("the resume after the repair");
    assert!(committed(&report, "t1"), "{tag}: {report:?}");
    if graft {
        let root = git_in(&repo, &["rev-list", "--max-parents=0", "HEAD"])
            .trim()
            .to_owned();
        git_in(&repo, &["replace", "--graft", commit, &root]);
    }
    let warning = kept_pin_warning(&report).expect("the resume names the kept pin");
    let command = follow_the_pick(&repo, warning, pin);
    let mut staged: Vec<String> = recorded(&repo, &["diff", "--cached", "--name-status", "HEAD"])
        .lines()
        .map(str::to_owned)
        .collect();
    staged.sort_unstable();
    assert_eq!(
        staged,
        ["A\tnew.txt", "D\tdeleted.txt", "M\ttracked.txt"],
        "{tag}: `{command}` stages exactly the kept change"
    );
    for path in ["tracked.txt", "new.txt"] {
        assert_eq!(
            fs::read_to_string(repo.join(path)).expect("a picked file"),
            recorded(&repo, &["cat-file", "blob", &format!("{commit}:{path}")]),
            "{tag}: {path} holds what the pin records"
        );
    }
    assert!(
        !repo.join("deleted.txt").exists(),
        "{tag}: the deletion applies"
    );
    assert_eq!(
        fs::read_to_string(repo.join("agent-output.txt")).expect("the later commit's file"),
        recorded(&repo, &["cat-file", "blob", "HEAD:agent-output.txt"]),
        "{tag}: the later commit's file stays"
    );
}

#[test]
fn the_kept_pin_pick_applies_the_recorded_change_under_a_tree_replacement() {
    pick_on_a_later_head_under(
        "pick-tree",
        replace_the_captured_tree_and_tear_after_capture,
        false,
    );
}

#[test]
fn the_kept_pin_pick_takes_the_recorded_parent_under_a_graft() {
    pick_on_a_later_head_under("pick-graft", tear_after_capture, true);
}

pub(super) struct TearingWorker {
    inner: FakeAdapter,
}

impl AgentAdapter for TearingWorker {
    fn id(&self) -> &'static str {
        self.inner.id()
    }

    fn probe(&self, runner: &dyn crate::runner::Runner) -> Result<Caps, UpstrokeError> {
        self.inner.probe(runner)
    }

    fn build(&self, run: &TaskRun) -> Result<CommandSpec, UpstrokeError> {
        if run.profile.permissions != PermissionMode::ReadOnly {
            plant_a_torn_registration_in(&run.workspace).map_err(after_capture_failed)?;
        }
        self.inner.build(run)
    }

    fn parse(&self, out: &ProcessOutput) -> Result<Outcome, UpstrokeError> {
        self.inner.parse(out)
    }

    fn materialize_permissions(
        &self,
        profile: &WorkerProfile,
        gate_cmds: &[String],
        dir: &Path,
        stem: &str,
    ) -> Result<Option<PathBuf>, UpstrokeError> {
        self.inner
            .materialize_permissions(profile, gate_cmds, dir, stem)
    }
}

#[test]
fn every_kept_pin_is_named_after_a_second_refusal_on_the_next_resume() {
    let (_tree, repo) = temp_engine_repo("kept-twice");
    one_gated_task(&repo);
    let first = run_with(
        &refusal_options(&repo, tear_after_capture),
        &fake(Effect::EditFile),
    );
    registry_refusal_text(&first, "the first refusal");
    assert_eq!(kept_pins(&repo).len(), 1);

    repair_the_torn_registration(&repo);
    let run_id = rundir::latest_run(&repo).expect("the run started");
    let tearing = OneAdapter {
        adapter: TearingWorker {
            inner: FakeAdapter::new(vec![Effect::EditFile], vec![ReviewBehavior::Pass]),
        },
    };
    let second = resume_the_run(&repo, &run_id, &tearing);
    registry_refusal_text(&second, "the resumed attempt's own refusal");
    let both = kept_pins(&repo);
    assert_eq!(
        both.len(),
        2,
        "each refused attempt keeps its own pin: {both:?}"
    );

    repair_the_torn_registration(&repo);
    let report = resume_the_run(&repo, &run_id, &fake(Effect::EditFile))
        .expect("the resume after the second repair");
    assert!(committed(&report, "t1"), "{report:?}");
    let warning = kept_pin_warning(&report).expect("the resume names the kept pins");
    for (pin, _) in &both {
        assert!(
            warning.contains(pin.as_str()),
            "every surviving pin is named; {pin} is not: {warning}"
        );
    }
    assert_eq!(kept_pins(&repo), both, "no resume removes a kept pin");
}

pub(super) fn named_after_a_failed_resume(tag: &str, retire: bool) {
    let (_tree, repo) = temp_engine_repo(tag);
    one_gated_task(&repo);
    let run = run_with(
        &refusal_options(&repo, tear_after_capture),
        &fake(Effect::EditFile),
    );
    registry_refusal_text(&run, tag);
    let kept = kept_pins(&repo);
    let [(pin, _)] = kept.as_slice() else {
        panic!("{tag}: one kept pin: {kept:?}");
    };

    repair_the_torn_registration(&repo);
    let run_id = rundir::latest_run(&repo).expect("the run started");
    let failed = resume_the_run(&repo, &run_id, &fake(Effect::SpawnError));
    assert!(
        failed.is_err(),
        "{tag}: the resume fails after settling the interrupted attempt"
    );
    let mut warnings = Vec::new();
    let events = events::read_all(
        &rundir::public_dir(&repo, &run_id).join("events.jsonl"),
        &mut warnings,
    )
    .expect("the run's log");
    let mut state = RunState::new(vec!["t1".to_owned()]);
    for event in &events {
        state.apply(event);
    }
    assert!(
        state
            .interrupted_attempts()
            .iter()
            .all(|interrupted| interrupted.flight.attempt != 1),
        "{tag}: attempt 1 is no longer in flight after the failed resume"
    );
    if retire {
        git_in(&repo, &["update-ref", "-d", pin]);
    }

    let report = resume_the_run(&repo, &run_id, &fake(Effect::EditFile))
        .expect("the resume after the failed one");
    let named = report
        .warnings
        .iter()
        .any(|warning| warning.contains(pin.as_str()));
    if retire {
        assert_eq!(kept_pins(&repo), Vec::<(String, String)>::new());
        assert!(
            !named,
            "{tag}: a removed pin is named no more: {:?}",
            report.warnings
        );
    } else {
        assert_eq!(
            kept_pins(&repo),
            kept,
            "{tag}: the pin survives both resumes"
        );
        assert!(
            named,
            "{tag}: the pin is named again: {:?}",
            report.warnings
        );
    }
}

#[test]
fn a_kept_pin_is_named_after_a_resume_that_failed() {
    named_after_a_failed_resume("kept-failed", false);
}

#[test]
fn a_removed_kept_pin_is_named_no_more() {
    named_after_a_failed_resume("kept-retired", true);
}

pub(super) const ENGINE_CALL_BOUND: Duration = Duration::from_secs(300);

pub(super) fn bounded<T: Send + 'static>(
    what: &str,
    call: impl FnOnce() -> T + Send + 'static,
) -> T {
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = sender.send(call());
    });
    match receiver.recv_timeout(ENGINE_CALL_BOUND) {
        Ok(value) => value,
        Err(error) => panic!("{what}: no answer within {ENGINE_CALL_BOUND:?} ({error})"),
    }
}

pub(super) fn bounded_run(
    what: &str,
    repo: &Path,
    after_capture: Option<super::options::AfterCandidateCapture>,
    adapters: impl AdapterSource + Send + 'static,
) -> Result<RunReport, UpstrokeError> {
    let mut opts = options(repo);
    opts.config_path = Some(repo.join("upstroke.toml"));
    opts.after_candidate_capture = after_capture;
    bounded(what, move || run_with(&opts, &adapters))
}

pub(super) fn bounded_resume(
    what: &str,
    repo: &Path,
    adapters: impl AdapterSource + Send + 'static,
) -> Result<RunReport, UpstrokeError> {
    let repo = repo.to_path_buf();
    let run_id = rundir::latest_run(&repo).expect("a run to resume");
    bounded(what, move || resume_the_run(&repo, &run_id, &adapters))
}

pub(super) fn bounded_child(
    what: &str,
    mut command: TestCommand,
    log: &Path,
) -> (std::process::ExitStatus, String) {
    let out = fs_create_file(log).expect("the child's log");
    let err = out.try_clone().expect("the child's log, for its stderr");
    let mut child = command
        .stdout(out)
        .stderr(err)
        .spawn()
        .expect("spawn the child");
    let deadline = std::time::Instant::now() + ENGINE_CALL_BOUND;
    loop {
        if let Some(status) = child.try_wait().expect("poll the child") {
            return (status, fs::read_to_string(log).unwrap_or_default());
        }
        if std::time::Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!(
                "{what}: the child did not end within {ENGINE_CALL_BOUND:?}: {}",
                fs::read_to_string(log).unwrap_or_default()
            );
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

pub(super) fn this_test_binary(fixture: &str) -> TestCommand {
    let mut command = TestCommand::new(std::env::current_exe().expect("this test binary"));
    command.args([
        "--exact",
        &format!("engine::tests::kept_pin_capture::{fixture}"),
        "--ignored",
        "--test-threads",
        "1",
    ]);
    command
}

pub(super) fn kept_pin_of(repo: &Path, attempt: u32) -> String {
    let run_id = rundir::latest_run(repo).expect("a run started");
    format!(
        "{}{}",
        super::coordinator::prepared_pin_ref(&run_id, 0, attempt),
        crate::workspace::KEPT_PIN_SUFFIX
    )
}

pub(super) fn pin_target(repo: &Path, pin: &str) -> Option<String> {
    let out = TestCommand::new("git")
        .arg("-C")
        .arg(repo)
        .args(["rev-parse", "--verify", "--quiet", pin])
        .output()
        .expect("run git");
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

pub(super) fn blob_at(repo: &Path, revision: &str, path: &str) -> Option<Vec<u8>> {
    let out = TestCommand::new("git")
        .arg("-C")
        .arg(repo)
        .args(["--no-replace-objects", "cat-file", "blob"])
        .arg(format!("{revision}:{path}"))
        .output()
        .expect("run git");
    out.status.success().then_some(out.stdout)
}

pub(super) fn kept_copies(repo: &Path) -> Vec<PathBuf> {
    let run_id = rundir::latest_run(repo).expect("a run started");
    let mut copies: Vec<PathBuf> = fs::read_dir(paths_of(repo, &run_id).public)
        .map(|entries| {
            entries
                .flatten()
                .map(|entry| entry.path())
                .filter(|path| {
                    path.file_name()
                        .and_then(|name| name.to_str())
                        .is_some_and(|name| name.starts_with("kept-") && name.ends_with(".bundle"))
                })
                .collect()
        })
        .unwrap_or_default();
    copies.sort();
    copies
}

pub(super) fn restore_the_pin_from(repo: &Path, copy: &Path, pin: &str) {
    let out = TestCommand::new("git")
        .arg("-C")
        .arg(repo)
        .arg("fetch")
        .arg(copy)
        .arg(format!("{pin}:{pin}"))
        .output()
        .expect("run git fetch");
    assert!(
        out.status.success(),
        "git fetch {} {pin}:{pin}: {}",
        copy.display(),
        String::from_utf8_lossy(&out.stderr)
    );
}

pub(super) fn forget_every_unreferenced_object(repo: &Path) {
    git_in(repo, &["reflog", "expire", "--expire=now", "--all"]);
    git_in(repo, &["gc", "-q", "--prune=now"]);
}

pub(super) fn warning_with<'a>(report: &'a RunReport, needle: &str) -> Option<&'a String> {
    report
        .warnings
        .iter()
        .find(|warning| warning.contains(needle))
}

pub(super) fn resume_refusal(result: &Result<RunReport, UpstrokeError>, what: &str) -> String {
    match result {
        Err(UpstrokeError::Resume { message, .. }) => message.clone(),
        Err(other) => panic!("{what}: a resume refusal, never {other:?}"),
        Ok(report) => panic!("{what}: a resume refusal, not {report:?}"),
    }
}

pub(super) fn file_bytes(repo: &Path, path: &str) -> Option<Vec<u8>> {
    fs::read(repo.join(path)).ok()
}

pub(super) fn rd1_repo(tag: &str) -> (ScratchTree, PathBuf) {
    let (tree, repo) = temp_engine_repo(tag);
    git_in(&repo, &["config", "core.autocrlf", "false"]);
    for (name, content) in [
        ("tracked.txt", "base\n"),
        ("deleted.txt", "to be deleted\n"),
        (".gitignore", "ignored.flag\n"),
        ("sub/t.txt", "sub base\n"),
    ] {
        let path = repo.join(name);
        if let Some(parent) = path.parent() {
            fs_create_dir_all(parent).expect("a parent");
        }
        fs_write(path, content).expect("a tracked file");
    }
    one_gated_task(&repo);
    (tree, repo)
}

pub(super) type Shape = fn(&Path) -> std::io::Result<()>;

pub(super) struct ShapingWorker {
    pub(super) inner: FakeAdapter,
    pub(super) shape: Shape,
    pub(super) then_exit: bool,
}

impl AgentAdapter for ShapingWorker {
    fn id(&self) -> &'static str {
        self.inner.id()
    }

    fn probe(&self, runner: &dyn crate::runner::Runner) -> Result<Caps, UpstrokeError> {
        self.inner.probe(runner)
    }

    fn build(&self, run: &TaskRun) -> Result<CommandSpec, UpstrokeError> {
        if run.profile.permissions != PermissionMode::ReadOnly {
            (self.shape)(&run.workspace).map_err(after_capture_failed)?;
            if self.then_exit {
                std::process::exit(CRASH_EXIT_CODE);
            }
        }
        self.inner.build(run)
    }

    fn parse(&self, out: &ProcessOutput) -> Result<Outcome, UpstrokeError> {
        self.inner.parse(out)
    }

    fn materialize_permissions(
        &self,
        profile: &WorkerProfile,
        gate_cmds: &[String],
        dir: &Path,
        stem: &str,
    ) -> Result<Option<PathBuf>, UpstrokeError> {
        self.inner
            .materialize_permissions(profile, gate_cmds, dir, stem)
    }
}

pub(super) fn shaping(shape: Shape) -> OneAdapter<ShapingWorker> {
    OneAdapter {
        adapter: ShapingWorker {
            inner: FakeAdapter::new(vec![Effect::NoEdit], vec![ReviewBehavior::Pass]),
            shape,
            then_exit: false,
        },
    }
}

pub(super) fn write_into(root: &Path, name: &str, content: &[u8]) -> std::io::Result<()> {
    let path = root.join(name);
    if let Some(parent) = path.parent() {
        fs_create_dir_all(parent)?;
    }
    fs_write(path, content)
}

pub(super) fn git_from_a_shape(root: &Path, args: &[&str]) -> std::io::Result<String> {
    let out = TestCommand::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .output()?;
    if !out.status.success() {
        return Err(std::io::Error::other(format!(
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        )));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

pub(super) fn paid_output(root: &Path) -> std::io::Result<()> {
    write_into(root, "agent-output.txt", b"paid output\n")
}

pub(super) fn paid_output_in_a_new_directory(root: &Path) -> std::io::Result<()> {
    write_into(root, "agent-output.txt", b"paid output\n")?;
    write_into(root, "newdir/inner.txt", b"paid, in a new directory\n")
}

pub(super) fn paid_edit_to_a_tracked_file(root: &Path) -> std::io::Result<()> {
    write_into(root, "agent-output.txt", b"paid output\n")?;
    write_into(root, "sub/t.txt", b"paid edit\n")
}

#[cfg(target_os = "linux")]
pub(super) fn non_utf8_shape() -> Option<(&'static str, Shape)> {
    Some(("x17", a_name_that_is_not_utf8 as Shape))
}

#[cfg(not(target_os = "linux"))]
pub(super) fn non_utf8_shape() -> Option<(&'static str, Shape)> {
    None
}

pub(super) fn shape_named(name: &str) -> Option<Shape> {
    let shapes: [(&str, Shape); 13] = [
        ("paid-output", paid_output),
        ("x4", every_kind_of_change),
        ("rd1-4-v1", ignore_rule_of_a_new_directory),
        ("rd1-4-v3", tracked_ignore_rule_edited),
        ("rd1-5", interrupted_text_write),
        ("x10", nested_repository_and_unreadable_file),
        ("x18", output_and_a_per_worktree_ignored_file),
        ("x20", nested_repository_with_a_commit),
        ("rd2-2", ignored_directory_where_head_has_a_file),
        ("rd2-2r", ignored_file_where_head_has_a_directory),
        ("rd2-2u", ignored_directory_with_an_unreadable_file),
        ("rd2-2n", ignored_directory_with_a_nested_repository),
        ("rd2-2b", tracked_edit_and_an_ignored_deletion),
    ];
    shapes
        .into_iter()
        .chain([("crlf", crlf_output as Shape)])
        .chain(non_utf8_shape())
        .find(|(known, _)| *known == name)
        .map(|(_, shape)| shape)
}

pub(super) fn die_inside_an_attempt(repo: &Path, shape: &str) {
    let mut command = this_test_binary("kept_shape_child_dies_inside_an_attempt");
    command
        .env("UPSTROKE_KEPT_CHILD_REPO", repo)
        .env("UPSTROKE_KEPT_CHILD_SHAPE", shape);
    let (status, log) = bounded_child(
        "the run that dies inside its attempt",
        command,
        &repo.with_file_name("dies-inside.log"),
    );
    assert_eq!(
        status.code(),
        Some(CRASH_EXIT_CODE),
        "the child dies inside the attempt, after its worker wrote: {log}"
    );
}

#[test]
#[ignore = "spawned by the R-D1 tests that kill a run inside its attempt"]
fn kept_shape_child_dies_inside_an_attempt() {
    let (Ok(repo), Ok(shape)) = (
        std::env::var("UPSTROKE_KEPT_CHILD_REPO"),
        std::env::var("UPSTROKE_KEPT_CHILD_SHAPE"),
    ) else {
        return;
    };
    let repo = PathBuf::from(repo);
    let mut opts = options(&repo);
    opts.config_path = Some(repo.join("upstroke.toml"));
    let source = OneAdapter {
        adapter: ShapingWorker {
            inner: FakeAdapter::new(vec![Effect::NoEdit], vec![ReviewBehavior::Pass]),
            shape: shape_named(&shape).expect("a shape the parent names"),
            then_exit: true,
        },
    };
    let _ = run_with(&opts, &source);
    std::process::exit(0);
}

pub(super) fn resume_and_die_inside_the_attempt(repo: &Path) {
    let mut command = this_test_binary("kept_resume_child_dies_inside_the_attempt");
    command.env("UPSTROKE_KEPT_RESUME_REPO", repo);
    let (status, log) = bounded_child(
        "the resume that dies inside its attempt",
        command,
        &repo.with_file_name("resume-dies.log"),
    );
    assert_eq!(
        status.code(),
        Some(CRASH_EXIT_CODE),
        "the resume reached its attempt, past the guarded discard: {log}"
    );
}

#[test]
#[ignore = "spawned by the R-D1 tests that run two resumes"]
fn kept_resume_child_dies_inside_the_attempt() {
    let Ok(repo) = std::env::var("UPSTROKE_KEPT_RESUME_REPO") else {
        return;
    };
    let repo = PathBuf::from(repo);
    let run_id = rundir::latest_run(&repo).expect("a run to resume");
    let source = source(vec![Effect::Exit], vec![ReviewBehavior::Pass]);
    let _ = resume_the_run(&repo, &run_id, &source);
    std::process::exit(0);
}

pub(super) struct ChildEngine {
    pub(super) report: PathBuf,
    pub(super) log: PathBuf,
}

pub(super) fn child_engine(repo: &Path, label: &str) -> ChildEngine {
    ChildEngine {
        report: repo.with_file_name(format!("{label}.report")),
        log: repo.with_file_name(format!("{label}.log")),
    }
}

impl ChildEngine {
    pub(super) fn run(
        &self,
        what: &str,
        repo: &Path,
        fixture: &str,
        env: &[(&str, &std::ffi::OsStr)],
    ) -> String {
        let _ = fs_remove_file(&self.report);
        let mut command = this_test_binary(fixture);
        command
            .env("UPSTROKE_KEPT_ENGINE_REPO", repo)
            .env("UPSTROKE_KEPT_ENGINE_REPORT", &self.report);
        for (name, value) in env {
            command.env(name, value);
        }
        let (status, log) = bounded_child(what, command, &self.log);
        assert!(
            status.success(),
            "{what}: the child ended {status:?}: {log}"
        );
        fs::read_to_string(&self.report).unwrap_or_else(|_| panic!("{what}: no report: {log}"))
    }
}

pub(super) fn report_of(result: &Result<RunReport, UpstrokeError>) -> String {
    match result {
        Ok(report) => format!("ok\n{}", report.warnings.join("\n")),
        Err(error) => format!("err\n{error}\n{error:?}"),
    }
}

#[test]
#[ignore = "spawned by the R-D1 tests that resume in a child"]
fn kept_engine_child_resumes() {
    let (Ok(repo), Ok(report)) = (
        std::env::var("UPSTROKE_KEPT_ENGINE_REPO"),
        std::env::var("UPSTROKE_KEPT_ENGINE_REPORT"),
    ) else {
        return;
    };
    let repo = PathBuf::from(repo);
    let run_id = rundir::latest_run(&repo).expect("a run to resume");
    let resumed = resume_the_run(&repo, &run_id, &fake(Effect::EditFile));
    fs_write(report, report_of(&resumed)).expect("the child's report");
}

#[test]
#[ignore = "spawned by the R-D1 tests that run in a child"]
fn kept_engine_child_runs_and_fails_after_capture() {
    let (Ok(repo), Ok(report)) = (
        std::env::var("UPSTROKE_KEPT_ENGINE_REPO"),
        std::env::var("UPSTROKE_KEPT_ENGINE_REPORT"),
    ) else {
        return;
    };
    let repo = PathBuf::from(repo);
    let mut opts = options(&repo);
    opts.config_path = Some(repo.join("upstroke.toml"));
    opts.after_candidate_capture = Some(fail_after_capture);
    let ran = run_with(&opts, &fake(Effect::EditFile));
    fs_write(report, report_of(&ran)).expect("the child's report");
}

#[test]
#[ignore = "spawned by the R-D1 tests that run in a child"]
fn kept_engine_child_runs() {
    let (Ok(repo), Ok(report)) = (
        std::env::var("UPSTROKE_KEPT_ENGINE_REPO"),
        std::env::var("UPSTROKE_KEPT_ENGINE_REPORT"),
    ) else {
        return;
    };
    let repo = PathBuf::from(repo);
    let mut opts = options(&repo);
    opts.config_path = Some(repo.join("upstroke.toml"));
    let ran = run_with(&opts, &fake(Effect::EditFile));
    fs_write(report, report_of(&ran)).expect("the child's report");
}

#[test]
#[ignore = "spawned by the R-D1 tests that run in a child"]
fn kept_engine_child_runs_and_tears_after_capture() {
    let (Ok(repo), Ok(report)) = (
        std::env::var("UPSTROKE_KEPT_ENGINE_REPO"),
        std::env::var("UPSTROKE_KEPT_ENGINE_REPORT"),
    ) else {
        return;
    };
    let repo = PathBuf::from(repo);
    let mut opts = options(&repo);
    opts.config_path = Some(repo.join("upstroke.toml"));
    opts.after_candidate_capture = Some(tear_after_capture);
    let ran = run_with(&opts, &fake(Effect::EditFile));
    fs_write(report, report_of(&ran)).expect("the child's report");
}

#[cfg(unix)]
pub(super) struct GitShim {
    pub(super) dir: PathBuf,
    pub(super) log: PathBuf,
}

#[cfg(unix)]
pub(super) struct ShimRule<'a> {
    pub(super) subcommand: &'a str,
    pub(super) holding: &'a str,
    pub(super) after: bool,
    pub(super) action: String,
}

#[cfg(unix)]
pub(super) fn real_git() -> String {
    String::from_utf8(
        TestCommand::new("sh")
            .args(["-c", "command -v git"])
            .output()
            .expect("find git")
            .stdout,
    )
    .expect("a UTF-8 path to git")
    .trim()
    .to_owned()
}

#[cfg(unix)]
pub(super) fn git_shim(beside: &Path, label: &str, rules: &[ShimRule<'_>]) -> GitShim {
    let dir = beside.with_file_name(format!("{label}-shim"));
    fs_create_dir_all(&dir).expect("the shim's directory");
    let log = dir.join("calls.log");
    let real = real_git();
    let mut script = format!(
        "#!/bin/sh\nreal='{real}'\nforeign() {{ env -u GIT_INDEX_FILE -u GIT_NO_REPLACE_OBJECTS \"$real\" \"$@\"; }}\nsub=''\nskip=''\nfor a in \"$@\"; do\n  if [ -n \"$skip\" ]; then skip=''; continue; fi\n  case \"$a\" in\n    -C|-c) skip=1 ;;\n    -*) ;;\n    *) sub=\"$a\"; break ;;\n  esac\ndone\nprintf '%s\\n' \"$*\" >> '{}'\n",
        log.display()
    );
    let mut afters = String::new();
    for (index, rule) in rules.iter().enumerate() {
        let marker = dir.join(format!("rule-{index}.fired"));
        let guard = format!(
            "if [ \"$sub\" = '{}' ] && case \" $* \" in *'{}'*) true;; *) false;; esac && [ ! -e '{}' ]; then\n  : > '{}'\n{}\nfi\n",
            rule.subcommand,
            rule.holding,
            marker.display(),
            marker.display(),
            rule.action
        );
        if rule.after {
            afters.push_str(&guard);
        } else {
            script.push_str(&guard);
        }
    }
    if afters.is_empty() {
        script.push_str("exec \"$real\" \"$@\"\n");
    } else {
        script.push_str("\"$real\" \"$@\"\nstatus=$?\n");
        script.push_str(&afters);
        script.push_str("exit $status\n");
    }
    let shim = dir.join("git");
    // Written by a process of its own, never through a descriptor of this
    // test process: a fork another test thread makes while this process held
    // the shim open for writing keeps that writer until it execs, and the
    // child engine's exec of the shim then fails with ETXTBSY. The helper and
    // its witness are `runner::container::write_program_in_its_own_process`
    // and `the_reaper_relay_writer_leaves_no_writer_in_another_threads_fork`.
    crate::runner::container::write_program_in_its_own_process(&shim, &script);
    GitShim { dir, log }
}

#[cfg(unix)]
impl GitShim {
    pub(super) fn path(&self) -> std::ffi::OsString {
        let mut path = self.dir.clone().into_os_string();
        path.push(":");
        path.push(std::env::var_os("PATH").expect("a PATH"));
        path
    }

    pub(super) fn fired(&self, rule: usize) -> bool {
        self.dir.join(format!("rule-{rule}.fired")).exists()
    }

    pub(super) fn calls(&self) -> String {
        fs::read_to_string(&self.log).unwrap_or_default()
    }
}

#[cfg(unix)]
pub(super) const EVIDENCE_HEAD: u16 = 2 * 1024;

#[cfg(unix)]
pub(super) const EVIDENCE_TAIL: u16 = 6 * 1024;

#[cfg(unix)]
pub(super) const EVIDENCE_TEXT: usize = 64 * 1024;

#[cfg(unix)]
#[track_caller]
pub(super) fn assert_the_shim_fired(
    shim: &GitShim,
    child: &ChildEngine,
    report: &str,
    extra: &[PathBuf],
    what: std::fmt::Arguments<'_>,
) {
    assert!(
        shim.fired(0),
        "{what}{}",
        unfired_evidence(shim, child, report, extra)
    );
}

#[cfg(unix)]
pub(super) fn unfired_evidence(
    shim: &GitShim,
    child: &ChildEngine,
    report: &str,
    extra: &[PathBuf],
) -> String {
    let tree = shim.dir.parent();
    let marker = shim.dir.join("rule-0.fired");
    let script = shim.dir.join("git");
    let mut lines = vec![
        observed(tree, &marker, false),
        observed(tree, &shim.dir, false),
        observed_report(report),
    ];
    for path in [&shim.log, &child.log, &script].into_iter().chain(extra) {
        lines.push(observed(tree, path, true));
    }
    let mut text = String::from("\n  observed after exists() answered false, not by it:");
    for line in &lines {
        if !push_capped(&mut text, line) {
            break;
        }
    }
    text
}

#[cfg(unix)]
pub(super) fn observed(tree: Option<&Path>, path: &Path, read: bool) -> String {
    let (Ok(text) | Err(text)) = observe(tree, path, read);
    said(format_args!("\n  {path:?}: {text}"))
}

#[cfg(unix)]
pub(super) fn observe(tree: Option<&Path>, path: &Path, read: bool) -> Result<String, String> {
    let (dir, name) = evidence_parent(tree, path)?;
    evidence_at(&dir, &name, path, read)
}

#[cfg(unix)]
pub(super) fn evidence_parent(
    tree: Option<&Path>,
    path: &Path,
) -> Result<(fs::File, std::ffi::OsString), String> {
    let Some(tree) = tree else {
        return Err("not read: no fixture tree bounds it".to_owned());
    };
    let Ok(inside) = path.strip_prefix(tree) else {
        return Err("not read: outside the fixture's tree".to_owned());
    };
    let mut names = Vec::new();
    for part in inside.components() {
        let std::path::Component::Normal(name) = part else {
            return Err("not read: not a plain path in the tree".to_owned());
        };
        names.push(name);
    }
    let Some(leaf) = names.pop() else {
        return Err("not read: the fixture tree itself".to_owned());
    };
    let mut dir = open_directory_nofollow(tree).map_err(refused("the tree's open"))?;
    let mut at = tree.to_path_buf();
    for name in names {
        at.push(name);
        dir = match open_at(&dir, name, true) {
            Ok(next) => next,
            Err(error) => {
                let kind = error.kind();
                return Err(said(format_args!("not read: {at:?}: {kind:?}: {error}")));
            }
        };
    }
    Ok((dir, leaf.to_os_string()))
}

#[cfg(unix)]
pub(super) fn evidence_at(
    dir: &fs::File,
    name: &std::ffi::OsStr,
    path: &Path,
    read: bool,
) -> Result<String, String> {
    use std::os::unix::fs::MetadataExt;
    let mut file = open_at(dir, name, false).map_err(refused("its open"))?;
    let opened = file.metadata().map_err(refused("its fstat"))?;
    let kind = kind_of(&opened);
    let len = opened.len();
    if !opened.is_file() {
        return Ok(said(format_args!("{kind}, not read")));
    }
    if !read {
        return Ok(said(format_args!("{kind} of {len} B, not read")));
    }
    let text = read_windows(&mut file, len)?;
    let after = file.metadata().map_err(refused("its second fstat"))?;
    let note = if changed(&opened, &after) {
        ", changed during the read"
    } else {
        ""
    };
    let later = match fs::symlink_metadata(path) {
        Ok(now) if (now.dev(), now.ino()) == (opened.dev(), opened.ino()) => String::new(),
        Ok(_) => "; a later lookup found another file".to_owned(),
        Err(error) => {
            let what = error.kind();
            said(format_args!("; a later lookup: {what:?}: {error}"))
        }
    };
    Ok(said(format_args!("{kind}{note}, {text}{later}")))
}

#[cfg(unix)]
pub(super) fn read_windows(file: &mut fs::File, len: u64) -> Result<String, String> {
    let head = u64::from(EVIDENCE_HEAD);
    let tail = u64::from(EVIDENCE_TAIL);
    if len <= head + tail {
        let whole = read_window(file, 0, len)?;
        let mut text = said(format_args!("{len} B at its open: "));
        text.push_str(&shown(0, len, &whole));
        return Ok(text);
    }
    let from = len - tail;
    let first = read_window(file, 0, head)?;
    let last = read_window(file, from, tail)?;
    let mut text = said(format_args!("{len} B at its open, truncated: "));
    text.push_str(&shown(0, head, &first));
    text.push_str("; ");
    text.push_str(&shown(from, len, &last));
    Ok(text)
}

#[cfg(unix)]
pub(super) fn read_window(file: &mut fs::File, from: u64, want: u64) -> Result<Vec<u8>, String> {
    use std::io::{Read, Seek, SeekFrom};
    let Ok(size) = usize::try_from(want) else {
        return Err("not read: its window is too large".to_owned());
    };
    let start = SeekFrom::Start(from);
    file.seek(start).map_err(refused("its seek"))?;
    let mut bytes = vec![0; size];
    let mut filled = 0;
    while filled < size {
        let Some(spare) = bytes.get_mut(filled..) else {
            break;
        };
        match file.read(spare) {
            Ok(0) => break,
            Ok(count) => filled += count,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(error) => return Err(refused("its read")(error)),
        }
    }
    bytes.truncate(filled);
    Ok(bytes)
}

#[cfg(unix)]
pub(super) fn shown(from: u64, to: u64, bytes: &[u8]) -> String {
    let got = bytes.len();
    let mut text = said(format_args!("{from}..{to} requested, {got} B read: "));
    text.push_str(&said(format_args!("\"{}\"", bytes.escape_ascii())));
    text
}

#[cfg(unix)]
pub(super) fn observed_report(report: &str) -> String {
    let bytes = report.as_bytes();
    let len = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    let head = usize::from(EVIDENCE_HEAD);
    let tail = usize::from(EVIDENCE_TAIL);
    let text = if bytes.len() <= head + tail {
        shown(0, len, bytes)
    } else {
        let from = bytes.len() - tail;
        let first = bytes.get(..head).unwrap_or_default();
        let last = bytes.get(from..).unwrap_or_default();
        let mut text = shown(0, u64::from(EVIDENCE_HEAD), first);
        text.push_str("; ");
        text.push_str(&shown(len - u64::from(EVIDENCE_TAIL), len, last));
        text
    };
    said(format_args!("\n  the child's report, {len} B: {text}"))
}

#[cfg(unix)]
pub(super) fn changed(before: &fs::Metadata, after: &fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    before.len() != after.len()
        || (before.mtime(), before.mtime_nsec()) != (after.mtime(), after.mtime_nsec())
        || (before.ctime(), before.ctime_nsec()) != (after.ctime(), after.ctime_nsec())
}

#[cfg(unix)]
pub(super) fn kind_of(meta: &fs::Metadata) -> &'static str {
    use std::os::unix::fs::FileTypeExt;
    let kind = meta.file_type();
    if kind.is_file() {
        "a regular file"
    } else if kind.is_dir() {
        "a directory"
    } else if kind.is_symlink() {
        "a symbolic link"
    } else if kind.is_fifo() {
        "a FIFO"
    } else if kind.is_socket() {
        "a socket"
    } else if kind.is_char_device() {
        "a character device"
    } else if kind.is_block_device() {
        "a block device"
    } else {
        "a file of another kind"
    }
}

#[cfg(unix)]
pub(super) fn refused(what: &'static str) -> impl Fn(std::io::Error) -> String {
    move |error| {
        let kind = error.kind();
        said(format_args!("not read: {what}: {kind:?}: {error}"))
    }
}

#[cfg(unix)]
pub(super) fn said(args: std::fmt::Arguments<'_>) -> String {
    use std::fmt::Write as _;
    let mut text = String::new();
    if text.write_fmt(args).is_err() {
        text.push_str("[a formatting error]");
    }
    text
}

#[cfg(unix)]
pub(super) fn push_capped(text: &mut String, line: &str) -> bool {
    let room = EVIDENCE_TEXT.saturating_sub(text.len());
    if line.len() <= room {
        text.push_str(line);
        return true;
    }
    let cap = EVIDENCE_TEXT;
    let mark = said(format_args!("\n  [the evidence stops at its cap, {cap} B]"));
    let mut end = cap.saturating_sub(mark.len());
    text.push_str(line);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text.truncate(end);
    text.push_str(&mark);
    false
}

#[cfg(unix)]
pub(super) fn evidence_fixture(tag: &str) -> (ScratchTree, GitShim, ChildEngine) {
    let tree = temp_engine_scratch(tag);
    let dir = tree.path().join("t-shim");
    let log = dir.join("calls.log");
    let shim = GitShim { dir, log };
    let child = ChildEngine {
        report: tree.path().join("t.report"),
        log: tree.path().join("t.log"),
    };
    (tree, shim, child)
}

#[cfg(unix)]
#[track_caller]
pub(super) fn assert_observed(evidence: &str, path: &Path, observation: &str) {
    let line = format!("  {path:?}: {observation}");
    assert!(
        evidence.split('\n').any(|seen| seen == line),
        "{line}\nis not a line of:{evidence}"
    );
}

#[cfg(unix)]
#[track_caller]
pub(super) fn assert_observed_starting(evidence: &str, path: &Path, prefix: &str) {
    let start = format!("  {path:?}: {prefix}");
    assert!(
        evidence.split('\n').any(|seen| seen.starts_with(&start)),
        "{start}\nbegins no line of:{evidence}"
    );
}

#[cfg(unix)]
pub(super) fn refused_with(result: &Result<String, String>, prefix: &str) -> bool {
    matches!(result, Err(refusal) if refusal.starts_with(prefix))
}

#[cfg(unix)]
pub(super) fn is_regular(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|meta| meta.is_file())
}

#[cfg(unix)]
pub(super) const FIFO_WAIT: Duration = Duration::from_secs(60);

// The protocol of a FIFO control's worker, stated at its site as §10 and §13 require. The calling
// test owns the worker's `JoinHandle` from the spawn to the join, and the descriptor that releases
// it; the worker owns what `work` moves into it, and its value or its panic reaches the caller
// through `join` alone. No early return lies between the spawn and the join, so the handle is not
// dropped unjoined. The mechanism is timed polls of `is_finished`, one every 5 ms; a join only
// once a poll has observed the worker finished; a release opened before the second poll; and an
// abort if the second poll expires. A worker observed finished within `wait` is joined and its
// value returned. One not observed finished is taken as waiting, which is what the control exists
// to catch, even if it finishes as that poll ends: with its id kept from the spawn, `fifo` is
// opened for reading and writing, which gives an open waiting on the FIFO for a writer the writer
// it waits for, and with that descriptor held the second poll gives the worker `FIFO_WAIT` more;
// one observed finished then is joined and reported as `Err`, with its id, the descriptor and its
// late value. A panic in the worker is resumed in the caller wherever it is joined. If the second
// poll expires, the worker is neither joined nor detached: the process aborts. What the polls do
// not bound: `is_finished` can answer true before the thread's teardown is complete, so a join is
// expected to return quickly but has no deadline of its own, and neither has the release open,
// which is expected not to wait on a FIFO, on Linux as fifo(7) documents and on macOS as XNU's
// source reads, though no native macOS run has shown it yet. The polls bound their own waits, not
// every wall-clock path, and no test here executes the abort.
#[cfg(unix)]
pub(super) fn fifo_bounded<T: std::fmt::Debug + Send + 'static>(
    fifo: &Path,
    wait: Duration,
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, String> {
    let worker = std::thread::Builder::new()
        .name("fifo-control".to_owned())
        .spawn(work)
        .map_err(|error| format!("no worker: {error}"))?;
    let id = worker.thread().id();
    if finished_within(&worker, wait) {
        return Ok(joined(worker));
    }
    let release = open_fifo_read_write(fifo);
    if !finished_within(&worker, FIFO_WAIT) {
        std::process::abort();
    }
    let late = joined(worker);
    let reported = format!(
        "the worker {id:?} had not returned in {wait:?}; it returned once {fifo:?} was opened \
         ({release:?}), and was joined: {late:?}"
    );
    Err(reported)
}

#[cfg(unix)]
pub(super) fn finished_within<T>(worker: &std::thread::JoinHandle<T>, wait: Duration) -> bool {
    let start = std::time::Instant::now();
    while !worker.is_finished() {
        if start.elapsed() >= wait {
            return false;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    true
}

#[cfg(unix)]
pub(super) fn joined<T>(worker: std::thread::JoinHandle<T>) -> T {
    match worker.join() {
        Ok(value) => value,
        Err(panic) => std::panic::resume_unwind(panic),
    }
}

#[cfg(unix)]
#[test]
fn the_unfired_evidence_reports_missing_and_unreadable_files_as_such() {
    let (_tree, shim, child) = evidence_fixture("evidence-missing");
    let missing = "NotFound: No such file or directory (os error 2)";
    let gone = format!("not read: {:?}: {missing}", shim.dir);
    let absent = format!("not read: its open: {missing}");
    let evidence = unfired_evidence(&shim, &child, "err\nno marker", &[]);
    assert_observed(&evidence, &shim.dir.join("rule-0.fired"), &gone);
    assert_observed(&evidence, &shim.dir, &absent);
    assert_observed(&evidence, &shim.log, &gone);
    assert_observed(&evidence, &child.log, &absent);
    assert_observed(&evidence, &shim.dir.join("git"), &gone);
    let report = "\n  the child's report, 13 B: 0..13 requested, 13 B read: \"err\\nno marker\"";
    assert!(evidence.contains(report), "{evidence}");

    fs_create_dir(&shim.dir).expect("the shim's directory");
    fs_write(&child.log, "words nobody may read\n").expect("the child's log");
    mode_of(&child.log, 0o000).expect("an unreadable log");
    let binds = fs::File::open(&child.log).is_err();
    assert!(
        binds,
        "prerequisite not met: the mode bit did not bind (root, or CAP_DAC_OVERRIDE)"
    );
    let evidence = unfired_evidence(&shim, &child, "err\nno marker", &[]);
    let denied = "not read: its open: PermissionDenied: Permission denied (os error 13)";
    assert_observed(&evidence, &child.log, denied);
    assert_observed(&evidence, &shim.dir, "a directory, not read");
    assert_observed(&evidence, &shim.dir.join("rule-0.fired"), &absent);
    assert!(!evidence.contains("nobody may read"), "{evidence}");
}

#[cfg(unix)]
#[test]
fn the_unfired_evidence_reads_a_large_file_only_in_its_two_windows() {
    let (_tree, shim, child) = evidence_fixture("evidence-large");
    fs_create_dir(&shim.dir).expect("the shim's directory");
    let mut large = b"FIRST".to_vec();
    large.resize((1 << 20) - 4, b'm');
    large.extend_from_slice(b"LAST");
    fs_write(&shim.log, large).expect("a large calls.log");
    let evidence = unfired_evidence(&shim, &child, "ok", &[]);
    let head = format!("FIRST{}", "m".repeat(2043));
    let tail = format!("{}LAST", "m".repeat(6140));
    let read = format!(
        "a regular file, 1048576 B at its open, truncated: 0..2048 requested, 2048 B read: \
         \"{head}\"; 1042432..1048576 requested, 6144 B read: \"{tail}\""
    );
    assert_observed(&evidence, &shim.log, &read);

    let mut file = fs::File::open(&shim.log).expect("the large calls.log");
    let first = read_window(&mut file, 0, u64::from(EVIDENCE_HEAD)).expect("its first window");
    let last = read_window(&mut file, 1042432, u64::from(EVIDENCE_TAIL)).expect("its last one");
    let (head, tail) = (usize::from(EVIDENCE_HEAD), usize::from(EVIDENCE_TAIL));
    assert_eq!((first.len(), first.capacity()), (head, head));
    assert_eq!((last.len(), last.capacity()), (tail, tail));

    let controls = "\u{1}".repeat(1 << 20);
    fs_write(&shim.log, &controls).expect("calls.log, all control bytes");
    fs_write(shim.dir.join("git"), &controls).expect("the script, all control bytes");
    fs_write(&child.log, controls).expect("the child's log, all control bytes");
    let evidence = unfired_evidence(&shim, &child, "ok", &[]);
    let mark = format!("\n  [the evidence stops at its cap, {EVIDENCE_TEXT} B]");
    let size = evidence.len();
    assert!(evidence.ends_with(&mark), "{size} B");
    assert!(size <= EVIDENCE_TEXT, "{size} B");
    assert!(size >= EVIDENCE_TEXT - 3, "{size} B");

    let mut wide = String::new();
    let line = "\u{e9}".repeat(EVIDENCE_TEXT);
    assert!(!push_capped(&mut wide, &line));
    let kept = "\u{e9}".repeat((EVIDENCE_TEXT - mark.len()) / 2);
    assert_eq!(wide, format!("{kept}{mark}"));
    let mut full = "x".repeat(EVIDENCE_TEXT - 1);
    assert!(!push_capped(&mut full, "yz"));
    let room = "x".repeat(EVIDENCE_TEXT - mark.len());
    assert_eq!(full, format!("{room}{mark}"));
}

#[cfg(unix)]
#[test]
fn the_unfired_evidence_follows_no_link_and_opens_no_special_file() {
    let (tree, shim, child) = evidence_fixture("evidence-links");
    let outside = temp_engine_scratch("evidence-outside");
    let secret = outside.path().join("outside.txt");
    fs_write(&secret, "BYTES OUTSIDE THE FIXTURE\n").expect("a file outside the fixture");
    fs_create_dir(&shim.dir).expect("the shim's directory");
    fs_symlink(&secret, &shim.log).expect("a link as calls.log");
    let made = TestCommand::new("mkfifo")
        .arg(&child.log)
        .status()
        .expect("mkfifo");
    assert!(made.success(), "prerequisite not met: mkfifo failed");
    fs_create_dir(shim.dir.join("git")).expect("a directory as the script");
    let linked = tree.path().join("linked");
    fs_symlink(outside.path(), &linked).expect("a link to a directory");
    let plain = tree.path().join("plain");
    fs_write(&plain, "a file\n").expect("a file where a directory would be");
    let calls = shim.log.clone();
    let fifo = child.log.clone();
    let script = shim.dir.join("git");
    let extra = [
        linked.join("outside.txt"),
        plain.join("inner"),
        secret.clone(),
    ];
    let work = move || unfired_evidence(&shim, &child, "ok", &extra);
    let evidence = fifo_bounded(&fifo, FIFO_WAIT, work)
        .expect("the evidence returns without waiting on the FIFO");
    assert_observed_starting(&evidence, &calls, "not read: its open: FilesystemLoop: ");
    assert_observed(&evidence, &fifo, "a FIFO, not read");
    assert_observed(&evidence, &script, "a directory, not read");
    let through = format!("not read: {linked:?}: ");
    assert_observed_starting(&evidence, &linked.join("outside.txt"), &through);
    let on_a_file = format!("not read: {plain:?}: NotADirectory: ");
    assert_observed_starting(&evidence, &plain.join("inner"), &on_a_file);
    let elsewhere = "not read: outside the fixture's tree";
    assert_observed(&evidence, &secret, elsewhere);
    assert!(!evidence.contains("BYTES OUTSIDE"), "{evidence}");
}

#[cfg(unix)]
#[test]
fn the_unfired_evidence_refuses_what_is_swapped_in_after_its_check() {
    let (tree, shim, _child) = evidence_fixture("evidence-swaps");
    let outside = temp_engine_scratch("evidence-swaps-outside");
    let secret = outside.path().join("calls.log");
    fs_write(&secret, "BYTES OUTSIDE THE FIXTURE\n").expect("a file outside the fixture");
    fs_create_dir(&shim.dir).expect("the shim's directory");

    fs_write(&shim.log, "checked inside\n").expect("a regular calls.log");
    let (dir, name) = evidence_parent(Some(tree.path()), &shim.log).expect("its descent");
    assert!(is_regular(&shim.log), "the check sees a regular file");
    fs_remove_file(&shim.log).expect("the checked file, removed");
    fs_symlink(secret, &shim.log).expect("a link in its place");
    let linked = evidence_at(&dir, &name, &shim.log, true);
    assert!(
        refused_with(&linked, "not read: its open: FilesystemLoop: "),
        "{linked:?}"
    );

    let script = shim.dir.join("git");
    fs_write(&script, "checked inside\n").expect("a regular script");
    let (dir, name) = evidence_parent(Some(tree.path()), &script).expect("its descent");
    assert!(is_regular(&script), "the check sees a regular file");
    fs_remove_file(&script).expect("the checked file, removed");
    let made = TestCommand::new("mkfifo")
        .arg(&script)
        .status()
        .expect("mkfifo");
    assert!(made.success(), "prerequisite not met: mkfifo failed");
    let fifo = script.clone();
    let work = move || evidence_at(&dir, &name, &script, true);
    let opened =
        fifo_bounded(&fifo, FIFO_WAIT, work).expect("the open returns without waiting on the FIFO");
    assert_eq!(opened.as_deref(), Ok("a FIFO, not read"));

    let sub = tree.path().join("sub");
    let inner = sub.join("inner.txt");
    fs_create_dir(&sub).expect("a directory on the way");
    fs_write(&inner, "BYTES INSIDE\n").expect("a file inside it");
    let elsewhere = outside.path().join("sub");
    fs_create_dir(&elsewhere).expect("a directory outside");
    fs_write(elsewhere.join("inner.txt"), "BYTES OUTSIDE\n").expect("a file outside");
    let (dir, name) = evidence_parent(Some(tree.path()), &inner).expect("its descent");
    fs_rename(&sub, tree.path().join("sub-moved")).expect("the directory, moved away");
    fs_symlink(elsewhere, sub).expect("a link in its place");
    let held = evidence_at(&dir, &name, &inner, true);
    let want = concat!(
        "a regular file, 13 B at its open: 0..13 requested, 13 B read: \"BYTES INSIDE\\n\"",
        "; a later lookup found another file"
    );
    assert_eq!(held.as_deref(), Ok(want));

    let locked = tree.path().join("locked");
    let deeper = locked.join("sub");
    fs_create_dir_all(&deeper).expect("two directories on the way");
    let hidden = deeper.join("inner.txt");
    fs_write(&hidden, "BYTES INSIDE\n").expect("a file below them");
    let (dir, name) = evidence_parent(Some(tree.path()), &hidden).expect("its descent");
    mode_of(&locked, 0o000).expect("a directory on the way, unsearchable");
    let binds = fs::symlink_metadata(&hidden).is_err();
    let looked = evidence_at(&dir, &name, &hidden, true);
    mode_of(&locked, 0o700).expect("searchable again");
    assert!(
        binds,
        "prerequisite not met: the mode bit did not bind (root, or CAP_DAC_OVERRIDE)"
    );
    let want = concat!(
        "a regular file, 13 B at its open: 0..13 requested, 13 B read: \"BYTES INSIDE\\n\"",
        "; a later lookup: PermissionDenied: Permission denied (os error 13)"
    );
    assert_eq!(looked.as_deref(), Ok(want));
}

#[cfg(unix)]
#[test]
fn a_fifo_control_releases_and_joins_a_waiting_worker_and_resumes_a_panicking_one() {
    let tree = temp_engine_scratch("evidence-workers");
    let waiting = tree.path().join("fifo");
    let made = TestCommand::new("mkfifo")
        .arg(&waiting)
        .status()
        .expect("mkfifo");
    assert!(made.success(), "prerequisite not met: mkfifo failed");
    let (sender, receiver) = std::sync::mpsc::channel();
    let opening = waiting.clone();
    let work = move || {
        let opened = fs::File::open(&opening).is_ok();
        let id = std::thread::current().id();
        sender.send(id).map(|()| opened)
    };
    let waited = fifo_bounded(&waiting, Duration::from_millis(100), work);
    let id = receiver
        .try_recv()
        .expect("the worker returned before it was reported");
    let reported = waited.expect_err("a worker that waits on the FIFO is reported");
    let named = format!("the worker {id:?} had not returned in 100ms; ");
    assert!(reported.starts_with(&named), "{reported}");
    let released = format!("it returned once {waiting:?} was opened (Ok(File ");
    assert!(reported.contains(&released), "{reported}");
    let tail = ", and was joined: Ok(true)";
    assert!(reported.ends_with(tail), "{reported}");

    let panics = || -> bool { panic!("the worker's own panic") };
    let panicked = std::panic::catch_unwind(|| fifo_bounded(&waiting, FIFO_WAIT, panics));
    let payload = panicked.expect_err("the worker's panic reaches its caller");
    let message = payload.downcast_ref::<&str>();
    assert_eq!(message, Some(&"the worker's own panic"));
}

#[cfg(unix)]
#[test]
fn the_shim_fired_assertion_fails_as_before_and_its_message_keeps_the_evidence() {
    let (_tree, shim, child) = evidence_fixture("evidence-assert");
    fs_create_dir(&shim.dir).expect("the shim's directory");
    fs_write(&shim.log, "diff --no-textconv HEAD\n").expect("a calls.log");
    fs_write(&child.log, "words of the child\n").expect("a child log");
    let failed = std::panic::catch_unwind(|| {
        assert_the_shim_fired(
            &shim,
            &child,
            "err\nwhile capturing the candidate",
            &[],
            format_args!("ctl: the branch moved during the capture"),
        );
    });
    let payload = failed.expect_err("the assertion fails while the marker is absent");
    let Some(message) = payload.downcast_ref::<String>() else {
        panic!("the assertion's message is not a String");
    };
    assert!(
        message.starts_with("ctl: the branch moved during the capture\n"),
        "{message}"
    );
    for kept in [
        "ctl: the branch moved during the capture\n  observed after exists() answered false",
        "rule-0.fired\": not read: its open: NotFound: No such file or directory (os error 2)",
        "t-shim\": a directory, not read",
        "\n  the child's report, 33 B: 0..33 requested, 33 B read: ",
        "\"err\\nwhile capturing the candidate\"",
        "calls.log\": a regular file, 24 B at its open: 0..24 requested, 24 B read: ",
        "\"diff --no-textconv HEAD\\n\"",
        "t.log\": a regular file, 19 B at its open: 0..19 requested, 19 B read: ",
        "\"words of the child\\n\"",
    ] {
        assert!(message.contains(kept), "{kept}\nis not in:\n{message}");
    }

    fs_write(shim.dir.join("rule-0.fired"), "").expect("the marker");
    assert_the_shim_fired(
        &shim,
        &child,
        "ok",
        &[],
        format_args!("ctl: the marker exists"),
    );
}

pub(super) fn ignore_rule_of_a_new_directory(root: &Path) -> std::io::Result<()> {
    write_into(root, "newdir/.gitignore", b"paid-output.txt\n")?;
    write_into(
        root,
        "newdir/paid-output.txt",
        b"paid, ignored by its own rule\n",
    )
}

pub(super) fn tracked_ignore_rule_edited(root: &Path) -> std::io::Result<()> {
    write_into(root, ".gitignore", b"ignored.flag\npaid-new.txt\n")?;
    write_into(root, "paid-new.txt", b"paid, covered by the edited rule\n")
}

pub(super) fn interrupted_text_write(root: &Path) -> std::io::Result<()> {
    write_into(root, "tracked.txt", b"paid text cut mid-character \xe2\x82")
}

pub(super) fn a_nested_repository_at(root: &Path, at: &str, commit: bool) -> std::io::Result<()> {
    let nested = root.join(at);
    fs_create_dir_all(&nested)?;
    git_from_a_shape(&nested, &["init", "-q"])?;
    write_into(&nested, "n.txt", b"nested\n")?;
    if commit {
        git_from_a_shape(&nested, &["add", "-A"])?;
        git_from_a_shape(
            &nested,
            &[
                "-c",
                "user.name=N",
                "-c",
                "user.email=n@example.invalid",
                "commit",
                "-q",
                "-m",
                "n",
            ],
        )?;
    }
    Ok(())
}

pub(super) fn unreadable_file_at(root: &Path, at: &str) -> std::io::Result<()> {
    write_into(root, at, b"paid, unreadable\n")?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs_set_permissions(root.join(at), fs::Permissions::from_mode(0o000))?;
    }
    Ok(())
}

pub(super) fn nested_repository_and_unreadable_file(root: &Path) -> std::io::Result<()> {
    paid_output(root)?;
    a_nested_repository_at(root, "nested", false)?;
    unreadable_file_at(root, "locked.txt")
}

pub(super) fn output_and_a_per_worktree_ignored_file(root: &Path) -> std::io::Result<()> {
    paid_output(root)?;
    write_into(root, "cache.bin", b"ignored by this worktree's own rules\n")
}

pub(super) fn nested_repository_with_a_commit(root: &Path) -> std::io::Result<()> {
    paid_output(root)?;
    a_nested_repository_at(root, "nested", true)
}

pub(super) fn ignored_directory_where_head_has_a_file(root: &Path) -> std::io::Result<()> {
    fs_remove_file(root.join("tracked.txt"))?;
    write_into(root, ".gitignore", b"ignored.flag\ntracked.txt/\n")?;
    write_into(root, "tracked.txt/paid.txt", b"paid and ignored\n")
}

pub(super) fn ignored_file_where_head_has_a_directory(root: &Path) -> std::io::Result<()> {
    fs_remove_dir_all(root.join("sub"))?;
    write_into(root, ".gitignore", b"ignored.flag\nsub\n")?;
    write_into(root, "sub", b"paid, a file where a directory was\n")
}

pub(super) fn ignored_directory_with_an_unreadable_file(root: &Path) -> std::io::Result<()> {
    ignored_directory_where_head_has_a_file(root)?;
    unreadable_file_at(root, "tracked.txt/locked.txt")
}

pub(super) fn ignored_directory_with_a_nested_repository(root: &Path) -> std::io::Result<()> {
    ignored_directory_where_head_has_a_file(root)?;
    a_nested_repository_at(root, "tracked.txt/nested", true)
}

pub(super) fn tracked_edit_and_an_ignored_deletion(root: &Path) -> std::io::Result<()> {
    write_into(root, "tracked.txt", b"paid tracked\n")?;
    write_into(root, ".gitignore", b"ignored.flag\ndeleted.txt\n")?;
    fs_remove_file(root.join("deleted.txt"))
}

pub(super) fn crlf_output(root: &Path) -> std::io::Result<()> {
    write_into(root, "tracked.txt", b"paid output\r\n")
}

pub(super) fn move_the_branch_then_write(root: &Path) -> std::io::Result<()> {
    let moved = git_from_a_shape(
        root,
        &[
            "commit-tree",
            "HEAD^{tree}",
            "-p",
            "HEAD",
            "-m",
            "moved before capture",
        ],
    )?;
    let branch = git_from_a_shape(root, &["symbolic-ref", "HEAD"])?;
    git_from_a_shape(root, &["update-ref", &branch, &moved])?;
    paid_output(root)
}

pub(super) fn the_parent_of(root: &Path, commit: &str) -> Result<String, UpstrokeError> {
    git_after_capture(root, &["rev-parse", &format!("{commit}^")])
}

pub(super) fn move_back_and_tear_after_capture(
    workspace: &Workspace,
    candidate: &crate::workspace::CapturedCandidate,
) -> Result<(), UpstrokeError> {
    record_the_capture(workspace, candidate)?;
    let root = workspace.root();
    let recorded = the_parent_of(root, &candidate.parent_oid)?;
    git_after_capture(root, &["update-ref", &candidate.branch_ref, &recorded])?;
    plant_a_torn_registration_in(root)
        .map(|_| ())
        .map_err(after_capture_failed)
}

pub(super) fn reset_hard_back_and_tear_after_capture(
    workspace: &Workspace,
    candidate: &crate::workspace::CapturedCandidate,
) -> Result<(), UpstrokeError> {
    record_the_capture(workspace, candidate)?;
    let root = workspace.root();
    let recorded = the_parent_of(root, &candidate.parent_oid)?;
    git_after_capture(root, &["reset", "-q", "--hard", &recorded])?;
    plant_a_torn_registration_in(root)
        .map(|_| ())
        .map_err(after_capture_failed)
}

pub(super) fn detach_and_tear_after_capture(
    workspace: &Workspace,
    candidate: &crate::workspace::CapturedCandidate,
) -> Result<(), UpstrokeError> {
    record_the_capture(workspace, candidate)?;
    git_after_capture(workspace.root(), &["checkout", "-q", "--detach"])?;
    tear_after_capture(workspace, candidate)
}

pub(super) fn switch_away_and_tear_after_capture(
    workspace: &Workspace,
    candidate: &crate::workspace::CapturedCandidate,
) -> Result<(), UpstrokeError> {
    record_the_capture(workspace, candidate)?;
    git_after_capture(workspace.root(), &["switch", "-q", "-c", "other"])?;
    tear_after_capture(workspace, candidate)
}

pub(super) fn delete_the_branch_and_tear_after_capture(
    workspace: &Workspace,
    candidate: &crate::workspace::CapturedCandidate,
) -> Result<(), UpstrokeError> {
    record_the_capture(workspace, candidate)?;
    git_after_capture(
        workspace.root(),
        &["update-ref", "-d", &candidate.branch_ref],
    )?;
    tear_after_capture(workspace, candidate)
}

pub(super) fn make_the_branch_symbolic_and_tear_after_capture(
    workspace: &Workspace,
    candidate: &crate::workspace::CapturedCandidate,
) -> Result<(), UpstrokeError> {
    record_the_capture(workspace, candidate)?;
    let root = workspace.root();
    git_after_capture(root, &["branch", "-q", "victim", &candidate.parent_oid])?;
    git_after_capture(
        root,
        &["symbolic-ref", &candidate.branch_ref, "refs/heads/victim"],
    )?;
    tear_after_capture(workspace, candidate)
}

#[cfg(unix)]
pub(super) fn mode_of(path: &Path, mode: u32) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs_set_permissions(path, fs::Permissions::from_mode(mode))
}

#[cfg(unix)]
pub(super) fn make_the_store_read_only_after_capture(
    workspace: &Workspace,
    candidate: &crate::workspace::CapturedCandidate,
) -> Result<(), UpstrokeError> {
    record_the_capture(workspace, candidate)?;
    let git = workspace.root().join(".git");
    mode_of(&git.join("refs"), 0o555).map_err(after_capture_failed)?;
    mode_of(&git, 0o555).map_err(after_capture_failed)
}

#[cfg(unix)]
pub(super) fn make_the_refs_read_only_and_tear_after_capture(
    workspace: &Workspace,
    candidate: &crate::workspace::CapturedCandidate,
) -> Result<(), UpstrokeError> {
    tear_after_capture(workspace, candidate)?;
    mode_of(&workspace.root().join(".git").join("refs"), 0o555).map_err(after_capture_failed)
}

pub(super) fn block_above_the_kept_pin_and_tear_after_capture(
    workspace: &Workspace,
    candidate: &crate::workspace::CapturedCandidate,
) -> Result<(), UpstrokeError> {
    record_the_capture(workspace, candidate)?;
    let root = workspace.root();
    let run_id =
        rundir::latest_run(root).ok_or_else(|| after_capture_failed("no run has started"))?;
    let above = format!("refs/upstroke/prepared/{run_id}");
    git_after_capture(root, &["update-ref", &above, &candidate.parent_oid])?;
    tear_after_capture(workspace, candidate)
}

pub(super) fn kept_name_after_capture(workspace: &Workspace) -> Result<String, UpstrokeError> {
    let run_id = rundir::latest_run(workspace.root())
        .ok_or_else(|| after_capture_failed("no run has started"))?;
    Ok(format!(
        "{}{}",
        super::coordinator::prepared_pin_ref(&run_id, 0, 1),
        crate::workspace::KEPT_PIN_SUFFIX
    ))
}

pub(super) fn make_the_kept_name_symbolic_and_tear_after_capture(
    workspace: &Workspace,
    candidate: &crate::workspace::CapturedCandidate,
) -> Result<(), UpstrokeError> {
    record_the_capture(workspace, candidate)?;
    let kept = kept_name_after_capture(workspace)?;
    git_after_capture(
        workspace.root(),
        &["symbolic-ref", &kept, &candidate.branch_ref],
    )?;
    tear_after_capture(workspace, candidate)
}

pub(super) fn plant_a_foreign_ref_at_the_kept_name_and_tear_after_capture(
    workspace: &Workspace,
    candidate: &crate::workspace::CapturedCandidate,
) -> Result<(), UpstrokeError> {
    record_the_capture(workspace, candidate)?;
    let kept = kept_name_after_capture(workspace)?;
    git_after_capture(
        workspace.root(),
        &["update-ref", &kept, &candidate.parent_oid],
    )?;
    tear_after_capture(workspace, candidate)
}

pub(super) fn exit_after_capture(
    _workspace: &Workspace,
    _candidate: &crate::workspace::CapturedCandidate,
) -> Result<(), UpstrokeError> {
    std::process::exit(CRASH_EXIT_CODE)
}

pub(super) fn advance_the_branch_after_capture(
    workspace: &Workspace,
    candidate: &crate::workspace::CapturedCandidate,
) -> Result<(), UpstrokeError> {
    record_the_capture(workspace, candidate)?;
    let root = workspace.root();
    let moved = git_after_capture(
        root,
        &[
            "commit-tree",
            "HEAD^{tree}",
            "-p",
            "HEAD",
            "-m",
            "moved after capture",
        ],
    )?;
    git_after_capture(root, &["update-ref", &candidate.branch_ref, &moved]).map(|_| ())
}

pub(super) fn shared_indexes_of(repo: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(repo.join(".git"))
        .map(|entries| {
            entries
                .flatten()
                .filter_map(|entry| entry.file_name().to_str().map(str::to_owned))
                .filter(|name| name.starts_with("sharedindex."))
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

pub(super) fn shared_indexes_marker(repo: &Path) -> PathBuf {
    repo.with_file_name("shared-indexes-at-the-arm.txt")
}

pub(super) fn record_shared_indexes_and_fail_after_capture(
    workspace: &Workspace,
    candidate: &crate::workspace::CapturedCandidate,
) -> Result<(), UpstrokeError> {
    record_the_capture(workspace, candidate)?;
    let root = workspace.root();
    fs_write(
        shared_indexes_marker(root),
        shared_indexes_of(root).join("\n"),
    )
    .map_err(after_capture_failed)?;
    Err(after_capture_failed(
        "an attempt error that is not the registry's",
    ))
}

#[test]
#[ignore = "spawned by a_run_that_dies_after_its_capture_loses_nothing_on_resume"]
fn kept_capture_child_dies_after_its_capture() {
    let Ok(repo) = std::env::var("UPSTROKE_KEPT_CHILD_REPO") else {
        return;
    };
    let repo = PathBuf::from(repo);
    let mut opts = options(&repo);
    opts.config_path = Some(repo.join("upstroke.toml"));
    opts.after_candidate_capture = Some(exit_after_capture);
    let _ = run_with(&opts, &fake(Effect::EditFile));
    std::process::exit(0);
}

pub(super) fn every_kind_of_change(root: &Path) -> std::io::Result<()> {
    write_into(root, "tracked.txt", b"paid edit\n")?;
    fs_remove_file(root.join("deleted.txt"))?;
    write_into(root, "new.txt", b"paid new file\n")?;
    write_into(root, "newdir/inner.txt", b"paid, in a new directory\n")?;
    write_into(
        root,
        "ignored.flag",
        b"ignored, never captured, never discarded\n",
    )?;
    #[cfg(unix)]
    {
        mode_of(&root.join("sub").join("t.txt"), 0o755)?;
        fs_symlink("tracked.txt", root.join("link"))?;
    }
    Ok(())
}

#[cfg(target_os = "linux")]
pub(super) fn a_name_that_is_not_utf8(root: &Path) -> std::io::Result<()> {
    use std::os::unix::ffi::OsStrExt;
    paid_output(root)?;
    fs_write(
        root.join(std::ffi::OsStr::from_bytes(b"caf\xe9.txt")),
        b"paid, under a Latin-1 name\n",
    )
}
