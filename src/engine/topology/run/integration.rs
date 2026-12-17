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
}
