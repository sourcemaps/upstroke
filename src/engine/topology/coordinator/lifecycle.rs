use super::super::attempt::AttemptSpend;
use super::*;

/// The attempt a charge belongs to, with its known price and its number of passes.
fn described(charged: &AttemptCharged) -> String {
    let passes = charged.reviews.iter().filter_map(|review| review.cost_usd);
    let known: Vec<f64> = charged.cost_usd.into_iter().chain(passes).collect();
    let price = if known.is_empty() {
        "unknown price".to_owned()
    } else {
        format!("known price of ${:.4}", known.iter().sum::<f64>())
    };
    format!(
        "the {price} and the {} review pass(es) attempt {} of task {} generation {} was charged",
        charged.reviews.len(),
        charged.attempt.0,
        charged.key,
        charged.generation.0
    )
}

/// The sentence a width-one step uses for an attempt.
fn superseded_attempt(cause: &str) -> String {
    format!(
        "the append recording what an attempt was charged failed, so its error ends the command \
         in place of what had ended the attempt: {cause}"
    )
}

impl Coordinator<'_> {
    pub(super) fn retire(&mut self, pipeline: PipelineId) -> Option<Live> {
        self.gate.release(pipeline);
        let live = self.live.remove(&pipeline)?;
        if let Some(invocation) = live.running.as_ref() {
            self.hold_unresolved(
                invocation,
                format!(
                    "pipeline {} ended without reporting the end of `{invocation}`, so the \
                     Runner never established that its process ended",
                    pipeline.0
                ),
            );
        }
        Some(live)
    }

    pub(super) fn reconcile(&mut self) {
        let closed: Vec<PipelineId> = self
            .live
            .iter()
            .filter(|(_, live)| !live.cancelled && !live.identity.open_in(self.run))
            .map(|(pipeline, _)| *pipeline)
            .collect();
        for pipeline in closed {
            self.stop(pipeline);
        }
    }

    pub(super) fn stop(&mut self, pipeline: PipelineId) {
        let Some(live) = self.live.get_mut(&pipeline) else {
            return;
        };
        live.cancelled = true;
        live.cancel.cancel();
        if matches!(live.busy, Busy::Invoking(_)) {
            live.busy = Busy::Running;
        }
        let identity = live.identity.clone();
        let waiting: Vec<InvocationId> = self
            .replies
            .iter()
            .filter(|(_, (owner, _))| *owner == pipeline)
            .map(|(invocation, _)| invocation.clone())
            .collect();
        for invocation in waiting {
            if let Some((_, reply)) = self.replies.remove(&invocation) {
                let _ = reply.send(Err(cancelled(&invocation)));
                self.set_busy(pipeline, Busy::Running);
            }
            match self.run.broker_mut().cancel(&invocation) {
                Ok(granted) => self.reply_granted(granted),
                Err(error) => self.run.warn(format!(
                    "withdrawing `{invocation}` of stopped pipeline {} failed: {error}",
                    pipeline.0
                )),
            }
        }
        let (refused, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut self.gate.waiting)
            .into_iter()
            .partition(|(waiting, _)| *waiting == pipeline);
        self.gate.waiting = kept.into_iter().collect();
        for (_, reply) in refused {
            let _ = reply.send(Err(UpstrokeError::Refused {
                message: format!(
                    "pipeline {} was stopped while it waited for a snapshot",
                    pipeline.0
                ),
            }));
            self.set_busy(pipeline, Busy::Running);
        }
        self.run.warn(format!(
            "pipeline {} serves {identity:?}, which the fold no longer holds open; it was \
             cancelled and its late result will be discarded",
            pipeline.0
        ));
    }

    pub(super) fn judged(
        &mut self,
        origin: Origin,
        pipeline: PipelineId,
        identity: &Identity,
        outcome: Result<Box<Judged>, UpstrokeError>,
        charged: &AttemptSpend,
    ) -> Result<(), UpstrokeError> {
        // Read before `accepts`, which may retire the pipeline.
        let reported = origin == Origin::Pipeline
            && self
                .live
                .get(&pipeline)
                .is_some_and(|live| live.identity == *identity);
        if !self.accepts(origin, pipeline, identity) {
            if reported {
                self.keep_attempt_charge(identity, charged);
            }
            return Ok(());
        }
        let judged = match outcome {
            Ok(judged) => judged,
            Err(error) => {
                self.keep_attempt_charge(identity, charged);
                self.fail(error);
                self.retire(pipeline);
                return Ok(());
            }
        };
        let Some(live) = self.retire(pipeline) else {
            return Ok(());
        };
        let settled = if let Some(job) = live.job {
            let manager = self.seams.manager;
            super::super::run::settle_judged(self, manager, &job, &judged).map(drop)
        } else {
            Err(UpstrokeError::Refused {
                message: format!(
                    "pipeline {} returned an attempt's completion and holds no attempt",
                    pipeline.0
                ),
            })
        };
        if settled.is_err() {
            self.keep_attempt_charge(identity, charged);
        }
        settled
    }

    /// Keeps what an attempt that ended in an error, or whose completion was discarded, had been
    /// charged, for [`finish`](Self::finish) to record.
    fn keep_attempt_charge(&mut self, identity: &Identity, charged: &AttemptSpend) {
        if let Identity::Attempt {
            key,
            generation,
            attempt,
        } = identity
        {
            self.charged
                .get_or_insert_default()
                .attempts
                .extend(charged.charge(*key, *generation, *attempt));
        }
    }

    fn keep_verification_charge(&mut self, sequence: SequenceId, reviews: Vec<ReviewRecord>) {
        self.charged.get_or_insert_default().verification = Some(Charged { sequence, reviews });
    }

    pub(super) fn take_verification_charge(&mut self) -> Option<Charged> {
        self.charged.as_mut()?.verification.take()
    }

    /// Records the kept charges in the order they arrived. An append that fails ends the command
    /// with its own error; no later charge is offered to the log then, and each one it does not
    /// hold is warned of.
    fn record_attempts_charged(&mut self) {
        let Some(unrecorded) = self.charged.as_mut() else {
            return;
        };
        let mut kept = std::mem::take(&mut unrecorded.attempts).into_iter();
        for charged in kept.by_ref() {
            let charge = described(&charged);
            if let Err(append) = self
                .run
                .record_attempt_charged_past_the_stop(charged, self.seams, self.hooks)
            {
                self.supersede(superseded_attempt, append, None);
                self.run.warn(format!(
                    "{charge} are not known to be recorded: the append of that attempt_charged \
                     failed, and the command's error states what the log holds of it"
                ));
                break;
            }
        }
        for charged in kept {
            self.run.warn(format!(
                "no attempt_charged records {}: the append of an earlier attempt's charge \
                 failed, so this one was not offered to the log",
                described(&charged)
            ));
        }
    }

    pub(super) fn verified_arrived(
        &mut self,
        origin: Origin,
        pipeline: PipelineId,
        identity: &Identity,
        outcome: Result<Judgement, JudgeError>,
        charged: Vec<ReviewRecord>,
    ) {
        let reported = match identity {
            Identity::Verification {
                sequence,
                candidate,
            } if origin == Origin::Pipeline
                && self
                    .live
                    .get(&pipeline)
                    .is_some_and(|live| live.identity == *identity) =>
            {
                Some((*sequence, candidate.key))
            }
            _ => None,
        };
        if self.in_verify.as_ref().map(|(verifying, _)| *verifying) != Some(pipeline)
            || self.arrived.is_some()
        {
            if origin == Origin::Pipeline
                && self.live.get(&pipeline).is_some_and(|live| live.cancelled)
            {
                self.keep_discarded(reported, charged);
                self.retire(pipeline);
                self.run.record_discard(None);
                return;
            }
            self.run.record_discard(Some(format!(
                "a verification completion for {identity:?} came from pipeline {}, which no \
                 open verification awaits; it was discarded",
                pipeline.0
            )));
            return;
        }
        if !self.accepts(origin, pipeline, identity) {
            self.keep_discarded(reported, charged);
            return;
        }
        let Identity::Verification {
            sequence,
            candidate,
        } = identity
        else {
            self.retire(pipeline);
            return;
        };
        self.run.charge_reviews(candidate.key, &charged);
        self.keep_verification_charge(*sequence, charged.clone());
        match verified(outcome, charged, *sequence) {
            Ok(verified) => {
                self.retire(pipeline);
                self.arrived = Some(verified);
            }
            Err(error) => {
                self.fail(error);
                self.retire(pipeline);
            }
        }
    }

    pub(super) fn halt(&mut self) {
        if self.interrupt.is_none() {
            self.interrupt = Some(Interrupt::Halt);
        }
        self.cancel_all();
    }

    /// Ends the command as a shutdown. A halt whose closure has not begun is left to the next
    /// process, which finds it in the fold. An error that ends the command stays its error.
    pub(super) fn shut_down(&mut self) {
        if !matches!(self.interrupt, Some(Interrupt::Failed(_))) {
            self.interrupt = Some(Interrupt::Shutdown);
        }
        self.cancel_all();
    }

    /// Shuts down once a signal has asked the process to end. The handler stores the signal
    /// before anything is killed, so whoever calls this before acting on a message never takes a
    /// process the monitor killed for an ordinary failure.
    pub(super) fn heed_stop(&mut self) {
        if crate::agent::proc::stop::requested()
            && !matches!(
                self.interrupt,
                Some(Interrupt::Shutdown | Interrupt::Failed(_))
            )
        {
            self.shut_down();
        }
    }

    pub(super) fn keep_discarded(
        &mut self,
        reported: Option<(SequenceId, TaskKey)>,
        charged: Vec<ReviewRecord>,
    ) {
        if let Some((sequence, key)) = reported {
            self.run.charge_reviews(key, &charged);
            self.keep_verification_charge(sequence, charged);
        }
    }

    pub(super) fn fail(&mut self, error: UpstrokeError) {
        if self.interrupt.is_none() {
            self.interrupt = Some(Interrupt::Failed(error));
        } else {
            self.run.warn(format!(
                "after the command had begun to end, a further error: {error}"
            ));
        }
        self.cancel_all();
    }

    /// Ends the command with the error of a charge's append. `sentence` states the cause it
    /// replaces, for the warning that keeps it.
    pub(super) fn supersede(
        &mut self,
        sentence: fn(&str) -> String,
        append: UpstrokeError,
        ended: Option<&UpstrokeError>,
    ) {
        let cause = match self.interrupt.take() {
            Some(Interrupt::Failed(error)) => error.to_string(),
            Some(interrupt) => interrupt.describe().to_owned(),
            None => ended.map_or_else(|| "no recorded cause".to_owned(), ToString::to_string),
        };
        self.run.warn(sentence(&cause));
        self.interrupt = Some(Interrupt::Failed(append));
        self.cancel_all();
    }

    pub(super) fn cancel_all(&mut self) {
        for live in self.live.values_mut() {
            if !live.cancelled {
                live.cancelled = true;
                live.cancel.cancel();
                match &live.identity {
                    Identity::Attempt {
                        key,
                        generation,
                        attempt,
                    } => self.cancelled_work.attempt(*key, *generation, *attempt),
                    Identity::Verification { sequence, .. } => {
                        self.cancelled_work.sequence(*sequence);
                    }
                }
            }
            if matches!(live.busy, Busy::Invoking(_)) {
                live.busy = Busy::Running;
            }
        }
        let (_, invocations) = self.run.broker_mut().halves();
        invocations.withdraw_pending();
        for (invocation, (pipeline, reply)) in std::mem::take(&mut self.replies) {
            let _ = reply.send(Err(cancelled(&invocation)));
            self.set_busy(pipeline, Busy::Running);
        }
        for (pipeline, reply) in std::mem::take(&mut self.gate.waiting) {
            let _ = reply.send(Err(UpstrokeError::Refused {
                message: format!(
                    "pipeline {} was cancelled while it waited for a snapshot",
                    pipeline.0
                ),
            }));
            self.set_busy(pipeline, Busy::Running);
        }
    }

    /// Records what has been charged and no event of the log holds yet: the open verification's
    /// passes, then each attempt's charge. After an append that failed the log takes no other,
    /// so a later call only warns.
    fn record_charges(&mut self) {
        if let Some(charged) = self.take_verification_charge() {
            if let Err(append) = self
                .run
                .record_charged_past_the_stop(charged, self.seams, self.hooks)
            {
                self.supersede(super::super::run::superseded, append, None);
            }
        }
        self.record_attempts_charged();
    }

    pub(super) fn finish(&mut self) -> Result<Progress, UpstrokeError> {
        self.cancel_all();
        // The process may end before the next pipeline returns, so nothing kept waits for it.
        if crate::agent::proc::stop::requested() {
            self.record_charges();
        }
        while !self.live.is_empty() {
            self.receive_one();
            if crate::agent::proc::stop::requested() {
                self.record_charges();
            }
        }
        // Before anything settles or closes: after an `attempt_interrupted` the fold takes no
        // charge for that attempt.
        self.record_charges();
        self.heed_stop();
        let unresolved = std::mem::take(&mut self.unresolved);
        match self.interrupt.take() {
            Some(Interrupt::Halt) if unresolved.is_empty() => {
                let cancelled = std::mem::take(&mut self.cancelled_work);
                let seams = self.seams;
                super::super::run::close_run(self, seams, &cancelled)
            }
            Some(Interrupt::Halt) => Err(UpstrokeError::Refused {
                message: format!(
                    "the run halted, and the Runner did not establish that the process of {} \
                     ended; closure appends nothing and scrubs nothing over a process that may \
                     still run, so the command ends and the run is resumable: the next \
                     process's census reclaims what is left before its recovery settles the \
                     rest",
                    unresolved.join(", ")
                ),
            }),
            Some(Interrupt::Shutdown) => {
                let reserved = self.run.cancel_provisional();
                Err(UpstrokeError::Refused {
                    message: format!(
                        "the coordinator was shut down: every pending request was withdrawn, \
                         every live pipeline was cancelled and its completion discarded, \
                         {}nothing was settled, nothing was appended but the record of the review \
                         passes a verification had charged and of what each attempt had been \
                         charged, and the run is resumable{}",
                        if reserved {
                            "a provisional reservation still held was cancelled, "
                        } else {
                            ""
                        },
                        if unresolved.is_empty() {
                            String::new()
                        } else {
                            format!(
                                "; the Runner did not establish that the process of {} ended, \
                                 and the next process's census reclaims it",
                                unresolved.join(", ")
                            )
                        }
                    ),
                })
            }
            Some(Interrupt::Failed(error)) => {
                if !unresolved.is_empty() {
                    self.run.warn(format!(
                        "the Runner did not establish that the process of {} ended; its \
                         registration and slot pair stay held for the rest of this process",
                        unresolved.join(", ")
                    ));
                }
                Err(error)
            }
            None => Err(UpstrokeError::Refused {
                message: "the coordinator ended with no interrupt recorded".to_owned(),
            }),
        }
    }

    pub(super) fn join(&mut self) {
        for handle in std::mem::take(&mut self.handles) {
            if let Err(error) = self.runtime.block_on(handle) {
                self.run
                    .warn(format!("a pipeline's thread ended abnormally: {error}"));
            }
        }
        if let Some(panicked) = self.timer.stop() {
            self.run.warn(panicked);
        }
    }
}

