// LEGACY-EFFECT: this module is in the **frozen legacy section** of
// `effects/allowlist.toml`, which carries its justification and the condition

#![allow(clippy::disallowed_methods, clippy::disallowed_types)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use super::attempt::{
    QUESTION_MARKER, artifact_path, evaluate_outcome, materialize_prompt, review_failure,
    worker_question,
};
use super::coordinator::{question_options, run_harness_inner};
use super::preflight::{gates_differ, validate_inputs};
use super::report::{sum_opt, task_report, total_of};
use super::resume::resume_harness_inner;
use super::*;
use crate::agent::{AgentAdapter, Caps, ProcessOutput, TaskRun};
use crate::capacity;
use crate::config;
use crate::error::UpstrokeError;
use crate::events::{self, EventBody, EventLog, GateSummary, Progress, RunState, TaskState};
use crate::interaction::{self, AnswerSource, QuestionRecord, Sleeper};
use crate::ir::{
    Answer, Effort, Outcome, OutcomeStatus, PermissionMode, Question, QuestionId, QuestionKind,
    ResolvedEffortPolicy, Task, TaskId, TaskKind, Usage, WorkerProfile,
};
use crate::review;
use crate::rundir::scratch_tree::ScratchTree;
use crate::rundir::{self, RunLock, RunPaths, WorktreeLock};
use crate::runner::CommandSpec;
use crate::topology::effects::EventSite;
use crate::workspace::Workspace;

#[cfg(test)]
mod acceptance;
#[cfg(test)]
mod amendments_and_mounts;
#[cfg(test)]
mod facade_and_probes;
#[cfg(test)]
mod kept_pin_capture;
#[cfg(test)]
mod kept_pin_recovery;
#[cfg(test)]
mod legacy_budgets;
#[cfg(test)]
mod legacy_execution;
#[cfg(test)]
mod legacy_interaction;
#[cfg(test)]
mod legacy_resume;
#[cfg(test)]
mod topology_profiles;
#[cfg(test)]
mod topology_public;
#[cfg(test)]
mod topology_status;

use kept_pin_capture::{after_capture_failed, kept_pins, status_of, warning_with};

// Thin test-only effect wrappers owned by this allowlisted legacy test root so
// every extracted child module under `src/engine/tests/` enforces
// `#![forbid(clippy::disallowed_methods, clippy::disallowed_types, clippy::disallowed_macros)]`.

fn run(opts: &RunOptions) -> Result<RunReport, UpstrokeError> {
    super::run(opts)
}

fn run_with(opts: &RunOptions, adapters: &dyn AdapterSource) -> Result<RunReport, UpstrokeError> {
    super::run_with(opts, adapters)
}

fn run_harness(opts: &RunOptions, harness: &Harness<'_>) -> Result<RunReport, UpstrokeError> {
    super::run_harness(opts, harness)
}

fn run_harness_on(
    opts: &RunOptions,
    harness: &Harness<'_>,
    runner: &dyn crate::runner::Runner,
) -> Result<RunReport, UpstrokeError> {
    super::coordinator::run_harness_on(opts, harness, runner)
}

fn run_contained(
    opts: &RunOptions,
    harness: &Harness<'_>,
    runner: &dyn crate::runner::Runner,
    contain: impl FnOnce() -> Result<crate::runner::host::Contained, UpstrokeError>,
) -> Result<RunReport, UpstrokeError> {
    super::coordinator::run_contained(opts, harness, runner, contain)
}

fn run_harness_inner_with_id(
    opts: &RunOptions,
    harness: &Harness<'_>,
    runner: &dyn crate::runner::Runner,
    contained: &crate::runner::host::Contained,
    next_id: impl FnOnce() -> String,
) -> Result<(RunReport, RunState), UpstrokeError> {
    super::coordinator::run_harness_inner_with_id(opts, harness, runner, contained, next_id)
}

fn resume(opts: &ResumeOptions) -> Result<RunReport, UpstrokeError> {
    super::resume(opts)
}

fn resume_with(
    opts: &ResumeOptions,
    adapters: &dyn AdapterSource,
) -> Result<RunReport, UpstrokeError> {
    super::resume_with(opts, adapters)
}

fn resume_harness(opts: &ResumeOptions, harness: &Harness<'_>) -> Result<RunReport, UpstrokeError> {
    super::resume_harness(opts, harness)
}

fn resume_contained(
    opts: &ResumeOptions,
    harness: &Harness<'_>,
    runner: &dyn crate::runner::Runner,
    contain: impl FnOnce() -> Result<crate::runner::host::Contained, UpstrokeError>,
) -> Result<RunReport, UpstrokeError> {
    super::resume::resume_contained(opts, harness, runner, contain)
}

fn submit_answer(
    repo_root: &Path,
    wanted: &str,
    reply: crate::answer::Reply,
) -> Result<crate::answer::Answered, UpstrokeError> {
    crate::answer::answer(repo_root, wanted, reply)
}

fn write_question_file(dir: &Path, record: &QuestionRecord) -> Result<(), UpstrokeError> {
    interaction::write_question(dir, record)
}

fn write_answer_file(
    dir: &Path,
    id: &QuestionId,
    record: &interaction::AnswerRecord,
) -> Result<interaction::AnswerPublication, UpstrokeError> {
    interaction::write_answer(dir, id, record)
}

fn connect_run_with<'a>(
    opts: &crate::connect::ConnectOptions,
    adapters: &dyn AdapterSource,
    ids: impl IntoIterator<Item = &'a str>,
) -> Result<crate::connect::ConnectReport, UpstrokeError> {
    crate::connect::run_with(opts, adapters, ids)
}

fn workspace_prepared_pin_target(
    workspace: &Workspace,
    pin_ref: &str,
) -> Result<Option<String>, UpstrokeError> {
    workspace.prepared_pin_target(pin_ref)
}

fn fs_write(path: impl AsRef<Path>, contents: impl AsRef<[u8]>) -> std::io::Result<()> {
    fs::write(path, contents)
}

fn fs_create_dir(path: impl AsRef<Path>) -> std::io::Result<()> {
    fs::create_dir(path)
}

fn fs_create_dir_all(path: impl AsRef<Path>) -> std::io::Result<()> {
    fs::create_dir_all(path)
}

fn fs_remove_file(path: impl AsRef<Path>) -> std::io::Result<()> {
    fs::remove_file(path)
}

fn fs_remove_dir(path: impl AsRef<Path>) -> std::io::Result<()> {
    fs::remove_dir(path)
}

fn fs_remove_dir_all(path: impl AsRef<Path>) -> std::io::Result<()> {
    fs::remove_dir_all(path)
}

fn fs_rename(from: impl AsRef<Path>, to: impl AsRef<Path>) -> std::io::Result<()> {
    fs::rename(from, to)
}

fn fs_copy(from: impl AsRef<Path>, to: impl AsRef<Path>) -> std::io::Result<u64> {
    fs::copy(from, to)
}

fn fs_set_permissions(path: impl AsRef<Path>, perm: fs::Permissions) -> std::io::Result<()> {
    fs::set_permissions(path, perm)
}

#[cfg(unix)]
fn fs_symlink(original: impl AsRef<Path>, link: impl AsRef<Path>) -> std::io::Result<()> {
    std::os::unix::fs::symlink(original, link)
}

fn fs_create_file(path: impl AsRef<Path>) -> std::io::Result<fs::File> {
    fs::File::create(path)
}

fn write_all_to<W: std::io::Write>(writer: &mut W, bytes: &[u8]) -> std::io::Result<()> {
    writer.write_all(bytes)
}

fn flush_writer<W: std::io::Write>(writer: &mut W) -> std::io::Result<()> {
    writer.flush()
}

#[cfg(unix)]
fn open_directory_nofollow(path: &Path) -> std::io::Result<fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(path)
}

#[cfg(unix)]
fn open_fifo_read_write(path: &Path) -> std::io::Result<fs::File> {
    let mut options = fs::OpenOptions::new();
    options.read(true).write(true).open(path)
}

#[cfg(windows)]
fn open_read_share_read(path: &Path) -> fs::File {
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_SHARE_READ: u32 = 1;
    fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(path)
        .expect("the file, held open")
}

struct TestCommand(Command);

impl TestCommand {
    fn new(program: impl AsRef<std::ffi::OsStr>) -> Self {
        Self(Command::new(program))
    }

    fn arg(&mut self, arg: impl AsRef<std::ffi::OsStr>) -> &mut Self {
        self.0.arg(arg);
        self
    }

    fn args<I, S>(&mut self, args: I) -> &mut Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<std::ffi::OsStr>,
    {
        self.0.args(args);
        self
    }

    fn env(
        &mut self,
        key: impl AsRef<std::ffi::OsStr>,
        val: impl AsRef<std::ffi::OsStr>,
    ) -> &mut Self {
        self.0.env(key, val);
        self
    }

    fn env_remove(&mut self, key: impl AsRef<std::ffi::OsStr>) -> &mut Self {
        self.0.env_remove(key);
        self
    }

    #[cfg(unix)]
    fn current_dir(&mut self, dir: impl AsRef<Path>) -> &mut Self {
        self.0.current_dir(dir);
        self
    }

    fn stdout(&mut self, cfg: impl Into<std::process::Stdio>) -> &mut Self {
        self.0.stdout(cfg);
        self
    }

    fn stderr(&mut self, cfg: impl Into<std::process::Stdio>) -> &mut Self {
        self.0.stderr(cfg);
        self
    }

    fn status(&mut self) -> std::io::Result<std::process::ExitStatus> {
        self.0.status()
    }

    fn output(&mut self) -> std::io::Result<std::process::Output> {
        self.0.output()
    }

    fn spawn(&mut self) -> std::io::Result<std::process::Child> {
        self.0.spawn()
    }
}

/// G7's native HOST acceptance record entrypoint; body lives in [`acceptance`].
/// Retained at `engine::tests::host_acceptance_record` because CI and
/// `effects::tests::ci_model` select it by exact path.
#[test]
#[ignore = "native host acceptance record: run only by CI's capture step in build-tests-*,             which selects it by its exact name immediately after building the test archive             (ahead of the test shards)"]
fn host_acceptance_record() {
    acceptance::run_host_acceptance_record();
}

/// G7's native CONTAINER acceptance record entrypoint; body lives in [`acceptance`].
/// Retained at `engine::tests::container_acceptance_record` because platform
/// capture scripts select it by exact path.
#[test]
#[ignore = "native container acceptance record: run only by the platform capture recipes, which             select it by its exact name with a reachable Docker daemon and the image named by             UPSTROKE_CONTAINER_ACCEPTANCE_IMAGE"]
fn container_acceptance_record() {
    acceptance::run_container_acceptance_record();
}

#[derive(Clone, Copy, PartialEq)]
enum Effect {
    EditFile,

    EditTest,

    LargeEdit,

    OpaqueEdit,

    IgnoredGateInput,

    FrozenCandidate,

    JamCleanupAfterReview,

    LargeEditQuestionWriteFailure,

    NoEdit,

    SpawnError,

    Error,

    RateLimited,

    AskQuestion,

    Exit,
}

const CRASH_EXIT_CODE: i32 = 42;

#[derive(Clone, Copy, PartialEq)]
enum ReviewBehavior {
    Pass,
    Fail,

    Unparseable,

    RateLimited,

    SpawnError,

    NeedsHuman,
}

struct FakeAdapter {
    id: &'static str,
    effects: Vec<Effect>,
    reviews: Vec<ReviewBehavior>,

    probe_error: Option<&'static str>,

    reports_cost: bool,

    worker_rate_limit: &'static str,

    worker_rate_limits: Vec<&'static str>,

    worker_limit_on_stderr: Option<&'static str>,

    worker_limit_result: &'static str,

    review_limit_on_stderr: Option<&'static str>,

    review_limit_result: &'static str,
    calls: Mutex<Calls>,
    role_probe: Option<RoleProbe>,
}

const FIVE_HOUR_LIMIT_REACHED: &str = "5-hour limit reached";

const CLAUDE_REQUEST_FAILED: &str =
    r#"{"type":"result","is_error":true,"result":"request failed","session_id":"s-limit"}"#;

const CLAUDE_UNRELATED_RESET: &str = r#"{"type":"result","is_error":true,"result":"MCP cache resets 9am (UTC)","session_id":"s-limit"}"#;

const CLAUDE_REVIEW_REQUEST_FAILED: &str = r#"{"type":"result","is_error":true,"result":"request failed","session_id":"fake-review-session","fake":"UPSTROKE-FAKE-REVIEW"}"#;

#[derive(Default)]
struct Calls {
    worker: usize,
    review: usize,
    review_spawn_failures: usize,
    runs: Vec<RecordedRun>,
    review_snapshots: Vec<(String, String)>,
}

#[derive(Clone)]
struct RecordedRun {
    model: String,
    resume: Option<String>,
    prompt: String,
}

const REVIEW_MARKER: &str = "UPSTROKE-FAKE-REVIEW";

impl FakeAdapter {
    fn new(effects: Vec<Effect>, reviews: Vec<ReviewBehavior>) -> Self {
        Self {
            id: "claude-code",
            effects,
            reviews,
            probe_error: None,
            reports_cost: true,
            worker_rate_limit: FIVE_HOUR_LIMIT_REACHED,
            worker_rate_limits: Vec::new(),
            worker_limit_on_stderr: None,
            worker_limit_result: CLAUDE_REQUEST_FAILED,
            review_limit_on_stderr: None,
            review_limit_result: CLAUDE_REVIEW_REQUEST_FAILED,
            calls: Mutex::new(Calls::default()),
            role_probe: None,
        }
    }

    fn copilot(reviews: Vec<ReviewBehavior>) -> Self {
        Self {
            id: "copilot",
            effects: Vec::new(),
            reviews,
            probe_error: None,
            reports_cost: true,
            worker_rate_limit: FIVE_HOUR_LIMIT_REACHED,
            worker_rate_limits: Vec::new(),
            worker_limit_on_stderr: None,
            worker_limit_result: CLAUDE_REQUEST_FAILED,
            review_limit_on_stderr: None,
            review_limit_result: CLAUDE_REVIEW_REQUEST_FAILED,
            calls: Mutex::new(Calls::default()),
            role_probe: None,
        }
    }

    fn probing(mut self, probe: RoleProbe) -> Self {
        self.role_probe = Some(probe);
        self
    }

    fn broken(mut self, message: &'static str) -> Self {
        self.probe_error = Some(message);
        self
    }

    fn unpriced(mut self) -> Self {
        self.reports_cost = false;
        self
    }

    fn runs(&self) -> Vec<RecordedRun> {
        self.calls
            .lock()
            .map(|c| c.runs.clone())
            .unwrap_or_default()
    }

    fn reviews_run(&self) -> usize {
        self.calls.lock().map(|c| c.review).unwrap_or_default()
    }

    fn review_spawn_failures(&self) -> usize {
        self.calls
            .lock()
            .map(|c| c.review_spawn_failures)
            .unwrap_or_default()
    }

    fn review_snapshots(&self) -> Vec<(String, String)> {
        self.calls
            .lock()
            .map(|calls| calls.review_snapshots.clone())
            .unwrap_or_default()
    }
}

fn fake(effect: Effect) -> FakeSource {
    source(vec![effect], vec![ReviewBehavior::Pass])
}

fn source(effects: Vec<Effect>, reviews: Vec<ReviewBehavior>) -> FakeSource {
    FakeSource {
        adapter: FakeAdapter::new(effects, reviews),
        copilot: None,
    }
}

