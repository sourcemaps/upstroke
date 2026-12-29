mod attempts;
mod emitter;
mod helpers;
mod integration;
mod operator;
mod questions;
mod spend_and_backoff;
mod types;
mod verification;

use std::collections::{BTreeMap, BTreeSet};

use crate::error::UpstrokeError;
use crate::events::AttemptRecord;
use crate::interaction::{self, Notifier};
use crate::ir::{Answer, Question, QuestionId, QuestionKind, Tier};
use crate::topology::events::{
    Answer4, AttemptCharged, CandidateLeaseEffect, CandidateRef, CommitSha, DeferWaitElapsed4,
    FrozenQuestion, GenerationId, Materialization, MergeVerificationCharged, QuestionRaised4,
    RunStarted4, SessionId, TopologyEvent, TopologyEventBody,
};
use crate::topology::fold::{FrozenInputs, QuestionOrigin, TaskState, TopologyFold};
use crate::topology::registry::{TaskEntry, TaskKey};

use super::attempt::{
    AttemptContext, AttemptJob, AttemptPlans, AttemptSite, AttemptSpend, Judged, PlanRequest, Work,
    attempt_body,
};
use super::candidate::JudgedTree;
use super::closure;
use super::dispatch::{DispatchKind, Dispatched, EventEmitter, OpenGeneration, task_slot};
use super::emit::{EmitFailure, EmitState, RunIdentity};
use super::identity::{ReservationKind, SlotLimits};
use super::integrate::{self, IntegrationRequest, Terminal, VerifyRequest};
use super::permits::PermitBroker;
use super::preflight::Carried;
use super::recover::RunHandle;
use super::seams::{IdSource, TopologyHooks};
use super::select::{Admitted, Ceiling, Entitlements, Spend, Standing, checkpoint, select};
use super::settle::{Deferral, FinishedAttempt, ResetWaited, RetryRequest, settle_failed};

pub use self::emitter::RunEmitter;
use self::emitter::{IntegrationCx, RunJournal, brokered};
pub(super) use self::helpers::dispatched_source;
use self::helpers::{
    approves, escalated_onto, fresh_dispatch, last_settled_record, rejected_source, serving_pool,
    spend_approval_context, spent_resets, unix_seconds, unix_seconds_of,
};
pub(super) use self::operator::{
    Driver, Operator, Stepping, begin_dispatch, begin_retry, close_run, hard_block,
    settle_cancelled_verification, settle_judged,
};
use self::types::{AwaitedReset, OpenAsked, Produced, Retained, RunAs, chosen_index};
pub use self::types::{Brief, Progress, Retrying, RunSeams};
use self::verification::superseded_attempt;
pub(super) use self::verification::{Charged, DrivenJournal, superseded};
pub use self::verification::{SpendAccount, VerificationJob, verification_body, verified};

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
    /// The questions whose delivered answer [`Self::ingest_answers`] refused, so that each is
    /// warned of once and [`Self::admitted`] puts it last in a hard block. It belongs to this
    /// process, as `warnings` does: it is not in the log, and no replay reads it.
    refused_answers: BTreeSet<QuestionId>,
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
            refused_answers: BTreeSet::new(),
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
                        let mut spend = AttemptSpend::default();
                        let judged = self.judge_inline(&job, &mut spend, seams, hooks);
                        let settled = judged.and_then(|judged| {
                            settle_judged(&mut self.stepping(seams, hooks), manager, &job, &judged)
                        });
                        self.attempt_ended(&job, &spend, settled, seams, hooks)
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
                let mut spend = AttemptSpend::default();
                let judged = self.judge_inline(&job, &mut spend, seams, hooks);
                let settled = judged.and_then(|judged| {
                    settle_judged(&mut self.stepping(seams, hooks), manager, &job, &judged)
                });
                self.attempt_ended(&job, &spend, settled, seams, hooks)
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
    ///
    /// A hard block asks in this order and ends at the first answer it refuses, so the questions
    /// whose answer this process has refused come last.
    pub(super) fn admitted(&self) -> Result<Admitted, UpstrokeError> {
        let mut admitted = checkpoint(select(&self.handle.fold, &self.ceiling, &self.spend))?;
        if let Some(key) = fresh_dispatch(&admitted) {
            if self.spend_unapproved(key)? {
                return Ok(Admitted::ApproveSpend { key });
            }
        }
        if let Admitted::HardBlock { questions } = &mut admitted {
            // The sort is stable, so each of the two groups keeps the order of the selection.
            questions.sort_by_key(|id| self.refused_answers.contains(id));
        }
        Ok(admitted)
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

    fn finished_record(&self) -> (TopologyFold, Vec<TopologyEvent>, String) {
        (
            self.handle.fold.clone(),
            self.handle.events.clone(),
            self.identity.run_id.clone(),
        )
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
                    && capture.unresolved.is_empty()
                    && capture.refused.is_none(),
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
        let price =
            Spend::attempt_price(settled.event.record.cost_usd, &settled.event.record.reviews);
        self.emit(
            TopologyEventBody::AttemptFinished {
                data: Box::new(settled.event),
            },
            seams,
            hooks,
        )?;
        self.spend.record_price(site.key, price);
        Ok((closed, settled.spent_attempt))
    }
}

#[cfg(test)]
mod tests;
