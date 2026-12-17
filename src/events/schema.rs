#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::path::Path;

use super::SCHEMA_VERSION;
use super::records::{
    AttemptParking, AttemptTransition, Event, EventBody, FailureRecord, PreparedCommit, RunStarted,
};
use crate::error::UpstrokeError;
use crate::ir::Answer;
use crate::ladder::{FailureKind, FailureOrigin};

pub(super) fn ensure_supported_schema(
    started: &RunStarted,
    events: &[Event],
    path: &Path,
) -> Result<u32, UpstrokeError> {
    let mut effective = started.schema;
    for event in events {
        let EventBody::RunSchemaUpgraded { data } = &event.body else {
            continue;
        };
        if data.from != effective || data.to <= data.from {
            return Err(UpstrokeError::EventLog {
                path: path.to_path_buf(),
                message: format!(
                    "invalid schema transition {} -> {} while the log was at schema {}",
                    data.from, data.to, effective
                ),
            });
        }
        effective = data.to;
    }
    if effective > SCHEMA_VERSION {
        return Err(UpstrokeError::EventLog {
            path: path.to_path_buf(),
            message: format!(
                "written by a newer upstroke (event schema {}, this binary understands {}). \
                 Upgrade rather than interpret it — reading a log we only half understand would \
                 derive the wrong state silently.",
                effective, SCHEMA_VERSION
            ),
        });
    }
    let mut event_schema = started.schema;
    let mut pending_prepared: Option<(&str, &PreparedCommit)> = None;
    for event in events {
        if let EventBody::RunSchemaUpgraded { data } = &event.body {
            event_schema = data.to;
            continue;
        }
        if event_schema < 3 {
            continue;
        }
        if let Some((task, prepared)) = pending_prepared {
            match &event.body {
                EventBody::TaskCommitted {
                    task: committed_task,
                    data,
                } if committed_task.as_str() == task
                    && data.sha == prepared.commit_sha
                    && data.message == prepared.message =>
                {
                    pending_prepared = None;
                    continue;
                }
                _ => {
                    return Err(UpstrokeError::EventLog {
                        path: path.to_path_buf(),
                        message: format!(
                            "event schema 3 requires the successful settlement for `{task}` to \
                             be followed by task_committed for its exact prepared commit"
                        ),
                    });
                }
            }
        }
        match &event.body {
            EventBody::AttemptFinished {
                task,
                attempt,
                data,
                parking,
                transition,
                prepared_commit,
                ..
            } => {
                if let (None, Some(review)) = (
                    &data.failure,
                    data.reviews.iter().find(|review| !review.outcome.passed()),
                ) {
                    return Err(UpstrokeError::EventLog {
                        path: path.to_path_buf(),
                        message: crate::util::terminal::one_line(format!(
                            "event schema 3 attempt_finished for `{task}` has non-passing review \
                             `{}` without a failure record",
                            review.pass
                        )),
                    });
                }
                let failed = !data.is_successful();
                if data.attempt != *attempt {
                    return Err(UpstrokeError::EventLog {
                        path: path.to_path_buf(),
                        message: "event schema 3 attempt_finished envelope and record disagree on the attempt number".to_owned(),
                    });
                }
                let decided = parking.is_some() || transition.is_some();
                if failed != decided {
                    return Err(UpstrokeError::EventLog {
                        path: path.to_path_buf(),
                        message: "event schema 3 requires every failed attempt_finished to carry its ladder/parking decision, and forbids one on a successful attempt".to_owned(),
                    });
                }
                match (failed, prepared_commit.as_deref()) {
                    (true, Some(_)) => {
                        return Err(UpstrokeError::EventLog {
                            path: path.to_path_buf(),
                            message: "event schema 3 forbids a failed attempt_finished from carrying a prepared commit".to_owned(),
                        });
                    }
                    (false, None) => {
                        return Err(UpstrokeError::EventLog {
                            path: path.to_path_buf(),
                            message: "event schema 3 requires every successful attempt_finished to bind the exact prepared commit".to_owned(),
                        });
                    }
                    (false, Some(prepared)) if !valid_prepared_commit_shape(prepared) => {
                        return Err(UpstrokeError::EventLog {
                            path: path.to_path_buf(),
                            message: "event schema 3 successful attempt_finished carries an invalid prepared commit identity".to_owned(),
                        });
                    }
                    (false, Some(prepared)) => {
                        let Some(task_index) =
                            started.chains.iter().position(|chain| chain.task == *task)
                        else {
                            return Err(UpstrokeError::EventLog {
                                path: path.to_path_buf(),
                                message: format!(
                                    "event schema 3 successful settlement names unknown task `{task}`"
                                ),
                            });
                        };
                        let expected_pin = format!(
                            "refs/upstroke/prepared/{}/{task_index}-{}",
                            started.run_id, attempt
                        );
                        let expected_branch = format!("refs/heads/{}", started.branch);
                        let expected_prefix = format!("[upstroke] {task}: ");
                        if prepared.branch_ref != expected_branch
                            || prepared.pin_ref != expected_pin
                            || !prepared.message.starts_with(&expected_prefix)
                        {
                            return Err(UpstrokeError::EventLog {
                                path: path.to_path_buf(),
                                message: format!(
                                    "event schema 3 successful settlement for `{task}` carries a \
                                     branch, prepared ref, or message that is not deterministic for this run"
                                ),
                            });
                        }
                        pending_prepared = Some((task.as_str(), prepared));
                    }
                    _ => {}
                }
                if let Some(failure) = data.failure.as_ref() {
                    if !valid_attempt_decision(
                        task,
                        failure,
                        transition.as_deref(),
                        parking.as_deref(),
                    ) {
                        return Err(UpstrokeError::EventLog {
                            path: path.to_path_buf(),
                            message: "event schema 3 attempt_finished carries a ladder/parking decision inconsistent with its failure".to_owned(),
                        });
                    }
                }
            }
            EventBody::QuestionAnswered { data }
                if data.answer == Answer::Declined && data.decline_halts_run.is_none() =>
            {
                return Err(UpstrokeError::EventLog {
                    path: path.to_path_buf(),
                    message: "event schema 3 requires a declined question_answered to record its contemporaneous halt policy".to_owned(),
                });
            }
            EventBody::TaskCommitted { task, .. } => {
                return Err(UpstrokeError::EventLog {
                    path: path.to_path_buf(),
                    message: format!(
                        "event schema 3 task_committed for `{task}` has no immediately preceding \
                         successful settlement with an exact prepared commit"
                    ),
                });
            }
            _ => {}
        }
    }
    if started.schema >= 3 {
        if !started
            .normalized_plan_digest
            .as_deref()
            .is_some_and(valid_normalized_plan_digest)
        {
            return Err(UpstrokeError::EventLog {
                path: path.to_path_buf(),
                message: "event schema 3 requires run_started.normalized_plan_digest to bind the exact frozen plan bytes".to_owned(),
            });
        }
        let plan = started.reviews.as_ref().ok_or_else(|| UpstrokeError::EventLog {
            path: path.to_path_buf(),
            message: "event schema 3 requires run_started.reviews; refusing to re-derive a missing verification identity".to_owned(),
        })?;
        match plan.pass_timeout_secs {
            Some(seconds) if seconds > 0 => {}
            Some(_) => {
                return Err(UpstrokeError::EventLog {
                    path: path.to_path_buf(),
                    message: "event schema 3 requires run_started.reviews.pass_timeout_secs to be positive".to_owned(),
                });
            }
            None => {
                return Err(UpstrokeError::EventLog {
                    path: path.to_path_buf(),
                    message: "event schema 3 requires run_started.reviews.pass_timeout_secs to be present; refusing to inherit a binary default".to_owned(),
                });
            }
        }
        validate_review_identity(plan, started.chains.len(), path)?;
    } else if effective >= 3 {
        let mut schema = started.schema;
        let mut complete = false;
        for event in events {
            match &event.body {
                EventBody::RunSchemaUpgraded { data } => schema = data.to,
                EventBody::RunResumed { data } if schema >= 3 => {
                    if !data
                        .normalized_plan_digest
                        .as_deref()
                        .is_some_and(valid_normalized_plan_digest)
                    {
                        return Err(UpstrokeError::EventLog {
                            path: path.to_path_buf(),
                            message: "the first schema-3 run_resumed must record the exact normalized-plan byte digest".to_owned(),
                        });
                    }
                    let plan = data.reviews.as_ref().ok_or_else(|| UpstrokeError::EventLog {
                        path: path.to_path_buf(),
                        message: "the first schema-3 run_resumed must record the complete review identity".to_owned(),
                    })?;
                    match plan.pass_timeout_secs {
                        Some(seconds) if seconds > 0 => {}
                        _ => {
                            return Err(UpstrokeError::EventLog {
                                path: path.to_path_buf(),
                                message: "the first schema-3 run_resumed requires a positive recorded review timeout".to_owned(),
                            });
                        }
                    }
                    validate_review_identity(plan, started.chains.len(), path)?;
                    complete = true;
                }
                _ => {}
            }
            if complete {
                break;
            }
        }
    }
    Ok(effective)
}