fn cross_vendor(
    effects: Vec<Effect>,
    reviews: Vec<ReviewBehavior>,
    second: Vec<ReviewBehavior>,
) -> FakeSource {
    FakeSource {
        adapter: FakeAdapter::new(effects, reviews),
        copilot: Some(FakeAdapter::copilot(second)),
    }
}

fn scripted<T: Copy>(script: &[T], index: usize, fallback: T) -> T {
    script
        .get(index)
        .copied()
        .or_else(|| script.last().copied())
        .unwrap_or(fallback)
}

impl AgentAdapter for FakeAdapter {
    fn id(&self) -> &'static str {
        self.id
    }

    fn probe(&self, _runner: &dyn crate::runner::Runner) -> Result<Caps, UpstrokeError> {
        if let Some(message) = self.probe_error {
            return Err(UpstrokeError::Agent {
                message: message.to_owned(),
            });
        }
        Ok(Caps {
            version: "0.0.0-fake".to_owned(),
            json_output: true,
            session_resume: true,
            cost_reporting: true,
            read_only_mode: true,
            acp: false,
            model_list: false,
        })
    }

    fn build(&self, run: &TaskRun) -> Result<CommandSpec, UpstrokeError> {
        if run.profile.permissions == PermissionMode::ReadOnly {
            let effect = self
                .calls
                .lock()
                .map(|calls| {
                    scripted(
                        &self.effects,
                        calls.worker.saturating_sub(1),
                        Effect::EditFile,
                    )
                })
                .unwrap_or(Effect::EditFile);
            let behavior = {
                let mut calls = self.calls.lock().map_err(|_| UpstrokeError::Agent {
                    message: "fake adapter lock poisoned".to_owned(),
                })?;
                let index = calls.review + calls.review_spawn_failures;
                let behavior = scripted(&self.reviews, index, ReviewBehavior::Pass);
                if behavior == ReviewBehavior::SpawnError {
                    calls.review_spawn_failures += 1;
                }
                behavior
            };
            if behavior == ReviewBehavior::SpawnError {
                return Ok(CommandSpec::new(
                    run.workspace
                        .join("missing-reviewer-executable")
                        .to_string_lossy(),
                ));
            }
            if effect == Effect::FrozenCandidate {
                let tree = Command::new("git")
                    .arg("-C")
                    .arg(&run.workspace)
                    .args(["rev-parse", "HEAD^{tree}"])
                    .output()
                    .map_err(|e| UpstrokeError::Agent {
                        message: format!("fake could not inspect reviewer tree: {e}"),
                    })?;
                if !tree.status.success() {
                    return Err(UpstrokeError::Agent {
                        message: format!(
                            "fake could not inspect reviewer tree: {}",
                            String::from_utf8_lossy(&tree.stderr).trim()
                        ),
                    });
                }
                let contents =
                    fs::read_to_string(run.workspace.join("agent-output.txt")).map_err(|e| {
                        UpstrokeError::Agent {
                            message: format!("fake could not inspect reviewer candidate: {e}"),
                        }
                    })?;
                self.calls
                    .lock()
                    .map_err(|_| UpstrokeError::Agent {
                        message: "fake adapter lock poisoned".to_owned(),
                    })?
                    .review_snapshots
                    .push((
                        String::from_utf8_lossy(&tree.stdout).trim().to_owned(),
                        contents,
                    ));
            }
            if effect == Effect::JamCleanupAfterReview {
                let common = Command::new("git")
                    .arg("-C")
                    .arg(&run.workspace)
                    .args(["rev-parse", "--git-common-dir"])
                    .output()
                    .map_err(|e| UpstrokeError::Agent {
                        message: format!("fake could not inspect git common dir: {e}"),
                    })?;
                if !common.status.success() {
                    return Err(UpstrokeError::Agent {
                        message: format!(
                            "fake could not inspect git common dir: {}",
                            String::from_utf8_lossy(&common.stderr).trim()
                        ),
                    });
                }
                let common = PathBuf::from(String::from_utf8_lossy(&common.stdout).trim());
                let common = if common.is_absolute() {
                    common
                } else {
                    run.workspace.join(common)
                };
                fs::write(common.join("index.lock"), "jam\n").map_err(|e| {
                    UpstrokeError::Agent {
                        message: format!("fake could not jam cleanup: {e}"),
                    }
                })?;
            }

            if let Some(probe) = &self.role_probe {
                return Ok(probe.reviewer.clone());
            }
            if let (ReviewBehavior::RateLimited, Some(limit)) =
                (behavior, self.review_limit_on_stderr)
            {
                return Ok(limit_on_stderr_spec(self.review_limit_result, limit));
            }
            return Ok(shell_spec(&format!("echo {REVIEW_MARKER}")));
        }
        let index = {
            let mut calls = self.calls.lock().map_err(|_| UpstrokeError::Agent {
                message: "fake adapter lock poisoned".to_owned(),
            })?;
            let index = calls.worker;
            calls.worker += 1;
            calls.runs.push(RecordedRun {
                model: run.profile.model.clone(),
                resume: run.resume_session.clone(),
                prompt: run.prompt.clone(),
            });
            index
        };
        let edit: Option<(&str, String)> = match scripted(&self.effects, index, Effect::EditFile) {
            Effect::Exit => {
                let _ = fs::write(
                    run.workspace.join("agent-output.txt"),
                    "half-written by an agent that never came back\n",
                );
                std::process::exit(CRASH_EXIT_CODE);
            }
            Effect::EditFile
            | Effect::AskQuestion
            | Effect::JamCleanupAfterReview
            | Effect::FrozenCandidate => {
                let marker = run.workspace.join("agent-output.txt");
                let previous = fs::read_to_string(&marker).unwrap_or_default();
                Some(("agent-output.txt", format!("{previous}edited: {index}\n")))
            }
            Effect::EditTest => Some((
                "widget_test.rs",
                "#[test]\nfn widget_works() {\n    assert!(true);\n}\n".to_owned(),
            )),
            Effect::LargeEdit | Effect::LargeEditQuestionWriteFailure => Some((
                "large-agent-output.txt",
                "x".repeat(review::MAX_DIFF_BYTES + 1),
            )),
            Effect::OpaqueEdit => Some(("opaque-agent-output.bin", "\0hidden bytes".to_owned())),
            Effect::IgnoredGateInput => {
                fs::write(run.workspace.join(".gitignore"), "ignored.flag\n").map_err(|e| {
                    UpstrokeError::Agent {
                        message: format!("fake ignore rule failed: {e}"),
                    }
                })?;
                fs::write(run.workspace.join("ignored.flag"), "gate-only input\n").map_err(
                    |e| UpstrokeError::Agent {
                        message: format!("fake ignored input failed: {e}"),
                    },
                )?;
                Some(("agent-output.txt", "reviewed edit\n".to_owned()))
            }
            Effect::SpawnError => {
                return Ok(CommandSpec::new(
                    run.workspace
                        .join("missing-worker-executable")
                        .to_string_lossy(),
                ));
            }
            Effect::NoEdit | Effect::Error | Effect::RateLimited => None,
        };
        if let Some((name, content)) = edit {
            fs::write(run.workspace.join(name), content).map_err(|e| UpstrokeError::Agent {
                message: format!("fake edit failed: {e}"),
            })?;
        }
        if scripted(&self.effects, index, Effect::EditFile) == Effect::LargeEditQuestionWriteFailure
        {
            let run_id =
                rundir::latest_run(&run.workspace).ok_or_else(|| UpstrokeError::Agent {
                    message: "fake could not find the active run".to_owned(),
                })?;
            let questions = rundir::public_dir(&run.workspace, &run_id).join("questions");
            fs::remove_dir(&questions).map_err(|e| UpstrokeError::Agent {
                message: format!("fake could not remove questions directory: {e}"),
            })?;
            fs::write(&questions, "not a directory\n").map_err(|e| UpstrokeError::Agent {
                message: format!("fake could not block question writes: {e}"),
            })?;
        }
        if let Some(probe) = &self.role_probe {
            probe.read_as_the_operator_does(&run.workspace);
            return Ok(probe.worker.clone());
        }
        if let (Effect::RateLimited, Some(limit)) = (
            scripted(&self.effects, index, Effect::EditFile),
            self.worker_limit_on_stderr,
        ) {
            return Ok(limit_on_stderr_spec(self.worker_limit_result, limit));
        }
        Ok(shell_spec("exit 0"))
    }

    fn materialize_permissions(
        &self,
        profile: &WorkerProfile,
        gate_cmds: &[String],
        dir: &Path,
        stem: &str,
    ) -> Result<Option<PathBuf>, UpstrokeError> {
        crate::agent::claude::ClaudeCodeAdapter
            .materialize_permissions(profile, gate_cmds, dir, stem)
    }

    fn parse(&self, out: &ProcessOutput) -> Result<Outcome, UpstrokeError> {
        if out.stdout.contains(REVIEW_MARKER) {
            let index = {
                let mut calls = self.calls.lock().map_err(|_| UpstrokeError::Agent {
                    message: "fake adapter lock poisoned".to_owned(),
                })?;
                let index = calls.review + calls.review_spawn_failures;
                calls.review += 1;
                index
            };
            let behavior = scripted(&self.reviews, index, ReviewBehavior::Pass);
            if behavior == ReviewBehavior::RateLimited && self.review_limit_on_stderr.is_some() {
                return crate::agent::claude::ClaudeCodeAdapter.parse(out);
            }
            if behavior == ReviewBehavior::RateLimited {
                return Ok(fake_outcome(
                    OutcomeStatus::RateLimited,
                    Some("5-hour limit reached".to_owned()),
                    "fake-review-session",
                    Some(0.0),
                    out.duration,
                ));
            }
            let answer = match behavior {
                ReviewBehavior::Pass => {
                    "```json\n{\"pass\": true, \"reasons\": [\"meets the acceptance \
                         criteria\"], \"required_changes\": []}\n```"
                }
                ReviewBehavior::Fail => {
                    "```json\n{\"pass\": false, \"reasons\": [\"no error handling for \
                         empty input\"], \"required_changes\": \
                         [\"handle the empty-input case\"]}\n```"
                }
                ReviewBehavior::NeedsHuman => {
                    "```json\n{\"pass\": false, \"reasons\": [\"the acceptance criteria \
                         contradict the API contract\"], \"needs_human\": true}\n```"
                }
                ReviewBehavior::Unparseable => "Looks fine to me, ship it.",
                ReviewBehavior::RateLimited => unreachable!("handled above"),
                ReviewBehavior::SpawnError => unreachable!("handled during command build"),
            };
            return Ok(fake_outcome(
                OutcomeStatus::Completed,
                Some(answer.to_owned()),
                "fake-review-session",
                self.reports_cost.then_some(0.05),
                out.duration,
            ));
        }

        let index = self
            .calls
            .lock()
            .map(|c| c.worker.saturating_sub(1))
            .unwrap_or(0);
        let effect = scripted(&self.effects, index, Effect::EditFile);
        if effect == Effect::RateLimited && self.worker_limit_on_stderr.is_some() {
            return crate::agent::claude::ClaudeCodeAdapter.parse(out);
        }
        let status = match effect {
            Effect::Error => OutcomeStatus::AgentError,
            Effect::RateLimited => OutcomeStatus::RateLimited,

            Effect::EditFile
            | Effect::EditTest
            | Effect::LargeEdit
            | Effect::OpaqueEdit
            | Effect::IgnoredGateInput
            | Effect::FrozenCandidate
            | Effect::JamCleanupAfterReview
            | Effect::LargeEditQuestionWriteFailure
            | Effect::NoEdit
            | Effect::AskQuestion
            | Effect::SpawnError
            | Effect::Exit => OutcomeStatus::Completed,
        };
        let detail = match effect {
            Effect::Error => Some("fake adapter error detail".to_owned()),
            Effect::RateLimited => {
                Some(scripted(&self.worker_rate_limits, index, self.worker_rate_limit).to_owned())
            }
            Effect::AskQuestion => Some(
                "I made a start but stopped.\nUPSTROKE-QUESTION: should cursors be opaque or \
                     signed?"
                    .to_owned(),
            ),
            _ => None,
        };
        let mut outcome = fake_outcome(
            status,
            detail,
            &format!("s{index}"),
            Some(0.01),
            out.duration,
        );
        outcome.usage = Some(Usage::default());
        Ok(outcome)
    }
}

fn fake_outcome(
    status: OutcomeStatus,
    detail: Option<String>,
    session: &str,
    cost_usd: Option<f64>,
    duration: Duration,
) -> Outcome {
    Outcome {
        status,
        diff: String::new(),
        detail,
        session_id: Some(session.to_owned()),
        usage: None,
        cost_usd,
        transcript_path: PathBuf::new(),
        duration,
    }
}

struct FakeSource {
    adapter: FakeAdapter,

    copilot: Option<FakeAdapter>,
}

impl FakeSource {
    fn copilot(&self) -> &FakeAdapter {
        self.copilot.as_ref().expect("this source has a copilot")
    }

    fn probing_with(mut self, probe: RoleProbe) -> Self {
        self.adapter = self.adapter.probing(probe);
        self
    }
}

impl AdapterSource for FakeSource {
    fn get(&self, id: &str) -> Option<&dyn AgentAdapter> {
        if id == self.adapter.id {
            return Some(&self.adapter as &dyn AgentAdapter);
        }
        self.copilot
            .as_ref()
            .filter(|a| a.id == id)
            .map(|a| a as &dyn AgentAdapter)
    }
}

struct ScriptedAnswers {
    answers: Mutex<std::collections::VecDeque<Answer>>,
}

impl ScriptedAnswers {
    fn new(answers: Vec<Answer>) -> Self {
        Self {
            answers: Mutex::new(answers.into()),
        }
    }
}

impl AnswerSource for ScriptedAnswers {
    fn id(&self) -> &'static str {
        "scripted"
    }

    fn resolve(&self, _question: &Question) -> Result<Answer, UpstrokeError> {
        Ok(self
            .answers
            .lock()
            .ok()
            .and_then(|mut a| a.pop_front())
            .unwrap_or(Answer::Unanswered))
    }
}

#[derive(Default)]
struct RecordingSleeper {
    waits: Mutex<Vec<Duration>>,
}

impl Sleeper for RecordingSleeper {
    fn sleep(&self, duration: Duration) {
        if let Ok(mut waits) = self.waits.lock() {
            waits.push(duration);
        }
    }
}

impl RecordingSleeper {
    fn waits(&self) -> Vec<Duration> {
        self.waits.lock().map(|w| w.clone()).unwrap_or_default()
    }
}

fn shell_spec(script: &str) -> CommandSpec {
    crate::gates::ShellKind::native().spec(script)
}

fn limit_on_stderr_spec(result: &str, limit: &str) -> CommandSpec {
    // The JSON result on stdout, the limit on stderr, then a failing
    // exit, spelled with what both shells `shell_spec` picks share:
    // `echo`, `>&2` and `&&`. The `printf '…'; …` spelling this
    // replaces was `sh`'s alone, and under `cmd /C` the missing
    // `printf` made the attempt an agent error that parked the task.
    // There is no blank before `>&2` or `&&`, so `cmd` writes no
    // trailing one; its CRLF line ends change neither the JSON nor
    // the reset the parser reads. `echo_operand` says why each text
    // is still quoted per shell.
    shell_spec(&format!(
        "echo {}&& echo {}>&2&& exit 1",
        echo_operand(result),
        echo_operand(limit)
    ))
}

