#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

pub(super) fn attempt_record(attempt: u32) -> AttemptRecord {
    AttemptRecord {
        attempt,
        tier: "mid".to_owned(),
        model: "aleph-Mid-model".to_owned(),
        pool: None,
        resumed: false,
        duration: Duration::from_millis(4_321),
        cost_usd: Some(0.75),
        reviews: vec![ReviewRecord {
            pass: "review".to_owned(),
            agent: "claude-code".to_owned(),
            model: "claude-opus-5".to_owned(),
            adapter: Some("claude-code".to_owned()),
            preflight_cli_version: None,
            effort: None,
            pool: None,
            cost_usd: None,
            outcome: ReviewPassOutcome::Passed,
        }],
        session_id: None,
        usage: None,
        failure: None,
    }
}

pub(super) fn dispatch(key: TaskKey, generation: u32) -> TopologyEvent {
    dispatch_over(key, generation, region(key))
}

pub(super) fn dispatch_over(key: TaskKey, generation: u32, paths: PathSet) -> TopologyEvent {
    dispatch_at(key, generation, paths, sha("base"))
}

pub(super) fn dispatch_at(
    key: TaskKey,
    generation: u32,
    paths: PathSet,
    base: CommitSha,
) -> TopologyEvent {
    ev(TopologyEventBody::TaskDispatched {
        data: TaskDispatched {
            key,
            generation: GenerationId(generation),
            base_sha: base,
            worktree_path: format!("/tmp/census/{}", label(key)),
            lease: LeaseGrant::Predicted { paths },
            source_candidate: None,
        },
    })
}

pub(super) fn attempt_started(
    fold: &TopologyFold,
    key: TaskKey,
    generation: u32,
    attempt: u32,
) -> TopologyEvent {
    ev(TopologyEventBody::AttemptStarted {
        data: AttemptStarted4 {
            key,
            generation: GenerationId(generation),
            attempt: AttemptNumber(attempt),
            rung: 0,
            binding: binding(fold, key, 0),
            pool: None,
            resume_session: None,
            materialization_observed: is_repair(fold, key)
                .then_some(crate::topology::events::Materialization::Clean),
        },
    })
}

fn is_repair(fold: &TopologyFold, key: TaskKey) -> bool {
    fold.registry()
        .and_then(|registry| registry.get(key))
        .is_some_and(|entry| entry.lineage.is_some())
}

pub(super) fn settle(
    key: TaskKey,
    generation: u32,
    attempt: u32,
    transition: SettlementTransition,
    lease: LeaseDisposition,
) -> TopologyEvent {
    ev(TopologyEventBody::AttemptFinished {
        data: Box::new(AttemptFinished4 {
            key,
            generation: GenerationId(generation),
            attempt: AttemptNumber(attempt),
            record: Box::new({
                let mut record = attempt_record(attempt);
                record.failure = Some(crate::events::FailureRecord {
                    kind: crate::ladder::FailureKind::GateFailed,
                    origin: crate::ladder::FailureOrigin::Worker,
                    reason: "the fixture's judged failure".to_owned(),
                    detail: None,
                });
                record
            }),
            settlement: AttemptSettlement::Closed { transition, lease },
        }),
    })
}

pub(super) fn candidate_of(key: TaskKey, generation: u32) -> CandidateRef {
    CandidateRef {
        key,
        generation: GenerationId(generation),
        commit_sha: sha(&format!("commit-{}-{generation}", label(key))),
        candidate_ref: git_ref(&format!("candidates/{}/{generation}", label(key))),
    }
}

pub(super) fn candidate_prepared(key: TaskKey, generation: u32, attempt: u32) -> TopologyEvent {
    candidate_prepared_over(key, generation, attempt, region(key))
}

pub(super) fn candidate_prepared_over(
    key: TaskKey,
    generation: u32,
    attempt: u32,
    paths: PathSet,
) -> TopologyEvent {
    candidate_prepared_at(
        key,
        generation,
        attempt,
        paths,
        sha("base"),
        candidate_of(key, generation).commit_sha,
    )
}

pub(super) fn candidate_prepared_for(
    fold: &TopologyFold,
    key: TaskKey,
    generation: u32,
    attempt: u32,
) -> TopologyEvent {
    let paths = region_of(fold, key);
    let root = fold
        .registry()
        .and_then(|registry| registry.get(key))
        .and_then(|entry| entry.lineage)
        .map(|lineage| lineage.root);
    let mut event = candidate_prepared_at(
        key,
        generation,
        attempt,
        paths.clone(),
        sha("base"),
        candidate_of(key, generation).commit_sha,
    );
    if let (Some(root), TopologyEventBody::CandidatePrepared { data }) = (root, &mut event.body) {
        data.lease_effect = CandidateLeaseEffect::WidensLineage { root, paths };
    }
    event
}

