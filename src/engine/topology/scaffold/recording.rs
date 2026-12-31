use std::sync::atomic::{AtomicBool, Ordering};

use super::*;

#[derive(Debug, Clone)]
pub(in crate::engine::topology) struct Ran {
    pub(in crate::engine::topology) invocation: InvocationId,
    pub(in crate::engine::topology) role: ExecutionRole,
    pub(in crate::engine::topology) workspace: PathBuf,
    pub(in crate::engine::topology) agent: Option<AgentId>,
    pub(in crate::engine::topology) command: CommandSpec,
    pub(in crate::engine::topology) durable_at_spawn: Vec<String>,
    pub(in crate::engine::topology) head_at_spawn: Option<String>,
    pub(in crate::engine::topology) request: RunnerRequest,
    pub(in crate::engine::topology) policy: RunnerPolicy,
    pub(in crate::engine::topology) image_id: Option<String>,
}

pub(in crate::engine::topology) const GATE_DIAGNOSTIC: &str = "scaffold gate rejected the diff";

pub(in crate::engine::topology) const PASSING_VERDICT: &str =
    "```json\n{\"pass\": true, \"reasons\": [], \"required_changes\": []}\n```";

pub(in crate::engine::topology) const WORKER_QUESTION: &str = "UPSTROKE-QUESTION: the spec names two incompatible \
                                           formats and I should not pick one alone";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::engine::topology) enum ProbeFailure {
    Exit { code: i32, stderr: String },
    NeverStarted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::engine::topology) enum Ending {
    Completed,
    Failed,
    Cancelled,
    CancelledBeforeStart,
    CancelledUnresolved,
    Abandoned,
}

#[derive(Debug)]
struct Held {
    invocation: InvocationId,
    waker: Option<Waker>,
    delivered: Option<Result<ProcessOutput, crate::runner::RunnerError>>,
}

#[derive(Debug)]
struct Door {
    invocation: InvocationId,
    admitted: bool,
    waker: Option<Waker>,
}

#[derive(Debug, Default)]
struct Control {
    declared: Option<RunnerPolicy>,
    holding: bool,
    late: bool,
    barred: Vec<InvocationId>,
    unresolved: Vec<InvocationId>,
    panicking: Vec<InvocationId>,
    ending_unresolved: Vec<InvocationId>,
    doors: Vec<Door>,
    failing: Vec<(ProbeTarget, ProbeFailure)>,
    held: Vec<Held>,
    endings: Vec<(InvocationId, Ending)>,
    refused: u32,
}

impl Control {
    fn inside(&self, invocation: &InvocationId) -> bool {
        self.held
            .iter()
            .any(|held| held.invocation == *invocation && held.delivered.is_none())
            || (self.barred.contains(invocation)
                && self.doors.iter().any(|door| door.invocation == *invocation))
    }
}

pub(in crate::engine::topology) type Responder =
    Box<dyn Fn(&RunnerRequest) -> Result<ProcessOutput, crate::runner::RunnerError> + Send + Sync>;

#[derive(Default)]
pub(in crate::engine::topology) struct RecordingRunner {
    ran: Mutex<Vec<Ran>>,
    codes: Mutex<Vec<i32>>,
    log: Mutex<Option<PathBuf>>,
    control: Mutex<Control>,
    changed: Condvar,
    respond: Mutex<Option<Responder>>,
}

impl std::fmt::Debug for RecordingRunner {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("RecordingRunner")
            .field("ran", &self.ran)
            .field("control", &self.control)
            .finish_non_exhaustive()
    }
}

impl RecordingRunner {
    pub(in crate::engine::topology) fn new() -> Self {
        Self::default()
    }

    pub(in crate::engine::topology) fn set_codes(&self, codes: Vec<i32>) {
        *self
            .codes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = codes;
    }

    pub(in crate::engine::topology) fn failing_with(codes: Vec<i32>) -> Self {
        Self {
            codes: Mutex::new(codes),
            ..Self::default()
        }
    }

    pub(in crate::engine::topology) fn watching(&self, log: &Path) {
        *self
            .log
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(log.to_path_buf());
    }

    pub(in crate::engine::topology) fn declaring(self, policy: RunnerPolicy) -> Self {
        self.control().declared = Some(policy);
        self
    }