/// `text` as one operand of `echo` in the shell `shell_spec` picks, so that
/// `cmd /C` and `sh -c` print the same line. `cmd`'s `echo` prints every
/// character it is given, quotes included, and reads none of `sh`'s escapes,
/// so `cmd` gets the text bare. `sh` reads a bare `"` as quoting, `(` and `)`
/// as syntax and `{a,b}` as a brace expansion, so it gets the text in double
/// quotes with each `"` escaped. A JSON result needs its quotes and a limit
/// message its ` (UTC)`, so no one spelling serves both. The refused
/// characters are the ones that would still differ: `cmd` reads `^ & | < > %`
/// even in a bare `echo`, `sh` expands `$` and `` ` `` inside double quotes,
/// its `echo` may read `\` as an escape, and `cmd` writes in the console's
/// code page rather than UTF-8.
fn echo_operand(text: &str) -> String {
    assert!(
        text.is_ascii() && !text.contains(['^', '&', '|', '<', '>', '%', '$', '`', '\\']),
        "{text:?} holds a character `cmd` and `sh` would not echo alike"
    );
    if matches!(
        crate::gates::ShellKind::native(),
        crate::gates::ShellKind::Cmd
    ) {
        text.to_owned()
    } else {
        format!("\"{}\"", text.replace('"', "\\\""))
    }
}

fn git_in(repo: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .output()
        .expect("run git");
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn candidate_mutation_marker(repo: &Path) -> PathBuf {
    let name = repo
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "repo".to_owned());
    repo.with_file_name(format!("{name}-candidate-mutation.txt"))
}

fn mutate_index_after_candidate_capture(
    workspace: &Workspace,
    candidate: &crate::workspace::CapturedCandidate,
) -> Result<(), UpstrokeError> {
    fs::write(
        workspace.root().join("agent-output.txt"),
        "tampered after capture\n",
    )
    .map_err(|error| UpstrokeError::Git {
        message: format!("test could not mutate the captured worktree: {error}"),
    })?;
    let add = Command::new("git")
        .arg("-C")
        .arg(workspace.root())
        .args(["add", "-A"])
        .output()
        .map_err(|error| UpstrokeError::Git {
            message: format!("test could not stage its post-capture mutation: {error}"),
        })?;
    if !add.status.success() {
        return Err(UpstrokeError::Git {
            message: format!(
                "test could not stage its post-capture mutation: {}",
                String::from_utf8_lossy(&add.stderr).trim()
            ),
        });
    }
    let tampered_tree = Command::new("git")
        .arg("-C")
        .arg(workspace.root())
        .arg("write-tree")
        .output()
        .map_err(|error| UpstrokeError::Git {
            message: format!("test could not inspect its post-capture tree: {error}"),
        })?;
    if !tampered_tree.status.success() {
        return Err(UpstrokeError::Git {
            message: format!(
                "test could not inspect its post-capture tree: {}",
                String::from_utf8_lossy(&tampered_tree.stderr).trim()
            ),
        });
    }
    let tampered_tree = String::from_utf8_lossy(&tampered_tree.stdout)
        .trim()
        .to_owned();
    if tampered_tree == candidate.tree_oid {
        return Err(UpstrokeError::Git {
            message: "test post-capture mutation did not change the staged tree".to_owned(),
        });
    }
    fs::write(
        candidate_mutation_marker(workspace.root()),
        format!(
            "{}\n{}\n{tampered_tree}\n",
            candidate.parent_oid, candidate.tree_oid
        ),
    )
    .map_err(|error| UpstrokeError::Git {
        message: format!("test could not record its capture identities: {error}"),
    })
}

/// A scratch tree this test owns, without a repository in it, guarded by the
/// token that authorises its deletion.
///
/// **Bind the guard to a live local**: `let _ = temp_engine_scratch("x")`
/// drops it at the end of that statement and deletes the fixture.
fn temp_engine_scratch(tag: &str) -> ScratchTree {
    let parent = std::env::temp_dir();
    match crate::rundir::scratch_tree::acquire(&parent, tag) {
        Ok(tree) => tree,
        Err(refusal) => panic!(
            "a scratch tree for `{tag}` under {}: {refusal:?}",
            parent.display()
        ),
    }
}

/// A git repository in a scratch tree this test owns, guarded by the token
/// that authorises the tree's deletion.
///
/// The helper here built `temp_dir()/upstroke-engine-<tag>-<pid>` and
/// pre-cleaned it with a discarded `remove_dir_all` before it had any claim on
/// the name, then returned a root nothing reclaimed
/// (`PR64-CLEANUP-003-SCRATCH-PRECLEAN`, `PR7-SCRATCH-FIXTURE-LEAK`).
/// `acquire` refuses an occupied root rather than emptying it, keys on a ULID
/// no recycled pid can supply, and reclaims on drop.
///
/// # The repository is a CHILD of the tree, not the tree itself
///
/// [`private_root_for`] puts a run's private half at
/// `<repo>-home`, a **sibling** of the repository, because the design keeps
/// the two halves apart (`DESIGN.md` §15, and
/// `agent_authored_files_land_outside_the_workspace`). A repository that was
/// the tree root would therefore put its private half beside the tree, where
/// no guard reaches it -- measured at 159 surviving `…-home` directories in
/// one green suite run. As a child, both halves are inside the guarded tree.
///
/// **Bind the guard to a live local**: `let (_tree, repo) = …` keeps the tree
/// for the rest of the scope; dropping the guard deletes the repository.
fn temp_engine_repo(tag: &str) -> (ScratchTree, PathBuf) {
    let parent = std::env::temp_dir();
    let tree = match crate::rundir::scratch_tree::acquire(&parent, tag) {
        Ok(tree) => tree,
        Err(refusal) => panic!(
            "a scratch tree for `{tag}` under {}: {refusal:?}",
            parent.display()
        ),
    };
    let dir = tree.path().join("repo");
    fs::create_dir(&dir).expect("the repository, a child of the guarded tree");
    git_in(&dir, &["init", "-q", "-b", "main"]);
    git_in(&dir, &["config", "user.email", "test@upstroke.local"]);
    git_in(&dir, &["config", "user.name", "upstroke tests"]);
    git_in(&dir, &["config", "maintenance.auto", "false"]);
    fs::write(dir.join("README.md"), "seed\n").expect("seed");
    fs::write(
        dir.join("plan.md"),
        "## Implement the widget\n<!-- upstroke: id=t1 depends= -->\nMake it.\n\n\
             ## Document the widget\n<!-- upstroke: id=t2 depends=t1 -->\nWrite it up.\n",
    )
    .expect("plan");
    git_in(&dir, &["add", "-A"]);
    git_in(&dir, &["commit", "-q", "-m", "seed"]);
    (tree, dir)
}

fn seed(repo: &Path, plan: &str, config: Option<&str>) {
    fs::write(repo.join("plan.md"), plan).expect("plan");
    if let Some(config) = config {
        fs::write(repo.join("upstroke.toml"), config).expect("config");
    }
    git_in(repo, &["add", "-A"]);
    git_in(repo, &["commit", "-q", "-m", "fixture"]);
}

fn options(repo: &Path) -> RunOptions {
    let mut opts = RunOptions::new(repo.join("plan.md"), repo.to_path_buf());
    opts.pools_path = Some(no_pools());
    opts.attempt_timeout = Duration::from_secs(60);

    opts.defer_backoff = Duration::ZERO;
    opts.wait_on_block = Some(Duration::ZERO);
    opts.private_root = Some(private_root_for(repo));
    opts.legacy_writer = true;
    opts
}

fn no_pools() -> PathBuf {
    /// The tree and the file, held together so the tree outlives every
    /// reader. The root was `temp_dir()/upstroke-engine-nopools-<pid>`,
    /// created and never removed (`PR7-SCRATCH-FIXTURE-LEAK`); it is
    /// process-wide because every test here reads it.
    struct Shared {
        _tree: ScratchTree,
        path: PathBuf,
    }

    static SHARED: OnceLock<Shared> = OnceLock::new();
    SHARED
        .get_or_init(|| {
            let tree = temp_engine_scratch("engine-nopools");
            let path = tree.path().join("pools.toml");
            fs::write(
                &path,
                "# no pools
",
            )
            .expect("empty pools file");
            Shared { _tree: tree, path }
        })
        .path
        .clone()
}

/// The run's private half: a **sibling** of the repository, as the design keeps
/// the two apart, and a fixed name rather than `<repo>-home`.
///
/// The repository is a child of its own guarded tree ([`temp_engine_repo`]), so
/// a sibling of it is inside that tree and no second fixture can collide on the
/// name. Four characters rather than nine matter because this segment is in the
/// deepest path the suite builds and Windows refuses a `$GIT_DIR` past 220
/// characters; `rundir::scratch_tree`'s `NAME_ENTROPY` records the whole budget.
fn private_root_for(repo: &Path) -> PathBuf {
    repo.with_file_name("home")
}

fn resume_options(repo: &Path, run_id: &str) -> ResumeOptions {
    let mut opts = ResumeOptions::new(run_id.to_owned(), repo.to_path_buf());
    opts.pools_path = Some(no_pools());
    opts.attempt_timeout = Duration::from_secs(60);
    opts.defer_backoff = Duration::ZERO;
    opts.wait_on_block = Some(Duration::ZERO);
    opts.private_root = Some(private_root_for(repo));
    opts
}

fn paths_of(repo: &Path, run_id: &str) -> RunPaths {
    RunPaths::with_private_root(repo, run_id, &private_root_for(repo))
}

fn committed(report: &RunReport, id: &str) -> bool {
    report
        .tasks
        .iter()
        .any(|t| t.id == id && matches!(t.status, TaskRunStatus::Committed { .. }))
}

fn task<'a>(report: &'a RunReport, id: &str) -> &'a TaskReport {
    report
        .tasks
        .iter()
        .find(|t| t.id == id)
        .unwrap_or_else(|| panic!("no task `{id}` in {report:?}"))
}

#[derive(Default)]
struct FailTheThirdLegacyAppend {
    entered: u32,
}

impl crate::events::log::EventHooks for FailTheThirdLegacyAppend {
    fn point(
        &mut self,
        site: EventSite,
        point: crate::topology::effects::SubEffectPoint,
        mode: crate::topology::effects::InjectionMode,
    ) -> crate::topology::effects::Injection {
        use crate::topology::effects::{Injection, InjectionMode, SubEffectPoint};
        if site != EventSite::LegacyAppend
            || point != SubEffectPoint::Written
            || mode != InjectionMode::ErrorReturn
        {
            return Injection::Proceed;
        }
        self.entered += 1;
        if self.entered == 3 {
            Injection::Error
        } else {
            Injection::Proceed
        }
    }
}

fn fail_the_third_legacy_append() -> Box<dyn crate::events::log::EventHooks> {
    Box::<FailTheThirdLegacyAppend>::default()
}

const FRONTIER_AUTH_PLAN: &str = "## Rotate the signing key\n\
         <!-- upstroke: id=t1 kind=implement depends= tier=frontier paths=src/auth/** -->\n\
         Rotate it.\n";

const SECOND_OPINION_CONFIG: &str = "[routing]\n\
         implement = { chain = [\"frontier\"], attempts_per = 1 }\n\n\
         [[routing.overrides]]\n\
         paths = [\"src/auth/**\"]\n\
         second_opinion = \"different-vendor\"\n";

const FRONTIER_ONLY_CONFIG: &str =
    "[routing]\nimplement = { chain = [\"frontier\"], attempts_per = 1 }\n";

fn cross_vendor_opts(repo: &Path) -> RunOptions {
    let mut opts = options(repo);
    opts.config_path = Some(repo.join("upstroke.toml"));
    opts
}

fn worktree_lock_path(repo: &Path) -> PathBuf {
    Workspace::open(repo)
        .expect("workspace")
        .worktree_git_dir()
        .expect("worktree git dir")
        .join("upstroke-worktree.lock")
}

fn replay_of(repo: &Path, run_id: &str) -> crate::status::Status {
    crate::status::load(repo, Some(run_id)).expect("the run reads back")
}

fn legacy_status(status: &crate::status::Status) -> &crate::status::RunStatus {
    match status {
        crate::status::Status::Legacy(run) => run.as_ref(),
        crate::status::Status::Topology(run) => {
            panic!(
                "run `{}` read back as schema 4, not as a legacy run",
                run.run_id
            )
        }
    }
}

struct Scenario {
    name: &'static str,
    config: &'static str,

    plan: Option<&'static str>,
    effects: Vec<Effect>,
    reviews: Vec<ReviewBehavior>,

    second_opinion: Option<Vec<ReviewBehavior>>,
    answers: Vec<Answer>,
}

impl Scenario {
    fn new(name: &'static str, config: &'static str, effects: Vec<Effect>) -> Self {
        Self {
            name,
            config,
            plan: None,
            effects,
            reviews: vec![ReviewBehavior::Pass],
            second_opinion: None,
            answers: Vec::new(),
        }
    }

    fn reviewed(mut self, reviews: Vec<ReviewBehavior>) -> Self {
        self.reviews = reviews;
        self
    }

    fn cross_vendor(mut self, plan: &'static str, second: Vec<ReviewBehavior>) -> Self {
        self.plan = Some(plan);
        self.second_opinion = Some(second);
        self
    }

    fn answered(mut self, answers: Vec<Answer>) -> Self {
        self.answers = answers;
        self
    }
}

fn assert_live_equals_replay(repo: &Path, live: &RunState, report: &RunReport) {
    let replayed = replay_of(repo, &report.run_id);
    assert_eq!(
        &legacy_status(&replayed).state,
        live,
        "replaying the log produced different state than the run that wrote it"
    );

    let strip = |report: &RunReport| {
        let mut value = serde_json::to_value(report).expect("serialize");
        if let Some(object) = value.as_object_mut() {
            object.remove("warnings");
        }
        value
    };
    assert_eq!(
        strip(&legacy_status(&replayed).report()),
        strip(report),
        "the report derived from the log differs from the one the run wrote"
    );
}

fn task_report_costing(worker: Option<f64>, review: Option<f64>) -> TaskReport {
    TaskReport {
        id: "t".to_owned(),
        title: String::new(),
        model: String::new(),
        status: TaskRunStatus::Skipped,
        duration: Duration::ZERO,
        cost_usd: worker,
        review_models: Vec::new(),
        review_cost_usd: review,
        review_cost_incomplete: false,
        session_id: None,
        attempts: Vec::new(),
    }
}

const V1_OBJECT_GRAPH_GATES: &str = "[[gates]]\nname = \"snapshot-bytes\"\n\
     cmd = 'git grep --no-index -q -F recorded -- probe.txt'\n\n\
     [[gates]]\nname = \"object-graph\"\n\
     cmd = 'git grep -q -F recorded HEAD -- probe.txt'\n";

