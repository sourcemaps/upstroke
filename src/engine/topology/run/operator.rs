use crate::error::UpstrokeError;
use crate::events::{AttemptRecord, RunOutcome};
use crate::ir::{Answer, QuestionId};
use crate::topology::events::{GenerationCloseReason, GenerationId, SequenceId, TopologyEventBody};
use crate::topology::fold::TopologyFold;
use crate::topology::registry::TaskKey;
use crate::workspace_manager::WorkspaceManager;

use super::super::attempt::{AttemptJob, AttemptSite, JudgeNames, Judged};
use super::super::candidate::{
    append_candidate_created, append_candidate_prepared, create_candidates_ref, pin_candidate,
    reclaim_after_creation, write_candidate_commit,
};
use super::super::closure;
use super::super::dispatch::{
    DispatchJournal, DispatchRequest, Dispatched, dispatch_through, resume_open_no_attempt,
    task_slot,
};
use super::super::emit::EmitFailure;
use super::super::finalize;
use super::super::integrate::{self, IntegrationJournal, Verified, VerifyRequest};
use super::super::seams::TopologyHooks;
use super::super::settle::{ManagedWorktrees, RetryOutcome, WorktreeVerify, close_generation};
use super::TopologyRun;
use super::helpers::reclaim_snapshots_of;
use super::types::{Produced, Progress, Retrying, RunSeams};

pub(in crate::engine::topology) trait Operator {
    fn parts(&mut self) -> (&mut TopologyRun, &RunSeams<'_>, &mut dyn TopologyHooks);

    fn driven(&self) -> &TopologyRun;

    fn registry(&mut self) -> &mut dyn TopologyHooks;
}

pub(in crate::engine::topology) trait Driver: Operator {
    fn seams(&self) -> &RunSeams<'_>;

    fn verify(&mut self, request: &VerifyRequest<'_>) -> Result<Verified, UpstrokeError>;
}

pub(in crate::engine::topology) struct Stepping<'a, 's> {
    pub run: &'a mut TopologyRun,
    pub seams: &'a RunSeams<'s>,
    pub hooks: &'a mut dyn TopologyHooks,
}

impl Operator for Stepping<'_, '_> {
    fn parts(&mut self) -> (&mut TopologyRun, &RunSeams<'_>, &mut dyn TopologyHooks) {
        (&mut *self.run, self.seams, &mut *self.hooks)
    }

    fn driven(&self) -> &TopologyRun {
        self.run
    }

    fn registry(&mut self) -> &mut dyn TopologyHooks {
        &mut *self.hooks
    }
}

struct OperatorJournal<'o, O: ?Sized>(&'o mut O);

impl<O: Operator + ?Sized> DispatchJournal for OperatorJournal<'_, O> {
    fn emit(&mut self, body: TopologyEventBody) -> Result<(), EmitFailure> {
        let (run, seams, hooks) = self.0.parts();
        run.emit_undischarged(body, seams, hooks)
    }

    fn hooks(&mut self) -> &mut dyn TopologyHooks {
        self.0.registry()
    }
}

impl<O: Operator + ?Sized> IntegrationJournal for OperatorJournal<'_, O> {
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

struct PausingRefs<'a, 'h> {
    manager: &'a WorkspaceManager,
    hooks: std::cell::Cell<Option<&'h mut dyn crate::workspace_manager::EffectHooks>>,
}

impl<'a, 'h> PausingRefs<'a, 'h> {
    fn new(
        manager: &'a WorkspaceManager,
        hooks: &'h mut dyn crate::workspace_manager::EffectHooks,
    ) -> Self {
        Self {
            manager,
            hooks: std::cell::Cell::new(Some(hooks)),
        }
    }
}

impl super::super::create::IntegrationRefs for PausingRefs<'_, '_> {
    fn assert_publishable(&self, refname: &str) -> Result<(), UpstrokeError> {
        let hooks = self.hooks.take().ok_or_else(|| UpstrokeError::Refused {
            message: format!(
                "the dispatch's head check asked whether `{refname}` is publishable from inside \
                 that same check, and its hooks are lent once; nothing was dispatched"
            ),
        })?;
        let checked = self
            .manager
            .assert_publishable_pausing(&mut *hooks, refname);
        self.hooks.set(Some(hooks));
        checked
    }