impl Drop for Coordinator<'_> {
    fn drop(&mut self) {
        for live in self.live.values() {
            live.cancel.cancel();
        }
        self.replies.clear();
        self.gate.waiting.clear();
    }
}

impl Operator for Coordinator<'_> {
    fn parts(&mut self) -> (&mut TopologyRun, &RunSeams<'_>, &mut dyn TopologyHooks) {
        (&mut *self.run, self.seams, &mut *self.hooks)
    }

    fn driven(&self) -> &TopologyRun {
        self.run
    }

    fn registry(&mut self) -> &mut dyn TopologyHooks {
        self
    }
}

impl TopologyHooks for Coordinator<'_> {
    fn effects(&mut self) -> &mut dyn crate::workspace_manager::EffectHooks {
        self
    }

    fn rundir(&mut self) -> &mut dyn crate::rundir::RunDirHooks {
        self.hooks.rundir()
    }

    fn events(&mut self) -> &mut dyn crate::events::log::EventHooks {
        self.hooks.events()
    }

    fn container(&mut self) -> &mut dyn crate::runner::container::ContainerHooks {
        self.hooks.container()
    }

    fn spawn(&mut self) -> &mut dyn crate::agent::proc::SpawnHooks {
        TopologyHooks::spawn(&mut *self.hooks)
    }
}

