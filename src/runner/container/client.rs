#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, PoisonError};
use std::time::{Duration, Instant};

use crate::agent::ProcessOutput;
use crate::agent::proc::ProcessFailure;
use crate::error::ProcessFate;
use crate::runner::Cancellation;

use super::DockerCli;
use super::codec::{QuestionStop, exit_text, spelled, unfinished};
use super::diagnostics::classify_docker_failure;
use super::runtime::{RuntimeError, RuntimeOp, Settled};

pub(super) const ATTACHED_START_POLL: Duration = Duration::from_millis(25);

pub(super) const CLIENT_GRACE: Duration = Duration::from_secs(5);

#[derive(Debug)]
pub(super) enum ClientRecord {
    Owned(AttachedClient),
    Unresolved(String),
}

#[derive(Debug)]
pub(super) enum ClientSettlement {
    Absent,
    Ended(ClientEnd),
    Unresolved(String),
}

/// One attached container start's client: its funnel stop flag and supervisor
/// thread handle, kept until taken by `into_end`. Intentionally has no `Drop`
/// (the funnel bounds the client on its deadline + backstop even if dropped
/// unsettled).
#[derive(Debug)]
pub(super) struct AttachedClient {
    pub(super) stop: Arc<AtomicBool>,
    pub(super) supervisor: Option<std::thread::JoinHandle<Result<ProcessOutput, ProcessFailure>>>,
}

impl AttachedClient {
    pub(super) fn has_ended(&self) -> bool {
        self.supervisor
            .as_ref()
            .is_none_or(std::thread::JoinHandle::is_finished)
    }

