// Allowlist placement: the funnel section of `effects/allowlist.toml`, which
// carries this module's review clause. `effect_site_inventory.mechanism` (2).
#![allow(clippy::disallowed_methods, clippy::disallowed_types)]
#![forbid(clippy::disallowed_macros)]

pub mod census;
mod client;
mod codec;
mod diagnostics;
pub mod env;
pub mod exec;
mod hooks;
pub mod intent;
mod intent_store;
mod lifecycle;
mod ops;
pub mod resolve;
pub mod runtime;
pub mod view;

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::agent::ProcessOutput;
use crate::agent::proc::{self, ProcessFailure};
use crate::error::UpstrokeError;
use crate::runner::Cancellation;
use crate::topology::effects::ProcessSite;
use crate::util;

pub(in crate::runner::container) fn monotonic_now() -> Instant {
    Instant::now()
}

pub(in crate::runner::container) fn env_var_os(key: &str) -> Option<std::ffi::OsString> {
    std::env::var_os(key)
}

use client::{
    ATTACHED_START_POLL, AttachedClient, CLIENT_GRACE, ClientRecord, ClientSettlement, NotStarted,
    await_started, combined_removal, delivery_verdict,
};
use codec::{
    CONTAINER_STATE_FORMAT, ImageInspectionRaw, PS_FORMAT, QuestionStop, docker_create_arguments,
    exit_status_of, image_environment_of, listed_state, liveness_of, mount_argument,
    mount_option_refusal, parse_image_inspection, parse_ps_output, unfinished,
};
use diagnostics::{is_absent, refused, settle_remove, settle_stop};
use runtime::{
    ContainerExecution, ContainerRuntime, ContainerTrace, CreatedContainer, DiscoveredContainer,
    Liveness, QuestionBound, RuntimeError, RuntimeOp, Settled, StopMode, ViewAction,
};

pub use diagnostics::{REMOVAL_IN_PROGRESS, classify_docker_failure, is_unreachable_diagnostic};
pub use hooks::{ContainerHooks, HarnessHooks, NoHooks};
pub use intent_store::{
    FoundIntent, StagedIntent, list_intents, list_staged_intents, read_intent, remove_intent,
    remove_staged_intent, write_intent,
};
pub use lifecycle::{
    CancelResidue, CauseFate, ContainerToRelease, LaunchPlan, Launched, ReleaseFailure,
    TERMINATION_OBSERVATIONS, cancel_reached, observe_terminated, reclaim, release,
    release_classified,
};
pub use ops::{StartFailure, mount_git_view, remove_container, stop_container, unmount_git_view};
pub(in crate::runner::container) use ops::{create_container, start_container};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitViewRequest {
    pub path: PathBuf,
    pub workspace: PathBuf,
    pub head: Option<String>,
}

pub trait GitView: Send + Sync {
    fn materialize(&self, request: &GitViewRequest) -> Result<PathBuf, UpstrokeError>;

    fn discard(&self, path: &Path) -> Result<(), UpstrokeError>;
}

#[derive(Debug, Clone, Default)]
pub struct DisposableDirView {
    trace: ContainerTrace,
}

impl DisposableDirView {
    #[must_use]
    pub fn new(trace: ContainerTrace) -> Self {
        Self { trace }
    }
}

impl GitView for DisposableDirView {
    fn materialize(&self, request: &GitViewRequest) -> Result<PathBuf, UpstrokeError> {
        fs::create_dir_all(&request.path).map_err(|source| UpstrokeError::Io {
            path: request.path.clone(),
            source,
        })?;
        self.trace.view(ViewAction::Materialized, &request.path);
        Ok(request.path.clone())
    }

    fn discard(&self, path: &Path) -> Result<(), UpstrokeError> {
        racing_removal(path, || fs::remove_dir_all(path))?;
        self.trace.view(ViewAction::Discarded, path);
        Ok(())
    }
}

pub const RACING_ACCESS_ATTEMPTS: usize = 64;

pub const RACING_YIELD_ATTEMPTS: usize = 16;

pub const RACING_SLEEP: Duration = Duration::from_millis(10);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RacingPause {
    Yield,
    Sleep,
    Done,
}

fn racing_pause_after(failed: usize) -> RacingPause {
    if failed >= RACING_ACCESS_ATTEMPTS {
        RacingPause::Done
    } else if failed <= RACING_YIELD_ATTEMPTS {
        RacingPause::Yield
    } else {
        RacingPause::Sleep
    }
}

fn racing_pause(failed: usize) {
    let pause = racing_pause_after(failed);
    note_racing_attempt(failed, pause);
    match pause {
        RacingPause::Yield => racing_yield(),
        RacingPause::Sleep => racing_sleep(RACING_SLEEP),
        RacingPause::Done => {}
    }
}

#[cfg(not(test))]
#[inline]
fn note_racing_attempt(_failed: usize, _pause: RacingPause) {}

#[cfg(not(test))]
#[inline]
fn racing_yield() {
    std::thread::yield_now();
}

#[cfg(not(test))]
#[inline]
fn racing_sleep(duration: Duration) {
    std::thread::sleep(duration);
}

fn racing_removal(
    path: &Path,
    mut remove: impl FnMut() -> Result<(), std::io::Error>,
) -> Result<bool, UpstrokeError> {
    let mut last = None;
    for attempt in 0..RACING_ACCESS_ATTEMPTS {
        match remove() {
            Ok(()) => return Ok(true),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Err(error) => {
                last = Some(error);
                racing_pause(attempt + 1);
            }
        }
    }
    Err(UpstrokeError::Io {
        path: path.to_path_buf(),
        source: last.unwrap_or_else(|| {
            std::io::Error::other("the path could not be removed and reported no reason")
        }),
    })
}