    pub(in crate::engine::topology) fn hold(&self) {
        self.control().holding = true;
    }

    pub(in crate::engine::topology) fn answering(self, respond: Responder) -> Self {
        *self
            .respond
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(respond);
        self
    }

    fn respond_to(
        &self,
        request: &RunnerRequest,
    ) -> Option<Result<ProcessOutput, crate::runner::RunnerError>> {
        self.respond
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_ref()
            .map(|respond| respond(request))
    }

    pub(in crate::engine::topology) fn await_held(
        &self,
        invocation: &InvocationId,
        within: Duration,
    ) -> bool {
        let deadline = crate::util::test_ambient::instant_now() + within;
        let mut control = self.control();
        loop {
            if control
                .held
                .iter()
                .any(|held| held.invocation == *invocation && held.delivered.is_none())
            {
                return true;
            }
            let now = crate::util::test_ambient::instant_now();
            if now >= deadline {
                return false;
            }
            control = self
                .changed
                .wait_timeout(control, deadline - now)
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .0;
        }
    }

    pub(in crate::engine::topology) fn release(
        &self,
        invocation: &InvocationId,
        within: Duration,
    ) -> Result<(), String> {
        if !self.await_held(invocation, within) {
            return Err(format!("`{invocation}` was not held within {within:?}"));
        }
        let request = self
            .ran()
            .into_iter()
            .rev()
            .find(|ran| ran.invocation == *invocation)
            .map(|ran| ran.request)
            .ok_or_else(|| format!("`{invocation}` is held and was never recorded"))?;
        let result = self
            .respond_to(&request)
            .unwrap_or_else(|| Ok(exited(0, String::new())));
        let result = self.unresolved_ending(invocation, result);
        self.complete(invocation, result)
    }

    pub(in crate::engine::topology) fn stop_holding(&self) {
        self.control().holding = false;
    }

    pub(in crate::engine::topology) fn enter_late(&self) {
        self.control().late = true;
    }

    pub(in crate::engine::topology) fn unresolved_when_cancelled(&self, invocation: InvocationId) {
        self.control().unresolved.push(invocation);
    }

    pub(in crate::engine::topology) fn panic_when_released(&self, invocation: InvocationId) {
        self.control().panicking.push(invocation);
    }

    pub(in crate::engine::topology) fn ending_unresolved(&self, invocation: InvocationId) {
        self.control().ending_unresolved.push(invocation);
    }

    fn unresolved_ending(
        &self,
        invocation: &InvocationId,
        result: Result<ProcessOutput, crate::runner::RunnerError>,
    ) -> Result<ProcessOutput, crate::runner::RunnerError> {
        if !self.control().ending_unresolved.contains(invocation) {
            return result;
        }
        Err(crate::runner::RunnerError::new(
            invocation,
            crate::error::ProcessFate::Unresolved,
            UpstrokeError::Refused {
                message: format!(
                    "the scaffold could not establish that `{invocation}` ended when it was \
                     released"
                ),
            },
        ))
    }

    pub(in crate::engine::topology) fn bar(&self, invocation: InvocationId) {
        self.control().barred.push(invocation);
    }

    pub(in crate::engine::topology) fn admit(
        &self,
        invocation: &InvocationId,
        within: Duration,
    ) -> bool {
        let deadline = crate::util::test_ambient::instant_now() + within;
        let mut control = self.control();
        loop {
            if control.inside(invocation) {
                return true;
            }
            if let Some(door) = control
                .doors
                .iter_mut()
                .find(|door| door.invocation == *invocation)
            {
                door.admitted = true;
                if let Some(waker) = door.waker.take() {
                    waker.wake();
                }
            }
            let now = crate::util::test_ambient::instant_now();
            if now >= deadline {
                return false;
            }
            control = self
                .changed
                .wait_timeout(control, deadline - now)
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .0;
        }
    }

    pub(in crate::engine::topology) fn inside(&self, invocation: &InvocationId) -> bool {
        self.control().inside(invocation)
    }

    pub(in crate::engine::topology) fn fail_probe(
        &self,
        target: ProbeTarget,
        failure: ProbeFailure,
    ) {
        self.control().failing.push((target, failure));
    }

