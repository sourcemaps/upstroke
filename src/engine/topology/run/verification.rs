use crate::error::{ProcessFate, UpstrokeError};
use crate::review;
use crate::topology::events::{
    CandidateRef, CommitSha, InfrastructureKind, SequenceId, TopologyEventBody,
};
use crate::topology::fold::TopologyFold;
use crate::topology::registry::TaskKey;

use super::super::attempt::{
    InputsRequest, JudgeError, JudgeIdentities, JudgeNames, Judgement, ReviewAccount,
    SnapshotDisposal, SnapshotOf, Subject, VerificationRequest, Work,
};
use super::super::identity::SequenceIdentities;
use super::super::integrate::{IntegrationJournal, Verification, Verified, VerifyRequest};
use super::super::preflight::Carried;
use super::super::seams::TopologyHooks;
use super::super::select::{Spend, Standing};
use super::emitter::IntegrationCx;
use super::operator::Driver;

pub(in crate::engine::topology) struct DrivenJournal<'d, D: ?Sized>(pub &'d mut D);

impl<D: Driver + ?Sized> IntegrationJournal for DrivenJournal<'_, D> {
    fn emit(&mut self, body: TopologyEventBody) -> Result<(), UpstrokeError> {
        let (run, seams, hooks) = self.0.parts();
        run.emit(body, seams, hooks)
    }

    fn fold(&self) -> &TopologyFold {
        self.0.driven().fold()
    }

    fn hooks(&mut self) -> &mut dyn TopologyHooks {
        self.0.registry()
    }

    fn converted(&mut self, key: TaskKey) -> Result<(), UpstrokeError> {
        self.0.parts().0.convert_integration(key)
    }
}

impl<D: Driver + ?Sized> Verification for DrivenJournal<'_, D> {
    fn verify(&mut self, request: &VerifyRequest<'_>) -> Result<Verified, UpstrokeError> {
        self.0.verify(request)
    }

    fn ids(&self) -> &dyn super::super::seams::IdSource {
        self.0.seams().ids
    }
}

fn implementer_binding(
    fold: &TopologyFold,
    key: TaskKey,
) -> Result<crate::review::PassBinding, UpstrokeError> {
    let rung = fold
        .task(key)
        .ok_or_else(|| UpstrokeError::Refused {
            message: format!("task {key} is not in this run's fold"),
        })?
        .rung;
    let binding = fold
        .rung_binding(key, rung)
        .ok_or_else(|| UpstrokeError::Refused {
            message: format!(
                "task {key}'s candidate was produced at rung {rung} and neither a validated \
                 one-off binding nor a frozen rung binds it, so there is no implementer to \
                 select its reviewers against"
            ),
        })?;
    Ok(crate::review::PassBinding::new(
        &binding.agent,
        &binding.model,
    ))
}

impl Verification for IntegrationCx<'_, '_> {
    fn verify(&mut self, request: &VerifyRequest<'_>) -> Result<Verified, UpstrokeError> {
        let decisions = self.brief.decisions(request.candidate.key);
        let job = VerificationJob::of(self.emitter.state.fold, request, decisions)?;
        let mut charged = Vec::new();
        let outcome = {
            let ledger = std::sync::Mutex::new(&mut *self.invocations);
            let carried = Carried::default();
            let standing = Standing::of(
                self.emitter.state.fold,
                &SequenceIdentities::new(request.sequence).gate(0, 0),
            );
            let mut work = Work {
                manager: self.seams.manager,
                hooks: &mut *self.hooks,
                runner: self.seams.runner,
                standing,
                registrar: &ledger,
                carried: &carried,
                adapters: self.seams.adapters,
                paths: self.seams.paths,
                plans: self.seams.plans,
                reviews: self.seams.reviews,
                input_policy: self.seams.input_policy,
            };
            let mut account = SpendAccount {
                spend: Some(&mut *self.spend),
                key: request.candidate.key,
                charged: &mut charged,
            };
            verification_body(&mut work, &job, &mut account)
        };
        self.charged.clone_from(&charged);
        verified(outcome, charged, request.sequence)
    }

    fn ids(&self) -> &dyn super::super::seams::IdSource {
        self.seams.ids
    }
}

