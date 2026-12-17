#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Context, Poll, Wake, Waker};
use std::time::Duration;

use crate::agent::ProcessOutput;
use crate::agent::proc::SpawnHooks;
use crate::error::UpstrokeError;
use crate::topology::effects::{
    EffectSiteId, HookHarness, HookPhase, Injection, InjectionMode, ProcessSite, SubEffectPoint,
};
use crate::workspace_manager::ComposedCommonDir;

use super::container::ContainerHooks;
use super::invocation::InvocationId;

#[derive(Clone, Default, PartialEq, Eq)]
pub struct CommandSpec {
    pub program: String,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
    pub stdin: Vec<u8>,
    pub settings_file: Option<PathBuf>,
}

impl CommandSpec {
    #[must_use]
    pub fn new(program: impl Into<String>) -> Self {
        Self {
            program: program.into(),
            ..Self::default()
        }
    }

    #[must_use]
    pub fn arg(mut self, arg: impl Into<String>) -> Self {
        self.args.push(arg.into());
        self
    }

    #[must_use]
    pub fn env(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.env.push((key.into(), value.into()));
        self
    }

    #[must_use]
    pub fn stdin(mut self, stdin: impl Into<Vec<u8>>) -> Self {
        self.stdin = stdin.into();
        self
    }

    #[must_use]
    pub fn settings_file(mut self, settings_file: Option<PathBuf>) -> Self {
        self.settings_file = settings_file;
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct AgentId(String);

impl AgentId {
    #[must_use]
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for AgentId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ProbeTarget {
    Agent(AgentId),
    Shell,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ExecutionRole {
    Probe(ProbeTarget),
    Implement,
    Gate,
    Review,
}

impl ExecutionRole {
    #[must_use]
    pub fn all() -> Vec<Self> {
        vec![
            Self::Probe(ProbeTarget::Shell),
            Self::Probe(ProbeTarget::Agent(AgentId::new(
                crate::agent::claude::ADAPTER_ID,
            ))),
            Self::Implement,
            Self::Gate,
            Self::Review,
        ]
    }

    #[must_use]
    pub fn is_slotted(&self) -> bool {
        match self {
            Self::Probe(ProbeTarget::Agent(_)) | Self::Implement | Self::Review => true,
            Self::Probe(ProbeTarget::Shell) | Self::Gate => false,
        }
    }

    #[must_use]
    pub fn label(&self) -> String {
        match self {
            Self::Probe(ProbeTarget::Shell) => "probe(shell)".to_owned(),
            Self::Probe(ProbeTarget::Agent(agent)) => format!("probe({agent})"),
            Self::Implement => "implement".to_owned(),
            Self::Gate => "gate".to_owned(),
            Self::Review => "review".to_owned(),
        }
    }
}

impl std::fmt::Display for ExecutionRole {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.label())
    }
}

#[derive(Debug, Clone)]
pub struct RunnerRequest {
    pub command: CommandSpec,
    pub workspace: PathBuf,
    pub role: ExecutionRole,
    pub timeout: Duration,
    pub agent: Option<AgentId>,
    pub invocation: InvocationId,
    pub credential_profile: Option<PathBuf>,
}

impl RunnerRequest {
    #[must_use]
    pub fn with_credential_profile(self, profile: PathBuf) -> Self {
        Self {
            credential_profile: Some(profile),
            ..self
        }
    }
}

#[must_use]
pub fn worker_request(
    command: CommandSpec,
    workspace: PathBuf,
    agent: AgentId,
    timeout: Duration,
    invocation: InvocationId,
) -> RunnerRequest {
    RunnerRequest {
        command,
        workspace,
        role: ExecutionRole::Implement,
        timeout,
        agent: Some(agent),
        invocation,
        credential_profile: None,
    }
}

#[must_use]
pub fn review_request(
    command: CommandSpec,
    workspace: PathBuf,
    agent: AgentId,
    timeout: Duration,
    invocation: InvocationId,
) -> RunnerRequest {
    RunnerRequest {
        command,
        workspace,
        role: ExecutionRole::Review,
        timeout,
        agent: Some(agent),
        invocation,
        credential_profile: None,
    }
}

#[must_use]
pub fn gate_request(
    command: CommandSpec,
    workspace: PathBuf,
    timeout: Duration,
    invocation: InvocationId,
) -> RunnerRequest {
    RunnerRequest {
        command,
        workspace,
        role: ExecutionRole::Gate,
        timeout,
        agent: None,
        invocation,
        credential_profile: None,
    }
}

pub use crate::error::ProcessFate;

#[derive(Debug, thiserror::Error)]
#[error("the Runner could not complete `{invocation}` ({}): {source}", .fate.describe())]
pub struct RunnerError {
    pub invocation: InvocationId,
    pub fate: ProcessFate,
    #[source]
    pub source: Box<UpstrokeError>,
    cancelled: bool,
}

impl RunnerError {
    #[must_use]
    pub fn new(invocation: &InvocationId, fate: ProcessFate, source: UpstrokeError) -> Self {
        Self {
            invocation: invocation.clone(),
            fate,
            source: Box::new(source),
            cancelled: false,
        }
    }

    #[must_use]
    pub fn cancelled(invocation: &InvocationId, fate: ProcessFate) -> Self {
        let message = match fate {
            ProcessFate::NeverStarted => {
                "the invocation was cancelled before any process of it started".to_owned()
            }
            ProcessFate::Gone => "the invocation was cancelled, and the Runner terminated and \
                                  reaped its process tree before reporting it"
                .to_owned(),
            ProcessFate::Unresolved => "the invocation was cancelled, and the Runner could not \
                                        establish that its process tree is gone"
                .to_owned(),
        };
        Self {
            invocation: invocation.clone(),
            fate,
            source: Box::new(UpstrokeError::Refused { message }),
            cancelled: true,
        }
    }

    #[must_use]
    pub const fn is_cancelled(&self) -> bool {
        self.cancelled
    }

    #[must_use]
    pub fn never_started(invocation: &InvocationId, source: UpstrokeError) -> Self {
        Self::new(invocation, ProcessFate::NeverStarted, source)
    }

    #[must_use]
    pub fn gone(invocation: &InvocationId, source: UpstrokeError) -> Self {
        Self::new(invocation, ProcessFate::Gone, source)
    }

    #[must_use]
    pub fn unresolved(invocation: &InvocationId, source: UpstrokeError) -> Self {
        Self::new(invocation, ProcessFate::Unresolved, source)
    }
}

impl From<RunnerError> for UpstrokeError {
    fn from(error: RunnerError) -> Self {
        Self::Runner {
            invocation: error.invocation.render(),
            fate: error.fate,
            source: error.source,
        }
    }
}

pub type RunFuture<'a> =
    Pin<Box<dyn Future<Output = Result<ProcessOutput, RunnerError>> + Send + 'a>>;

pub trait Runner: Send + Sync {
    /// Run a single invocation under `request` and `call`.
    ///
    /// **Threading contract:** the production host and container runners perform
    /// their entire supervision synchronously inside the first poll on the
    /// polling thread (preserving thread-local cleanup-lease holds and test
    /// observation attribution). Drive a `Runner::run` future only from a thread
    /// that may block (such as [`Runner::run_blocking`] or a dedicated blocking
    /// thread), never directly on an async executor worker thread.
    ///
    /// # Errors
    ///
    /// Returns [`RunnerError`] on pre-flight refusal (such as a reserved
    /// environment key or failing probe), spawn failure, supervision/release
    /// failure, or cancellation (`RunnerError::is_cancelled`), paired with the
    /// established [`ProcessFate`]. A non-zero exit status or runner-enforced
    /// timeout is returned as `Ok(ProcessOutput)`.
    fn run<'a>(&'a self, request: &'a RunnerRequest, call: RunnerCall<'a>) -> RunFuture<'a>;

    /// Synchronous adapter over [`Runner::run`] using a fresh [`RunnerCall`]
    /// driven to completion on the calling thread via [`block_on`].
    fn run_blocking(&self, request: &RunnerRequest) -> Result<ProcessOutput, RunnerError> {
        block_on(self.run(request, RunnerCall::default()))
    }

    fn run_blocking_with<'a>(
        &'a self,
        request: &'a RunnerRequest,
        call: RunnerCall<'a>,
    ) -> Result<ProcessOutput, RunnerError> {
        block_on(self.run(request, call))
    }