/// The guard comes back with the path because it owns the root the path is
/// under: dropping it here would reclaim the repository before the caller's
/// first assertion.
fn replaced_probe_repo(tag: &str, plan: &str, config: &str) -> (ScratchTree, PathBuf) {
    let (tree, repo) = temp_engine_repo(tag);
    crate::workspace_manager::fixture::pin_replacement_refs_in(&repo);
    fs::write(repo.join("probe.txt"), "recorded\n").expect("the recorded probe");
    seed(&repo, plan, Some(config));
    let recorded = git_in(&repo, &["rev-parse", "HEAD:probe.txt"])
        .trim()
        .to_owned();

    fs::write(repo.join("replacing.txt"), "replacing\n").expect("the replacing probe");
    let replacing = git_in(&repo, &["hash-object", "-w", "replacing.txt"])
        .trim()
        .to_owned();
    fs::remove_file(repo.join("replacing.txt")).expect("the replacing probe's file");
    assert_ne!(recorded, replacing, "two distinct blobs");

    git_in(&repo, &["replace", &recorded, &replacing]);
    assert_eq!(
        git_in(&repo, &["replace", "-l"]).trim(),
        recorded,
        "the replacement is in place"
    );
    assert_eq!(
        git_in(&repo, &["show", "HEAD:probe.txt"]),
        "replacing\n",
        "a Git child that does not refuse the replacement reads the replacing \
         blob in the tree every snapshot of this run starts from; without that \
         neither gate measures anything"
    );
    assert!(
        git_in(&repo, &["status", "--porcelain"]).trim().is_empty(),
        "the fixture left the worktree dirty"
    );
    (tree, repo)
}

fn resume_err(repo: &Path, run_id: &str) -> String {
    let source = fake(Effect::EditFile);
    resume_with(&resume_options(repo, run_id), &source)
        .expect_err("resume must refuse")
        .to_string()
}

const PARKED_RUN_CONFIG: &str = "[interaction]\nmode = \"never\"\n\n\
         [routing]\nimplement = { chain = [\"small\"], attempts_per = 1 }\n";

/// The guard comes back with the path because it owns the root the path is
/// under: dropping it here would reclaim the repository before the caller's
/// first assertion.
fn parked_run(tag: &str) -> (ScratchTree, PathBuf, String) {
    parked_run_with_config(tag, PARKED_RUN_CONFIG)
}

fn parked_run_with_config(tag: &str, config: &str) -> (ScratchTree, PathBuf, String) {
    let (tree, repo) = temp_engine_repo(tag);
    seed(
        &repo,
        "## Doomed\n<!-- upstroke: id=t1 kind=implement depends= -->\n",
        Some(config),
    );
    let mut opts = options(&repo);
    opts.config_path = Some(repo.join("upstroke.toml"));
    let source = source(vec![Effect::NoEdit], vec![ReviewBehavior::Pass]);
    let report = run_with(&opts, &source).expect("run");
    assert_eq!(report.outcome(), RunOutcome::Parked);
    (tree, repo, report.run_id)
}

fn resume_answering(repo: &Path, run_id: &str, effect: Effect) -> RunReport {
    let source = source(vec![effect], vec![ReviewBehavior::Pass]);
    let answers = ScriptedAnswers::new(vec![Answer::Answered {
        text: "carry on".to_owned(),
    }]);
    resume_harness(
        &resume_options(repo, run_id),
        &Harness {
            adapters: &source,
            answers: Some(&answers),
            sleeper: None,
        },
    )
    .expect("resume")
}

fn strip_run_started_field(paths: &RunPaths, field: &str) {
    let text = fs::read_to_string(paths.events()).expect("log");
    let mut stripped = false;
    let rewritten: Vec<String> = text
        .lines()
        .map(|line| {
            let mut value: serde_json::Value =
                serde_json::from_str(line).expect("every line is an event");
            if value.get("event").and_then(|e| e.as_str()) == Some("run_started") {
                if let Some(data) = value.get_mut("data").and_then(|d| d.as_object_mut()) {
                    data.remove(field)
                        .unwrap_or_else(|| panic!("the run recorded no `{field}`"));
                    stripped = true;
                }
            }
            value.to_string()
        })
        .collect();
    assert!(
        stripped,
        "the log has no run_started to strip `{field}` from"
    );
    fs::write(paths.events(), format!("{}\n", rewritten.join("\n"))).expect("rewrite");
}

fn rewrite_run_started_as_schema_one(paths: &RunPaths, absent: &[&str]) {
    let text = fs::read_to_string(paths.events()).expect("log");
    let mut rewritten_start = false;
    let rewritten: Vec<String> = text
        .lines()
        .map(|line| {
            let mut value: serde_json::Value =
                serde_json::from_str(line).expect("every line is an event");
            if value.get("event").and_then(|event| event.as_str()) == Some("run_started") {
                let data = value
                    .get_mut("data")
                    .and_then(serde_json::Value::as_object_mut)
                    .expect("run_started data");
                data.insert("schema".to_owned(), serde_json::Value::from(1));
                data.remove("normalized_plan_digest");
                for field in absent {
                    data.remove(*field)
                        .unwrap_or_else(|| panic!("the run recorded no `{field}`"));
                }
                for chain in data
                    .get_mut("chains")
                    .and_then(serde_json::Value::as_array_mut)
                    .expect("run_started chains")
                {
                    chain
                        .as_object_mut()
                        .expect("chain object")
                        .remove("bindings")
                        .expect("a schema-2 run records chain bindings");
                }
                rewritten_start = true;
            }
            value.to_string()
        })
        .collect();
    assert!(rewritten_start, "the log has no run_started event");
    fs::write(paths.events(), format!("{}\n", rewritten.join("\n"))).expect("rewrite");
}

fn rewrite_run_started_as_schema_two(paths: &RunPaths) {
    rewrite_run_started_as_schema_two_missing_review_fields(paths, &["pass_timeout_secs"]);
}

fn rewrite_run_started_as_schema_two_missing_review_fields(
    paths: &RunPaths,
    absent_review_fields: &[&str],
) {
    let text = fs::read_to_string(paths.events()).expect("log");
    let mut rewritten_start = false;
    let rewritten: Vec<String> = text
        .lines()
        .map(|line| {
            let mut value: serde_json::Value =
                serde_json::from_str(line).expect("every line is an event");
            if value.get("event").and_then(|event| event.as_str()) == Some("run_started") {
                let data = value
                    .get_mut("data")
                    .and_then(serde_json::Value::as_object_mut)
                    .expect("run_started data");
                data.insert("schema".to_owned(), serde_json::Value::from(2));
                data.remove("normalized_plan_digest");
                let reviews = data
                    .get_mut("reviews")
                    .and_then(serde_json::Value::as_object_mut)
                    .expect("recorded review plan");
                for field in absent_review_fields {
                    reviews
                        .remove(*field)
                        .unwrap_or_else(|| panic!("current review plan records `{field}`"));
                }
                rewritten_start = true;
            }
            value.to_string()
        })
        .collect();
    assert!(rewritten_start, "the log has no run_started event");
    fs::write(paths.events(), format!("{}\n", rewritten.join("\n"))).expect("rewrite");
}

fn strip_event_field(paths: &RunPaths, event: &str, field: &str) {
    rewrite_event_field(paths, event, field, false);
}

fn strip_event_data_field(paths: &RunPaths, event: &str, field: &str) {
    rewrite_event_field(paths, event, field, true);
}

fn rewrite_event_field(paths: &RunPaths, event: &str, field: &str, nested_in_data: bool) {
    let text = fs::read_to_string(paths.events()).expect("log");
    let mut stripped = false;
    let rewritten: Vec<String> = text
        .lines()
        .map(|line| {
            let mut value: serde_json::Value =
                serde_json::from_str(line).expect("every line is an event");
            if value.get("event").and_then(serde_json::Value::as_str) == Some(event) {
                let object = if nested_in_data {
                    value
                        .get_mut("data")
                        .and_then(serde_json::Value::as_object_mut)
                        .expect("event data")
                } else {
                    value.as_object_mut().expect("event object")
                };
                object
                    .remove(field)
                    .unwrap_or_else(|| panic!("{event} records `{field}`"));
                stripped = true;
            }
            value.to_string()
        })
        .collect();
    assert!(stripped, "the log has no `{event}.{field}` to strip");
    fs::write(paths.events(), format!("{}\n", rewritten.join("\n"))).expect("rewrite");
}

fn truncate_log_before(paths: &RunPaths, event: &str) {
    let text = fs::read_to_string(paths.events()).expect("log");
    let lines: Vec<&str> = text.lines().collect();
    let cut = lines
        .iter()
        .position(|line| line.contains(&format!("\"{event}\"")))
        .unwrap_or_else(|| panic!("the run recorded no {event}"));
    fs::write(paths.events(), format!("{}\n", lines[..cut].join("\n"))).expect("truncate");
}

fn truncate_log_after(paths: &RunPaths, event: &str) {
    let text = fs::read_to_string(paths.events()).expect("log");
    let lines: Vec<&str> = text.lines().collect();
    let cut = lines
        .iter()
        .position(|line| line.contains(&format!("\"{event}\"")))
        .unwrap_or_else(|| panic!("the run recorded no {event}"))
        + 1;
    fs::write(paths.events(), format!("{}\n", lines[..cut].join("\n"))).expect("truncate");
}

fn events_of(repo: &Path, run_id: &str) -> Vec<events::Event> {
    let mut ignored = Vec::new();
    events::read_all(&paths_of(repo, run_id).events(), &mut ignored).expect("the log reads")
}

#[derive(Debug, Clone)]
struct RoutedProcess {
    role: crate::runner::ExecutionRole,
    program: String,
    invocation: String,
    workspace: PathBuf,
    agent: Option<String>,
    slotted: bool,

    stdin: String,
}

struct RecordingRunner {
    inner: crate::runner::host::HostRunner,
    seen: Mutex<Vec<RoutedProcess>>,
}

impl RecordingRunner {
    fn new() -> Self {
        Self {
            inner: crate::runner::host::HostRunner::new(),
            seen: Mutex::new(Vec::new()),
        }
    }

    fn seen(&self) -> Vec<RoutedProcess> {
        self.seen.lock().expect("recorder").clone()
    }
}

impl crate::runner::contract::tests::InlineRunner for RecordingRunner {
    fn run_inline(
        &self,
        request: &crate::runner::RunnerRequest,
    ) -> Result<ProcessOutput, crate::runner::RunnerError> {
        self.seen.lock().expect("recorder").push(RoutedProcess {
            role: request.role.clone(),
            program: request.command.program.clone(),
            invocation: request.invocation.render(),
            workspace: request.workspace.clone(),
            agent: request.agent.as_ref().map(|id| id.as_str().to_owned()),
            slotted: request.role.is_slotted(),
            stdin: String::from_utf8_lossy(&request.command.stdin).into_owned(),
        });
        crate::runner::Runner::run_blocking(&self.inner, request)
    }
}

fn program_stem(program: &str) -> String {
    Path::new(program)
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_default()
        .to_ascii_lowercase()
}

const PARKING_SETTLEMENT_KILL_CHILD: &str = "engine::tests::parking_settlement_kill_child";

const QUESTION_PAYLOAD_KILL_CHILD: &str = "engine::tests::question_payload_kill_child";

const KILL_CHILD_BOUND: Duration = Duration::from_secs(120);

const ASKING_PLAN: &str =
    "## Ask before building\n<!-- upstroke: id=t1 kind=implement depends= -->\n";

const PARKING_CONFIG: &str = "[interaction]\nmode = \"never\"\n\n\
     [routing]\nimplement = { chain = [\"small\"], attempts_per = 1 }\n";

struct KillOnceTheParkingSettlementIsDurable {
    repo: PathBuf,
}

impl crate::events::log::EventHooks for KillOnceTheParkingSettlementIsDurable {
    fn phase(&mut self, site: EventSite, phase: crate::topology::effects::HookPhase) {
        if site != EventSite::LegacyAppend || phase != crate::topology::effects::HookPhase::After {
            return;
        }
        let Some(run_id) = rundir::latest_run(&self.repo) else {
            return;
        };
        let log = fs::read_to_string(paths_of(&self.repo, &run_id).events()).unwrap_or_default();
        if log.lines().last().is_some_and(|line| {
            line.contains("\"attempt_finished\"") && line.contains("\"parking\":{")
        }) {
            std::process::abort();
        }
    }
}

fn kill_once_the_parking_settlement_is_durable() -> Box<dyn crate::events::log::EventHooks> {
    Box::new(KillOnceTheParkingSettlementIsDurable {
        repo: PathBuf::from(
            std::env::var("UPSTROKE_CRASH_REPO").expect("the parent names the repository"),
        ),
    })
}

#[test]
#[ignore = "spawned by the question payload witnesses"]
fn parking_settlement_kill_child() {
    let Ok(repo) = std::env::var("UPSTROKE_CRASH_REPO") else {
        return;
    };
    let repo = PathBuf::from(repo);
    let mut opts = options(&repo);
    opts.config_path = Some(repo.join("upstroke.toml"));
    opts.log_hooks = Some(kill_once_the_parking_settlement_is_durable);
    let source = source(vec![Effect::AskQuestion], vec![ReviewBehavior::Pass]);
    let outcome = run_with(&opts, &source).map(|report| report.outcome());
    panic!("the run went on past its durable parking settlement: {outcome:?}");
}

struct QuestionPayloadKilledAt {
    inner: rundir::HarnessHooks,
    at: crate::topology::effects::HookPhase,
}

impl rundir::RunDirHooks for QuestionPayloadKilledAt {
    fn hook(
        &mut self,
        site: crate::topology::effects::EffectSiteId,
        phase: crate::topology::effects::HookPhase,
    ) -> crate::topology::effects::Injection {
        let answered = self.inner.hook(site, phase);
        if site
            == crate::topology::effects::EffectSiteId::RunDir(
                crate::topology::effects::RunDirSite::WriteQuestionPayload,
            )
            && phase == self.at
        {
            crate::observations::Exported::new(std::sync::Arc::clone(self.inner.harness()))
                .carried(crate::topology::effects::Injection::Kill)
        } else {
            answered
        }
    }

    fn durability_ledger(&self) -> crate::util::DurabilityLedger {
        self.inner.durability_ledger()
    }
}

fn payload_phase_named(name: &str) -> crate::topology::effects::HookPhase {
    match name {
        "Before" => crate::topology::effects::HookPhase::Before,
        "After" => crate::topology::effects::HookPhase::After,
        other => panic!("`{other}` is not a phase of `RunDir.WriteQuestionPayload`"),
    }
}

#[test]
#[ignore = "spawned by the question payload witnesses"]
fn question_payload_kill_child() {
    let Ok(repo) = std::env::var("UPSTROKE_CRASH_REPO") else {
        return;
    };
    let repo = PathBuf::from(repo);
    let at = payload_phase_named(
        &std::env::var("UPSTROKE_TEST_KILL_COORDINATE").expect("the parent names the phase"),
    );
    let run_id = rundir::latest_run(&repo).expect("the parent's run");
    let replayed = replay_of(&repo, &run_id);
    let [record] = legacy_status(&replayed).state.questions.as_slice() else {
        panic!(
            "the parking settlement records one question: {:?}",
            legacy_status(&replayed).state.questions
        );
    };
    let mut hooks = QuestionPayloadKilledAt {
        inner: rundir::HarnessHooks::new(std::sync::Arc::new(Mutex::new(
            crate::topology::effects::HookHarness::new(),
        ))),
        at,
    };
    let written = rundir::write_question_payload(
        &paths_of(&repo, &run_id).questions(),
        &crate::util::filename_component(record.question.id.as_str()),
        record,
        &mut hooks,
    );
    panic!(
        "the kill at `RunDir.WriteQuestionPayload` ({at}) did not take this process: {written:?}"
    );
}

