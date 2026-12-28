use std::borrow::BorrowMut;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, PoisonError};

use crate::agent::ProcessOutput;
use crate::agent::proc::stop;
use crate::error::{ProcessFate, UpstrokeError};
use crate::runner::{
    Cancellation, InvocationId, RunFuture, Runner, RunnerCall, RunnerError, RunnerRequest,
};
use crate::workspace_manager::ComposedCommonDir;

use super::super::identity::{InvocationEnd, InvocationLedger, SlotPair, is_slotted};
use super::super::select::Standing;

pub(in crate::engine::topology) enum Slots {
    None,
    Probe,
    Pipeline {
        standing: Standing,
        pool: Option<String>,
    },
}

pub trait Registrar: Sync {
    fn admit(
        &self,
        invocation: &InvocationId,
        slots: Option<(SlotPair, Standing)>,
    ) -> Result<(), UpstrokeError>;

    fn ended(&self, invocation: &InvocationId, end: InvocationEnd) -> Result<(), UpstrokeError>;

    fn snapshot_begin(&self) -> Result<(), UpstrokeError> {
        Ok(())
    }

    fn snapshot_end(&self) {}
}

// The synchronous registrar: the ledger's owner calls it from the one thread
// that runs every invocation, so a pair it cannot grant at once is refused
// (R-O). The lock guards the register and settle calls only, never the Runner
// call between them.
impl<L: BorrowMut<InvocationLedger> + Send> Registrar for Mutex<L> {
    fn admit(
        &self,
        invocation: &InvocationId,
        slots: Option<(SlotPair, Standing)>,
    ) -> Result<(), UpstrokeError> {
        let mut guard = self.lock().unwrap_or_else(PoisonError::into_inner);
        let ledger: &mut InvocationLedger = (*guard).borrow_mut();
        ledger.register_at_once(
            invocation,
            slots
                .as_ref()
                .map(|(pair, standing)| (pair.clone(), standing)),
        )
    }

    fn ended(&self, invocation: &InvocationId, end: InvocationEnd) -> Result<(), UpstrokeError> {
        let mut guard = self.lock().unwrap_or_else(PoisonError::into_inner);
        let ledger: &mut InvocationLedger = (*guard).borrow_mut();
        ledger.end(invocation, &end).map(drop)
    }
}

#[derive(Debug, Clone, Default)]
pub struct Carried {
    cancellation: Cancellation,
    leases: Vec<PathBuf>,
}

impl Carried {
    #[must_use]
    pub const fn new(cancellation: Cancellation, leases: Vec<PathBuf>) -> Self {
        Self {
            cancellation,
            leases,
        }
    }

    #[must_use]
    pub fn call(&self) -> RunnerCall<'_> {
        RunnerCall::new(self.cancellation.clone()).holding_cleanup_leases(&self.leases)
    }

    pub(super) fn rebuild<'a>(&'a self, call: RunnerCall<'a>) -> RunnerCall<'a> {
        let parts = call.into_parts();
        let mut rebuilt = self.call();
        if let Some(spawn) = parts.spawn {
            rebuilt = rebuilt.observed_by(spawn);
        }
        if let Some(container) = parts.container {
            rebuilt = rebuilt.observed_in_container_by(container);
        }
        if let Some(marker) = parts.input_marker {
            rebuilt = rebuilt.holding_input_until(marker);
        }
        rebuilt
    }
}

pub(in crate::engine::topology) struct Registering<'a, R: ?Sized> {
    inner: &'a dyn Runner,
    registrar: &'a R,
    slots: Slots,
    carried: Option<&'a Carried>,
    completed: AtomicU32,
    // What the inner runner composes for the `GIT_COMMON_DIR` of each request
    // this boundary admitted, in admission order. `run` pushes one report per
    // admitted request before it hands that request to the inner runner, and
    // holds the lock for that push alone, never across the inner run. The
    // owner reads the reports once, after the last run has returned, by
    // consuming the boundary (`into_composed`). A poisoned lock keeps the
    // reports pushed before the panic.
    composed: Mutex<Vec<ComposedCommonDir>>,
}

