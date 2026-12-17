use tokio::sync::{mpsc, oneshot};

use crate::error::UpstrokeError;
use crate::runner::InvocationId;

use super::super::identity::{InvocationEnd, SlotPair};
use super::super::preflight::Registrar;
use super::super::select::Standing;
use super::protocol::{PipelineId, Reply, ToCoordinator};

// A spawned pipeline's side of the protocol: every message it sends is bound to
// its `PipelineId`, and it waits only for the replies the coordinator owes it.
pub(super) struct Client {
    pub(super) pipeline: PipelineId,
    pub(super) outbox: mpsc::UnboundedSender<ToCoordinator>,
    pub(super) gated: bool,
}

impl Client {
    pub(super) fn send(&self, message: ToCoordinator) -> bool {
        self.outbox.send(message).is_ok()
    }

    fn ask(&self, message: impl FnOnce(Reply) -> ToCoordinator) -> Result<(), UpstrokeError> {
        let (reply, answer) = oneshot::channel();
        if !self.send(message(reply)) {
            return Err(closed());
        }
        answer.blocking_recv().unwrap_or_else(|_| Err(closed()))
    }
}

impl Registrar for Client {
    fn admit(
        &self,
        invocation: &InvocationId,
        slots: Option<(SlotPair, Standing)>,
    ) -> Result<(), UpstrokeError> {
        self.ask(|reply| ToCoordinator::Admit {
            pipeline: self.pipeline,
            invocation: invocation.clone(),
            pair: slots.map(|(pair, _)| pair),
            reply,
        })
    }

    fn ended(&self, invocation: &InvocationId, end: InvocationEnd) -> Result<(), UpstrokeError> {
        if self.send(ToCoordinator::Ended {
            pipeline: self.pipeline,
            invocation: invocation.clone(),
            end,
        }) {
            Ok(())
        } else {
            Err(closed())
        }
    }

    fn snapshot_begin(&self) -> Result<(), UpstrokeError> {
        if !self.gated {
            return Ok(());
        }
        self.ask(|reply| ToCoordinator::SnapshotBegin {
            pipeline: self.pipeline,
            reply,
        })
    }

    fn snapshot_end(&self) {
        if self.gated {
            self.send(ToCoordinator::SnapshotEnd {
                pipeline: self.pipeline,
            });
        }
    }
}

// The coordinator's wait timer (the record's §9.16, I2-3 and I2-5). Owner: the
// coordinator, which starts it before it builds its runtime and stops and joins
// it when it ends; the thread holds a clone of the coordinator's own outbox.
// Protocol: one request at a time — a wait does not nest — carries a token and a
// length; the thread sleeps the length and then sends `Wake { token }` into the
// inbox. The sleep runs under `catch_unwind`, so a sleep that unwinds is still
// answered and the thread goes on serving: the thread's only calls are the wait
// for the next request, the sleep and the send, it ends only when the
// coordinator drops its sender, and so every request it accepted is answered
// within its length. A request it can no longer accept is the coordinator's
// typed refusal, never a sleep. The join reports a sleep that unwound, or a
// thread that did, as a warning.
pub(super) struct Timer {
    requests: Option<std::sync::mpsc::Sender<(u64, std::time::Duration)>>,
    thread: Option<std::thread::JoinHandle<u32>>,
}

impl Timer {
    pub(super) fn start(
        outbox: mpsc::UnboundedSender<ToCoordinator>,
    ) -> Result<Self, UpstrokeError> {
        Self::starting(outbox, std::thread::sleep)
    }

    pub(super) fn starting(
        outbox: mpsc::UnboundedSender<ToCoordinator>,
        sleep: fn(std::time::Duration),
    ) -> Result<Self, UpstrokeError> {
        let (requests, waits) = std::sync::mpsc::channel::<(u64, std::time::Duration)>();
        let thread = std::thread::Builder::new()
            .name("upstroke-coordinator-timer".to_owned())
            .spawn(move || {
                let mut unwound: u32 = 0;
                while let Ok((token, pause)) = waits.recv() {
                    if std::panic::catch_unwind(|| sleep(pause)).is_err() {
                        unwound = unwound.saturating_add(1);
                    }
                    let _ = outbox.send(ToCoordinator::Wake { token });
                }
                unwound
            })
            .map_err(|error| UpstrokeError::Refused {
                message: format!(
                    "the coordinator's wait timer could not be started ({error}), so no registry \
                     access's wait could be answered without sleeping on the coordinator; \
                     nothing was spawned or appended, and the run is resumable"
                ),
            })?;
        Ok(Self {
            requests: Some(requests),
            thread: Some(thread),
        })
    }

    pub(super) fn wake(&self, token: u64, pause: std::time::Duration) -> Result<(), UpstrokeError> {
        self.requests
            .as_ref()
            .and_then(|requests| requests.send((token, pause)).ok())
            .ok_or_else(|| UpstrokeError::Refused {
                message: "the coordinator's wait timer has stopped, so a registry access's wait \
                          could not be timed; the access stopped rather than sleep on the \
                          coordinator, and the command ends resumably"
                    .to_owned(),
            })
    }

    pub(super) fn stop(&mut self) -> Option<String> {
        self.requests = None;
        let thread = self.thread.take()?;
        match thread.join() {
            Ok(0) => None,
            Ok(unwound) => Some(format!(
                "the coordinator's wait timer unwound inside {unwound} of its sleeps and answered \
                 each wait all the same"
            )),
            Err(_) => Some("the coordinator's wait timer's thread panicked".to_owned()),
        }
    }
}

impl Drop for Timer {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

pub(super) fn closed() -> UpstrokeError {
    UpstrokeError::Refused {
        message: "the coordinator stopped listening to this pipeline, which is ending".to_owned(),
    }
}

pub(super) fn cancelled(invocation: &InvocationId) -> UpstrokeError {
    UpstrokeError::Refused {
        message: format!(
            "`{invocation}` was not started: its pipeline was cancelled while it waited for the \
             coordinator"
        ),
    }
}

pub(super) fn stuck(described: &str) -> UpstrokeError {
    UpstrokeError::Refused {
        message: format!(
            "every live pipeline is waiting on the coordinator or its observer and the observer \
             released nothing ({described}); the run is resumable"
        ),
    }
}

pub(super) fn panicked(payload: &(dyn std::any::Any + Send)) -> UpstrokeError {
    let what = payload
        .downcast_ref::<&str>()
        .map(|text| (*text).to_owned())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "a payload that is not text".to_owned());
    UpstrokeError::Refused {
        message: format!("a pipeline panicked ({what}); its completion is this error"),
    }
}