    pub(in crate::engine::topology) fn waiting(&self) -> Vec<InvocationId> {
        waiting_in(&self.control())
    }

    pub(in crate::engine::topology) fn await_waiting(
        &self,
        count: usize,
        within: Duration,
    ) -> Vec<InvocationId> {
        let deadline = crate::util::test_ambient::instant_now() + within;
        let mut control = self.control();
        loop {
            let waiting = waiting_in(&control);
            let now = crate::util::test_ambient::instant_now();
            if waiting.len() >= count || now >= deadline {
                return waiting;
            }
            control = self
                .changed
                .wait_timeout(control, deadline - now)
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .0;
        }
    }

    pub(in crate::engine::topology) fn complete(
        &self,
        invocation: &InvocationId,
        result: Result<ProcessOutput, crate::runner::RunnerError>,
    ) -> Result<(), String> {
        let mut control = self.control();
        let Some(held) = control
            .held
            .iter_mut()
            .find(|held| held.invocation == *invocation)
        else {
            control.refused += 1;
            return Err(format!("`{invocation}` is not held by this runner"));
        };
        if held.delivered.is_some() {
            control.refused += 1;
            return Err(format!("`{invocation}` was already completed"));
        }
        let ending = if result.is_ok() {
            Ending::Completed
        } else {
            Ending::Failed
        };
        held.delivered = Some(result);
        if let Some(waker) = held.waker.take() {
            waker.wake();
        }
        control.endings.push((invocation.clone(), ending));
        self.changed.notify_all();
        Ok(())
    }

    pub(in crate::engine::topology) fn endings(&self) -> Vec<(InvocationId, Ending)> {
        self.control().endings.clone()
    }

    pub(in crate::engine::topology) fn refused_completions(&self) -> u32 {
        self.control().refused
    }

    fn control(&self) -> std::sync::MutexGuard<'_, Control> {
        self.control
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn durable_now(&self) -> Vec<String> {
        let path = self
            .log
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        let Some(path) = path else {
            return Vec::new();
        };
        let Ok(bytes) = std::fs::read(&path) else {
            return Vec::new();
        };
        let complete = bytes
            .iter()
            .rposition(|byte| *byte == b'\n')
            .and_then(|end| bytes.get(..=end))
            .unwrap_or_default();
        TopologyFold::parse_log(complete)
            .map(|events| {
                events
                    .iter()
                    .map(|event| event.body.kind().to_owned())
                    .collect()
            })
            .unwrap_or_default()
    }

