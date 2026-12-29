use crate::error::UpstrokeError;
use crate::ladder::{AttemptFailure, FailureKind};
use crate::topology::effects::RefSite;
use crate::topology::events::{
    CommitSha, FrozenQuestion, GitRef, InfrastructureKind, MergePrepared, MergeVerificationStarted,
    MergeVerificationUnavailable, PreparedDisposition, RejectionDisposition, SequenceId,
    TopologyEventBody, UnavailableCause, UnavailableOutcome, VerificationBasis, VerificationRecord,
    VerificationSource, VerificationVerdict,
};
use crate::topology::paths::PathSet;
use crate::topology::registry::TaskKey;
use crate::workspace_manager::{ProposalState, Slot, WorkspaceManager};

use super::super::attempt::Judgement;
use super::super::repair;
use super::types::{IntegrationRequest, Verified, VerifyRequest, refused};
use super::{
    Authorized, IntegrationJournal, Published, Verification, candidate_defers, candidate_region,
    prepared_pin_ref, prune_pin, publish, staging_slot,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Terminal {
    Merged(Published),
    Rejected {
        sequence: SequenceId,
        key: TaskKey,
    },
    Unavailable {
        sequence: SequenceId,
        key: TaskKey,
        parked: bool,
    },
}

enum Picked {
    Clean { proposal: CommitSha },
    Conflict { paths: PathSet },
    Empty,
    Unclassified { detail: String },
}

pub(super) fn integrate_stale<J: IntegrationJournal + Verification>(
    journal: &mut J,
    manager: &WorkspaceManager,
    request: &IntegrationRequest,
    head: CommitSha,
) -> Result<Terminal, UpstrokeError> {
    let candidate = &request.candidate;
    let staging = staging_slot(request.sequence);

    manager.write_intent(journal.hooks().effects(), &staging)?;
    manager.add_worktree(journal.hooks().effects(), &staging, head.as_str())?;

    let picked = manager.proposal_cherry_pick(
        journal.hooks().effects(),
        &staging,
        candidate.commit_sha.as_str(),
    );
    let classified = match &picked {
        Ok(proposal) => Picked::Clean {
            proposal: CommitSha(proposal.clone()),
        },
        Err(_) => match manager.proposal_state_pausing(
            journal.hooks().effects(),
            &staging,
            head.as_str(),
            candidate.commit_sha.as_str(),
        )? {
            ProposalState::Conflict { paths } => Picked::Conflict { paths },
            ProposalState::Empty => Picked::Empty,
            ProposalState::Unclassified { detail } => Picked::Unclassified { detail },
        },
    };

    match classified {
        Picked::Clean { proposal } => {
            let run_id = run_id_of(journal)?;
            let pin = prepared_pin_ref(&run_id, request.sequence);
            manager.create_ref_zero_old(
                journal.hooks().effects(),
                RefSite::PinPrepared,
                pin.as_str(),
                proposal.as_str(),
            )?;
            start_and_verify(
                journal,
                manager,
                request,
                &staging,
                &head,
                &proposal,
                Some(pin.clone()),
                VerificationBasis::StaleClean { prepared_ref: pin },
                PreparedDisposition::StaleClean,
            )
        }
        Picked::Empty => start_and_verify(
            journal,
            manager,
            request,
            &staging,
            &head,
            &head.clone(),
            None,
            VerificationBasis::AlreadyPresent,
            PreparedDisposition::AlreadyPresent,
        ),
        Picked::Conflict { paths } => {
            let rejected = repair::merge_rejected(
                journal.fold(),
                journal.ids(),
                candidate,
                head.clone(),
                request.sequence,
                RejectionDisposition::Conflict {
                    paths: paths.clone(),
                },
                paths,
            )?;
            let sequence = rejected.sequence;
            let key = candidate.key;
            journal.emit(TopologyEventBody::MergeRejected {
                data: Box::new(rejected),
            })?;
            journal.converted(key)?;
            reclaim_staging(journal, manager, &staging, None)?;
            Ok(Terminal::Rejected { sequence, key })
        }
        Picked::Unclassified { detail } => {
            reclaim_staging(journal, manager, &staging, None)?;
            Err(picked.err().unwrap_or_else(|| {
                refused(&format!(
                    "the proposal cherry-pick of candidate {} left an unclassifiable staging \
                     state: {detail}",
                    candidate.commit_sha
                ))
            }))
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn start_and_verify<J: IntegrationJournal + Verification>(
    journal: &mut J,
    manager: &WorkspaceManager,
    request: &IntegrationRequest,
    staging: &Slot,
    head: &CommitSha,
    proposed: &CommitSha,
    pin: Option<GitRef>,
    basis: VerificationBasis,
    disposition: PreparedDisposition,
) -> Result<Terminal, UpstrokeError> {
    let candidate = &request.candidate;
    journal.emit(TopologyEventBody::MergeVerificationStarted {
        data: MergeVerificationStarted {
            sequence: request.sequence,
            candidate: candidate.clone(),
            basis,
            expected_head: head.clone(),
            proposed_sha: proposed.clone(),
        },
    })?;
    journal.converted(candidate.key)?;

    let already_present = disposition == PreparedDisposition::AlreadyPresent;
    let judgement = match journal.verify(&VerifyRequest {
        candidate,
        sequence: request.sequence,
        staging,
        head,
        proposed,
        already_present,
    })? {
        Verified::Judged(judgement) => judgement,
        Verified::Unavailable {
            kind,
            detail,
            reviews,
        } => {
            return unavailable(
                journal,
                manager,
                request,
                staging,
                pin,
                proposed,
                UnavailableCause::Infrastructure { kind },
                Some(detail),
                reviews,
            );
        }
    };

    if let Some(verdict) = judgement.timed_out_gate() {
        let detail = format!(
            "gate `{}` timed out and produced no verdict; a timeout is not a repair \
             (decisions.repairs.not_repairs)",
            verdict.invocation
        );
        return unavailable(
            journal,
            manager,
            request,
            staging,
            pin,
            proposed,
            UnavailableCause::Infrastructure {
                kind: InfrastructureKind::Other {
                    detail: detail.clone(),
                },
            },
            Some(detail),
            judgement.reviews.clone(),
        );
    }

    match judgement.failure.clone() {
        None => {
            let record = passing_record(&judgement);
            let authorized =
                prepare_verified(journal, request, head, proposed, pin, disposition, record)?;
            reclaim_snapshots(journal, manager)?;
            Ok(Terminal::Merged(publish(journal, manager, authorized)?))
        }
        Some(failure) if failure.is_outage() => unavailable(
            journal,
            manager,
            request,
            staging,
            pin,
            proposed,
            infrastructure(&failure),
            Some(failure.reason.clone()),
            judgement.reviews.clone(),
        ),
        Some(failure) if needs_human(&failure) => unavailable(
            journal,
            manager,
            request,
            staging,
            pin,
            proposed,
            UnavailableCause::HumanRequired {
                verdict: failure.reason.clone(),
            },
            None,
            judgement.reviews.clone(),
        ),
        Some(failure) => {
            let record = code_record(&judgement, &failure);
            let rejected = repair::merge_rejected(
                journal.fold(),
                journal.ids(),
                candidate,
                head.clone(),
                request.sequence,
                RejectionDisposition::CodeRejected {
                    verification: record,
                },
                candidate_region(journal.fold(), candidate),
            )?;
            let sequence = rejected.sequence;
            let key = candidate.key;
            journal.emit(TopologyEventBody::MergeRejected {
                data: Box::new(rejected),
            })?;
            reclaim_staging(
                journal,
                manager,
                staging,
                pin.as_ref().map(|pin| (pin, proposed)),
            )?;
            Ok(Terminal::Rejected { sequence, key })
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn prepare_verified(
    journal: &mut dyn IntegrationJournal,
    request: &IntegrationRequest,
    head: &CommitSha,
    proposed: &CommitSha,
    pin: Option<GitRef>,
    disposition: PreparedDisposition,
    record: VerificationRecord,
) -> Result<Authorized, UpstrokeError> {
    let candidate = &request.candidate;
    journal.emit(TopologyEventBody::MergePrepared {
        data: Box::new(MergePrepared {
            sequence: request.sequence,
            disposition,
            expected_head: head.clone(),
            proposed_sha: proposed.clone(),
            key: candidate.key,
            generation: candidate.generation,
            candidate_sha: candidate.commit_sha.clone(),
            candidate_ref: candidate.candidate_ref.clone(),
            prepared_ref: pin.clone(),
            verification_source: VerificationSource::Verification {
                sequence: request.sequence,
            },
            verification: Some(record),
            satisfies: request.satisfies.clone(),
        }),
    })?;
    Ok(Authorized {
        sequence: request.sequence,
        key: candidate.key,
        expected_head: head.clone(),
        proposed_sha: proposed.clone(),
        satisfies: request.satisfies.clone(),
        lease_release: request.lease_release.clone(),
        integration_ref: request.integration_ref.clone(),
        pin,
        staging: Some(staging_slot(request.sequence)),
    })
}

#[allow(clippy::too_many_arguments)]
fn unavailable<J: IntegrationJournal + Verification>(
    journal: &mut J,
    manager: &WorkspaceManager,
    request: &IntegrationRequest,
    staging: &Slot,
    pin: Option<GitRef>,
    proposed: &CommitSha,
    cause: UnavailableCause,
    detail: Option<String>,
    reviews: Vec<crate::events::ReviewRecord>,
) -> Result<Terminal, UpstrokeError> {
    let candidate = &request.candidate;
    let taken = candidate_defers(journal.fold(), candidate);
    let max = journal
        .fold()
        .started()
        .ok_or_else(|| refused("the run has not started"))?
        .limits
        .max_defers;
    let is_outage = matches!(cause, UnavailableCause::Infrastructure { .. });
    let outcome = if is_outage && taken.saturating_add(1) < max {
        UnavailableOutcome::Deferred {
            defers: taken.saturating_add(1),
        }
    } else {
        UnavailableOutcome::Parked {
            question: park_question(journal, candidate.key, &cause, detail.as_deref()),
        }
    };
    let parked = matches!(outcome, UnavailableOutcome::Parked { .. });
    journal.emit(TopologyEventBody::MergeVerificationUnavailable {
        data: MergeVerificationUnavailable {
            sequence: request.sequence,
            cause,
            outcome,
            reviews,
        },
    })?;
    reclaim_staging(
        journal,
        manager,
        staging,
        pin.as_ref().map(|pin| (pin, proposed)),
    )?;
    Ok(Terminal::Unavailable {
        sequence: request.sequence,
        key: candidate.key,
        parked,
    })
}

fn park_question<J: Verification>(
    journal: &J,
    key: TaskKey,
    cause: &UnavailableCause,
    detail: Option<&str>,
) -> FrozenQuestion {
    let (kind, context) = match cause {
        UnavailableCause::HumanRequired { verdict } => (
            crate::ir::QuestionKind::Clarify,
            format!("integration verification needs a person: {verdict}"),
        ),
        UnavailableCause::Infrastructure { kind } => (
            crate::ir::QuestionKind::Unblock,
            format!(
                "integration verification kept failing on infrastructure ({kind:?}{}) and has \
                 exhausted its deferrals; retry it or decline the task",
                detail
                    .map(|detail| format!(": {detail}"))
                    .unwrap_or_default()
            ),
        ),
    };
    FrozenQuestion {
        id: journal.ids().question_id(),
        key,
        kind,
        context,
        options: crate::engine::coordinator::topology_question_options(kind),
    }
}

fn infrastructure(failure: &AttemptFailure) -> UnavailableCause {
    if failure.never_started {
        return UnavailableCause::Infrastructure {
            kind: InfrastructureKind::RunnerSpawnFailure,
        };
    }
    let kind = match failure.kind {
        FailureKind::RateLimited => InfrastructureKind::RateLimited,
        FailureKind::ReviewUnavailable => InfrastructureKind::ReviewUnavailable,
        FailureKind::Timeout => InfrastructureKind::ReviewerTimeout,
        _ => InfrastructureKind::Other {
            detail: failure.reason.clone(),
        },
    };
    UnavailableCause::Infrastructure { kind }
}

fn needs_human(failure: &AttemptFailure) -> bool {
    matches!(
        failure.kind,
        FailureKind::NeedsHuman | FailureKind::ReviewInputTooLarge | FailureKind::ReviewInputOpaque
    )
}

fn passing_record(judgement: &Judgement) -> VerificationRecord {
    VerificationRecord {
        verdict: VerificationVerdict::Passed,
        gates_passed: true,
        reviews: judgement.reviews.clone(),
        detail: "the integration verification passed".to_owned(),
    }
}

pub(in crate::engine::topology) fn code_record(
    judgement: &Judgement,
    failure: &AttemptFailure,
) -> VerificationRecord {
    let gates_passed = !matches!(failure.kind, FailureKind::GateFailed);
    repair::code_rejection_record(
        gates_passed,
        judgement.reviews.clone(),
        rejection_detail(failure),
    )
}

fn rejection_detail(failure: &AttemptFailure) -> String {
    let Some(feedback) = failure
        .feedback
        .as_deref()
        .map(str::trim)
        .filter(|feedback| !feedback.is_empty())
    else {
        return failure.reason.clone();
    };
    format!(
        "{}\n\n{}",
        failure.reason,
        crate::util::tail(feedback, crate::gates::FEEDBACK_TAIL_BYTES)
    )
}

fn run_id_of<J: IntegrationJournal>(journal: &J) -> Result<String, UpstrokeError> {
    Ok(journal
        .fold()
        .started()
        .ok_or_else(|| refused("the run has not started"))?
        .run_id
        .clone())
}

fn reclaim_snapshots(
    journal: &mut dyn IntegrationJournal,
    manager: &WorkspaceManager,
) -> Result<(), UpstrokeError> {
    for slot in manager.intents_pausing(journal.hooks().effects())? {
        if matches!(slot, Slot::Snapshot { .. }) {
            manager.remove_worktree(journal.hooks().effects(), &slot)?;
            manager.remove_intent(journal.hooks().effects(), &slot)?;
        }
    }
    Ok(())
}

fn reclaim_staging(
    journal: &mut dyn IntegrationJournal,
    manager: &WorkspaceManager,
    staging: &Slot,
    pinned: Option<(&GitRef, &CommitSha)>,
) -> Result<(), UpstrokeError> {
    reclaim_snapshots(journal, manager)?;
    manager.remove_worktree(journal.hooks().effects(), staging)?;
    manager.remove_intent(journal.hooks().effects(), staging)?;
    if let Some((pin, proposed)) = pinned {
        prune_pin(journal.hooks(), manager, pin, proposed)?;
    }
    Ok(())
}
