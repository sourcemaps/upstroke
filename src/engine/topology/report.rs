mod ledger;
mod types;

use self::ledger::{identity_text, ran_no_review, runner_kind, runner_policy, state_name};
pub use self::ledger::{integration_ledger, outcome_label};
#[cfg_attr(
    not(test),
    expect(
        unused_imports,
        reason = "re-exported for crate::engine::topology::report::LedgerRow API preservation"
    )
)]
pub use self::types::LedgerRow;
pub use self::types::{
    GenerationProjection, LineageProjection, QuestionProjection, QueueProjection,
    RetainedCandidate, TaskLineage, TaskProjection, TopologyReport, TransactionProjection,
};

use sha2::{Digest, Sha256};

use crate::error::UpstrokeError;
use crate::events::RunOutcome;
use crate::topology::events::{TopologyEvent, TopologyEventBody};
use crate::topology::fold::{
    GenerationClass, QuestionOrigin, TaskState, TopologyFold, TransactionClass,
};
use crate::topology::leases::LeaseOwner;
use crate::topology::schema::TOPOLOGY_SCHEMA;
use crate::util::terminal::TerminalLines;

use super::candidate::candidates_ref;

impl TopologyReport {
    pub fn derive(
        run_id: &str,
        fold: &TopologyFold,
        events: &[TopologyEvent],
    ) -> Result<Self, UpstrokeError> {
        let started = fold.started().ok_or_else(|| UpstrokeError::Refused {
            message: format!("run `{run_id}` has not started, so there is nothing to report"),
        })?;
        if started.run_id != run_id {
            return Err(UpstrokeError::Refused {
                message: format!(
                    "the fold belongs to run `{}` and the report was asked for `{run_id}`",
                    started.run_id
                ),
            });
        }
        let registry = fold.registry().ok_or_else(|| UpstrokeError::Refused {
            message: format!("run `{run_id}` has no frozen registry"),
        })?;
        let outcome = fold.finished().cloned();
        let leases = fold.leases();

        let mut tasks = Vec::with_capacity(registry.len());
        let mut retained_candidates = Vec::new();
        for entry in registry.entries() {
            let key = entry.key;
            let Some(task) = fold.task(key) else {
                continue;
            };
            let generations = task
                .generations
                .iter()
                .map(|generation| {
                    let (class, retained_session, retained_incarnation) = match &generation.class {
                        GenerationClass::OpenNoAttempt => ("open_no_attempt", None, None),
                        GenerationClass::InFlight { .. } => ("in_flight", None, None),
                        GenerationClass::RetainedIdle {
                            session,
                            incarnation,
                        } => (
                            "retained_idle",
                            Some(session.0.clone()),
                            Some(incarnation.0),
                        ),
                        GenerationClass::Promoting => ("promoting", None, None),
                        GenerationClass::Closed => ("closed", None, None),
                    };
                    let candidate = generation
                        .candidate
                        .as_ref()
                        .map(|prepared| prepared.candidate.clone());
                    if let Some(candidate) = &candidate {
                        if outcome != Some(RunOutcome::Complete) {
                            retained_candidates.push(RetainedCandidate {
                                key: key.0,
                                generation: generation.id.0,
                                candidates_ref: candidates_ref(run_id, key, generation.id).0,
                                commit_sha: candidate.commit_sha.0.clone(),
                            });
                        }
                    }
                    GenerationProjection {
                        id: generation.id.0,
                        class: class.to_owned(),
                        retained_session,
                        retained_incarnation,
                        base_sha: generation.base_sha.0.clone(),
                        attempts: generation.attempts,
                        candidate,
                        holds_generation_lease: leases.is_some_and(|table| {
                            table.holds(LeaseOwner::Generation {
                                key,
                                generation: generation.id,
                            })
                        }),
                        holds_candidate_lease: leases.is_some_and(|table| {
                            table.holds(LeaseOwner::Candidate {
                                key,
                                generation: generation.id,
                            })
                        }),
                    }
                })
                .collect();
            tasks.push(TaskProjection {
                key: key.0,
                display_id: entry.display_id.as_str().to_owned(),
                origin: match entry.origin {
                    crate::topology::registry::Origin::Original => "original",
                    crate::topology::registry::Origin::MergeRepair => "merge_repair",
                }
                .to_owned(),
                lineage: entry.lineage.as_ref().map(|lineage| TaskLineage {
                    root: lineage.root.0,
                    parent: lineage.parent.0,
                    index: lineage.index,
                }),
                lineage_root: entry.lineage.as_ref().map(|lineage| lineage.root.0),
                state: state_name(task.state).to_owned(),
                rung: task.rung,
                attempts_on_rung: task.attempts_on_rung,
                defers: task.defers,
                binding_override: fold.binding_override(key).cloned(),
                generations,
            });
        }

        let queue = fold
            .queue()
            .map(|queue| {
                queue
                    .entries()
                    .iter()
                    .map(|entry| QueueProjection {
                        candidate: entry.candidate.clone(),
                        paths: entry.paths.clone(),
                        lineage_root: entry.lineage_root.map(|root| root.0),
                        verification_deferred: entry.verification_deferred,
                        defers: entry.defers,
                        sequence: entry.sequence.map(|sequence| sequence.0),
                    })
                    .collect()
            })
            .unwrap_or_default();

        let lineages = leases
            .map(|table| {
                table
                    .lineages()
                    .iter()
                    .map(|lease| LineageProjection {
                        root: lease.root.0,
                        paths: lease.paths.clone(),
                        age: lease.age,
                    })
                    .collect()
            })
            .unwrap_or_default();

        let open_questions = fold
            .open_questions()
            .map(|questions| {
                questions
                    .values()
                    .map(|open| QuestionProjection {
                        question: open.question.clone(),
                        origin: match open.origin {
                            QuestionOrigin::VerificationPark => "verification_park".to_owned(),
                            QuestionOrigin::Admission => "admission".to_owned(),
                        },
                        binding: open.binding.clone(),
                    })
                    .collect()
            })
            .unwrap_or_default();

        let transaction = fold.transaction().map(|transaction| {
            let (class, expected_head, proposed_sha, disposition) = match &transaction.class {
                TransactionClass::VerificationStarted {
                    expected_head,
                    proposed_sha,
                    ..
                } => (
                    "verification_started",
                    expected_head.0.clone(),
                    proposed_sha.0.clone(),
                    None,
                ),
                TransactionClass::Prepared {
                    expected_head,
                    proposed_sha,
                    disposition,
                    ..
                } => (
                    "prepared",
                    expected_head.0.clone(),
                    proposed_sha.0.clone(),
                    Some(*disposition),
                ),
            };
            TransactionProjection {
                sequence: transaction.sequence.0,
                candidate: transaction.candidate.clone(),
                class: class.to_owned(),
                expected_head,
                proposed_sha,
                disposition,
            }
        });

        let incarnation = events
            .iter()
            .rev()
            .find_map(|event| match &event.body {
                TopologyEventBody::RunResumed { data } => Some(data.incarnation.0.clone()),
                _ => None,
            })
            .unwrap_or_else(|| started.incarnation.0.clone());

        let mut report = Self {
            schema: TOPOLOGY_SCHEMA,
            run_id: run_id.to_owned(),
            outcome,
            halted_at: fold.halted_at().map(|key| key.0),
            epoch: fold.epoch().map_or(0, |epoch| epoch.0),
            incarnation,
            runner: started.runner.clone(),
            budget_stop: fold.budget_stop(),
            tasks,
            queue,
            lineages,
            open_questions,
            transaction,
            retained_candidates,
            integration_ledger: integration_ledger(events),
            digest: String::new(),
        };
        report.digest = report.compute_digest()?;
        Ok(report)
    }