/// Who closes the window between a coordinator's death and its containers being
/// reclaimed (`decisions.admission_and_leases.permits.os_matrix`):
///
/// - Linux and macOS (`cfg(unix)`): the cleanup reaper survives coordinator
///   death and kills labeled containers, closing the **orphan window**.
/// - Windows: **no reaper**; ambient and per-invocation Job Objects end host
///   descendants, and containers are reclaimed at the **next write-command
///   start** (orphan window until then; **a portable watchdog is deferred**).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum OrphanWindow {
    /// `cfg(unix)`: the cleanup reaper outlives the coordinator and kills its
    /// labeled containers.
    ClosedByTheUnixReaper,
    /// Windows: containers survive until the next write command's startup
    /// census.
    UntilNextWriteCommandStart,
}

impl OrphanWindow {
    pub const ALL: &'static [Self] = &[
        Self::ClosedByTheUnixReaper,
        Self::UntilNextWriteCommandStart,
    ];

    #[must_use]
    pub const fn closed_by_a_reaper(self) -> bool {
        match self {
            Self::ClosedByTheUnixReaper => true,
            Self::UntilNextWriteCommandStart => false,
        }
    }
}

#[must_use]
pub const fn orphan_window() -> OrphanWindow {
    #[cfg(unix)]
    {
        OrphanWindow::ClosedByTheUnixReaper
    }
    #[cfg(not(unix))]
    {
        OrphanWindow::UntilNextWriteCommandStart
    }
}

pub const DOCKER_PROGRAM: &str = "docker";

const QUESTION_BOUND: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Default)]
pub struct DockerCli {
    trace: ContainerTrace,
    /// Per container: each attached client started by `start_attached` and not
    /// yet settled (`settle_delivery` / `settle_removed_client`), shared across
    /// all `DockerCli` clones so whichever clone collects or removes settles it.
    deliveries: Arc<Mutex<BTreeMap<String, ClientRecord>>>,
    /// Per container: the processes a bounded question about it started and could not establish
    /// gone (`hold_unresolved`), read by every later settlement of that container.
    unresolved_questions: Arc<Mutex<BTreeMap<String, String>>>,
    question_bound: Option<Duration>,
}

impl DockerCli {
    #[must_use]
    pub fn new(trace: ContainerTrace) -> Self {
        Self {
            trace,
            deliveries: Arc::default(),
            unresolved_questions: Arc::default(),
            question_bound: None,
        }
    }

    #[must_use]
    pub fn available() -> bool {
        util::find_program(DOCKER_PROGRAM).is_some()
            && Self::default()
                .exec(
                    RuntimeOp::Probe,
                    "daemon",
                    &["version", "--format", "{{.Server.Version}}"],
                )
                .is_ok()
    }

    fn exec(&self, op: RuntimeOp, target: &str, args: &[&str]) -> Result<String, RuntimeError> {
        let outcome = self.question(op, target, args, self.own_bound(), &|| false);
        self.answer_within(op, target, args, outcome)
    }

    fn exec_streams(
        &self,
        op: RuntimeOp,
        target: &str,
        args: &[&str],
    ) -> Result<(Vec<u8>, Vec<u8>, bool), RuntimeError> {
        let output = self
            .question(op, target, args, self.own_bound(), &|| false)
            .map_err(|failure| self.unanswered(op, target, args, failure))?;
        let limited = output.output_limited;
        if !limited && (output.timed_out || output.code.is_none()) {
            return Err(unfinished(op, args, &output, QuestionStop::NeverFired));
        }
        if !limited && output.code != Some(0) {
            return Err(classify_docker_failure(op, output.stderr.trim().to_owned()));
        }
        Ok((
            output.stdout.into_bytes(),
            output.stderr.into_bytes(),
            limited,
        ))
    }

    fn own_bound(&self) -> Duration {
        self.question_bound.unwrap_or(QUESTION_BOUND)
    }

    fn question(
        &self,
        op: RuntimeOp,
        target: &str,
        args: &[&str],
        timeout: Duration,
        stop: &dyn Fn() -> bool,
    ) -> Result<ProcessOutput, ProcessFailure> {
        self.trace.runtime(op, target);
        proc::run_with_timeout_classified(
            ProcessSite::Spawn,
            ProcessSite::Terminate,
            docker_command(args),
            &[],
            None,
            timeout,
            &[],
            stop,
            &mut proc::NoHooks,
        )
    }

