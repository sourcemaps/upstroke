use std::collections::{BTreeMap, BTreeSet};

use crate::error::UpstrokeError;
use crate::events::AttemptRecord;
use crate::interaction;
use crate::ir::Tier;
use crate::topology::events::{
    Answer4, AttemptSettlement, CandidateRef, GenerationId, SettlementTransition, TopologyEvent,
    TopologyEventBody,
};
use crate::topology::fold::TopologyFold;
use crate::topology::registry::TaskKey;
use crate::workspace_manager::WorkspaceManager;

use super::super::attempt::JudgeNames;
use super::super::seams::{TimeSource, TopologyHooks};
use super::super::select::Admitted;

/// The task a fresh dispatch would open a generation for. A continuation's generation is open
/// already, and it opened only once its spend was approved or needed no approval.
pub(super) fn fresh_dispatch(admitted: &Admitted) -> Option<TaskKey> {
    match admitted {
        Admitted::Dispatch {
            key,
            continuing: false,
            ..
        }
        | Admitted::RepairDispatch {
            key,
            continuing: false,
            ..
        } => Some(*key),
        _ => None,
    }
}

/// Whether `answer` chose a spend approval's approve option: option 0, the only answer
/// `answer_for` records as an approval. The fold gives a spend question's options no meaning
/// of its own, so a record answering it otherwise approves nothing here.
pub(super) fn approves(answer: &Answer4) -> bool {
    match answer {
        Answer4::Answered { option_index, .. } => *option_index == 0,
        Answer4::Declined { .. } => false,
    }
}

/// The rung a settlement escalated its task onto, when it escalated.
pub(super) fn escalated_onto(settlement: &AttemptSettlement) -> Option<u32> {
    match settlement {
        AttemptSettlement::Closed {
            transition: SettlementTransition::Escalated { rung },
            ..
        } => Some(*rung),
        AttemptSettlement::Closed { .. } | AttemptSettlement::Retained { .. } => None,
    }
}

pub(super) fn last_settled_record(
    events: &[TopologyEvent],
    key: TaskKey,
) -> Option<&AttemptRecord> {
    events.iter().rev().find_map(|event| match &event.body {
        TopologyEventBody::AttemptFinished { data } if data.key == key => Some(&*data.record),
        _ => None,
    })
}

pub(super) fn spent_resets(events: &[TopologyEvent]) -> BTreeSet<String> {
    let margin = interaction::RESET_WAIT_MARGIN.as_secs();
    let mut recorded: BTreeMap<&String, u64> = BTreeMap::new();
    let mut spent = BTreeSet::new();
    let mut signalled: Vec<&String> = Vec::new();
    for event in events {
        match &event.body {
            TopologyEventBody::PoolExhausted { data } => {
                spent.remove(&data.pool);
                match data.reset_at.as_deref().and_then(unix_seconds_of) {
                    Some(reset) => recorded.insert(&data.pool, reset),
                    None => recorded.remove(&data.pool),
                };
                signalled.push(&data.pool);
            }
            TopologyEventBody::AttemptFinished { data } => {
                if let Some(pool) = crate::capacity::limited_pool(&data.record) {
                    let refused_past = recorded
                        .get(pool)
                        .and_then(|reset| reset.checked_add(margin))
                        .zip(unix_seconds_of(&event.ts))
                        .is_some_and(|(spent_from, at)| at >= spent_from);
                    if refused_past && !signalled.contains(&pool) {
                        spent.insert(pool.clone());
                    }
                }
                signalled.clear();
            }
            _ => signalled.clear(),
        }
    }
    spent
}

pub(super) fn serving_pool<'a>(
    candidates: &'a [String],
    held: &BTreeMap<String, Option<String>>,
    now_unix: u64,
) -> Option<&'a String> {
    let reset_passed = |pool: &&String| {
        held.get(*pool)
            .and_then(Option::as_deref)
            .and_then(unix_seconds_of)
            .and_then(|reset| reset.checked_add(interaction::RESET_WAIT_MARGIN.as_secs()))
            .is_some_and(|serving_from| serving_from <= now_unix)
    };
    candidates
        .iter()
        .find(|pool| !held.contains_key(*pool))
        .or_else(|| candidates.iter().find(reset_passed))
        .or_else(|| candidates.first())
}

pub(super) fn unix_seconds(clock: &dyn TimeSource) -> u64 {
    unix_seconds_of(&clock.now_rfc3339()).unwrap_or_else(crate::util::unix_seconds_now)
}