    fn direct_target(&self, refname: &str) -> Result<Option<String>, UpstrokeError> {
        self.manager.direct_ref_target(refname)
    }

    fn create_zero_old(
        &self,
        hooks: &mut dyn crate::workspace_manager::EffectHooks,
        refname: &str,
        new: &str,
    ) -> Result<(), UpstrokeError> {
        super::super::create::IntegrationRefs::create_zero_old(self.manager, hooks, refname, new)
    }
}

pub(in crate::engine::topology) fn begin_dispatch<O: Operator + ?Sized>(
    operator: &mut O,
    manager: &WorkspaceManager,
    key: TaskKey,
    generation: GenerationId,
    continuing: bool,
) -> Result<AttemptJob, UpstrokeError> {
    let dispatched = if continuing {
        continue_open(operator, manager, key, generation)?
    } else {
        dispatch_ready(operator, manager, key, generation)?
    };
    let (run, seams, hooks) = operator.parts();
    run.first_attempt(&dispatched, seams, hooks)
}

fn dispatch_ready<O: Operator + ?Sized>(
    operator: &mut O,
    manager: &WorkspaceManager,
    key: TaskKey,
    generation: GenerationId,
) -> Result<Dispatched, UpstrokeError> {
    let (kind, started, published) = operator.driven().dispatch_inputs(key)?;
    let base = integrate::dispatch_head(
        &PausingRefs::new(manager, operator.registry().effects()),
        &started,
        &published,
        key,
    )?;
    let request = DispatchRequest {
        key,
        generation,
        base,
        kind,
    };
    operator.parts().0.reserve_dispatch(key)?;
    let dispatched = dispatch_through(manager, &mut OperatorJournal(&mut *operator), &request);
    operator.parts().0.dispatch_settled(key, dispatched)
}

fn continue_open<O: Operator + ?Sized>(
    operator: &mut O,
    manager: &WorkspaceManager,
    key: TaskKey,
    generation: GenerationId,
) -> Result<Dispatched, UpstrokeError> {
    let (open, kind) = operator.driven().open_to_continue(key, generation)?;
    let resumed = resume_open_no_attempt(manager, operator.registry(), &open)?;
    operator.parts().0.deferral.progressed();
    Ok(Dispatched {
        key,
        generation,
        base: open.base,
        worktree: manager.slot_path(&open.slot),
        slot: open.slot,
        kind,
        materialized: resumed.materialized,
    })
}

pub(in crate::engine::topology) fn begin_retry<O: Operator + ?Sized>(
    operator: &mut O,
    manager: &WorkspaceManager,
    key: TaskKey,
    generation: GenerationId,
) -> Result<Retrying, UpstrokeError> {
    let request = operator.driven().retry_request(key, generation)?;
    let begun = {
        let run = operator.parts().0;
        super::super::settle::retry_begin(&run.handle.fold, run.broker.halves().0, &request)?
    };
    let verified = ManagedWorktrees::new(manager).verify(
        operator.registry().effects(),
        &request.slot,
        &crate::workspace_manager::Quiescence::HoldsTree(request.retained_tree.clone()),
    );
    let verified = match verified {
        Ok(Err(failure)) if super::super::dispatch::may_follow_a_deletion(&failure) => {
            match super::super::dispatch::kept(
                manager,
                operator.registry().effects(),
                &request.slot,
            ) {
                Ok(kept) if kept.is_empty() => Ok(Err(failure)),
                Ok(kept) => Err(super::super::dispatch::kept_slot_refusal(
                    &request.slot,
                    &format!(
                        "the retry of retained generation {} of task {key}, whose worktree failed \
                         verification ({failure})",
                        generation.0
                    ),
                    &kept,
                    "the retained session's unpinned output",
                    "the next resume closes the generation and reclaims the slot",
                )),
                Err(error) => Err(error),
            }
        }
        other => other,
    };
    let outcome = {
        let run = operator.parts().0;
        super::super::settle::retry_end(
            &run.handle.fold,
            run.broker.halves().0,
            &request,
            begun,
            verified,
        )?
    };
    match outcome {
        RetryOutcome::Start(started) => {
            let (run, seams, hooks) = operator.parts();
            let job = run.retry_started(generation, *started, &request.slot, seams, hooks)?;
            Ok(Retrying::Started(Box::new(job)))
        }
        RetryOutcome::Close { closed, .. } => {
            {
                let (run, seams, hooks) = operator.parts();
                run.retry_closed(key, closed, seams, hooks)?;
            }
            super::super::dispatch::scrub(manager, operator.registry(), &request.slot)?;
            Ok(Retrying::Closed { key })
        }
    }
}

