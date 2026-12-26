#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::capture_hooks::{exit_after_capture, fail_after_capture};
use super::pin_helpers::resume_the_run;
use super::*;

const ENGINE_CALL_BOUND: Duration = Duration::from_secs(300);

pub(in super::super) fn bounded<T: Send + 'static>(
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

pub(in super::super) fn bounded_run(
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

pub(in super::super) fn bounded_resume(
    what: &str,
    repo: &Path,
    adapters: impl AdapterSource + Send + 'static,
) -> Result<RunReport, UpstrokeError> {
    let repo = repo.to_path_buf();
    let run_id = rundir::latest_run(&repo).expect("a run to resume");
    bounded(what, move || resume_the_run(&repo, &run_id, &adapters))
}

pub(in super::super) fn bounded_child(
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
    let deadline = crate::util::test_ambient::instant_now() + ENGINE_CALL_BOUND;
    loop {
        if let Some(status) = child.try_wait().expect("poll the child") {
            return (status, fs::read_to_string(log).unwrap_or_default());
        }
        if crate::util::test_ambient::instant_now() >= deadline {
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

pub(in super::super) fn this_test_binary(fixture: &str) -> TestCommand {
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

pub(in super::super) type Shape = fn(&Path) -> std::io::Result<()>;

pub(in super::super) struct ShapingWorker {
    inner: FakeAdapter,
    shape: Shape,
    then_exit: bool,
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

pub(in super::super) fn shaping(shape: Shape) -> OneAdapter<ShapingWorker> {
    OneAdapter {
        adapter: ShapingWorker {
            inner: FakeAdapter::new(vec![Effect::NoEdit], vec![ReviewBehavior::Pass]),
            shape,
            then_exit: false,
        },
    }
}

pub(in super::super) fn write_into(root: &Path, name: &str, content: &[u8]) -> std::io::Result<()> {
    let path = root.join(name);
    if let Some(parent) = path.parent() {
        fs_create_dir_all(parent)?;
    }
    fs_write(path, content)
}

pub(in super::super) fn git_from_a_shape(root: &Path, args: &[&str]) -> std::io::Result<String> {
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

pub(in super::super) fn paid_output(root: &Path) -> std::io::Result<()> {
    write_into(root, "agent-output.txt", b"paid output\n")
}

pub(in super::super) fn paid_output_in_a_new_directory(root: &Path) -> std::io::Result<()> {
    write_into(root, "agent-output.txt", b"paid output\n")?;
    write_into(root, "newdir/inner.txt", b"paid, in a new directory\n")
}

pub(in super::super) fn paid_edit_to_a_tracked_file(root: &Path) -> std::io::Result<()> {
    write_into(root, "agent-output.txt", b"paid output\n")?;
    write_into(root, "sub/t.txt", b"paid edit\n")
}

#[cfg(target_os = "linux")]
fn non_utf8_shape() -> Option<(&'static str, Shape)> {
    Some(("x17", a_name_that_is_not_utf8 as Shape))
}

#[cfg(not(target_os = "linux"))]
fn non_utf8_shape() -> Option<(&'static str, Shape)> {
    None
}

fn shape_named(name: &str) -> Option<Shape> {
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

pub(in super::super) fn die_inside_an_attempt(repo: &Path, shape: &str) {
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

pub(super) fn run_kept_shape_child_dies_inside_an_attempt() {
    let (Ok(repo), Ok(shape)) = (
        crate::util::test_ambient::env_var("UPSTROKE_KEPT_CHILD_REPO"),
        crate::util::test_ambient::env_var("UPSTROKE_KEPT_CHILD_SHAPE"),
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

pub(in super::super) fn resume_and_die_inside_the_attempt(repo: &Path) {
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

pub(super) fn run_kept_resume_child_dies_inside_the_attempt() {
    let Ok(repo) = crate::util::test_ambient::env_var("UPSTROKE_KEPT_RESUME_REPO") else {
        return;
    };
    let repo = PathBuf::from(repo);
    let run_id = rundir::latest_run(&repo).expect("a run to resume");
    let source = source(vec![Effect::Exit], vec![ReviewBehavior::Pass]);
    let _ = resume_the_run(&repo, &run_id, &source);
    std::process::exit(0);
}

pub(in super::super) struct ChildEngine {
    pub(in super::super) report: PathBuf,
    pub(in super::super) log: PathBuf,
}

pub(in super::super) fn child_engine(repo: &Path, label: &str) -> ChildEngine {
    ChildEngine {
        report: repo.with_file_name(format!("{label}.report")),
        log: repo.with_file_name(format!("{label}.log")),
    }
}

impl ChildEngine {
    pub(in super::super) fn run(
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

fn report_of(result: &Result<RunReport, UpstrokeError>) -> String {
    match result {
        Ok(report) => format!("ok\n{}", report.warnings.join("\n")),
        Err(error) => format!("err\n{error}\n{error:?}"),
    }
}

pub(super) fn run_kept_engine_child_resumes() {
    let (Ok(repo), Ok(report)) = (
        crate::util::test_ambient::env_var("UPSTROKE_KEPT_ENGINE_REPO"),
        crate::util::test_ambient::env_var("UPSTROKE_KEPT_ENGINE_REPORT"),
    ) else {
        return;
    };
    let repo = PathBuf::from(repo);
    let run_id = rundir::latest_run(&repo).expect("a run to resume");
    let resumed = resume_the_run(&repo, &run_id, &fake(Effect::EditFile));
    fs_write(report, report_of(&resumed)).expect("the child's report");
}

pub(super) fn run_kept_engine_child_runs_and_fails_after_capture() {
    let (Ok(repo), Ok(report)) = (
        crate::util::test_ambient::env_var("UPSTROKE_KEPT_ENGINE_REPO"),
        crate::util::test_ambient::env_var("UPSTROKE_KEPT_ENGINE_REPORT"),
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

pub(super) fn run_kept_engine_child_runs() {
    let (Ok(repo), Ok(report)) = (
        crate::util::test_ambient::env_var("UPSTROKE_KEPT_ENGINE_REPO"),
        crate::util::test_ambient::env_var("UPSTROKE_KEPT_ENGINE_REPORT"),
    ) else {
        return;
    };
    let repo = PathBuf::from(repo);
    let mut opts = options(&repo);
    opts.config_path = Some(repo.join("upstroke.toml"));
    let ran = run_with(&opts, &fake(Effect::EditFile));
    fs_write(report, report_of(&ran)).expect("the child's report");
}

pub(super) fn run_kept_engine_child_runs_and_tears_after_capture() {
    let (Ok(repo), Ok(report)) = (
        crate::util::test_ambient::env_var("UPSTROKE_KEPT_ENGINE_REPO"),
        crate::util::test_ambient::env_var("UPSTROKE_KEPT_ENGINE_REPORT"),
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

fn ignore_rule_of_a_new_directory(root: &Path) -> std::io::Result<()> {
    write_into(root, "newdir/.gitignore", b"paid-output.txt\n")?;
    write_into(
        root,
        "newdir/paid-output.txt",
        b"paid, ignored by its own rule\n",
    )
}

fn tracked_ignore_rule_edited(root: &Path) -> std::io::Result<()> {
    write_into(root, ".gitignore", b"ignored.flag\npaid-new.txt\n")?;
    write_into(root, "paid-new.txt", b"paid, covered by the edited rule\n")
}

fn interrupted_text_write(root: &Path) -> std::io::Result<()> {
    write_into(root, "tracked.txt", b"paid text cut mid-character \xe2\x82")
}

fn a_nested_repository_at(root: &Path, at: &str, commit: bool) -> std::io::Result<()> {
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

fn unreadable_file_at(root: &Path, at: &str) -> std::io::Result<()> {
    write_into(root, at, b"paid, unreadable\n")?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs_set_permissions(root.join(at), fs::Permissions::from_mode(0o000))?;
    }
    Ok(())
}

fn nested_repository_and_unreadable_file(root: &Path) -> std::io::Result<()> {
    paid_output(root)?;
    a_nested_repository_at(root, "nested", false)?;
    unreadable_file_at(root, "locked.txt")
}

fn output_and_a_per_worktree_ignored_file(root: &Path) -> std::io::Result<()> {
    paid_output(root)?;
    write_into(root, "cache.bin", b"ignored by this worktree's own rules\n")
}

fn nested_repository_with_a_commit(root: &Path) -> std::io::Result<()> {
    paid_output(root)?;
    a_nested_repository_at(root, "nested", true)
}

pub(in super::super) fn ignored_directory_where_head_has_a_file(
    root: &Path,
) -> std::io::Result<()> {
    fs_remove_file(root.join("tracked.txt"))?;
    write_into(root, ".gitignore", b"ignored.flag\ntracked.txt/\n")?;
    write_into(root, "tracked.txt/paid.txt", b"paid and ignored\n")
}

fn ignored_file_where_head_has_a_directory(root: &Path) -> std::io::Result<()> {
    fs_remove_dir_all(root.join("sub"))?;
    write_into(root, ".gitignore", b"ignored.flag\nsub\n")?;
    write_into(root, "sub", b"paid, a file where a directory was\n")
}

fn ignored_directory_with_an_unreadable_file(root: &Path) -> std::io::Result<()> {
    ignored_directory_where_head_has_a_file(root)?;
    unreadable_file_at(root, "tracked.txt/locked.txt")
}

fn ignored_directory_with_a_nested_repository(root: &Path) -> std::io::Result<()> {
    ignored_directory_where_head_has_a_file(root)?;
    a_nested_repository_at(root, "tracked.txt/nested", true)
}

fn tracked_edit_and_an_ignored_deletion(root: &Path) -> std::io::Result<()> {
    write_into(root, "tracked.txt", b"paid tracked\n")?;
    write_into(root, ".gitignore", b"ignored.flag\ndeleted.txt\n")?;
    fs_remove_file(root.join("deleted.txt"))
}

pub(in super::super) fn crlf_output(root: &Path) -> std::io::Result<()> {
    write_into(root, "tracked.txt", b"paid output\r\n")
}

pub(in super::super) fn move_the_branch_then_write(root: &Path) -> std::io::Result<()> {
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

pub(super) fn run_kept_capture_child_dies_after_its_capture() {
    let Ok(repo) = crate::util::test_ambient::env_var("UPSTROKE_KEPT_CHILD_REPO") else {
        return;
    };
    let repo = PathBuf::from(repo);
    let mut opts = options(&repo);
    opts.config_path = Some(repo.join("upstroke.toml"));
    opts.after_candidate_capture = Some(exit_after_capture);
    let _ = run_with(&opts, &fake(Effect::EditFile));
    std::process::exit(0);
}

fn every_kind_of_change(root: &Path) -> std::io::Result<()> {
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
fn a_name_that_is_not_utf8(root: &Path) -> std::io::Result<()> {
    use std::os::unix::ffi::OsStrExt;
    paid_output(root)?;
    fs_write(
        root.join(std::ffi::OsStr::from_bytes(b"caf\xe9.txt")),
        b"paid, under a Latin-1 name\n",
    )
}