pub(super) fn unix_seconds_of(reading: &str) -> Option<u64> {
    let [
        y0,
        y1,
        y2,
        y3,
        b'-',
        mo0,
        mo1,
        b'-',
        d0,
        d1,
        b'T',
        h0,
        h1,
        b':',
        mi0,
        mi1,
        b':',
        s0,
        s1,
        zone @ ..,
    ] = reading.as_bytes()
    else {
        return None;
    };
    let zone_reads = match zone {
        [b'Z'] => true,
        [b'.', fraction @ .., b'Z'] => {
            !fraction.is_empty() && fraction.iter().all(u8::is_ascii_digit)
        }
        _ => false,
    };
    let number = |digits: &[&u8]| {
        digits.iter().try_fold(0_u32, |value, digit| {
            Some(value * 10 + char::from(**digit).to_digit(10)?)
        })
    };
    let year = i64::from(number(&[y0, y1, y2, y3])?);
    let month = i64::from(number(&[mo0, mo1])?);
    let day = i64::from(number(&[d0, d1])?);
    let hour = u64::from(number(&[h0, h1])?);
    let minute = u64::from(number(&[mi0, mi1])?);
    let second = u64::from(number(&[s0, s1])?);
    let in_range = zone_reads
        && (1..=12).contains(&month)
        && (1..=31).contains(&day)
        && hour < 24
        && minute < 60
        && second < 60;
    if !in_range {
        return None;
    }
    let days = crate::util::days_from_civil(year, month, day);
    if crate::util::civil_from_days(days) != (year, month, day) {
        return None;
    }
    let days = u64::try_from(days).ok()?;
    days.checked_mul(86_400)?
        .checked_add(hour * 3_600 + minute * 60 + second)
}

pub(super) fn spend_approval_context(
    fold: &TopologyFold,
    events: &[TopologyEvent],
    key: TaskKey,
    spent: f64,
    threshold: f64,
) -> Result<String, UpstrokeError> {
    let entry = fold
        .registry()
        .and_then(|registry| registry.get(key))
        .ok_or_else(|| UpstrokeError::Refused {
            message: format!("task {} is not in this run's frozen registry", key.index()),
        })?;
    let task = fold.task(key).ok_or_else(|| UpstrokeError::Refused {
        message: format!("task {} is not in this run's fold", key.index()),
    })?;
    let rung = usize::try_from(task.rung).unwrap_or(usize::MAX);
    let onto = entry
        .ladder
        .rungs
        .get(rung)
        .map_or(Tier::Frontier, |onto| onto.tier);
    Ok(crate::engine::coordinator::spend_question_context(
        Some(crate::engine::coordinator::SpendSubject {
            display_id: entry.display_id.as_str(),
            title: &entry.spec.title,
            acceptance: &entry.spec.acceptance,
        }),
        onto,
        spent,
        threshold,
        spend_is_a_floor(fold, events),
    ))
}

pub(super) fn spend_is_a_floor(fold: &TopologyFold, events: &[TopologyEvent]) -> bool {
    crate::engine::RunReport::from_topology(fold, events, Vec::new()).total_is_floor()
}

pub(super) fn reclaim_snapshots_of(
    manager: &WorkspaceManager,
    hooks: &mut dyn TopologyHooks,
    names: JudgeNames,
) -> Result<(), UpstrokeError> {
    for slot in manager.intents_pausing(hooks.effects())? {
        let crate::workspace_manager::Slot::Snapshot { name } = &slot else {
            continue;
        };
        if names.owns(name) {
            manager.remove_worktree(hooks.effects(), &slot)?;
            manager.remove_intent(hooks.effects(), &slot)?;
        }
    }
    Ok(())
}

pub(super) fn rejected_source(
    events: &[TopologyEvent],
    key: TaskKey,
) -> Result<CandidateRef, UpstrokeError> {
    events
        .iter()
        .rev()
        .find_map(|event| match &event.body {
            TopologyEventBody::MergeRejected { data } if data.repair.key == key => {
                Some(data.candidate.clone())
            }
            _ => None,
        })
        .ok_or_else(|| UpstrokeError::Refused {
            message: format!(
                "task {} is a repair and no `merge_rejected` in this log registered it, so the \
                 candidate it is materialized from is not known; nothing is dispatched",
                key.index()
            ),
        })
}

pub(in crate::engine::topology) fn dispatched_source(
    events: &[TopologyEvent],
    key: TaskKey,
    generation: GenerationId,
) -> Result<CandidateRef, UpstrokeError> {
    events
        .iter()
        .rev()
        .find_map(|event| match &event.body {
            TopologyEventBody::TaskDispatched { data }
                if data.key == key && data.generation == generation =>
            {
                Some(data.source_candidate.clone())
            }
            _ => None,
        })
        .ok_or_else(|| UpstrokeError::Refused {
            message: format!(
                "task {} generation {} has no `task_dispatched` in this log, so there is no \
                 record of what it was materialized from; nothing is continued",
                key.index(),
                generation.0
            ),
        })?
        .ok_or_else(|| UpstrokeError::Refused {
            message: format!(
                "task {} generation {} is a repair whose `task_dispatched` names no source \
                 candidate; the log disagrees with the registry and nothing is continued",
                key.index(),
                generation.0
            ),
        })
}