fn a_run_killed_once_its_parking_settlement_is_durable(
    tag: &str,
) -> (
    rundir::scratch_tree::ScratchTree,
    PathBuf,
    String,
    QuestionRecord,
) {
    // The repository and its sibling private root (`private_root_for`) are made
    // in one tree, handed back for the caller to hold: the guard reclaims both
    // when the witness returns and when it unwinds (#292's review round 6).
    let tree = rundir::scratch_tree::acquire(&std::env::temp_dir(), tag)
        .expect("a scratch tree for the repository and its private root");
    git_in(tree.path(), &["init", "-q", "-b", "main", "repo"]);
    let repo = tree.path().join("repo");
    git_in(&repo, &["config", "user.email", "test@upstroke.local"]);
    git_in(&repo, &["config", "user.name", "upstroke tests"]);
    seed(&repo, ASKING_PLAN, Some(PARKING_CONFIG));
    let temporary = tree.path().as_os_str();
    let Some(killed) = crate::workspace_manager::fixture::run_kill_child_within(
        PARKING_SETTLEMENT_KILL_CHILD,
        &[
            ("UPSTROKE_CRASH_REPO", repo.as_os_str()),
            ("TMPDIR", temporary),
            ("TMP", temporary),
            ("TEMP", temporary),
        ],
        KILL_CHILD_BOUND,
    ) else {
        panic!(
            "{tag}: the parking run did not end within {KILL_CHILD_BOUND:?}, and was killed and \
             reaped"
        );
    };
    assert!(
        crate::workspace_manager::fixture::died_by_abort(&killed),
        "{tag}: the run must die once its parking settlement is durable: {killed:?}"
    );
    let run_id = rundir::latest_run(&repo).expect("the child started a run");
    let paths = paths_of(&repo, &run_id);
    let log = fs::read_to_string(paths.events()).expect("the log");
    let last = log.lines().last().expect("events");
    assert!(
        last.contains("\"attempt_finished\"") && last.contains("\"parking\":{"),
        "{tag}: the log ends at the parking settlement: {last}"
    );
    let replayed = replay_of(&repo, &run_id);
    let [record] = legacy_status(&replayed).state.questions.as_slice() else {
        panic!(
            "{tag}: the settlement parks one question: {:?}",
            legacy_status(&replayed).state.questions
        );
    };
    assert!(record.is_open(), "{tag}: nothing answered it");
    assert_eq!(
        fs::read_dir(paths.questions()).map_or(0, Iterator::count),
        0,
        "{tag}: the process died before the question's payload was written"
    );
    assert!(
        !rundir::is_running(&paths.public),
        "{tag}: the OS released the run lock"
    );
    (tree, repo, run_id, record.clone())
}

fn question_payload(repo: &Path, run_id: &str, record: &QuestionRecord) -> PathBuf {
    paths_of(repo, run_id).questions().join(format!(
        "{}.json",
        crate::util::filename_component(record.question.id.as_str())
    ))
}

fn resume_options_in(
    tree: &rundir::scratch_tree::ScratchTree,
    repo: &Path,
    run_id: &str,
) -> ResumeOptions {
    let pools = tree.path().join("pools.toml");
    fs::write(&pools, "# no pools\n").expect("the witness's own empty pools file");
    let mut opts = ResumeOptions::new(run_id.to_owned(), repo.to_path_buf());
    opts.pools_path = Some(pools);
    opts.attempt_timeout = Duration::from_secs(60);
    opts.defer_backoff = Duration::ZERO;
    opts.wait_on_block = Some(Duration::ZERO);
    opts.private_root = Some(private_root_for(repo));
    opts
}

fn resume_parked(
    tree: &rundir::scratch_tree::ScratchTree,
    repo: &Path,
    run_id: &str,
    record: &QuestionRecord,
    tag: &str,
) {
    let source = source(vec![Effect::AskQuestion], vec![ReviewBehavior::Pass]);
    let (resumed, state) = resume_harness_inner(
        &resume_options_in(tree, repo, run_id),
        &Harness {
            adapters: &source,
            answers: None,
            sleeper: None,
        },
    )
    .expect("the resume converges");
    assert_eq!(
        resumed.outcome(),
        RunOutcome::Parked,
        "{tag}: the question is still open, so the run parks again: {resumed:?}"
    );
    let payload = question_payload(repo, run_id, record);
    let written: QuestionRecord = serde_json::from_slice(
        &fs::read(&payload).expect("the resume leaves the question's payload"),
    )
    .expect("the payload is a question record");
    assert_eq!(
        &written, record,
        "{tag}: the payload holds the question the parking settlement records"
    );
    assert_eq!(
        resumed.questions,
        vec![record.clone()],
        "{tag}: the report names the one open question"
    );
    assert_live_equals_replay(repo, &state, &resumed);
    assert_live_equals_replay(repo, &state, &resumed);
}

fn a_kill_at_the_question_payload_write_is_recovered_by_the_resume(
    phase: crate::topology::effects::HookPhase,
    tag: &str,
) {
    use crate::topology::effects::{
        EffectSiteId, EntryPhase, HookPhase, ResourceRow, ResumeAction, RunDirSite,
    };

    let site = EffectSiteId::RunDir(RunDirSite::WriteQuestionPayload);
    let semantics = site.semantics(match phase {
        HookPhase::Before => EntryPhase::Before,
        HookPhase::After => EntryPhase::After,
        HookPhase::Point { .. } => panic!("the payload's coordinates are its two phases"),
    });
    // Bound first, so it is reclaimed last: `tree` owns the repository and its
    // private root until this witness returns or unwinds.
    let (tree, repo, run_id, record) = a_run_killed_once_its_parking_settlement_is_durable(tag);
    let payload = question_payload(&repo, &run_id, &record);
    let coordinate = format!("{phase:?}");
    let temporary = tree.path().as_os_str();
    let Some(killed) = crate::workspace_manager::fixture::run_kill_child_within(
        QUESTION_PAYLOAD_KILL_CHILD,
        &[
            ("UPSTROKE_CRASH_REPO", repo.as_os_str()),
            (
                "UPSTROKE_TEST_KILL_COORDINATE",
                std::ffi::OsStr::new(&coordinate),
            ),
            ("TMPDIR", temporary),
            ("TMP", temporary),
            ("TEMP", temporary),
        ],
        KILL_CHILD_BOUND,
    ) else {
        panic!(
            "{tag}: the payload writer armed at the {phase} phase did not end within \
             {KILL_CHILD_BOUND:?}, and was killed and reaped"
        );
    };
    assert!(
        crate::workspace_manager::fixture::died_by_abort(&killed),
        "{tag}: the payload writer must die at the {phase} phase: {killed:?}"
    );
    assert_eq!(
        payload.is_file(),
        semantics.rows.contains(&ResourceRow::R21),
        "{tag}: the payload is left exactly where the authority's rows say R21 holds it ({:?})",
        semantics.rows
    );
    assert_eq!(
        semantics.action,
        match phase {
            HookPhase::Before => ResumeAction::ResumeUnperformed,
            _ => ResumeAction::AdoptPerformed,
        },
        "{tag}: the action the authority tables for `{site}` ({phase})"
    );
    let left = fs::read(&payload).ok();
    let log = fs::read(paths_of(&repo, &run_id).events()).expect("the log");

    resume_parked(&tree, &repo, &run_id, &record, tag);
    if let Some(left) = left {
        assert_eq!(
            fs::read(&payload).expect("the payload"),
            left,
            "{tag}: the resume's rewrite adopted the payload the killed write left, byte for byte"
        );
    }
    assert!(
        fs::read(paths_of(&repo, &run_id).events())
            .expect("the log")
            .starts_with(&log),
        "{tag}: the resume appended after the durable prefix"
    );
}

#[test]
fn a_kill_before_a_parked_questions_payload_is_written_is_recovered_by_the_resume_writing_it() {
    a_kill_at_the_question_payload_write_is_recovered_by_the_resume(
        crate::topology::effects::HookPhase::Before,
        "payload-kill-before",
    );
}

#[test]
fn a_kill_after_a_parked_questions_payload_is_written_is_recovered_by_the_resume_adopting_it() {
    a_kill_at_the_question_payload_write_is_recovered_by_the_resume(
        crate::topology::effects::HookPhase::After,
        "payload-kill-after",
    );
}

#[cfg(windows)]
struct CreationsRecorded {
    inner: crate::runner::HarnessHooks,
    created: Vec<u32>,
}

#[cfg(windows)]
impl crate::agent::proc::SpawnHooks for CreationsRecorded {
    fn point(
        &mut self,
        point: crate::topology::effects::SubEffectPoint,
    ) -> crate::topology::effects::Injection {
        self.inner.point(point)
    }

    fn point_mode(
        &mut self,
        point: crate::topology::effects::SubEffectPoint,
        mode: crate::topology::effects::InjectionMode,
    ) -> crate::topology::effects::Injection {
        self.inner.point_mode(point, mode)
    }

    fn phase(
        &mut self,
        site: crate::topology::effects::ProcessSite,
        phase: crate::topology::effects::HookPhase,
    ) -> crate::topology::effects::Injection {
        self.inner.phase(site, phase)
    }

    fn child_created(&mut self, pid: u32) {
        self.created.push(pid);
        self.inner.child_created(pid);
    }
}

#[cfg(windows)]
#[test]
fn a_resume_whose_ambient_job_join_errs_runs_nothing_and_the_next_resume_converges() {
    use crate::topology::effects::{HookHarness, HookPhase, InjectionMode, SubEffectPoint};

    let tag = "ambient-join-error-resume";
    // `tree` owns the repository and its private root until this witness
    // returns or unwinds.
    let (tree, repo, run_id, record) = a_run_killed_once_its_parking_settlement_is_durable(tag);
    let paths = paths_of(&repo, &run_id);
    let payload = question_payload(&repo, &run_id, &record);
    let log = fs::read(paths.events()).expect("the log");
    let site = crate::runner::SPAWN_SITE;
    let point = SubEffectPoint::AmbientJobJoined;
    let mode = InjectionMode::ErrorReturn;
    let harness = std::sync::Arc::new(Mutex::new(HookHarness::new()));
    harness
        .lock()
        .expect("the harness")
        .arm(site, point, mode)
        .expect("the ambient join supports an error return");
    let mut hooks = CreationsRecorded {
        inner: crate::runner::HarnessHooks::new(std::sync::Arc::clone(&harness)),
        created: Vec::new(),
    };
    let source = source(vec![Effect::AskQuestion], vec![ReviewBehavior::Pass]);
    let runner = RecordingRunner::new();

    let refused = resume_contained(
        &resume_options_in(&tree, &repo, &run_id),
        &Harness::new(&source),
        &runner,
        || crate::runner::host::contain_write_command(&mut hooks),
    )
    .expect_err("a resume whose ambient job join errs refuses");
    let refused = refused.to_string();
    assert!(
        refused.contains("INV-18")
            && refused.contains("(simulated failure). No process was spawned"),
        "{tag}: the refusal is the containment step's, for the injected failure: {refused}"
    );
    assert!(
        harness
            .lock()
            .expect("the harness")
            .observed(site, HookPhase::Point { point, mode }),
        "{tag}: the armed point fired"
    );
    assert!(
        hooks.created.is_empty(),
        "{tag}: the funnel created a process: {:?}",
        hooks.created
    );
    assert!(
        runner.seen().is_empty(),
        "{tag}: the resume went on and ran a process: {:?}",
        runner.seen()
    );
    assert_eq!(
        fs::read(paths.events()).expect("the log"),
        log,
        "{tag}: the resume went on and appended: {refused}"
    );
    assert!(
        !payload.exists(),
        "{tag}: the resume went on and rewrote the question's payload: {refused}"
    );
    assert!(
        !rundir::is_running(&paths.public),
        "{tag}: nothing holds the run lock"
    );
    drop(hooks);

    resume_parked(&tree, &repo, &run_id, &record, tag);
}

#[derive(Clone)]
struct RoleProbe {
    worker: CommandSpec,
    reviewer: CommandSpec,
    operator_reads: Option<(PathBuf, String)>,
}

impl RoleProbe {
    fn new(overlay: &[(&str, &str)]) -> Self {
        let exe = std::env::current_exe()
            .expect("this test binary")
            .to_string_lossy()
            .into_owned();
        let helper = |test: &str| {
            let mut spec = CommandSpec::new(exe.clone())
                .arg("--exact")
                .arg(test)
                .arg("--ignored")
                .arg("--nocapture");
            for (key, value) in overlay {
                spec = spec.env(*key, *value);
            }
            spec
        };
        Self {
            worker: helper("engine::tests::facade_and_probes::v1_role_probe_worker"),
            reviewer: helper("engine::tests::facade_and_probes::v1_role_probe_reviewer"),
            operator_reads: None,
        }
    }

    fn reading_as_the_operator(mut self, record: &Path, blob: &str) -> Self {
        self.operator_reads = Some((record.to_path_buf(), blob.to_owned()));
        self
    }

    fn read_as_the_operator_does(&self, workspace: &Path) {
        if let Some((record, blob)) = &self.operator_reads {
            let read = git_in(workspace, &["cat-file", "-p", blob]);
            fs::write(
                record.join(format!("operator-{}", crate::ulid::ulid())),
                format!("operator blob {}\n", read.trim()),
            )
            .expect("the operator's reading");
        }
    }
}

fn include_for(entry: &Path) -> PathBuf {
    private_root_for(entry)
        .join("git")
        .join("recorded-objects.gitconfig")
}

#[cfg(unix)]
fn open_at(dir: &fs::File, name: &std::ffi::OsStr, directory: bool) -> std::io::Result<fs::File> {
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    use std::os::unix::ffi::OsStrExt;
    let name = std::ffi::CString::new(name.as_bytes())?;
    let wanted = if directory { libc::O_DIRECTORY } else { 0 };
    let flags = wanted | libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC;
    // SAFETY: `openat` reads `name` and `dir`'s descriptor only during the call. `name` is a
    // `CString` owned here until this function returns, so the pointer is to a NUL-terminated
    // string with no interior NUL that outlives the call; `dir` is borrowed for the whole call, so
    // its descriptor stays open and is the one the caller opened. `flags` is built just above from
    // `O_RDONLY`, `O_NOFOLLOW`, `O_NONBLOCK`, `O_CLOEXEC` and, for a directory, `O_DIRECTORY`, and
    // a caller can add nothing to it: it never holds `O_CREAT` or `O_TMPFILE` (which adds its own
    // bit to `O_DIRECTORY`), the flags for which `openat` reads a fourth, variadic mode argument,
    // so passing none is sound.
    let fd = unsafe { libc::openat(dir.as_raw_fd(), name.as_ptr(), flags) };
    if fd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: `openat` returns -1 on failure and a new open descriptor on success, so a
    // non-negative `fd` is a descriptor this call has just created. Nothing else in the process
    // owns or closes it, and it needs no cleanup but `close`, so the `OwnedFd` becomes its one
    // owner and closes it once, when the `File` holding it is dropped.
    let owned = unsafe { OwnedFd::from_raw_fd(fd) };
    Ok(fs::File::from(owned))
}

