use std::collections::BTreeMap;

use crate::events::{ReviewRecord, RunOutcome};
use crate::topology::events::{
    CandidateRef, PreparedDisposition, RejectionDisposition, RunnerPolicy, TopologyEvent,
    TopologyEventBody, UnavailableCause, UnavailableOutcome, VerificationBasis,
};
use crate::topology::fold::TaskState;

use super::types::LedgerRow;

/// A row whose terminal carried its review passes and lists none spent nothing on
/// review: a fast merge and a conflict run no verification, and a prepared, rejected
/// or unavailable terminal records every pass its verification ran. Only a row still
/// open, or interrupted without a charged record, has spend no terminal carried.
pub(super) fn ran_no_review(row: &LedgerRow) -> bool {
    row.reviews == 0
        && !row.review_cost_incomplete
        && !matches!(
            row.terminal.as_str(),
            "open" | "merge_verification_interrupted"
        )
}

#[must_use]
pub fn outcome_label(outcome: &RunOutcome) -> String {
    match outcome {
        RunOutcome::Complete => "complete",
        RunOutcome::Parked => "parked",
        RunOutcome::Halted => "halted",
        RunOutcome::BudgetExceeded => "budget exceeded",
    }
    .to_owned()
}

pub(super) fn identity_text(identity: &crate::topology::events::MountSourceIdentity) -> String {
    use crate::topology::events::{MountSourceIdentity, MountSourceKind};
    let kind = |kind: &MountSourceKind| match kind {
        MountSourceKind::Directory => "directory",
        MountSourceKind::File => "file",
    };
    match identity {
        MountSourceIdentity::Unix {
            kind: object,
            device,
            inode,
        } => format!("{} device {device} inode {inode}", kind(object)),
        MountSourceIdentity::Windows {
            kind: object,
            volume_serial,
            file_id,
        } => format!(
            "{} volume {volume_serial:#018x} file {file_id}",
            kind(object)
        ),
    }
}

pub(super) fn runner_kind(runner: &RunnerPolicy) -> &'static str {
    match runner.kind {
        crate::topology::events::RunnerKind::Host => "host",
        crate::topology::events::RunnerKind::Container => "container",
    }
}

pub(super) fn runner_policy(runner: &RunnerPolicy) -> &'static str {
    match runner.policy {
        crate::topology::events::RunnerContract::HostV1 => "host-v1",
        crate::topology::events::RunnerContract::ContainerV1 => "container-v1",
    }
}

pub(super) fn state_name(state: TaskState) -> &'static str {
    match state {
        TaskState::Pending => "pending",
        TaskState::AwaitingMerge => "awaiting_merge",
        TaskState::AwaitingRepair => "awaiting_repair",
        TaskState::AwaitingInput => "awaiting_input",
        TaskState::Deferred => "deferred",
        TaskState::Merged => "merged",
        TaskState::Failed => "failed",
    }
}

fn review_cost(reviews: &[ReviewRecord]) -> (Option<f64>, bool) {
    let known: Vec<f64> = reviews
        .iter()
        .filter_map(|review| review.cost_usd)
        .collect();
    let incomplete = known.len() < reviews.len();
    if known.is_empty() {
        (None, incomplete)
    } else {
        (Some(known.iter().sum()), incomplete)
    }
}

fn row_for<'a>(
    rows: &'a mut BTreeMap<u32, LedgerRow>,
    sequence: u32,
    candidate: &CandidateRef,
) -> &'a mut LedgerRow {
    rows.entry(sequence).or_insert_with(|| LedgerRow {
        sequence,
        candidate: candidate.clone(),
        basis: "open".to_owned(),
        expected_head: None,
        proposed_sha: None,
        terminal: "open".to_owned(),
        detail: String::new(),
        verification: None,
        reviews: 0,
        review_cost_usd: None,
        review_cost_incomplete: false,
    })
}

fn charge(row: &mut LedgerRow, reviews: &[ReviewRecord]) {
    let (cost, incomplete) = review_cost(reviews);
    row.reviews = u32::try_from(reviews.len()).unwrap_or(u32::MAX);
    row.review_cost_usd = cost;
    row.review_cost_incomplete = incomplete;
}