    pub(in crate::engine::topology) fn ran(&self) -> Vec<Ran> {
        self.ran
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    fn start(&self, request: &RunnerRequest) -> Started {
        let durable_at_spawn = self.durable_now();
        let head_at_spawn = {
            let output = crate::workspace_manager::fixture::git_out(
                &request.workspace,
                &["rev-parse", "--verify", "--quiet", "HEAD"],
            );
            output
                .status
                .success()
                .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
        };
        let mut control = self.control();
        let policy = control
            .declared
            .clone()
            .unwrap_or_else(crate::runner::policy::host_policy);
        let image_id = policy.image.as_ref().map(|image| image.id.clone());
        self.ran
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(Ran {
                invocation: request.invocation.clone(),
                role: request.role.clone(),
                workspace: request.workspace.clone(),
                agent: request.agent.clone(),
                command: request.command.clone(),
                durable_at_spawn,
                head_at_spawn,
                request: request.clone(),
                policy,
                image_id,
            });
        if let ExecutionRole::Probe(target) = &request.role {
            if let Some(index) = control
                .failing
                .iter()
                .position(|(failing, _)| failing == target)
            {
                let (_, failure) = control.failing.remove(index);
                let ending = match failure {
                    ProbeFailure::Exit { .. } => Ending::Completed,
                    ProbeFailure::NeverStarted => Ending::Failed,
                };
                control.endings.push((request.invocation.clone(), ending));
                self.changed.notify_all();
                return Started::Ended(match failure {
                    ProbeFailure::Exit { code, stderr } => Ok(ProcessOutput {
                        code: Some(code),
                        stdout: String::new(),
                        stderr,
                        duration: Duration::from_millis(1),
                        timed_out: false,
                        output_limited: false,
                    }),
                    ProbeFailure::NeverStarted => Err(crate::runner::RunnerError::never_started(
                        &request.invocation,
                        UpstrokeError::Refused {
                            message: format!(
                                "the scaffold runner was told to fail `{}` before it started",
                                request.invocation
                            ),
                        },
                    )),
                });
            }
        }
        if control.holding {
            control.held.push(Held {
                invocation: request.invocation.clone(),
                waker: None,
                delivered: None,
            });
            self.changed.notify_all();
            return Started::Held;
        }
        drop(control);
        if let Some(result) = self
            .respond_to(request)
            .map(|result| self.unresolved_ending(&request.invocation, result))
        {
            let ending = if result.is_ok() {
                Ending::Completed
            } else {
                Ending::Failed
            };
            self.control()
                .endings
                .push((request.invocation.clone(), ending));
            self.changed.notify_all();
            return Started::Ended(result);
        }
        self.control()
            .endings
            .push((request.invocation.clone(), Ending::Completed));
        let mut codes = self
            .codes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let code = if codes.is_empty() { 0 } else { codes.remove(0) };
        Started::Ended(Ok(ProcessOutput {
            code: Some(code),
            stdout: if code == 0 {
                String::new()
            } else {
                format!("{GATE_DIAGNOSTIC} (exit {code})\n")
            },
            stderr: String::new(),
            duration: Duration::from_millis(1),
            timed_out: false,
            output_limited: false,
        }))
    }

    fn settle_held(
        &self,
        invocation: &InvocationId,
        cancellation: &Cancellation,
        waker: &Waker,
    ) -> Poll<Result<ProcessOutput, crate::runner::RunnerError>> {
        let mut control = self.control();
        let Some(index) = control
            .held
            .iter()
            .position(|held| held.invocation == *invocation)
        else {
            return Poll::Ready(Err(crate::runner::RunnerError::unresolved(
                invocation,
                UpstrokeError::Refused {
                    message: format!("`{invocation}` vanished from the scaffold runner's hold"),
                },
            )));
        };
        let delivered = control
            .held
            .get_mut(index)
            .and_then(|held| held.delivered.take());
        if let Some(result) = delivered {
            control.held.remove(index);
            self.changed.notify_all();
            if control.panicking.contains(invocation) {
                drop(control);
                panic!("the scaffold's runner fell over as `{invocation}` ended");
            }
            return Poll::Ready(result);
        }
        if cancellation.register(waker) {
            control.held.remove(index);
            let unresolved = control.unresolved.contains(invocation);
            control.endings.push((
                invocation.clone(),
                if unresolved {
                    Ending::CancelledUnresolved
                } else {
                    Ending::Cancelled
                },
            ));
            self.changed.notify_all();
            return Poll::Ready(Err(if unresolved {
                crate::runner::RunnerError::new(
                    invocation,
                    crate::error::ProcessFate::Unresolved,
                    UpstrokeError::Refused {
                        message: format!(
                            "the scaffold could not establish that `{invocation}` ended after its \
                             cancellation"
                        ),
                    },
                )
            } else {
                crate::runner::RunnerError::cancelled(invocation, crate::error::ProcessFate::Gone)
            }));
        }
        if let Some(held) = control.held.get_mut(index) {
            held.waker = Some(waker.clone());
        }
        Poll::Pending
    }

    fn abandon(&self, invocation: &InvocationId) {
        let mut control = self.control();
        if let Some(index) = control
            .held
            .iter()
            .position(|held| held.invocation == *invocation)
        {
            let held = control.held.remove(index);
            if held.delivered.is_none() {
                control
                    .endings
                    .push((invocation.clone(), Ending::Abandoned));
            }
            self.changed.notify_all();
        }
    }

    fn at_the_door(
        &self,
        invocation: &InvocationId,
        cancellation: &Cancellation,
        waker: &Waker,
    ) -> bool {
        let mut control = self.control();
        let barred = control.barred.contains(invocation);
        if !control.late && !barred {
            return false;
        }
        let cancelled = cancellation.register(waker);
        let position = control
            .doors
            .iter()
            .position(|door| door.invocation == *invocation);
        let admitted = position
            .and_then(|index| control.doors.get(index))
            .is_some_and(|door| door.admitted && !barred);
        if cancelled || admitted {
            if let Some(index) = position {
                control.doors.remove(index);
            }
            self.changed.notify_all();
            return false;
        }
        match position.and_then(|index| control.doors.get_mut(index)) {
            Some(door) => door.waker = Some(waker.clone()),
            None => control.doors.push(Door {
                invocation: invocation.clone(),
                admitted: false,
                waker: Some(waker.clone()),
            }),
        }
        self.changed.notify_all();
        true
    }

    fn leave_door(&self, invocation: &InvocationId) {
        let mut control = self.control();
        control.doors.retain(|door| door.invocation != *invocation);
        self.changed.notify_all();
    }

    fn cancelled_before_start(&self, invocation: &InvocationId) {
        self.control()
            .endings
            .push((invocation.clone(), Ending::CancelledBeforeStart));
        self.changed.notify_all();
    }
}

pub(in crate::engine::topology) fn exited(code: i32, stdout: String) -> ProcessOutput {
    ProcessOutput {
        code: Some(code),
        stdout,
        stderr: String::new(),
        duration: Duration::from_millis(1),
        timed_out: false,
        output_limited: false,
    }
}

fn waiting_in(control: &Control) -> Vec<InvocationId> {
    control
        .held
        .iter()
        .filter(|held| held.delivered.is_none())
        .map(|held| held.invocation.clone())
        .collect()
}

enum Started {
    Ended(Result<ProcessOutput, crate::runner::RunnerError>),
    Held,
}

struct Invocation<'a> {
    runner: &'a RecordingRunner,
    request: &'a RunnerRequest,
    cancellation: Cancellation,
    held: bool,
    ended: bool,
}

