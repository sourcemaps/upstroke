use std::collections::{BTreeMap, BTreeSet};

use crate::error::{ProcessFate, UpstrokeError};
use crate::events::RunOutcome;
use crate::ir::{Answer, Question, QuestionId, QuestionKind, Tier};
use crate::review;
use crate::topology::events::Answer4;
use crate::topology::events::TopologyEventBody;
use crate::topology::fold::QuestionOrigin;

use crate::events::AttemptRecord;
use crate::interaction::{self, Notifier, Sleeper};
use crate::topology::events::{
    AttemptNumber, AttemptSettlement, CandidateLeaseEffect, CandidateRef, CommitSha,
    DeferWaitElapsed4, FrozenQuestion, GenerationCloseReason, GenerationId, InfrastructureKind,
    Materialization, MergeVerificationCharged, QuestionRaised4, RunStarted4, SequenceId, SessionId,
    SettlementTransition, TopologyEvent,
};
use crate::topology::fold::{FrozenInputs, TaskState, TopologyFold};
use crate::topology::registry::{TaskEntry, TaskKey};
use crate::workspace_manager::WorkspaceManager;

use super::attempt::{
    AttemptContext, AttemptJob, AttemptPlans, AttemptSite, InputsRequest, JudgeError,
    JudgeIdentities, JudgeNames, Judged, Judgement, PlanRequest, ReviewAccount, ReviewInputPolicy,
    ReviewPasses, SnapshotDisposal, SnapshotOf, Subject, VerificationRequest, Work, attempt_body,
};
use super::candidate::{
    CandidateJournal, JudgedTree, append_candidate_created, append_candidate_prepared,
    create_candidates_ref, pin_candidate, reclaim_after_creation, write_candidate_commit,
};
use super::closure;
use super::dispatch::{
    DispatchJournal, DispatchKind, DispatchRequest, Dispatched, EventEmitter, OpenGeneration,
    dispatch_through, resume_open_no_attempt, task_slot,
};
use super::emit::{EmitFailure, EmitState, RunIdentity, emit};
use super::finalize;
use super::identity::{InvocationLedger, ReservationKind, SequenceIdentities, SlotLimits};
use super::integrate::{
    self, IntegrationJournal, IntegrationRequest, Terminal, Verification, Verified, VerifyRequest,
};
use super::permits::PermitBroker;
use super::preflight::Carried;
use super::recover::RunHandle;
use super::seams::{IdSource, TimeSource, TopologyHooks};
use super::select::{Admitted, Ceiling, Entitlements, Spend, Standing, Step, checkpoint, select};
use super::settle::{
    Deferral, FinishedAttempt, ManagedWorktrees, ResetWaited, RetryOutcome, RetryRequest,
    WorktreeVerify, close_generation, settle_failed,
};

pub struct RunEmitter<'a> {
    pub identity: &'a RunIdentity,
    pub state: EmitState<'a>,
    pub clock: &'a dyn TimeSource,
    pub stopped: Option<&'a str>,
    pub notifiers: &'a [&'static dyn Notifier],
}

impl EventEmitter for RunEmitter<'_> {
    fn emit(
        &mut self,
        body: TopologyEventBody,
        hooks: &mut dyn TopologyHooks,
    ) -> Result<(), EmitFailure> {
        if let Some(why) = self.stopped {
            return Err(EmitFailure::Clean(UpstrokeError::Refused {
                message: format!(
                    "nothing further is appended in this process but the record of the review \
                     passes a verification had charged: {why}"
                ),
            }));
        }
        let open_before = self.open_question_ids();
        emit(self.identity, &mut self.state, self.clock, body, hooks)?;
        self.announce_opened(&open_before);
        Ok(())
    }

    fn standing(&self, invocation: &crate::runner::InvocationId) -> Standing {
        Standing::of(self.state.fold, invocation)
    }
}

impl RunEmitter<'_> {
    fn open_question_ids(&self) -> BTreeSet<QuestionId> {
        if self.notifiers.is_empty() {
            return BTreeSet::new();
        }
        self.state
            .fold
            .open_questions()
            .map(|open| open.keys().cloned().collect())
            .unwrap_or_default()
    }

    fn announce_opened(&mut self, open_before: &BTreeSet<QuestionId>) {
        if self.notifiers.is_empty() {
            return;
        }
        let fold: &TopologyFold = self.state.fold;
        let opened: Vec<Question> = fold
            .open_questions()
            .into_iter()
            .flat_map(BTreeMap::values)
            .filter(|open| !open_before.contains(&open.question.id))
            .map(|open| announced_question(fold, &open.question))
            .collect();
        for question in &opened {
            for notifier in self.notifiers {
                if let Err(error) = notifier.ask(question) {
                    self.state.warnings.push(format!(
                        "notifier `{}` could not deliver question {}: {error}",
                        notifier.id(),
                        question.id
                    ));
                }
            }
        }
    }
}

fn announced_question(fold: &TopologyFold, frozen: &FrozenQuestion) -> Question {
    let display = fold
        .registry()
        .and_then(|registry| registry.get(frozen.key))
        .map_or_else(
            || format!("k{}", frozen.key.0),
            |entry| entry.display_id.as_str().to_owned(),
        );
    Question {
        id: frozen.id.clone(),
        kind: frozen.kind,
        affected_tasks: vec![crate::ir::TaskId(display)],
        context: frozen.context.clone(),
        options: frozen.options.clone(),
    }
}

fn brokered(hooks: &mut dyn TopologyHooks, state: &EmitState<'_>, invocations: &InvocationLedger) {
    hooks.brokered(state.fold, state.events, state.reservations, invocations);
}

struct RunJournal<'a, 'h> {
    emitter: RunEmitter<'a>,
    hooks: &'h mut dyn TopologyHooks,
    invocations: &'h mut InvocationLedger,
}

impl CandidateJournal for RunJournal<'_, '_> {
    fn emit(&mut self, body: TopologyEventBody) -> Result<(), UpstrokeError> {
        self.emitter
            .emit(body, self.hooks)
            .map_err(|failure| failure.discharging(self.invocations))?;
        brokered(self.hooks, &self.emitter.state, self.invocations);
        Ok(())
    }

    fn fold(&self) -> &TopologyFold {
        self.emitter.state.fold
    }
}

impl IntegrationJournal for RunJournal<'_, '_> {
    fn emit(&mut self, body: TopologyEventBody) -> Result<(), UpstrokeError> {
        self.emitter
            .emit(body, self.hooks)
            .map_err(|failure| failure.discharging(self.invocations))?;
        brokered(self.hooks, &self.emitter.state, self.invocations);
        Ok(())
    }

    fn fold(&self) -> &TopologyFold {
        self.emitter.state.fold
    }

    fn hooks(&mut self) -> &mut dyn TopologyHooks {
        &mut *self.hooks
    }

    fn converted(&mut self, key: TaskKey) -> Result<(), UpstrokeError> {
        self.emitter
            .state
            .reservations
            .convert(key, ReservationKind::Integration)
    }
}

struct IntegrationCx<'a, 'h> {
    emitter: RunEmitter<'a>,
    hooks: &'h mut dyn TopologyHooks,
    invocations: &'h mut InvocationLedger,
    spend: &'h mut Spend,
    brief: &'h Brief,
    seams: &'h RunSeams<'a>,
    charged: Vec<crate::events::ReviewRecord>,
}

impl IntegrationJournal for IntegrationCx<'_, '_> {
    fn emit(&mut self, body: TopologyEventBody) -> Result<(), UpstrokeError> {
        self.emitter
            .emit(body, self.hooks)
            .map_err(|failure| failure.discharging(self.invocations))?;
        brokered(self.hooks, &self.emitter.state, self.invocations);
        Ok(())
    }

    fn fold(&self) -> &TopologyFold {
        self.emitter.state.fold
    }

    fn hooks(&mut self) -> &mut dyn TopologyHooks {
        &mut *self.hooks
    }

    fn converted(&mut self, key: TaskKey) -> Result<(), UpstrokeError> {
        self.emitter
            .state
            .reservations
            .convert(key, ReservationKind::Integration)
    }
}

pub(super) trait Operator {
    fn parts(&mut self) -> (&mut TopologyRun, &RunSeams<'_>, &mut dyn TopologyHooks);

    fn driven(&self) -> &TopologyRun;

    fn registry(&mut self) -> &mut dyn TopologyHooks;
}

pub(super) trait Driver: Operator {
    fn seams(&self) -> &RunSeams<'_>;