#[cfg(unix)]
const INHERITED_RUN_ROOT: &str = "UPSTROKE_INHERITED_RUN_ROOT";
#[cfg(unix)]
const INHERITED_RUN_PRIVATE: &str = "UPSTROKE_INHERITED_RUN_PRIVATE";
// Not `cfg(unix)`: the portable J7 test
// `a_schema_4_resume_runs_the_recorded_gates_and_names_how_todays_differ` seeds it too.
const WORKER_ONLY_PLAN: &str = "## Implement the widget\n<!-- upstroke: id=t1 depends= -->\n";
#[cfg(unix)]
const WORKER_ONLY_CONFIG: &str = "[routing]\nreview = { enabled = false }\n";
#[cfg(unix)]
const ONE_GATE_PLAN: &str = "## Implement the widget\n<!-- upstroke: id=t1 depends= -->\n";
#[cfg(unix)]
const ONE_GATE_CONFIG: &str = "[[gates]]\nname = \"version\"\ncmd = \"git --version\"\n";

#[cfg(unix)]
fn copy_tree_for_a_layout(from: &Path, to: &Path) {
    fs::create_dir_all(to).expect("a copy's directory");
    for entry in fs::read_dir(from).expect("read a directory to copy") {
        let entry = entry.expect("a directory entry");
        let target = to.join(entry.file_name());
        let kind = entry.file_type().expect("an entry's type");
        if kind.is_dir() {
            copy_tree_for_a_layout(&entry.path(), &target);
        } else if kind.is_symlink() {
            let link = fs::read_link(entry.path()).expect("a link's target");
            std::os::unix::fs::symlink(link, &target).expect("copy a link");
        } else if let Err(error) = fs::copy(entry.path(), &target) {
            panic!(
                "copy a file: {} to {}, listed as {kind:?}, now {:?}: {error}",
                entry.path().display(),
                target.display(),
                fs::symlink_metadata(entry.path()).map(|metadata| metadata.file_type())
            );
        }
    }
}

#[cfg(unix)]
fn layout_bytes(at: &Path, into: &mut Vec<(PathBuf, Vec<u8>)>) {
    let Ok(metadata) = fs::symlink_metadata(at) else {
        return;
    };
    if metadata.is_dir() {
        into.push((at.to_path_buf(), Vec::new()));
        let mut entries: Vec<PathBuf> = fs::read_dir(at)
            .expect("read a watched directory")
            .map(|entry| entry.expect("a directory entry").path())
            .collect();
        entries.sort();
        for entry in entries {
            layout_bytes(&entry, into);
        }
    } else {
        into.push((at.to_path_buf(), fs::read(at).expect("read a watched file")));
    }
}

#[cfg(unix)]
fn other_repository_bytes(other: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut bytes = Vec::new();
    for watched in ["objects", "refs", "packed-refs"] {
        layout_bytes(&other.join(".git").join(watched), &mut bytes);
    }
    bytes
}

#[cfg(unix)]
fn link_the_registry_into(registry: &Path, repository: &Path, other: &Path) {
    copy_tree_for_a_layout(repository, other);
    fs::create_dir(other.join(".git").join("worktrees")).expect("the other registry");
    std::os::unix::fs::symlink(other.join(".git").join("worktrees"), registry)
        .expect("the run's registry, a link into the other repository");
}

// ===========================================================================
// PR12: a schema-4 run through the public entry points
// ===========================================================================
//
// The stub agent is a real CLI as far as the runner is concerned: every probe,
// worker and reviewer is a native-shell process the production `HostRunner`
// starts in the run's own worktrees. Nothing here replaces the runner, the
// workspace manager, the loop or the event log.

const TOPOLOGY_STUB: &str = "claude-code";
const TOPOLOGY_STUB_REVIEW: &str = "UPSTROKE-TOPOLOGY-STUB-REVIEW";
const TOPOLOGY_STUB_VERDICT: &str = "```json\n{\"pass\": true, \"reasons\": [\"meets the \
                                     acceptance criteria\"], \"required_changes\": []}\n```";
const TOPOLOGY_STUB_QUESTION: &str =
    "UPSTROKE-QUESTION: which of the two widget formats does the spec mean?";
const TOPOLOGY_STUB_ASKS: &str = "UPSTROKE-TOPOLOGY-STUB-ASKS";
/// The worker's edit: one line appended to `agent-output.txt`, spelled so that
/// both shells `shell_spec` picks run it alike, `cmd /C` on Windows and `sh -c`
/// elsewhere (`gates::ShellKind::native`). `echo` is a builtin of both and `>>`
/// appends in both; with no space before `>>`, `cmd` writes no trailing blank.
/// `cmd` ends the line with CRLF and `sh` with LF, and every assertion over the
/// file reads it by content. The `printf '…\n'` spelling this replaces was a
/// `sh` command: `cmd` does not quote with `'`, has no `printf` builtin, and
/// opens a redirection's file before it looks the program up.
const TOPOLOGY_STUB_EDIT: &str = "echo edited by the topology stub>> agent-output.txt";

struct TopologyStub {
    worker_script: String,
    questions_left: Mutex<usize>,
}

impl TopologyStub {
    fn new(worker_script: &str, questions: usize) -> Self {
        Self {
            worker_script: worker_script.to_owned(),
            questions_left: Mutex::new(questions),
        }
    }
}

impl AgentAdapter for TopologyStub {
    fn id(&self) -> &'static str {
        TOPOLOGY_STUB
    }

    fn probe(&self, runner: &dyn crate::runner::Runner) -> Result<Caps, UpstrokeError> {
        let request = crate::agent::probe_request(
            TOPOLOGY_STUB,
            shell_spec("exit 0"),
            0,
            Duration::from_secs(60),
        )?;
        let output = runner.run_blocking(&request)?;
        if output.code != Some(0) {
            return Err(UpstrokeError::Agent {
                message: format!("the topology stub's probe exited {:?}", output.code),
            });
        }
        Ok(Caps {
            version: "0.0.0-topology-stub".to_owned(),
            json_output: true,
            session_resume: false,
            cost_reporting: true,
            read_only_mode: true,
            acp: false,
            model_list: false,
        })
    }

    fn build(&self, run: &TaskRun) -> Result<CommandSpec, UpstrokeError> {
        if run.profile.permissions == PermissionMode::ReadOnly {
            return Ok(shell_spec(&format!("echo {TOPOLOGY_STUB_REVIEW}")));
        }
        Ok(shell_spec(&self.worker_script))
    }

    fn parse(&self, out: &ProcessOutput) -> Result<Outcome, UpstrokeError> {
        // Only a worker that exited cleanly completed, as a real adapter reads
        // its end (`agent::claude`'s `parse_output`): a timeout is a timeout,
        // and any other end is an agent error whose stderr the attempt reports.
        // Read as `Completed`, a failed edit was reported as an empty diff.
        if out.timed_out || out.output_limited || out.code != Some(0) {
            return Ok(Outcome {
                status: if out.timed_out {
                    OutcomeStatus::Timeout
                } else {
                    OutcomeStatus::AgentError
                },
                diff: String::new(),
                detail: None,
                session_id: None,
                usage: None,
                cost_usd: Some(0.01),
                transcript_path: PathBuf::new(),
                duration: out.duration,
            });
        }
        let detail = if out.stdout.contains(TOPOLOGY_STUB_REVIEW) {
            TOPOLOGY_STUB_VERDICT
        } else if out.stdout.contains(TOPOLOGY_STUB_ASKS) {
            TOPOLOGY_STUB_QUESTION
        } else {
            let mut left = self
                .questions_left
                .lock()
                .map_err(|_| UpstrokeError::Agent {
                    message: "topology stub lock poisoned".to_owned(),
                })?;
            if *left > 0 {
                *left -= 1;
                TOPOLOGY_STUB_QUESTION
            } else {
                "done"
            }
        };
        Ok(Outcome {
            status: OutcomeStatus::Completed,
            diff: String::new(),
            detail: Some(detail.to_owned()),
            session_id: None,
            usage: None,
            cost_usd: Some(0.01),
            transcript_path: PathBuf::new(),
            duration: out.duration,
        })
    }
}

/// The stub, shareable across the coordinator's pipeline threads.
struct SharedTopologyStubs(std::sync::Arc<TopologyStub>);

impl AdapterSource for SharedTopologyStubs {
    fn get(&self, id: &str) -> Option<&dyn AgentAdapter> {
        (id == TOPOLOGY_STUB).then_some(&*self.0 as &dyn AgentAdapter)
    }

    fn shared(&self) -> Option<std::sync::Arc<dyn AdapterSource + Send + Sync>> {
        Some(std::sync::Arc::new(Self(std::sync::Arc::clone(&self.0))))
    }
}

/// The same stub behind a source that cannot be shared: the step loop.
struct BorrowedTopologyStub<'a>(&'a TopologyStub);

impl AdapterSource for BorrowedTopologyStub<'_> {
    fn get(&self, id: &str) -> Option<&dyn AgentAdapter> {
        (id == TOPOLOGY_STUB).then_some(self.0 as &dyn AgentAdapter)
    }
}

fn topology_options(repo: &Path) -> RunOptions {
    let mut opts = options(repo);
    opts.legacy_writer = false;
    fs::create_dir_all(private_root_for(repo)).expect("the explicit private root");
    opts
}

/// Waits, bounded, until nothing holds the run: neither its lock nor its cleanup
/// lease. A run's agent-cleanup reapers keep its cleanup lease until every agent
/// process is gone (`rundir::WorktreeLock`'s acquisition says so where it refuses),
/// so a resume issued the instant `run_with` returns can meet a reaper still
/// settling and refuse overlapping ownership, as it should.
fn until_released(repo: &Path, run_id: &str) {
    let public = rundir::public_dir(repo, run_id);
    for _ in 0..1000 {
        if !rundir::is_running(&public) {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("run `{run_id}` was still held ten seconds after its command returned");
}

fn first_line_of_the_log(repo: &Path, run_id: &str) -> serde_json::Value {
    let log = fs::read_to_string(rundir::public_dir(repo, run_id).join("events.jsonl"))
        .expect("the run's event log");
    serde_json::from_str(log.lines().next().expect("a committed first line"))
        .expect("the first line is an event")
}

fn assert_merged_on_the_integration_branch(repo: &Path, report: &RunReport) {
    let merged = git_in(
        repo,
        &[
            "show",
            &format!("refs/heads/{}:agent-output.txt", report.branch),
        ],
    );
    assert!(
        merged.contains("edited by the topology stub"),
        "the integration branch holds the stub's edit: {merged}"
    );
}

/// Two tasks whose path hints are disjoint. Without hints each would take the
/// global dispatch lease (design 26: "an absent or repo-wide hint takes a global
/// lease"), and the two would never be admitted together.
#[cfg(unix)]
const TWO_INDEPENDENT_TASKS: &str = "## Implement the widget\n\
                                     <!-- upstroke: id=t1 depends= paths=widget/** -->\n\
                                     Make it.\n\n## Implement the gadget\n\
                                     <!-- upstroke: id=t2 depends= paths=gadget/** -->\n\
                                     Make that.\n";

fn private_dir_of(repo: &Path, run_id: &str) -> PathBuf {
    PathBuf::from(
        first_line_of_the_log(repo, run_id)["data"]["private_dir"]
            .as_str()
            .expect("run_started names its private half"),
    )
}

fn event_kinds(repo: &Path, run_id: &str) -> Vec<String> {
    fs::read_to_string(rundir::public_dir(repo, run_id).join("events.jsonl"))
        .expect("the run's event log")
        .lines()
        .map(|line| {
            serde_json::from_str::<serde_json::Value>(line).expect("an event")["event"]
                .as_str()
                .unwrap_or_default()
                .to_owned()
        })
        .collect()
}

/// The topology stub, also noting at every probe whether the run's owner record
/// was already published under the private root.
struct OwnerWitness {
    stub: TopologyStub,
    private_root: PathBuf,
    owner_at_probe: Mutex<Vec<bool>>,
}

impl AgentAdapter for OwnerWitness {
    fn id(&self) -> &'static str {
        self.stub.id()
    }

    fn probe(&self, runner: &dyn crate::runner::Runner) -> Result<Caps, UpstrokeError> {
        let published = fs::read_dir(self.private_root.join("runs")).is_ok_and(|runs| {
            runs.flatten()
                .any(|run| run.path().join("owner.json").is_file())
        });
        self.owner_at_probe
            .lock()
            .map_err(|_| UpstrokeError::Agent {
                message: "owner witness lock poisoned".to_owned(),
            })?
            .push(published);
        self.stub.probe(runner)
    }

    fn build(&self, run: &TaskRun) -> Result<CommandSpec, UpstrokeError> {
        self.stub.build(run)
    }

    fn parse(&self, out: &ProcessOutput) -> Result<Outcome, UpstrokeError> {
        self.stub.parse(out)
    }
}

struct BorrowedOwnerWitness<'a>(&'a OwnerWitness);

impl AdapterSource for BorrowedOwnerWitness<'_> {
    fn get(&self, id: &str) -> Option<&dyn AgentAdapter> {
        (id == TOPOLOGY_STUB).then_some(self.0 as &dyn AgentAdapter)
    }
}

/// The container-runtime seam observes only while armed, only on the arming
/// thread, and only by wrapping what production constructs; unarmed, and on any
/// other thread, it journals nothing, and constructs for an inspection the runtime
/// that answers as an absent one and for a runner exactly what production does.
#[test]
fn the_container_runtime_seam_observes_only_while_armed_and_only_on_its_own_thread() {
    use crate::engine::topology::entry::container_runtime;

    let journal = crate::runner::container::observed::Journal::default();
    drop(container_runtime::for_inspection());
    assert_eq!(
        journal.runtimes(),
        0,
        "an unarmed construction is not observed"
    );
    {
        let _armed = container_runtime::arm(&journal);
        drop(container_runtime::for_inspection());
        assert_eq!(
            journal.runtimes(),
            1,
            "an armed construction on this thread is observed"
        );
        std::thread::spawn(|| drop(container_runtime::for_inspection()))
            .join()
            .expect("the other thread constructs a runtime");
        assert_eq!(
            journal.runtimes(),
            1,
            "another thread's construction is not"
        );
        let identity = crate::runner::container::exec::RunIdentity {
            private_root: PathBuf::from("private-root"),
            run_id: "run".to_owned(),
            run_dir: PathBuf::from("run-dir"),
            incarnation: "incarnation".to_owned(),
            repo_key: "repo-key".to_owned(),
        };
        drop(container_runtime::for_runner(&identity));
        assert_eq!(
            journal.runtimes(),
            2,
            "a runner construction is observed with its identity"
        );
    }
    drop(container_runtime::for_inspection());
    assert_eq!(
        journal.runtimes(),
        2,
        "nothing is observed once the guard has dropped"
    );
    let snapshot = journal.snapshot();
    let runtimes = snapshot["runtimes"]
        .as_array()
        .expect("the journal's runtimes");
    assert!(
        runtimes.iter().all(|runtime| runtime["site"]
            .as_str()
            .is_some_and(|site| site.starts_with("src/engine/tests.rs:"))),
        "each construction names the call site that asked for it: {runtimes:?}"
    );
    assert!(
        runtimes[0]["identity"].is_null(),
        "an inspection runtime serves no run"
    );
    assert_eq!(runtimes[1]["identity"]["run_id"], "run");
    assert_eq!(runtimes[1]["identity"]["incarnation"], "incarnation");
    assert!(
        snapshot["operations"].as_array().is_some_and(Vec::is_empty),
        "constructing a runtime performs no operation"
    );
}

/// What one path under a private root is: its kind, its permission bits and its bytes or target.
#[derive(Debug, Clone, PartialEq, Eq)]
enum PrivateEntry {
    Directory { mode: u32 },
    File { mode: u32, bytes: Vec<u8> },
    Link { target: PathBuf },
}