#[must_use]
pub fn integration_ledger(events: &[TopologyEvent]) -> Vec<LedgerRow> {
    let mut rows: BTreeMap<u32, LedgerRow> = BTreeMap::new();
    let mut candidates: BTreeMap<u32, CandidateRef> = BTreeMap::new();
    for event in events {
        match &event.body {
            TopologyEventBody::MergeVerificationStarted { data } => {
                candidates.insert(data.sequence.0, data.candidate.clone());
                let row = row_for(&mut rows, data.sequence.0, &data.candidate);
                row.basis = match &data.basis {
                    VerificationBasis::StaleClean { .. } => "stale_clean".to_owned(),
                    VerificationBasis::AlreadyPresent => "already_present".to_owned(),
                };
                row.expected_head = Some(data.expected_head.0.clone());
                row.proposed_sha = Some(data.proposed_sha.0.clone());
            }
            TopologyEventBody::MergePrepared { data } => {
                let candidate = CandidateRef {
                    key: data.key,
                    generation: data.generation,
                    commit_sha: data.candidate_sha.clone(),
                    candidate_ref: data.candidate_ref.clone(),
                };
                candidates.insert(data.sequence.0, candidate.clone());
                let row = row_for(&mut rows, data.sequence.0, &candidate);
                row.basis = match data.disposition {
                    PreparedDisposition::Fast => "fast".to_owned(),
                    PreparedDisposition::StaleClean => "stale_clean".to_owned(),
                    PreparedDisposition::AlreadyPresent => "already_present".to_owned(),
                };
                row.expected_head = Some(data.expected_head.0.clone());
                row.proposed_sha = Some(data.proposed_sha.0.clone());
                row.terminal = "merge_prepared".to_owned();
                row.detail = format!(
                    "authorized; satisfies {}",
                    data.satisfies
                        .iter()
                        .map(|key| format!("k{}", key.0))
                        .collect::<Vec<_>>()
                        .join(",")
                );
                if let Some(verification) = &data.verification {
                    charge(row, &verification.reviews);
                    row.verification = Some(verification.clone());
                }
            }
            TopologyEventBody::TaskMerged { data } => {
                if let Some(candidate) = candidates.get(&data.sequence.0).cloned() {
                    let row = row_for(&mut rows, data.sequence.0, &candidate);
                    row.terminal = "task_merged".to_owned();
                    row.detail = format!("merged as {}", data.merged_sha.0);
                }
            }
            TopologyEventBody::MergeRejected { data } => {
                candidates.insert(data.sequence.0, data.candidate.clone());
                let row = row_for(&mut rows, data.sequence.0, &data.candidate);
                row.terminal = "merge_rejected".to_owned();
                match &data.disposition {
                    RejectionDisposition::Conflict { .. } => {
                        row.basis = "conflict".to_owned();
                        row.detail = format!(
                            "conflict at {}; repair k{}",
                            data.rejecting_head.0, data.repair.key.0
                        );
                    }
                    RejectionDisposition::CodeRejected { verification } => {
                        row.detail = format!(
                            "code rejected: {}; repair k{}",
                            verification.detail, data.repair.key.0
                        );
                        charge(row, &verification.reviews);
                        row.verification = Some(verification.clone());
                    }
                }
            }
            TopologyEventBody::MergeVerificationUnavailable { data } => {
                if let Some(candidate) = candidates.get(&data.sequence.0).cloned() {
                    let row = row_for(&mut rows, data.sequence.0, &candidate);
                    row.terminal = "merge_verification_unavailable".to_owned();
                    let cause = match &data.cause {
                        UnavailableCause::HumanRequired { verdict } => {
                            format!("human required: {verdict}")
                        }
                        UnavailableCause::Infrastructure { kind } => {
                            format!("infrastructure: {kind:?}")
                        }
                    };
                    row.detail = match &data.outcome {
                        UnavailableOutcome::Deferred { defers } => {
                            format!("deferred ({defers} deferral(s)); {cause}")
                        }
                        UnavailableOutcome::Parked { question } => {
                            format!("parked on question {}; {cause}", question.id.0)
                        }
                    };
                    charge(row, &data.reviews);
                }
            }
            TopologyEventBody::MergeVerificationInterrupted { data } => {
                if let Some(candidate) = candidates.get(&data.sequence.0).cloned() {
                    let row = row_for(&mut rows, data.sequence.0, &candidate);
                    row.terminal = "merge_verification_interrupted".to_owned();
                    row.detail = data.detail.clone();
                }
            }
            TopologyEventBody::MergeVerificationCharged { data } => {
                if let Some(candidate) = candidates.get(&data.sequence.0).cloned() {
                    let row = row_for(&mut rows, data.sequence.0, &candidate);
                    let (cost, _) = review_cost(&data.reviews);
                    row.reviews = row
                        .reviews
                        .saturating_add(u32::try_from(data.reviews.len()).unwrap_or(u32::MAX));
                    row.review_cost_usd = match (row.review_cost_usd, cost) {
                        (Some(seen), Some(added)) => Some(seen + added),
                        (seen, added) => seen.or(added),
                    };
                    row.review_cost_incomplete = true;
                }
            }
            _ => {}
        }
    }
    rows.into_values().collect()
}