fn valid_normalized_plan_digest(digest: &str) -> bool {
    digest
        .strip_prefix("sha256:")
        .is_some_and(|hex| hex.len() == 64 && hex.bytes().all(|byte| byte.is_ascii_hexdigit()))
}

fn valid_prepared_commit_shape(prepared: &PreparedCommit) -> bool {
    let valid_oid = |oid: &str| {
        matches!(oid.len(), 40 | 64) && oid.bytes().all(|byte| byte.is_ascii_hexdigit())
    };
    prepared.branch_ref.starts_with("refs/heads/")
        && !prepared.branch_ref.contains("..")
        && valid_oid(&prepared.parent_sha)
        && valid_oid(&prepared.tree_sha)
        && valid_oid(&prepared.commit_sha)
        && prepared.parent_sha.len() == prepared.tree_sha.len()
        && prepared.parent_sha.len() == prepared.commit_sha.len()
        && prepared.parent_sha != prepared.commit_sha
        && !prepared.message.trim().is_empty()
        && !prepared.message.contains('\r')
        && !prepared.message.contains('\n')
        && prepared.pin_ref.starts_with("refs/upstroke/prepared/")
        && !prepared.pin_ref.contains("..")
        && prepared
            .pin_ref
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'/' | b'-' | b'_'))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LegacyUnsettledFailure {
    pub task: String,
    pub attempt: u32,
    pub rung: u32,
    pub kind: LegacyUnsettledFailureKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LegacyUnsettledFailureKind {
    MissingDecision,
    MissingSpendParking,
}

pub(super) fn legacy_unsettled_failure(
    started_schema: u32,
    events: &[Event],
) -> Option<LegacyUnsettledFailure> {
    let mut schema = started_schema;
    let mut pending = Vec::<LegacyUnsettledFailure>::new();
    let mut latest_escalations = Vec::<LegacyUnsettledFailure>::new();
    let mut pending_spend_parks = Vec::<LegacyUnsettledFailure>::new();

    for event in events {
        match &event.body {
            EventBody::RunSchemaUpgraded { data } => schema = data.to,
            EventBody::AttemptFinished {
                task,
                attempt,
                rung,
                data,
                parking,
                transition,
                ..
            } if schema < 3
                && data.failure.is_some()
                && parking.is_none()
                && transition.is_none() =>
            {
                pending.push(LegacyUnsettledFailure {
                    task: task.clone(),
                    attempt: *attempt,
                    rung: *rung,
                    kind: LegacyUnsettledFailureKind::MissingDecision,
                });
            }
            EventBody::LadderRetry {
                task,
                attempt,
                rung,
                ..
            } => pending.retain(|failure| {
                failure.task != *task || failure.attempt != *attempt || failure.rung != *rung
            }),
            EventBody::LadderEscalated {
                task,
                attempt,
                rung,
                ..
            } => {
                pending.retain(|failure| {
                    failure.task != *task || failure.attempt != *attempt || failure.rung != *rung
                });
                latest_escalations.retain(|failure| failure.task != *task);
                latest_escalations.push(LegacyUnsettledFailure {
                    task: task.clone(),
                    attempt: *attempt,
                    rung: *rung,
                    kind: LegacyUnsettledFailureKind::MissingSpendParking,
                });
            }
            EventBody::QuestionRaised { task, data }
                if data.question.kind == crate::ir::QuestionKind::ApproveSpend =>
            {
                if let Some(escalation) = latest_escalations
                    .iter()
                    .rev()
                    .find(|failure| failure.task == *task)
                    .cloned()
                {
                    pending_spend_parks.retain(|failure| failure.task != *task);
                    pending_spend_parks.push(escalation);
                }
            }
            EventBody::TaskDeferred { task, .. } | EventBody::TaskFailed { task, .. } => {
                pending.retain(|failure| failure.task != *task);
                latest_escalations.retain(|failure| failure.task != *task);
            }
            EventBody::TaskParked { task, .. } => {
                pending.retain(|failure| failure.task != *task);
                latest_escalations.retain(|failure| failure.task != *task);
                pending_spend_parks.retain(|failure| failure.task != *task);
            }
            EventBody::AttemptStarted { task, .. } => {
                latest_escalations.retain(|failure| failure.task != *task);
            }
            _ => {}
        }
    }

    pending_spend_parks
        .into_iter()
        .next()
        .or_else(|| pending.into_iter().next())
}

pub(super) fn validate_review_identity(
    plan: &crate::review::ReviewPlan,
    task_count: usize,
    path: &Path,
) -> Result<(), UpstrokeError> {
    let enabled = plan.enabled.ok_or_else(|| UpstrokeError::EventLog {
        path: path.to_path_buf(),
        message: "event schema 3 requires reviews.enabled; refusing to infer whether verification was intentionally disabled".to_owned(),
    })?;
    if enabled != plan.primary.is_some() {
        return Err(UpstrokeError::EventLog {
            path: path.to_path_buf(),
            message: "event schema 3 reviews.enabled does not match the recorded primary reviewer"
                .to_owned(),
        });
    }
    let alternative_available =
        plan.alternative_available
            .ok_or_else(|| UpstrokeError::EventLog {
                path: path.to_path_buf(),
                message: "event schema 3 requires reviews.alternative_available; refusing to infer a missing reviewer binding".to_owned(),
            })?;
    if alternative_available != plan.alternative.is_some() {
        return Err(UpstrokeError::EventLog {
            path: path.to_path_buf(),
            message: "event schema 3 reviews.alternative_available does not match the recorded alternative reviewer".to_owned(),
        });
    }
    if enabled && plan.second_opinion.len() != task_count {
        return Err(UpstrokeError::EventLog {
            path: path.to_path_buf(),
            message: format!(
                "event schema 3 records {task_count} task chains but {} second-opinion slots; refusing a misaligned review identity",
                plan.second_opinion.len()
            ),
        });
    }
    if !enabled && (plan.alternative.is_some() || plan.second_opinion.iter().any(Option::is_some)) {
        return Err(UpstrokeError::EventLog {
            path: path.to_path_buf(),
            message: "event schema 3 disables review but still records review-pass bindings"
                .to_owned(),
        });
    }
    Ok(())
}

fn valid_attempt_decision(
    task: &str,
    failure: &FailureRecord,
    transition: Option<&AttemptTransition>,
    parking: Option<&AttemptParking>,
) -> bool {
    let associated = |parking: &AttemptParking| {
        parking.question.affected_tasks.len() == 1
            && parking.question.affected_tasks[0].as_str() == task
    };
    let outage = matches!(
        (failure.kind, failure.origin),
        (FailureKind::RateLimited | FailureKind::ReviewUnavailable, _)
            | (FailureKind::Timeout, FailureOrigin::Reviewer)
    );

    if failure.kind == FailureKind::NeedsHuman {
        return transition.is_none()
            && parking.is_some_and(|parking| {
                associated(parking)
                    && parking.question.kind == crate::ir::QuestionKind::Clarify
                    && parking.refund_attempt
            });
    }
    if matches!(
        failure.kind,
        FailureKind::ReviewInputTooLarge | FailureKind::ReviewInputOpaque
    ) {
        return failure.origin == FailureOrigin::Reviewer
            && transition.is_none()
            && parking.is_some_and(|parking| {
                associated(parking)
                    && parking.question.kind == crate::ir::QuestionKind::Unblock
                    && !parking.refund_attempt
            });
    }
    if outage {
        return matches!(
            (transition, parking),
            (Some(AttemptTransition::Defer(_)), None)
        ) || matches!((transition, parking), (None, Some(parking))
                if associated(parking)
                    && parking.question.kind == crate::ir::QuestionKind::Unblock
                    && parking.refund_attempt);
    }
    if matches!(
        failure.kind,
        FailureKind::Declined | FailureKind::Interrupted
    ) {
        return false;
    }

    match (transition, parking) {
        (Some(AttemptTransition::Retry(_)), None)
        | (Some(AttemptTransition::Escalate(_)), None) => true,
        (Some(AttemptTransition::Escalate(_)), Some(parking)) => {
            associated(parking)
                && parking.question.kind == crate::ir::QuestionKind::ApproveSpend
                && !parking.refund_attempt
        }
        (Some(AttemptTransition::Fail(data)), None) => data.kind == failure.kind,
        (None, Some(parking)) => {
            associated(parking)
                && parking.question.kind == crate::ir::QuestionKind::Unblock
                && !parking.refund_attempt
        }
        _ => false,
    }
}