/// Everything persistent under `root`, the root itself included, by path relative to it.
fn private_snapshot(root: &Path) -> std::collections::BTreeMap<PathBuf, PrivateEntry> {
    snapshot_under(root, false, "")
}

fn private_snapshot_in(
    root: &Path,
    case: &str,
) -> std::collections::BTreeMap<PathBuf, PrivateEntry> {
    snapshot_under(root, false, case)
}

fn snapshot_under(
    top: &Path,
    outside_git: bool,
    case: &str,
) -> std::collections::BTreeMap<PathBuf, PrivateEntry> {
    fn mode(metadata: &fs::Metadata) -> u32 {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            metadata.permissions().mode()
        }
        #[cfg(not(unix))]
        {
            u32::from(metadata.permissions().readonly())
        }
    }
    let at = if case.is_empty() {
        String::new()
    } else {
        format!("{case}: ")
    };
    let failed = |what: &str, path: &Path, error: &std::io::Error| {
        format!(
            "{at}the snapshot of {}: {what} {}: {error}",
            top.display(),
            path.display()
        )
    };
    let mut entries = std::collections::BTreeMap::new();
    let first = fs::symlink_metadata(top)
        .unwrap_or_else(|error| panic!("{}", failed("the metadata of", top, &error)));
    entries.insert(
        PathBuf::new(),
        PrivateEntry::Directory { mode: mode(&first) },
    );
    let mut pending = vec![top.to_path_buf()];
    while let Some(directory) = pending.pop() {
        let listed = fs::read_dir(&directory)
            .unwrap_or_else(|error| panic!("{}", failed("listing", &directory, &error)));
        for entry in listed {
            let path = entry
                .unwrap_or_else(|error| panic!("{}", failed("an entry of", &directory, &error)))
                .path();
            let relative = path
                .strip_prefix(top)
                .expect("under the snapshot's top")
                .to_path_buf();
            if outside_git && relative == Path::new(".git") {
                continue;
            }
            let metadata = fs::symlink_metadata(&path)
                .unwrap_or_else(|error| panic!("{}", failed("the metadata of", &path, &error)));
            let found = if metadata.file_type().is_symlink() {
                PrivateEntry::Link {
                    target: fs::read_link(&path).unwrap_or_else(|error| {
                        panic!("{}", failed("the target of", &path, &error))
                    }),
                }
            } else if metadata.is_dir() {
                pending.push(path.clone());
                PrivateEntry::Directory {
                    mode: mode(&metadata),
                }
            } else {
                PrivateEntry::File {
                    mode: mode(&metadata),
                    bytes: fs::read(&path)
                        .unwrap_or_else(|error| panic!("{}", failed("reading", &path, &error))),
                }
            };
            entries.insert(relative, found);
        }
    }
    entries
}

/// The paths whose entry differs between two snapshots, each with how, and never its bytes.
fn moved_entries(
    before: &std::collections::BTreeMap<PathBuf, PrivateEntry>,
    after: &std::collections::BTreeMap<PathBuf, PrivateEntry>,
) -> Vec<String> {
    let mut moved = Vec::new();
    for (path, entry) in after {
        match before.get(path) {
            None => moved.push(format!("created {}", path.display())),
            Some(earlier) if earlier != entry => moved.push(format!("changed {}", path.display())),
            Some(_) => {}
        }
    }
    for path in before.keys().filter(|path| !after.contains_key(*path)) {
        moved.push(format!("removed {}", path.display()));
    }
    moved
}

fn every_ref(repo: &Path) -> String {
    git_in(repo, &["for-each-ref", "--format=%(refname) %(objectname)"])
}

#[derive(Debug, Clone, Copy)]
enum IncludeState {
    Absent,
    Changed,
}

/// Leaves `root`'s include absent — its whole `git` directory gone — or holding other bytes in
/// a directory a writer would tighten, so that publishing it is visible in every path, byte and
/// mode it touches.
fn put_include(root: &Path, state: IncludeState) {
    let directory = root.join("git");
    match state {
        IncludeState::Absent => {
            if directory.exists() {
                fs::remove_dir_all(&directory).expect("the include's directory, removed");
            }
        }
        IncludeState::Changed => {
            fs::create_dir_all(&directory).expect("the include's directory");
            fs::write(
                directory.join("recorded-objects.gitconfig"),
                "[core]\n\tuseReplaceRefs = true\n",
            )
            .expect("an include holding other bytes");
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt as _;
                fs::set_permissions(&directory, fs::Permissions::from_mode(0o755))
                    .expect("a directory the include's writer would tighten");
            }
        }
    }
}

/// Runs [`recorded_shell_helper`] in a process of its own whose `PATH` starts with `shells`.
#[cfg(unix)]
fn with_shells_on_path(
    shells: &Path,
    repo: &Path,
    config: &Path,
    mode: &str,
) -> crate::agent::proc::test_support::Isolated {
    let mut directories = vec![shells.to_path_buf()];
    directories.extend(std::env::split_paths(
        &std::env::var_os("PATH").unwrap_or_default(),
    ));
    let tree = temp_engine_scratch("recorded-shell-child");
    let stdout = tree.path().join("stdout");
    let stderr = tree.path().join("stderr");
    let mut helper = Command::new(std::env::current_exe().expect("this test binary"));
    helper
        .args([
            "--exact",
            "engine::tests::topology_public::recorded_shell_helper",
            "--ignored",
            "--nocapture",
        ])
        .env("PATH", std::env::join_paths(directories).expect("a PATH"))
        .env("UPSTROKE_RECORDED_SHELL_REPO", repo)
        .env("UPSTROKE_RECORDED_SHELL_CONFIG", config)
        .env("UPSTROKE_RECORDED_SHELL_MODE", mode)
        .stdin(std::process::Stdio::null())
        .stdout(fs::File::create(&stdout).expect("the helper's stdout file"))
        .stderr(fs::File::create(&stderr).expect("the helper's stderr file"));
    let status = RecordedShellScope::start(helper).wait(Duration::from_secs(300));
    crate::agent::proc::test_support::Isolated {
        status,
        stdout: fs::read_to_string(&stdout).unwrap_or_default(),
        stderr: fs::read_to_string(&stderr).unwrap_or_default(),
    }
}

#[cfg(unix)]
struct RecordedShellScope {
    anchor: std::process::Child,
    group: libc::pid_t,
    helper: Option<std::process::Child>,
    settled: bool,
}

#[cfg(unix)]
impl RecordedShellScope {
    fn start(mut helper: Command) -> Self {
        use std::os::unix::process::CommandExt as _;

        let mut anchor = Command::new("/bin/sleep")
            .arg("600")
            .process_group(0)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .expect("the recorded-shell helper's group anchor");
        let Ok(group) = libc::pid_t::try_from(anchor.id()) else {
            let _ = anchor.kill();
            let _ = anchor.wait();
            panic!("the group anchor's pid {} is not a process id", anchor.id());
        };
        let mut scope = Self {
            anchor,
            group,
            helper: None,
            settled: false,
        };
        scope.helper = Some(
            helper
                .process_group(group)
                .spawn()
                .expect("the helper process"),
        );
        scope
    }

    fn wait(&mut self, bound: Duration) -> Option<std::process::ExitStatus> {
        let deadline = std::time::Instant::now() + bound;
        let ended = loop {
            match self.helper.as_mut().map(std::process::Child::try_wait) {
                Some(Ok(Some(status))) => break Some(status),
                Some(Err(error)) => {
                    let settled = self.settle();
                    panic!("poll the recorded-shell helper: {error}; its group: {settled:?}");
                }
                Some(Ok(None)) | None => {}
            }
            if std::time::Instant::now() >= deadline {
                break None;
            }
            crate::workspace_manager::fixture::rest(Duration::from_millis(10));
        };
        if let Err(error) = self.settle() {
            panic!("the recorded-shell helper's group: {error}");
        }
        ended
    }

    fn settle(&mut self) -> Result<(), String> {
        self.settled = true;
        let mut problems = Vec::new();
        // SAFETY: `group` is the pid of `anchor`, this scope's own child, which leads the group and
        // is collected only below, after this signal; until then the id is this child's and
        // cannot be reused, so the signal reaches the anchor and every process still in its group
        // (the helper, if it has not ended, and whatever of its descendants stayed in the group)
        // and nothing else.
        if unsafe { libc::kill(-self.group, libc::SIGKILL) } != 0 {
            problems.push(format!(
                "SIGKILL to group {}: {}",
                self.group,
                std::io::Error::last_os_error()
            ));
        }
        let bound = crate::agent::proc::test_support::ISOLATED_CHILD_COLLECTION_BOUND;
        let deadline = std::time::Instant::now() + bound;
        let mut helper = self.helper.is_none();
        let mut anchor = false;
        while !(helper && anchor) {
            for (what, child, done) in [
                ("helper", self.helper.as_mut(), &mut helper),
                ("group anchor", Some(&mut self.anchor), &mut anchor),
            ] {
                let Some(child) = child.filter(|_| !*done) else {
                    continue;
                };
                match child.try_wait() {
                    Ok(Some(_)) => *done = true,
                    Ok(None) => {}
                    Err(error) => {
                        problems.push(format!("collect the {what}: {error}"));
                        *done = true;
                    }
                }
            }
            if helper && anchor {
                break;
            }
            if std::time::Instant::now() >= deadline {
                problems.push(format!(
                    "helper collected {helper}, group anchor collected {anchor}, {bound:?} after \
                     the SIGKILL"
                ));
                break;
            }
            crate::workspace_manager::fixture::rest(Duration::from_millis(10));
        }
        if problems.is_empty() {
            Ok(())
        } else {
            Err(problems.join("; "))
        }
    }
}

#[cfg(unix)]
impl Drop for RecordedShellScope {
    fn drop(&mut self) {
        if self.settled {
            return;
        }
        if let Err(error) = self.settle() {
            crate::workspace_manager::fixture::say(&format!(
                "the recorded-shell helper's group, settled on unwind: {error}"
            ));
        }
    }
}

#[cfg(unix)]
const INHERITED_RUN_ID: &str = "UPSTROKE_INHERITED_RUN_ID";

/// One pool, `claude-max`, for the topology stub's agent, in a file outside the checkout.
fn stub_pool_file(tree: &ScratchTree) -> PathBuf {
    let path = tree.path().join("pools.toml");
    fs::write(
        &path,
        "[pools.claude-max]\nkind = \"subscription-window\"\nagent = \"claude-code\"\n",
    )
    .expect("the pools file");
    path
}

/// Cuts a run's log after the first committed line whose event is `kind` and that `matches`,
/// as a coordinator that died just after appending it leaves the log: a committed prefix.
fn execution_roots_under(private_root: &Path) -> Vec<String> {
    let workspaces = private_root.join("workspaces");
    let keys = match fs::read_dir(&workspaces) {
        Ok(keys) => keys,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Vec::new(),
        Err(error) => panic!("list {}: {error}", workspaces.display()),
    };
    let mut roots = Vec::new();
    for key in keys {
        let key = key.expect("a repository namespace").path();
        for root in
            fs::read_dir(&key).unwrap_or_else(|error| panic!("list {}: {error}", key.display()))
        {
            roots.push(
                root.expect("an execution root")
                    .file_name()
                    .to_string_lossy()
                    .into_owned(),
            );
        }
    }
    roots.sort();
    roots
}

fn recorded_execution_root(repo: &Path, run_id: &str) -> PathBuf {
    PathBuf::from(
        first_line_of_the_log(repo, run_id)["data"]["execution_root"]
            .as_str()
            .expect("the run records its execution root"),
    )
}

fn execution_namespaces(repo: &Path) -> Vec<String> {
    let workspaces = private_root_for(repo).join("workspaces");
    let mut keys: Vec<String> = match fs::read_dir(&workspaces) {
        Ok(listed) => listed
            .map(|entry| {
                entry
                    .expect("an entry of the workspaces directory")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(error) => panic!("list {}: {error}", workspaces.display()),
    };
    keys.sort();
    keys
}

/// Two implementation tasks, the second on top of the first, each held to one
/// attempt on one rung.
const ONE_ATTEMPT_PLAN: &str = "## Implement the widget\n\
                                <!-- upstroke: id=t1 kind=implement depends= -->\n\
                                Make it.\n\n## Implement the gadget\n\
                                <!-- upstroke: id=t2 kind=implement depends=t1 -->\n\
                                Make that, on top of the widget.\n";

const ONE_ATTEMPT_ROUTING: &str =
    "[routing]\nimplement = { chain = [\"small\"], attempts_per = 1 }\n";

fn log_events(repo: &Path, run_id: &str) -> Vec<serde_json::Value> {
    fs::read_to_string(rundir::public_dir(repo, run_id).join("events.jsonl"))
        .expect("the run's event log")
        .lines()
        .map(|line| serde_json::from_str(line).expect("a committed event"))
        .collect()
}

/// The model the default bindings give the frontier tier (`catalog::example_binding`).
const FRONTIER_MODEL: &str = "claude-opus-5";

/// The mark a task's body carries to make its workers below the frontier end without an
/// edit, so that its ladder must escalate onto the frontier.
const ESCALATES: &str = "UPSTROKE-ESCALATES";

/// A ladder from the mid tier onto the frontier for implementation tasks, an approval once the
/// run has reported half a cent of spend, and nobody at a terminal.
const SPEND_APPROVAL_CONFIG: &str = "[routing]\n\
     implement = { chain = [\"mid\", \"frontier\"], attempts_per = 1 }\n\n\
     [interaction]\nmode = \"never\"\nask_before = { frontier_escalation_over_usd = 0.005 }\n";

/// What [`ObservedStub`] was asked to build.
#[derive(Debug, Clone)]
struct Built {
    model: String,
    reviewer: bool,
    prompt: String,
}

/// The topology stub, recording every worker and reviewer it is asked to build: the model, whether
/// it reviews, and the prompt it was handed. A worker below the frontier tier whose prompt
/// carries [`ESCALATES`] ends without an edit.
struct ObservedStub {
    stub: TopologyStub,
    built: Mutex<Vec<Built>>,
}

impl ObservedStub {
    fn new(questions: usize) -> Self {
        Self {
            stub: TopologyStub::new(TOPOLOGY_STUB_EDIT, questions),
            built: Mutex::new(Vec::new()),
        }
    }

    fn built(&self) -> Vec<Built> {
        self.built
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// The model each worker ran on, in order.
    fn workers(&self) -> Vec<String> {
        self.built()
            .into_iter()
            .filter(|built| !built.reviewer)
            .map(|built| built.model)
            .collect()
    }
}

impl AgentAdapter for ObservedStub {
    fn id(&self) -> &'static str {
        self.stub.id()
    }

    fn probe(&self, runner: &dyn crate::runner::Runner) -> Result<Caps, UpstrokeError> {
        self.stub.probe(runner)
    }

    fn build(&self, run: &TaskRun) -> Result<CommandSpec, UpstrokeError> {
        let reviewer = run.profile.permissions == PermissionMode::ReadOnly;
        self.built
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(Built {
                model: run.profile.model.clone(),
                reviewer,
                prompt: run.prompt.clone(),
            });
        if !reviewer && run.profile.model != FRONTIER_MODEL && run.prompt.contains(ESCALATES) {
            return Ok(shell_spec("exit 0"));
        }
        self.stub.build(run)
    }

    fn parse(&self, out: &ProcessOutput) -> Result<Outcome, UpstrokeError> {
        self.stub.parse(out)
    }
}

/// [`ObservedStub`], shareable across the coordinator's pipeline threads.
struct SharedObserved(std::sync::Arc<ObservedStub>);

impl AdapterSource for SharedObserved {
    fn get(&self, id: &str) -> Option<&dyn AgentAdapter> {
        (id == TOPOLOGY_STUB).then_some(&*self.0 as &dyn AgentAdapter)
    }

    fn shared(&self) -> Option<std::sync::Arc<dyn AdapterSource + Send + Sync>> {
        Some(std::sync::Arc::new(Self(std::sync::Arc::clone(&self.0))))
    }
}

/// [`ObservedStub`] behind a source that cannot be shared: the step loop.
struct BorrowedObserved<'a>(&'a ObservedStub);

impl AdapterSource for BorrowedObserved<'_> {
    fn get(&self, id: &str) -> Option<&dyn AgentAdapter> {
        (id == TOPOLOGY_STUB).then_some(self.0 as &dyn AgentAdapter)
    }
}

