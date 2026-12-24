#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

/// A charge for `attempt`, with no review pass: priced it is a charge the fold takes once for
/// the attempt in flight, and with no price it is the empty charge the fold always refuses.
pub(super) fn attempt_charged(
    key: TaskKey,
    generation: u32,
    attempt: AttemptNumber,
    cost_usd: Option<f64>,
) -> TopologyEvent {
    ev(TopologyEventBody::AttemptCharged {
        data: crate::topology::events::AttemptCharged {
            key,
            generation: GenerationId(generation),
            attempt,
            cost_usd,
            reviews: Vec::new(),
        },
    })
}

pub(super) fn classes(fold: &TopologyFold) -> Vec<Candidate> {
    let bounds = CensusBounds::default();
    let mut out = Vec::new();
    let sequence = fold.transaction().map_or_else(
        || fold.next_sequence().map_or(0, |next| next.0),
        |transaction| transaction.sequence.0,
    );
    let open_questions = fold.open_questions().map_or(0, BTreeMap::len);
    let may_ask = open_questions < usize::try_from(bounds.questions).unwrap_or(usize::MAX);
    let may_integrate = fold.transaction().is_some() || sequence < bounds.sequences;
    let epoch = fold.epoch().map_or(0, |epoch| epoch.0);
    let entries: Vec<crate::topology::registry::TaskEntry> = fold
        .registry()
        .map(|registry| registry.entries().to_vec())
        .unwrap_or_default();
    let repairs = entries
        .iter()
        .filter(|entry| entry.origin == crate::topology::registry::Origin::MergeRepair)
        .count();
    let may_repair = repairs < usize::try_from(bounds.repairs).unwrap_or(usize::MAX);

    out.push(Candidate::new("run_started", run_started_event()));

    for entry in &entries {
        let key = entry.key;
        let name = label(key);
        let has_rungs = binding_of(fold, key, 0).is_some();
        let released = if entry.lineage.is_some() {
            LeaseDisposition::LineageHeld
        } else {
            LeaseDisposition::PredictedReleased
        };
        let retained = if entry.lineage.is_some() {
            LeaseDisposition::LineageHeld
        } else {
            LeaseDisposition::PredictedRetained
        };
        for generation in 0..bounds.generations_per_task {
            let dispatchable = fold.ready(key) && fold.pipeline_reservable();
            let dispatch_event = match entry.lineage {
                Some(lineage) => ev(TopologyEventBody::TaskDispatched {
                    data: TaskDispatched {
                        key,
                        generation: GenerationId(generation),
                        base_sha: sha("base"),
                        worktree_path: format!("/tmp/census/{name}"),
                        lease: LeaseGrant::InheritedLineage { root: lineage.root },
                        source_candidate: Some(candidate_of(lineage.parent, 0)),
                    },
                }),
                None => dispatch(key, generation),
            };
            if dispatchable {
                out.push(Candidate::new(
                    format!("task_dispatched/{name}/g{generation}"),
                    dispatch_event,
                ));
            }
            for attempt in 1..=bounds.attempts_per_generation {
                if !has_rungs {
                    break;
                }
                out.push(Candidate::new(
                    format!("attempt_started/{name}/g{generation}/a{attempt}"),
                    attempt_started(fold, key, generation, attempt),
                ));
                out.push(Candidate::new(
                    format!("attempt_started/resumed/{name}/g{generation}/a{attempt}"),
                    resumed_attempt(fold, key, generation, attempt),
                ));
                let mut settlements = vec![
                    ("succeeded", SettlementTransition::Succeeded, retained),
                    ("retry", SettlementTransition::Retry, released),
                    (
                        "failed",
                        SettlementTransition::Failed {
                            halts_run: false,
                            reason: "census failure".to_owned(),
                        },
                        released,
                    ),
                    (
                        "halting",
                        SettlementTransition::Failed {
                            halts_run: true,
                            reason: "census halting failure".to_owned(),
                        },
                        released,
                    ),
                    (
                        "deferred",
                        SettlementTransition::Deferred {
                            defers: fold.task(key).map_or(1, |task| task.defers + 1),
                            reason: "census outage".to_owned(),
                        },
                        released,
                    ),
                ];
                if may_ask {
                    settlements.push((
                        "parked",
                        SettlementTransition::Parked {
                            question: crate::topology::events::FrozenQuestion {
                                id: QuestionId::from(format!("q-{name}-{generation}").as_str()),
                                key,
                                kind: QuestionKind::Unblock,
                                context: "  a question only a person settles  ".to_owned(),
                                options: vec!["yes".to_owned(), "no".to_owned()],
                            },
                        },
                        released,
                    ));
                }
                for (tag, transition, lease) in settlements {
                    out.push(Candidate::new(
                        format!("attempt_finished/{tag}/{name}/g{generation}/a{attempt}"),
                        settle(key, generation, attempt, transition, lease),
                    ));
                }
                out.push(Candidate::new(
                    format!("attempt_finished/retained/{name}/g{generation}/a{attempt}"),
                    retained_settlement(key, generation, attempt),
                ));
                out.push(Candidate::new(
                    format!("attempt_interrupted/{name}/g{generation}/a{attempt}"),
                    ev(TopologyEventBody::AttemptInterrupted {
                        data: crate::topology::events::AttemptInterrupted4 {
                            key,
                            generation: GenerationId(generation),
                            attempt: AttemptNumber(attempt),
                            lease: released,
                            detail: "the census killed the worker".to_owned(),
                        },
                    }),
                ));
                out.push(Candidate::new(
                    format!("candidate_prepared/{name}/g{generation}/a{attempt}"),
                    candidate_prepared_for(fold, key, generation, attempt),
                ));
            }
            out.push(Candidate::new(
                format!("task_candidate_created/{name}/g{generation}"),
                candidate_created(key, generation),
            ));
            let class = fold.task(key).and_then(|task| {
                task.generations
                    .iter()
                    .find(|held| held.id.0 == generation)
                    .map(|held| held.class.clone())
            });
            if let Some(GenerationClass::InFlight { attempt }) = &class {
                for (tag, cost_usd) in [("empty", None), ("priced", Some(0.25))] {
                    out.push(Candidate::new(
                        format!("attempt_charged/{tag}/{name}/g{generation}/a{}", attempt.0),
                        attempt_charged(key, generation, *attempt, cost_usd),
                    ));
                }
            }
            let mut reasons = Vec::new();
            if let Ok(outcome) = crate::engine::topology::closure::ending_outcome(fold) {
                reasons.push(("run-ending", GenerationCloseReason::RunEnding { outcome }));
            }
            if matches!(class, Some(GenerationClass::OpenNoAttempt)) {
                reasons.push(("worktree-missing", GenerationCloseReason::WorktreeMissing));
            }
            if matches!(class, Some(GenerationClass::RetainedIdle { .. })) {
                reasons.push((
                    "discards-retained-session",
                    GenerationCloseReason::ResumeDiscardsRetainedSession,
                ));
            }
            for (tag, reason) in reasons {
                out.push(Candidate::new(
                    format!("generation_closed/{tag}/{name}/g{generation}"),
                    ev(TopologyEventBody::GenerationClosed {
                        data: GenerationClosed {
                            key,
                            generation: GenerationId(generation),
                            reason,
                            lease: released,
                        },
                    }),
                ));
            }

            let candidate = candidate_of(key, generation);
            let source = VerificationSource::CandidatePrepared {
                key,
                generation: GenerationId(generation),
            };
            if !may_integrate {
                continue;
            }
            out.push(Candidate::new(
                format!("merge_prepared/fast/match/{name}/g{generation}"),
                merge_prepared(
                    fold,
                    sequence,
                    key,
                    generation,
                    PreparedDisposition::Fast,
                    sha("base"),
                    candidate.commit_sha.clone(),
                    None,
                    source.clone(),
                ),
            ));
            out.push(Candidate::new(
                format!("merge_prepared/fast/moved-head/{name}/g{generation}"),
                merge_prepared(
                    fold,
                    sequence,
                    key,
                    generation,
                    PreparedDisposition::Fast,
                    sha("moved-head"),
                    candidate.commit_sha.clone(),
                    None,
                    source.clone(),
                ),
            ));
            out.push(Candidate::new(
                format!("merge_prepared/fast/other-proposed/{name}/g{generation}"),
                merge_prepared(
                    fold,
                    sequence,
                    key,
                    generation,
                    PreparedDisposition::Fast,
                    sha("base"),
                    sha("not-the-candidate"),
                    None,
                    source.clone(),
                ),
            ));
            out.push(Candidate::new(
                format!("merge_prepared/fast/with-pin/{name}/g{generation}"),
                merge_prepared(
                    fold,
                    sequence,
                    key,
                    generation,
                    PreparedDisposition::Fast,
                    sha("base"),
                    candidate.commit_sha.clone(),
                    Some(git_ref(&format!("prepared/{sequence}"))),
                    source.clone(),
                ),
            ));
            out.push(Candidate::new(
                format!("merge_prepared/fast/with-verification/{name}/g{generation}"),
                ev(TopologyEventBody::MergePrepared {
                    data: Box::new(MergePrepared {
                        sequence: SequenceId(sequence),
                        disposition: PreparedDisposition::Fast,
                        expected_head: sha("base"),
                        proposed_sha: candidate.commit_sha.clone(),
                        key,
                        generation: GenerationId(generation),
                        candidate_sha: candidate.commit_sha.clone(),
                        candidate_ref: candidate.candidate_ref.clone(),
                        prepared_ref: None,
                        verification_source: source.clone(),
                        verification: Some(VerificationRecord {
                            verdict: VerificationVerdict::Passed,
                            gates_passed: true,
                            reviews: vec![crate::events::ReviewRecord {
                                pass: "primary".to_owned(),
                                agent: "aleph-Mid-agent".to_owned(),
                                model: "aleph-Mid-model".to_owned(),
                                adapter: None,
                                preflight_cli_version: None,
                                effort: None,
                                pool: None,
                                cost_usd: Some(0.1),
                                outcome: crate::events::ReviewPassOutcome::Passed,
                            }],
                            detail: "census verification".to_owned(),
                        }),
                        satisfies: satisfies_for(fold, key),
                    }),
                }),
            ));
            if entry.lineage.is_some() {
                out.push(Candidate::new(
                    format!("merge_prepared/fast/self-satisfies/{name}/g{generation}"),
                    merge_prepared_for(
                        sequence,
                        candidate.clone(),
                        PreparedDisposition::Fast,
                        sha("base"),
                        candidate.commit_sha.clone(),
                        None,
                        source.clone(),
                        vec![key],
                    ),
                ));
            }
            out.push(Candidate::new(
                format!("merge_verification_started/stale/{name}/g{generation}"),
                ev(TopologyEventBody::MergeVerificationStarted {
                    data: MergeVerificationStarted {
                        sequence: SequenceId(sequence),
                        candidate: candidate.clone(),
                        basis: VerificationBasis::StaleClean {
                            prepared_ref: git_ref(&format!("prepared/{sequence}")),
                        },
                        expected_head: sha("moved-head"),
                        proposed_sha: sha(&format!("proposal-{name}")),
                    },
                }),
            ));
            out.push(Candidate::new(
                format!("merge_verification_started/present/{name}/g{generation}"),
                ev(TopologyEventBody::MergeVerificationStarted {
                    data: MergeVerificationStarted {
                        sequence: SequenceId(sequence),
                        candidate: candidate.clone(),
                        basis: VerificationBasis::AlreadyPresent,
                        expected_head: candidate.commit_sha.clone(),
                        proposed_sha: candidate.commit_sha.clone(),
                    },
                }),
            ));
            let verified = VerificationSource::Verification {
                sequence: SequenceId(sequence),
            };
            out.push(Candidate::new(
                format!("merge_prepared/stale_clean/match/{name}/g{generation}"),
                merge_prepared(
                    fold,
                    sequence,
                    key,
                    generation,
                    PreparedDisposition::StaleClean,
                    sha("moved-head"),
                    sha(&format!("proposal-{name}")),
                    Some(git_ref(&format!("prepared/{sequence}"))),
                    verified.clone(),
                ),
            ));
            out.push(Candidate::new(
                format!("merge_prepared/stale_clean/mismatch/{name}/g{generation}"),
                merge_prepared(
                    fold,
                    sequence,
                    key,
                    generation,
                    PreparedDisposition::StaleClean,
                    sha("moved-head"),
                    sha("not-the-pinned-proposal"),
                    Some(git_ref(&format!("prepared/{sequence}"))),
                    verified.clone(),
                ),
            ));
            out.push(Candidate::new(
                format!("merge_prepared/already_present/match/{name}/g{generation}"),
                merge_prepared(
                    fold,
                    sequence,
                    key,
                    generation,
                    PreparedDisposition::AlreadyPresent,
                    candidate.commit_sha.clone(),
                    candidate.commit_sha.clone(),
                    None,
                    verified.clone(),
                ),
            ));
            out.push(Candidate::new(
                format!("merge_prepared/already_present/mismatch/{name}/g{generation}"),
                merge_prepared(
                    fold,
                    sequence,
                    key,
                    generation,
                    PreparedDisposition::AlreadyPresent,
                    candidate.commit_sha.clone(),
                    sha("not-the-head"),
                    None,
                    verified.clone(),
                ),
            ));
            out.push(Candidate::new(
                format!("task_merged/{name}/g{generation}"),
                task_merged(fold, sequence, key, generation),
            ));
            let rejectable = match fold.transaction() {
                None => fold.task_state(key) == Some(TaskState::AwaitingMerge),
                Some(transaction) => {
                    transaction.candidate.key == key
                        && transaction.candidate.generation.0 == generation
                }
            };
            for (tag, code_rejected) in [("conflict", false), ("code-rejected", true)] {
                if !may_repair || !rejectable {
                    break;
                }
                if let Some(rejection) =
                    rejection_of(fold, key, generation, sequence, code_rejected)
                {
                    out.push(Candidate::new(
                        format!("merge_rejected/{tag}/{name}/g{generation}"),
                        rejection,
                    ));
                }
            }
            let spawnable = may_repair
                && generation == 0
                && repairs == 0
                && fold.transaction().is_none()
                && fold.task_state(key) == Some(TaskState::Merged)
                && entries.iter().all(|other| {
                    other.key == key
                        || fold
                            .task(other.key)
                            .is_some_and(|task| task.generations.is_empty())
                });
            if spawnable {
                if let Some(TopologyEvent {
                    body: TopologyEventBody::MergeRejected { data },
                    ..
                }) = rejection_of(fold, key, generation, sequence, true)
                {
                    out.push(Candidate::new(
                        format!("task_spawned/{name}/g{generation}"),
                        ev(TopologyEventBody::TaskSpawned {
                            data: Box::new(crate::topology::events::TaskSpawned {
                                spawn: data.repair.clone(),
                            }),
                        }),
                    ));
                }
            }
        }
        let awaiting =
            fold.task_state(key) == Some(TaskState::AwaitingMerge) && fold.transaction().is_none();
        if may_ask && key == ALEPH && awaiting {
            out.push(Candidate::new(
                format!("question_raised/{name}"),
                raised_question(key),
            ));
        }
    }

    for defers in 1..=bounds.defers {
        out.push(Candidate::new(
            format!("merge_verification_unavailable/deferred/d{defers}"),
            verification_deferred_by_outage(sequence, defers),
        ));
    }
    if may_ask {
        out.push(Candidate::new(
            "merge_verification_unavailable/parked",
            verification_parked(sequence, ALEPH, "q-verification-park"),
        ));
    }
    out.push(Candidate::new(
        "merge_verification_interrupted",
        ev(TopologyEventBody::MergeVerificationInterrupted {
            data: crate::topology::events::MergeVerificationInterrupted {
                sequence: SequenceId(sequence),
                detail: "the census killed the verifier".to_owned(),
            },
        }),
    ));
    out.push(Candidate::new(
        "merge_verification_charged/one-pass",
        verification_charged(sequence, 1),
    ));
    out.push(Candidate::new(
        "merge_verification_charged/no-pass",
        verification_charged(sequence, 0),
    ));
    if fold.transaction().is_none() {
        if let Some(latest) = sequence.checked_sub(1) {
            out.push(Candidate::new(
                "merge_verification_charged/latest",
                verification_charged(latest, 1),
            ));
        }
    }
    if let Some(questions) = fold.open_questions() {
        for (id, open) in questions {
            let key = open.question.key;
            out.push(Candidate::new(
                format!("question_answered/answered/{id}"),
                answer(
                    key,
                    id,
                    crate::topology::events::Answer4::Answered {
                        option_index: 0,
                        binding_override: None,
                    },
                ),
            ));
            for halts in [false, true] {
                out.push(Candidate::new(
                    format!("question_answered/declined/halts-{halts}/{id}"),
                    answer(
                        key,
                        id,
                        crate::topology::events::Answer4::Declined {
                            decline_halts_run: halts,
                        },
                    ),
                ));
            }
        }
    }

    out.push(Candidate::new(
        "defer_wait_elapsed",
        ev(TopologyEventBody::DeferWaitElapsed {
            data: DeferWaitElapsed4 {
                waited_ms: 30_000,
                round: 1,
            },
        }),
    ));
    if fold.finished().is_none() {
        out.push(Candidate::new(
            "budget_exceeded",
            ev(TopologyEventBody::BudgetExceeded {
                data: BudgetExceeded4 {
                    epoch: fold.epoch().unwrap_or(crate::topology::events::Epoch(0)),
                    budget: BudgetKind::Run,
                    limit_usd: 12.5,
                    spent_usd: 12.75,
                    key: Some(ALEPH),
                },
            }),
        ));
    }
    for outcome in [
        RunOutcome::Complete,
        RunOutcome::Parked,
        RunOutcome::Halted,
        RunOutcome::BudgetExceeded,
    ] {
        out.push(Candidate::new(
            format!("run_finished/{outcome:?}"),
            run_finished(fold, outcome),
        ));
    }
    let resumes_here = matches!(
        fold.finished(),
        Some(RunOutcome::Parked | RunOutcome::BudgetExceeded)
    ) || entries.iter().any(|entry| {
        fold.task(entry.key).is_some_and(|task| {
            task.generations
                .iter()
                .any(|generation| matches!(generation.class, GenerationClass::RetainedIdle { .. }))
        })
    });
    if epoch < bounds.resumes && resumes_here {
        out.push(Candidate::new(
            "run_resumed/identical",
            run_resumed(run_started_unauthenticated().runner),
        ));
    }
    let mut moved = run_started_unauthenticated().runner;
    moved.kind = RunnerKind::Host;
    out.push(Candidate::new(
        "run_resumed/moved-runner",
        run_resumed(moved),
    ));
    out.push(Candidate::new(
        "capacity_snapshot",
        ev(TopologyEventBody::CapacitySnapshot {
            data: crate::events::CapacitySnapshot {
                strategy: "census".to_owned(),
                pools: Vec::new(),
            },
        }),
    ));
    out.push(Candidate::new(
        "pool_exhausted",
        ev(TopologyEventBody::PoolExhausted {
            data: crate::events::PoolExhausted {
                pool: "census-pool".to_owned(),
                agent: "aleph-Mid-agent".to_owned(),
                reset_at: None,
                detail: "the census pool is exhausted".to_owned(),
            },
        }),
    ));
    out.push(Candidate::new(
        "design_defect",
        ev(TopologyEventBody::DesignDefect {
            data: crate::events::DesignDefect::discovered(
                QuestionId::from("q-census-defect"),
                "a census defect".to_owned(),
                "noted".to_owned(),
            ),
        }),
    ));
    out.push(Candidate::new(
        "plan_amended/unregistered-key",
        plan_amended(
            REFUSED_AMENDMENT,
            vec![crate::topology::events::AmendOp::EditSpec {
                key: TaskKey(99),
                title: "  an unregistered task's title  ".to_owned(),
                body: "an unregistered task's body".to_owned(),
                acceptance: vec!["an unregistered task holds".to_owned()],
                path_hints: vec!["src/unregistered/".to_owned()],
            }],
        ),
    ));
    out.push(Candidate::new(
        "plan_amended/no-ops",
        plan_amended(REFUSED_AMENDMENT, Vec::new()),
    ));
    out
}