pub(in crate::engine::topology) fn settle_judged<O: Operator + ?Sized>(
    operator: &mut O,
    manager: &WorkspaceManager,
    job: &AttemptJob,
    judged: &Judged,
) -> Result<Progress, UpstrokeError> {
    let accepted = judged.judgement.accepted();
    let spent_attempt = settle(
        operator,
        manager,
        job.site(),
        &job.plan,
        Produced {
            capture: &judged.capture,
            assessed: &judged.assessed,
            judgement: &judged.judgement,
        },
    )?;
    Ok(Progress::Settled {
        key: job.key,
        accepted,
        spent_attempt,
    })
}

fn settle<O: Operator + ?Sized>(
    operator: &mut O,
    manager: &WorkspaceManager,
    site: AttemptSite<'_>,
    plan: &super::super::attempt::AttemptPlan,
    produced: Produced<'_>,
) -> Result<bool, UpstrokeError> {
    let record = crate::engine::classify::attempt_record(
        plan.attempt.0,
        crate::engine::classify::AttemptFacts {
            tier: plan.binding.tier,
            model: &plan.binding.model,
            pool: plan.pool.clone(),
            resumed: plan.resume_session.is_some(),
            outcome: &produced.assessed.outcome,
            reviews: &produced.judgement.reviews,
            failure: produced.judgement.failure.as_ref(),
            feedback: crate::engine::classify::FeedbackCarrier::AttemptRecord,
        },
    );
    let Some(failure) = produced.judgement.failure.as_ref() else {
        promote_candidate(operator, manager, site, plan, produced.capture, record)?;
        return Ok(crate::ladder::spends_allowance(None));
    };
    let (closed, spent_attempt) = {
        let (run, seams, hooks) = operator.parts();
        run.settle_failure(site, plan, produced, record, failure, seams, hooks)?
    };
    if closed {
        super::super::dispatch::scrub(manager, operator.registry(), site.slot)?;
    }
    Ok(spent_attempt)
}

fn promote_candidate<O: Operator + ?Sized>(
    operator: &mut O,
    manager: &WorkspaceManager,
    site: AttemptSite<'_>,
    plan: &super::super::attempt::AttemptPlan,
    capture: &super::super::attempt::Capture,
    record: AttemptRecord,
) -> Result<(), UpstrokeError> {
    let actual_paths =
        manager.changed_paths_pausing(operator.registry().effects(), site.slot, &capture.parent)?;
    let (judged, run_id) =
        operator
            .driven()
            .judged_tree(site, plan, capture, &record, actual_paths)?;
    let unpinned = write_candidate_commit(manager, operator.registry(), &run_id, judged)?;
    let pinned = pin_candidate(manager, operator.registry(), unpinned)?;
    operator.parts().0.record_promoted(site.key, &record);
    let promoting = {
        let (run, seams, hooks) = operator.parts();
        run.with_journal(seams, hooks, |journal| {
            append_candidate_prepared(journal, pinned)
        })?
    };
    operator.parts().0.spend.record(site.key, &record);
    let referenced = create_candidates_ref(manager, operator.registry(), promoting)?;
    let created = {
        let (run, seams, hooks) = operator.parts();
        run.with_journal(seams, hooks, |journal| {
            append_candidate_created(journal, referenced)
        })?
    };
    reclaim_after_creation(manager, operator.registry(), site.slot, created)?;
    Ok(())
}

