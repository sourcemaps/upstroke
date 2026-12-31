use super::*;

/// Refuses a request of a pipeline that receives no more grants. The pipeline's own cancellation
/// comes before the reply, so that the pipeline reads why its request was refused.
fn refuse(live: Option<&Live>, invocation: &InvocationId, reply: Reply) {
    if let Some(live) = live {
        live.cancel.cancel();
    }
    let _ = reply.send(Err(cancelled(invocation)));
}

impl Coordinator<'_> {
    pub(super) fn next_message(&mut self) -> Result<(Origin, ToCoordinator), UpstrokeError> {
        if let Some(deferred) = self.deferred.pop_front() {
            return Ok(deferred);
        }
        if self.observer.is_none() {
            let message = self.inbox.blocking_recv().ok_or_else(closed)?;
            self.note_receipt(&message);
            return Ok((Origin::Pipeline, message));
        }
        loop {
            if let Ok(message) = self.injected.try_recv() {
                return Ok((Origin::Injected, message));
            }
            while let Ok(message) = self.inbox.try_recv() {
                self.buffer_message(message);
            }
            if self.any_running() {
                let message = self.inbox.blocking_recv().ok_or_else(closed)?;
                self.buffer_message(message);
                continue;
            }
            if let Some(message) = self.take_canonical() {
                return Ok((Origin::Pipeline, message));
            }
            self.observe()?;
        }
    }

    pub(super) fn answer_until_woken(&mut self, token: u64) -> Result<(), UpstrokeError> {
        let woken = |message: &ToCoordinator| matches!(message, ToCoordinator::Wake { token: sent } if *sent == token);
        loop {
            if self.observer.is_none() {
                let message = self.inbox.blocking_recv().ok_or_else(closed)?;
                if woken(&message) {
                    return Ok(());
                }
                self.note_receipt(&message);
                self.answer_paused(Origin::Pipeline, message)?;
                continue;
            }
            if let Ok(message) = self.injected.try_recv() {
                self.answer_paused(Origin::Injected, message)?;
                continue;
            }
            while let Ok(message) = self.inbox.try_recv() {
                if woken(&message) {
                    return Ok(());
                }
                self.buffer_paused(message);
            }
            if self.any_running() {
                let message = self.inbox.blocking_recv().ok_or_else(closed)?;
                if woken(&message) {
                    return Ok(());
                }
                self.buffer_paused(message);
                continue;
            }
            if let Some(message) = self.take_canonical_answerable() {
                self.answer_paused(Origin::Pipeline, message)?;
                continue;
            }
            if self.observe_paused()? {
                continue;
            }
            let message = self.inbox.blocking_recv().ok_or_else(closed)?;
            if woken(&message) {
                return Ok(());
            }
            self.buffer_paused(message);
        }
    }

    pub(super) fn answer_paused(
        &mut self,
        origin: Origin,
        message: ToCoordinator,
    ) -> Result<(), UpstrokeError> {
        self.heed_stop();
        match message {
            ToCoordinator::Wake { .. } => Ok(()),
            message if message.completes() => {
                self.deferred.push_back((origin, message));
                Ok(())
            }
            message => self.handle(origin, message),
        }
    }

    pub(super) fn buffer_paused(&mut self, message: ToCoordinator) {
        if !matches!(message, ToCoordinator::Wake { .. }) {
            self.buffer_message(message);
        }
    }

    pub(super) fn take_canonical_answerable(&mut self) -> Option<ToCoordinator> {
        let index = self
            .buffer
            .iter()
            .enumerate()
            .filter(|(_, (_, message))| !message.completes())
            .min_by_key(|(_, (arrival, message))| (message.pipeline(), *arrival))
            .map(|(index, _)| index)?;
        Some(self.buffer.remove(index).1)
    }

    pub(super) fn observe_paused(&mut self) -> Result<bool, UpstrokeError> {
        let invoking: Vec<InvocationId> = self
            .live
            .values()
            .filter_map(|live| match &live.busy {
                Busy::Invoking(invocation) => Some(invocation.clone()),
                _ => None,
            })
            .collect();
        let live: Vec<(PipelineId, Identity)> = self
            .live
            .iter()
            .map(|(pipeline, entry)| (*pipeline, entry.identity.clone()))
            .collect();
        let Some(observer) = self.observer.as_deref_mut() else {
            return Ok(false);
        };
        let view = Quiescent {
            invoking,
            live,
            run: self.run,
            injector: &self.injector,
        };
        match observer.quiescent(&view) {
            Release::Invocation(invocation) => {
                let owner = self
                    .live
                    .values_mut()
                    .find(|live| live.busy == Busy::Invoking(invocation.clone()));
                Ok(owner.is_some_and(|live| {
                    live.busy = Busy::Running;
                    true
                }))
            }
            Release::Injected => Ok(!self.injected.is_empty()),
            Release::Append(_) => Err(UpstrokeError::Refused {
                message: "the observer asked for an append inside a registry access's wait; \
                          nothing is appended inside another transition, so the command ends"
                    .to_owned(),
            }),
            Release::Nothing => Ok(false),
        }
    }

    pub(super) fn buffer_message(&mut self, message: ToCoordinator) {
        self.note_receipt(&message);
        self.buffer.push((self.arrivals, message));
        self.arrivals = self.arrivals.saturating_add(1);
    }

    pub(super) fn take_canonical(&mut self) -> Option<ToCoordinator> {
        let index = self
            .buffer
            .iter()
            .enumerate()
            .min_by_key(|(_, (arrival, message))| (message.pipeline(), *arrival))
            .map(|(index, _)| index)?;
        Some(self.buffer.remove(index).1)
    }

    pub(super) fn any_running(&self) -> bool {
        self.live.values().any(|live| live.busy == Busy::Running)
    }

    pub(super) fn observe(&mut self) -> Result<(), UpstrokeError> {
        let invoking: Vec<InvocationId> = self
            .live
            .values()
            .filter_map(|live| match &live.busy {
                Busy::Invoking(invocation) => Some(invocation.clone()),
                _ => None,
            })
            .collect();
        let live: Vec<(PipelineId, Identity)> = self
            .live
            .iter()
            .map(|(pipeline, entry)| (*pipeline, entry.identity.clone()))
            .collect();
        let described = format!(
            "{} pipeline(s) live, {} invocation(s) granted: {invoking:?}",
            live.len(),
            invoking.len()
        );
        let Some(observer) = self.observer.as_deref_mut() else {
            return Err(stuck(&described));
        };
        let view = Quiescent {
            invoking,
            live,
            run: self.run,
            injector: &self.injector,
        };
        match observer.quiescent(&view) {
            Release::Invocation(invocation) => {
                let owner = self
                    .live
                    .values_mut()
                    .find(|live| live.busy == Busy::Invoking(invocation.clone()));
                match owner {
                    Some(live) => {
                        live.busy = Busy::Running;
                        Ok(())
                    }
                    None => Err(stuck(&format!(
                        "the observer released `{invocation}`, which no live pipeline is \
                         running; {described}"
                    ))),
                }
            }
            Release::Injected if !self.injected.is_empty() => Ok(()),
            Release::Append(body) => self.run.emit(*body, self.seams, self.hooks),
            Release::Injected | Release::Nothing => Err(stuck(&described)),
        }
    }

    pub(super) fn note_receipt(&mut self, message: &ToCoordinator) {
        let busy = match message {
            ToCoordinator::Admit { .. } | ToCoordinator::SnapshotBegin { .. } => Busy::Awaiting,
            ToCoordinator::Ended { .. } | ToCoordinator::SnapshotEnd { .. } => Busy::Running,
            ToCoordinator::Judged { .. } | ToCoordinator::Verified { .. } => Busy::Done,
            ToCoordinator::Shutdown | ToCoordinator::Wake { .. } => return,
        };
        if let Some(pipeline) = message.pipeline() {
            self.set_busy(pipeline, busy);
        }
    }

    pub(super) fn set_busy(&mut self, pipeline: PipelineId, busy: Busy) {
        if let Some(live) = self.live.get_mut(&pipeline) {
            if live.busy != Busy::Done {
                live.busy = busy;
            }
        }
    }

    pub(super) fn handle(
        &mut self,
        origin: Origin,
        message: ToCoordinator,
    ) -> Result<(), UpstrokeError> {
        match message {
            ToCoordinator::Admit {
                pipeline,
                invocation,
                pair,
                reply,
            } => {
                self.admit_invocation(origin, pipeline, invocation, pair, reply);
                Ok(())
            }
            ToCoordinator::Ended {
                pipeline,
                invocation,
                end,
            } => {
                self.end_invocation(origin, pipeline, &invocation, &end);
                Ok(())
            }
            ToCoordinator::SnapshotBegin { pipeline, reply } => {
                self.begin_snapshot(origin, pipeline, reply);
                Ok(())
            }
            ToCoordinator::SnapshotEnd { pipeline } => {
                if origin == Origin::Injected || !self.gate.end(pipeline) {
                    self.run.record_discard(Some(format!(
                        "pipeline {} reported the end of a snapshot it held none of; the gate \
                         was not moved",
                        pipeline.0
                    )));
                }
                Ok(())
            }
            ToCoordinator::Judged {
                pipeline,
                identity,
                outcome,
                charged,
            } => self.judged(origin, pipeline, &identity, outcome, &charged),
            ToCoordinator::Verified {
                pipeline,
                identity,
                outcome,
                charged,
            } => {
                self.verified_arrived(origin, pipeline, &identity, *outcome, charged);
                Ok(())
            }
            ToCoordinator::Shutdown => {
                self.shut_down();
                Ok(())
            }
            ToCoordinator::Wake { .. } => Ok(()),
        }
    }

    pub(super) fn admit_invocation(
        &mut self,
        origin: Origin,
        pipeline: PipelineId,
        invocation: InvocationId,
        pair: Option<SlotPair>,
        reply: Reply,
    ) {
        let refusal = match self.live.get(&pipeline) {
            _ if origin == Origin::Injected => Some(format!(
                "`{invocation}` was offered through the injector for pipeline {}",
                pipeline.0
            )),
            None => Some(format!(
                "`{invocation}` was offered by pipeline {}, which is not live",
                pipeline.0
            )),
            Some(live) if live.cancelled || self.interrupted() => {
                refuse(Some(live), &invocation, reply);
                if origin == Origin::Pipeline {
                    self.set_busy(pipeline, Busy::Running);
                }
                return;
            }
            Some(live) if live.identity.owns(&invocation) && !live.identity.open_in(self.run) => {
                refuse(Some(live), &invocation, reply);
                self.set_busy(pipeline, Busy::Running);
                return;
            }
            Some(live) if !live.identity.owns(&invocation) => Some(format!(
                "`{invocation}` was offered by pipeline {}, whose identity is {:?}",
                pipeline.0, live.identity
            )),
            Some(_) => None,
        };
        if let Some(warning) = refusal {
            let _ = reply.send(Err(UpstrokeError::Refused {
                message: format!("{warning}; the registration was refused"),
            }));
            self.run.record_discard(Some(format!(
                "{warning}; the registration was refused and counted"
            )));
            return;
        }
        let standing = Standing::of(self.run.fold(), &invocation);
        match self.run.broker_mut().register(&standing, &invocation, pair) {
            Ok(Admission::Runnable | Admission::Granted) => {
                if reply.send(Ok(())).is_ok() {
                    self.started(origin, pipeline, invocation);
                } else {
                    self.abandoned(&invocation);
                }
            }
            Ok(Admission::Pending) => {
                self.replies.insert(invocation, (pipeline, reply));
            }
            Err(error) => {
                let _ = reply.send(Err(error));
                if origin == Origin::Pipeline {
                    self.set_busy(pipeline, Busy::Running);
                }
            }
        }
    }

    pub(super) fn started(
        &mut self,
        origin: Origin,
        pipeline: PipelineId,
        invocation: InvocationId,
    ) {
        if let Some(live) = self.live.get_mut(&pipeline) {
            live.running = Some(invocation.clone());
            if origin == Origin::Pipeline && live.busy != Busy::Done {
                if let Some(observer) = self.observer.as_deref_mut() {
                    observer.granted(&invocation);
                }
                live.busy = Busy::Invoking(invocation);
            }
        }
    }

    pub(super) fn abandoned(&mut self, invocation: &InvocationId) {
        match self.run.broker_mut().cancel(invocation) {
            Ok(granted) => self.reply_granted(granted),
            Err(error) => self.run.warn(format!(
                "`{invocation}` was granted and not delivered, and withdrawing the grant \
                 failed: {error}"
            )),
        }
    }

    pub(super) fn interrupted(&self) -> bool {
        self.interrupt.is_some() || self.run.fold().halted_at().is_some()
    }

    pub(super) fn receives(&self, pipeline: PipelineId) -> bool {
        !self.interrupted()
            && self
                .live
                .get(&pipeline)
                .is_some_and(|live| !live.cancelled && live.identity.open_in(self.run))
    }

    pub(super) fn reply_granted(&mut self, granted: Vec<InvocationId>) {
        for invocation in granted {
            let Some((pipeline, reply)) = self.replies.remove(&invocation) else {
                self.run.warn(format!(
                    "the broker granted `{invocation}`, which no pipeline is waiting for"
                ));
                continue;
            };
            if !self.receives(pipeline) {
                refuse(self.live.get(&pipeline), &invocation, reply);
                self.set_busy(pipeline, Busy::Running);
                self.run.warn(format!(
                    "the broker granted `{invocation}` to pipeline {}, which is cancelled, serves \
                     an identity the fold no longer holds open, or is ending with the command (an \
                     interrupt is recorded, or the fold records a halt); the grant was withdrawn \
                     and the request refused, so no process of it started",
                    pipeline.0
                ));
                self.abandoned(&invocation);
                continue;
            }
            if reply.send(Ok(())).is_ok() {
                self.started(Origin::Pipeline, pipeline, invocation);
            } else {
                self.abandoned(&invocation);
            }
        }
    }

    pub(super) fn end_invocation(
        &mut self,
        origin: Origin,
        pipeline: PipelineId,
        invocation: &InvocationId,
        end: &InvocationEnd,
    ) {
        let current = match self.live.get_mut(&pipeline) {
            None => {
                self.run.record_discard(Some(format!(
                    "the end of `{invocation}` came from pipeline {}, which is not live; it was \
                     discarded",
                    pipeline.0
                )));
                return;
            }
            Some(live) if !live.identity.owns(invocation) => {
                let warning = format!(
                    "the end of `{invocation}` came from pipeline {}, whose identity is {:?}; it \
                     was discarded",
                    pipeline.0, live.identity
                );
                self.run.record_discard(Some(warning));
                return;
            }
            Some(live) => {
                if origin == Origin::Pipeline && live.running.as_ref() == Some(invocation) {
                    live.running = None;
                    true
                } else {
                    false
                }
            }
        };
        if !current && !self.run.broker_mut().invocations().settled(invocation) {
            self.run.record_discard(Some(format!(
                "the end of `{invocation}` names an invocation pipeline {} is not running; it \
                 was discarded and nothing was released",
                pipeline.0
            )));
            return;
        }
        match self.run.broker_mut().end(invocation, end) {
            Ok(granted) => self.reply_granted(granted),
            Err(error) => self.run.record_discard(Some(format!(
                "the end of `{invocation}` was refused by the invocation ledger: {error}"
            ))),
        }
        if let InvocationEnd::Failed { detail, .. } = end {
            if current && end.unresolved() {
                self.hold_unresolved(
                    invocation,
                    format!("`{invocation}` ended with its process unresolved ({detail})"),
                );
            }
        }
    }

    pub(super) fn hold_unresolved(&mut self, invocation: &InvocationId, cause: String) {
        let named = invocation.render();
        if !self.unresolved.contains(&named) {
            self.unresolved.push(named);
        }
        if self.interrupt.is_none() {
            self.fail(UpstrokeError::Refused {
                message: format!(
                    "{cause}: its registration and its slot pair stay held for the rest of this \
                     process, so nothing is granted on them; admission stopped, every live \
                     pipeline was cancelled and the command ends resumably, and the next \
                     process's census reclaims what is left"
                ),
            });
        }
    }

    pub(super) fn begin_snapshot(&mut self, origin: Origin, pipeline: PipelineId, reply: Reply) {
        let known = origin == Origin::Pipeline && self.receives(pipeline);
        if !known {
            let _ = reply.send(Err(UpstrokeError::Refused {
                message: format!(
                    "pipeline {} asked for a snapshot and is not live, is being cancelled, serves \
                     an identity the fold no longer holds open, or is ending with the command (an \
                     interrupt is recorded, or the fold records a halt)",
                    pipeline.0
                ),
            }));
            if origin == Origin::Pipeline {
                self.set_busy(pipeline, Busy::Running);
            }
            return;
        }
        if self.gate.granting() {
            if reply.send(Ok(())).is_ok() {
                self.gate.grant(pipeline);
                if origin == Origin::Pipeline {
                    self.set_busy(pipeline, Busy::Running);
                }
            }
        } else {
            self.gate.waiting.push_back((pipeline, reply));
        }
    }

    pub(super) fn accepts(
        &mut self,
        origin: Origin,
        pipeline: PipelineId,
        identity: &Identity,
    ) -> bool {
        if self.run.fold().is_poisoned() {
            if origin == Origin::Pipeline {
                self.retire(pipeline);
            }
            self.run.record_discard(None);
            return false;
        }
        let Some(live) = self.live.get(&pipeline) else {
            self.run.record_discard(Some(format!(
                "a completion for {identity:?} came from pipeline {}, which is not live (stale \
                 or duplicate); it was discarded",
                pipeline.0
            )));
            return false;
        };
        if live.identity != *identity {
            let warning = format!(
                "a completion for {identity:?} came from pipeline {}, whose identity is {:?}; \
                 it was discarded",
                pipeline.0, live.identity
            );
            self.run.record_discard(Some(warning));
            return false;
        }
        if live.cancelled {
            if origin == Origin::Pipeline {
                self.retire(pipeline);
            }
            self.run.record_discard(None);
            return false;
        }
        if !identity.open_in(self.run) {
            if origin == Origin::Pipeline {
                self.retire(pipeline);
            }
            self.run.record_discard(Some(format!(
                "a completion for {identity:?} names an identity the fold does not hold open; \
                 it was discarded"
            )));
            return false;
        }
        if origin == Origin::Injected {
            self.run.record_discard(Some(format!(
                "a completion for {identity:?} was injected for pipeline {} while that \
                 pipeline is still running; it was discarded",
                pipeline.0
            )));
            return false;
        }
        true
    }
}