    fn ask_to_stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
    }

    fn into_end(mut self) -> ClientEnd {
        let stopped = self.stop.load(Ordering::SeqCst);
        match self.supervisor.take().map(std::thread::JoinHandle::join) {
            Some(Ok(Ok(output))) if output.timed_out || (stopped && output.code.is_none()) => {
                ClientEnd::Stopped
            }
            Some(Ok(Ok(output))) => ClientEnd::Exited(output.code),
            Some(Ok(Err(failure))) => ClientEnd::Failed {
                fate: failure.fate,
                error: failure.error.to_string(),
            },
            Some(Err(_)) => ClientEnd::Failed {
                fate: ProcessFate::Unresolved,
                error: "the thread supervising it panicked".to_owned(),
            },
            None => ClientEnd::Failed {
                fate: ProcessFate::Unresolved,
                error: "its end was already taken".to_owned(),
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum ClientEnd {
    Exited(Option<i32>),
    Stopped,
    Failed { fate: ProcessFate, error: String },
}

impl ClientEnd {
    pub(super) fn describe(&self) -> String {
        match self {
            Self::Exited(code) => format!("ended ({})", exit_text(*code)),
            Self::Stopped => "was stopped and reaped".to_owned(),
            Self::Failed { fate, error } => format!("failed ({}): {error}", fate.describe()),
        }
    }
}

#[derive(Debug)]
pub(super) enum NotStarted {
    Unobserved(RuntimeError),
    Gone,
    ClientEnded,
    DeadlinePassed,
    Cancelled,
}

impl DockerCli {
    pub(super) fn answer_within(
        &self,
        op: RuntimeOp,
        target: &str,
        args: &[&str],
        outcome: Result<ProcessOutput, ProcessFailure>,
    ) -> Result<String, RuntimeError> {
        self.read_outcome(op, target, args, outcome, QuestionStop::NeverFired)
    }

    pub(super) fn answer_recording_stop(
        &self,
        op: RuntimeOp,
        target: &str,
        args: &[&str],
        cancellation: &Cancellation,
        question: impl FnOnce(&dyn Fn() -> bool) -> Result<ProcessOutput, ProcessFailure>,
    ) -> Result<String, RuntimeError> {
        let record = std::cell::Cell::new(QuestionStop::NeverFired);
        let stop = || {
            let cancelled = cancellation.is_cancelled();
            if cancelled {
                record.set(QuestionStop::Fired);
            }
            cancelled
        };
        let outcome = question(&stop);
        self.read_outcome(op, target, args, outcome, record.get())
    }

    fn read_outcome(
        &self,
        op: RuntimeOp,
        target: &str,
        args: &[&str],
        outcome: Result<ProcessOutput, ProcessFailure>,
        stop: QuestionStop,
    ) -> Result<String, RuntimeError> {
        let output = outcome.map_err(|failure| self.unanswered(op, target, args, failure))?;
        if output.timed_out || output.code.is_none() {
            return Err(unfinished(op, args, &output, stop));
        }
        if output.output_limited {
            return Err(RuntimeError::Failed {
                operation: op,
                detail: format!("{} answered more than this runner reads", spelled(args)),
            });
        }
        if output.code == Some(0) {
            return Ok(output.stdout);
        }
        Err(classify_docker_failure(op, output.stderr.trim().to_owned()))
    }

    pub(super) fn unanswered(
        &self,
        op: RuntimeOp,
        target: &str,
        args: &[&str],
        failure: ProcessFailure,
    ) -> RuntimeError {
        let asked = spelled(args);
        match failure.fate {
            ProcessFate::NeverStarted => RuntimeError::Unreachable {
                operation: op,
                detail: format!("{asked} could not be started: {}", failure.error),
            },
            ProcessFate::Gone => RuntimeError::Failed {
                operation: op,
                detail: format!("{asked} failed after it ended: {}", failure.error),
            },
            ProcessFate::Unresolved => {
                let fact = format!(
                    "{asked}, asked about `{target}`, ended its supervision without \
                     establishing its process gone, so {}: {}",
                    ProcessFate::Unresolved.describe(),
                    failure.error
                );
                self.hold_unresolved(target, &fact);
                RuntimeError::Unresolved {
                    operation: op,
                    detail: fact,
                }
            }
        }
    }

    /// Hold `fact`, a process a question about container `name` started and could not establish
    /// gone, under that container. Every later settlement of the container reads it
    /// ([`Self::settle_client_of`]), as an unresolved attached client is read, and nothing
    /// removes it: a later successful cleanup of another process, or of the container itself,
    /// does not establish this one gone.
    fn hold_unresolved(&self, name: &str, fact: &str) {
        let mut held = self
            .unresolved_questions
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let facts = held.entry(name.to_owned()).or_default();
        if !facts.is_empty() {
            facts.push_str("; ");
        }
        facts.push_str(fact);
    }

    pub(super) fn own_client(&self, name: &str, client: AttachedClient) {
        self.deliveries
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(name.to_owned(), ClientRecord::Owned(client));
    }

    pub(super) fn client_record(&self, name: &str) -> Option<ClientRecord> {
        self.deliveries
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(name)
    }

    pub(super) fn keep_client_record(&self, name: &str, record: ClientRecord) {
        self.deliveries
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(name.to_owned(), record);
    }

    /// How container `name`'s processes settled: its attached client's end, and every process a
    /// question about it left unresolved, which makes the settlement unresolved whatever the
    /// client did.
    pub(super) fn settle_client_of(&self, name: &str) -> ClientSettlement {
        let settled = self.settle_attached_client_of(name);
        let held = self
            .unresolved_questions
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(name)
            .cloned();
        let Some(questions) = held else {
            return settled;
        };
        ClientSettlement::Unresolved(match settled {
            ClientSettlement::Unresolved(fact) => format!("{fact}; {questions}"),
            ClientSettlement::Ended(end) => {
                format!("its attached client {}; {questions}", end.describe())
            }
            ClientSettlement::Absent => questions,
        })
    }

    fn settle_attached_client_of(&self, name: &str) -> ClientSettlement {
        let client = match self.client_record(name) {
            None => return ClientSettlement::Absent,
            Some(ClientRecord::Unresolved(fact)) => {
                self.keep_client_record(name, ClientRecord::Unresolved(fact.clone()));
                return ClientSettlement::Unresolved(fact);
            }
            Some(ClientRecord::Owned(client)) => client,
        };
        if !settle_client(
            || client.has_ended(),
            || client.ask_to_stop(),
            CLIENT_GRACE,
            ATTACHED_START_POLL,
        ) {
            self.keep_client_record(name, ClientRecord::Owned(client));
            return ClientSettlement::Unresolved(format!(
                "the attached client that fed `{name}` its stdin had not ended {}s after it was \
                 asked to stop, so a process of this container may still be running; it stays \
                 owned",
                CLIENT_GRACE.as_secs()
            ));
        }
        match client.into_end() {
            ClientEnd::Failed {
                fate: ProcessFate::Unresolved,
                error,
            } => {
                let fact = format!(
                    "the attached client that fed `{name}` its stdin ended its supervision \
                     without establishing its process gone, so a process of this container may \
                     still be running: {error}"
                );
                self.keep_client_record(name, ClientRecord::Unresolved(fact.clone()));
                ClientSettlement::Unresolved(fact)
            }
            end => ClientSettlement::Ended(end),
        }
    }

    pub(super) fn settle_removed_client(&self, name: &str) -> Result<(), RuntimeError> {
        match self.settle_client_of(name) {
            ClientSettlement::Absent | ClientSettlement::Ended(_) => Ok(()),
            ClientSettlement::Unresolved(fact) => Err(RuntimeError::Unresolved {
                operation: RuntimeOp::Remove,
                detail: fact,
            }),
        }
    }
}

pub(super) fn await_started(
    deadline: Instant,
    cancellation: &Cancellation,
    poll: Duration,
    mut state: impl FnMut() -> Result<Option<String>, RuntimeError>,
    client_ended: impl Fn() -> bool,
) -> Result<(), NotStarted> {
    loop {
        let ended = client_ended();
        let observed = match state() {
            Ok(observed) => observed,
            // An observation whose process could not be established gone is reported as itself,
            // whatever else coincided with it: that fact must reach the start's settlement.
            Err(error @ RuntimeError::Unresolved { .. }) => {
                return Err(NotStarted::Unobserved(error));
            }
            // A bounded observation ends at the deadline or on cancellation, and what ended
            // it is reported as itself rather than as a state the runtime could not give.
            Err(_) if cancellation.is_cancelled() => return Err(NotStarted::Cancelled),
            Err(_) if crate::runner::container::monotonic_now() >= deadline => {
                return Err(NotStarted::DeadlinePassed);
            }
            Err(error) => return Err(NotStarted::Unobserved(error)),
        };
        match observed.as_deref() {
            Some("created") => {}
            Some(_) => return Ok(()),
            None => return Err(NotStarted::Gone),
        }
        if ended {
            return Err(NotStarted::ClientEnded);
        }
        if cancellation.is_cancelled() {
            return Err(NotStarted::Cancelled);
        }
        if crate::runner::container::monotonic_now() >= deadline {
            return Err(NotStarted::DeadlinePassed);
        }
        std::thread::sleep(poll);
    }
}

pub(super) fn settle_client(
    has_ended: impl Fn() -> bool,
    ask_to_stop: impl Fn(),
    grace: Duration,
    poll: Duration,
) -> bool {
    let ended_within = |limit: Duration| {
        let until = crate::runner::container::monotonic_now() + limit;
        while !has_ended() && crate::runner::container::monotonic_now() < until {
            std::thread::sleep(poll);
        }
        has_ended()
    };
    if ended_within(grace) {
        return true;
    }
    ask_to_stop();
    ended_within(grace)
}

pub(super) fn delivery_verdict(
    name: &str,
    end: &ClientEnd,
    exit_code: Option<i32>,
) -> Result<(), RuntimeError> {
    let failed = |detail: String| -> Result<(), RuntimeError> {
        Err(RuntimeError::Failed {
            operation: RuntimeOp::Collect,
            detail,
        })
    };
    match end {
        ClientEnd::Exited(code) if *code == exit_code => Ok(()),
        ClientEnd::Exited(code) => failed(format!(
            "the attached client that fed `{name}` its stdin ended ({}) while the container \
             exited ({}): the attach broke, and the input may not have been delivered",
            exit_text(*code),
            exit_text(exit_code)
        )),
        ClientEnd::Stopped => failed(format!(
            "the attached client that fed `{name}` its stdin did not end with the container and \
             was stopped: the input may not have been delivered"
        )),
        ClientEnd::Failed { fate, error } => failed(format!(
            "the attached client that fed `{name}` its stdin failed ({}): {error}",
            fate.describe()
        )),
    }
}

pub(super) fn combined_removal(
    removed: Result<Settled, RuntimeError>,
    client: Result<(), RuntimeError>,
) -> Result<Settled, RuntimeError> {
    match (removed, client) {
        (removed, Ok(())) => removed,
        (Ok(_), Err(client)) => Err(client),
        (Err(removal), Err(RuntimeError::Unresolved { operation, detail })) => {
            Err(RuntimeError::Unresolved {
                operation,
                detail: format!("{detail}; and the container's own removal failed: {removal}"),
            })
        }
        (Err(removal), Err(client)) => Err(RuntimeError::Failed {
            operation: removal.operation(),
            detail: format!("{removal}; and its attached client: {client}"),
        }),
    }
}