pub(in crate::engine::topology) fn hard_block<O: Operator + ?Sized>(
    operator: &mut O,
    seams: &RunSeams<'_>,
    questions: &[QuestionId],
) -> Result<Progress, UpstrokeError> {
    for id in questions {
        let asked = operator.driven().open_question(id)?;
        let answer = match seams.answers.resolve(&asked.question)? {
            Answer::Unanswered => continue,
            answer => answer,
        };
        let given = answer.clone();
        let answer4 = operator.driven().answer_for(id, &asked, answer, seams)?;
        let (run, seams, hooks) = operator.parts();
        return run.ingest_answer(id, &asked, answer4, &given, seams, hooks);
    }
    close_run(operator, seams, &closure::Cancelled::none())
}

pub(in crate::engine::topology) fn close_run<O: Operator + ?Sized>(
    operator: &mut O,
    seams: &RunSeams<'_>,
    cancelled: &closure::Cancelled,
) -> Result<Progress, UpstrokeError> {
    let manager = seams.manager;
    let (outcome, interrupted) = {
        let fold = operator.driven().fold();
        let outcome = closure::ending_outcome(fold)?;
        let interrupted = closure::settleable(fold, &outcome, cancelled)?;
        (outcome, interrupted)
    };
    for interrupted in interrupted {
        {
            let (run, seams, hooks) = operator.parts();
            run.emit(interrupted.interrupted(), seams, hooks)?;
        }
        reclaim_interrupted(operator, manager, &interrupted)?;
    }
    complete_promotions(operator, manager)?;
    complete_publication(operator, manager)?;

    let reason = GenerationCloseReason::RunEnding {
        outcome: outcome.clone(),
    };
    let mut closed = 0;
    for key in closure::closable(operator.driven().fold()) {
        let slot = {
            let (run, seams, hooks) = operator.parts();
            let event = close_generation(run.fold(), key, reason.clone())?;
            let slot = task_slot(key, event.generation);
            run.emit(
                TopologyEventBody::GenerationClosed { data: event },
                seams,
                hooks,
            )?;
            run.retained.remove(&key);
            slot
        };
        super::super::dispatch::scrub(manager, operator.registry(), &slot)?;
        closed += 1;
    }

    {
        let run = operator.parts().0;
        if run.broker.halves().0.cancel_any() {
            run.warnings.push(
                "run-end closure found a provisional reservation still held and cancelled it"
                    .to_owned(),
            );
        }
    }

    let (fold, events, run_id) = {
        let (run, seams, hooks) = operator.parts();
        closure::confirm_derived(run.fold(), &outcome)?;
        confirm_branch(run, manager, &outcome)?;
        let finished = closure::run_finished(run.fold(), outcome.clone());
        run.emit(
            TopologyEventBody::RunFinished { data: finished },
            seams,
            hooks,
        )?;
        run.finished_record()
    };
    let finalized = finalize::finalize(
        &finalize::Finalize {
            manager,
            public: &seams.paths.public,
            private: &seams.paths.private,
            run_id: &run_id,
            fold: &fold,
            events: &events,
        },
        operator.registry(),
    )?;
    Ok(Progress::Finished {
        outcome,
        closed,
        report_written: finalized.report_written,
        execution_root_removed: finalized.execution_root_removed,
    })
}

fn confirm_branch(
    run: &TopologyRun,
    manager: &WorkspaceManager,
    outcome: &RunOutcome,
) -> Result<(), UpstrokeError> {
    let started = run.fold().started().ok_or_else(|| UpstrokeError::Refused {
        message: "the run has no started record, so its integration branch cannot be compared \
                  with its log; no end is recorded and every candidate ref is kept"
            .to_owned(),
    })?;
    let authorized = integrate::authorized_head(started, run.events());
    let refname = started.integration_ref.as_str();
    let found = match manager.direct_ref_target(refname)? {
        Some(found) if found == authorized.head.0 => return Ok(()),
        Some(found) => format!("is at {found}"),
        None => "names nothing".to_owned(),
    };
    let ending = match outcome {
        RunOutcome::Complete => "complete",
        RunOutcome::Halted => "halted",
        RunOutcome::Parked => "parked, with questions still open",
        RunOutcome::BudgetExceeded => "stopped at its budget",
    };
    Err(UpstrokeError::Refused {
        message: format!(
            "this run was about to end as {ending}, but its integration ref `{refname}` {found} \
             and the log authorizes {head}: {authority}. No end is recorded and every candidate \
             ref is kept. Put `{refname}` back at {head} and resume the run",
            head = authorized.head.0,
            authority = authorized.describe(),
        ),
    })
}