/// One task whose ladder escalates from the mid tier onto the frontier.
fn escalating_plan() -> String {
    format!("## One\n<!-- upstroke: id=t1 kind=implement depends= -->\n{ESCALATES}\n")
}

#[cfg(unix)]
#[test]
fn pr488_run_survives_lost_notifier() {
    use std::io::{Read, Write};
    use std::process::Stdio;

    const CHILD: &str = "PR488_LOST_STDERR_CHILD";
    if std::env::var_os(CHILD).is_some() {
        std::io::stdin().read_exact(&mut [0]).expect("parent ready");
        topology_status::a_parked_schema_4_question_is_shown_answered_once_and_ingested_on_resume();
        return;
    }

    for closed in [false, true] {
        let mut child = Command::new(std::env::current_exe().expect("test binary"))
            .args([
                "--exact",
                "engine::tests::pr488_run_survives_lost_notifier",
                "--nocapture",
            ])
            .env(CHILD, "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("start child");
        if closed {
            drop(child.stderr.take());
        }
        child
            .stdin
            .take()
            .expect("child stdin")
            .write_all(b"x")
            .expect("release child");
        let out = child.wait_with_output().expect("wait for child");
        assert!(
            out.status.success(),
            "closed={closed} {}\n{}",
            out.status,
            String::from_utf8_lossy(&out.stdout)
        );
    }
}

#[cfg(unix)]
#[test]
fn cli_notifier_waiting_discards_closed_stderr_without_panicking() {
    use crate::interaction::{CliNotifier, Notifier};
    use std::io::{Read, Write};
    use std::process::Stdio;

    const DRIVER: &str = "PR488_WAITING_CLOSED_STDERR_DRIVER";
    const CHILD: &str = "PR488_WAITING_CLOSED_STDERR_CHILD";
    if std::env::var_os(CHILD).is_some() {
        std::io::stdin().read_exact(&mut [0]).expect("parent ready");
        CliNotifier.waiting("pool claude-max exhausted; waiting 5m");
        return;
    }
    if std::env::var_os(DRIVER).is_none() {
        run_in_isolated_driver(
            "engine::tests::cli_notifier_waiting_discards_closed_stderr_without_panicking",
            DRIVER,
        );
        return;
    }

    for closed in [false, true] {
        let mut child = Command::new(std::env::current_exe().expect("test binary"))
            .args([
                "--exact",
                "engine::tests::cli_notifier_waiting_discards_closed_stderr_without_panicking",
                "--nocapture",
            ])
            .env_remove(DRIVER)
            .env(CHILD, "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("start child");
        let mut stdout = child.stdout.take().expect("child stdout");
        let stdout_reader = std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = stdout.read_to_end(&mut buf);
            buf
        });
        let stderr_reader = if closed {
            drop(child.stderr.take());
            None
        } else {
            let mut stderr = child.stderr.take().expect("child stderr");
            Some(std::thread::spawn(move || {
                let mut buf = Vec::new();
                let _ = stderr.read_to_end(&mut buf);
                buf
            }))
        };
        child
            .stdin
            .take()
            .expect("child stdin")
            .write_all(b"x")
            .expect("release child");
        let deadline = std::time::Instant::now() + Duration::from_secs(15);
        let status = wait_child_bounded(&mut child, deadline, "cli_notifier_waiting");
        let out_stdout = stdout_reader.join().unwrap_or_default();
        let out_stderr = stderr_reader
            .and_then(|h| h.join().ok())
            .unwrap_or_default();
        assert!(
            status.success(),
            "closed={closed} {status}\nstdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&out_stdout),
            String::from_utf8_lossy(&out_stderr)
        );
        if !closed {
            assert!(
                String::from_utf8_lossy(&out_stderr)
                    .contains("pool claude-max exhausted; waiting 5m"),
                "open stderr should carry waiting line: {}",
                String::from_utf8_lossy(&out_stderr)
            );
        }
    }
}

#[cfg(unix)]
fn wait_child_bounded(
    child: &mut std::process::Child,
    deadline: std::time::Instant,
    label: &str,
) -> std::process::ExitStatus {
    loop {
        if let Some(status) = child.try_wait().expect("poll child") {
            return status;
        }
        if std::time::Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("{label}: child did not exit before deadline");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Runs a closed-stderr pipe test inside a dedicated single-test driver process
/// so concurrent `libc::fork()` calls in sibling library tests cannot inherit
/// the pipe's read end and hold it open past `drop(child.stderr.take())`.
#[cfg(unix)]
fn run_in_isolated_driver(test_name: &str, driver_env: &str) {
    use std::io::Read;
    use std::process::Stdio;
    let mut driver = Command::new(std::env::current_exe().expect("test binary"))
        .args(["--exact", test_name, "--nocapture"])
        .env(driver_env, "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start isolated driver");
    let mut stdout = driver.stdout.take().expect("driver stdout");
    let out_reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stdout.read_to_end(&mut buf);
        buf
    });
    let mut stderr = driver.stderr.take().expect("driver stderr");
    let err_reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stderr.read_to_end(&mut buf);
        buf
    });
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    let status = wait_child_bounded(&mut driver, deadline, test_name);
    let out = out_reader.join().unwrap_or_default();
    let err = err_reader.join().unwrap_or_default();
    assert!(
        status.success(),
        "{test_name} isolated driver failed ({status})\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&out),
        String::from_utf8_lossy(&err)
    );
}

#[cfg(unix)]
#[test]
fn detached_wait_returns_error_instead_of_panicking_when_stderr_fails_before_wait() {
    use crate::interaction::{AnswerSource, EventLogAnswers, Sleeper};
    use crate::ir::{Answer, Question, QuestionId, QuestionKind, TaskId};
    use std::cell::RefCell;
    use std::io::{Read, Write};
    use std::process::Stdio;

    const DRIVER: &str = "PR488_DETACHED_OPEN_CLOSED_STDERR_DRIVER";
    const CHILD: &str = "PR488_DETACHED_OPEN_CLOSED_STDERR_CHILD";
    if let Some(mode) = std::env::var_os(CHILD) {
        struct BoundedSleeper(RefCell<Vec<Duration>>);
        impl Sleeper for BoundedSleeper {
            fn sleep(&self, duration: Duration) {
                let mut sleeps = self.0.borrow_mut();
                assert!(sleeps.len() < 4, "unexpected excess poll {duration:?}");
                sleeps.push(duration);
            }
        }

        std::io::stdin().read_exact(&mut [0]).expect("parent ready");
        let tree = temp_engine_scratch("detached-stderr-open");
        let sleeper = BoundedSleeper(RefCell::new(Vec::new()));
        let answers = EventLogAnswers::with_poll(
            tree.path().to_path_buf(),
            Duration::from_secs(1),
            Duration::from_secs(1),
            &sleeper,
        );
        let question = Question {
            id: QuestionId::from("q-pr488-open"),
            kind: QuestionKind::Unblock,
            affected_tasks: vec![TaskId::from("t1")],
            context: "waiting on answer".to_owned(),
            options: Vec::new(),
        };
        let result = answers.resolve(&question);
        if mode == "closed" {
            let err = result.expect_err("closed stderr must return Err instead of panicking");
            assert!(
                matches!(
                    err,
                    UpstrokeError::Filesystem {
                        operation: "write",
                        ref path,
                        ..
                    } if path == Path::new("standard error")
                ),
                "expected Filesystem write error on standard error, got {err:?}"
            );
            assert!(
                sleeper.0.borrow().is_empty(),
                "failed opening write should return before sleeping"
            );
        } else {
            assert_eq!(result.expect("open stderr resolves"), Answer::Unanswered);
            assert_eq!(*sleeper.0.borrow(), vec![Duration::from_secs(1)]);
        }
        return;
    }

    if std::env::var_os(DRIVER).is_none() {
        run_in_isolated_driver(
            "engine::tests::detached_wait_returns_error_instead_of_panicking_when_stderr_fails_before_wait",
            DRIVER,
        );
        return;
    }

    for closed in [false, true] {
        let mut child = Command::new(std::env::current_exe().expect("test binary"))
            .args([
                "--exact",
                "engine::tests::detached_wait_returns_error_instead_of_panicking_when_stderr_fails_before_wait",
                "--nocapture",
            ])
            .env_remove(DRIVER)
            .env(CHILD, if closed { "closed" } else { "open" })
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("start child");
        let mut stdout = child.stdout.take().expect("child stdout");
        let stdout_reader = std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = stdout.read_to_end(&mut buf);
            buf
        });
        let stderr_reader = if closed {
            drop(child.stderr.take());
            None
        } else {
            let mut stderr = child.stderr.take().expect("child stderr");
            Some(std::thread::spawn(move || {
                let mut buf = Vec::new();
                let _ = stderr.read_to_end(&mut buf);
                buf
            }))
        };
        child
            .stdin
            .take()
            .expect("child stdin")
            .write_all(b"x")
            .expect("release child");
        let deadline = std::time::Instant::now() + Duration::from_secs(15);
        let status = wait_child_bounded(&mut child, deadline, "detached_wait_before");
        let out_stdout = stdout_reader.join().unwrap_or_default();
        let out_stderr = stderr_reader
            .and_then(|h| h.join().ok())
            .unwrap_or_default();
        assert!(
            status.success(),
            "closed={closed} {status}\nstdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&out_stdout),
            String::from_utf8_lossy(&out_stderr)
        );
        if !closed {
            let stderr = String::from_utf8_lossy(&out_stderr);
            assert!(
                stderr.contains("Nobody is attached to this run"),
                "{stderr}"
            );
            assert!(stderr.contains("no answer arrived for"), "{stderr}");
        }
    }
}

#[cfg(unix)]
#[test]
fn detached_wait_returns_error_instead_of_panicking_when_stderr_closes_during_wait() {
    use crate::interaction::{AnswerSource, EventLogAnswers, Sleeper};
    use crate::ir::{Question, QuestionId, QuestionKind, TaskId};
    use std::cell::Cell;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::process::Stdio;

    const DRIVER: &str = "PR488_DETACHED_END_CLOSED_STDERR_DRIVER";
    const CHILD: &str = "PR488_DETACHED_END_CLOSED_STDERR_CHILD";
    const READY: &str = "PR488_SYNC_BEFORE_SECOND_WRITE";
    if std::env::var_os(CHILD).is_some() {
        struct SyncSleeper(Cell<u32>);
        impl Sleeper for SyncSleeper {
            fn sleep(&self, _duration: Duration) {
                let calls = self.0.get() + 1;
                self.0.set(calls);
                assert_eq!(calls, 1, "expected a single 1s sleep before budget expiry");
                let mut stdout = std::io::stdout();
                // Frame the marker with a leading newline because libtest prints
                // `test <name> ... ` without a newline under RUST_TEST_THREADS=1.
                writeln!(stdout, "\n{READY}").expect("signal parent");
                stdout.flush().expect("flush signal");
                std::io::stdin()
                    .read_exact(&mut [0])
                    .expect("parent closed stderr");
            }
        }

        let tree = temp_engine_scratch("detached-stderr-end");
        let sleeper = SyncSleeper(Cell::new(0));
        let answers = EventLogAnswers::with_poll(
            tree.path().to_path_buf(),
            Duration::from_secs(1),
            Duration::from_secs(1),
            &sleeper,
        );
        let question = Question {
            id: QuestionId::from("q-pr488-end"),
            kind: QuestionKind::Unblock,
            affected_tasks: vec![TaskId::from("t1")],
            context: "waiting on answer".to_owned(),
            options: Vec::new(),
        };
        let err = answers
            .resolve(&question)
            .expect_err("closing stderr during wait must return Err on final notice");
        assert!(
            matches!(
                err,
                UpstrokeError::Filesystem {
                    operation: "write",
                    ref path,
                    ..
                } if path == Path::new("standard error")
            ),
            "expected Filesystem write error on standard error, got {err:?}"
        );
        return;
    }

    if std::env::var_os(DRIVER).is_none() {
        run_in_isolated_driver(
            "engine::tests::detached_wait_returns_error_instead_of_panicking_when_stderr_closes_during_wait",
            DRIVER,
        );
        return;
    }

    let mut child = Command::new(std::env::current_exe().expect("test binary"))
        .args([
            "--exact",
            "engine::tests::detached_wait_returns_error_instead_of_panicking_when_stderr_closes_during_wait",
            "--nocapture",
        ])
        .env_remove(DRIVER)
        .env(CHILD, "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start child");
    let stdout = child.stdout.take().expect("child stdout");
    let (tx, rx) = std::sync::mpsc::channel::<Option<String>>();
    let reader = std::thread::spawn(move || {
        let mut reader = BufReader::new(stdout);
        loop {
            let mut line = String::new();
            match reader.read_line(&mut line) {
                Ok(0) | Err(_) => {
                    let _ = tx.send(None);
                    break;
                }
                Ok(_) => {
                    if tx.send(Some(line)).is_err() {
                        break;
                    }
                }
            }
        }
    });
    let deadline = std::time::Instant::now() + Duration::from_secs(15);
    let mut seen_ready = false;
    let mut captured_stdout = String::new();
    loop {
        let remaining = deadline.saturating_duration_since(std::time::Instant::now());
        if remaining.is_zero() {
            let _ = child.kill();
            let _ = child.wait();
            panic!("timed out waiting for child readiness marker:\n{captured_stdout}");
        }
        match rx.recv_timeout(remaining) {
            Ok(Some(line)) => {
                captured_stdout.push_str(&line);
                let trimmed = line.trim();
                if trimmed == READY || trimmed.ends_with(READY) {
                    seen_ready = true;
                    break;
                }
            }
            Ok(None) | Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                let _ = child.kill();
                let _ = child.wait();
                panic!("timed out reading child readiness marker:\n{captured_stdout}");
            }
        }
    }
    assert!(
        seen_ready,
        "child did not reach sleep before exiting:\n{captured_stdout}"
    );
    drop(child.stderr.take());
    child
        .stdin
        .take()
        .expect("child stdin")
        .write_all(b"g")
        .expect("resume child");
    // Bound child exit FIRST (killing and reaping on timeout so stdout closes)
    // before draining remaining lines or joining the reader thread.
    let status = wait_child_bounded(&mut child, deadline, "detached_wait_during");
    while let Ok(Some(line)) = rx.try_recv() {
        captured_stdout.push_str(&line);
    }
    let _ = reader.join();
    while let Ok(Some(line)) = rx.try_recv() {
        captured_stdout.push_str(&line);
    }
    assert!(
        status.success(),
        "closing stderr during wait failed ({status}):\n{captured_stdout}"
    );
}