    fn verify(&mut self, request: &VerifyRequest<'_>) -> Result<Verified, UpstrokeError>;
}

pub(super) struct Stepping<'a, 's> {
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

impl super::create::IntegrationRefs for PausingRefs<'_, '_> {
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
        super::create::IntegrationRefs::create_zero_old(self.manager, hooks, refname, new)
    }
}

pub(super) fn begin_dispatch<O: Operator + ?Sized>(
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

pub(super) fn begin_retry<O: Operator + ?Sized>(
    operator: &mut O,
    manager: &WorkspaceManager,
    key: TaskKey,
    generation: GenerationId,
) -> Result<Retrying, UpstrokeError> {
    let request = operator.driven().retry_request(key, generation)?;
    let begun = {
        let run = operator.parts().0;
        super::settle::retry_begin(&run.handle.fold, run.broker.halves().0, &request)?
    };
    let verified = ManagedWorktrees::new(manager).verify(
        operator.registry().effects(),
        &request.slot,
        &crate::workspace_manager::Quiescence::HoldsTree(request.retained_tree.clone()),
    );
    let verified = match verified {
        Ok(Err(failure)) if super::dispatch::may_follow_a_deletion(&failure) => {
            match super::dispatch::kept(manager, operator.registry().effects(), &request.slot) {
                Ok(kept) if kept.is_empty() => Ok(Err(failure)),
                Ok(kept) => Err(super::dispatch::kept_slot_refusal(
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
        super::settle::retry_end(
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
            super::dispatch::scrub(manager, operator.registry(), &request.slot)?;
            Ok(Retrying::Closed { key })
        }
    }
}

pub(super) fn settle_judged<O: Operator + ?Sized>(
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
    plan: &super::attempt::AttemptPlan,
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
        super::dispatch::scrub(manager, operator.registry(), site.slot)?;
    }
    Ok(spent_attempt)
}

fn promote_candidate<O: Operator + ?Sized>(
    operator: &mut O,
    manager: &WorkspaceManager,
    site: AttemptSite<'_>,
    plan: &super::attempt::AttemptPlan,
    capture: &super::attempt::Capture,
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

pub(super) fn hard_block<O: Operator + ?Sized>(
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

pub(super) fn close_run<O: Operator + ?Sized>(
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
        super::dispatch::scrub(manager, operator.registry(), &slot)?;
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
            super::dispatch::scrub(manager, operator.registry(), &task_slot(*key, *generation))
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

pub(super) fn settle_cancelled_verification<O: Operator + ?Sized>(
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
            super::candidate::owed_for(manager, &run_id, operator.driven().fold(), key)?.promotion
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

pub(super) struct DrivenJournal<'d, D: ?Sized>(pub &'d mut D);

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

    fn ids(&self) -> &dyn super::seams::IdSource {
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

    fn ids(&self) -> &dyn super::seams::IdSource {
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
        // are still recorded via `merge_verification_charged` before returning;
        // `PR11-LINKED-CHECKOUTS-RACE-THE-SHARED-WORKTREE-REGISTRY`). A genuine
        // checkout failure after takeover also refuses
        // (`PR329-A-GENUINE-CHECKOUT-FAILURE-AFTER-THE-TAKEOVER-REFUSES`). What still
        // reaches this arm includes a proposed commit with no tree or a failed
        // candidate diff, as well as an external prune deleting a registration after
        // add (`PR329-AN-EXTERNAL-PRUNE-DELETES-AN-ENGINE-WORKTREES-REGISTRATION`,
        // e.g. `PR11-HOST-AGENT-PRUNE-RACES-AN-ENGINE-ADD`). An attempt's judgement
        // is not mapped here: its Git error is the pipeline's, and the command ends
        // resumably.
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
    /// The task's human decisions, for the verification's review ([`Brief::decisions`]).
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
                super::dispatch::read_in_whole_checkout(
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

pub(super) struct Charged {
    pub(super) sequence: SequenceId,
    pub(super) reviews: Vec<crate::events::ReviewRecord>,
}

pub(super) fn superseded(cause: &str) -> String {
    format!(
        "the append recording the review passes a verification charged failed, so its error \
         ends the command in place of what had ended the verification: {cause}"
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum LoopBranch {
    IngestAnswers,
    Integration,
    ReadyRetry,
    ReadyDispatch,
    DeferBackoff,
    HardBlock,
    Closure,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Disposition {
    Performed,
    RefusedByCheckpoint,
    NotYetImplemented,
    #[allow(dead_code)]
    NotThisSlice {
        slice: &'static str,
        citation: &'static str,
    },
    /// No branch is `PartlyImplemented` today; the variant stays for future
    /// half-built branches.
    #[allow(dead_code)]
    PartlyImplemented {
        performs: &'static str,
        owes: &'static str,
    },
}

impl LoopBranch {
    pub const ALL: [Self; 7] = [
        Self::IngestAnswers,
        Self::Integration,
        Self::ReadyRetry,
        Self::ReadyDispatch,
        Self::DeferBackoff,
        Self::HardBlock,
        Self::Closure,
    ];

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::IngestAnswers => "ingest answers",
            Self::Integration => "integration",
            Self::ReadyRetry => "ready_retry",
            Self::ReadyDispatch => "ready dispatch",
            Self::DeferBackoff => "defer backoff",
            Self::HardBlock => "hard block",
            Self::Closure => "run-end closure",
        }
    }

    #[must_use]
    pub const fn disposition(self) -> Disposition {
        match self {
            // The concurrent half of closure is PR11 phase 4's, done in the
            // same `close_run`: a halt's vouched identities settles interrupted
            // with their residue; a budget stop drains its pipelines before the
            // closure runs; what is still refused is in-flight work nothing
            // vouches for.
            Self::Closure => Disposition::Performed,
            Self::Integration => Disposition::Performed,
            Self::DeferBackoff => Disposition::Performed,
            // All four clauses: ceiling check, provisional dispatch
            // reservation, dispatch, run one attempt through the Runner and
            // settle.
            Self::ReadyDispatch => Disposition::Performed,
            // "{pipeline} reservation, next attempt in the retained
            // generation", whole: the reservation, `Worktree.Verify`, the
            // retry's `attempt_started`, the attempt itself and its settlement,
            // reached through the same `attempt` and `settle`.
            Self::ReadyRetry => Disposition::Performed,
            Self::HardBlock => Disposition::Performed,
            Self::IngestAnswers => Disposition::Performed,
        }
    }

    #[must_use]
    pub const fn of(step: &Step) -> Option<Self> {
        match step {
            Step::Poisoned => None,
            Step::BudgetExceeded(_) => None,
            Step::Integrate { .. } => Some(Self::Integration),
            Step::Retry { .. } => Some(Self::ReadyRetry),
            Step::Dispatch { .. } | Step::RepairDispatch { .. } => Some(Self::ReadyDispatch),
            Step::Backoff => Some(Self::DeferBackoff),
            Step::HardBlock { .. } => Some(Self::HardBlock),
            Step::Closure(_) => Some(Self::Closure),
            Step::NotStarted | Step::Finished(_) => None,
        }
    }

    #[allow(dead_code)]
    pub fn owes(self, clause: &str) -> UpstrokeError {
        UpstrokeError::Refused {
            message: format!(
                "the schema-4 run loop's `{}` branch reached a case this build does not \
                 implement: {clause}. Nothing was appended for it",
                self.label()
            ),
        }
    }

    pub fn unimplemented(self) -> UpstrokeError {
        match self.disposition() {
            Disposition::PartlyImplemented { performs, owes } => UpstrokeError::Refused {
                message: format!(
                    "the schema-4 run loop's `{}` branch performed {performs}, and this build \
                     does not {owes}",
                    self.label()
                ),
            },
            Disposition::NotThisSlice { slice, citation } => UpstrokeError::Refused {
                message: format!(
                    "the schema-4 run loop's `{}` branch belongs to {slice}, not to this build: \
                     {citation}. No effect was performed and no event was appended",
                    self.label()
                ),
            },
            _ => UpstrokeError::Refused {
                message: format!(
                    "the schema-4 run loop selected its `{}` branch, which this build does not \
                     implement yet; no effect was performed and no event was appended",
                    self.label()
                ),
            },
        }
    }
}

pub struct RunSeams<'a> {
    pub manager: &'a WorkspaceManager,
    pub clock: &'a dyn TimeSource,
    pub sleeper: &'a dyn Sleeper,
    pub runner: &'a dyn crate::runner::Runner,
    pub adapters: &'a dyn crate::agent::AdapterSource,
    pub paths: &'a crate::rundir::RunPaths,
    pub plans: &'a dyn AttemptPlans,
    pub reviews: &'a dyn ReviewPasses,
    pub input_policy: &'a dyn ReviewInputPolicy,
    pub answers: &'a dyn crate::interaction::AnswerSource,
    pub ids: &'a dyn IdSource,
    pub halts_run: bool,
}

#[derive(Debug, Clone)]
struct RunAs {
    feedback: Vec<crate::events::Feedback>,
    attempt: AttemptNumber,
    rung: u32,
    pool: Option<String>,
    resume_session: Option<SessionId>,
    announced: bool,
    materialized: Option<Materialization>,
}

#[derive(Debug, Clone)]
struct OpenAsked {
    question: Question,
    origin: QuestionOrigin,
    key: TaskKey,
    binding: Option<Vec<String>>,
}

fn chosen_index(options: &[String], text: &str) -> Option<u32> {
    options
        .iter()
        .position(|option| option == text)
        .and_then(|index| u32::try_from(index).ok())
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Brief {
    per_task: BTreeMap<TaskKey, Vec<crate::events::Feedback>>,
}

impl Brief {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn lines(&self, key: TaskKey) -> Vec<crate::events::Feedback> {
        self.per_task.get(&key).cloned().unwrap_or_default()
    }

    pub fn record(&mut self, key: TaskKey, record: &AttemptRecord) {
        let Some(failure) = record.failure.as_ref() else {
            return;
        };
        self.per_task
            .entry(key)
            .or_default()
            .push(crate::events::Feedback {
                attempt: record.attempt,
                tier: record.tier.clone(),
                summary: failure.reason.clone(),
                detail: failure.detail.clone(),
                human: false,
            });
    }

    /// The person's words on an answered question, as the sequential fold reads them
    /// (`events::RunState`'s `question_answered`): words that name none of the question's
    /// options are an instruction from a person for the task's next attempt and its review. A
    /// chosen option, a spend approval, a decline, and a record written before answers kept
    /// their words add nothing.
    pub fn record_answer(
        &mut self,
        kind: QuestionKind,
        options: &[String],
        answered: &crate::topology::events::QuestionAnswered4,
    ) {
        let (Answer4::Answered { .. }, Some(text)) = (&answered.answer, &answered.text) else {
            return;
        };
        if kind == QuestionKind::ApproveSpend || options.iter().any(|option| option == text) {
            return;
        }
        let lines = self.per_task.entry(answered.key).or_default();
        let attempt = lines.last().map_or(0, |line| line.attempt);
        lines.push(crate::events::Feedback {
            attempt,
            tier: String::new(),
            summary: "the operator answered the open question".to_owned(),
            detail: Some(text.clone()),
            human: true,
        });
    }

    /// The person's instructions this task's brief holds, oldest first: the decisions its
    /// review is given (the sequential engine's `decisions`).
    #[must_use]
    pub fn decisions(&self, key: TaskKey) -> Vec<String> {
        self.per_task
            .get(&key)
            .into_iter()
            .flatten()
            .filter(|line| line.human)
            .filter_map(|line| line.detail.clone())
            .collect()
    }

    #[must_use]
    pub fn replay(events: &[TopologyEvent]) -> Self {
        let mut brief = Self::new();
        let mut asked = BTreeMap::new();
        for event in events {
            if let Some(question) = super::observe::question_opened_by(event) {
                asked.insert(&question.id, question);
            }
            match &event.body {
                TopologyEventBody::AttemptFinished { data } => {
                    brief.record(data.key, &data.record);
                }
                TopologyEventBody::QuestionAnswered { data } => {
                    if let Some(question) = asked.get(&data.question) {
                        brief.record_answer(question.kind, &question.options, data);
                    }
                }
                _ => {}
            }
        }
        brief
    }
}

#[derive(Debug, Clone)]
struct Retained {
    tree: String,
}

#[derive(Debug, Clone, Copy)]
struct Produced<'a> {
    capture: &'a super::attempt::Capture,
    assessed: &'a super::attempt::Assessment,
    judgement: &'a Judgement,
}

#[derive(Debug)]
pub enum Retrying {
    Started(Box<AttemptJob>),
    Closed { key: TaskKey },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Progress {
    /// One attempt ran, was judged, and its settlement is durable. Which
    /// settlement is appended depends on `accepted`: a rejected attempt ends at
    /// `attempt_finished`, while an accepted attempt never appends
    /// `attempt_finished` and instead ends at `candidate_prepared` followed by
    /// `task_candidate_created`.
    Settled {
        key: TaskKey,
        accepted: bool,
        spent_attempt: bool,
    },
    GenerationClosed {
        key: TaskKey,
    },
    Integrated {
        key: TaskKey,
        sequence: SequenceId,
        merged_sha: CommitSha,
    },
    Rejected {
        key: TaskKey,
        sequence: SequenceId,
    },
    Unavailable {
        key: TaskKey,
        sequence: SequenceId,
        parked: bool,
    },
    Answered {
        key: TaskKey,
        question: QuestionId,
        declined: bool,
    },
    Asked {
        key: TaskKey,
        question: QuestionId,
    },
    Finished {
        outcome: RunOutcome,
        closed: usize,
        report_written: bool,
        execution_root_removed: bool,
    },
    Waited {
        waited_ms: u64,
        round: u32,
    },
    Waiting {
        slept_ms: u64,
        until_unix: u64,
    },
    BudgetExceeded,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct AwaitedReset {
    pool: String,
    reset_at: String,
    until_unix: u64,
}

pub struct TopologyRun {
    handle: RunHandle,
    identity: RunIdentity,
    broker: PermitBroker,
    warnings: Vec<String>,
    discarded: u32,
    ceiling: Ceiling,
    spend: Spend,
    deferral: Deferral,
    retained: BTreeMap<TaskKey, Retained>,
    brief: Brief,
    stopped: Option<String>,
    /// `ask_before.frontier_escalation_over_usd` for this process
    /// ([`Self::with_spend_approval`]).
    approve_spend_over: Option<f64>,
    notifiers: Vec<&'static dyn Notifier>,
    exhausted_pools: BTreeMap<String, Option<String>>,
}

impl TopologyRun {
    #[must_use]
    pub fn resumed(handle: RunHandle, inputs: FrozenInputs, ceiling: Ceiling) -> Self {
        let identity = RunIdentity {
            run_id: handle.started.run_id.clone(),
            inputs,
            committed_first_line_sha256: Some(handle.committed_first_line_sha256.clone()),
        };
        let spend = Spend::replay(&handle.events);
        let brief = Brief::replay(&handle.events);
        let exhausted_pools = crate::capacity::exhausted_pools_of(&handle.events);
        let broker = PermitBroker::for_run(&Entitlements::of(&handle.fold));
        Self {
            handle,
            identity,
            broker,
            warnings: Vec::new(),
            discarded: 0,
            ceiling,
            spend,
            deferral: Deferral::default_backoff(),
            retained: BTreeMap::new(),
            brief,
            stopped: None,
            approve_spend_over: None,
            notifiers: Vec::new(),
            exhausted_pools,
        }
    }

    /// The run, holding each escalation onto a frontier rung for a person's approval once its
    /// reported spend reaches `threshold` (`ask_before.frontier_escalation_over_usd`, DESIGN
    /// §12). `None` holds none.
    #[must_use]
    pub fn with_spend_approval(mut self, threshold: Option<f64>) -> Self {
        self.approve_spend_over = threshold;
        self
    }

    #[must_use]
    pub fn with_notifiers(mut self, notifiers: Vec<&'static dyn Notifier>) -> Self {
        self.notifiers = notifiers;
        self
    }

    pub fn commitment_digest(&self) -> Option<&str> {
        self.identity.committed_first_line_sha256.as_deref()
    }

    #[must_use]
    pub fn holds_entitlement(&mut self) -> bool {
        self.broker.halves().0.cancel_any()
    }

    pub fn invocations_balance(&self) -> bool {
        self.broker.invocations().balances()
    }

    pub const fn spend(&self) -> &Spend {
        &self.spend
    }

    #[must_use]
    pub fn fold(&self) -> &TopologyFold {
        &self.handle.fold
    }

    #[must_use]
    pub fn events(&self) -> &[TopologyEvent] {
        &self.handle.events
    }

    #[must_use]
    #[allow(dead_code)]
    pub fn warnings(&self) -> &[String] {
        &self.warnings
    }

    #[must_use]
    pub const fn discarded(&self) -> u32 {
        self.discarded
    }

    pub(super) fn record_discard(&mut self, warning: Option<String>) {
        self.discarded = self.discarded.saturating_add(1);
        self.warnings.extend(warning);
    }

    pub(super) fn warn(&mut self, warning: String) {
        self.warnings.push(warning);
    }

    pub(super) fn stop(&mut self, why: String) {
        if self.stopped.is_none() {
            self.stopped = Some(why);
        }
    }

    pub(super) fn reopen(&mut self) {
        self.stopped = None;
    }

    pub(super) fn stopped(&self) -> Option<&str> {
        self.stopped.as_deref()
    }

    #[must_use]
    pub fn entitlements_held(&self) -> u32 {
        self.broker.reservations().entitlements_held()
    }

    #[must_use]
    pub const fn reservations_cancelled(&self) -> u32 {
        self.broker.reservations().cancelled()
    }

    #[must_use]
    pub const fn reservations_peak(&self) -> usize {
        self.broker.reservations().peak()
    }

    #[must_use]
    pub fn broker_duplicates(&self) -> u32 {
        self.broker.duplicates()
    }

    #[must_use]
    #[allow(dead_code)]
    pub fn defer_round(&self) -> u32 {
        self.deferral.round()
    }

    pub fn step(
        &mut self,
        seams: &RunSeams<'_>,
        hooks: &mut dyn TopologyHooks,
    ) -> Result<Progress, UpstrokeError> {
        let _cleanup_scope = self.handle.cleanup_scope();
        if let Some(answered) = self.ingest_answers(seams, hooks)? {
            return Ok(answered);
        }
        match self.admitted()? {
            Admitted::BudgetExceeded(exceeded) => self.exceed_budget(*exceeded, seams, hooks),
            Admitted::Backoff => self.back_off(seams, hooks),
            Admitted::Integrate { candidate } => self.integrate(*candidate, seams, hooks),
            Admitted::Retry {
                key, generation, ..
            } => {
                let manager = seams.manager;
                match begin_retry(&mut self.stepping(seams, hooks), manager, key, generation)? {
                    Retrying::Started(job) => {
                        let judged = self.judge_inline(&job, seams, hooks)?;
                        settle_judged(&mut self.stepping(seams, hooks), manager, &job, &judged)
                    }
                    Retrying::Closed { key } => Ok(Progress::GenerationClosed { key }),
                }
            }
            Admitted::Dispatch {
                key,
                generation,
                continuing,
            }
            | Admitted::RepairDispatch {
                key,
                generation,
                continuing,
            } => {
                let manager = seams.manager;
                let job = begin_dispatch(
                    &mut self.stepping(seams, hooks),
                    manager,
                    key,
                    generation,
                    continuing,
                )?;
                let judged = self.judge_inline(&job, seams, hooks)?;
                settle_judged(&mut self.stepping(seams, hooks), manager, &job, &judged)
            }
            Admitted::HardBlock { questions } => {
                hard_block(&mut self.stepping(seams, hooks), seams, &questions)
            }
            Admitted::Closure(_) => close_run(
                &mut self.stepping(seams, hooks),
                seams,
                &closure::Cancelled::none(),
            ),
            Admitted::ApproveSpend { key } => self.ask_to_approve_spend(key, seams, hooks),
        }
    }

    fn stepping<'a, 's>(
        &'a mut self,
        seams: &'a RunSeams<'s>,
        hooks: &'a mut dyn TopologyHooks,
    ) -> Stepping<'a, 's> {
        Stepping {
            run: self,
            seams,
            hooks,
        }
    }

    /// What selection admits, with one hold of the run's own: a fresh dispatch onto a frontier
    /// rung whose spend needs a person's approval first is [`Admitted::ApproveSpend`]
    /// ([`Self::spend_unapproved`]). Both drivers act on this, so neither can start that attempt
    /// unapproved.
    pub(super) fn admitted(&self) -> Result<Admitted, UpstrokeError> {
        let admitted = checkpoint(select(&self.handle.fold, &self.ceiling, &self.spend))?;
        if let Some(key) = fresh_dispatch(&admitted) {
            if self.spend_unapproved(key)? {
                return Ok(Admitted::ApproveSpend { key });
            }
        }
        Ok(admitted)
    }

    /// Whether dispatching `key` now would start an attempt on a frontier rung its ladder
    /// reached from a cheaper one, which `ask_before.frontier_escalation_over_usd` holds until a
    /// person approves it: no attempt has run on that rung yet, the run's reported spend has
    /// reached the threshold, and no answer since the escalation approved it. The sequential
    /// engine's `should_approve_spend`, asked before the dispatch rather than at the
    /// settlement, so that a log that ends between the escalation and its question still asks.
    fn spend_unapproved(&self, key: TaskKey) -> Result<bool, UpstrokeError> {
        let Some(threshold) = self.approve_spend_over else {
            return Ok(false);
        };
        if self.handle.fold.binding_override(key).is_some() {
            return Ok(false);
        }
        let task = self
            .handle
            .fold
            .task(key)
            .ok_or_else(|| UpstrokeError::Refused {
                message: format!("task {} is not in this run's fold", key.index()),
            })?;
        let rungs = &self
            .handle
            .fold
            .registry()
            .and_then(|registry| registry.get(key))
            .ok_or_else(|| UpstrokeError::Refused {
                message: format!("task {} is not in this run's frozen registry", key.index()),
            })?
            .ladder
            .rungs;
        let rung = usize::try_from(task.rung).unwrap_or(usize::MAX);
        let from_cheaper = rung
            .checked_sub(1)
            .and_then(|below| rungs.get(below))
            .is_some_and(|below| below.tier != Tier::Frontier);
        let onto_frontier = rungs
            .get(rung)
            .is_some_and(|onto| onto.tier == Tier::Frontier);
        if !from_cheaper || !onto_frontier || task.attempts_on_rung > 0 {
            return Ok(false);
        }
        let reached = self.spend.run_usd() >= threshold;
        Ok(reached && !self.spend_approved(key, task.rung))
    }

    /// Whether an answer approved `key`'s spend since its ladder last escalated onto `rung`: an
    /// `ApproveSpend` question raised for the task after that settlement, answered with its
    /// approve option ([`approves`]). Each escalation needs its own approval.
    fn spend_approved(&self, key: TaskKey, rung: u32) -> bool {
        let mut asked = std::collections::BTreeSet::new();
        let mut approved = false;
        for event in &self.handle.events {
            match &event.body {
                TopologyEventBody::AttemptFinished { data } if data.key == key => {
                    if escalated_onto(&data.settlement) == Some(rung) {
                        asked.clear();
                        approved = false;
                    }
                }
                TopologyEventBody::QuestionRaised { data } => {
                    let question = &data.question;
                    if question.key == key && question.kind == QuestionKind::ApproveSpend {
                        asked.insert(&question.id);
                    }
                }
                TopologyEventBody::QuestionAnswered { data } if asked.contains(&data.question) => {
                    approved = approves(&data.answer);
                }
                _ => {}
            }
        }
        approved
    }

    /// Hold `key`'s escalation onto the frontier rung for a person's approval (DESIGN §12).
    /// `question_raised` parks the task, so nothing runs on that rung until an answer approves
    /// it; a decline fails the task's lineage under the halt policy, and other tasks go on.
    pub(super) fn ask_to_approve_spend(
        &mut self,
        key: TaskKey,
        seams: &RunSeams<'_>,
        hooks: &mut dyn TopologyHooks,
    ) -> Result<Progress, UpstrokeError> {
        let Some(threshold) = self.approve_spend_over else {
            return Err(UpstrokeError::Refused {
                message: format!(
                    "task {} was held for a spend approval this run does not ask for, so \
                     nothing was appended",
                    key.index()
                ),
            });
        };
        let question = self.spend_question(key, threshold, seams.ids)?;
        let id = question.id.clone();
        self.emit(
            TopologyEventBody::QuestionRaised {
                data: QuestionRaised4 { question },
            },
            seams,
            hooks,
        )?;
        Ok(Progress::Asked { key, question: id })
    }

    fn spend_question(
        &self,
        key: TaskKey,
        threshold: f64,
        ids: &dyn IdSource,
    ) -> Result<FrozenQuestion, UpstrokeError> {
        let context = spend_approval_context(
            &self.handle.fold,
            &self.handle.events,
            key,
            self.spend.run_usd(),
            threshold,
        )?;
        Ok(FrozenQuestion {
            id: ids.question_id(),
            key,
            kind: QuestionKind::ApproveSpend,
            context,
            options: crate::engine::coordinator::topology_question_options(
                QuestionKind::ApproveSpend,
            ),
        })
    }

    pub(super) fn offer_amendment(
        &mut self,
        composed_from: Option<&RunStarted4>,
        composed_over: Option<&[TaskEntry]>,
        record: crate::topology::events::PlanAmended,
        seams: &RunSeams<'_>,
        hooks: &mut dyn TopologyHooks,
    ) -> Result<(), UpstrokeError> {
        if let Some(composed) =
            composed_from.filter(|composed| self.handle.fold.started() != Some(*composed))
        {
            return Err(UpstrokeError::Refused {
                message: format!(
                    "this resume's amendment was composed from another log: its `run_started` \
                     record (run {:?}) is not this run's (run {:?}), and an amendment's edits \
                     name tasks by their keys in the log it was composed from. The amendment \
                     was not appended and nothing was dispatched",
                    composed.run_id, self.identity.run_id
                ),
            });
        }
        let registry = self.handle.fold.registry();
        for read in composed_over.into_iter().flatten() {
            let Some(held) = registry.and_then(|registry| registry.get(read.key)) else {
                continue;
            };
            if held != read {
                return Err(UpstrokeError::Refused {
                    message: format!(
                        "this resume's amendment was composed over a task this log does not hold \
                         as the offer read it: task {}'s recorded entry differs, in its id, in its \
                         title, body, acceptance or path hints, or in another field. An offer \
                         lists what its edits change in the task it read, and its record replaces \
                         that task's text whole, so it is not appended over a task the offer did \
                         not read. The amendment was not appended by this resume and nothing was \
                         dispatched. A new offer of the edit reads the run as it stands: it lists \
                         what the edit changes now, or is refused as already applied if this \
                         amendment is in the log",
                        read.key
                    ),
                });
            }
        }
        let _cleanup_scope = self.handle.cleanup_scope();
        self.emit(
            TopologyEventBody::PlanAmended { data: record },
            seams,
            hooks,
        )?;
        Ok(())
    }

    pub(super) fn cleanup_scope(&self) -> crate::rundir::CleanupScope {
        self.handle.cleanup_scope()
    }

    pub(super) fn exceed_budget(
        &mut self,
        exceeded: crate::topology::events::BudgetExceeded4,
        seams: &RunSeams<'_>,
        hooks: &mut dyn TopologyHooks,
    ) -> Result<Progress, UpstrokeError> {
        self.emit(
            TopologyEventBody::BudgetExceeded { data: exceeded },
            seams,
            hooks,
        )?;
        Ok(Progress::BudgetExceeded)
    }

    pub(super) fn back_off(
        &mut self,
        seams: &RunSeams<'_>,
        hooks: &mut dyn TopologyHooks,
    ) -> Result<Progress, UpstrokeError> {
        let now = unix_seconds(seams.clock);
        let until_unix = if let Some(until) = self.deferral.held_until() {
            until
        } else if let Some(awaited) = self.awaited_reset(now, seams.plans) {
            self.announce_reset_wait(&awaited, now);
            awaited.until_unix
        } else {
            let elapsed = self.deferral.wait(seams.sleeper);
            return self.wait_elapsed(elapsed, seams, hooks);
        };
        match self.deferral.wait_toward(seams.sleeper, now, until_unix) {
            ResetWaited::Slept { slept } => Ok(Progress::Waiting {
                slept_ms: u64::try_from(slept.as_millis()).unwrap_or(u64::MAX),
                until_unix,
            }),
            ResetWaited::Elapsed(elapsed) => self.wait_elapsed(elapsed, seams, hooks),
        }
    }

    fn wait_elapsed(
        &mut self,
        elapsed: DeferWaitElapsed4,
        seams: &RunSeams<'_>,
        hooks: &mut dyn TopologyHooks,
    ) -> Result<Progress, UpstrokeError> {
        let (waited_ms, round) = (elapsed.waited_ms, elapsed.round);
        self.emit(
            TopologyEventBody::DeferWaitElapsed { data: elapsed },
            seams,
            hooks,
        )?;
        Ok(Progress::Waited { waited_ms, round })
    }

    fn awaited_reset(&self, now_unix: u64, plans: &dyn AttemptPlans) -> Option<AwaitedReset> {
        let len = self.handle.fold.registry().map_or(0, |registry| {
            u32::try_from(registry.len()).unwrap_or(u32::MAX)
        });
        let spent = spent_resets(&self.handle.events);
        let known: Vec<(u64, &String, &String)> = (0..len)
            .map(TaskKey)
            .filter_map(|key| self.resets_awaited_by(key, plans, &spent, now_unix))
            .flatten()
            .collect();
        let margin = interaction::RESET_WAIT_MARGIN.as_secs();
        let &(earliest, ..) = known.iter().min_by_key(|(reset, ..)| *reset)?;
        let until_unix = if earliest <= now_unix {
            let available = earliest.checked_add(margin)?;
            if available <= now_unix {
                return None;
            }
            available
        } else {
            interaction::reset_wait_until(now_unix, known.iter().map(|(reset, ..)| *reset))?
        };
        let chosen = until_unix.checked_sub(margin)?;
        let (_, pool, reset_at) = known.iter().find(|(reset, ..)| *reset == chosen)?;
        Some(AwaitedReset {
            pool: (*pool).clone(),
            reset_at: (*reset_at).clone(),
            until_unix,
        })
    }

    fn resets_awaited_by(
        &self,
        key: TaskKey,
        plans: &dyn AttemptPlans,
        spent: &BTreeSet<String>,
        now_unix: u64,
    ) -> Option<Vec<(u64, &String, &String)>> {
        let fold = &self.handle.fold;
        let task = fold
            .task(key)
            .filter(|task| task.state == TaskState::Deferred)?;
        let record = last_settled_record(&self.handle.events, key)?;
        let failure = record.failure.as_ref()?;
        if failure.kind != crate::ladder::FailureKind::RateLimited {
            return None;
        }
        let candidates = match failure.origin {
            crate::ladder::FailureOrigin::Worker => {
                plans.pools_for(&fold.rung_binding(key, task.rung)?.agent)
            }
            crate::ladder::FailureOrigin::Reviewer => {
                vec![crate::capacity::limited_pool(record)?.clone()]
            }
        };
        let fails_over =
            failure.origin == crate::ladder::FailureOrigin::Worker && candidates.len() > 1;
        let held = candidates
            .iter()
            .map(|pool| self.exhausted_pools.get_key_value(pool))
            .collect::<Option<Vec<_>>>()?;
        Some(
            held.into_iter()
                .filter(|(pool, _)| !spent.contains(*pool))
                .filter_map(|(pool, reset_at)| {
                    let reset_at = reset_at.as_ref()?;
                    let reset = unix_seconds_of(reset_at)?;
                    (fails_over || reset > now_unix).then_some((reset, pool, reset_at))
                })
                .collect(),
        )
    }

    fn held_unspent(&self) -> BTreeMap<String, Option<String>> {
        let spent = spent_resets(&self.handle.events);
        self.exhausted_pools
            .iter()
            .map(|(pool, reset_at)| {
                let reset_at = reset_at.clone().filter(|_| !spent.contains(pool));
                (pool.clone(), reset_at)
            })
            .collect()
    }

    fn announce_reset_wait(&self, awaited: &AwaitedReset, now_unix: u64) {
        let wait = std::time::Duration::from_secs(awaited.until_unix.saturating_sub(now_unix));
        let line = interaction::reset_wait_line(&awaited.pool, &awaited.reset_at, wait);
        let mut told: Vec<&'static str> = Vec::new();
        for notifier in &self.notifiers {
            if !told.contains(&notifier.id()) {
                told.push(notifier.id());
                notifier.waiting(&line);
            }
        }
    }

    fn first_attempt(
        &mut self,
        dispatched: &Dispatched,
        seams: &RunSeams<'_>,
        hooks: &mut dyn TopologyHooks,
    ) -> Result<AttemptJob, UpstrokeError> {
        let key = dispatched.key;
        let run_as = RunAs {
            attempt: Self::FIRST_ATTEMPT,
            rung: self.ladder_position(key)?.0,
            pool: None,
            resume_session: None,
            feedback: self.brief.lines(key),
            announced: false,
            materialized: dispatched.materialized,
        };
        self.prepare_attempt(dispatched.site(), run_as, seams, hooks)
    }

    fn judge_inline(
        &mut self,
        job: &AttemptJob,
        seams: &RunSeams<'_>,
        hooks: &mut dyn TopologyHooks,
    ) -> Result<Judged, UpstrokeError> {
        let standing = Standing::of(&self.handle.fold, &job.identities().worker());
        let (_, invocations) = self.broker.halves();
        let ledger = std::sync::Mutex::new(invocations);
        let carried = Carried::default();
        let mut work = Work {
            manager: seams.manager,
            hooks,
            runner: seams.runner,
            standing,
            registrar: &ledger,
            carried: &carried,
            adapters: seams.adapters,
            paths: seams.paths,
            plans: seams.plans,
            reviews: seams.reviews,
            input_policy: seams.input_policy,
        };
        attempt_body(&mut work, job)
    }

    pub(super) fn ingest_answers(
        &mut self,
        seams: &RunSeams<'_>,
        hooks: &mut dyn TopologyHooks,
    ) -> Result<Option<Progress>, UpstrokeError> {
        if self.handle.fold.is_poisoned() || self.handle.fold.run_is_ending() {
            return Ok(None);
        }
        let open: Vec<QuestionId> = self
            .handle
            .fold
            .open_questions()
            .map(|questions| questions.keys().cloned().collect())
            .unwrap_or_default();
        for id in &open {
            let asked = self.open_question(id)?;
            let answer = match seams.answers.poll(&asked.question)? {
                Answer::Unanswered => continue,
                answer => answer,
            };
            let given = answer.clone();
            let answer4 = self.answer_for(id, &asked, answer, seams)?;
            return self
                .ingest_answer(id, &asked, answer4, &given, seams, hooks)
                .map(Some);
        }
        Ok(None)
    }

    fn dispatch_inputs(
        &self,
        key: TaskKey,
    ) -> Result<(DispatchKind, RunStarted4, Vec<TopologyEvent>), UpstrokeError> {
        let kind = self.dispatch_kind(key)?;
        let published = self
            .handle
            .events
            .iter()
            .rev()
            .find(|event| matches!(event.body, TopologyEventBody::TaskMerged { .. }))
            .cloned()
            .into_iter()
            .collect();
        Ok((kind, self.handle.started.clone(), published))
    }

    fn reserve_dispatch(&mut self, key: TaskKey) -> Result<(), UpstrokeError> {
        self.broker.reserve(
            &Entitlements::of(&self.handle.fold),
            key,
            ReservationKind::Dispatch,
        )
    }

    fn dispatch_settled(
        &mut self,
        key: TaskKey,
        dispatched: Result<Dispatched, EmitFailure>,
    ) -> Result<Dispatched, UpstrokeError> {
        let (reservations, invocations) = self.broker.halves();
        match dispatched {
            Ok(dispatched) => {
                reservations.convert(key, ReservationKind::Dispatch)?;
                self.deferral.progressed();
                Ok(dispatched)
            }
            Err(error) => {
                let cancelled = reservations.cancel(key, ReservationKind::Dispatch);
                Err(error.discharging(invocations).with_cleanup(cancelled))
            }
        }
    }

    fn integrate(
        &mut self,
        candidate: CandidateRef,
        seams: &RunSeams<'_>,
        hooks: &mut dyn TopologyHooks,
    ) -> Result<Progress, UpstrokeError> {
        let request = self.integration_request(&candidate)?;
        let key = candidate.key;
        self.reserve_integration(key)?;

        let (terminal, charged) = {
            let (reservations, invocations) = self.broker.halves();
            let mut cx = IntegrationCx {
                emitter: RunEmitter {
                    identity: &self.identity,
                    state: EmitState {
                        fold: &mut self.handle.fold,
                        log: &mut self.handle.log,
                        events: &mut self.handle.events,
                        reservations,
                        warnings: &mut self.warnings,
                    },
                    clock: seams.clock,
                    stopped: self.stopped.as_deref(),
                    notifiers: &self.notifiers,
                },
                hooks,
                invocations,
                spend: &mut self.spend,
                brief: &self.brief,
                seams,
                charged: Vec::new(),
            };
            let terminal = integrate::integrate(&mut cx, seams.manager, &request);
            (terminal, cx.charged)
        };
        let terminal = match terminal {
            Err(ended) => {
                let charged = Charged {
                    sequence: request.sequence,
                    reviews: charged,
                };
                match self.record_charged(charged, seams, hooks) {
                    Ok(()) => Err(ended),
                    Err(append) => {
                        self.warn(superseded(&ended.to_string()));
                        Err(append)
                    }
                }
            }
            settled => settled,
        };
        self.integration_settled(key, terminal)
    }

    pub(super) fn integration_request(
        &self,
        candidate: &CandidateRef,
    ) -> Result<IntegrationRequest, UpstrokeError> {
        IntegrationRequest::from_log(&self.handle.fold, &self.handle.events, candidate)
    }

    pub(super) fn reserve_integration(&mut self, key: TaskKey) -> Result<(), UpstrokeError> {
        self.broker.reserve(
            &Entitlements::of(&self.handle.fold),
            key,
            ReservationKind::Integration,
        )
    }

    pub(super) fn convert_integration(&mut self, key: TaskKey) -> Result<(), UpstrokeError> {
        self.broker.convert(key, ReservationKind::Integration)
    }

    pub(super) fn integration_settled(
        &mut self,
        key: TaskKey,
        terminal: Result<Terminal, UpstrokeError>,
    ) -> Result<Progress, UpstrokeError> {
        match terminal {
            Ok(terminal) => {
                self.deferral.progressed();
                Ok(match terminal {
                    Terminal::Merged(published) => Progress::Integrated {
                        key: published.key,
                        sequence: published.sequence,
                        merged_sha: published.merged_sha,
                    },
                    Terminal::Rejected { sequence, key } => Progress::Rejected { key, sequence },
                    Terminal::Unavailable {
                        sequence,
                        key,
                        parked,
                    } => Progress::Unavailable {
                        key,
                        sequence,
                        parked,
                    },
                })
            }
            Err(error) => {
                if self.broker.reservations().held(key) == Some(ReservationKind::Integration) {
                    self.broker
                        .cancel_reservation(key, ReservationKind::Integration)?;
                }
                Err(error)
            }
        }
    }

    pub(super) fn verification_job(
        &self,
        request: &VerifyRequest<'_>,
    ) -> Result<VerificationJob, UpstrokeError> {
        let decisions = self.brief.decisions(request.candidate.key);
        VerificationJob::of(&self.handle.fold, request, decisions)
    }

    pub(super) fn charge_reviews(&mut self, key: TaskKey, reviews: &[crate::events::ReviewRecord]) {
        self.spend.record_reviews(key, reviews);
    }

    pub(super) fn record_charged(
        &mut self,
        charged: Charged,
        seams: &RunSeams<'_>,
        hooks: &mut dyn TopologyHooks,
    ) -> Result<(), UpstrokeError> {
        if charged.reviews.is_empty() {
            return Ok(());
        }
        let (sequence, passes) = (charged.sequence, charged.reviews.len());
        let body = TopologyEventBody::MergeVerificationCharged {
            data: MergeVerificationCharged {
                sequence,
                reviews: charged.reviews,
            },
        };
        let probe = TopologyEvent {
            ts: seams.clock.now_rfc3339(),
            body: body.clone(),
        };
        if let Err(refusal) = self.handle.fold.plan_transition(&probe) {
            let recorded = self.handle.events.iter().any(|event| {
                matches!(&event.body, TopologyEventBody::MergeVerificationCharged { data }
                    if data.sequence == sequence)
            });
            if self.handle.fold.is_poisoned() {
                self.warn(format!(
                    "no merge_verification_charged records the {passes} review pass(es) the \
                     verification of sequence {} charged, because the fold is poisoned; the next \
                     open's stable-prefix barrier decides which lines survived: {refusal}",
                    sequence.0
                ));
            } else if recorded {
                self.warn(format!(
                    "the {passes} review pass(es) the verification of sequence {} charged were \
                     offered for a second merge_verification_charged, which the fold refused: \
                     that sequence's record already holds what it charged: {refusal}",
                    sequence.0
                ));
            }
            return Ok(());
        }
        self.emit(body, seams, hooks)?;
        Ok(())
    }

    pub(super) fn record_charged_past_the_stop(
        &mut self,
        charged: Charged,
        seams: &RunSeams<'_>,
        hooks: &mut dyn TopologyHooks,
    ) -> Result<(), UpstrokeError> {
        let stopped = self.stopped.take();
        let recorded = self.record_charged(charged, seams, hooks);
        self.stopped = stopped;
        recorded
    }

    pub(super) fn broker_mut(&mut self) -> &mut PermitBroker {
        &mut self.broker
    }

    pub(super) fn cancel_provisional(&mut self) -> bool {
        self.broker.halves().0.cancel_any()
    }

    pub(super) fn limit_slots(&mut self, limits: SlotLimits) -> Result<(), UpstrokeError> {
        if !self.broker.balances() {
            return Err(UpstrokeError::Refused {
                message: "the run's broker holds an unsettled reservation or invocation, so its \
                          slot limits cannot be replaced; nothing was spawned"
                    .to_owned(),
            });
        }
        self.broker = PermitBroker::for_pipelines(limits);
        Ok(())
    }

    fn answer_for(
        &self,
        id: &QuestionId,
        asked: &OpenAsked,
        answer: Answer,
        seams: &RunSeams<'_>,
    ) -> Result<Answer4, UpstrokeError> {
        let text = match answer {
            Answer::Declined => {
                return Ok(Answer4::Declined {
                    decline_halts_run: seams.halts_run,
                });
            }
            Answer::Answered { text } => text,
            Answer::Unanswered => {
                return Err(UpstrokeError::Refused {
                    message: format!("question {} resolved to no answer to ingest", id.0),
                });
            }
        };
        if asked.question.kind == QuestionKind::ApproveSpend {
            // A spend is approved only by its own option, never by words that name none.
            return match chosen_index(&asked.question.options, &text) {
                Some(0) => Ok(Answer4::Answered {
                    option_index: 0,
                    binding_override: None,
                }),
                Some(1) => Ok(Answer4::Declined {
                    decline_halts_run: seams.halts_run,
                }),
                _ => Err(UpstrokeError::Refused {
                    message: format!(
                        "question {} asks to approve the spend of task {}'s escalation onto the \
                         frontier rung, and `{text}` is neither of its options; a spend is \
                         approved only by choosing its option, so nothing was appended",
                        id.0,
                        asked.key.index()
                    ),
                }),
            };
        }
        let (Some(authorized), QuestionOrigin::Admission) = (&asked.binding, asked.origin) else {
            return Ok(Answer4::Answered {
                option_index: chosen_index(&asked.question.options, &text).unwrap_or(0),
                binding_override: None,
            });
        };
        let option_index =
            chosen_index(&asked.question.options, &text).ok_or_else(|| UpstrokeError::Refused {
                message: format!(
                    "question {} asks which agent runs task {}, and `{text}` is none of the {} \
                     it offers; a one-off binding activates only through an option the spawn \
                     froze, so nothing was appended",
                    id.0,
                    asked.key.index(),
                    asked.question.options.len()
                ),
            })?;
        let agent = authorized
            .get(usize::try_from(option_index).unwrap_or(usize::MAX))
            .ok_or_else(|| UpstrokeError::Refused {
                message: format!(
                    "question {} offers {} option(s) and authorizes {} binding(s); option \
                     {option_index} exists in one and not the other, so nothing was appended",
                    id.0,
                    asked.question.options.len(),
                    authorized.len()
                ),
            })?;
        let entry = self
            .handle
            .fold
            .registry()
            .and_then(|registry| registry.get(asked.key))
            .ok_or_else(|| UpstrokeError::Refused {
                message: format!(
                    "task {} is not in this run's frozen registry",
                    asked.key.index()
                ),
            })?;
        Ok(Answer4::Answered {
            option_index,
            binding_override: Some(super::repair::one_off_binding(
                entry,
                asked.key,
                id,
                option_index,
                agent,
            )?),
        })
    }

    /// Append `question_answered` for `asked`, as `answer_for` read `given`. An `answered`
    /// record keeps the person's words (`text`, J2), and the brief takes them from the record
    /// it appended ([`Brief::record_answer`]), as a replay of the log takes them.
    fn ingest_answer(
        &mut self,
        id: &QuestionId,
        asked: &OpenAsked,
        answer4: Answer4,
        given: &Answer,
        seams: &RunSeams<'_>,
        hooks: &mut dyn TopologyHooks,
    ) -> Result<Progress, UpstrokeError> {
        let declined = matches!(answer4, Answer4::Declined { .. });
        let text = match (&answer4, given) {
            (Answer4::Answered { .. }, Answer::Answered { text }) => Some(text.clone()),
            _ => None,
        };
        let answered = crate::topology::events::QuestionAnswered4 {
            key: asked.key,
            question: id.clone(),
            answer: answer4,
            via: seams.answers.id().to_owned(),
            text,
        };
        self.emit(
            TopologyEventBody::QuestionAnswered {
                data: answered.clone(),
            },
            seams,
            hooks,
        )?;
        self.brief
            .record_answer(asked.question.kind, &asked.question.options, &answered);
        Ok(Progress::Answered {
            key: asked.key,
            question: id.clone(),
            declined,
        })
    }

    fn open_question(&self, id: &QuestionId) -> Result<OpenAsked, UpstrokeError> {
        let open = self
            .handle
            .fold
            .open_questions()
            .and_then(|open| open.get(id))
            .ok_or_else(|| UpstrokeError::Refused {
                message: format!("question {} is not open in this run's fold", id.0),
            })?;
        let frozen = &open.question;
        Ok(OpenAsked {
            question: Question {
                id: frozen.id.clone(),
                kind: frozen.kind,
                affected_tasks: vec![crate::ir::TaskId(self.display_id(frozen.key)?)],
                context: frozen.context.clone(),
                options: frozen.options.clone(),
            },
            origin: open.origin,
            key: frozen.key,
            binding: open.binding.clone(),
        })
    }

    fn open_to_continue(
        &self,
        key: TaskKey,
        generation: GenerationId,
    ) -> Result<(OpenGeneration, DispatchKind), UpstrokeError> {
        let base = self
            .handle
            .fold
            .task(key)
            .and_then(|task| task.generations.iter().find(|held| held.id == generation))
            .map(|held| held.base_sha.clone())
            .ok_or_else(|| UpstrokeError::Refused {
                message: format!(
                    "task {} has no generation {} to continue",
                    key.index(),
                    generation.0
                ),
            })?;
        let kind = match self.dispatch_kind(key)? {
            DispatchKind::Ordinary { paths } => DispatchKind::Ordinary { paths },
            DispatchKind::Repair { root, .. } => DispatchKind::Repair {
                root,
                source: dispatched_source(&self.handle.events, key, generation)?,
            },
        };
        let open = OpenGeneration {
            key,
            generation,
            base,
            slot: task_slot(key, generation),
            source: match &kind {
                DispatchKind::Ordinary { .. } => None,
                DispatchKind::Repair { source, .. } => Some(source.clone()),
            },
        };
        Ok((open, kind))
    }

    fn retry_request(
        &self,
        key: TaskKey,
        generation: GenerationId,
    ) -> Result<RetryRequest, UpstrokeError> {
        let position = self.ladder_position(key)?;
        let held = self
            .retained
            .get(&key)
            .cloned()
            .ok_or_else(|| UpstrokeError::Refused {
                message: format!(
                    "task {} has a retained generation this process did not retain, so the tree \
                     its retry must re-gate is not known here. A fresh process closes a retained \
                     generation in recovery rather than continuing it",
                    key.index()
                ),
            })?;
        let binding = self
            .handle
            .fold
            .rung_binding(key, position.0)
            .ok_or_else(|| UpstrokeError::Refused {
                message: format!(
                    "task {} has neither a validated one-off binding nor a rung {} in its \
                     frozen ladder",
                    key.index(),
                    position.0
                ),
            })?;
        let pool =
            last_settled_record(&self.handle.events, key).and_then(|record| record.pool.clone());
        let materialization = self.retry_materialization(key);
        Ok(RetryRequest {
            key,
            slot: task_slot(key, generation),
            retained_tree: held.tree,
            binding,
            rung: position.0,
            pool,
            materialization,
        })
    }

    fn retry_started(
        &mut self,
        generation: GenerationId,
        started: crate::topology::events::AttemptStarted4,
        slot_for_run: &crate::workspace_manager::Slot,
        seams: &RunSeams<'_>,
        hooks: &mut dyn TopologyHooks,
    ) -> Result<AttemptJob, UpstrokeError> {
        let key = started.key;
        let run_as = RunAs {
            attempt: started.attempt,
            rung: started.rung,
            pool: started.pool.clone(),
            resume_session: started.resume_session.clone(),
            feedback: self.brief.lines(key),
            announced: true,
            materialized: started.materialization_observed,
        };
        self.emit(
            TopologyEventBody::AttemptStarted { data: started },
            seams,
            hooks,
        )?;
        self.broker.convert(key, ReservationKind::Retry)?;
        self.deferral.progressed();

        let base = self
            .handle
            .fold
            .task(key)
            .and_then(|task| task.generations.iter().find(|held| held.id == generation))
            .map(|held| held.base_sha.clone())
            .ok_or_else(|| UpstrokeError::Refused {
                message: format!(
                    "generation {} of task {} left the fold mid-retry",
                    generation.0,
                    key.index()
                ),
            })?;
        let worktree = seams.manager.slot_path(slot_for_run);
        let site = AttemptSite {
            key,
            generation,
            base: &base,
            slot: slot_for_run,
            worktree: &worktree,
        };
        self.prepare_attempt(site, run_as, seams, hooks)
    }

    fn retry_closed(
        &mut self,
        key: TaskKey,
        closed: crate::topology::events::GenerationClosed,
        seams: &RunSeams<'_>,
        hooks: &mut dyn TopologyHooks,
    ) -> Result<(), UpstrokeError> {
        self.emit(
            TopologyEventBody::GenerationClosed { data: closed },
            seams,
            hooks,
        )?;
        self.retained.remove(&key);
        Ok(())
    }

    fn finished_record(&self) -> (TopologyFold, Vec<TopologyEvent>, String) {
        (
            self.handle.fold.clone(),
            self.handle.events.clone(),
            self.identity.run_id.clone(),
        )
    }

    fn retry_materialization(&self, key: TaskKey) -> Option<Materialization> {
        self.handle
            .fold
            .registry()
            .and_then(|registry| registry.get(key))
            .and_then(|entry| entry.lineage)
            .map(|_| Materialization::Retained)
    }

    const FIRST_ATTEMPT: crate::topology::events::AttemptNumber =
        crate::topology::events::AttemptNumber(1);

    fn prepare_attempt(
        &mut self,
        site: AttemptSite<'_>,
        run_as: RunAs,
        seams: &RunSeams<'_>,
        hooks: &mut dyn TopologyHooks,
    ) -> Result<AttemptJob, UpstrokeError> {
        let key = site.key;
        let binding = self
            .handle
            .fold
            .rung_binding(key, run_as.rung)
            .ok_or_else(|| UpstrokeError::Refused {
                message: format!(
                    "task {} has neither a validated one-off binding nor a rung {} in its \
                     frozen ladder, so there is no binding to run it under",
                    key.index(),
                    run_as.rung
                ),
            })?;

        let entry = self
            .handle
            .fold
            .registry()
            .and_then(|registry| registry.get(key))
            .ok_or_else(|| UpstrokeError::Refused {
                message: format!("task {} is not in this run's frozen registry", key.index()),
            })?
            .clone();

        let pool = if run_as.announced {
            run_as.pool
        } else {
            serving_pool(
                &seams.plans.pools_for(&binding.agent),
                &self.held_unspent(),
                unix_seconds(seams.clock),
            )
            .cloned()
        };

        let plan = seams.plans.plan(&PlanRequest {
            key,
            entry: &entry,
            attempt: run_as.attempt,
            rung: run_as.rung,
            binding,
            pool,
            workspace: site.worktree,
            resume_session: run_as.resume_session,
            feedback: run_as.feedback,
            materialization_observed: run_as.materialized,
        })?;

        if !run_as.announced {
            let (reservations, invocations) = self.broker.halves();
            let mut emitter = RunEmitter {
                identity: &self.identity,
                state: EmitState {
                    fold: &mut self.handle.fold,
                    log: &mut self.handle.log,
                    events: &mut self.handle.events,
                    reservations,
                    warnings: &mut self.warnings,
                },
                clock: seams.clock,
                stopped: self.stopped.as_deref(),
                notifiers: &self.notifiers,
            };
            AttemptContext {
                manager: seams.manager,
                hooks: &mut *hooks,
                emitter: &mut emitter,
                runner: seams.runner,
                ledger: &mut *invocations,
                adapters: seams.adapters,
                paths: seams.paths,
                reviews: seams.reviews,
                input_policy: seams.input_policy,
            }
            .announce(site, &plan)?;
            brokered(hooks, &emitter.state, invocations);
        }
        Ok(AttemptJob {
            key,
            generation: site.generation,
            base: site.base.clone(),
            slot: site.slot.clone(),
            worktree: site.worktree.to_path_buf(),
            plan,
            entry,
            decisions: self.brief.decisions(key),
        })
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "the run's side of a failed settlement takes the attempt's site, plan, \
                  products, record and failure, and the run's seams and hooks; the closed \
                  slot's scrub stays with the caller, which holds the operator"
    )]
    fn settle_failure(
        &mut self,
        site: AttemptSite<'_>,
        plan: &super::attempt::AttemptPlan,
        produced: Produced<'_>,
        record: AttemptRecord,
        failure: &crate::ladder::AttemptFailure,
        seams: &RunSeams<'_>,
        hooks: &mut dyn TopologyHooks,
    ) -> Result<(bool, bool), UpstrokeError> {
        let Produced {
            capture, assessed, ..
        } = produced;
        let policy = self.ladder_policy(site.key)?;

        let defers = self.deferrals_recorded(site.key)?;
        let position = self.ladder_position(site.key)?;

        let attempts_on_rung =
            position
                .1
                .saturating_add(u32::from(crate::ladder::spends_allowance(Some(
                    crate::ladder::FailureShape::of(failure),
                ))));

        let next = crate::ladder::next_step(
            failure,
            &crate::ladder::LadderState {
                rung: position.0 as usize,
                attempts_on_rung,
                defers,
                resumable: plan.session_resume
                    && assessed.outcome.session_id.is_some()
                    && capture.unresolved.is_empty(),
            },
            &policy,
        );
        let next = match next {
            crate::ladder::Next::Defer
                if self.another_pool_can_serve(
                    failure,
                    &record,
                    &plan.binding.agent,
                    seams.plans,
                ) =>
            {
                crate::ladder::Next::RetrySameRung { resume: false }
            }
            next => next,
        };
        let question = match next {
            crate::ladder::Next::AskHuman(kind) => {
                Some(self.park_question(site.key, attempts_on_rung, kind, failure, seams.ids)?)
            }
            _ => None,
        };

        let settled = settle_failed(
            &self.handle.fold,
            &FinishedAttempt {
                key: site.key,
                generation: site.generation,
                attempt: plan.attempt,
                record,
                next,
                session: assessed.outcome.session_id.clone().map(SessionId),
                question,
                halts_run: seams.halts_run,
                defers,
                reason: failure.reason.clone(),
                rung: position.0.saturating_add(1),
            },
        )?;

        if matches!(
            settled.event.settlement,
            crate::topology::events::AttemptSettlement::Retained { .. }
        ) {
            self.retained.insert(
                site.key,
                Retained {
                    tree: capture.tree.clone(),
                },
            );
        }
        self.spend.record(site.key, &settled.event.record);
        self.brief.record(site.key, &settled.event.record);
        crate::capacity::retire_served_pools(&mut self.exhausted_pools, &settled.event.record);
        if failure.kind == crate::ladder::FailureKind::RateLimited {
            if let Some(exhausted) = crate::capacity::pool_exhausted_to_record(
                failure,
                &settled.event.record,
                &plan.binding.agent,
                &self.exhausted_pools,
                unix_seconds(seams.clock),
            ) {
                let (pool, reset_at) = (exhausted.pool.clone(), exhausted.reset_at.clone());
                self.emit(
                    TopologyEventBody::PoolExhausted { data: exhausted },
                    seams,
                    hooks,
                )?;
                self.exhausted_pools.insert(pool, reset_at);
            }
        }
        let closed = matches!(
            settled.event.settlement,
            crate::topology::events::AttemptSettlement::Closed { .. }
        );
        self.emit(
            TopologyEventBody::AttemptFinished {
                data: Box::new(settled.event),
            },
            seams,
            hooks,
        )?;
        Ok((closed, settled.spent_attempt))
    }

    fn another_pool_can_serve(
        &self,
        failure: &crate::ladder::AttemptFailure,
        record: &AttemptRecord,
        agent: &str,
        plans: &dyn AttemptPlans,
    ) -> bool {
        if failure.kind != crate::ladder::FailureKind::RateLimited
            || failure.origin != crate::ladder::FailureOrigin::Worker
        {
            return false;
        }
        let Some(refused) = &record.pool else {
            return false;
        };
        plans
            .pools_for(agent)
            .iter()
            .any(|pool| pool != refused && !self.exhausted_pools.contains_key(pool))
    }

    fn judged_tree(
        &self,
        site: AttemptSite<'_>,
        plan: &super::attempt::AttemptPlan,
        capture: &super::attempt::Capture,
        record: &AttemptRecord,
        actual_paths: crate::topology::paths::PathSet,
    ) -> Result<(JudgedTree, String), UpstrokeError> {
        let key = site.key;
        let judged = JudgedTree {
            key,
            generation: site.generation,
            attempt: Box::new(record.clone()),
            base_sha: site.base.clone(),
            tree_sha: CommitSha(capture.tree.clone()),
            message: format!(
                "upstroke: {} attempt {}",
                self.display_id(key)?,
                plan.attempt.0
            ),
            actual_paths: actual_paths.clone(),
            lease_effect: match self.lineage_root(key) {
                Some(root) => CandidateLeaseEffect::WidensLineage {
                    root,
                    paths: actual_paths,
                },
                None => CandidateLeaseEffect::ReplacesPredicted {
                    paths: actual_paths,
                },
            },
        };
        Ok((judged, self.identity.run_id.clone()))
    }

    fn record_promoted(&mut self, key: TaskKey, record: &AttemptRecord) {
        self.spend.record(key, record);
        self.brief.record(key, record);
        crate::capacity::retire_served_pools(&mut self.exhausted_pools, record);
    }

    fn with_journal<T>(
        &mut self,
        seams: &RunSeams<'_>,
        hooks: &mut dyn TopologyHooks,
        run: impl FnOnce(&mut RunJournal<'_, '_>) -> Result<T, UpstrokeError>,
    ) -> Result<T, UpstrokeError> {
        let (reservations, invocations) = self.broker.halves();
        let mut journal = RunJournal {
            emitter: RunEmitter {
                identity: &self.identity,
                state: EmitState {
                    fold: &mut self.handle.fold,
                    log: &mut self.handle.log,
                    events: &mut self.handle.events,
                    reservations,
                    warnings: &mut self.warnings,
                },
                clock: seams.clock,
                stopped: self.stopped.as_deref(),
                notifiers: &self.notifiers,
            },
            hooks,
            invocations,
        };
        run(&mut journal)
    }

    fn display_id(&self, key: TaskKey) -> Result<String, UpstrokeError> {
        Ok(self
            .handle
            .fold
            .registry()
            .and_then(|registry| registry.get(key))
            .ok_or_else(|| UpstrokeError::Refused {
                message: format!("task {} is not in this run's frozen registry", key.index()),
            })?
            .display_id
            .as_str()
            .to_owned())
    }

    fn park_question(
        &self,
        key: TaskKey,
        attempts_on_rung: u32,
        kind: crate::ir::QuestionKind,
        failure: &crate::ladder::AttemptFailure,
        ids: &dyn IdSource,
    ) -> Result<FrozenQuestion, UpstrokeError> {
        let entry = self
            .handle
            .fold
            .registry()
            .and_then(|registry| registry.get(key))
            .ok_or_else(|| UpstrokeError::Refused {
                message: format!("task {} is not in this run's frozen registry", key.index()),
            })?;
        let task = self
            .handle
            .fold
            .task(key)
            .ok_or_else(|| UpstrokeError::Refused {
                message: format!("task {} is not in this run's fold", key.index()),
            })?;
        let total_attempts: u32 = task
            .generations
            .iter()
            .map(|generation| generation.attempts)
            .sum();
        let rungs_spent = (task.rung as usize).saturating_add(1).max(1);
        let _ = attempts_on_rung;
        Ok(FrozenQuestion {
            id: ids.question_id(),
            key,
            kind,
            context: crate::engine::coordinator::question_context(
                crate::engine::coordinator::ParkSubject {
                    display_id: entry.display_id.as_str(),
                    title: &entry.spec.title,
                    acceptance: &entry.spec.acceptance,
                    attempts: total_attempts,
                    rungs_spent,
                },
                kind,
                failure,
            ),
            options: crate::engine::coordinator::topology_question_options(kind),
        })
    }

    fn ladder_position(&self, key: TaskKey) -> Result<(u32, u32), UpstrokeError> {
        let task = self
            .handle
            .fold
            .task(key)
            .ok_or_else(|| UpstrokeError::Refused {
                message: format!("task {} is not in this run's fold", key.index()),
            })?;
        Ok((task.rung, task.attempts_on_rung))
    }

    fn deferrals_recorded(&self, key: TaskKey) -> Result<u32, UpstrokeError> {
        Ok(self
            .handle
            .fold
            .task(key)
            .ok_or_else(|| UpstrokeError::Refused {
                message: format!("task {} is not in this run's fold", key.index()),
            })?
            .defers)
    }

    fn ladder_policy(&self, key: TaskKey) -> Result<crate::ladder::LadderPolicy, UpstrokeError> {
        let entry = self
            .handle
            .fold
            .registry()
            .and_then(|registry| registry.get(key))
            .ok_or_else(|| UpstrokeError::Refused {
                message: format!("task {} is not in this run's frozen registry", key.index()),
            })?;
        let limits = self
            .handle
            .fold
            .started()
            .ok_or_else(|| UpstrokeError::Refused {
                message: "the run has not started".to_owned(),
            })?
            .limits;
        Ok(crate::ladder::LadderPolicy {
            attempts_per: entry.ladder.attempts_per,
            rungs: if self.handle.fold.binding_override(key).is_some() {
                1
            } else {
                entry.ladder.rungs.len()
            },
            max_defers: limits.max_defers,
        })
    }

    fn lineage_root(&self, key: TaskKey) -> Option<TaskKey> {
        self.handle
            .fold
            .registry()
            .and_then(|registry| registry.get(key))
            .and_then(|entry| entry.lineage)
            .map(|lineage| lineage.root)
    }

    fn dispatch_kind(&self, key: TaskKey) -> Result<DispatchKind, UpstrokeError> {
        let entry = self
            .handle
            .fold
            .registry()
            .and_then(|registry| registry.get(key))
            .ok_or_else(|| UpstrokeError::Refused {
                message: format!(
                    "the fold selected task {} for dispatch and the frozen registry has no such \
                     entry; the two disagree and nothing is dispatched",
                    key.0
                ),
            })?;
        let Some(lineage) = entry.lineage else {
            let paths =
                self.handle
                    .fold
                    .predicted_region(key)
                    .ok_or_else(|| UpstrokeError::Refused {
                        message: format!("task {} has no predicted region", key.index()),
                    })?;
            return Ok(DispatchKind::Ordinary { paths });
        };
        Ok(DispatchKind::Repair {
            root: lineage.root,
            source: rejected_source(&self.handle.events, key)?,
        })
    }

    pub(super) fn emit(
        &mut self,
        body: TopologyEventBody,
        seams: &RunSeams<'_>,
        hooks: &mut dyn TopologyHooks,
    ) -> Result<(), UpstrokeError> {
        self.emit_undischarged(body, seams, hooks)
            .map_err(|failure| failure.discharging(self.broker.halves().1))
    }

    fn emit_undischarged(
        &mut self,
        body: TopologyEventBody,
        seams: &RunSeams<'_>,
        hooks: &mut dyn TopologyHooks,
    ) -> Result<(), EmitFailure> {
        let (reservations, invocations) = self.broker.halves();
        let mut emitter = RunEmitter {
            identity: &self.identity,
            state: EmitState {
                fold: &mut self.handle.fold,
                log: &mut self.handle.log,
                events: &mut self.handle.events,
                reservations,
                warnings: &mut self.warnings,
            },
            clock: seams.clock,
            stopped: self.stopped.as_deref(),
            notifiers: &self.notifiers,
        };
        emitter.emit(body, hooks)?;
        brokered(hooks, &emitter.state, invocations);
        Ok(())
    }
}

/// The task a fresh dispatch would open a generation for. A continuation's generation is open
/// already, and it opened only once its spend was approved or needed no approval.
fn fresh_dispatch(admitted: &Admitted) -> Option<TaskKey> {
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
fn approves(answer: &Answer4) -> bool {
    match answer {
        Answer4::Answered { option_index, .. } => *option_index == 0,
        Answer4::Declined { .. } => false,
    }
}

/// The rung a settlement escalated its task onto, when it escalated.
fn escalated_onto(settlement: &AttemptSettlement) -> Option<u32> {
    match settlement {
        AttemptSettlement::Closed {
            transition: SettlementTransition::Escalated { rung },
            ..
        } => Some(*rung),
        AttemptSettlement::Closed { .. } | AttemptSettlement::Retained { .. } => None,
    }
}

fn last_settled_record(events: &[TopologyEvent], key: TaskKey) -> Option<&AttemptRecord> {
    events.iter().rev().find_map(|event| match &event.body {
        TopologyEventBody::AttemptFinished { data } if data.key == key => Some(&*data.record),
        _ => None,
    })
}

fn spent_resets(events: &[TopologyEvent]) -> BTreeSet<String> {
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

fn serving_pool<'a>(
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

fn unix_seconds(clock: &dyn TimeSource) -> u64 {
    unix_seconds_of(&clock.now_rfc3339()).unwrap_or_else(crate::util::unix_seconds_now)
}

fn unix_seconds_of(reading: &str) -> Option<u64> {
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

fn spend_approval_context(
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

fn spend_is_a_floor(fold: &TopologyFold, events: &[TopologyEvent]) -> bool {
    crate::engine::RunReport::from_topology(fold, events, Vec::new()).total_is_floor()
}

fn reclaim_snapshots_of(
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

fn rejected_source(events: &[TopologyEvent], key: TaskKey) -> Result<CandidateRef, UpstrokeError> {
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

pub(super) fn dispatched_source(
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

#[cfg(test)]
mod tests;