impl Future for Invocation<'_> {
    type Output = Result<ProcessOutput, crate::runner::RunnerError>;

    fn poll(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        if !self.held {
            if self.runner.at_the_door(
                &self.request.invocation,
                &self.cancellation,
                context.waker(),
            ) {
                return Poll::Pending;
            }
            if self.cancellation.is_cancelled() {
                self.ended = true;
                self.runner.cancelled_before_start(&self.request.invocation);
                return Poll::Ready(Err(crate::runner::RunnerError::cancelled(
                    &self.request.invocation,
                    crate::error::ProcessFate::NeverStarted,
                )));
            }
            match self.runner.start(self.request) {
                Started::Ended(result) => {
                    self.ended = true;
                    return Poll::Ready(result);
                }
                Started::Held => self.held = true,
            }
        }
        let polled = self.runner.settle_held(
            &self.request.invocation,
            &self.cancellation,
            context.waker(),
        );
        if polled.is_ready() {
            self.ended = true;
        }
        polled
    }
}

impl Drop for Invocation<'_> {
    fn drop(&mut self) {
        if self.held && !self.ended {
            self.runner.abandon(&self.request.invocation);
        } else if !self.ended {
            self.runner.leave_door(&self.request.invocation);
        }
    }
}

impl Runner for RecordingRunner {
    fn run<'a>(&'a self, request: &'a RunnerRequest, call: RunnerCall<'a>) -> RunFuture<'a> {
        Box::pin(Invocation {
            runner: self,
            request,
            cancellation: call.into_parts().cancellation,
            held: false,
            ended: false,
        })
    }
}

pub(in crate::engine::topology) struct AnsweringAdapter {
    id: &'static str,
    verdict: &'static str,
    status: crate::ir::OutcomeStatus,
    echo: bool,
    probes: bool,
    worker_usd: Option<f64>,
    review_usd: Option<f64>,
    /// Whether this adapter has parsed a review's reply, where its `id()` panics from then on.
    /// `None` for an adapter that can always name itself.
    unnamed_after_a_review: Option<AtomicBool>,
}

impl AnsweringAdapter {
    /// A reviewer's reply that holds no verdict. The review is asked again for it, where the
    /// adapter hands back what its process printed.
    pub(in crate::engine::topology) const NO_VERDICT: &'static str =
        "the scaffold's reviewer read the diff and gave no verdict";

