use std::cell::RefCell;

use crate::agent::AdapterSource;
use crate::agent::proc::ProcessOutput;
use crate::engine::attempt::review_failure;
use crate::error::UpstrokeError;
use crate::gates::GateFailure;
use crate::ladder::AttemptFailure;
use crate::review;
use crate::rundir::RunPaths;
use crate::runner::{
    InvocationId, Runner, RunnerError, RunnerRequest, gate_request, worker_request,
};
use crate::workspace_manager::{ObjectId, Snapshot, SnapshotInput, SnapshotName, WorkspaceManager};

use super::super::identity::{
    AttemptIdentities, InvocationEnd, SequenceIdentities, SlotPair, is_slotted,
};
use super::super::preflight::{Carried, Registering, Registrar, Slots};
use super::super::seams::TopologyHooks;
use super::super::select::Standing;
use super::types::{
    AttemptPlan, AttemptRun, GatePlan, ReviewAccount, ReviewInputs, ReviewPasses, ReviewerPlan,
};
use super::{AttemptSite, Judgement, Judging, Verdict, captured_object_id};

mod links;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SnapshotOf {
    Tree {
        tree: ObjectId,
        parent: ObjectId,
    },
    Commit {
        commit: ObjectId,
        /// The commit the change is judged against. It does not go into the snapshot, and it is
        /// `commit` itself where the head holds the change already.
        onto: ObjectId,
    },
}

