#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use crate::error::{ProcessFate, UpstrokeError};

use super::runtime::{Liveness, RuntimeError, RuntimeOp, Settled};

pub(super) fn refused(error: RuntimeError) -> UpstrokeError {
    match error {
        RuntimeError::Unresolved { operation, .. } => UpstrokeError::Runner {
            invocation: format!("the container runtime's `{operation}`"),
            fate: ProcessFate::Unresolved,
            source: Box::new(UpstrokeError::Refused {
                message: error.to_string(),
            }),
        },
        other => UpstrokeError::Refused {
            message: other.to_string(),
        },
    }
}

const UNREACHABLE_DIAGNOSTICS: &[&str] = &[
    "cannot connect to the docker daemon",
    "error during connect",
    "is the docker daemon running",
    "if the daemon is running",
    "permission denied while trying to connect",
    "failed to connect to the docker api",
    "the docker daemon is not running",
];

#[must_use]
pub fn is_unreachable_diagnostic(detail: &str) -> bool {
    if speaks_for_the_daemon(detail) {
        return false;
    }
    let lower = detail.to_ascii_lowercase();
    UNREACHABLE_DIAGNOSTICS
        .iter()
        .any(|shape| lower.contains(shape))
}

#[must_use]
pub fn classify_docker_failure(operation: RuntimeOp, detail: String) -> RuntimeError {
    if is_unreachable_diagnostic(&detail) {
        return RuntimeError::Unreachable { operation, detail };
    }
    RuntimeError::Failed { operation, detail }
}

const DAEMON_ANSWER: &str = "error response from daemon:";

fn daemon_answer_about(target: &str, detail: &str) -> Option<String> {
    let target = target.trim().to_ascii_lowercase();
    if target.is_empty() {
        return None;
    }
    daemon_lines(detail).find(|line| line.contains(&target))
}

fn speaks_for_the_daemon(detail: &str) -> bool {
    daemon_lines(detail).next().is_some()
}

fn daemon_lines(detail: &str) -> impl Iterator<Item = String> + '_ {
    detail
        .lines()
        .map(|line| line.trim().to_ascii_lowercase())
        .filter(|line| line.starts_with(DAEMON_ANSWER))
}

pub(super) fn is_absent(target: &str, detail: &str) -> bool {
    daemon_answer_about(target, detail).is_some_and(|answer| {
        answer.contains("no such object")
            || answer.contains("no such container")
            || answer.contains("no such image")
            || answer.contains("no such volume")
    })
}

pub const REMOVAL_IN_PROGRESS: &str = "is already in progress";

pub(super) fn removal_answer(target: &str, detail: &str) -> Option<Settled> {
    if is_absent(target, detail) {
        return Some(Settled::ProcessGone);
    }
    daemon_answer_about(target, detail)
        .is_some_and(|answer| answer.contains(REMOVAL_IN_PROGRESS))
        .then_some(Settled::RemovalInProgress)
}

pub(super) fn establishes(proposed: Settled, observed: Liveness) -> bool {
    !proposed.process_gone() || observed.is_terminated()
}

fn settle(
    target: &str,
    outcome: Result<String, RuntimeError>,
    propose: fn(&str, &str) -> Option<Settled>,
    observe: impl FnOnce(&str) -> Result<Liveness, RuntimeError>,
) -> Result<Settled, RuntimeError> {
    match outcome {
        Ok(_) => Ok(Settled::ProcessGone),
        Err(RuntimeError::Failed { operation, detail }) => match propose(target, &detail) {
            Some(proposed) if !proposed.process_gone() => Ok(proposed),
            Some(proposed) => {
                if establishes(proposed, observe(target)?) {
                    Ok(proposed)
                } else {
                    Err(RuntimeError::Failed { operation, detail })
                }
            }
            None => Err(RuntimeError::Failed { operation, detail }),
        },
        Err(error) => Err(error),
    }
}

pub(super) fn settle_remove(
    target: &str,
    outcome: Result<String, RuntimeError>,
    observe: impl FnOnce(&str) -> Result<Liveness, RuntimeError>,
) -> Result<Settled, RuntimeError> {
    settle(target, outcome, removal_answer, observe)
}

// The daemon owns container state and arbitrates concurrent reclaimers' stop/remove
// requests. The winner moves running -> stopped -> removing -> absent; a loser
// seeing stopped, removing or absent continues observe/remove/view/intent cleanup.
// Other failures remain errors so failed or cancelled reclamation can be retried
// from the retained intent. "Removing" is settled for stop, not proof of absence.
pub(super) fn stop_answer(target: &str, detail: &str) -> Option<Settled> {
    if daemon_answer_about(target, detail).is_some_and(|answer| answer.contains("is not running")) {
        return Some(Settled::ProcessGone);
    }
    removal_answer(target, detail)
}

pub(super) fn settle_stop(
    target: &str,
    outcome: Result<String, RuntimeError>,
    observe: impl FnOnce(&str) -> Result<Liveness, RuntimeError>,
) -> Result<Settled, RuntimeError> {
    settle(target, outcome, stop_answer, observe)
}