    /// This adapter with other prices: `review_usd` for the output of a process that answered as
    /// the scaffold's reviewers do, with the verdict or with [`Self::NO_VERDICT`], and
    /// `worker_usd` for any other.
    pub(in crate::engine::topology) const fn pricing(
        self,
        worker_usd: Option<f64>,
        review_usd: Option<f64>,
    ) -> Self {
        Self {
            worker_usd,
            review_usd,
            ..self
        }
    }

    pub(in crate::engine::topology) const fn erroring(id: &'static str) -> Self {
        Self {
            status: crate::ir::OutcomeStatus::AgentError,
            ..Self::passing(id)
        }
    }

    pub(in crate::engine::topology) const fn asking(id: &'static str) -> Self {
        Self {
            verdict: "UPSTROKE-QUESTION: the spec names two incompatible \
                      formats and I should not pick one alone",
            ..Self::passing(id)
        }
    }

    pub(in crate::engine::topology) const fn rate_limited(id: &'static str) -> Self {
        Self {
            status: crate::ir::OutcomeStatus::RateLimited,
            ..Self::passing(id)
        }
    }

    pub(in crate::engine::topology) const fn passing(id: &'static str) -> Self {
        Self {
            id,
            verdict: PASSING_VERDICT,
            status: crate::ir::OutcomeStatus::Completed,
            echo: false,
            probes: false,
            worker_usd: Some(0.25),
            review_usd: Some(0.25),
            unnamed_after_a_review: None,
        }
    }

    pub(in crate::engine::topology) const fn probing(id: &'static str) -> Self {
        Self {
            probes: true,
            ..Self::passing(id)
        }
    }

    pub(in crate::engine::topology) const fn echoing(id: &'static str) -> Self {
        Self {
            echo: true,
            ..Self::passing(id)
        }
    }
}

impl crate::agent::AgentAdapter for AnsweringAdapter {
    fn id(&self) -> &'static str {
        if let Some(reviewed) = &self.unnamed_after_a_review {
            assert!(
                !reviewed.load(Ordering::SeqCst),
                "the scaffold's `{}` adapter cannot name itself after a review",
                self.id
            );
        }
        self.id
    }

    fn probe(&self, runner: &dyn Runner) -> Result<crate::agent::Caps, UpstrokeError> {
        assert!(
            self.probes,
            "the scaffold's attempts do not pre-flight; `preflight.rs` owns that path"
        );
        let request = crate::agent::probe_request(
            self.id,
            CommandSpec::new(self.id).arg("--version"),
            0,
            Duration::from_secs(10),
        )?;
        let output = runner.run_blocking(&request)?;
        if output.code != Some(0) {
            return Err(UpstrokeError::Agent {
                message: format!("`{} --version` exited {:?}", self.id, output.code),
            });
        }
        Ok(crate::agent::Caps {
            version: "9.9.9".to_owned(),
            json_output: true,
            session_resume: true,
            cost_reporting: true,
            read_only_mode: false,
            acp: false,
            model_list: false,
            models: None,
        })
    }

    fn build(&self, run: &crate::agent::TaskRun) -> Result<CommandSpec, UpstrokeError> {
        let spec = CommandSpec::new(self.id)
            .arg("--prompt")
            .arg(run.prompt.clone());
        match &run.resume_session {
            Some(session) => Ok(spec.arg("--resume").arg(session.clone())),
            None => Ok(spec),
        }
    }

    fn parse(
        &self,
        out: &crate::agent::ProcessOutput,
    ) -> Result<crate::ir::Outcome, UpstrokeError> {
        let review = out.stdout == PASSING_VERDICT || out.stdout == Self::NO_VERDICT;
        if let (true, Some(reviewed)) = (review, &self.unnamed_after_a_review) {
            reviewed.store(true, Ordering::SeqCst);
        }
        Ok(crate::ir::Outcome {
            status: self.status,
            diff: String::new(),
            detail: Some(if self.echo {
                out.stdout.clone()
            } else {
                self.verdict.to_owned()
            }),
            session_id: Some(format!("{}-session", self.id)),
            usage: None,
            cost_usd: if review {
                self.review_usd
            } else {
                self.worker_usd
            },
            transcript_path: PathBuf::new(),
            duration: out.duration,
        })
    }

    fn materialize_permissions(
        &self,
        _profile: &crate::ir::WorkerProfile,
        _gate_cmds: &[String],
        _dir: &Path,
        _stem: &str,
    ) -> Result<Option<PathBuf>, UpstrokeError> {
        Ok(None)
    }
}