pub(super) fn candidate_prepared_at(
    key: TaskKey,
    generation: u32,
    attempt: u32,
    paths: PathSet,
    base: CommitSha,
    commit: CommitSha,
) -> TopologyEvent {
    ev(TopologyEventBody::CandidatePrepared {
        data: Box::new(CandidatePrepared {
            key,
            generation: GenerationId(generation),
            attempt: Box::new(attempt_record(attempt)),
            base_sha: base.clone(),
            parent_sha: base,
            tree_sha: sha(&format!("tree-{}", label(key))),
            commit_sha: commit,
            message: format!("{}: census candidate", label(key)),
            prepared_ref: git_ref(&format!("prepared-candidate/{}", label(key))),
            candidate_ref: candidate_of(key, generation).candidate_ref,
            actual_paths: paths.clone(),
            lease_effect: CandidateLeaseEffect::ReplacesPredicted { paths },
        }),
    })
}

pub(super) fn candidate_at(key: TaskKey, generation: u32, commit: CommitSha) -> CandidateRef {
    CandidateRef {
        commit_sha: commit,
        ..candidate_of(key, generation)
    }
}

pub(super) fn candidate_created(key: TaskKey, generation: u32) -> TopologyEvent {
    candidate_created_of(candidate_of(key, generation))
}

pub(super) fn candidate_created_of(candidate: CandidateRef) -> TopologyEvent {
    ev(TopologyEventBody::TaskCandidateCreated {
        data: TaskCandidateCreated { candidate },
    })
}

pub(super) fn satisfies_for(fold: &TopologyFold, key: TaskKey) -> Vec<TaskKey> {
    fold.satisfies_closure(key).unwrap_or_else(|| vec![key])
}

fn lease_release_for(fold: &TopologyFold, key: TaskKey, generation: u32) -> MergeLeaseRelease {
    match fold
        .registry()
        .and_then(|registry| registry.get(key))
        .and_then(|entry| entry.lineage)
    {
        Some(lineage) => MergeLeaseRelease::Lineage { root: lineage.root },
        None => MergeLeaseRelease::Candidate {
            key,
            generation: GenerationId(generation),
        },
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "`merge_prepared_for`'s fields with the candidate named by key and generation, \
              and the fold its closure is read from"
)]
pub(super) fn merge_prepared(
    fold: &TopologyFold,
    sequence: u32,
    key: TaskKey,
    generation: u32,
    disposition: PreparedDisposition,
    expected_head: CommitSha,
    proposed_sha: CommitSha,
    prepared_ref: Option<GitRef>,
    source: VerificationSource,
) -> TopologyEvent {
    merge_prepared_for(
        sequence,
        candidate_of(key, generation),
        disposition,
        expected_head,
        proposed_sha,
        prepared_ref,
        source,
        satisfies_for(fold, key),
    )
}

