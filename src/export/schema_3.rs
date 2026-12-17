#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::collections::BTreeMap;
use std::path::Path;

use crate::error::UpstrokeError;
use crate::events::{self, AttemptRecord, Event, EventBody};
use crate::ir::{Plan, Task};
use crate::ladder::{FailureKind, FailureOrigin};

use super::format::{
    duration_ms, effort, export_usage, failure_kind, failure_origin, failure_projection, invalid,
    key_text, selection_origin, task_kind, tier, validate_cost,
};
use super::{AttemptKey, Chain, EXPORT_SCHEMA_VERSION, Review, Row, TaskFeatures, review_outcome};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum SettlementKind {
    Finished,
    Interrupted,
}

pub(super) struct Settlement<'a> {
    pub(super) index: usize,
    pub(super) kind: SettlementKind,
    pub(super) ts: &'a str,
    pub(super) profile: &'a str,
    pub(super) record: &'a AttemptRecord,
    pub(super) parking: Option<&'a events::AttemptParking>,
    pub(super) transition: Option<&'a events::AttemptTransition>,
}

pub(super) struct RunContext<'a> {
    pub(super) events_path: &'a Path,
    pub(super) run_id: &'a str,
    pub(super) upstroke_version: &'a str,
    pub(super) started_at: &'a str,
}

pub(super) fn unique_tasks<'a>(
    plan: &'a Plan,
    path: &Path,
) -> Result<BTreeMap<String, &'a Task>, UpstrokeError> {
    let mut out = BTreeMap::new();
    for task in &plan.tasks {
        if out.insert(task.id.to_string(), task).is_some() {
            return invalid(path, format!("duplicate task `{}` in frozen plan", task.id));
        }
    }
    Ok(out)
}

pub(super) fn unique_chains<'a>(
    chains: &'a [events::ChainSummary],
    tasks: &BTreeMap<String, &'_ Task>,
    path: &Path,
) -> Result<BTreeMap<String, &'a events::ChainSummary>, UpstrokeError> {
    let mut out = BTreeMap::new();
    for chain in chains {
        if !tasks.contains_key(&chain.task) {
            return invalid(
                path,
                format!(
                    "run-start chain task `{}` is absent from the frozen plan",
                    chain.task
                ),
            );
        }
        if chain.tiers.is_empty() {
            return invalid(
                path,
                format!("recorded chain for task `{}` has no tiers", chain.task),
            );
        }
        if chain.attempts_per == 0 {
            return invalid(
                path,
                format!(
                    "recorded chain for task `{}` has attempts_per 0",
                    chain.task
                ),
            );
        }
        if out.insert(chain.task.clone(), chain).is_some() {
            return invalid(
                path,
                format!("duplicate recorded chain for task `{}`", chain.task),
            );
        }
    }
    for task in tasks.keys() {
        if !out.contains_key(task) {
            return invalid(
                path,
                format!("frozen-plan task `{task}` has no run-start chain"),
            );
        }
    }
    Ok(out)
}

pub(super) fn settlements<'a>(
    log: &'a [Event],
    path: &Path,
) -> Result<BTreeMap<AttemptKey, Settlement<'a>>, UpstrokeError> {
    let mut out = BTreeMap::new();
    for (index, event) in log.iter().enumerate() {
        let (kind, task, attempt, rung, profile, record, parking, transition) = match &event.body {
            EventBody::AttemptFinished {
                task,
                attempt,
                rung,
                profile,
                data,
                parking,
                transition,
                ..
            } => (
                SettlementKind::Finished,
                task,
                attempt,
                rung,
                profile,
                &**data,
                parking.as_deref(),
                transition.as_deref(),
            ),
            EventBody::AttemptInterrupted {
                task,
                attempt,
                rung,
                profile,
                data,
            } => (
                SettlementKind::Interrupted,
                task,
                attempt,
                rung,
                profile,
                &**data,
                None,
                None,
            ),
            _ => continue,
        };
        let key = (task.clone(), *attempt, *rung);
        if out
            .insert(
                key.clone(),
                Settlement {
                    index,
                    kind,
                    ts: &event.ts,
                    profile,
                    record,
                    parking,
                    transition,
                },
            )
            .is_some()
        {
            return invalid(path, format!("duplicate settlement for {}", key_text(&key)));
        }
    }
    Ok(out)
}