pub(in crate::engine::topology) struct ScaffoldAdapters {
    primary: AnsweringAdapter,
    second: AnsweringAdapter,
}

impl ScaffoldAdapters {
    pub(in crate::engine::topology) const fn erroring() -> Self {
        Self {
            primary: AnsweringAdapter::erroring(AGENT),
            second: AnsweringAdapter::passing(REVIEW_AGENT),
        }
    }

    pub(in crate::engine::topology) const fn asking() -> Self {
        Self {
            primary: AnsweringAdapter::asking(AGENT),
            second: AnsweringAdapter::passing(REVIEW_AGENT),
        }
    }

    pub(in crate::engine::topology) const fn rate_limiting() -> Self {
        Self {
            primary: AnsweringAdapter::rate_limited(AGENT),
            second: AnsweringAdapter::passing(REVIEW_AGENT),
        }
    }

    pub(in crate::engine::topology) const fn rate_limiting_the_second_reviewer() -> Self {
        Self {
            primary: AnsweringAdapter::passing(AGENT),
            second: AnsweringAdapter {
                verdict: "429 Too Many Requests",
                ..AnsweringAdapter::rate_limited(REVIEW_AGENT)
            },
        }
    }

    pub(in crate::engine::topology) const fn new() -> Self {
        Self {
            primary: AnsweringAdapter::passing(AGENT),
            second: AnsweringAdapter::passing(REVIEW_AGENT),
        }
    }

    /// Adapters that pass everything. The primary, which runs the workers and the first review of
    /// each judgement, reports these prices.
    pub(in crate::engine::topology) const fn pricing(
        worker_usd: Option<f64>,
        review_usd: Option<f64>,
    ) -> Self {
        Self {
            primary: AnsweringAdapter::passing(AGENT).pricing(worker_usd, review_usd),
            second: AnsweringAdapter::passing(REVIEW_AGENT),
        }
    }

    /// [`Self::pricing`] with a primary that hands back what its process printed, so what a
    /// test's responder prints for a review decides whether the reply holds a verdict.
    pub(in crate::engine::topology) const fn pricing_what_is_printed(
        worker_usd: Option<f64>,
        review_usd: Option<f64>,
    ) -> Self {
        Self {
            primary: AnsweringAdapter::echoing(AGENT).pricing(worker_usd, review_usd),
            second: AnsweringAdapter::passing(REVIEW_AGENT),
        }
    }

    /// [`Self::pricing_what_is_printed`] with a primary whose `id()` panics once it has parsed a
    /// review's reply.
    pub(in crate::engine::topology) const fn unnamed_after_a_review(
        worker_usd: Option<f64>,
        review_usd: Option<f64>,
    ) -> Self {
        Self {
            primary: AnsweringAdapter {
                unnamed_after_a_review: Some(AtomicBool::new(false)),
                ..AnsweringAdapter::echoing(AGENT).pricing(worker_usd, review_usd)
            },
            second: AnsweringAdapter::passing(REVIEW_AGENT),
        }
    }

    pub(in crate::engine::topology) const fn echoing() -> Self {
        Self {
            primary: AnsweringAdapter::echoing(AGENT),
            second: AnsweringAdapter::echoing(REVIEW_AGENT),
        }
    }

    pub(in crate::engine::topology) const fn probing() -> Self {
        Self {
            primary: AnsweringAdapter::probing(AGENT),
            second: AnsweringAdapter::probing(REVIEW_AGENT),
        }
    }
}

impl crate::agent::AdapterSource for ScaffoldAdapters {
    fn get(&self, id: &str) -> Option<&dyn crate::agent::AgentAdapter> {
        if id == AGENT {
            Some(&self.primary)
        } else if id == REVIEW_AGENT {
            Some(&self.second)
        } else {
            None
        }
    }
}