fn reclaim_interrupted<O: Operator + ?Sized>(
    operator: &mut O,
    manager: &WorkspaceManager,
    interrupted: &closure::InFlight,
) -> Result<(), UpstrokeError> {
    match interrupted {
        closure::InFlight::Attempt {
            key,
            generation,
            attempt,
            ..
        } => {
            operator.parts().0.retained.remove(key);
            reclaim_snapshots_of(
                manager,
                operator.registry(),
                JudgeNames::Attempt {
                    key: key.0,
                    generation: generation.0,
                    attempt: attempt.0,
                },
            )?;
            super::super::dispatch::scrub(
                manager,
                operator.registry(),
                &task_slot(*key, *generation),
            )
        }
        closure::InFlight::Verification { sequence, pin, .. } => {
            let hooks = operator.registry();
            if let Some((pin, proposed)) = pin {
                integrate::prune_pin(hooks, manager, pin, proposed)?;
            }
            let staging = integrate::staging_slot(*sequence);
            manager.remove_worktree(hooks.effects(), &staging)?;
            manager.remove_intent(hooks.effects(), &staging)?;
            reclaim_snapshots_of(
                manager,
                hooks,
                JudgeNames::Integration {
                    sequence: u64::from(sequence.0),
                },
            )
        }
    }
}

pub(in crate::engine::topology) fn settle_cancelled_verification<O: Operator + ?Sized>(
    operator: &mut O,
    seams: &RunSeams<'_>,
    sequence: SequenceId,
) -> Result<(), UpstrokeError> {
    let cancelled = closure::in_flight(operator.driven().fold())
        .into_iter()
        .find(|item| {
            matches!(
                item,
                closure::InFlight::Verification {
                    sequence: held,
                    cancelled: true,
                    ..
                } if *held == sequence
            )
        })
        .ok_or_else(|| UpstrokeError::Refused {
            message: format!(
                "the verification of sequence {} was abandoned, and the fold holds no \
                 verification of it that a lineage failure cancelled; nothing was appended",
                sequence.0
            ),
        })?;
    {
        let (run, seams, hooks) = operator.parts();
        run.emit(cancelled.interrupted(), seams, hooks)?;
    }
    reclaim_interrupted(operator, seams.manager, &cancelled)
}

fn complete_promotions<O: Operator + ?Sized>(
    operator: &mut O,
    manager: &WorkspaceManager,
) -> Result<(), UpstrokeError> {
    let (run_id, promoting) = {
        let run = operator.driven();
        (run.identity.run_id.clone(), closure::promoting(run.fold()))
    };
    for key in promoting {
        let Some(promoting) =
            super::super::candidate::owed_for(manager, &run_id, operator.driven().fold(), key)?
                .promotion
        else {
            continue;
        };
        let slot = task_slot(key, promoting.candidate().generation);
        let referenced = create_candidates_ref(manager, operator.registry(), promoting)?;
        let created = {
            let (run, seams, hooks) = operator.parts();
            run.with_journal(seams, hooks, |journal| {
                append_candidate_created(journal, referenced)
            })?
        };
        reclaim_after_creation(manager, operator.registry(), &slot, created)?;
    }
    Ok(())
}

fn complete_publication<O: Operator + ?Sized>(
    operator: &mut O,
    manager: &WorkspaceManager,
) -> Result<(), UpstrokeError> {
    let Some(authorized) = integrate::Authorized::from_fold(operator.driven().fold())? else {
        return Ok(());
    };
    integrate::publish(&mut OperatorJournal(operator), manager, authorized)?;
    Ok(())
}