    fn composed_common_dir(&self, request: &RunnerRequest) -> ComposedCommonDir {
        let _ = request;
        ComposedCommonDir::Unknown
    }
}

// Concurrency protocol. A `Cancellation` is shared by whoever may cancel an
// invocation and by the invocation observing it; the signal is the one owner of
// both fields. `requested` is the linearization point: it only ever goes from
// false to true, and `cancel` is idempotent. A pending future registers its
// waker and then re-reads `requested`, and `cancel` sets `requested` before it
// drains the wakers, so a registration either sees the flag or is drained. The
// waker list is the only state behind the lock, held for a push or a drain.
#[derive(Debug, Clone, Default)]
pub struct Cancellation {
    signal: Arc<CancelSignal>,
}

#[derive(Debug, Default)]
struct CancelSignal {
    requested: AtomicBool,
    wakers: Mutex<Vec<Waker>>,
}

impl Cancellation {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        if self.signal.requested.swap(true, Ordering::SeqCst) {
            return;
        }
        let wakers = std::mem::take(
            &mut *self
                .signal
                .wakers
                .lock()
                .unwrap_or_else(PoisonError::into_inner),
        );
        for waker in wakers {
            waker.wake();
        }
    }

    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.signal.requested.load(Ordering::SeqCst)
    }

    #[must_use]
    pub fn register(&self, waker: &Waker) -> bool {
        {
            let mut wakers = self
                .signal
                .wakers
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if !wakers.iter().any(|held| held.will_wake(waker)) {
                wakers.push(waker.clone());
            }
        }
        self.is_cancelled()
    }
}