pub fn verified(
    outcome: Result<Judgement, JudgeError>,
    charged: Vec<crate::events::ReviewRecord>,
    sequence: SequenceId,
) -> Result<Verified, UpstrokeError> {
    match outcome {
        Ok(judgement) => Ok(Verified::Judged(judgement)),
        Err(JudgeError::Runner(error)) if error.is_cancelled() => Err(error.into()),
        Err(JudgeError::Runner(error)) => match error.fate {
            ProcessFate::NeverStarted => Ok(Verified::Unavailable {
                kind: InfrastructureKind::RunnerSpawnFailure,
                detail: error.to_string(),
                reviews: charged,
            }),
            ProcessFate::Gone => Ok(Verified::Unavailable {
                kind: InfrastructureKind::Other {
                    detail: format!(
                        "the Runner lost `{}` after its process started and has since \
                         established the process is gone; nothing was judged",
                        error.invocation
                    ),
                },
                detail: error.to_string(),
                reviews: charged,
            }),
            ProcessFate::Unresolved => Err(error.into()),
        },
        // Foreign Git state observed by verification maps to `Verified::Unavailable`.
        // A registry another process is half-way through writing never reaches this
        // arm: every manager access is attempted again until its deadline, and a
        // registration still in the way refuses as `UpstrokeError::RegistryRefused`,
        // so the command ends resumably, with the transaction open and nothing
        // appended for the transaction itself (any already-charged review passes
        // are still recorded via `merge_verification_charged` before returning, and
        // what each attempt the ending command cancels had reported as charged via
        // `attempt_charged`;
        // `PR11-LINKED-CHECKOUTS-RACE-THE-SHARED-WORKTREE-REGISTRY`). A genuine
        // checkout failure after takeover also refuses
        // (`PR329-A-GENUINE-CHECKOUT-FAILURE-AFTER-THE-TAKEOVER-REFUSES`). What still
        // reaches this arm includes a proposed commit with no tree or a failed
        // candidate diff, as well as an external prune deleting a registration after
        // add (`PR329-AN-EXTERNAL-PRUNE-DELETES-AN-ENGINE-WORKTREES-REGISTRATION`,
        // e.g. `PR11-HOST-AGENT-PRUNE-RACES-AN-ENGINE-ADD`). An attempt's judgement
        // is not mapped here: its Git error is the pipeline's, and the command ends
        // resumably, after an `attempt_charged` for whatever the attempt had
        // reported as charged.
        Err(JudgeError::Other(UpstrokeError::Git { message })) => Ok(Verified::Unavailable {
            kind: InfrastructureKind::Other {
                detail: format!(
                    "foreign Git state observed by the verification of sequence {}: {message}",
                    sequence.0
                ),
            },
            detail: message,
            reviews: charged,
        }),
        Err(JudgeError::Other(error)) => Err(error),
    }
}

#[derive(Debug, Clone)]
pub struct VerificationJob {
    pub candidate: CandidateRef,
    pub sequence: SequenceId,
    pub staging: crate::workspace_manager::Slot,
    pub head: CommitSha,
    pub proposed: CommitSha,
    pub already_present: bool,
    entry: crate::topology::registry::TaskEntry,
    base: Option<CommitSha>,
    implementer: crate::review::PassBinding,
    /// The task's human decisions, for the verification's review
    /// ([`Brief::decisions`](super::types::Brief::decisions)).
    decisions: Vec<String>,
}

impl VerificationJob {
    pub fn of(
        fold: &TopologyFold,
        request: &VerifyRequest<'_>,
        decisions: Vec<String>,
    ) -> Result<Self, UpstrokeError> {
        let key = request.candidate.key;
        let entry = fold
            .registry()
            .and_then(|registry| registry.get(key))
            .cloned()
            .ok_or_else(|| UpstrokeError::Refused {
                message: format!("task {key} is not in this run's registry"),
            })?;
        let base = fold
            .task(key)
            .and_then(|task| {
                task.generations
                    .iter()
                    .find(|generation| generation.id == request.candidate.generation)
            })
            .and_then(|generation| generation.candidate.as_ref())
            .map(|prepared| prepared.base_sha.clone());
        Ok(Self {
            candidate: request.candidate.clone(),
            sequence: request.sequence,
            staging: request.staging.clone(),
            head: request.head.clone(),
            proposed: request.proposed.clone(),
            already_present: request.already_present,
            entry,
            base,
            implementer: implementer_binding(fold, key)?,
            decisions,
        })
    }
}

