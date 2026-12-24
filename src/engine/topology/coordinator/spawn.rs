use super::super::attempt::AttemptSpend;
use super::*;

impl Coordinator<'_> {
    pub(super) fn admit(&mut self) -> Result<(), UpstrokeError> {
        loop {
            self.heed_stop();
            if self.interrupt.is_some() {
                return Ok(());
            }
            let (poisoned, ending, halted) = {
                let fold = self.run.fold();
                (
                    fold.is_poisoned(),
                    fold.run_is_ending(),
                    fold.halted_at().is_some(),
                )
            };
            if poisoned {
                return Err(UpstrokeError::Refused {
                    message: "an append returned an error and this process's fold is \
                              poisoned; nothing further is admitted"
                        .to_owned(),
                });
            }
            if halted && self.any_in_flight() {
                self.halt();
                return Ok(());
            }
            self.reconcile();
            if ending {
                return Ok(());
            }
            if self.abandoning() {
                return Ok(());
            }
            if self.gate.draining() {
                return Ok(());
            }
            if self.run.ingest_answers(self.seams, self.hooks)?.is_some() {
                continue;
            }
            match self.run.admitted()? {
                Admitted::BudgetExceeded(exceeded) => {
                    self.open_gate();
                    self.run.exceed_budget(*exceeded, self.seams, self.hooks)?;
                }
                Admitted::Integrate { candidate } => {
                    if self.in_verify.is_some() {
                        return Err(UpstrokeError::Refused {
                            message: format!(
                                "selection returned an integration of task {} while a \
                                 verification is open; the fold admits one transaction at a \
                                 time, so nothing was started",
                                candidate.key
                            ),
                        });
                    }
                    if !self.integrate(*candidate)? {
                        return Ok(());
                    }
                }
                Admitted::Retry {
                    key, generation, ..
                } => {
                    self.open_gate();
                    let manager = self.seams.manager;
                    if let Retrying::Started(job) =
                        super::super::run::begin_retry(self, manager, key, generation)?
                    {
                        self.spawn_attempt(*job);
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
                    self.open_gate();
                    let manager = self.seams.manager;
                    let job = super::super::run::begin_dispatch(
                        self, manager, key, generation, continuing,
                    )?;
                    self.spawn_attempt(job);
                }
                Admitted::ApproveSpend { key } => {
                    self.open_gate();
                    self.run.ask_to_approve_spend(key, self.seams, self.hooks)?;
                }
                Admitted::Backoff | Admitted::HardBlock { .. } | Admitted::Closure(_) => {
                    self.open_gate();
                    return Ok(());
                }
            }
        }
    }

    pub(super) fn any_in_flight(&self) -> bool {
        !self.live.is_empty() || !closure::in_flight(self.run.fold()).is_empty()
    }

    pub(super) fn abandoning(&self) -> bool {
        self.in_verify
            .as_ref()
            .is_some_and(|(_, verification)| !verification.open_in(self.run))
    }

    pub(super) fn integrate(&mut self, candidate: CandidateRef) -> Result<bool, UpstrokeError> {
        let request = self.run.integration_request(&candidate)?;
        let stale = request.base_sha != request.authorized.head;
        self.gate.mode = GateMode::Closed;
        if stale && self.gate.live() > 0 {
            return Ok(false);
        }
        let key = candidate.key;
        self.run.reserve_integration(key)?;
        let manager = self.seams.manager;
        let terminal = integrate::integrate(&mut DrivenJournal(self), manager, &request);
        if self.run.stopped().is_none() {
            if let (Some(charged), Err(ended)) = (self.take_verification_charge(), &terminal) {
                if let Err(append) = self.run.record_charged(charged, self.seams, self.hooks) {
                    self.supersede(super::super::run::superseded, append, Some(ended));
                }
            }
        }
        let settled = self.run.integration_settled(key, terminal);
        let abandoned = self.abandoned.take() == Some(request.sequence);
        if settled.is_err() && abandoned && self.interrupt.is_none() {
            let seams = self.seams;
            super::super::run::settle_cancelled_verification(self, seams, request.sequence)?;
        }
        self.open_gate();
        match settled {
            Ok(_) => Ok(true),
            Err(_) if self.interrupt.is_some() => Ok(false),
            Err(_) if abandoned => Ok(true),
            Err(error) => Err(error),
        }
    }

    pub(super) fn open_gate(&mut self) {
        if self.interrupt.is_some() || self.in_verify.is_some() {
            return;
        }
        self.gate.mode = GateMode::Open;
        self.grant_snapshots();
    }

    pub(super) fn grant_snapshots(&mut self) {
        for (pipeline, reply) in self.gate.take_granted() {
            if !self.receives(pipeline) {
                self.gate.end(pipeline);
                let _ = reply.send(Err(UpstrokeError::Refused {
                    message: format!(
                        "pipeline {} is cancelled, serves an identity the fold no longer holds \
                         open, or is ending with the command (an interrupt is recorded, or the \
                         fold records a halt), so the snapshot it waited for was not granted",
                        pipeline.0
                    ),
                }));
                self.set_busy(pipeline, Busy::Running);
            } else if reply.send(Ok(())).is_ok() {
                self.set_busy(pipeline, Busy::Running);
            } else {
                self.gate.end(pipeline);
            }
        }
    }

    pub(super) fn idle(&mut self) -> Result<Progress, UpstrokeError> {
        match self.run.admitted()? {
            Admitted::Backoff => self.run.back_off(self.seams, self.hooks),
            Admitted::HardBlock { questions } => {
                let seams = self.seams;
                super::super::run::hard_block(self, seams, &questions)
            }
            Admitted::Closure(_) => {
                let seams = self.seams;
                super::super::run::close_run(self, seams, &closure::Cancelled::none())
            }
            other => Err(UpstrokeError::Refused {
                message: format!(
                    "no pipeline is live and selection admitted {other:?}, which the admission \
                     pass takes before the coordinator is idle; nothing was appended"
                ),
            }),
        }
    }

    pub(super) fn next_pipeline(&mut self) -> PipelineId {
        self.next = self.next.saturating_add(1);
        PipelineId(self.next)
    }

    pub(super) fn client(&self, pipeline: PipelineId, gated: bool) -> Client {
        Client {
            pipeline,
            outbox: self.outbox.clone(),
            gated,
        }
    }

    pub(super) fn spawn_attempt(&mut self, job: AttemptJob) {
        let pipeline = self.next_pipeline();
        let identity = Identity::Attempt {
            key: job.key,
            generation: job.generation,
            attempt: job.plan.attempt,
        };
        let cancel = Cancellation::new();
        let standing = Standing::of(self.run.fold(), &job.identities().worker());
        let carried = Carried::new(cancel.clone(), self.leases.clone());
        let client = self.client(pipeline, true);
        let seams = self.pipelines.clone();
        let mut hooks = (self.pipelines.hooks)();
        let owned = job.clone();
        let sent = identity.clone();
        self.live.insert(
            pipeline,
            Live {
                identity,
                cancel,
                cancelled: false,
                busy: Busy::Running,
                running: None,
                job: Some(job),
            },
        );
        let handle = self.runtime.spawn_blocking(move || {
            let mut spend = AttemptSpend::default();
            let outcome = std::panic::catch_unwind(AssertUnwindSafe(|| {
                let mut work = Work {
                    manager: &seams.manager,
                    hooks: &mut *hooks,
                    runner: &*seams.runner,
                    standing,
                    registrar: &client,
                    carried: &carried,
                    adapters: &*seams.adapters,
                    paths: &seams.paths,
                    plans: &*seams.plans,
                    reviews: &*seams.reviews,
                    input_policy: &*seams.input_policy,
                };
                attempt_body(&mut work, &owned, &mut spend)
            }))
            .unwrap_or_else(|panic| Err(panicked(panic.as_ref())));
            client.send(ToCoordinator::Judged {
                pipeline,
                identity: sent,
                outcome: outcome.map(Box::new),
                charged: spend,
            });
        });
        self.handles.push(handle);
    }

    pub(super) fn spawn_verification(&mut self, job: VerificationJob) -> PipelineId {
        let pipeline = self.next_pipeline();
        let identity = Identity::Verification {
            sequence: job.sequence,
            candidate: job.candidate.clone(),
        };
        let cancel = Cancellation::new();
        let standing = Standing::of(
            self.run.fold(),
            &SequenceIdentities::new(job.sequence).gate(0, 0),
        );
        let carried = Carried::new(cancel.clone(), self.leases.clone());
        let client = self.client(pipeline, false);
        let seams = self.pipelines.clone();
        let mut hooks = (self.pipelines.hooks)();
        let sent = identity.clone();
        self.live.insert(
            pipeline,
            Live {
                identity,
                cancel,
                cancelled: false,
                busy: Busy::Running,
                running: None,
                job: None,
            },
        );
        let handle = self.runtime.spawn_blocking(move || {
            let mut account = SpendAccount::default();
            let outcome = std::panic::catch_unwind(AssertUnwindSafe(|| {
                let mut work = Work {
                    manager: &seams.manager,
                    hooks: &mut *hooks,
                    runner: &*seams.runner,
                    standing,
                    registrar: &client,
                    carried: &carried,
                    adapters: &*seams.adapters,
                    paths: &seams.paths,
                    plans: &*seams.plans,
                    reviews: &*seams.reviews,
                    input_policy: &*seams.input_policy,
                };
                verification_body(&mut work, &job, &mut account)
            }))
            .unwrap_or_else(|panic| Err(JudgeError::Other(panicked(panic.as_ref()))));
            client.send(ToCoordinator::Verified {
                pipeline,
                identity: sent,
                outcome: Box::new(outcome),
                charged: account.into_passes(),
            });
        });
        self.handles.push(handle);
        pipeline
    }

    pub(super) fn verify_concurrently(
        &mut self,
        request: &VerifyRequest<'_>,
    ) -> Result<Verified, UpstrokeError> {
        if self.in_verify.is_some() {
            return Err(UpstrokeError::Refused {
                message: format!(
                    "the verification of sequence {} was asked for inside another \
                     verification; one transaction is open at a time, so nothing was spawned",
                    request.sequence.0
                ),
            });
        }
        // Nothing has read the signal since the last `Before`, and a merge check's pipeline adds
        // its snapshot before it asks the coordinator for anything.
        self.heed_stop();
        if let Some(interrupt) = &self.interrupt {
            return Err(UpstrokeError::Refused {
                message: format!(
                    "the verification of sequence {} met {} before its pipeline was spawned, so \
                     nothing was spawned",
                    request.sequence.0,
                    interrupt.describe()
                ),
            });
        }
        let job = self.run.verification_job(request)?;
        let key = request.candidate.key;
        let sequence = request.sequence;
        let verification = Identity::Verification {
            sequence,
            candidate: request.candidate.clone(),
        };
        let pipeline = self.spawn_verification(job);
        self.in_verify = Some((pipeline, verification.clone()));
        self.arrived = None;
        self.gate.mode = GateMode::Verifying { granting: true };
        self.grant_snapshots();
        let ended = loop {
            if let Err(error) = self.admit() {
                self.fail(error);
            }
            if self.interrupt.is_some() {
                break VerifyEnd::Interrupted;
            }
            if !verification.open_in(self.run) {
                if !self.live.contains_key(&pipeline) {
                    break VerifyEnd::Abandoned;
                }
            } else if self.arrived.is_some() {
                self.gate.mode = GateMode::Verifying { granting: false };
                if self.gate.live() == 0 {
                    break VerifyEnd::Arrived;
                }
            }
            self.receive_one();
        };
        self.in_verify = None;
        self.gate.mode = GateMode::Closed;
        let arrived = self.arrived.take();
        match (ended, arrived) {
            (VerifyEnd::Arrived, Some(verified)) => Ok(verified),
            (VerifyEnd::Abandoned, _) => {
                self.abandoned = Some(sequence);
                let message = format!(
                    "the verification of sequence {} of task {key} was cancelled: a decline, or \
                     a failed settlement, failed its lineage, so the fold holds its transaction \
                     only until its one terminal, `merge_verification_interrupted`, which is \
                     appended once its pipeline has ended; the pipeline was stopped and its late \
                     result discarded, and the coordinator records first the review passes it \
                     charged, if any (`merge_verification_charged`)",
                    sequence.0
                );
                self.run.warn(message.clone());
                Err(UpstrokeError::Refused { message })
            }
            (VerifyEnd::Arrived | VerifyEnd::Interrupted, _) => {
                self.cancelled_work.sequence(sequence);
                Err(UpstrokeError::Refused {
                    message: format!(
                        "the verification of sequence {} of task {key} was interrupted by {}; its \
                         pipeline was cancelled, no terminal is appended for it here, and the \
                         coordinator records the review passes it charged, if any \
                         (`merge_verification_charged`), before the command ends",
                        sequence.0,
                        self.interrupt
                            .as_ref()
                            .map_or("the coordinator", Interrupt::describe)
                    ),
                })
            }
        }
    }
}