pub(super) fn build_row(
    context: &RunContext<'_>,
    start_event: &Event,
    task: &Task,
    chain: &events::ChainSummary,
    settlement: Option<&Settlement<'_>>,
) -> Result<Row, UpstrokeError> {
    let EventBody::AttemptStarted {
        attempt,
        rung,
        data,
        ..
    } = &start_event.body
    else {
        unreachable!()
    };
    let failure = settlement.and_then(|done| done.record.failure.as_ref());
    let kind = failure
        .map(|f| f.kind)
        .or_else(|| settlement.is_none().then_some(FailureKind::Interrupted));
    let origin = failure
        .map(|f| f.origin)
        .or_else(|| settlement.is_none().then_some(FailureOrigin::Worker));
    let (category, evidence) = kind.map(failure_projection).unzip();
    let interrupted = settlement
        .map(|done| done.kind == SettlementKind::Interrupted)
        .unwrap_or(true);
    let record = settlement.map(|done| done.record);
    let identity = format!(
        "run `{}`, {}",
        context.run_id,
        key_text(&(task.id.to_string(), *attempt, *rung))
    );
    let duration_ms = record
        .map(|record| duration_ms(context.events_path, &identity, record.duration))
        .transpose()?;
    validate_cost(
        context.events_path,
        &format!("{identity}, worker"),
        record.and_then(|record| record.cost_usd),
    )?;
    if let Some(record) = record {
        for (index, review) in record.reviews.iter().enumerate() {
            validate_cost(
                context.events_path,
                &format!("{identity}, review pass {index}"),
                review.cost_usd,
            )?;
        }
    }
    Ok(Row {
        schema_version: EXPORT_SCHEMA_VERSION,
        run_id: context.run_id.to_owned(),
        upstroke_version: context.upstroke_version.to_owned(),
        run_started_at: context.started_at.to_owned(),
        attempt_started_at: start_event.ts.clone(),
        attempt_finished_at: settlement.map(|done| done.ts.to_owned()),
        task_id: task.id.to_string(),
        task_title: task.title.clone(),
        attempt: *attempt,
        rung: *rung,
        task_features: TaskFeatures {
            kind: task_kind(task.kind).to_owned(),
            suggested_tier: task.suggested_tier.map(|value| tier(value).to_owned()),
            minimum_tier: task.min_tier.map(|value| tier(value).to_owned()),
            dependency_count: task.depends_on.len(),
            acceptance_count: task.acceptance.len(),
            path_hints: task.path_hints.clone(),
            artifact_input_count: task.artifacts_in.len(),
            artifact_output_count: task.artifacts_out.len(),
        },
        chain: Chain {
            tiers: chain
                .tiers
                .iter()
                .map(|value| tier(*value).to_owned())
                .collect(),
            attempts_per: chain.attempts_per,
        },
        selected_tier: data.tier.clone(),
        selection_origin: selection_origin(data.selection_origin),
        adapter_id: data.adapter.clone().unwrap_or_else(|| data.agent.clone()),
        adapter_cli_version: data.preflight_cli_version.clone(),
        model: data.model.clone(),
        effort: data.effort.map(effort),
        pool: data.pool.clone(),
        session_resumed: data.resume_session.is_some(),
        duration_ms,
        cost_usd: record.and_then(|r| r.cost_usd),
        usage: record
            .and_then(|record| record.usage.as_ref())
            .map(export_usage),
        outcome: if interrupted {
            "interrupted"
        } else if kind.is_some() {
            "failed"
        } else {
            "passed"
        },
        failure_kind: kind.map(failure_kind),
        failure_origin: origin.map(failure_origin),
        failure_category: category,
        work_evidence: evidence,
        failure_reason: failure.map(|f| f.reason.clone()),
        reviews: record
            .map(|r| r.reviews.iter().map(review).collect())
            .unwrap_or_default(),
    })
}

pub(super) fn review(value: &events::ReviewRecord) -> Review {
    Review {
        pass: value.pass.clone(),
        adapter_id: value.adapter.clone().unwrap_or_else(|| value.agent.clone()),
        adapter_cli_version: value.preflight_cli_version.clone(),
        model: value.model.clone(),
        effort: value.effort.map(effort),
        pool: value.pool.clone(),
        cost_usd: value.cost_usd,
        outcome: review_outcome(value.outcome),
    }
}