pub struct RunnerCall<'a> {
    cancellation: Cancellation,
    leases: &'a [std::path::PathBuf],
    spawn: Option<&'a mut (dyn SpawnHooks + Send)>,
    container: Option<&'a mut (dyn ContainerHooks + Send)>,
    input_marker: Option<&'a [u8]>,
}

impl Default for RunnerCall<'_> {
    fn default() -> Self {
        Self::new(Cancellation::new())
    }
}

impl std::fmt::Debug for RunnerCall<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RunnerCall")
            .field("cancellation", &self.cancellation)
            .field("leases", &self.leases)
            .field("spawn", &self.spawn.is_some())
            .field("container", &self.container.is_some())
            .field("input_marker", &self.input_marker)
            .finish()
    }
}

impl<'a> RunnerCall<'a> {
    #[must_use]
    pub fn new(cancellation: Cancellation) -> Self {
        Self {
            cancellation,
            leases: &[],
            spawn: None,
            container: None,
            input_marker: None,
        }
    }

    #[must_use]
    pub const fn holding_cleanup_leases(mut self, leases: &'a [std::path::PathBuf]) -> Self {
        self.leases = leases;
        self
    }

    #[must_use]
    pub fn observed_by(mut self, spawn: &'a mut (dyn SpawnHooks + Send)) -> Self {
        self.spawn = Some(spawn);
        self
    }

    #[must_use]
    pub fn observed_in_container_by(
        mut self,
        container: &'a mut (dyn ContainerHooks + Send),
    ) -> Self {
        self.container = Some(container);
        self
    }

    #[must_use]
    pub const fn holding_input_until(mut self, marker: &'a [u8]) -> Self {
        self.input_marker = Some(marker);
        self
    }

    #[must_use]
    pub const fn cancellation(&self) -> &Cancellation {
        &self.cancellation
    }

    #[must_use]
    pub fn into_parts(self) -> CallParts<'a> {
        CallParts {
            cancellation: self.cancellation,
            leases: self.leases,
            spawn: self.spawn,
            container: self.container,
            input_marker: self.input_marker,
        }
    }
}

pub struct CallParts<'a> {
    pub cancellation: Cancellation,
    pub leases: &'a [std::path::PathBuf],
    pub spawn: Option<&'a mut (dyn SpawnHooks + Send)>,
    pub container: Option<&'a mut (dyn ContainerHooks + Send)>,
    pub input_marker: Option<&'a [u8]>,
}

struct Unpark(std::thread::Thread);

impl Wake for Unpark {
    fn wake(self: Arc<Self>) {
        self.0.unpark();
    }

    fn wake_by_ref(self: &Arc<Self>) {
        self.0.unpark();
    }
}

fn block_on<F: Future>(future: F) -> F::Output {
    let waker = Waker::from(Arc::new(Unpark(std::thread::current())));
    let mut context = Context::from_waker(&waker);
    let mut future = std::pin::pin!(future);
    loop {
        if let Poll::Ready(output) = future.as_mut().poll(&mut context) {
            return output;
        }
        std::thread::park();
    }
}

pub const SPAWN_SITE: EffectSiteId = EffectSiteId::Process(ProcessSite::Spawn);

#[derive(Debug, Clone, Default)]
pub struct HarnessHooks {
    harness: crate::observations::Exported,
}

impl HarnessHooks {
    #[must_use]
    pub fn new(harness: Arc<Mutex<HookHarness>>) -> Self {
        Self {
            harness: crate::observations::Exported::new(harness),
        }
    }

    #[must_use]
    pub fn harness(&self) -> &Arc<Mutex<HookHarness>> {
        self.harness.harness()
    }
}

impl SpawnHooks for HarnessHooks {
    fn point(&mut self, point: SubEffectPoint) -> Injection {
        let mut decision = Injection::Proceed;
        for mode in point.modes() {
            let answer = self.point_mode(point, *mode);
            if decision == Injection::Proceed {
                decision = answer;
            }
        }
        decision
    }

    fn point_mode(&mut self, point: SubEffectPoint, mode: InjectionMode) -> Injection {
        self.harness
            .hook(SPAWN_SITE, HookPhase::Point { point, mode })
    }

    fn phase(&mut self, site: ProcessSite, phase: HookPhase) -> Injection {
        self.harness.hook(EffectSiteId::Process(site), phase)
    }
}

impl std::fmt::Debug for CommandSpec {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CommandSpec")
            .field("program", &self.program)
            .field("args", &self.args)
            .field("env_entries", &self.env.len())
            .field("stdin_bytes", &self.stdin.len())
            .field("settings_file", &self.settings_file)
            .finish()
    }
}

#[cfg(test)]
pub(crate) mod tests;
