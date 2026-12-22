#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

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

pub(in super::super) fn kept_pins(repo: &Path) -> Vec<(String, String)> {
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

pub(in super::super) fn registry_refusal_text(
    result: &Result<RunReport, UpstrokeError>,
    what: &str,
) -> String {
    match result {
        Err(UpstrokeError::RegistryRefused { message }) => message.clone(),
        Err(other) => panic!("{what}: a registry refusal, never {other:?}"),
        Ok(report) => panic!("{what}: a registry refusal, not {report:?}"),
    }
}

pub(in super::super) fn kept_pin_warning(report: &RunReport) -> Option<&String> {
    report
        .warnings
        .iter()
        .find(|warning| warning.contains("-kept"))
}

pub(in super::super) fn tree_of(repo: &Path, revision: &str) -> String {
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

pub(in super::super) fn status_of(repo: &Path) -> String {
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

fn advertised_commands(warning: &str, pin: &str) -> Vec<String> {
    warning
        .split('`')
        .skip(1)
        .step_by(2)
        .filter(|span| span.starts_with("git "))
        .map(|span| span.replace("<pin>", pin))
        .collect()
}

fn subcommand_of(command: &str) -> String {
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

fn run_the_advertised(repo: &Path, command: &str) -> std::process::ExitStatus {
    let mut words = command.split_whitespace();
    assert_eq!(words.next(), Some("git"), "{command}");
    TestCommand::new("git")
        .arg("-C")
        .arg(repo)
        .args(words)
        .status()
        .expect("run the advertised command")
}

pub(in super::super) fn follow_the_restore(repo: &Path, warning: &str, pin: &str) -> String {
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

pub(in super::super) fn recorded(repo: &Path, args: &[&str]) -> String {
    let mut full = vec!["--no-replace-objects", "-c", "core.useReplaceRefs=false"];
    full.extend_from_slice(args);
    git_in(repo, &full)
}

pub(in super::super) fn differences_from_the_pin(repo: &Path, pin: &str) -> Vec<String> {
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

pub(in super::super) struct ShapedWorker {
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

pub(in super::super) struct OneAdapter<A: AgentAdapter> {
    pub(in super::super) adapter: A,
}

impl<A: AgentAdapter> AdapterSource for OneAdapter<A> {
    fn get(&self, id: &str) -> Option<&dyn AgentAdapter> {
        (id == self.adapter.id()).then_some(&self.adapter as &dyn AgentAdapter)
    }
}

pub(in super::super) fn shaped_worker() -> OneAdapter<ShapedWorker> {
    OneAdapter {
        adapter: ShapedWorker {
            inner: FakeAdapter::new(vec![Effect::EditFile], vec![ReviewBehavior::Pass]),
        },
    }
}

pub(in super::super) fn shaped_repo(tag: &str) -> (ScratchTree, PathBuf) {
    let (tree, repo) = temp_engine_repo(tag);
    git_in(&repo, &["config", "core.autocrlf", "false"]);
    fs_write(repo.join("tracked.txt"), "base\n").expect("a tracked file");
    fs_write(repo.join("deleted.txt"), "base\n").expect("a file the worker deletes");
    one_gated_task(&repo);
    (tree, repo)
}

pub(in super::super) fn kept_pin_of(repo: &Path, attempt: u32) -> String {
    let run_id = rundir::latest_run(repo).expect("a run started");
    format!(
        "{}{}",
        super::coordinator::prepared_pin_ref(&run_id, 0, attempt),
        crate::workspace::KEPT_PIN_SUFFIX
    )
}

pub(in super::super) fn pin_target(repo: &Path, pin: &str) -> Option<String> {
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

pub(in super::super) fn blob_at(repo: &Path, revision: &str, path: &str) -> Option<Vec<u8>> {
    let out = TestCommand::new("git")
        .arg("-C")
        .arg(repo)
        .args(["--no-replace-objects", "cat-file", "blob"])
        .arg(format!("{revision}:{path}"))
        .output()
        .expect("run git");
    out.status.success().then_some(out.stdout)
}

pub(in super::super) fn kept_copies(repo: &Path) -> Vec<PathBuf> {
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

pub(in super::super) fn restore_the_pin_from(repo: &Path, copy: &Path, pin: &str) {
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

pub(in super::super) fn forget_every_unreferenced_object(repo: &Path) {
    git_in(repo, &["reflog", "expire", "--expire=now", "--all"]);
    git_in(repo, &["gc", "-q", "--prune=now"]);
}

pub(in super::super) fn warning_with<'a>(
    report: &'a RunReport,
    needle: &str,
) -> Option<&'a String> {
    report
        .warnings
        .iter()
        .find(|warning| warning.contains(needle))
}

pub(in super::super) fn resume_refusal(
    result: &Result<RunReport, UpstrokeError>,
    what: &str,
) -> String {
    match result {
        Err(UpstrokeError::Resume { message, .. }) => message.clone(),
        Err(other) => panic!("{what}: a resume refusal, never {other:?}"),
        Ok(report) => panic!("{what}: a resume refusal, not {report:?}"),
    }
}

pub(in super::super) fn file_bytes(repo: &Path, path: &str) -> Option<Vec<u8>> {
    fs::read(repo.join(path)).ok()
}

pub(in super::super) fn rd1_repo(tag: &str) -> (ScratchTree, PathBuf) {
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
