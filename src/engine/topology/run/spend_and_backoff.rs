use super::*;

impl TopologyRun {
    /// Whether dispatching `key` now would start an attempt on a frontier rung its ladder
    /// reached from a cheaper one, which `ask_before.frontier_escalation_over_usd` holds until a
    /// person approves it: no attempt has run on that rung yet, the run's reported spend has
    /// reached the threshold, and no answer since the escalation approved it. The sequential
    /// engine's `should_approve_spend`, asked before the dispatch rather than at the
    /// settlement, so that a log that ends between the escalation and its question still asks.
    pub(super) fn spend_unapproved(&self, key: TaskKey) -> Result<bool, UpstrokeError> {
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
    pub(in crate::engine::topology) fn ask_to_approve_spend(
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

    pub(in crate::engine::topology) fn offer_amendment(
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

    pub(in crate::engine::topology) fn cleanup_scope(&self) -> crate::rundir::CleanupScope {
        self.handle.cleanup_scope()
    }

    pub(in crate::engine::topology) fn exceed_budget(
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

    pub(in crate::engine::topology) fn back_off(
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

    pub(super) fn awaited_reset(
        &self,
        now_unix: u64,
        plans: &dyn AttemptPlans,
    ) -> Option<AwaitedReset> {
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

    pub(super) fn held_unspent(&self) -> BTreeMap<String, Option<String>> {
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
}