impl crate::workspace_manager::EffectHooks for Coordinator<'_> {
    fn phase(
        &mut self,
        site: crate::topology::effects::EffectSiteId,
        phase: crate::topology::effects::HookPhase,
    ) -> crate::topology::effects::Injection {
        // A transition that a signal finds under way stops at its next effect, as it would stop
        // there if the process died, and the next process takes it up from the log.
        if phase == crate::topology::effects::HookPhase::Before
            && crate::agent::proc::stop::requested()
        {
            self.heed_stop();
            self.run.stop(
                "a signal asked this process to end, so what is left is for the next process"
                    .to_owned(),
            );
        }
        if let Some(why) = self.run.stopped().map(str::to_owned) {
            if let crate::topology::effects::HookPhase::Point {
                mode: crate::topology::effects::InjectionMode::Kill,
                ..
            } = phase
            {
                return crate::topology::effects::Injection::Proceed;
            }
            self.refusal = Some(format!("nothing further is done in this process: {why}"));
            return crate::topology::effects::Injection::Error;
        }
        let effects = self.hooks.effects();
        let answer = effects.phase(site, phase);
        let cause = if answer == crate::topology::effects::Injection::Proceed {
            None
        } else {
            effects.refusal_cause()
        };
        self.refusal = cause;
        answer
    }

    fn durability_ledger(&self) -> crate::util::DurabilityLedger {
        self.ledger.clone()
    }

    fn refusal_cause(&self) -> Option<String> {
        self.refusal.clone()
    }

    fn registry_pause(&mut self, pause: std::time::Duration) -> Result<(), UpstrokeError> {
        self.heed_stop();
        if self.interrupt.is_none() {
            self.wakes = self.wakes.wrapping_add(1);
            let token = self.wakes;
            let waited = match self.timer.wake(token, pause) {
                Ok(()) => self.answer_until_woken(token),
                Err(refusal) => Err(refusal),
            };
            self.heed_stop();
            if let Err(error) = waited {
                self.fail(error);
            }
        }
        let Some(interrupt) = &self.interrupt else {
            return Ok(());
        };
        let stopped = format!(
            "a registry access's wait inside a transition met {}, so the access stopped there \
             and its transition appends, publishes and spawns nothing further",
            interrupt.describe()
        );
        self.run.stop(stopped.clone());
        Err(UpstrokeError::Refused { message: stopped })
    }
}

impl Driver for Coordinator<'_> {
    fn seams(&self) -> &RunSeams<'_> {
        self.seams
    }

    fn verify(&mut self, request: &VerifyRequest<'_>) -> Result<Verified, UpstrokeError> {
        self.verify_concurrently(request)
    }
}
