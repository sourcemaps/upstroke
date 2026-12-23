use super::*;

impl TopologyRun {
    pub(super) fn integrate(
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

    pub(in crate::engine::topology) fn integration_request(
        &self,
        candidate: &CandidateRef,
    ) -> Result<IntegrationRequest, UpstrokeError> {
        IntegrationRequest::from_log(&self.handle.fold, &self.handle.events, candidate)
    }

    pub(in crate::engine::topology) fn reserve_integration(
        &mut self,
        key: TaskKey,
    ) -> Result<(), UpstrokeError> {
        self.broker.reserve(
            &Entitlements::of(&self.handle.fold),
            key,
            ReservationKind::Integration,
        )
    }

    pub(in crate::engine::topology) fn convert_integration(
        &mut self,
        key: TaskKey,
    ) -> Result<(), UpstrokeError> {
        self.broker.convert(key, ReservationKind::Integration)
    }

    pub(in crate::engine::topology) fn integration_settled(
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

    pub(in crate::engine::topology) fn verification_job(
        &self,
        request: &VerifyRequest<'_>,
    ) -> Result<VerificationJob, UpstrokeError> {
        let decisions = self.brief.decisions(request.candidate.key);
        VerificationJob::of(&self.handle.fold, request, decisions)
    }

    pub(in crate::engine::topology) fn charge_reviews(
        &mut self,
        key: TaskKey,
        reviews: &[crate::events::ReviewRecord],
    ) {
        self.spend.record_reviews(key, reviews);
    }

    pub(in crate::engine::topology) fn record_charged(
        &mut self,
        charged: Charged,
        seams: &RunSeams<'_>,
        hooks: &mut dyn TopologyHooks,
    ) -> Result<(), UpstrokeError> {
        if charged.reviews.is_empty() {
            return Ok(());
        }
        let (sequence, passes) = (charged.sequence, charged.reviews.len());
        let probe = TopologyEvent {
            ts: seams.clock.now_rfc3339(),
            body: TopologyEventBody::MergeVerificationCharged {
                data: MergeVerificationCharged {
                    sequence,
                    reviews: charged.reviews,
                },
            },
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
        self.emit(probe.body, seams, hooks)?;
        Ok(())
    }

    pub(in crate::engine::topology) fn record_charged_past_the_stop(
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

    /// Records what an attempt that ended in an error was charged, and adds it to the live totals
    /// once the append has succeeded. A charge the fold refuses is warned of and not appended,
    /// except where the attempt's own settlement is in the log: that event carries the spend.
    pub(in crate::engine::topology) fn record_attempt_charged(
        &mut self,
        charged: AttemptCharged,
        seams: &RunSeams<'_>,
        hooks: &mut dyn TopologyHooks,
    ) -> Result<(), UpstrokeError> {
        let key = charged.key;
        let price = Spend::attempt_price(charged.cost_usd, &charged.reviews);
        let probe = TopologyEvent {
            ts: seams.clock.now_rfc3339(),
            body: TopologyEventBody::AttemptCharged { data: charged },
        };
        if let (Err(refusal), TopologyEventBody::AttemptCharged { data: charged }) =
            (self.handle.fold.plan_transition(&probe), &probe.body)
        {
            if carries_the_spend_of(&self.handle.events, charged) {
                return Ok(());
            }
            let charge = format!(
                "the {} and the {} review pass(es) attempt {} of task {} generation {} was charged",
                known_price(charged),
                charged.reviews.len(),
                charged.attempt.0,
                charged.key,
                charged.generation.0
            );
            self.warn(if self.handle.fold.is_poisoned() {
                format!(
                    "no attempt_charged records {charge}, because the fold is poisoned; the next \
                     open's stable-prefix barrier decides which lines survived: {refusal}"
                )
            } else {
                format!(
                    "{charge} were offered for an attempt_charged, which the fold refused, so \
                     nothing was appended: {refusal}"
                )
            });
            return Ok(());
        }
        self.emit(probe.body, seams, hooks)?;
        self.spend.record_price(key, price);
        Ok(())
    }

    pub(in crate::engine::topology) fn record_attempt_charged_past_the_stop(
        &mut self,
        charged: AttemptCharged,
        seams: &RunSeams<'_>,
        hooks: &mut dyn TopologyHooks,
    ) -> Result<(), UpstrokeError> {
        let stopped = self.stopped.take();
        let recorded = self.record_attempt_charged(charged, seams, hooks);
        self.stopped = stopped;
        recorded
    }
}

fn carries_the_spend_of(events: &[TopologyEvent], charged: &AttemptCharged) -> bool {
    events.iter().any(|event| match &event.body {
        TopologyEventBody::AttemptFinished { data } => {
            data.key == charged.key
                && data.generation == charged.generation
                && data.attempt == charged.attempt
        }
        TopologyEventBody::CandidatePrepared { data } => {
            data.key == charged.key
                && data.generation == charged.generation
                && data.attempt.attempt == charged.attempt.0
        }
        _ => false,
    })
}

fn known_price(charged: &AttemptCharged) -> String {
    let passes = charged.reviews.iter().filter_map(|review| review.cost_usd);
    let known: Vec<f64> = charged.cost_usd.into_iter().chain(passes).collect();
    if known.is_empty() {
        "unknown price".to_owned()
    } else {
        format!("known price of ${:.4}", known.iter().sum::<f64>())
    }
}
