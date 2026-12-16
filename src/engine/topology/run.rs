mod emitter;
mod helpers;
mod operator;
mod types;
mod verification;

use std::collections::{BTreeMap, BTreeSet};

use crate::error::UpstrokeError;
use crate::events::AttemptRecord;
use crate::interaction::{self, Notifier};
use crate::ir::{Answer, Question, QuestionId, QuestionKind, Tier};
use crate::topology::events::{
    Answer4, CandidateLeaseEffect, CandidateRef, CommitSha, DeferWaitElapsed4, FrozenQuestion,
    GenerationId, Materialization, MergeVerificationCharged, QuestionRaised4, RunStarted4,
    SessionId, TopologyEvent, TopologyEventBody,
};
use crate::topology::fold::{FrozenInputs, QuestionOrigin, TaskState, TopologyFold};
use crate::topology::registry::{TaskEntry, TaskKey};

use super::attempt::{
    AttemptContext, AttemptJob, AttemptPlans, AttemptSite, Judged, PlanRequest, Work, attempt_body,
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
        let len = self
            .handle
            .fold
            .registry()
            .map_or(0, |registry| registry.len());
        let spent = spent_resets(&self.handle.events);
        let known: Vec<(u64, &String, &String)> = TaskKey::range(len)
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

#[cfg(test)]
mod tests;