#[expect(
    clippy::too_many_arguments,
    reason = "each parameter is a field of `MergePrepared` some offer chooses; a struct of \
              them would restate the event"
)]
pub(super) fn merge_prepared_for(
    sequence: u32,
    candidate: CandidateRef,
    disposition: PreparedDisposition,
    expected_head: CommitSha,
    proposed_sha: CommitSha,
    prepared_ref: Option<GitRef>,
    source: VerificationSource,
    satisfies: Vec<TaskKey>,
) -> TopologyEvent {
    let CandidateRef {
        key,
        generation,
        commit_sha,
        candidate_ref,
    } = candidate;
    ev(TopologyEventBody::MergePrepared {
        data: Box::new(MergePrepared {
            sequence: SequenceId(sequence),
            disposition,
            expected_head,
            proposed_sha,
            key,
            generation,
            candidate_sha: commit_sha,
            candidate_ref,
            prepared_ref,
            verification_source: source.clone(),
            verification: match &source {
                VerificationSource::CandidatePrepared { .. } => None,
                VerificationSource::Verification { .. } => Some(VerificationRecord {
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
            },
            satisfies,
        }),
    })
}

pub(super) fn task_merged(
    fold: &TopologyFold,
    sequence: u32,
    key: TaskKey,
    generation: u32,
) -> TopologyEvent {
    let (merged_sha, satisfies) = match fold.transaction().map(|open| &open.class) {
        Some(TransactionClass::Prepared {
            proposed_sha,
            satisfies,
            ..
        }) => (proposed_sha.clone(), satisfies.clone()),
        _ => (candidate_of(key, generation).commit_sha, vec![key]),
    };
    ev(TopologyEventBody::TaskMerged {
        data: TaskMerged {
            sequence: SequenceId(sequence),
            merged_sha,
            satisfies,
            lease_release: lease_release_for(fold, key, generation),
        },
    })
}

pub(super) fn run_finished(fold: &TopologyFold, outcome: RunOutcome) -> TopologyEvent {
    ev(TopologyEventBody::RunFinished {
        data: crate::topology::events::RunFinished4 {
            outcome,
            halted_at: fold.halted_at(),
            merged: 0,
            parked: 0,
        },
    })
}

pub(super) fn rejection_of(
    fold: &TopologyFold,
    key: TaskKey,
    generation: u32,
    sequence: u32,
    code_rejected: bool,
) -> Option<TopologyEvent> {
    let disposition = if code_rejected {
        crate::topology::events::RejectionDisposition::CodeRejected {
            verification: VerificationRecord {
                verdict: VerificationVerdict::Rejected,
                gates_passed: true,
                reviews: Vec::new(),
                detail: "census code rejection".to_owned(),
            },
        }
    } else {
        crate::topology::events::RejectionDisposition::Conflict {
            paths: region_of(fold, key),
        }
    };
    let rejected = crate::engine::topology::repair::merge_rejected(
        fold,
        &CensusIds,
        &candidate_of(key, generation),
        sha("moved-head"),
        SequenceId(sequence),
        disposition,
        region_of(fold, key),
    )
    .ok()?;
    Some(ev(TopologyEventBody::MergeRejected {
        data: Box::new(rejected),
    }))
}

pub(super) fn raised_question(key: TaskKey) -> TopologyEvent {
    ev(TopologyEventBody::QuestionRaised {
        data: crate::topology::events::QuestionRaised4 {
            question: crate::topology::events::FrozenQuestion {
                id: QuestionId::from(format!("q-raised-{}", label(key)).as_str()),
                key,
                kind: QuestionKind::Clarify,
                context: "  a question the task raised  ".to_owned(),
                options: vec!["go on".to_owned(), "stop".to_owned()],
            },
        },
    })
}

pub(super) fn answer(
    key: TaskKey,
    question: &QuestionId,
    answer: crate::topology::events::Answer4,
) -> TopologyEvent {
    ev(TopologyEventBody::QuestionAnswered {
        data: crate::topology::events::QuestionAnswered4 {
            key,
            question: question.clone(),
            answer,
            via: "census".to_owned(),
            text: None,
        },
    })
}

pub(super) fn run_resumed(runner: RunnerPolicy) -> TopologyEvent {
    ev(TopologyEventBody::RunResumed {
        data: Box::new(crate::topology::events::RunResumed4 {
            incarnation: IncarnationId("01J8ZQKB2M7NC5PQR0TVWXYZ99".to_owned()),
            runner,
            probed_agents: probed_agents(),
            upstroke_version: "0.2.0-census".to_owned(),
        }),
    })
}

pub(super) const REFUSED_AMENDMENT: &str = "census-amendment-refused";

pub(super) const BODY_AMENDMENT: &str = "census-amendment-body";

pub(super) const AMENDED_BODY: &str = "  the census's amended body, Ünicode  ";

pub(super) fn plan_amended(
    amendment: &str,
    ops: Vec<crate::topology::events::AmendOp>,
) -> TopologyEvent {
    ev(TopologyEventBody::PlanAmended {
        data: crate::topology::events::PlanAmended {
            amendment: crate::topology::events::AmendmentId(amendment.to_owned()),
            author: crate::topology::events::AmendmentAuthor::Human {
                via: "census".to_owned(),
            },
            basis: "the census amends a task's text".to_owned(),
            ops,
        },
    })
}

pub(super) fn verification_started(
    sequence: u32,
    key: TaskKey,
    generation: u32,
    pin: &str,
    expected_head: CommitSha,
    proposed_sha: CommitSha,
) -> TopologyEvent {
    ev(TopologyEventBody::MergeVerificationStarted {
        data: MergeVerificationStarted {
            sequence: SequenceId(sequence),
            candidate: candidate_of(key, generation),
            basis: VerificationBasis::StaleClean {
                prepared_ref: git_ref(pin),
            },
            expected_head,
            proposed_sha,
        },
    })
}

pub(super) fn verification_parked(sequence: u32, key: TaskKey, id: &str) -> TopologyEvent {
    ev(TopologyEventBody::MergeVerificationUnavailable {
        data: MergeVerificationUnavailable {
            sequence: SequenceId(sequence),
            cause: UnavailableCause::HumanRequired {
                verdict: "  a reviewer found something only a person decides  ".to_owned(),
            },
            outcome: UnavailableOutcome::Parked {
                question: crate::topology::events::FrozenQuestion {
                    id: QuestionId::from(id),
                    key,
                    kind: QuestionKind::Unblock,
                    context: "  the verification could not run  ".to_owned(),
                    options: vec!["retry".to_owned(), "abandon".to_owned()],
                },
            },
            reviews: Vec::new(),
        },
    })
}

pub(crate) fn deferred_verification_trace() -> Vec<TopologyEvent> {
    let mut trace = queued_candidate_trace(region(ALEPH));
    trace.push(verification_started(
        0,
        ALEPH,
        0,
        "prepared/0",
        sha("moved-head"),
        sha("proposal-aleph"),
    ));
    trace.push(verification_deferred_by_outage(0, 1));
    trace
}

pub(crate) fn deferred_verification_fold() -> TopologyFold {
    replayed(&deferred_verification_trace())
}

pub(super) fn verification_charged(sequence: u32, passes: usize) -> TopologyEvent {
    ev(TopologyEventBody::MergeVerificationCharged {
        data: crate::topology::events::MergeVerificationCharged {
            sequence: SequenceId(sequence),
            reviews: (0..passes)
                .map(|_| ReviewRecord {
                    pass: "integration".to_owned(),
                    agent: "aleph-Mid-agent".to_owned(),
                    model: "aleph-Mid-model".to_owned(),
                    adapter: None,
                    preflight_cli_version: None,
                    effort: None,
                    pool: None,
                    cost_usd: Some(0.1),
                    outcome: ReviewPassOutcome::Passed,
                })
                .collect(),
        },
    })
}

pub(super) fn verification_deferred_by_outage(sequence: u32, defers: u32) -> TopologyEvent {
    ev(TopologyEventBody::MergeVerificationUnavailable {
        data: MergeVerificationUnavailable {
            sequence: SequenceId(sequence),
            cause: UnavailableCause::Infrastructure {
                kind: InfrastructureKind::RateLimited,
            },
            outcome: UnavailableOutcome::Deferred { defers },
            reviews: Vec::new(),
        },
    })
}

pub(super) fn queued_candidate_trace(paths: PathSet) -> Vec<TopologyEvent> {
    let mut fold = started();
    let mut trace = vec![run_started_event()];
    for event in [
        dispatch(ALEPH, 0),
        attempt_started(&fold, ALEPH, 0, 1),
        candidate_prepared_over(ALEPH, 0, 1, paths.clone()),
        candidate_created(ALEPH, 0),
    ] {
        let delta = fold
            .plan_transition(&event)
            .unwrap_or_else(|error| panic!("the shared prefix applies: {error}"));
        fold.apply_delta(delta);
        trace.push(event);
    }
    trace
}

pub(super) fn replayed(trace: &[TopologyEvent]) -> TopologyFold {
    replayed_for(MAIN_SHAPE, trace)
}

pub(super) fn replayed_for(shape: PlanShape, trace: &[TopologyEvent]) -> TopologyFold {
    TopologyFold::replay(inputs_for(shape), trace)
        .unwrap_or_else(|error| panic!("a witness trace does not replay: {error}"))
}

const RETAINED_SESSION: &str = "census-retained-session";

pub(super) fn retained_settlement(key: TaskKey, generation: u32, attempt: u32) -> TopologyEvent {
    ev(TopologyEventBody::AttemptFinished {
        data: Box::new(AttemptFinished4 {
            key,
            generation: GenerationId(generation),
            attempt: AttemptNumber(attempt),
            record: Box::new({
                let mut record = attempt_record(attempt);
                record.session_id = Some(RETAINED_SESSION.to_owned());
                record.failure = Some(crate::events::FailureRecord {
                    kind: crate::ladder::FailureKind::GateFailed,
                    origin: crate::ladder::FailureOrigin::Worker,
                    reason: "the fixture's retained failure".to_owned(),
                    detail: None,
                });
                record
            }),
            settlement: AttemptSettlement::Retained {
                retained_session: crate::topology::events::SessionId(RETAINED_SESSION.to_owned()),
                retained_incarnation: crate::topology::events::Epoch(0),
            },
        }),
    })
}

pub(super) fn resumed_attempt(
    fold: &TopologyFold,
    key: TaskKey,
    generation: u32,
    attempt: u32,
) -> TopologyEvent {
    let started = attempt_started(fold, key, generation, attempt);
    let TopologyEventBody::AttemptStarted { mut data } = started.body else {
        panic!("`attempt_started` builds an attempt_started: {started:?}");
    };
    data.resume_session = Some(crate::topology::events::SessionId(
        RETAINED_SESSION.to_owned(),
    ));
    if data.materialization_observed.is_some() {
        data.materialization_observed = Some(crate::topology::events::Materialization::Retained);
    }
    ev(TopologyEventBody::AttemptStarted { data })
}