impl SnapshotOf {
    fn input(&self) -> SnapshotInput {
        match self {
            Self::Tree { tree, parent } => SnapshotInput::Tree {
                tree: tree.clone(),
                parent: parent.clone(),
            },
            Self::Commit { commit, onto: _ } => SnapshotInput::Commit(commit.clone()),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JudgeNames {
    Attempt {
        key: u32,
        generation: u32,
        attempt: u32,
    },
    Integration {
        sequence: u64,
    },
}

impl JudgeNames {
    fn gates(self) -> SnapshotName {
        match self {
            Self::Attempt {
                key,
                generation,
                attempt,
            } => SnapshotName::gates(key, generation, attempt),
            Self::Integration { sequence } => SnapshotName::integration(sequence),
        }
    }

    fn review(self, pass: u32) -> SnapshotName {
        match self {
            Self::Attempt {
                key,
                generation,
                attempt,
            } => SnapshotName::review(key, generation, attempt, pass),
            Self::Integration { sequence } => SnapshotName::integration_review(sequence, pass),
        }
    }

    #[must_use]
    pub fn owns(self, name: &SnapshotName) -> bool {
        if *name == self.gates() {
            return true;
        }
        let first = self.review(0);
        let Some(stem) = first.as_str().strip_suffix('0') else {
            return false;
        };
        name.as_str()
            .strip_prefix(stem)
            .is_some_and(|pass| !pass.is_empty() && pass.bytes().all(|byte| byte.is_ascii_digit()))
    }

    const fn gated(self) -> bool {
        matches!(self, Self::Attempt { .. })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JudgeIdentities {
    Attempt(AttemptIdentities),
    Sequence(SequenceIdentities),
}

impl JudgeIdentities {
    fn gate(self, gate: u32, ordinal: u32) -> InvocationId {
        match self {
            Self::Attempt(ids) => ids.gate(gate, ordinal),
            Self::Sequence(ids) => ids.gate(gate, ordinal),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SnapshotDisposal {
    AsEachRoleFinishes,
    AfterTheTerminal,
}

pub struct Subject<'s> {
    pub snapshot: SnapshotOf,
    pub disposal: SnapshotDisposal,
    pub names: JudgeNames,
    pub identities: JudgeIdentities,
    pub stem: String,
    pub gates: &'s [GatePlan],
    pub reviewers: &'s [ReviewerPlan],
    pub inputs: &'s ReviewInputs,
    pub prior_failure: Option<AttemptFailure>,
    pub invocations: &'s dyn Fn(u32) -> review::ReviewInvocations,
}

#[derive(Debug, thiserror::Error)]
pub enum JudgeError {
    #[error(transparent)]
    Runner(RunnerError),
    #[error(transparent)]
    Other(UpstrokeError),
}

impl From<JudgeError> for UpstrokeError {
    fn from(error: JudgeError) -> Self {
        match error {
            JudgeError::Runner(error) => error.into(),
            JudgeError::Other(error) => error,
        }
    }
}

pub struct Judge<'a> {
    pub manager: &'a WorkspaceManager,
    pub hooks: &'a mut dyn TopologyHooks,
    pub runner: &'a dyn Runner,
    pub standing: Standing,
    pub registrar: &'a dyn Registrar,
    pub carried: &'a Carried,
    pub adapters: &'a dyn AdapterSource,
    pub paths: &'a RunPaths,
    pub reviews: &'a dyn ReviewPasses,
}

impl Judge<'_> {
    pub fn run_worker(
        &mut self,
        site: AttemptSite<'_>,
        plan: &AttemptPlan,
    ) -> Result<AttemptRun, UpstrokeError> {
        let identities = AttemptIdentities::new(site.key, site.generation, plan.attempt);
        let invocation = identities.worker();
        let request = worker_request(
            plan.worker.clone(),
            site.worktree.to_path_buf(),
            plan.agent.clone(),
            plan.worker_timeout,
            invocation,
        );
        let request = match &plan.credential_profile {
            Some(profile) => request.with_credential_profile(profile.clone()),
            None => request,
        };
        let worker = self.execute(&request, plan.pool.clone())?;
        let worker_common_dir = self.runner.composed_common_dir(&request);
        Ok(AttemptRun {
            identities,
            worker,
            worker_common_dir,
        })
    }

    pub fn judge_attempt(
        &mut self,
        site: AttemptSite<'_>,
        plan: &AttemptPlan,
        judging: Judging<'_>,
        inputs: &ReviewInputs,
        invocations: &dyn Fn(u32) -> review::ReviewInvocations,
        account: &mut dyn ReviewAccount,
    ) -> Result<Judgement, UpstrokeError> {
        let Judging {
            run,
            capture,
            assessed,
        } = judging;
        let subject = Subject {
            snapshot: SnapshotOf::Tree {
                tree: captured_object_id("`git write-tree`", capture.tree.clone())?,
                parent: captured_object_id("the recorded base commit", capture.parent.clone())?,
            },
            disposal: SnapshotDisposal::AsEachRoleFinishes,
            names: JudgeNames::Attempt {
                key: site.key.0,
                generation: site.generation.0,
                attempt: plan.attempt.0,
            },
            identities: JudgeIdentities::Attempt(run.identities),
            stem: format!("{}-{}", inputs.stem, plan.attempt.0),
            gates: &plan.gates,
            reviewers: &plan.reviewers,
            inputs,
            prior_failure: assessed.failure.clone(),
            invocations,
        };
        if assessed.failure.is_some() {
            if let super::super::dispatch::Whole::No(found) =
                super::super::dispatch::registration_whole_under(
                    site.worktree,
                    self.manager.common_git_dir(),
                    &[
                        self.manager.composed_common_dir(site.worktree),
                        run.worker_common_dir.clone(),
                    ],
                )
            {
                return Err(super::super::dispatch::read_refused(
                    site.worktree,
                    "the attempt's assessed failure",
                    &found,
                ));
            }
        }
        Ok(self.judge(&subject, account)?)
    }

    pub fn judge(
        &mut self,
        subject: &Subject<'_>,
        account: &mut dyn ReviewAccount,
    ) -> Result<Judgement, JudgeError> {
        let mut failure = subject.prior_failure.clone();
        let mut gates = Vec::with_capacity(subject.gates.len());
        if !subject.gates.is_empty() && failure.is_none() {
            let snapshot = self
                .snapshot(subject.names, subject.names.gates(), &subject.snapshot)
                .map_err(JudgeError::Other)?;
            let mut composed = Vec::with_capacity(subject.gates.len());
            failure = self
                .link_failure(subject, &snapshot)
                .map_err(JudgeError::Other)?;
            for (index, gate) in subject.gates.iter().enumerate() {
                if failure.is_some() {
                    break;
                }
                let invocation = subject
                    .identities
                    .gate(u32::try_from(index).unwrap_or(u32::MAX), 0);
                let request = gate_request(
                    gate.command.clone(),
                    snapshot.path().to_path_buf(),
                    gate.timeout,
                    invocation,
                );
                let reported = self.runner.composed_common_dir(&request);
                let verdict = match self.verdict(&request, None) {
                    Ok(verdict) => verdict,
                    Err(JudgeError::Runner(error))
                        if !error.is_cancelled() && !error.fate.is_unresolved() =>
                    {
                        if let super::super::dispatch::Whole::No(found) =
                            super::super::dispatch::registration_whole(
                                snapshot.path(),
                                self.manager.common_git_dir(),
                                &reported,
                            )
                        {
                            return Err(JudgeError::Other(super::super::dispatch::read_refused(
                                snapshot.path(),
                                &format!("gate `{}`'s run, which failed ({error})", gate.name),
                                &found,
                            )));
                        }
                        return Err(JudgeError::Runner(error));
                    }
                    Err(error) => return Err(error),
                };
                let refused = !verdict.passed();
                if refused && failure.is_none() {
                    failure = Some(crate::engine::classify::gate_failure(&GateFailure {
                        gate: gate.name.clone(),
                        summary: format!(
                            "exit {}{}{}",
                            verdict
                                .code
                                .map_or_else(|| "signal".to_owned(), |code| code.to_string()),
                            if verdict.timed_out {
                                " (timed out)"
                            } else {
                                ""
                            },
                            if verdict.output_limited {
                                " (output truncated)"
                            } else {
                                ""
                            }
                        ),
                        log_tail: crate::util::tail(
                            &verdict.log,
                            crate::gates::FEEDBACK_TAIL_BYTES,
                        ),
                    }));
                }
                gates.push(verdict);
                composed.push(reported);
                if refused {
                    break;
                }
            }
            // No gate ran, so none reported a common directory, and an empty list reads as an
            // unknown one.
            if composed.is_empty() {
                composed.push(self.manager.composed_common_dir(snapshot.path()));
            }
            if let super::super::dispatch::Whole::No(found) =
                super::super::dispatch::registration_whole_under(
                    snapshot.path(),
                    self.manager.common_git_dir(),
                    &composed,
                )
            {
                return Err(JudgeError::Other(super::super::dispatch::read_refused(
                    snapshot.path(),
                    "the gates' verdicts",
                    &found,
                )));
            }
            if subject.disposal == SnapshotDisposal::AsEachRoleFinishes {
                self.release(subject.names, &snapshot)
                    .map_err(JudgeError::Other)?;
            }
        }

        let mut reviews = Vec::with_capacity(subject.reviewers.len());
        for (index, reviewer) in subject.reviewers.iter().enumerate() {
            if failure.is_some() {
                break;
            }
            let pass = u32::try_from(index).unwrap_or(u32::MAX);
            let snapshot = self
                .snapshot(subject.names, subject.names.review(pass), &subject.snapshot)
                .map_err(JudgeError::Other)?;
            let adapter = self.adapters.get(reviewer.agent.as_str()).ok_or_else(|| {
                JudgeError::Other(UpstrokeError::Refused {
                    message: format!(
                        "review pass {pass} is bound to agent `{}` and no adapter answers to that \
                         name; pre-flight probed the agents this run recorded and this is not one \
                         of them",
                        reviewer.agent.as_str()
                    ),
                })
            })?;
            // Read before the pass starts. `record_of` runs between a reply's price and its charge,
            // where a panic in the adapter would lose the price, so it does not call the adapter.
            let adapter_id = adapter.id();
            let inputs = subject.inputs;
            let record_of = |cost_usd: Option<f64>, unavailable: bool, failed: bool| {
                super::super::super::classify::ReviewPassFacts {
                    pass: reviewer.lens.name(),
                    agent: &reviewer.profile.agent,
                    model: &reviewer.profile.model,
                    adapter: adapter_id,
                    preflight_cli_version: reviewer.preflight_cli_version.clone(),
                    effort: reviewer.profile.effort,
                    pool: crate::engine::attempt::pool_option(&reviewer.profile.pool),
                    cost_usd,
                    unavailable,
                    failed,
                }
                .record()
            };
            let (outcome, through_the_pair, composed) = {
                // While the pass runs, it is charged as one without a verdict, so the account
                // has what its replies cost also when it ends in an error or a panic.
                let running = RefCell::new(&mut *account);
                let spent = |so_far: Option<f64>| {
                    let record = record_of(so_far, true, true);
                    running.borrow_mut().charge_so_far(&record);
                };
                let registering = Registering::new(
                    self.runner,
                    self.registrar,
                    Slots::Pipeline {
                        standing: self.standing,
                        pool: crate::engine::attempt::pool_option(&reviewer.profile.pool),
                    },
                )
                .carrying(self.carried);
                let outcome = self.reviews.run(
                    &review::ReviewCx {
                        adapter,
                        profile: reviewer.profile.clone(),
                        lens: reviewer.lens,
                        task: review::ReviewSubject {
                            title: &inputs.title,
                            body: &inputs.body,
                            acceptance: &inputs.acceptance,
                        },
                        diff: &inputs.diff,
                        artifacts: &inputs.artifacts,
                        decisions: &inputs.decisions,
                        workspace: snapshot.path(),
                        settings_dir: &self.paths.settings(),
                        reviews_dir: &self.paths.reviews(),
                        stem: subject.stem.clone(),
                        timeout: reviewer.timeout,
                        spent: Some(&spent),
                    },
                    &registering,
                    &(subject.invocations)(pass),
                );
                let through_the_pair = registering.completed();
                (outcome, through_the_pair, registering.into_composed())
            };
            let outcome = outcome.map_err(JudgeError::Other)?;

            let unavailable = matches!(outcome.result, review::ReviewResult::Unavailable { .. });
            let cost_usd = outcome.cost_usd;
            let invocations = outcome.invocations;
            failure = review_failure(outcome.result, outcome.never_started);
            let record = record_of(cost_usd, unavailable, failure.is_some());
            account.charge(&record);
            reviews.push(record);

            if invocations != through_the_pair {
                return Err(JudgeError::Other(UpstrokeError::Refused {
                    message: format!(
                        "review pass {pass} reports {invocations} process(es) and \
                         {through_the_pair} ran through the slot pair it was handed: \
                         `permits.agent_pool_slots` gives every review_pass and review_reask its \
                         atomic `{{agent, pool?}}` pair, so a process the broker did not register \
                         ran outside it"
                    ),
                }));
            }

            let composed = if composed.is_empty() {
                vec![self.manager.composed_common_dir(snapshot.path())]
            } else {
                composed
            };
            if let super::super::dispatch::Whole::No(found) =
                super::super::dispatch::registration_whole_under(
                    snapshot.path(),
                    self.manager.common_git_dir(),
                    &composed,
                )
            {
                return Err(JudgeError::Other(super::super::dispatch::read_refused(
                    snapshot.path(),
                    &format!("the verdict of review pass {pass}"),
                    &found,
                )));
            }

            if subject.disposal == SnapshotDisposal::AsEachRoleFinishes {
                self.release(subject.names, &snapshot)
                    .map_err(JudgeError::Other)?;
            }
        }

        Ok(Judgement {
            gates,
            reviews,
            failure,
        })
    }

    /// The failure of the first gate, which then does not run, when a link in the checkout at
    /// `snapshot` leads out by the change or is not sure to stay: a gate that followed it could
    /// leave the change.
    fn link_failure(
        &mut self,
        subject: &Subject<'_>,
        snapshot: &Snapshot,
    ) -> Result<Option<AttemptFailure>, UpstrokeError> {
        let Some(first) = subject.gates.first() else {
            return Ok(None);
        };
        let base = match &subject.snapshot {
            SnapshotOf::Tree { parent, .. } => parent,
            SnapshotOf::Commit { onto, .. } => onto,
        };
        let (changed, edited) = self.manager.changed_paths_pausing(
            self.hooks.effects(),
            snapshot.slot(),
            base.as_str(),
        )?;
        let failure = links::failure(&first.name, snapshot.path(), &changed, &edited)?;
        Ok(failure.as_ref().map(crate::engine::classify::gate_failure))
    }

    fn snapshot(
        &mut self,
        names: JudgeNames,
        name: SnapshotName,
        of: &SnapshotOf,
    ) -> Result<Snapshot, UpstrokeError> {
        if names.gated() {
            self.registrar.snapshot_begin()?;
        }
        self.manager
            .add_snapshot(self.hooks.effects(), &name, &of.input())
    }

    fn release(&mut self, names: JudgeNames, snapshot: &Snapshot) -> Result<(), UpstrokeError> {
        self.manager
            .remove_snapshot(self.hooks.effects(), snapshot)?;
        if names.gated() {
            self.registrar.snapshot_end();
        }
        Ok(())
    }

    /// Admit the invocation through the judge's registrar — with its slot pair
    /// if slotted — run it, and report how it ended: completed or cancelled
    /// releases the pair, or failed with its process unresolved, which keeps
    /// the registration running and its pair held until this process exits.
    /// `ProcessFate::Unresolved` settles nothing: `InvocationLedger::end` keeps
    /// the registration running and its pair held until this process exits.
    // Every invocation is admitted by the registrar before it runs and ended
    // through it exactly once after the Runner returns: the synchronous
    // registrar grants a pair at once or refuses (R-O), a pipeline's waits for
    // the coordinator's grant. The call carries the pipeline's cancellation and
    // cleanup-lease paths (the defaults when nothing is carried).
    pub fn execute(
        &mut self,
        request: &RunnerRequest,
        pool: Option<String>,
    ) -> Result<ProcessOutput, UpstrokeError> {
        self.execute_typed(request, pool).map_err(Into::into)
    }

    fn execute_typed(
        &mut self,
        request: &RunnerRequest,
        pool: Option<String>,
    ) -> Result<ProcessOutput, JudgeError> {
        let slots = self.pair_for(request, pool).map_err(JudgeError::Other)?;
        self.registrar
            .admit(&request.invocation, slots)
            .map_err(JudgeError::Other)?;
        let outcome = self.runner.run_blocking_with(request, self.carried.call());
        self.registrar
            .ended(&request.invocation, InvocationEnd::of(&outcome))
            .map_err(JudgeError::Other)?;
        outcome.map_err(JudgeError::Runner)
    }

    fn pair_for(
        &self,
        request: &RunnerRequest,
        pool: Option<String>,
    ) -> Result<Option<(SlotPair, Standing)>, UpstrokeError> {
        if !is_slotted(&request.invocation) {
            return Ok(None);
        }
        let agent = request
            .agent
            .as_ref()
            .ok_or_else(|| UpstrokeError::Refused {
                message: format!(
                    "`{}` is a slotted invocation and its request names no agent; the pair it \
                     would take is `{{agent, pool?}}` and there is no agent to key it by",
                    request.invocation
                ),
            })?;
        Ok(Some((
            SlotPair {
                agent: agent.as_str().to_owned(),
                pool,
            },
            self.standing,
        )))
    }

    fn verdict(
        &mut self,
        request: &RunnerRequest,
        pool: Option<String>,
    ) -> Result<Verdict, JudgeError> {
        let output = self.execute_typed(request, pool)?;
        Ok(Verdict {
            output_limited: output.output_limited,
            timed_out: output.timed_out,
            log: format!("{}{}", output.stdout, output.stderr),
            invocation: request.invocation.clone(),
            workspace: request.workspace.clone(),
            code: output.code,
        })
    }
}