    fn inspect(
        &self,
        op: RuntimeOp,
        target: &str,
        args: &[&str],
    ) -> Result<Option<String>, RuntimeError> {
        match self.exec(op, target, args) {
            Ok(text) => Ok(Some(text)),
            Err(RuntimeError::Failed { detail, .. }) if is_absent(target, &detail) => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn listing(&self, op: RuntimeOp, name: &str) -> Result<String, RuntimeError> {
        let filter = format!("name={name}");
        self.exec(
            op,
            name,
            &[
                "ps",
                "--all",
                "--filter",
                &filter,
                "--format",
                CONTAINER_STATE_FORMAT,
            ],
        )
    }

    fn listing_within(
        &self,
        name: &str,
        deadline: Instant,
        cancellation: &Cancellation,
    ) -> Result<String, RuntimeError> {
        let filter = format!("name={name}");
        self.exec_within(
            RuntimeOp::Observe,
            name,
            &[
                "ps",
                "--all",
                "--filter",
                &filter,
                "--format",
                CONTAINER_STATE_FORMAT,
            ],
            deadline,
            cancellation,
        )
    }

    fn exec_within(
        &self,
        op: RuntimeOp,
        target: &str,
        args: &[&str],
        deadline: Instant,
        cancellation: &Cancellation,
    ) -> Result<String, RuntimeError> {
        if cancellation.is_cancelled() || Instant::now() >= deadline {
            return Err(RuntimeError::Failed {
                operation: op,
                detail: format!(
                    "`{DOCKER_PROGRAM} {}` was not asked: the invocation's deadline had passed or \
                     it was cancelled",
                    args.join(" ")
                ),
            });
        }
        self.answer_recording_stop(op, target, args, cancellation, |stop| {
            self.question(
                op,
                target,
                args,
                deadline.saturating_duration_since(Instant::now()),
                stop,
            )
        })
    }

    fn image(
        &self,
        op: RuntimeOp,
        reference: &str,
    ) -> Result<Option<ImageInspectionRaw>, RuntimeError> {
        let Some(text) = self.inspect(
            op,
            reference,
            &[
                "image",
                "inspect",
                reference,
                "--format",
                "{{.Id}}\u{1f}{{join .RepoDigests \",\"}}\u{1f}{{join .RepoTags \",\"}}",
            ],
        )?
        else {
            return Ok(None);
        };
        parse_image_inspection(op, reference, &text).map(Some)
    }

    fn start_attached(
        &self,
        op: RuntimeOp,
        covered: &exec::CoveredStart<'_>,
        payload: &[u8],
    ) -> Result<(), RuntimeError> {
        let name = covered.name();
        self.trace.runtime(op, name);
        let client = attach_client(name, payload, covered.deadline(), covered.leases().to_vec())
            .map_err(|detail| RuntimeError::Failed {
                operation: op,
                detail,
            })?;
        let waited =
            self.await_attached_start(name, covered.deadline(), covered.cancellation(), || {
                client.has_ended()
            });
        let reason = match waited {
            Ok(()) => {
                self.own_client(name, client);
                return Ok(());
            }
            Err(NotStarted::Unobserved(error)) => error.to_string(),
            Err(NotStarted::Gone) => format!("`{name}` was not found while it was being started"),
            Err(NotStarted::ClientEnded) => format!(
                "`{DOCKER_PROGRAM} start --attach --interactive {name}` ended while the container \
                 was still created, so it never started{}",
                self.exec_within(
                    op,
                    name,
                    &["container", "inspect", name, "--format", "{{.State.Error}}"],
                    covered.deadline(),
                    covered.cancellation(),
                )
                .ok()
                .map(|text| text.trim().to_owned())
                .filter(|text| !text.is_empty())
                .map(|text| format!(": {text}"))
                .unwrap_or_default()
            ),
            Err(NotStarted::DeadlinePassed) => format!(
                "`{name}` was still created when the invocation's deadline passed, so it never \
                 started"
            ),
            Err(NotStarted::Cancelled) => {
                format!("the invocation was cancelled while `{name}` was still created")
            }
        };
        self.own_client(name, client);
        match self.settle_client_of(name) {
            ClientSettlement::Unresolved(fact) => Err(RuntimeError::Unresolved {
                operation: op,
                detail: format!("{reason}; {fact}"),
            }),
            ClientSettlement::Ended(end) => Err(RuntimeError::Failed {
                operation: op,
                detail: format!("{reason}; its attached client {}", end.describe()),
            }),
            ClientSettlement::Absent => Err(RuntimeError::Failed {
                operation: op,
                detail: reason,
            }),
        }
    }

    /// The attached start's wait: [`await_started`] over observations that each end at the
    /// invocation's deadline or on its cancellation ([`Self::listing_within`]), so a stalled
    /// `docker ps` holds the start past neither.
    fn await_attached_start(
        &self,
        name: &str,
        deadline: Instant,
        cancellation: &Cancellation,
        client_ended: impl Fn() -> bool,
    ) -> Result<(), NotStarted> {
        await_started(
            deadline,
            cancellation,
            ATTACHED_START_POLL,
            || {
                self.listing_within(name, deadline, cancellation)
                    .map(|listing| listed_state(&listing, name).map(str::to_owned))
            },
            client_ended,
        )
    }

    fn settle_delivery(&self, name: &str, exit_code: Option<i32>) -> Result<(), RuntimeError> {
        let Some(record) = self.client_record(name) else {
            return Ok(());
        };
        let owned = matches!(record, ClientRecord::Owned(_));
        self.keep_client_record(name, record);
        if owned && self.observe(name, QuestionBound::Runtime)? == Liveness::Running {
            return Ok(());
        }
        match self.settle_client_of(name) {
            ClientSettlement::Absent => Ok(()),
            ClientSettlement::Ended(end) => delivery_verdict(name, &end, exit_code),
            ClientSettlement::Unresolved(fact) => Err(RuntimeError::Unresolved {
                operation: RuntimeOp::Collect,
                detail: fact,
            }),
        }
    }
}

fn attach_client(
    name: &str,
    payload: &[u8],
    deadline: Instant,
    leases: Vec<PathBuf>,
) -> Result<AttachedClient, String> {
    let command = docker_command(&["start", "--attach", "--interactive", name]);
    let stop = Arc::new(AtomicBool::new(false));
    let stopping = Arc::clone(&stop);
    let backstop = deadline.saturating_duration_since(Instant::now()) + CLIENT_GRACE * 2;
    let payload = payload.to_vec();
    let supervisor = std::thread::Builder::new()
        .name("upstroke-attached-start".to_owned())
        .spawn(move || {
            proc::run_with_timeout_classified(
                ProcessSite::Spawn,
                ProcessSite::Terminate,
                command,
                &payload,
                None,
                backstop,
                &leases,
                &|| stopping.load(Ordering::SeqCst),
                &mut proc::NoHooks,
            )
        })
        .map_err(|error| {
            format!("the thread that would supervise `{name}`'s attached client could not start: {error}")
        })?;
    Ok(AttachedClient {
        stop,
        supervisor: Some(supervisor),
    })
}

fn docker_command(args: &[&str]) -> Command {
    let mut command = Command::new(DOCKER_PROGRAM);
    command.args(args);
    command
}

impl ContainerRuntime for DockerCli {
    fn probe(&self) -> Result<(), RuntimeError> {
        self.exec(
            RuntimeOp::Probe,
            "daemon",
            &["version", "--format", "{{.Server.Version}}"],
        )
        .map(|_| ())
    }

    fn image_by_reference(
        &self,
        reference: &str,
    ) -> Result<Option<runtime::ImageInspection>, RuntimeError> {
        Ok(self
            .image(RuntimeOp::InspectImageByReference, reference)?
            .map(ImageInspectionRaw::into_inspection))
    }

    fn image_by_id(&self, id: &str) -> Result<Option<runtime::ImageInspection>, RuntimeError> {
        let Some(found) = self.image(RuntimeOp::InspectImageById, id)? else {
            return Ok(None);
        };
        if found.id != id {
            return Ok(None);
        }
        Ok(Some(found.into_inspection()))
    }

    fn image_environment(&self, id: &str) -> Result<Option<Vec<(String, String)>>, RuntimeError> {
        let Some(text) = self.inspect(
            RuntimeOp::InspectImageById,
            id,
            &[
                "image",
                "inspect",
                id,
                "--format",
                "{{.Id}}\u{1f}{{json .Config.Env}}",
            ],
        )?
        else {
            return Ok(None);
        };
        image_environment_of(id, &text)
    }

    fn volume_present(&self, name: &str) -> Result<bool, RuntimeError> {
        Ok(self
            .inspect(
                RuntimeOp::InspectVolume,
                name,
                &["volume", "inspect", name, "--format", "{{.Name}}"],
            )?
            .is_some())
    }

    fn containers_with_label(
        &self,
        key: &str,
        value: &str,
    ) -> Result<Vec<DiscoveredContainer>, RuntimeError> {
        let filter = format!("label={key}={value}");
        let text = self.exec(
            RuntimeOp::ListByLabel,
            value,
            &["ps", "--all", "--filter", &filter, "--format", PS_FORMAT],
        )?;
        parse_ps_output(&text)
    }

    fn observe(&self, name: &str, bound: QuestionBound<'_>) -> Result<Liveness, RuntimeError> {
        let listing = match bound {
            QuestionBound::Invocation {
                deadline,
                cancellation,
            } => self.listing_within(name, deadline, cancellation)?,
            QuestionBound::Runtime => self.listing(RuntimeOp::Observe, name)?,
        };
        Ok(liveness_of(listed_state(&listing, name)))
    }

    fn collect(&self, name: &str) -> Result<ContainerExecution, RuntimeError> {
        let status = self
            .inspect(
                RuntimeOp::Collect,
                name,
                &[
                    "container",
                    "inspect",
                    name,
                    "--format",
                    "{{.State.ExitCode}}",
                ],
            )?
            .ok_or_else(|| RuntimeError::Failed {
                operation: RuntimeOp::Collect,
                detail: format!("`{name}` is gone, so its exit status cannot be collected"),
            })?;
        let exit_code = Some(exit_status_of(name, &status)?);
        let (stdout, stderr, output_limited) =
            self.exec_streams(RuntimeOp::Collect, name, &["logs", name])?;
        self.settle_delivery(name, exit_code)?;
        Ok(ContainerExecution {
            exit_code,
            stdout,
            stderr,
            output_limited,
        })
    }

    fn create(&self, covered: exec::CoveredCreate<'_>) -> Result<CreatedContainer, RuntimeError> {
        let spec = covered.spec();
        let args = docker_create_arguments(spec).map_err(|detail| RuntimeError::Failed {
            operation: RuntimeOp::Create,
            detail,
        })?;
        let borrowed: Vec<&str> = args.iter().map(String::as_str).collect();
        self.exec(RuntimeOp::Create, &spec.name, &borrowed)?;
        let reported = self
            .inspect(
                RuntimeOp::Create,
                &spec.name,
                &["container", "inspect", &spec.name, "--format", "{{.Image}}"],
            )?
            .ok_or_else(|| RuntimeError::Failed {
                operation: RuntimeOp::Create,
                detail: format!("`{}` was created and cannot be inspected", spec.name),
            })?;
        Ok(CreatedContainer {
            name: spec.name.clone(),
            reported_image_id: reported.trim().to_owned(),
        })
    }

    fn start(&self, covered: exec::CoveredStart<'_>) -> Result<(), RuntimeError> {
        let op = RuntimeOp::Start;
        let payload = covered.stdin();
        if !payload.is_empty() {
            return self.start_attached(op, &covered, payload);
        }
        let name = covered.name();
        self.exec_within(
            op,
            name,
            &["start", name],
            covered.deadline(),
            covered.cancellation(),
        )
        .map(|_| ())
    }

    fn stop(&self, name: &str, mode: StopMode) -> Result<Settled, RuntimeError> {
        let verb = match mode {
            StopMode::Graceful => "stop",
            StopMode::Kill => "kill",
        };
        settle_stop(
            name,
            self.exec(RuntimeOp::Stop, name, &[verb, name]),
            |target| self.observe(target, QuestionBound::Runtime),
        )
    }

    fn remove(&self, name: &str) -> Result<Settled, RuntimeError> {
        let removed = settle_remove(
            name,
            self.exec(
                RuntimeOp::Remove,
                name,
                &["rm", "--force", "--volumes", name],
            ),
            |target| self.observe(target, QuestionBound::Runtime),
        );
        combined_removal(removed, self.settle_removed_client(name))
    }
}

#[cfg(test)]
mod uncovered {
    use super::intent::ContainerName;
    use super::*;
    use crate::topology::effects::ContainerSite;

    pub fn launch(
        hooks: &mut dyn ContainerHooks,
        runtime: &dyn ContainerRuntime,
        view: &dyn GitView,
        plan: &LaunchPlan,
    ) -> Result<Launched, UpstrokeError> {
        let written = write_intent(
            hooks,
            ContainerSite::WriteIntent,
            &plan.private_root,
            &plan.name,
            &plan.intent,
        )?;
        let intent_path = written.path().to_path_buf();
        let view_path = mount_git_view(hooks, ContainerSite::MountGitView, view, &plan.view)?;
        let created = create_container(
            hooks,
            ContainerSite::Create,
            runtime,
            &written,
            CoveredCreate::without_a_reaper(&plan.spec),
        )?;
        if created.reported_image_id != plan.spec.image_id {
            let residue = cancel_created(
                hooks,
                runtime,
                view,
                &plan.private_root,
                &plan.name,
                Some(&view_path),
            );
            return Err(UpstrokeError::Refused {
                message: format!(
                    "the container runtime created `{}` and reports image id `{}`, and the run's \
                     recorded image id is `{}`; a created container whose reported image id \
                     differs from the record is refused before start (INV-23){}",
                    plan.name,
                    created.reported_image_id,
                    plan.spec.image_id,
                    render_residue(&residue)
                ),
            });
        }
        start_container(
            hooks,
            ContainerSite::Start,
            runtime,
            &written,
            CoveredStart::without_a_reaper(&plan.spec.name),
        )
        .map_err(|failure| failure.error)?;
        Ok(Launched {
            name: plan.name.clone(),
            intent_path,
            view_path,
            reported_image_id: created.reported_image_id,
        })
    }

    fn cancel_created(
        hooks: &mut dyn ContainerHooks,
        runtime: &dyn ContainerRuntime,
        view: &dyn GitView,
        private_root: &Path,
        name: &ContainerName,
        view_path: Option<&Path>,
    ) -> Vec<String> {
        cancel_reached(
            hooks,
            runtime,
            view,
            private_root,
            name,
            ContainerToRelease::MayBeRunning,
            view_path,
            CauseFate::Settled,
        )
        .messages
    }

    fn render_residue(residue: &[String]) -> String {
        if residue.is_empty() {
            return String::new();
        }
        format!(
            ". The cancel could not release everything the refused launch created, \
             so this run's R19/R26 ledgers do not balance and a census will find the \
             residue: {}",
            residue.join("; ")
        )
    }
}

#[cfg(test)]
pub use uncovered::launch;

#[cfg(test)]
use client::{ClientEnd, settle_client};
#[cfg(test)]
use codec::{PS_FIELD_SEPARATOR, PS_LABELS};
#[cfg(test)]
use diagnostics::{establishes, removal_answer, stop_answer};

#[cfg(test)]
pub(crate) use exec::cover::{CoveredCreate, CoveredStart};

#[cfg(test)]
mod fake;

#[cfg(test)]
pub(crate) use fake::{
    CHILD_EVENT, DOCKER_GATED_TESTS, FakeOwnerLiveness, FakeRuntime, Journaled, Launch,
    LinkedRuntime, NO_OP_REAPER_PROGRAM, RecordingHooks, Start, StartPolicy, container_name_for,
    container_name_parts, docker_gate, intent_path_for,
};

#[cfg(test)]
impl DockerCli {
    pub(crate) fn raw(
        &self,
        op: RuntimeOp,
        target: &str,
        args: &[&str],
    ) -> Result<String, RuntimeError> {
        self.exec(op, target, args)
    }

    #[cfg(unix)]
    pub(crate) fn with_question_bound(mut self, bound: Duration) -> Self {
        self.question_bound = Some(bound);
        self
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
#[cfg(unix)]
pub(crate) fn write_program_in_its_own_process(path: &Path, script: &str) {
    use std::os::unix::fs::PermissionsExt as _;
    let mut writer = Command::new("/bin/sh");
    writer
        .args(["-c", "printf '%s' \"$2\" > \"$1\"", "write-program"])
        .arg(path)
        .arg(script);
    let written =
        crate::agent::proc::test_support::run_with_timeout(writer, "", Duration::from_secs(60))
            .expect("run the program's writer in a process of its own");
    assert_eq!(
        written.code,
        Some(0),
        "write {}: {written:?}",
        path.display()
    );
    fs::set_permissions(path, fs::Permissions::from_mode(0o755))
        .expect("make the written program executable");
}

#[cfg(test)]
#[cfg(unix)]
pub(crate) fn run_program_in_its_own_process(program: &Path, args: &[&str]) -> Option<i32> {
    let mut command = Command::new(program);
    command.args(args);
    crate::agent::proc::test_support::run_with_timeout(command, "", Duration::from_secs(60))
        .expect("run the program in a process of its own")
        .code
}

#[cfg(test)]
#[inline]
fn note_racing_attempt(failed: usize, pause: RacingPause) {
    tests::note_racing_attempt(failed, pause);
}

#[cfg(test)]
#[inline]
fn racing_yield() {
    tests::note_racing_performed(tests::RacingPerformed::Yielded);
    std::thread::yield_now();
}

#[cfg(test)]
#[inline]
fn racing_sleep(duration: Duration) {
    tests::note_racing_performed(tests::RacingPerformed::Slept(duration));
    std::thread::sleep(duration);
}

#[cfg(test)]
pub(crate) mod observed {
    use std::collections::BTreeMap;
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Mutex, PoisonError};

    use serde_json::{Value, json};

    use super::exec::RunIdentity;
    use super::intent::{ContainerIntent, ContainerName, LABEL_PRIVATE_ROOT};
    use super::runtime::{
        ContainerExecution, ContainerRuntime, ContainerTrace, CreateSpec, CreatedContainer,
        DiscoveredContainer, ImageInspection, Liveness, Mount, QuestionBound, RuntimeError,
        RuntimeOp, Settled, StopMode,
    };
    use super::{CoveredCreate, CoveredStart, DockerCli};

    pub(crate) const CONTAINER_FIELDS: &str = concat!(
        "{\"Id\":{{json .Id}},\"Name\":{{json .Name}},\"Created\":{{json .Created}},",
        "\"Image\":{{json .Image}},\"ConfigImage\":{{json .Config.Image}},",
        "\"Labels\":{{json .Config.Labels}},\"User\":{{json .Config.User}},",
        "\"WorkingDir\":{{json .Config.WorkingDir}},\"Cmd\":{{json .Config.Cmd}},",
        "\"Entrypoint\":{{json .Config.Entrypoint}},\"OpenStdin\":{{json .Config.OpenStdin}},",
        "\"ReadonlyRootfs\":{{json .HostConfig.ReadonlyRootfs}},",
        "\"HostConfigMounts\":{{json .HostConfig.Mounts}},\"Mounts\":{{json .Mounts}},",
        "\"State\":{{json .State}},\"Platform\":{{json .Platform}},\"Driver\":{{json .Driver}}}"
    );

    pub(crate) const IMAGE_FIELDS: &str = concat!(
        "{\"Id\":{{json .Id}},\"RepoTags\":{{json .RepoTags}},",
        "\"RepoDigests\":{{json .RepoDigests}},\"Os\":{{json .Os}},",
        "\"Architecture\":{{json .Architecture}},\"Created\":{{json .Created}}}"
    );

    pub(crate) const DAEMON_FIELDS: &str = concat!(
        "{\"Name\":{{json .Name}},\"OSType\":{{json .OSType}},",
        "\"OperatingSystem\":{{json .OperatingSystem}},\"KernelVersion\":{{json .KernelVersion}},",
        "\"Architecture\":{{json .Architecture}},\"ServerVersion\":{{json .ServerVersion}},",
        "\"NCPU\":{{json .NCPU}},\"MemTotal\":{{json .MemTotal}},\"Driver\":{{json .Driver}}}"
    );

    #[derive(Debug)]
    struct RuntimeEntry {
        site: String,
        identity: Value,
        trace: ContainerTrace,
    }

    #[derive(Debug, Default, Clone, Copy)]
    struct Observations {
        running: usize,
        exited: usize,
        gone: usize,
        failed: usize,
    }

    #[derive(Debug, Default)]
    struct Entries {
        runtimes: Vec<RuntimeEntry>,
        operations: Vec<Value>,
        observations: BTreeMap<(usize, String), Observations>,
    }

    #[derive(Debug, Clone, Default)]
    pub(crate) struct Journal(Arc<Mutex<Entries>>);

    impl Journal {
        pub(crate) fn observe(
            &self,
            site: &str,
            identity: Option<&RunIdentity>,
        ) -> ObservedRuntime {
            let trace = ContainerTrace::recording();
            let described = identity.map_or(Value::Null, |identity| {
                json!({
                    "run_id": identity.run_id,
                    "incarnation": identity.incarnation,
                    "repo_key": identity.repo_key,
                    "private_root": identity.private_root.to_string_lossy(),
                    "run_dir": identity.run_dir.to_string_lossy(),
                })
            });
            let index = {
                let mut entries = self.0.lock().unwrap_or_else(PoisonError::into_inner);
                entries.runtimes.push(RuntimeEntry {
                    site: site.to_owned(),
                    identity: described,
                    trace: trace.clone(),
                });
                entries.runtimes.len() - 1
            };
            ObservedRuntime {
                index,
                journal: self.clone(),
                inner: DockerCli::new(trace),
                inspector: DockerCli::default(),
                private_root: identity.map(|identity| identity.private_root.clone()),
                private_half: identity.map(|identity| {
                    crate::rundir::RunPaths::with_private_root(
                        &identity.run_dir,
                        &identity.run_id,
                        &identity.private_root,
                    )
                    .private
                }),
            }
        }

        #[must_use]
        pub(crate) fn runtimes(&self) -> usize {
            self.0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .runtimes
                .len()
        }

        #[must_use]
        pub(crate) fn snapshot(&self) -> Value {
            let (described, operations, observations) = {
                let entries = self.0.lock().unwrap_or_else(PoisonError::into_inner);
                let described: Vec<(String, Value, ContainerTrace)> = entries
                    .runtimes
                    .iter()
                    .map(|runtime| {
                        (
                            runtime.site.clone(),
                            runtime.identity.clone(),
                            runtime.trace.clone(),
                        )
                    })
                    .collect();
                let observations: Vec<Value> = entries
                    .observations
                    .iter()
                    .map(|((runtime, name), seen)| {
                        json!({
                            "runtime": runtime,
                            "name": name,
                            "running": seen.running,
                            "exited": seen.exited,
                            "gone": seen.gone,
                            "failed": seen.failed,
                        })
                    })
                    .collect();
                (described, entries.operations.clone(), observations)
            };
            let runtimes: Vec<Value> = described
                .into_iter()
                .enumerate()
                .map(|(index, (site, identity, trace))| {
                    let rendered = trace.rendered();
                    json!({
                        "index": index,
                        "site": site,
                        "identity": identity,
                        "trace_entries": rendered.len(),
                        "trace_sha256": sha256(rendered.join("\n").as_bytes()),
                        "trace": run_lengths(&rendered),
                    })
                })
                .collect();
            json!({
                "runtimes": runtimes,
                "operations": operations,
                "observations": observations,
            })
        }

        fn note(&self, runtime: usize, op: RuntimeOp, target: &str, outcome: Value) {
            let mut entries = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            let sequence = entries.operations.len();
            entries.operations.push(json!({
                "sequence": sequence,
                "runtime": runtime,
                "op": op.name(),
                "target": target,
                "outcome": outcome,
            }));
        }

        fn observed(&self, runtime: usize, name: &str, result: &Result<Liveness, RuntimeError>) {
            let mut entries = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            let seen = entries
                .observations
                .entry((runtime, name.to_owned()))
                .or_default();
            match result {
                Ok(Liveness::Running) => seen.running += 1,
                Ok(Liveness::Exited) => seen.exited += 1,
                Ok(Liveness::Gone) => seen.gone += 1,
                Err(_) => seen.failed += 1,
            }
        }
    }

    pub(crate) struct ObservedRuntime {
        index: usize,
        journal: Journal,
        inner: DockerCli,
        inspector: DockerCli,
        private_root: Option<PathBuf>,
        private_half: Option<PathBuf>,
    }

    impl ObservedRuntime {
        fn note(&self, op: RuntimeOp, target: &str, outcome: Value) {
            self.journal.note(self.index, op, target, outcome);
        }

        fn intent_of(&self, name: &str) -> Value {
            let Some(private_root) = self.private_root.as_deref() else {
                return json!({"error": "this runtime was constructed for no run identity"});
            };
            let path = match ContainerName::rebuild(name) {
                Ok(name) => name.intent_path(private_root),
                Err(error) => return json!({"error": error.to_string()}),
            };
            match std::fs::read(&path) {
                Ok(bytes) => {
                    let parsed = match serde_json::from_slice::<ContainerIntent>(&bytes) {
                        Ok(intent) => json!({
                            "run_id": intent.run_id,
                            "run_dir": intent.run_dir,
                            "incarnation": intent.incarnation,
                            "repo_key": intent.repo_key,
                            "invocation": intent.invocation,
                            "runner_policy_sha256": intent.runner_policy_sha256,
                        }),
                        Err(error) => json!({"error": error.to_string()}),
                    };
                    json!({
                        "path": path.to_string_lossy(),
                        "bytes": bytes.len(),
                        "sha256": sha256(&bytes),
                        "utf8": String::from_utf8(bytes)
                            .map_or_else(|error| json!({"error": error.to_string()}), Value::String),
                        "parsed": parsed,
                    })
                }
                Err(error) => json!({"path": path.to_string_lossy(), "error": error.to_string()}),
            }
        }

        fn owner_published(&self) -> Value {
            self.private_half.as_deref().map_or(Value::Null, |private| {
                Value::Bool(private.join("owner.json").is_file())
            })
        }
    }

    impl ContainerRuntime for ObservedRuntime {
        fn probe(&self) -> Result<(), RuntimeError> {
            let result = self.inner.probe();
            self.note(
                RuntimeOp::Probe,
                "daemon",
                outcome(&result, |()| Value::Null),
            );
            result
        }

        fn image_by_reference(
            &self,
            reference: &str,
        ) -> Result<Option<ImageInspection>, RuntimeError> {
            let result = self.inner.image_by_reference(reference);
            self.note(
                RuntimeOp::InspectImageByReference,
                reference,
                outcome(&result, image_found),
            );
            result
        }

        fn image_by_id(&self, id: &str) -> Result<Option<ImageInspection>, RuntimeError> {
            let result = self.inner.image_by_id(id);
            self.note(
                RuntimeOp::InspectImageById,
                id,
                outcome(&result, image_found),
            );
            result
        }

        fn image_environment(
            &self,
            id: &str,
        ) -> Result<Option<Vec<(String, String)>>, RuntimeError> {
            let result = self.inner.image_environment(id);
            self.note(
                RuntimeOp::InspectImageById,
                id,
                outcome(&result, |found| {
                    json!({
                        "environment_names": found.as_ref().map(|environment| {
                            environment.iter().map(|(name, _)| name.clone()).collect::<Vec<_>>()
                        }),
                    })
                }),
            );
            result
        }

        fn volume_present(&self, name: &str) -> Result<bool, RuntimeError> {
            let result = self.inner.volume_present(name);
            self.note(
                RuntimeOp::InspectVolume,
                name,
                outcome(&result, |present| Value::Bool(*present)),
            );
            result
        }

        fn containers_with_label(
            &self,
            key: &str,
            value: &str,
        ) -> Result<Vec<DiscoveredContainer>, RuntimeError> {
            let result = self.inner.containers_with_label(key, value);
            self.note(
                RuntimeOp::ListByLabel,
                value,
                outcome(&result, |found| {
                    json!({
                        "key": key,
                        "names": found.iter().map(|container| container.name.clone()).collect::<Vec<_>>(),
                    })
                }),
            );
            result
        }

        fn observe(&self, name: &str, bound: QuestionBound<'_>) -> Result<Liveness, RuntimeError> {
            let result = self.inner.observe(name, bound);
            self.journal.observed(self.index, name, &result);
            result
        }

        fn collect(&self, name: &str) -> Result<ContainerExecution, RuntimeError> {
            let result = self.inner.collect(name);
            self.note(
                RuntimeOp::Collect,
                name,
                outcome(&result, |execution| {
                    json!({
                        "exit_code": execution.exit_code,
                        "stdout_bytes": execution.stdout.len(),
                        "stderr_bytes": execution.stderr.len(),
                        "output_limited": execution.output_limited,
                    })
                }),
            );
            result
        }

        fn create(&self, covered: CoveredCreate<'_>) -> Result<CreatedContainer, RuntimeError> {
            let spec = covered.spec();
            let planned = planned(spec);
            let intent = self.intent_of(&spec.name);
            let owner_published = self.owner_published();
            let result = self.inner.create(covered);
            let inspected = match &result {
                Ok(created) => container_answer(&self.inspector, &created.name),
                Err(_) => Value::Null,
            };
            self.note(
                RuntimeOp::Create,
                &spec.name,
                json!({
                    "planned": planned,
                    "intent": intent,
                    "owner_published": owner_published,
                    "result": outcome(&result, |created| json!({
                        "name": created.name,
                        "reported_image_id": created.reported_image_id,
                    })),
                    "inspect_at_create": inspected,
                }),
            );
            result
        }

        fn start(&self, covered: CoveredStart<'_>) -> Result<(), RuntimeError> {
            let name = covered.name();
            let result = self.inner.start(covered);
            self.note(RuntimeOp::Start, name, outcome(&result, |()| Value::Null));
            result
        }

        fn stop(&self, name: &str, mode: StopMode) -> Result<Settled, RuntimeError> {
            let result = self.inner.stop(name, mode);
            self.note(
                RuntimeOp::Stop,
                name,
                json!({"mode": mode.name(), "result": outcome(&result, settled)}),
            );
            result
        }

        fn remove(&self, name: &str) -> Result<Settled, RuntimeError> {
            let before = container_answer(&self.inspector, name);
            let result = self.inner.remove(name);
            self.note(
                RuntimeOp::Remove,
                name,
                json!({"inspect_before_remove": before, "result": outcome(&result, settled)}),
            );
            result
        }

        fn reaper_program(&self) -> PathBuf {
            self.inner.reaper_program()
        }
    }

    fn sha256(bytes: &[u8]) -> String {
        format!("{:x}", <sha2::Sha256 as sha2::Digest>::digest(bytes))
    }

    fn outcome<T>(result: &Result<T, RuntimeError>, ok: impl FnOnce(&T) -> Value) -> Value {
        match result {
            Ok(value) => json!({"ok": ok(value)}),
            Err(error) => json!({
                "error": error.to_string(),
                "unreachable": error.is_unreachable(),
            }),
        }
    }

    fn image_found(found: &Option<ImageInspection>) -> Value {
        found.as_ref().map_or(Value::Null, |image| {
            json!({
                "id": image.id,
                "digest": image.digest,
                "references": image.references,
            })
        })
    }

    fn settled(settled: &Settled) -> Value {
        Value::String(
            match settled {
                Settled::ProcessGone => "process-gone",
                Settled::RemovalInProgress => "removal-in-progress",
            }
            .to_owned(),
        )
    }

    fn planned(spec: &CreateSpec) -> Value {
        let labels: serde_json::Map<String, Value> = spec
            .labels
            .iter()
            .map(|(key, value)| (key.clone(), Value::String(value.clone())))
            .collect();
        json!({
            "name": spec.name,
            "image_id": spec.image_id,
            "labels": labels,
            "mounts": spec.mounts.iter().map(planned_mount).collect::<Vec<_>>(),
            "env_names": spec.env.iter().map(|(name, _)| name.clone()).collect::<Vec<_>>(),
            "command": spec.command,
            "workdir": spec.workdir,
            "read_only_root": spec.read_only_root,
            "user": spec.user.map(|user| format!("{}:{}", user.uid, user.gid)),
            "open_stdin": spec.open_stdin,
        })
    }

    fn planned_mount(mount: &Mount) -> Value {
        let argument = super::mount_argument(mount)
            .map_or_else(|error| json!({"error": error}), Value::String);
        match mount {
            Mount::Path {
                source,
                target,
                read_only,
            } => json!({
                "type": "bind",
                "source": source.to_string_lossy(),
                "target": target,
                "read_only": read_only,
                "argument": argument,
            }),
            Mount::Volume {
                name,
                target,
                read_only,
            } => json!({
                "type": "volume",
                "source": name,
                "target": target,
                "read_only": read_only,
                "argument": argument,
            }),
            Mount::Tmpfs { target } => json!({
                "type": "tmpfs",
                "source": Value::Null,
                "target": target,
                "read_only": false,
                "argument": argument,
            }),
        }
    }

    fn run_lengths(entries: &[String]) -> Vec<Value> {
        let mut runs: Vec<(String, usize)> = Vec::new();
        for entry in entries {
            match runs.last_mut() {
                Some((last, count)) if last == entry => *count += 1,
                _ => runs.push((entry.clone(), 1)),
            }
        }
        runs.into_iter()
            .map(|(entry, count)| json!([entry, count]))
            .collect()
    }

    fn answered(docker: &DockerCli, op: RuntimeOp, target: &str, args: &[&str]) -> Value {
        match docker.raw(op, target, args) {
            Ok(raw) => {
                let parsed = match serde_json::from_str::<Value>(raw.trim()) {
                    Ok(value) => json!({"value": value}),
                    Err(error) => json!({"error": error.to_string()}),
                };
                json!({
                    "query": args,
                    "raw": raw,
                    "bytes": raw.len(),
                    "sha256": sha256(raw.as_bytes()),
                    "parsed": parsed,
                })
            }
            Err(error) => json!({"query": args, "error": error.to_string()}),
        }
    }

    fn container_answer(docker: &DockerCli, name: &str) -> Value {
        answered(
            docker,
            RuntimeOp::Observe,
            name,
            &["container", "inspect", name, "--format", CONTAINER_FIELDS],
        )
    }

    pub(crate) fn reachable() -> Result<(), String> {
        ContainerRuntime::probe(&DockerCli::default()).map_err(|error| error.to_string())
    }

    #[must_use]
    pub(crate) fn daemon() -> Value {
        let docker = DockerCli::default();
        let context = match docker.raw(RuntimeOp::Probe, "daemon", &["context", "show"]) {
            Ok(raw) => json!({"query": ["context", "show"], "raw": raw}),
            Err(error) => json!({"query": ["context", "show"], "error": error.to_string()}),
        };
        json!({
            "version": answered(&docker, RuntimeOp::Probe, "daemon", &["version", "--format", "{{json .}}"]),
            "info": answered(&docker, RuntimeOp::Probe, "daemon", &["info", "--format", DAEMON_FIELDS]),
            "context": context,
        })
    }

    #[must_use]
    pub(crate) fn image(reference: &str) -> Value {
        answered(
            &DockerCli::default(),
            RuntimeOp::InspectImageByReference,
            reference,
            &["image", "inspect", reference, "--format", IMAGE_FIELDS],
        )
    }

    pub(crate) fn labelled(private_root_label: &str) -> Result<Vec<String>, String> {
        ContainerRuntime::containers_with_label(
            &DockerCli::default(),
            LABEL_PRIVATE_ROOT,
            private_root_label,
        )
        .map(|found| found.into_iter().map(|container| container.name).collect())
        .map_err(|error| error.to_string())
    }

    #[must_use]
    pub(crate) fn intent_directory(private_root: &Path) -> PathBuf {
        super::intent::containers_dir(private_root)
    }
}