    pub fn compute_digest(&self) -> Result<String, UpstrokeError> {
        let mut undigested = self.clone();
        undigested.digest = String::new();
        let bytes = serde_json::to_vec(&undigested).map_err(|error| UpstrokeError::Parse {
            message: format!(
                "the report of run `{}` does not serialize: {error}",
                self.run_id
            ),
        })?;
        Ok(format!("{:x}", Sha256::digest(&bytes)))
    }

    #[must_use]
    pub fn is_fresh_against(&self, existing: &[u8]) -> bool {
        let Ok(existing) = serde_json::from_slice::<Self>(existing) else {
            return false;
        };
        existing.digest == self.digest
            && existing.compute_digest().ok().as_deref() == Some(self.digest.as_str())
            && existing.outcome == self.outcome
            && existing.runner == self.runner
    }

    #[must_use]
    pub fn render(&self) -> String {
        let mut out = TerminalLines::default();
        out.push(format_args!(
            "run {}: {} (epoch {}, incarnation {})",
            crate::util::terminal::display_run_id(&self.run_id),
            self.outcome
                .as_ref()
                .map_or_else(|| "in progress".to_owned(), outcome_label),
            self.epoch,
            self.incarnation
        ));
        match &self.runner.image {
            Some(image) => out.push(format_args!(
                "runner: {} ({}), image {} id {} digest {}",
                runner_kind(&self.runner),
                runner_policy(&self.runner),
                image.reference,
                image.id,
                image.digest.as_deref().unwrap_or("unknown")
            )),
            None => out.push(format_args!(
                "runner: {} ({}), no image",
                runner_kind(&self.runner),
                runner_policy(&self.runner)
            )),
        }
        if !self.runner.mounts.is_empty() {
            out.push(format_args!("runner mounts: {}", self.runner.mounts.len()));
            for mount in &self.runner.mounts {
                out.push(format_args!(
                    "  {} <- {} ({}, {})",
                    mount.target,
                    mount.source,
                    if mount.read_only {
                        "read-only"
                    } else {
                        "read-write"
                    },
                    identity_text(&mount.source_identity)
                ));
            }
        }
        if let Some(key) = self.halted_at {
            out.push(format_args!("halted at task {key}"));
        }
        if let Some(stop) = &self.budget_stop {
            out.push(format_args!(
                "budget stop: {} ceiling in epoch {}",
                stop.budget, stop.epoch.0
            ));
        }
        out.push(format_args!("tasks: {}", self.tasks.len()));
        for task in &self.tasks {
            out.push(format_args!(
                "  {} (k{}): {}, rung {}, {} attempt(s) on rung, {} deferral(s), {} generation(s){}{}",
                task.display_id,
                task.key,
                task.state,
                task.rung,
                task.attempts_on_rung,
                task.defers,
                task.generations.len(),
                task.lineage_root
                    .map_or_else(String::new, |root| format!(", lineage of k{root}")),
                task.binding_override
                    .as_ref()
                    .map_or_else(String::new, |binding| format!(
                        ", override {}/{}/{}",
                        binding.agent, binding.model, binding.effort
                    )),
            ));
        }
        if !self.queue.is_empty() {
            out.push(format_args!("queue: {} candidate(s)", self.queue.len()));
            for entry in &self.queue {
                out.push(format_args!(
                    "  k{} g{} {}{}",
                    entry.candidate.key.0,
                    entry.candidate.generation.0,
                    entry.candidate.commit_sha.0,
                    if entry.verification_deferred {
                        " (verification deferred)"
                    } else {
                        ""
                    }
                ));
            }
        }
        if !self.open_questions.is_empty() {
            out.push(format_args!(
                "open questions: {}",
                self.open_questions.len()
            ));
            for open in &self.open_questions {
                out.push(format_args!(
                    "  {} ({}) for task k{}",
                    open.question.id.0, open.origin, open.question.key.0
                ));
            }
        }
        if !self.retained_candidates.is_empty() {
            out.push(format_args!(
                "retained candidates refs: {}",
                self.retained_candidates.len()
            ));
            for retained in &self.retained_candidates {
                out.push(format_args!(
                    "  {} -> {}",
                    retained.candidates_ref, retained.commit_sha
                ));
            }
        }
        out.push(format_args!(
            "integration ledger: {} row(s)",
            self.integration_ledger.len()
        ));
        for row in &self.integration_ledger {
            out.push(format_args!(
                "  s{} k{} g{} {} expected {} proposed {} -> {} {} ({} review(s), cost {})",
                row.sequence,
                row.candidate.key.0,
                row.candidate.generation.0,
                row.basis,
                row.expected_head.as_deref().unwrap_or("-"),
                row.proposed_sha.as_deref().unwrap_or("-"),
                row.terminal,
                row.detail,
                row.reviews,
                match row.review_cost_usd {
                    Some(cost) if !row.review_cost_incomplete => format!("${cost:.4}"),
                    Some(cost) => format!("at least ${cost:.4} (?)"),
                    None if ran_no_review(row) => "none".to_owned(),
                    None => "? (unknown)".to_owned(),
                }
            ));
        }
        out.into_string()
    }
}

#[must_use]
pub fn merged_and_parked(fold: &TopologyFold) -> (u32, u32) {
    let Some(registry) = fold.registry() else {
        return (0, 0);
    };
    let mut merged = 0_u32;
    let mut parked = 0_u32;
    for entry in registry.entries() {
        match fold.task(entry.key).map(|task| task.state) {
            Some(TaskState::Merged) => merged = merged.saturating_add(1),
            Some(TaskState::AwaitingInput) => parked = parked.saturating_add(1),
            _ => {}
        }
    }
    (merged, parked)
}

pub fn topology_status(
    run_id: &str,
    prefix: &crate::events::log::StablePrefix,
) -> Result<TopologyReport, UpstrokeError> {
    TopologyReport::derive(run_id, prefix.fold(), prefix.events())
}