impl<'a, R: ?Sized> Registering<'a, R> {
    pub(in crate::engine::topology) const fn new(
        inner: &'a dyn Runner,
        registrar: &'a R,
        slots: Slots,
    ) -> Self {
        Self {
            inner,
            registrar,
            slots,
            carried: None,
            completed: AtomicU32::new(0),
            composed: Mutex::new(Vec::new()),
        }
    }

    pub(in crate::engine::topology) const fn carrying(mut self, carried: &'a Carried) -> Self {
        self.carried = Some(carried);
        self
    }

    pub(in crate::engine::topology) fn completed(&self) -> u32 {
        self.completed.load(Ordering::Relaxed)
    }

    pub(in crate::engine::topology) fn into_composed(self) -> Vec<ComposedCommonDir> {
        self.composed
            .into_inner()
            .unwrap_or_else(PoisonError::into_inner)
    }
}

impl<R: Registrar + ?Sized> Runner for Registering<'_, R> {
    fn run<'a>(&'a self, request: &'a RunnerRequest, call: RunnerCall<'a>) -> RunFuture<'a> {
        Box::pin(async move {
            self.admit(request)?;
            let composed = self.inner.composed_common_dir(request);
            self.composed
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(composed);
            let call = match self.carried {
                Some(carried) => carried.rebuild(call),
                None => call,
            };
            let outcome = self.inner.run(request, call).await;
            self.settle(request, outcome.map_err(|failure| self.stopped(failure)))
        })
    }

    fn composed_common_dir(&self, request: &RunnerRequest) -> ComposedCommonDir {
        self.inner.composed_common_dir(request)
    }
}

impl<R: Registrar + ?Sized> Registering<'_, R> {
    fn admit(&self, request: &RunnerRequest) -> Result<(), RunnerError> {
        let refused = |error: UpstrokeError| RunnerError::never_started(&request.invocation, error);
        let slots = if is_slotted(&request.invocation) {
            let standing = match &self.slots {
                Slots::None => {
                    return Err(refused(UpstrokeError::Refused {
                        message: format!(
                            "`{}` is a slotted invocation and this boundary holds no slots; \
                             INV-23's non-slotted probe is the recorded shell alone",
                            request.invocation
                        ),
                    }));
                }
                Slots::Probe => Standing::preflight(),
                Slots::Pipeline { standing, .. } => *standing,
            };
            let Some(agent) = request.agent.as_ref() else {
                return Err(refused(UpstrokeError::Refused {
                    message: format!(
                        "`{}` is a slotted invocation with no agent binding; the pair it would \
                         take is `{{agent, pool?}}` and there is no agent to name",
                        request.invocation
                    ),
                }));
            };
            let pool = match &self.slots {
                Slots::Pipeline { pool, .. } => pool.clone(),
                Slots::None | Slots::Probe => None,
            };
            Some((
                SlotPair {
                    agent: agent.to_string(),
                    pool,
                },
                standing,
            ))
        } else {
            None
        };
        self.registrar
            .admit(&request.invocation, slots)
            .map_err(|error| match self.carried {
                Some(carried) if carried.cancellation.is_cancelled() => {
                    RunnerError::cancelled(&request.invocation, ProcessFate::NeverStarted)
                }
                _ => refused(error),
            })
    }

    /// `failure`, as a cancellation if a terminating signal refused the start of a pipeline's
    /// call. Any other failure stays what it is, whether or not a signal is pending.
    fn stopped(&self, failure: RunnerError) -> RunnerError {
        if self.carried.is_none()
            || failure.is_cancelled()
            || failure.fate != ProcessFate::NeverStarted
            || !stop::refused_the_launch(&failure.source)
        {
            return failure;
        }
        let mut cancelled = RunnerError::cancelled(&failure.invocation, failure.fate);
        cancelled.source = failure.source;
        cancelled
    }

    fn settle(
        &self,
        request: &RunnerRequest,
        outcome: Result<ProcessOutput, RunnerError>,
    ) -> Result<ProcessOutput, RunnerError> {
        let settled = |error: UpstrokeError| match &outcome {
            Ok(_) => RunnerError::gone(&request.invocation, error),
            Err(failure) => RunnerError::new(&request.invocation, failure.fate, error),
        };
        self.registrar
            .ended(&request.invocation, InvocationEnd::of(&outcome))
            .map_err(settled)?;
        if outcome.is_ok() {
            self.completed.fetch_add(1, Ordering::Relaxed);
        }
        outcome
    }
}