pub fn verification_body(
    work: &mut Work<'_>,
    job: &VerificationJob,
    account: &mut dyn ReviewAccount,
) -> Result<Judgement, JudgeError> {
    let (diff_parent, diff_tree) = if job.already_present {
        let base = job.base.as_ref().ok_or_else(|| {
            JudgeError::Other(UpstrokeError::Refused {
                message: "an already-present verification needs the candidate's recorded \
                          base to review its original patch"
                    .to_owned(),
            })
        })?;
        (base.0.clone(), job.candidate.commit_sha.0.clone())
    } else {
        (job.head.0.clone(), job.proposed.0.clone())
    };
    let diff = work
        .manager
        .candidate_diff(&job.staging, &diff_parent, &diff_tree)
        .map_err(JudgeError::Other)?;

    let plan = work
        .plans
        .verification(&VerificationRequest {
            entry: &job.entry,
            implementer: job.implementer.clone(),
        })
        .map_err(JudgeError::Other)?;

    let prior_failure =
        match crate::engine::classify::unjudgeable_diff(&diff, !plan.reviewers.is_empty()) {
            Some(failure) => Some(failure),
            None => {
                let tree = work
                    .manager
                    .commit_tree_sha(job.proposed.as_str())
                    .map_err(JudgeError::Other)?
                    .ok_or_else(|| {
                        JudgeError::Other(UpstrokeError::Git {
                            message: format!(
                                "the proposed commit {} has no tree; the review-input policy \
                                 cannot be consulted for it",
                                job.proposed
                            ),
                        })
                    })?;
                let staging = work.manager.slot_path(&job.staging);
                super::super::dispatch::read_in_whole_checkout(
                    work.manager,
                    &staging,
                    "the verification's review-input read",
                    work.input_policy
                        .problem_in_work_tree(&staging, work.manager.base(), &tree),
                )
                .map_err(JudgeError::Other)?
                .map(crate::engine::classify::review_input_failure)
            }
        };

    let inputs = work
        .plans
        .inputs(&InputsRequest {
            entry: &job.entry,
            diff,
            decisions: &job.decisions,
        })
        .map_err(JudgeError::Other)?;

    let proposed =
        crate::workspace_manager::ObjectId::new(job.proposed.0.clone()).map_err(|refusal| {
            JudgeError::Other(UpstrokeError::Refused {
                message: format!(
                    "the recorded proposal of sequence {} is not an object id: {refusal}",
                    job.sequence.0
                ),
            })
        })?;
    let identities = SequenceIdentities::new(job.sequence);
    work.judge().judge(
        &Subject {
            snapshot: SnapshotOf::Commit(proposed),
            disposal: SnapshotDisposal::AfterTheTerminal,
            names: JudgeNames::Integration {
                sequence: u64::from(job.sequence.0),
            },
            identities: JudgeIdentities::Sequence(identities),
            stem: format!("integration-s{}", job.sequence.0),
            gates: &plan.gates,
            reviewers: &plan.reviewers,
            inputs: &inputs,
            prior_failure,
            invocations: &move |pass| review::ReviewInvocations {
                pass: identities.review_pass(pass, 0),
                reask: identities.review_reask(pass, 0),
            },
        },
        account,
    )
}

pub struct SpendAccount<'a> {
    pub spend: Option<&'a mut Spend>,
    pub key: TaskKey,
    pub charged: &'a mut Vec<crate::events::ReviewRecord>,
}

impl ReviewAccount for SpendAccount<'_> {
    fn charge(&mut self, review: &crate::events::ReviewRecord) {
        if let Some(spend) = self.spend.as_deref_mut() {
            spend.record_review_cost(self.key, review.cost_usd);
        }
        self.charged.push(review.clone());
    }
}

pub(in crate::engine::topology) struct Charged {
    pub(in crate::engine::topology) sequence: SequenceId,
    pub(in crate::engine::topology) reviews: Vec<crate::events::ReviewRecord>,
}

pub(in crate::engine::topology) fn superseded(cause: &str) -> String {
    format!(
        "the append recording the review passes a verification charged failed, so its error \
         ends the command in place of what had ended the verification: {cause}"
    )
}

/// [`superseded`] for an attempt.
pub(in crate::engine::topology) fn superseded_attempt(cause: &str) -> String {
    format!(
        "the append recording what an attempt was charged failed, so its error ends the command \
         in place of what had ended the attempt: {cause}"
    )
}
