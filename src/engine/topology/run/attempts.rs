use super::*;

impl TopologyRun {
    pub(super) fn first_attempt(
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

    pub(super) fn judge_inline(
        &mut self,
        job: &AttemptJob,
        spend: &mut AttemptSpend,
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
        attempt_body(&mut work, job, spend)
    }

    /// Ends the width-one attempt that came to `settled`. The event that settled an attempt
    /// carries its spend; one that ended in an error has its charge recorded before the step
    /// returns that error. A failed append of the charge ends the step instead, and the
    /// attempt's error is kept as a warning.
    pub(super) fn attempt_ended(
        &mut self,
        job: &AttemptJob,
        spend: &AttemptSpend,
        settled: Result<Progress, UpstrokeError>,
        seams: &RunSeams<'_>,
        hooks: &mut dyn TopologyHooks,
    ) -> Result<Progress, UpstrokeError> {
        let ended = match settled {
            Err(ended) => ended,
            settled => return settled,
        };
        let Some(charged) = spend.charge(job.key, job.generation, job.plan.attempt) else {
            return Err(ended);
        };
        match self.record_attempt_charged_past_the_stop(charged, seams, hooks) {
            Ok(()) => Err(ended),
            Err(append) => {
                self.warn(superseded_attempt(&ended.to_string()));
                Err(append)
            }
        }
    }

    pub(super) fn dispatch_inputs(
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

    pub(super) fn reserve_dispatch(&mut self, key: TaskKey) -> Result<(), UpstrokeError> {
        self.broker.reserve(
            &Entitlements::of(&self.handle.fold),
            key,
            ReservationKind::Dispatch,
        )
    }

    pub(super) fn dispatch_settled(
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

    pub(super) fn retry_request(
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

    pub(super) fn retry_started(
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

    pub(super) fn retry_closed(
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

    pub(super) fn another_pool_can_serve(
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

    pub(super) fn judged_tree(
        &self,
        site: AttemptSite<'_>,
        plan: &super::super::attempt::AttemptPlan,
        capture: &super::super::attempt::Capture,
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

    pub(super) fn record_promoted(&mut self, key: TaskKey, record: &AttemptRecord) {
        self.brief.record(key, record);
        crate::capacity::retire_served_pools(&mut self.exhausted_pools, record);
    }
}
